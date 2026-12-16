// SPDX-License-Identifier: AGPL-3.0-only
//! The healing ladder: a pure state machine over BlueZ.
//!
//! [`Healer`] makes every decision and owns every per-device record. The only
//! thing that touches the bus is the [`BlueZ`] trait, so each rung can be
//! driven by a fake. Nothing here reads a clock or sleeps: the caller passes
//! `now`, and the caller decides when to look again.
//!
//! The rungs, cheapest first, for one device:
//!
//! - **a. Connect with backoff.** A device the human wants connected, and
//!   that is not, is retried on a jittered exponential schedule.
//! - **b. Re-assert.** Trusted and Blocked are set back when they are off, and
//!   the radio is powered back on when the human left it on.
//! - **c. Audio profile.** A connected audio device with no usable profile is
//!   disconnected and reconnected, once per episode.
//! - **d. Stale bond.** AuthenticationFailed, or a missing key, is never
//!   healed by deleting anything. The device is tripped to `StaleBond` and the
//!   human decides.
//! - **e. Radio wedge.** After [`WEDGE`] passes with the radio unreachable,
//!   unblock rfkill if the kernel allows it, then restart `bluetooth.service`.
//!
//! Every failed pass counts toward the circuit breaker. At [`BREAKER`]
//! consecutive failures the device is tripped and only a human clears it.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use super::explain::explain;
use super::pair::pair_device;
use super::state::{AdapterState, Command, DeviceState, Health, State};
use crate::status::BtKind;

/// The first retry waits about this long. Each failure doubles it.
pub const BASE: Duration = Duration::from_secs(2);
/// No wait exceeds this, jitter included.
pub const CAP: Duration = Duration::from_secs(60);
/// Consecutive failed passes before a device is tripped. Six passes of
/// doubling backoff span about two minutes, the window Microsoft asks audio
/// accessories to keep retrying a dropped link for, so a headset that is
/// briefly out of range is not given up on.
pub const BREAKER: u32 = 6;
/// Consecutive wedged passes before the radio is healed.
pub const WEDGE: u32 = 3;
/// How long a re-pair waits for a forgotten device to be found again.
pub const REPAIR_WINDOW: Duration = Duration::from_secs(60);
/// The lease holder for a re-pair's discovery. Not a bus name, which always
/// has a `.` or a leading `:`, so it cannot collide with a client.
const REPAIR_HOLDER: &str = "repair";

/// What went wrong, as far as the ladder cares. Bus errors are classified once,
/// in `bus.rs`; nothing above that layer sees a zbus type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// The adapter is off, or not ready yet.
    NotReady,
    /// The bond on record no longer authenticates, or its key is missing.
    StaleBond,
    /// Connected, but the audio profile or services did not come up.
    ProfileMissing,
    /// Worth another try later: busy, timed out, not in page range.
    Transient,
    /// The device, or the human at it, said no.
    Rejected,
    /// BlueZ no longer knows the device or the adapter.
    Gone,
    /// BlueZ is not answering on the system bus.
    BusDown,
    /// This session may not do that: polkit or D-Bus refused it.
    Denied,
    /// Anything else.
    Other,
}

/// Why a device or the radio has stopped on its own. The human clears it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trip {
    StaleBond,
    GaveUp,
    Refused,
    AdapterStuck,
}

impl Trip {
    /// The sentence and the action the UI offers. Display text only.
    fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::StaleBond => (
                "The saved pairing with this device no longer works.",
                "Pair again",
            ),
            Self::GaveUp => (
                "Could not reconnect. Check that it is on and nearby.",
                "Try again",
            ),
            Self::Refused => ("The device refused to connect.", "Try again"),
            Self::AdapterStuck => (
                "Bluetooth is stuck, and this session cannot restart it.",
                "Restart the computer",
            ),
        }
    }
}

/// Everything the ladder may ask of BlueZ and the system. Each call is one
/// bus round trip; a fake implements it in memory for the tests.
pub trait BlueZ {
    /// Adapter and devices, read in one call so the picture is consistent.
    fn snapshot(&self) -> Result<Snapshot, Class>;
    fn connect(&self, addr: &str) -> Result<(), Class>;
    fn disconnect(&self, addr: &str) -> Result<(), Class>;
    /// BlueZ's Pair only. Trust and connect are the caller's to sequence.
    fn pair(&self, addr: &str) -> Result<(), Class>;
    fn remove_device(&self, addr: &str) -> Result<(), Class>;
    fn set_trusted(&self, addr: &str, on: bool) -> Result<(), Class>;
    fn set_blocked(&self, addr: &str, on: bool) -> Result<(), Class>;
    fn set_powered(&self, on: bool) -> Result<(), Class>;
    /// Discovery on this service's own connection. BlueZ stops discovery when
    /// the connection that started it closes, so it must be this one.
    fn start_discovery(&self) -> Result<(), Class>;
    fn stop_discovery(&self) -> Result<(), Class>;
    /// Free the radio if this session is allowed to. Refusal is normal.
    fn unblock_rfkill(&self) -> Result<(), Class>;
    /// `bluetooth.service`, through systemd.
    fn restart_bluetooth(&self) -> Result<(), Class>;
}

/// One reading of the bus.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub adapter: Option<AdapterView>,
    pub devices: Vec<DeviceView>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AdapterView {
    pub powered: bool,
    pub discovering: bool,
}

/// What BlueZ says about one device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceView {
    /// Upper case; the key everything else uses.
    pub addr: String,
    pub name: Option<String>,
    pub kind: BtKind,
    pub paired: bool,
    pub trusted: bool,
    pub blocked: bool,
    pub connected: bool,
    pub services_resolved: bool,
    /// BlueZ lists an audio service in the device's UUIDs.
    pub audio_profile: bool,
    pub battery: Option<u8>,
}

impl DeviceView {
    /// An audio device is usable once its services are resolved and it
    /// advertises an audio service. Everything else is usable as soon as it
    /// is connected.
    fn profile_ok(&self) -> bool {
        self.kind != BtKind::Audio || (self.services_resolved && self.audio_profile)
    }
}

/// A xorshift generator for backoff jitter. Its output is never a secret.
#[derive(Debug, Clone)]
pub struct Jitter(u64);

impl Jitter {
    pub fn new(seed: u64) -> Self {
        // Zero is a fixed point of xorshift, so it is never a state.
        Self(seed | 1)
    }

    fn draw(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
}

/// The wait before retry `attempt` (1 for the first retry): [`BASE`] doubled
/// per attempt and capped at [`CAP`], then jittered to 75 to 125 per cent and
/// capped again, so no wait ever exceeds `CAP`.
pub fn backoff(attempt: u32, jitter: &mut Jitter) -> Duration {
    let cap = CAP.as_millis() as u64;
    let doubled = (BASE.as_millis() as u64).saturating_mul(1 << attempt.saturating_sub(1).min(20));
    let base = doubled.min(cap);
    let scaled = base * (75 + jitter.draw() % 51) / 100;
    Duration::from_millis(scaled.min(cap))
}

/// Our record of one device between readings.
#[derive(Debug, Clone)]
struct Tracked {
    view: DeviceView,
    /// Seen in the latest reading.
    present: bool,
    /// The human wants it connected. Set by a connect, a pair, or by seeing
    /// it connected; cleared by a disconnect or a forget.
    wanted: bool,
    /// Consecutive failed passes since the last success.
    attempts: u32,
    next_retry: Option<Instant>,
    trip: Option<Trip>,
    last_error: Option<Class>,
    /// The audio profile was bounced once this episode.
    repaired: bool,
}

impl Tracked {
    fn new(view: DeviceView) -> Self {
        let wanted = view.connected;
        Self {
            view,
            present: true,
            wanted,
            attempts: 0,
            next_retry: None,
            trip: None,
            last_error: None,
            repaired: false,
        }
    }

    /// What a human action, or a device coming back, starts from.
    fn clear_breaker(&mut self) {
        self.trip = None;
        self.attempts = 0;
        self.last_error = None;
        self.next_retry = None;
    }
}

type Words = (Health, String, String);

/// The ladder's whole memory. One instance, owned by the core thread.
pub struct Healer {
    jitter: Jitter,
    /// The last bus reading succeeded.
    reachable: bool,
    /// The kernel has a bluetooth controller, whether or not BlueZ sees it.
    hci_present: bool,
    adapter: Option<AdapterView>,
    adapter_error: Option<Class>,
    adapter_trip: Option<Trip>,
    /// The human's last word on power. Off means do not power it on.
    want_power: bool,
    /// Consecutive failed attempts to power the radio on.
    power_failures: u32,
    wedge_passes: u32,
    /// Radio heals since the last successful connect.
    wedge_attempts: u32,
    wedge_next: Option<Instant>,
    devices: BTreeMap<String, Tracked>,
    /// Who holds discovery: bus names of clients, plus [`REPAIR_HOLDER`].
    leases: BTreeSet<String>,
    /// A forgotten device whose pairing is owed once it is found again.
    repair: Option<(String, Instant)>,
}

impl Healer {
    pub fn new(seed: u64) -> Self {
        Self {
            jitter: Jitter::new(seed),
            reachable: false,
            hci_present: false,
            adapter: None,
            adapter_error: None,
            adapter_trip: None,
            want_power: true,
            power_failures: 0,
            wedge_passes: 0,
            wedge_attempts: 0,
            wedge_next: None,
            devices: BTreeMap::new(),
            leases: BTreeSet::new(),
            repair: None,
        }
    }

    /// Fold in one reading. `Err` means BlueZ did not answer; devices keep
    /// their records, so a BlueZ restart does not reset anyone's breaker.
    pub fn observe(&mut self, bus: Result<Snapshot, Class>, hci_present: bool, now: Instant) {
        self.hci_present = hci_present;
        let Ok(snapshot) = bus else {
            self.reachable = false;
            self.adapter = None;
            return;
        };
        self.reachable = true;
        self.adapter = snapshot.adapter;

        let mut seen = BTreeSet::new();
        for view in snapshot.devices {
            let key = view.addr.clone();
            seen.insert(key.clone());
            match self.devices.get_mut(&key) {
                Some(tracked) => {
                    let was_present = std::mem::replace(&mut tracked.present, true);
                    let was_connected = tracked.view.connected;
                    tracked.view = view;
                    if !was_present {
                        // The device is back in range or back on the bus: a
                        // human-visible event, so the breaker starts over.
                        tracked.clear_breaker();
                        tracked.repaired = false;
                        if tracked.wanted {
                            tracked.next_retry = Some(now);
                        }
                    }
                    if tracked.view.connected && !was_connected {
                        // Connected by someone: the human wants it, and the
                        // ladder will keep it that way.
                        tracked.wanted = true;
                    }
                    if was_connected && !tracked.view.connected {
                        // A drop. If the human wants it, heal soon. A drop we
                        // caused ourselves (a human disconnect clears `wanted`
                        // first) is never healed.
                        tracked.repaired = false;
                        tracked.last_error = None;
                        if tracked.wanted {
                            tracked.next_retry = Some(now + backoff(1, &mut self.jitter));
                        }
                    }
                }
                None => {
                    self.devices.insert(key, Tracked::new(view));
                }
            }
        }
        for (key, tracked) in &mut self.devices {
            if !seen.contains(key) {
                tracked.present = false;
            }
        }
        self.devices
            .retain(|_, tracked| tracked.present || tracked.wanted);
    }

    /// One pass of the ladder over everything due. Each step is a bus call and
    /// its result is folded straight back into the records.
    pub fn tick(&mut self, bz: &dyn BlueZ, now: Instant) {
        self.radio(bz, now);
        self.discovery_again(bz);
        self.repairs(bz, now);
        if !self.powered() {
            return;
        }
        let due: Vec<String> = self
            .devices
            .iter()
            .filter(|(_, t)| {
                t.present && t.wanted && t.trip.is_none() && t.next_retry.is_none_or(|at| now >= at)
            })
            .map(|(key, _)| key.clone())
            .collect();
        for key in due {
            self.device_pass(bz, &key, now);
        }
    }

    /// Apply a human command. Commands run at once; the bus call is the
    /// answer, and a failure is kept so the picture can explain it.
    pub fn command(&mut self, bz: &dyn BlueZ, from: &str, command: Command, now: Instant) {
        match command {
            Command::Connect(addr) => {
                if let Some(tracked) = self.devices.get_mut(&addr) {
                    tracked.wanted = true;
                    tracked.repaired = false;
                    tracked.clear_breaker();
                }
                self.attempt_connect(bz, &addr, now);
            }
            Command::Disconnect(addr) => {
                if let Some(tracked) = self.devices.get_mut(&addr) {
                    tracked.wanted = false;
                    tracked.repaired = false;
                    tracked.clear_breaker();
                }
                let result = bz.disconnect(&addr);
                self.record(&addr, result);
            }
            Command::Pair(addr) => self.pair(bz, &addr, now),
            Command::Forget(addr) => match bz.remove_device(&addr) {
                Ok(()) => {
                    self.devices.remove(&addr);
                    if self.repair.as_ref().is_some_and(|(owed, _)| *owed == addr) {
                        self.repair = None;
                        self.release(bz, REPAIR_HOLDER);
                    }
                }
                Err(class) => self.record(&addr, Err(class)),
            },
            Command::Retry(addr) => {
                let present = self.devices.get(&addr).is_some_and(|t| t.present);
                if present {
                    if let Some(tracked) = self.devices.get_mut(&addr) {
                        tracked.wanted = true;
                        tracked.clear_breaker();
                    }
                    self.attempt_connect(bz, &addr, now);
                }
            }
            Command::SetPowered(on) => {
                // The human's word resets the radio's breaker and its record of trouble.
                self.want_power = on;
                self.adapter_trip = None;
                self.wedge_attempts = 0;
                self.wedge_passes = 0;
                self.wedge_next = None;
                self.power_failures = 0;
                self.adapter_error = bz.set_powered(on).err();
            }
            Command::StartDiscovery => self.lease(bz, from),
            Command::StopDiscovery => self.release(bz, from),
        }
    }

    /// A client's bus name vanished: its discovery lease dies with it.
    pub fn client_gone(&mut self, bz: &dyn BlueZ, name: &str) {
        self.release(bz, name);
    }

    /// The machine woke. Every device the human wants gets a retry now, not
    /// when its backoff says; the breaker stays where it is.
    pub fn resume(&mut self, now: Instant) {
        for tracked in self.devices.values_mut() {
            if tracked.present && tracked.wanted && tracked.trip.is_none() {
                tracked.next_retry = Some(now);
            }
        }
    }

    /// The soonest instant a [`Healer::tick`] would act, or `None` if nothing
    /// is waiting on a timer. Never a past instant for work `tick` would skip,
    /// so a caller that sleeps until it cannot spin.
    pub fn next_wakeup(&self) -> Option<Instant> {
        let devices = self
            .devices
            .values()
            .filter(|t| {
                t.present
                    && t.wanted
                    && t.trip.is_none()
                    && self.powered()
                    && !(t.view.connected && t.view.profile_ok())
            })
            .filter_map(|t| t.next_retry);
        let radio = (self.wedge_passes >= WEDGE && self.adapter_trip.is_none())
            .then_some(self.wedge_next)
            .flatten();
        let repair = self.repair.as_ref().map(|(_, deadline)| *deadline);
        devices.chain(radio).chain(repair).min()
    }

    /// The picture for the bar: the radio, then every device worth showing.
    pub fn view(&self) -> State {
        let (health, reason, action) = self.adapter_words();
        let adapter = AdapterState {
            present: self.adapter.is_some(),
            powered: self.powered(),
            discovering: self.adapter.is_some_and(|a| a.discovering),
            health,
            reason,
            action,
        };
        let mut devices: Vec<DeviceState> = self
            .devices
            .values()
            .filter(|t| t.present && (t.view.name.is_some() || t.view.paired || t.view.connected))
            .map(|t| {
                let (health, reason, action) = self.device_words(t);
                DeviceState {
                    addr: t.view.addr.clone(),
                    name: t.view.name.clone().unwrap_or_default(),
                    kind: t.view.kind,
                    paired: t.view.paired,
                    trusted: t.view.trusted,
                    connected: t.view.connected,
                    battery: t.view.battery,
                    health,
                    reason,
                    action,
                }
            })
            .collect();
        devices.sort_by(|a, b| {
            b.connected
                .cmp(&a.connected)
                .then(b.paired.cmp(&a.paired))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.addr.cmp(&b.addr))
        });
        State { adapter, devices }
    }

    fn powered(&self) -> bool {
        self.adapter.is_some_and(|a| a.powered)
    }

    // --- rung b and e: the radio -------------------------------------------

    fn radio(&mut self, bz: &dyn BlueZ, now: Instant) {
        // Rung b: the human left the radio on, so it goes back on.
        if self.want_power && self.adapter_trip.is_none() && self.adapter.is_some_and(|a| !a.powered) {
            match bz.set_powered(true) {
                Ok(()) => {
                    self.power_failures = 0;
                    self.adapter_error = None;
                }
                Err(class) => {
                    self.power_failures += 1;
                    self.adapter_error = Some(class);
                }
            }
        }
        // Rung e: the radio is missing or unreachable, or power-on keeps failing.
        let missing = self.reachable && self.adapter.is_none();
        let wedged = (self.hci_present && (!self.reachable || missing))
            || (self.want_power && self.power_failures >= WEDGE);
        self.wedge_passes = if wedged { self.wedge_passes + 1 } else { 0 };
        if self.wedge_passes >= WEDGE
            && self.adapter_trip.is_none()
            && self.wedge_next.is_none_or(|at| now >= at)
        {
            self.heal_radio(bz, now);
        }
    }

    fn heal_radio(&mut self, bz: &dyn BlueZ, now: Instant) {
        // Free the radio first, if this session may. A refusal is the normal
        // case for a user session, so it is not an error here.
        let _ = bz.unblock_rfkill();
        self.wedge_attempts += 1;
        match bz.restart_bluetooth() {
            Ok(()) => {
                // Power comes back on in the next pass's radio step.
                self.power_failures = 0;
                self.adapter_error = None;
            }
            Err(Class::Denied) => {
                self.adapter_trip = Some(Trip::AdapterStuck);
                self.adapter_error = Some(Class::Denied);
                return;
            }
            Err(class) => self.adapter_error = Some(class),
        }
        self.wedge_passes = 0;
        if self.wedge_attempts >= BREAKER {
            self.adapter_trip = Some(Trip::AdapterStuck);
        } else {
            self.wedge_next = Some(now + backoff(self.wedge_attempts, &mut self.jitter));
        }
    }

    /// Discovery was asked for, and BlueZ forgot it (a restart does that).
    fn discovery_again(&self, bz: &dyn BlueZ) {
        if !self.leases.is_empty() && self.adapter.is_some_and(|a| a.powered && !a.discovering) {
            let _ = bz.start_discovery();
        }
    }

    // --- rungs a to d: one device ------------------------------------------

    fn device_pass(&mut self, bz: &dyn BlueZ, key: &str, now: Instant) {
        let Some(tracked) = self.devices.get(key) else {
            return;
        };
        if tracked.view.connected {
            if tracked.view.profile_ok() {
                if let Some(tracked) = self.devices.get_mut(key) {
                    tracked.repaired = false;
                    tracked.next_retry = None;
                }
            } else if tracked.repaired {
                // Already bounced this episode: the profile still has not come up.
                self.fail(key, Class::ProfileMissing, now);
            } else {
                self.repair_profile(bz, key, now);
            }
        } else {
            self.attempt_connect(bz, key, now);
        }
    }

    /// Rung a, with rung b's re-assertion first if the device has lost trust
    /// or been blocked.
    fn attempt_connect(&mut self, bz: &dyn BlueZ, key: &str, now: Instant) {
        let Some(tracked) = self.devices.get(key) else {
            return;
        };
        let addr = tracked.view.addr.clone();
        if !tracked.view.trusted || tracked.view.blocked {
            let asserted = bz
                .set_trusted(&addr, true)
                .and_then(|()| bz.set_blocked(&addr, false));
            if let Err(class) = asserted {
                self.fail(key, class, now);
                return;
            }
            if let Some(tracked) = self.devices.get_mut(key) {
                tracked.view.trusted = true;
                tracked.view.blocked = false;
            }
        }
        match bz.connect(&addr) {
            Ok(()) => self.succeed(key, now),
            Err(class) => self.fail(key, class, now),
        }
    }

    /// Rung c: bounce a connected audio device whose profile never came up.
    fn repair_profile(&mut self, bz: &dyn BlueZ, key: &str, now: Instant) {
        let Some(addr) = self.devices.get(key).map(|t| t.view.addr.clone()) else {
            return;
        };
        match bz.disconnect(&addr).and_then(|()| bz.connect(&addr)) {
            Ok(()) => {
                let delay = backoff(1, &mut self.jitter);
                if let Some(tracked) = self.devices.get_mut(key) {
                    tracked.repaired = true;
                    tracked.last_error = None;
                    tracked.next_retry = Some(now + delay);
                }
            }
            Err(class) => self.fail(key, class, now),
        }
    }

    fn succeed(&mut self, key: &str, now: Instant) {
        self.power_failures = 0;
        self.wedge_attempts = 0;
        let delay = backoff(1, &mut self.jitter);
        if let Some(tracked) = self.devices.get_mut(key) {
            tracked.attempts = 0;
            tracked.last_error = None;
            // If BlueZ has not reported the link yet, look again soon.
            tracked.next_retry = Some(now + delay);
        }
    }

    /// A ladder pass failed. Counts toward the breaker, except for the two
    /// failures a retry cannot fix: a stale bond and a refusal.
    fn fail(&mut self, key: &str, class: Class, now: Instant) {
        if class == Class::NotReady {
            self.power_failures += 1;
        }
        let Some(tracked) = self.devices.get_mut(key) else {
            return;
        };
        tracked.last_error = Some(class);
        match class {
            Class::StaleBond => tracked.trip = Some(Trip::StaleBond),
            Class::Rejected => tracked.trip = Some(Trip::Refused),
            // Not in the reading any more: nothing to heal until it reappears.
            Class::Gone => tracked.next_retry = Some(now + BASE),
            _ => {
                tracked.attempts += 1;
                if tracked.attempts >= BREAKER {
                    tracked.trip = Some(Trip::GaveUp);
                } else {
                    tracked.next_retry = Some(now + backoff(tracked.attempts, &mut self.jitter));
                }
            }
        }
    }

    /// Rung d's neighbour: a human's pairing. A stale bond goes first, because
    /// the human asked for exactly that, and the device is paired again once
    /// discovery finds it.
    fn pair(&mut self, bz: &dyn BlueZ, key: &str, now: Instant) {
        let stale = self
            .devices
            .get(key)
            .is_some_and(|t| t.trip == Some(Trip::StaleBond));
        if stale {
            if let Err(class) = bz.remove_device(key) {
                self.record(key, Err(class));
                return;
            }
            if let Some(tracked) = self.devices.get_mut(key) {
                tracked.present = false;
                tracked.wanted = true;
                tracked.clear_breaker();
            }
            self.repair = Some((key.to_owned(), now + REPAIR_WINDOW));
            self.lease(bz, REPAIR_HOLDER);
            return;
        }
        match pair_device(bz, key) {
            Ok(()) => self.paired_ok(key, now),
            Err(error) => self.record(key, Err(error.class())),
        }
    }

    /// Finish a forgotten device's re-pair if it has been found, or give up
    /// when its window closes.
    fn repairs(&mut self, bz: &dyn BlueZ, now: Instant) {
        let Some((addr, deadline)) = self.repair.clone() else {
            return;
        };
        let found = self.devices.get(&addr).is_some_and(|t| t.present);
        if found && self.powered() {
            self.repair = None;
            let result = pair_device(bz, &addr);
            self.release(bz, REPAIR_HOLDER);
            match result {
                Ok(()) => self.paired_ok(&addr, now),
                Err(error) => self.record(&addr, Err(error.class())),
            }
        } else if now >= deadline {
            self.repair = None;
            self.release(bz, REPAIR_HOLDER);
            self.record(&addr, Err(Class::Gone));
        }
    }

    /// A pairing that ended in a connect. The snapshot taken before it still
    /// says disconnected, so hold off this device's next pass for one backoff
    /// step; the next observation decides whether it needs healing.
    fn paired_ok(&mut self, key: &str, now: Instant) {
        if let Some(tracked) = self.devices.get_mut(key) {
            tracked.wanted = true;
            tracked.clear_breaker();
            tracked.next_retry = Some(now + BASE);
        }
    }

    fn record(&mut self, key: &str, result: Result<(), Class>) {
        if let Some(tracked) = self.devices.get_mut(key) {
            tracked.last_error = result.err();
        }
    }

    // --- discovery leases ----------------------------------------------------

    /// Hold discovery for `holder`. Discovery runs while any holder does and
    /// stops when the last one lets go. No timer: a lease lasts as long as its
    /// holder's bus name does.
    fn lease(&mut self, bz: &dyn BlueZ, holder: &str) {
        if self.leases.contains(holder) {
            return;
        }
        if self.leases.is_empty() {
            if let Err(class) = bz.start_discovery() {
                self.adapter_error = Some(class);
                return;
            }
        }
        self.leases.insert(holder.to_owned());
    }

    fn release(&mut self, bz: &dyn BlueZ, holder: &str) {
        if self.leases.remove(holder) && self.leases.is_empty() {
            let _ = bz.stop_discovery();
        }
    }

    // --- words -------------------------------------------------------------

    fn adapter_words(&self) -> Words {
        if let Some(trip) = self.adapter_trip {
            let (reason, action) = trip.words();
            return (Health::NeedsYou, reason.into(), action.into());
        }
        if !self.reachable {
            return if self.hci_present {
                let e = explain(Class::BusDown, BtKind::Other, "");
                (Health::Healing, e.sentence.into(), e.action.into())
            } else {
                (Health::Ok, String::new(), String::new())
            };
        }
        match self.adapter {
            None if self.hci_present => (
                Health::Healing,
                "Looking for the Bluetooth adapter.".into(),
                String::new(),
            ),
            None => (Health::Ok, "No Bluetooth adapter.".into(), String::new()),
            Some(adapter) if !adapter.powered => {
                if self.want_power && self.power_failures > 0 {
                    let e = explain(Class::NotReady, BtKind::Other, "");
                    (Health::Healing, e.sentence.into(), e.action.into())
                } else {
                    (Health::Ok, "Bluetooth is off.".into(), String::new())
                }
            }
            Some(_) => match self.adapter_error {
                Some(class) => {
                    let e = explain(class, BtKind::Other, "");
                    (Health::Ok, e.sentence.into(), e.action.into())
                }
                None => (Health::Ok, String::new(), String::new()),
            },
        }
    }

    fn device_words(&self, tracked: &Tracked) -> Words {
        let view = &tracked.view;
        let name = view.name.as_deref().unwrap_or("");
        if let Some(trip) = tracked.trip {
            let (reason, action) = trip.words();
            return (Health::NeedsYou, reason.into(), action.into());
        }
        if !self.powered() && tracked.wanted {
            let reason = if self.adapter.is_some() {
                "Bluetooth is off."
            } else {
                "Bluetooth is not available."
            };
            return (Health::Ok, reason.into(), String::new());
        }
        if let Some(class) = tracked.last_error {
            let e = explain(class, view.kind, name);
            let health = if tracked.attempts > 0 {
                Health::Healing
            } else {
                Health::Ok
            };
            return (health, e.sentence.into(), e.action.into());
        }
        if view.connected && tracked.repaired && !view.profile_ok() {
            return (
                Health::Healing,
                "Repairing the audio connection.".into(),
                String::new(),
            );
        }
        if tracked.wanted && !view.connected {
            return if tracked.attempts > 0 {
                (Health::Healing, "Reconnecting.".into(), String::new())
            } else {
                (Health::Connecting, "Connecting.".into(), String::new())
            };
        }
        (Health::Ok, String::new(), String::new())
    }
}

#[cfg(test)]
mod tests {
    use super::super::fake::Fake;
    use super::super::state::canonical;
    use super::*;

    const A: &str = "AA:BB:CC:DD:EE:01";
    const B: &str = "AA:BB:CC:DD:EE:02";

    fn device(addr: &str) -> DeviceView {
        DeviceView {
            addr: addr.into(),
            name: Some("Speaker".into()),
            kind: BtKind::Other,
            paired: true,
            trusted: true,
            blocked: false,
            connected: false,
            services_resolved: true,
            audio_profile: false,
            battery: None,
        }
    }

    fn audio(addr: &str) -> DeviceView {
        DeviceView {
            kind: BtKind::Audio,
            audio_profile: true,
            ..device(addr)
        }
    }

    fn reading(devices: Vec<DeviceView>) -> Result<Snapshot, Class> {
        Ok(Snapshot {
            adapter: Some(AdapterView {
                powered: true,
                discovering: false,
            }),
            devices,
        })
    }

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// A healer that has read `devices` once, with the radio on.
    fn healed(bz: &Fake, devices: Vec<DeviceView>, now: Instant) -> Healer {
        bz.set(reading(devices.clone()));
        let mut healer = Healer::new(7);
        healer.observe(reading(devices), true, now);
        healer
    }

    fn connect(healer: &mut Healer, bz: &Fake, addr: &str, now: Instant) {
        healer.command(bz, ":1.9", Command::Connect(addr.into()), now);
    }

    #[test]
    fn a_connect_is_retried_with_backoff_until_it_works() {
        let t0 = Instant::now();
        let bz = Fake::default();
        bz.script("connect", [Err(Class::Transient), Err(Class::Transient), Ok(())]);
        let mut healer = healed(&bz, vec![device(A)], t0);

        connect(&mut healer, &bz, A, t0);
        assert_eq!(bz.count("connect"), 1);
        healer.tick(&bz, t0 + secs(10));
        assert_eq!(bz.count("connect"), 2);
        healer.tick(&bz, t0 + secs(20));
        assert_eq!(bz.count("connect"), 3);
        // BlueZ now reports the link, and nothing is due any more.
        healer.observe(
            reading(vec![DeviceView {
                connected: true,
                ..device(A)
            }]),
            true,
            t0 + secs(21),
        );
        healer.tick(&bz, t0 + secs(30));
        assert_eq!(bz.count("connect"), 3);
        assert_eq!(healer.view().devices[0].health, Health::Ok);
    }

    #[test]
    fn a_failed_pass_waits_out_its_backoff() {
        let t0 = Instant::now();
        let bz = Fake::default();
        bz.script("connect", [Err(Class::Transient), Ok(())]);
        let mut healer = healed(&bz, vec![device(A)], t0);

        connect(&mut healer, &bz, A, t0);
        healer.tick(&bz, t0);
        assert_eq!(bz.count("connect"), 1, "not due yet");
    }

    #[test]
    fn a_run_of_failed_passes_trips_the_breaker_and_only_a_human_clears_it() {
        let t0 = Instant::now();
        let bz = Fake::default();
        bz.script("connect", [Err(Class::Transient); BREAKER as usize]);
        let mut healer = healed(&bz, vec![device(A)], t0);

        connect(&mut healer, &bz, A, t0);
        for n in 1..BREAKER as u64 {
            healer.tick(&bz, t0 + secs(100 * n));
        }
        assert_eq!(bz.count("connect"), BREAKER as usize);
        let state = healer.view();
        assert_eq!(state.devices[0].health, Health::NeedsYou);
        assert_eq!(state.devices[0].action, "Try again");

        healer.tick(&bz, t0 + secs(10_000));
        assert_eq!(
            bz.count("connect"),
            BREAKER as usize,
            "a tripped device is not retried"
        );

        healer.command(&bz, ":1.9", Command::Retry(A.into()), t0 + secs(10_001));
        assert_eq!(bz.count("connect"), BREAKER as usize + 1);
        assert_ne!(healer.view().devices[0].health, Health::NeedsYou);
    }

    #[test]
    fn a_device_coming_back_resets_the_breaker() {
        let t0 = Instant::now();
        let bz = Fake::default();
        bz.script("connect", [Err(Class::Transient); BREAKER as usize]);
        let mut healer = healed(&bz, vec![device(A)], t0);
        connect(&mut healer, &bz, A, t0);
        for n in 1..BREAKER as u64 {
            healer.tick(&bz, t0 + secs(100 * n));
        }
        assert_eq!(healer.view().devices[0].health, Health::NeedsYou);

        healer.observe(reading(vec![]), true, t0 + secs(500));
        healer.observe(reading(vec![device(A)]), true, t0 + secs(510));
        assert_ne!(healer.view().devices[0].health, Health::NeedsYou);
        healer.tick(&bz, t0 + secs(520));
        assert_eq!(
            bz.count("connect"),
            BREAKER as usize + 1,
            "back in range: retried"
        );
    }

    #[test]
    fn a_stale_bond_is_reported_and_never_deleted() {
        let t0 = Instant::now();
        let bz = Fake::default();
        bz.script("connect", [Err(Class::StaleBond)]);
        let mut healer = healed(&bz, vec![device(A)], t0);

        connect(&mut healer, &bz, A, t0);
        healer.tick(&bz, t0 + secs(10_000));
        assert_eq!(bz.count("connect"), 1);
        assert_eq!(bz.count("remove_device"), 0, "never silently deleted");
        let state = healer.view();
        assert_eq!(state.devices[0].health, Health::NeedsYou);
        assert_eq!(state.devices[0].action, "Pair again");
    }

    #[test]
    fn a_wedged_radio_is_unblocked_then_restarted() {
        let t0 = Instant::now();
        let bz = Fake::default();
        let mut healer = Healer::new(7);
        // BlueZ does not answer, and a controller is present.
        for n in 0..WEDGE as u64 {
            healer.observe(Err(Class::BusDown), true, t0 + secs(30 * n));
            healer.tick(&bz, t0 + secs(30 * n));
        }
        assert_eq!(bz.count("unblock_rfkill"), 1);
        assert_eq!(bz.count("restart_bluetooth"), 1);
        assert!(
            bz.position("unblock_rfkill") < bz.position("restart_bluetooth"),
            "unblock before restart"
        );
    }

    #[test]
    fn no_wedge_without_a_controller() {
        let t0 = Instant::now();
        let bz = Fake::default();
        let mut healer = Healer::new(7);
        for n in 0..(WEDGE as u64 + 2) {
            healer.observe(Err(Class::BusDown), false, t0 + secs(30 * n));
            healer.tick(&bz, t0 + secs(30 * n));
        }
        assert_eq!(bz.count("restart_bluetooth"), 0);
        assert_eq!(healer.view().adapter.health, Health::Ok);
    }

    #[test]
    fn a_denied_restart_leaves_the_adapter_stuck_and_says_so() {
        let t0 = Instant::now();
        let bz = Fake::default();
        bz.script("restart_bluetooth", [Err(Class::Denied)]);
        let mut healer = Healer::new(7);
        for n in 0..WEDGE as u64 {
            healer.observe(Err(Class::BusDown), true, t0 + secs(30 * n));
            healer.tick(&bz, t0 + secs(30 * n));
        }
        let adapter = healer.view().adapter;
        assert_eq!(adapter.health, Health::NeedsYou);
        assert_eq!(adapter.action, "Restart the computer");

        healer.observe(Err(Class::BusDown), true, t0 + secs(10_000));
        healer.tick(&bz, t0 + secs(10_000));
        assert_eq!(bz.count("restart_bluetooth"), 1, "stuck means no more restarts");
    }

    #[test]
    fn a_restart_that_never_helps_is_bounded_by_the_breaker() {
        let t0 = Instant::now();
        let bz = Fake::default();
        let mut healer = Healer::new(7);
        for n in 0..2_000u64 {
            healer.observe(Err(Class::BusDown), true, t0 + secs(n));
            healer.tick(&bz, t0 + secs(n));
        }
        assert_eq!(bz.count("restart_bluetooth"), BREAKER as usize);
        assert_eq!(healer.view().adapter.health, Health::NeedsYou);
    }

    #[test]
    fn an_adapter_left_on_is_powered_back_on_but_not_after_the_human_turns_it_off() {
        let t0 = Instant::now();
        let bz = Fake::default();
        let off = Ok(Snapshot {
            adapter: Some(AdapterView {
                powered: false,
                discovering: false,
            }),
            devices: vec![],
        });
        let mut healer = Healer::new(7);
        healer.observe(off.clone(), true, t0);
        healer.tick(&bz, t0);
        assert_eq!(bz.count("set_powered"), 1);

        healer.command(&bz, ":1.9", Command::SetPowered(false), t0 + secs(1));
        healer.observe(off, true, t0 + secs(2));
        healer.tick(&bz, t0 + secs(2));
        assert_eq!(bz.count("set_powered"), 2, "only the human's own call");
        assert_eq!(bz.count("restart_bluetooth"), 0);
    }

    #[test]
    fn not_ready_powers_the_radio_on_and_then_the_connect_succeeds() {
        let t0 = Instant::now();
        let bz = Fake::default();
        bz.script("connect", [Err(Class::NotReady)]);
        let off = Ok(Snapshot {
            adapter: Some(AdapterView {
                powered: false,
                discovering: false,
            }),
            devices: vec![device(A)],
        });
        let mut healer = Healer::new(7);
        healer.observe(off.clone(), true, t0);
        connect(&mut healer, &bz, A, t0);
        assert_eq!(bz.count("connect"), 1);

        healer.observe(off, true, t0 + secs(1));
        healer.tick(&bz, t0 + secs(10));
        assert_eq!(bz.count("set_powered"), 1, "rung b powers the radio");

        healer.observe(reading(vec![device(A)]), true, t0 + secs(11));
        healer.tick(&bz, t0 + secs(20));
        assert_eq!(bz.count("connect"), 2, "and the ladder connects");
    }

    #[test]
    fn an_untrusted_device_is_trusted_again_before_its_connect() {
        let t0 = Instant::now();
        let bz = Fake::default();
        let untrusted = DeviceView {
            trusted: false,
            ..device(A)
        };
        let mut healer = healed(&bz, vec![untrusted], t0);
        connect(&mut healer, &bz, A, t0);
        assert_eq!(bz.count("set_trusted"), 1);
        assert_eq!(bz.count("set_blocked"), 1);
        assert_eq!(bz.count("connect"), 1);
        assert!(bz.position("set_trusted") < bz.position("connect"));
    }

    #[test]
    fn an_audio_device_with_no_profile_is_bounced_once() {
        let t0 = Instant::now();
        let bz = Fake::default();
        let half_up = DeviceView {
            connected: true,
            services_resolved: false,
            ..audio(A)
        };
        let mut healer = healed(&bz, vec![half_up.clone()], t0);
        // Seen connected: the human wants it, and the ladder notices the profile.
        healer.tick(&bz, t0);
        assert_eq!(bz.count("disconnect"), 1);
        assert_eq!(bz.count("connect"), 1);

        healer.tick(&bz, t0 + secs(10));
        healer.tick(&bz, t0 + secs(20));
        assert_eq!(bz.count("disconnect"), 1, "once per episode");
        assert_eq!(bz.count("connect"), 1, "the bounce's own connect, and no more");
        assert_eq!(healer.view().devices[0].health, Health::Healing);
    }

    #[test]
    fn a_profile_that_comes_up_clears_the_bounce() {
        let t0 = Instant::now();
        let bz = Fake::default();
        let half_up = DeviceView {
            connected: true,
            services_resolved: false,
            ..audio(A)
        };
        let mut healer = healed(&bz, vec![half_up], t0);
        healer.tick(&bz, t0);
        let healthy = DeviceView {
            connected: true,
            ..audio(A)
        };
        healer.observe(reading(vec![healthy]), true, t0 + secs(5));
        healer.tick(&bz, t0 + secs(10));
        assert_eq!(bz.count("disconnect"), 1);
        assert_eq!(healer.view().devices[0].health, Health::Ok);
    }

    #[test]
    fn resume_retries_every_wanted_device_at_once() {
        let t0 = Instant::now();
        let bz = Fake::default();
        bz.script("connect", [Err(Class::Transient), Ok(())]);
        let mut healer = healed(&bz, vec![device(A)], t0);
        connect(&mut healer, &bz, A, t0);
        healer.resume(t0 + secs(1));
        healer.tick(&bz, t0 + secs(1));
        assert_eq!(bz.count("connect"), 2, "resume ignores the backoff");
    }

    #[test]
    fn a_dropped_connection_that_the_human_wants_comes_back_soon() {
        let t0 = Instant::now();
        let bz = Fake::default();
        let connected = DeviceView {
            connected: true,
            ..device(A)
        };
        let mut healer = healed(&bz, vec![connected], t0);
        healer.observe(reading(vec![device(A)]), true, t0 + secs(100));
        healer.tick(&bz, t0 + secs(103));
        assert_eq!(bz.count("connect"), 1);
    }

    #[test]
    fn a_human_disconnect_is_never_healed() {
        let t0 = Instant::now();
        let bz = Fake::default();
        let connected = DeviceView {
            connected: true,
            ..device(A)
        };
        let mut healer = healed(&bz, vec![connected.clone()], t0);
        healer.command(&bz, ":1.9", Command::Disconnect(A.into()), t0 + secs(1));
        // BlueZ's reading lags the disconnect: still connected, then not.
        healer.observe(reading(vec![connected]), true, t0 + secs(2));
        healer.observe(reading(vec![device(A)]), true, t0 + secs(3));
        healer.tick(&bz, t0 + secs(10_000));
        assert_eq!(bz.count("connect"), 0);
    }

    #[test]
    fn a_bounce_that_drops_the_link_does_not_reset_the_breaker() {
        let t0 = Instant::now();
        let bz = Fake::default();
        // The bounce's disconnect succeeds and its reconnect keeps failing.
        bz.script("connect", [Err(Class::Transient); 6]);
        let half_up = DeviceView {
            connected: true,
            services_resolved: false,
            ..audio(A)
        };
        let mut healer = healed(&bz, vec![half_up], t0);
        healer.tick(&bz, t0);
        assert_eq!(bz.count("connect"), 1, "the bounce's reconnect failed");
        for n in 1..10u64 {
            // Each reading shows the link dropped, as the bounce itself makes it.
            healer.observe(reading(vec![audio(A)]), true, t0 + secs(30 * n));
            healer.tick(&bz, t0 + secs(30 * n));
        }
        assert_eq!(healer.view().devices[0].health, Health::NeedsYou);
    }

    #[test]
    fn a_connected_device_with_a_good_profile_never_asks_for_a_wakeup() {
        let t0 = Instant::now();
        let bz = Fake::default();
        let connected = DeviceView {
            connected: true,
            ..device(A)
        };
        let mut healer = healed(&bz, vec![connected], t0);
        healer.tick(&bz, t0);
        assert_eq!(healer.next_wakeup(), None);
    }

    #[test]
    fn a_failing_device_never_asks_for_a_wakeup_in_the_past() {
        let t0 = Instant::now();
        let bz = Fake::default();
        bz.script("connect", [Err(Class::Transient)]);
        let mut healer = healed(&bz, vec![device(A)], t0);
        connect(&mut healer, &bz, A, t0);
        let now = t0 + secs(1);
        if let Some(at) = healer.next_wakeup() {
            assert!(at > now, "a past wakeup would spin the core");
        }
    }

    #[test]
    fn a_forgotten_device_is_repaired_once_discovery_finds_it_again() {
        let t0 = Instant::now();
        let bz = Fake::default();
        bz.script("connect", [Err(Class::StaleBond)]);
        let mut healer = healed(&bz, vec![device(A)], t0);
        connect(&mut healer, &bz, A, t0);

        healer.command(&bz, ":1.9", Command::Pair(A.into()), t0 + secs(1));
        assert_eq!(
            bz.count("remove_device"),
            1,
            "the one-tap re-pair removes the bond"
        );
        assert_eq!(bz.count("start_discovery"), 1, "and listens for the device");
        assert_eq!(bz.count("pair"), 0, "but cannot pair a device it does not see");

        healer.observe(reading(vec![]), true, t0 + secs(2));
        healer.tick(&bz, t0 + secs(3));
        assert_eq!(bz.count("pair"), 0);

        // A forgotten bond comes back unpaired and untrusted.
        let found = DeviceView {
            paired: false,
            trusted: false,
            ..device(A)
        };
        bz.set(reading(vec![found.clone()]));
        healer.observe(reading(vec![found]), true, t0 + secs(4));
        healer.tick(&bz, t0 + secs(5));
        assert_eq!(bz.count("pair"), 1);
        assert_eq!(bz.count("connect"), 2, "pairing ends with a connect");
        assert_eq!(
            bz.count("stop_discovery"),
            1,
            "the repair lease ends with the pairing"
        );
        assert_eq!(healer.view().devices[0].health, Health::Connecting);
    }

    #[test]
    fn a_repair_gives_up_when_the_device_never_comes_back() {
        let t0 = Instant::now();
        let bz = Fake::default();
        bz.script("connect", [Err(Class::StaleBond)]);
        let mut healer = healed(&bz, vec![device(A)], t0);
        connect(&mut healer, &bz, A, t0);
        healer.command(&bz, ":1.9", Command::Pair(A.into()), t0 + secs(1));
        healer.observe(reading(vec![]), true, t0 + secs(2));
        healer.tick(&bz, t0 + secs(2) + REPAIR_WINDOW);
        assert_eq!(bz.count("stop_discovery"), 1);
        assert_eq!(bz.count("pair"), 0);
    }

    #[test]
    fn discovery_is_held_while_any_client_leases_it() {
        let t0 = Instant::now();
        let bz = Fake::default();
        let mut healer = healed(&bz, vec![], t0);
        healer.command(&bz, ":1.1", Command::StartDiscovery, t0);
        healer.command(&bz, ":1.2", Command::StartDiscovery, t0);
        assert_eq!(
            bz.count("start_discovery"),
            1,
            "one radio scan, however many holders"
        );

        healer.command(&bz, ":1.1", Command::StopDiscovery, t0 + secs(1));
        assert_eq!(bz.count("stop_discovery"), 0, "another client still holds it");

        healer.client_gone(&bz, ":1.2");
        assert_eq!(
            bz.count("stop_discovery"),
            1,
            "the last lease going ends the scan"
        );
    }

    #[test]
    fn a_lease_never_times_out_on_its_own() {
        let t0 = Instant::now();
        let bz = Fake::default();
        let mut healer = healed(&bz, vec![], t0);
        healer.command(&bz, ":1.1", Command::StartDiscovery, t0);
        healer.tick(&bz, t0 + secs(3_600));
        assert_eq!(bz.count("stop_discovery"), 0);
    }

    #[test]
    fn a_restarted_bluez_gets_discovery_back_for_its_holders() {
        let t0 = Instant::now();
        let bz = Fake::default();
        let mut healer = healed(&bz, vec![], t0);
        healer.command(&bz, ":1.1", Command::StartDiscovery, t0);
        // BlueZ came back and does not know it is discovering.
        healer.tick(&bz, t0 + secs(5));
        assert_eq!(bz.count("start_discovery"), 2);
    }

    #[test]
    fn an_unnamed_stranger_is_not_in_the_picture() {
        let t0 = Instant::now();
        let bz = Fake::default();
        let stranger = DeviceView {
            name: None,
            paired: false,
            ..device(B)
        };
        let healer = healed(&bz, vec![stranger], t0);
        assert!(healer.view().devices.is_empty());
    }

    #[test]
    fn the_picture_lists_connected_then_paired_then_by_name() {
        let t0 = Instant::now();
        let bz = Fake::default();
        let zed = DeviceView {
            name: Some("zed".into()),
            ..device(A)
        };
        let amp = DeviceView {
            name: Some("Amp".into()),
            connected: true,
            ..device(B)
        };
        let healer = healed(&bz, vec![zed, amp], t0);
        let names: Vec<String> = healer.view().devices.into_iter().map(|d| d.name).collect();
        assert_eq!(names, ["Amp", "zed"]);
    }

    #[test]
    fn the_wire_key_is_the_canonical_address() {
        assert_eq!(canonical(A).as_deref(), Some(A));
    }

    #[test]
    fn backoff_grows_and_never_passes_the_cap() {
        let mut jitter = Jitter::new(99);
        let mut previous_floor = 0u64;
        for attempt in 1..=40 {
            for _ in 0..50 {
                let wait = backoff(attempt, &mut jitter);
                assert!(wait <= CAP, "attempt {attempt}: {wait:?}");
                assert!(wait >= Duration::from_millis(1), "attempt {attempt}");
            }
            let doubled = (BASE.as_millis() as u64) << attempt.saturating_sub(1).min(20);
            let floor = doubled.min(CAP.as_millis() as u64) * 75 / 100;
            assert!(floor >= previous_floor, "the floor only rises");
            previous_floor = floor;
        }
    }

    #[test]
    fn backoff_stays_inside_its_jitter_band() {
        let mut jitter = Jitter::new(5);
        for _ in 0..200 {
            let first = backoff(1, &mut jitter).as_millis();
            assert!((1_500..=2_500).contains(&first), "{first}");
            let third = backoff(3, &mut jitter).as_millis();
            assert!((6_000..=10_000).contains(&third), "{third}");
        }
    }

    #[test]
    fn a_zero_seed_still_draws() {
        let mut jitter = Jitter::new(0);
        assert_ne!(jitter.draw(), 0);
    }
}
