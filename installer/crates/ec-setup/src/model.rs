// SPDX-License-Identifier: AGPL-3.0-only
//! The wizard as a pure state machine (D-07 §4).
//!
//! [`Model::update`] takes a [`Message`], changes the model and returns the
//! [`Effect`]s the outside world has to perform. It never touches the
//! filesystem, the network, the socket or the clock, so step order, gating,
//! back and next, "Apply is disabled until the disk's name is typed" and "the
//! password is gone once it has been sent" are all ordinary unit tests. The iced
//! glue ([`crate::app`]) and the test driver ([`crate::exec`]) are the only two
//! things that run effects.
//!
//! The password lives in a [`Secret`]: a `Zeroizing` buffer with a redacted
//! `Debug`, so a stray `{:?}` of a message or the model cannot print it. It
//! leaves the model exactly once, inside [`Effect::Apply`], and both buffers
//! that held it are empty afterwards.

use crate::choices::{self, BarPosition, Blur, Choices, ColorScheme, Mode, Tiling};
use crate::config::{self, WriteError};
use crate::data::{self, Layout, LANGUAGES};
use crate::helper::HelperEvent;
use crate::net::Snapshot;
use ec_setup_plan::{
    check_passphrase, check_password, recovery_key_from, suggest_hostname, valid_by_id, valid_hostname,
    valid_recovery_key, valid_username, Disk, Plan, Profile, Progress, Request, Stage, MIN_PASSPHRASE_CHARS,
    MIN_PASSWORD_CHARS,
};
use serde_json::{json, Value};
use std::fmt;
use zeroize::{Zeroize, Zeroizing};

/// Text-input ids the view sets and effects may focus.
pub mod ids {
    pub const KB_TEST: &str = "kb-test";
    pub const KB_FILTER: &str = "kb-filter";
    pub const ZONE_SEARCH: &str = "zone-search";
    pub const PASSPHRASE: &str = "passphrase";
    /// The disk-encryption passphrase, typed twice (not the Wi-Fi one above).
    pub const DISK_PASS: &str = "disk-pass";
    pub const DISK_PASS2: &str = "disk-pass2";
    pub const HOSTNAME: &str = "hostname";
    pub const USERNAME: &str = "username";
    pub const PASSWORD: &str = "password";
    pub const PASSWORD2: &str = "password2";
    pub const CONFIRM: &str = "confirm";
}

/// The screens of the install flow, in order. `number` is D-07 §4's own number:
/// steps 11 and 12 are not built yet, which is why the numbers jump. The
/// keyboard screen is D-07's step 1 shown on its own, and layout is split from
/// appearance (step 10), so each pair shares a number; the wizard asks layout
/// before components, which is not D-07's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Welcome,
    Language,
    Keyboard,
    Timezone,
    Network,
    Disk,
    /// Only when disk encryption is ticked; skipped otherwise.
    Passphrase,
    Identity,
    Profile,
    Mode,
    Layout,
    Components,
    Appearance,
    Apps,
    Review,
    Install,
}

impl Step {
    pub const ALL: [Step; 16] = [
        Step::Welcome,
        Step::Language,
        Step::Keyboard,
        Step::Timezone,
        Step::Network,
        Step::Disk,
        Step::Passphrase,
        Step::Identity,
        Step::Profile,
        Step::Mode,
        Step::Layout,
        Step::Components,
        Step::Appearance,
        Step::Apps,
        Step::Review,
        Step::Install,
    ];

    pub fn number(self) -> u8 {
        match self {
            Step::Welcome => 0,
            Step::Language | Step::Keyboard => 1,
            Step::Timezone => 2,
            Step::Network => 3,
            Step::Disk | Step::Passphrase => 4,
            Step::Identity => 5,
            Step::Profile => 6,
            Step::Mode => 7,
            Step::Components => 8,
            Step::Apps => 9,
            Step::Layout | Step::Appearance => 10,
            Step::Review => 13,
            Step::Install => 14,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Step::Welcome => "Welcome",
            Step::Language => "Language",
            Step::Keyboard => "Keyboard",
            Step::Timezone => "Time zone",
            Step::Network => "Network",
            Step::Disk => "Disk",
            Step::Passphrase => "Passphrase",
            Step::Identity => "Identity",
            Step::Profile => "Profile",
            Step::Mode => "Mode",
            Step::Layout => "Layout",
            Step::Components => "Components",
            Step::Appearance => "Appearance",
            Step::Apps => "Apps",
            Step::Review => "Review",
            Step::Install => "Install",
        }
    }

    /// How many steps the progress indicator counts: everything between the
    /// welcome and the install itself, and the passphrase step only when
    /// encryption is on.
    pub fn counted(encrypt: bool) -> usize {
        if encrypt {
            14
        } else {
            13
        }
    }

    /// 1-based place among the steps that are active, or `None` on the welcome,
    /// while installing, and on the passphrase step when it is skipped.
    pub fn position(self, encrypt: bool) -> Option<usize> {
        match self {
            Step::Welcome | Step::Install => None,
            Step::Passphrase if !encrypt => None,
            s if !encrypt && s.index() > Step::Passphrase.index() => Some(s.index() - 1),
            s => Some(s.index()),
        }
    }

    pub fn index(self) -> usize {
        Step::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }

    /// The step after this one. The passphrase step is only there when
    /// `encrypt` is on; prefer [`Model::next_step`].
    pub fn next(self, encrypt: bool) -> Option<Step> {
        Step::ALL
            .get(self.index() + 1..)?
            .iter()
            .copied()
            .find(|s| encrypt || *s != Step::Passphrase)
    }

    /// The step before this one; see [`Step::next`].
    pub fn prev(self, encrypt: bool) -> Option<Step> {
        Step::ALL[..self.index()]
            .iter()
            .rev()
            .copied()
            .find(|s| encrypt || *s != Step::Passphrase)
    }
}

/// A secret string. Zeroed on drop, redacted in `Debug`, never `Display`.
#[derive(Clone, Default)]
pub struct Secret(Zeroizing<String>);

impl Secret {
    pub fn new(s: String) -> Secret {
        Secret(Zeroizing::new(s))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Overwrite the bytes, then empty the buffer.
    pub fn clear(&mut self) {
        self.0.zeroize();
    }

    /// Hand the buffer to a new owner that will wipe it; leave this one empty.
    pub fn take(&mut self) -> Zeroizing<String> {
        Zeroizing::new(std::mem::take(&mut *self.0))
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// A value fetched off the UI thread.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Load<T> {
    #[default]
    Idle,
    Loading,
    Ready(T),
    Failed(String),
}

/// Whether the keyboard layout reached the running compositor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum KbLive {
    #[default]
    Idle,
    Live,
    /// No control socket: the choice is kept and applies to the target only.
    Offline,
    /// The compositor refused the value (COMP-13 §1.4 validation).
    Refused,
}

/// The clock at the chosen zone, as `date` reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZoneClock {
    pub time: String,
    pub offset: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Running,
    Done,
    Failed,
}

/// The install stages the progress screen lists, in the helper's order.
pub const STAGE_ORDER: [Stage; 10] = [
    Stage::Preflight,
    Stage::Confirm,
    Stage::Partition,
    Stage::Pacstrap,
    Stage::Configure,
    Stage::Bootloader,
    Stage::User,
    Stage::Seed,
    Stage::Units,
    Stage::Done,
];

pub fn stage_rank(s: Stage) -> usize {
    match s {
        Stage::Validate => 0,
        other => STAGE_ORDER.iter().position(|x| *x == other).map_or(0, |i| i + 1),
    }
}

/// D-07 §8: everything up to and including `Confirm` can fail with the disk
/// untouched.
pub fn touched_disk(s: Stage) -> bool {
    stage_rank(s) > stage_rank(Stage::Confirm)
}

#[derive(Clone, Debug)]
pub struct Install {
    pub phase: Phase,
    pub pct: u8,
    pub stage: Option<Stage>,
    /// The helper's short fixed-vocabulary message for the latest event.
    pub note: String,
    pub failed_at: Option<Stage>,
    /// `Some(err)` when the restart was refused.
    pub restart_error: Option<String>,
    pub restarting: bool,
    /// Whole seconds since Apply, counted by [`Message::Tick`]. Liveness for a
    /// stage that reports once and then works for minutes (pacstrap).
    pub elapsed: u32,
    /// Whole seconds since the helper last reported anything.
    pub quiet: u32,
    /// What shim's MokManager asks for on the first boot (ADR 0139); sent with
    /// the closing line and shown on the Done screen.
    pub enroll_code: Option<String>,
}

impl Install {
    fn idle() -> Install {
        Install {
            phase: Phase::Idle,
            pct: 0,
            stage: None,
            note: String::new(),
            failed_at: None,
            restart_error: None,
            restarting: false,
            elapsed: 0,
            quiet: 0,
            enroll_code: None,
        }
    }
}

/// Everything the model needs from the machine before it is built.
#[derive(Clone, Debug)]
pub struct Inputs {
    pub layouts: Vec<Layout>,
    pub keymaps: Vec<String>,
    /// NetworkManager already holds a saved Wi-Fi connection.
    pub saved_wifi: bool,
    pub zones: Vec<String>,
    pub zone_index: Vec<data::ZoneEntry>,
    pub default_zone: Option<String>,
    pub reduced_motion: bool,
    pub version: String,
    pub fake: bool,
    /// The machine's model as a hostname part (`ec_setup_plan::model_slug`).
    pub machine: Option<String>,
    /// Random hex for `eclipse-<suffix>` when there is no usable model.
    pub host_suffix: String,
}

impl Inputs {
    /// The machine's own lists.
    pub fn detect(reduced_motion: bool, fake: bool) -> Inputs {
        let zones = data::load_zones();
        Inputs {
            default_zone: data::current_zone(&zones),
            zone_index: data::load_zone_index(&zones),
            layouts: data::load_layouts(),
            keymaps: data::load_keymaps(),
            saved_wifi: data::has_saved_wifi(),
            zones,
            reduced_motion,
            version: env!("CARGO_PKG_VERSION").to_owned(),
            fake,
            machine: data::machine_model(),
            host_suffix: data::host_suffix(),
        }
    }

    /// Fixed lists, no filesystem: tests and screenshots.
    pub fn builtin(fake: bool) -> Inputs {
        Inputs {
            layouts: data::builtin_layouts(),
            keymaps: data::builtin_keymaps(),
            saved_wifi: false,
            zone_index: data::build_index(&data::builtin_zones(), "", ""),
            zones: data::builtin_zones(),
            default_zone: Some("Europe/Berlin".into()),
            reduced_motion: false,
            version: env!("CARGO_PKG_VERSION").to_owned(),
            fake,
            machine: Some("framework".into()),
            host_suffix: "7f3a".into(),
        }
    }
}

/// A key the wizard handles itself, when no text field wants it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Enter,
    Escape,
    Up,
    Down,
    Tab,
    BackTab,
}

#[derive(Clone, Debug)]
pub enum Message {
    /// Step 0's hand-off: `ec_welcome::Message::Begin`.
    Begin,
    Next,
    Back,
    Key(Key),

    /// The step's "More options" disclosure, open or shut.
    More(bool),
    Language(usize),
    Layout(String),
    Variant(Option<String>),
    /// The console keymap the installed system boots with.
    Keymap(String),
    CarryNetwork(bool),
    KbFilter(String),
    /// Enter in the layout filter: choose the first layout it shows and move
    /// to the test field; with nothing typed, it is Enter like any other.
    KbFilterSubmit,
    KbTest(String),
    ConfigResult(&'static str, Result<(), WriteError>),

    /// What is typed in the time-zone search box.
    ZoneQuery(String),
    Zone(String),
    ZoneClock(String, Option<ZoneClock>),

    NetScanned(Snapshot),
    Rescan,
    SelectAp(String),
    Passphrase(Secret),
    Join,
    Joined(bool),

    DisksLoaded(Result<Vec<Disk>, String>),
    ReloadDisks,
    SelectDisk(String),

    Hostname(String),
    Username(String),
    Password(Secret),
    Password2(Secret),

    /// The Disk step's "Encrypt this disk" tick.
    ToggleEncrypt(bool),
    /// The disk passphrase, and the same typed again.
    DiskPass(Secret),
    DiskPass2(Secret),
    /// "I have saved this key" on Review.
    RecoverySaved(bool),

    Profile(Profile),
    SetMode(Mode),
    SetTiling(Tiling),
    /// Slot index into [`choices::SLOTS`] and one of that slot's choices.
    SetSlot(usize, &'static str),
    SetRounded(bool),
    SetBlur(Blur),
    SetAnimations(bool),
    SetBarPosition(BarPosition),
    SetColorScheme(ColorScheme),
    /// Tick or untick an application, by index into [`choices::APPS`].
    ToggleApp(usize),

    Confirm(String),
    Apply,

    Helper(HelperEvent),
    /// One second of wall clock, only while the install runs.
    Tick,
    Restart,
    Restarted(Result<(), String>),

    /// Nothing to do: a focus task with no target.
    Noop,
}

/// What the outside world has to do. Deliberately not `Clone`, and `Debug` is
/// written by hand: [`Effect::Apply`] and [`Effect::NetJoin`] carry secrets.
pub enum Effect {
    /// One `set_config_value` through [`crate::config::Writer`].
    Config {
        key: &'static str,
        value: Value,
    },
    LoadDisks,
    ReadClock(String),
    NetScan,
    NetJoin {
        ssid: String,
        secure: bool,
        passphrase: Zeroizing<String>,
    },
    Apply(Box<Request>),
    Reboot,
    Focus(&'static str),
    FocusNext,
    FocusPrev,
}

impl fmt::Debug for Effect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Effect::Config { key, .. } => write!(f, "Config({key})"),
            Effect::LoadDisks => f.write_str("LoadDisks"),
            Effect::ReadClock(z) => write!(f, "ReadClock({z})"),
            Effect::NetScan => f.write_str("NetScan"),
            Effect::NetJoin { ssid, .. } => write!(f, "NetJoin({ssid}, ..)"),
            Effect::Apply(_) => f.write_str("Apply(..)"),
            Effect::Reboot => f.write_str("Reboot"),
            Effect::Focus(id) => write!(f, "Focus({id})"),
            Effect::FocusNext => f.write_str("FocusNext"),
            Effect::FocusPrev => f.write_str("FocusPrev"),
        }
    }
}

/// The console keymap for an xkb layout: the layout's own name, else the first
/// keymap that extends it, else `us`, else the first the machine has.
fn pick_keymap(all: &[String], layout: &str) -> String {
    let matches = data::keymaps_for(all, layout);
    matches
        .iter()
        .find(|k| k.as_str() == layout)
        .or(matches.first())
        .copied()
        .or_else(|| all.iter().find(|k| k.as_str() == "us"))
        .or(all.first())
        .cloned()
        .unwrap_or_else(|| "us".to_owned())
}

/// The most layouts shown at once; the filter narrows the rest.
pub const MAX_LAYOUT_ROWS: usize = 60;
/// WPA passphrases are 8 to 63 characters; anything shorter cannot connect.
pub const WPA_MIN: usize = 8;

pub struct Model {
    pub step: Step,
    pub fake: bool,
    pub reduced_motion: bool,
    pub version: String,

    /// The current step's "More options" is open. Shut on every step change.
    pub more: bool,

    // 1
    pub language: usize,
    pub layouts: Vec<Layout>,
    pub layout: String,
    pub variant: Option<String>,
    /// Console keymaps the machine has, and the one chosen for the plan.
    pub keymaps: Vec<String>,
    pub keymap: String,
    pub kb_filter: String,
    pub kb_test: String,
    pub kb_live: KbLive,

    // 2
    pub zones: Vec<String>,
    pub zone_index: Vec<data::ZoneEntry>,
    pub zone: String,
    pub zone_query: String,
    pub zone_clock: Option<ZoneClock>,

    // 3
    pub net: Load<Snapshot>,
    pub ap: Option<String>,
    pub passphrase: Secret,
    pub joining: bool,
    pub join_failed: bool,

    // 4
    pub disks: Load<Vec<Disk>>,
    pub disk: Option<String>,

    // 5
    pub hostname: String,
    /// The hostname still follows the username (`suggest_hostname`); typing
    /// one of your own stops that.
    pub hostname_auto: bool,
    pub machine: Option<String>,
    pub host_suffix: String,
    pub username: String,
    pub password: Secret,
    pub password2: Secret,

    // Full-disk encryption (off by default). The four secrets are empty
    // whenever `encrypt` is false.
    pub encrypt: bool,
    pub disk_pass: Secret,
    pub disk_pass2: Secret,
    /// Generated when encryption is ticked on; shown once on Review.
    pub recovery_key: Secret,
    pub recovery_saved: bool,
    /// 20 random bytes for the recovery key; `None` if the kernel gave none.
    /// A field so tests can be deterministic.
    pub entropy: fn() -> Option<[u8; 20]>,

    // 6
    pub profile: Profile,

    // 7 to 12: seeded from the profile, then edited
    pub choices: Choices,

    // 13
    pub carry_network: bool,
    pub saved_wifi: bool,
    pub confirm: String,

    // 14
    pub install: Install,
}

impl fmt::Debug for Model {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Fields that could matter to a bug report, none that could be a secret.
        f.debug_struct("Model")
            .field("step", &self.step)
            .field("disk", &self.disk)
            .field("phase", &self.install.phase)
            .finish_non_exhaustive()
    }
}

impl Model {
    pub fn new(inputs: Inputs) -> Model {
        let zone = inputs
            .default_zone
            .clone()
            .filter(|z| inputs.zones.contains(z))
            .unwrap_or_else(|| "UTC".to_owned());
        let language = 0;
        let layout = LANGUAGES[language].layout.to_owned();
        let keymap = pick_keymap(&inputs.keymaps, &layout);
        Model {
            step: Step::Welcome,
            fake: inputs.fake,
            reduced_motion: inputs.reduced_motion,
            version: inputs.version,
            language,
            layouts: inputs.layouts,
            layout,
            variant: None,
            keymaps: inputs.keymaps,
            keymap,
            kb_filter: String::new(),
            kb_test: String::new(),
            kb_live: KbLive::Idle,
            more: false,
            zone_query: String::new(),
            zone,
            zones: inputs.zones,
            zone_index: inputs.zone_index,
            zone_clock: None,
            net: Load::Idle,
            ap: None,
            passphrase: Secret::default(),
            joining: false,
            join_failed: false,
            disks: Load::Idle,
            disk: None,
            hostname: suggest_hostname("", inputs.machine.as_deref(), &inputs.host_suffix),
            hostname_auto: true,
            machine: inputs.machine,
            host_suffix: inputs.host_suffix,
            username: String::new(),
            password: Secret::default(),
            password2: Secret::default(),
            encrypt: false,
            disk_pass: Secret::default(),
            disk_pass2: Secret::default(),
            recovery_key: Secret::default(),
            recovery_saved: false,
            entropy: data::urandom20,
            profile: Profile::Standard,
            choices: Choices::for_profile(Profile::Standard),
            carry_network: true,
            saved_wifi: inputs.saved_wifi,
            confirm: String::new(),
            install: Install::idle(),
        }
    }

    /// Whether Review offers to carry Wi-Fi: a network was set up here, or
    /// NetworkManager already had a saved Wi-Fi connection.
    pub fn wifi_to_carry(&self) -> bool {
        self.saved_wifi
            || self.ap.is_some()
            || matches!(&self.net, Load::Ready(s) if matches!(&s.link, crate::net::Link::Online { medium, .. } if medium == "wifi"))
    }

    /// The console keymaps that suit the chosen layout.
    pub fn keymap_choices(&self) -> Vec<&String> {
        data::keymaps_for(&self.keymaps, &self.layout)
    }

    // ---------------------------------------------------------------- reads

    pub fn locale(&self) -> &'static str {
        LANGUAGES[self.language.min(LANGUAGES.len() - 1)].locale
    }

    /// Places matching the search box, best first. Empty when nothing is typed.
    pub fn zone_results(&self) -> Vec<&data::ZoneEntry> {
        data::search_zones(&self.zone_index, &self.zone_query)
    }

    /// The chosen zone as the search index knows it.
    pub fn zone_entry(&self) -> Option<&data::ZoneEntry> {
        self.zone_index.iter().find(|e| e.zone == self.zone)
    }

    pub fn current_layout(&self) -> Option<&Layout> {
        self.layouts.iter().find(|l| l.code == self.layout)
    }

    pub fn visible_layouts(&self) -> Vec<&Layout> {
        let q = self.kb_filter.trim().to_lowercase();
        self.layouts
            .iter()
            .filter(|l| {
                q.is_empty() || l.code.to_lowercase().contains(&q) || l.name.to_lowercase().contains(&q)
            })
            .take(MAX_LAYOUT_ROWS)
            .collect()
    }

    pub fn selected_disk(&self) -> Option<&Disk> {
        let id = self.disk.as_deref()?;
        match &self.disks {
            Load::Ready(v) => v.iter().find(|d| d.by_id == id),
            _ => None,
        }
    }

    pub fn ap_choice(&self) -> Option<&crate::net::Ap> {
        let ssid = self.ap.as_deref()?;
        match &self.net {
            Load::Ready(s) => s.aps.iter().find(|a| a.ssid == ssid),
            _ => None,
        }
    }

    pub fn online(&self) -> bool {
        matches!(&self.net, Load::Ready(s) if s.link.is_online())
    }

    pub fn can_join(&self) -> bool {
        match self.ap_choice() {
            Some(ap) => {
                !self.joining
                    && crate::net::ssid_ok(&ap.ssid)
                    && (!ap.secure || self.passphrase.len() >= WPA_MIN)
            }
            None => false,
        }
    }

    pub fn hostname_ok(&self) -> bool {
        valid_hostname(&self.hostname)
    }

    pub fn username_ok(&self) -> bool {
        valid_username(&self.username)
    }

    pub fn password_ok(&self) -> bool {
        check_password(self.password.as_str())
    }

    /// Characters typed so far, as the minimum counts them.
    pub fn password_chars(&self) -> usize {
        self.password.as_str().chars().count()
    }

    pub fn passwords_match(&self) -> bool {
        !self.password2.is_empty() && self.password.as_str() == self.password2.as_str()
    }

    /// The first thing wrong with the identity form, in a fixed sentence that
    /// never quotes what was typed.
    pub fn identity_problem(&self) -> Option<&'static str> {
        if !self.hostname_ok() {
            Some("Host names use lowercase letters, digits and hyphens, up to 63 characters.")
        } else if !self.username_ok() {
            Some("User names start with a lowercase letter, and cannot be root.")
        } else if self.password_chars() < MIN_PASSWORD_CHARS {
            Some("The password needs at least 8 characters.")
        } else if !self.password_ok() {
            Some("The password cannot contain line breaks.")
        } else if !self.passwords_match() {
            Some("The two passwords are not the same.")
        } else {
            None
        }
    }

    /// The next step the wizard goes to, skipping the passphrase step when
    /// encryption is off.
    pub fn next_step(&self) -> Option<Step> {
        self.step.next(self.encrypt)
    }

    /// The step Back goes to; see [`Model::next_step`].
    pub fn prev_step(&self) -> Option<Step> {
        self.step.prev(self.encrypt)
    }

    /// 1-based place in the progress indicator, if the step is counted.
    pub fn position(&self) -> Option<usize> {
        self.step.position(self.encrypt)
    }

    /// The indicator's total: 13, or 14 with the passphrase step.
    pub fn counted(&self) -> usize {
        Step::counted(self.encrypt)
    }

    /// The first thing wrong with the disk passphrase, in a fixed sentence that
    /// never quotes what was typed.
    pub fn passphrase_problem(&self) -> Option<&'static str> {
        if !check_passphrase(self.disk_pass.as_str()) {
            if self.disk_pass.as_str().chars().count() < MIN_PASSPHRASE_CHARS {
                Some("The passphrase needs at least 10 characters.")
            } else {
                Some("The passphrase cannot contain line breaks.")
            }
        } else if self.disk_pass.as_str() != self.disk_pass2.as_str() {
            Some("The two passphrases are not the same.")
        } else {
            None
        }
    }

    /// Review's action is held back until the generated recovery key has been
    /// written down. Always `false` with encryption off.
    pub fn recovery_blocks_apply(&self) -> bool {
        self.encrypt && !self.recovery_saved
    }

    /// Encryption is off, or fully set: a valid passphrase, a recovery key and
    /// the tick.
    fn encryption_ready(&self) -> bool {
        !self.encrypt
            || (self.passphrase_problem().is_none()
                && valid_recovery_key(self.recovery_key.as_str())
                && !self.recovery_blocks_apply())
    }

    /// The disk's own name, typed again: the whole gate on Apply.
    pub fn confirmed(&self) -> bool {
        matches!(self.selected_disk(), Some(d) if !self.confirm.is_empty() && self.confirm == d.by_id)
    }

    pub fn can_apply(&self) -> bool {
        self.step == Step::Review
            && self.install.phase == Phase::Idle
            && self.confirmed()
            && self.identity_problem().is_none()
            && self.encryption_ready()
            && data::selectable(self.profile)
            && data::valid_zone(&self.zone)
            && self.zones.contains(&self.zone)
    }

    pub fn can_next(&self) -> bool {
        match self.step {
            Step::Welcome | Step::Review | Step::Install => false,
            Step::Language => true,
            Step::Keyboard => self.kb_live != KbLive::Refused,
            Step::Timezone => self.zones.contains(&self.zone),
            Step::Network => !self.joining,
            Step::Disk => self.selected_disk().is_some(),
            Step::Passphrase => self.passphrase_problem().is_none(),
            Step::Identity => self.identity_problem().is_none(),
            Step::Profile => data::selectable(self.profile),
            Step::Mode | Step::Layout | Step::Components | Step::Appearance | Step::Apps => true,
        }
    }

    pub fn can_back(&self) -> bool {
        match self.step {
            Step::Welcome | Step::Language => false,
            Step::Install => matches!(self.install.phase, Phase::Failed),
            _ => true,
        }
    }

    // --------------------------------------------------------------- update

    pub fn update(&mut self, message: Message) -> Vec<Effect> {
        let mut fx = Vec::new();
        match message {
            Message::Tick => {
                if self.step == Step::Install && self.install.phase == Phase::Running {
                    self.install.elapsed = self.install.elapsed.saturating_add(1);
                    self.install.quiet = self.install.quiet.saturating_add(1);
                }
            }
            Message::Noop => {}
            Message::Begin => {
                if self.step == Step::Welcome {
                    self.enter(Step::Language, &mut fx);
                }
            }
            Message::Next => {
                if self.can_next() {
                    if let Some(s) = self.next_step() {
                        self.enter(s, &mut fx);
                    }
                } else {
                    self.surface_hostname(&mut fx);
                }
            }
            Message::Back => self.back(&mut fx),
            Message::Key(k) => self.key(k, &mut fx),

            // A hidden field that blocks Continue is never left hidden.
            Message::More(open) => {
                self.more = open || (self.step == Step::Identity && !self.hostname_ok());
            }
            Message::Language(i) => self.set_language(i, &mut fx),
            Message::Layout(code) => {
                if self.layouts.iter().any(|l| l.code == code) {
                    self.layout = code;
                    self.variant = None;
                    self.keymap = pick_keymap(&self.keymaps, &self.layout);
                    self.write_keyboard(&mut fx);
                }
            }
            Message::Keymap(k) => {
                if self.keymaps.contains(&k) {
                    self.keymap = k;
                }
            }
            Message::CarryNetwork(on) => self.carry_network = on,
            Message::Variant(v) => {
                let known = match (&v, self.current_layout()) {
                    (None, _) => true,
                    (Some(code), Some(l)) => l.variants.iter().any(|x| &x.code == code),
                    (Some(_), None) => false,
                };
                if known {
                    self.variant = v;
                    self.write_keyboard(&mut fx);
                }
            }
            Message::KbFilter(s) => self.kb_filter = s,
            Message::KbFilterSubmit => {
                let first = self.visible_layouts().first().map(|l| l.code.clone());
                match first {
                    Some(code) if !self.kb_filter.trim().is_empty() => {
                        fx.extend(self.update(Message::Layout(code)));
                        fx.push(Effect::Focus(ids::KB_TEST));
                    }
                    _ => self.key(Key::Enter, &mut fx),
                }
            }
            Message::KbTest(s) => self.kb_test = s,
            Message::ConfigResult(key, result) => {
                if key == config::KB_LAYOUT || key == config::KB_VARIANT {
                    self.kb_live = match result {
                        Ok(()) if self.kb_live != KbLive::Refused || key == config::KB_LAYOUT => KbLive::Live,
                        Ok(()) => KbLive::Refused,
                        Err(WriteError::NoSocket) => KbLive::Offline,
                        Err(_) => KbLive::Refused,
                    };
                }
            }

            Message::ZoneQuery(q) => {
                self.zone_query = q;
                // Typing a place picks the best match, so Enter takes it. A
                // choice that is still among the results is left where it is.
                let pick = {
                    let results = self.zone_results();
                    match results.first() {
                        Some(first) if !results.iter().any(|e| e.zone == self.zone) => {
                            Some(first.zone.clone())
                        }
                        _ => None,
                    }
                };
                if let Some(z) = pick {
                    self.set_zone(z, &mut fx);
                }
            }
            Message::Zone(z) => self.set_zone(z, &mut fx),
            Message::ZoneClock(zone, clock) => {
                if zone == self.zone {
                    self.zone_clock = clock;
                }
            }

            Message::NetScanned(s) => {
                // A join in flight is not interrupted by a rescan result.
                if let Some(ssid) = &self.ap {
                    if !s.aps.iter().any(|a| &a.ssid == ssid) {
                        self.ap = None;
                        self.passphrase.clear();
                    }
                }
                self.net = Load::Ready(s);
            }
            Message::Rescan => {
                if !self.joining {
                    self.net = Load::Loading;
                    fx.push(Effect::NetScan);
                }
            }
            Message::SelectAp(ssid) => {
                let exists = matches!(&self.net, Load::Ready(s) if s.aps.iter().any(|a| a.ssid == ssid));
                if exists && !self.joining {
                    self.ap = Some(ssid);
                    self.passphrase.clear();
                    self.join_failed = false;
                    if self.ap_choice().is_some_and(|a| a.secure) {
                        fx.push(Effect::Focus(ids::PASSPHRASE));
                    }
                }
            }
            Message::Passphrase(s) => {
                self.passphrase = s;
                self.join_failed = false;
            }
            Message::Join => {
                if self.can_join() {
                    if let Some(ap) = self.ap_choice().cloned() {
                        self.joining = true;
                        self.join_failed = false;
                        fx.push(Effect::NetJoin {
                            ssid: ap.ssid,
                            secure: ap.secure,
                            passphrase: self.passphrase.take(),
                        });
                    }
                }
            }
            Message::Joined(ok) => {
                self.joining = false;
                self.passphrase.clear();
                if ok {
                    self.ap = None;
                    self.join_failed = false;
                    self.net = Load::Loading;
                    fx.push(Effect::NetScan);
                } else {
                    self.join_failed = true;
                }
            }

            Message::DisksLoaded(r) => match r {
                Ok(v) => {
                    if !self
                        .disk
                        .as_ref()
                        .is_some_and(|id| v.iter().any(|d| &d.by_id == id && data::disk_fits(d)))
                    {
                        self.disk = None;
                        self.confirm.clear();
                    }
                    self.disks = Load::Ready(v);
                }
                Err(e) => self.disks = Load::Failed(e),
            },
            Message::ReloadDisks => {
                self.disks = Load::Loading;
                fx.push(Effect::LoadDisks);
            }
            Message::SelectDisk(id) => {
                if matches!(&self.disks, Load::Ready(v) if v.iter().any(|d| d.by_id == id && data::disk_fits(d)))
                {
                    if self.disk.as_deref() != Some(id.as_str()) {
                        self.confirm.clear();
                    }
                    self.disk = Some(id);
                }
            }

            Message::Hostname(s) => {
                self.hostname = s;
                self.hostname_auto = false;
                if self.step == Step::Identity && !self.hostname_ok() {
                    self.more = true;
                }
            }
            Message::Username(s) => {
                self.username = s;
                if self.hostname_auto {
                    self.hostname =
                        suggest_hostname(&self.username, self.machine.as_deref(), &self.host_suffix);
                }
            }
            Message::Password(s) => self.password = s,
            Message::Password2(s) => self.password2 = s,
            Message::ToggleEncrypt(on) => self.set_encrypt(on),
            Message::DiskPass(s) => {
                if self.encrypt {
                    self.disk_pass = s;
                }
            }
            Message::DiskPass2(s) => {
                if self.encrypt {
                    self.disk_pass2 = s;
                }
            }
            Message::RecoverySaved(v) => {
                self.recovery_saved = v && self.encrypt && valid_recovery_key(self.recovery_key.as_str());
            }

            Message::Profile(p) => {
                // Only Standard exists in this version (D-07 §4, step 6).
                if data::selectable(p) {
                    self.set_profile(p, &mut fx);
                }
            }
            Message::SetMode(v) => {
                self.choices.mode = v;
                self.write(choices::MODE, self.choices.mode_value(), &mut fx);
            }
            Message::SetTiling(v) => {
                self.choices.tiling = v;
                self.write(choices::LAYOUT, self.choices.tiling_value(), &mut fx);
            }
            Message::SetSlot(slot, id) => {
                if choices::SLOTS.get(slot).is_some_and(|s| s.choices.contains(&id)) {
                    self.choices.slots[slot] = id;
                    self.write(choices::SLOTS[slot].key, self.choices.slot_value(slot), &mut fx);
                }
            }
            Message::SetRounded(v) => {
                self.choices.rounded = v;
                self.write(choices::ROUNDING, self.choices.rounding_value(), &mut fx);
            }
            Message::SetBlur(v) => {
                self.choices.blur = v;
                self.write(choices::BLUR, self.choices.blur_value(), &mut fx);
            }
            Message::SetAnimations(v) => {
                self.choices.animations = v;
                self.write(choices::ANIMATIONS, self.choices.animations_value(), &mut fx);
            }
            Message::SetBarPosition(v) => {
                self.choices.bar_position = v;
                self.write(choices::BAR_POSITION, self.choices.bar_position_value(), &mut fx);
            }
            Message::SetColorScheme(v) => {
                self.choices.color_scheme = v;
                self.write(choices::COLOR_SCHEME, self.choices.color_scheme_value(), &mut fx);
            }
            Message::ToggleApp(i) => {
                // Staged until Apply: an application is a package, not a setting.
                if let Some(on) = self.choices.apps.get_mut(i) {
                    *on = !*on;
                }
            }

            Message::Confirm(s) => self.confirm = s,
            Message::Apply => self.apply(&mut fx),

            Message::Helper(ev) => self.helper(ev),
            Message::Restart => {
                if matches!(self.install.phase, Phase::Done | Phase::Failed) && !self.install.restarting {
                    self.install.restarting = true;
                    self.install.restart_error = None;
                    fx.push(Effect::Reboot);
                }
            }
            Message::Restarted(r) => {
                self.install.restarting = false;
                if let Err(e) = r {
                    self.install.restart_error = Some(e);
                }
            }
        }
        fx
    }

    fn enter(&mut self, step: Step, fx: &mut Vec<Effect>) {
        self.step = step;
        self.more = false;
        match step {
            Step::Welcome
            | Step::Language
            | Step::Profile
            | Step::Mode
            | Step::Layout
            | Step::Components
            | Step::Appearance
            | Step::Apps
            | Step::Install => {}
            Step::Keyboard => fx.push(Effect::Focus(ids::KB_TEST)),
            Step::Timezone => {
                fx.push(Effect::ReadClock(self.zone.clone()));
                fx.push(Effect::Focus(ids::ZONE_SEARCH));
            }
            Step::Network => {
                if matches!(self.net, Load::Idle | Load::Failed(_)) {
                    self.net = Load::Loading;
                    fx.push(Effect::NetScan);
                }
            }
            Step::Disk => {
                if matches!(self.disks, Load::Idle | Load::Failed(_)) {
                    self.disks = Load::Loading;
                    fx.push(Effect::LoadDisks);
                }
            }
            Step::Passphrase => fx.push(Effect::Focus(ids::DISK_PASS)),
            Step::Identity => fx.push(Effect::Focus(ids::USERNAME)),
            Step::Review => fx.push(Effect::Focus(ids::CONFIRM)),
        }
    }

    fn back(&mut self, fx: &mut Vec<Effect>) {
        if !self.can_back() {
            return;
        }
        if self.step == Step::Install {
            // The password was cleared when it was sent. Going back for another
            // attempt means typing it again, so land where it is asked.
            self.install = Install::idle();
            self.confirm.clear();
            if self.encrypt {
                // The passphrase and the key were sent and wiped too. The old
                // key may have been written to a half-made disk and the new
                // run needs its own, so make one and ask for it to be saved.
                self.recovery_saved = false;
                if self.new_recovery_key() {
                    self.enter(Step::Passphrase, fx);
                } else {
                    self.set_encrypt(false);
                    self.enter(Step::Identity, fx);
                }
            } else {
                self.enter(Step::Identity, fx);
            }
        } else if let Some(p) = self.prev_step() {
            self.enter(p, fx);
        }
    }

    fn key(&mut self, key: Key, fx: &mut Vec<Effect>) {
        match key {
            Key::Tab => fx.push(Effect::FocusNext),
            Key::BackTab => fx.push(Effect::FocusPrev),
            Key::Escape => self.back(fx),
            Key::Enter => match self.step {
                Step::Review => self.apply(fx),
                Step::Install => {
                    if self.install.phase == Phase::Done && !self.install.restarting {
                        self.install.restarting = true;
                        self.install.restart_error = None;
                        fx.push(Effect::Reboot);
                    }
                }
                _ => {
                    if self.can_next() {
                        if let Some(s) = self.next_step() {
                            self.enter(s, fx);
                        }
                    } else {
                        self.surface_hostname(fx);
                    }
                }
            },
            Key::Up | Key::Down if self.step == Step::Review && self.wifi_to_carry() => {
                self.carry_network = !self.carry_network;
            }
            Key::Up => self.step_selection(-1, fx),
            Key::Down => self.step_selection(1, fx),
        }
    }

    /// On the identity step, an invalid host name is the first problem and
    /// lives under More options: open them and put the cursor there.
    fn surface_hostname(&mut self, fx: &mut Vec<Effect>) {
        if self.step == Step::Identity && !self.hostname_ok() {
            self.more = true;
            fx.push(Effect::Focus(ids::HOSTNAME));
        }
    }

    /// Arrow keys move the current step's selection.
    fn step_selection(&mut self, delta: i32, fx: &mut Vec<Effect>) {
        fn shift(len: usize, current: Option<usize>, delta: i32) -> Option<usize> {
            if len == 0 {
                return None;
            }
            Some(match current {
                None => 0,
                Some(i) => (i as i64 + delta as i64).clamp(0, len as i64 - 1) as usize,
            })
        }
        match self.step {
            Step::Language => {
                if let Some(i) = shift(LANGUAGES.len(), Some(self.language), delta) {
                    self.set_language(i, fx);
                }
            }
            Step::Keyboard => {
                // The list is not on screen under More options.
                if self.more {
                    return;
                }
                let visible: Vec<String> = self.visible_layouts().iter().map(|l| l.code.clone()).collect();
                let target = match visible.iter().position(|c| *c == self.layout) {
                    Some(i) => shift(visible.len(), Some(i), delta).map(|i| visible[i].clone()),
                    // The filter hides the current layout: one row from it in
                    // the whole list, not a jump to the top of the filtered one.
                    None => {
                        let cur = self.layouts.iter().position(|l| l.code == self.layout);
                        shift(self.layouts.len(), cur, delta).map(|i| self.layouts[i].code.clone())
                    }
                };
                if let Some(code) = target {
                    fx.extend(self.update(Message::Layout(code)));
                }
            }
            Step::Mode => {
                let cur = Mode::ALL.iter().position(|m| *m == self.choices.mode);
                if let Some(i) = shift(Mode::ALL.len(), cur, delta) {
                    fx.extend(self.update(Message::SetMode(Mode::ALL[i])));
                }
            }
            Step::Layout => {
                let cur = Tiling::ALL.iter().position(|t| *t == self.choices.tiling);
                if let Some(i) = shift(Tiling::ALL.len(), cur, delta) {
                    fx.extend(self.update(Message::SetTiling(Tiling::ALL[i])));
                }
            }
            Step::Timezone => {
                let zones: Vec<String> = self.zone_results().iter().map(|e| e.zone.clone()).collect();
                let cur = zones.iter().position(|z| *z == self.zone);
                if let Some(i) = shift(zones.len(), cur, delta) {
                    self.set_zone(zones[i].clone(), fx);
                }
            }
            Step::Network => {
                let target = match &self.net {
                    Load::Ready(s) => {
                        let cur = self
                            .ap
                            .as_ref()
                            .and_then(|a| s.aps.iter().position(|x| &x.ssid == a));
                        shift(s.aps.len(), cur, delta).map(|i| s.aps[i].ssid.clone())
                    }
                    _ => None,
                };
                if let Some(ssid) = target {
                    let _ = self
                        .update(Message::SelectAp(ssid))
                        .into_iter()
                        .map(|e| fx.push(e))
                        .count();
                }
            }
            Step::Disk => {
                let target = match &self.disks {
                    Load::Ready(v) => {
                        let fit: Vec<&Disk> = v.iter().filter(|d| data::disk_fits(d)).collect();
                        let cur = self
                            .disk
                            .as_ref()
                            .and_then(|a| fit.iter().position(|x| &x.by_id == a));
                        shift(fit.len(), cur, delta).map(|i| fit[i].by_id.clone())
                    }
                    _ => None,
                };
                if let Some(id) = target {
                    let _ = self.update(Message::SelectDisk(id));
                }
            }
            _ => {}
        }
    }

    fn set_language(&mut self, i: usize, fx: &mut Vec<Effect>) {
        if i >= LANGUAGES.len() {
            return;
        }
        self.language = i;
        let want = LANGUAGES[i].layout;
        if self.layouts.iter().any(|l| l.code == want) {
            self.layout = want.to_owned();
            self.variant = None;
            self.keymap = pick_keymap(&self.keymaps, &self.layout);
        }
        self.write_keyboard(fx);
    }

    fn write_keyboard(&mut self, fx: &mut Vec<Effect>) {
        self.kb_live = KbLive::Idle;
        fx.push(Effect::Config {
            key: config::KB_LAYOUT,
            value: json!(self.layout),
        });
        fx.push(Effect::Config {
            key: config::KB_VARIANT,
            value: json!(self.variant.clone().unwrap_or_default()),
        });
    }

    /// One live write of a seed key, as the user leaves a value (D-07 §4).
    fn write(&self, key: &'static str, value: Value, fx: &mut Vec<Effect>) {
        fx.push(Effect::Config { key, value });
    }

    /// Picking a profile preselects every later step (COMP-17 §2.1). Picking the
    /// one already chosen keeps what the user has changed since.
    fn set_profile(&mut self, p: Profile, fx: &mut Vec<Effect>) {
        if p == self.profile {
            return;
        }
        self.profile = p;
        self.choices = Choices::for_profile(p);
        for (key, value) in self.choices.seeds() {
            self.write(key, value, fx);
        }
    }

    /// Turn disk encryption on or off. On makes a fresh recovery key (if the
    /// kernel cannot supply randomness it stays off). Anything that leaves it
    /// off wipes every secret that belonged to it.
    fn set_encrypt(&mut self, on: bool) {
        if on == self.encrypt && (!on || !self.recovery_key.is_empty()) {
            return;
        }
        self.wipe_encryption();
        self.encrypt = on && self.new_recovery_key();
    }

    fn wipe_encryption(&mut self) {
        self.encrypt = false;
        self.disk_pass.clear();
        self.disk_pass2.clear();
        self.recovery_key.clear();
        self.recovery_saved = false;
    }

    /// Replace the recovery key with a new one; `false` if there was no
    /// randomness, in which case no key is held.
    fn new_recovery_key(&mut self) -> bool {
        self.recovery_key.clear();
        match (self.entropy)() {
            Some(mut bytes) => {
                self.recovery_key = Secret::new(recovery_key_from(&bytes));
                bytes.zeroize();
                true
            }
            None => false,
        }
    }

    fn set_zone(&mut self, zone: String, fx: &mut Vec<Effect>) {
        if self.zones.contains(&zone) && data::valid_zone(&zone) {
            self.zone_clock = None;
            fx.push(Effect::ReadClock(zone.clone()));
            self.zone = zone;
        }
    }

    fn apply(&mut self, fx: &mut Vec<Effect>) {
        if !self.can_apply() {
            return;
        }
        let Some(disk) = self.selected_disk().map(|d| d.by_id.clone()) else {
            return;
        };
        if !valid_by_id(&disk) {
            return;
        }
        let plan = Plan {
            confirm_disk: self.confirm.clone(),
            disk_by_id: disk,
            hostname: self.hostname.clone(),
            username: self.username.clone(),
            locale: self.locale().to_owned(),
            timezone: self.zone.clone(),
            keymap: self.keymap.clone(),
            carry_network: self.carry_network,
            profile: self.profile,
            candidates: self.choices.candidates(),
            // D-07 §4.4 "Stack": no step-12 toggle yet, so the profile decides.
            agents: self.profile.agents_default(),
            encrypt: self.encrypt,
        };
        // The password leaves the model here and nowhere else. Both buffers are
        // emptied, whether or not the helper ever answers.
        let password = self.password.take();
        self.password2.clear();
        self.passphrase.clear();
        // Same for the disk secrets: empty in the request when encryption is off.
        let (passphrase, recovery_key) = if self.encrypt {
            (self.disk_pass.take(), self.recovery_key.take())
        } else {
            Default::default()
        };
        self.disk_pass.clear();
        self.disk_pass2.clear();
        self.recovery_key.clear();
        self.recovery_saved = false;
        let request = Request {
            plan,
            password,
            passphrase,
            recovery_key,
        };

        // The live file may never have been touched by a step that kept its
        // profile default, and the helper copies that file: write the whole
        // seed so what is copied is what the review showed.
        for (key, value) in self.choices.seeds() {
            self.write(key, value, fx);
        }
        fx.push(Effect::Config {
            key: "setup.profile",
            value: json!("standard"),
        });
        fx.push(Effect::Config {
            key: "setup.complete",
            value: json!(true),
        });
        fx.push(Effect::Apply(Box::new(request)));

        self.step = Step::Install;
        self.install = Install {
            phase: Phase::Running,
            ..Install::idle()
        };
    }

    fn helper(&mut self, ev: HelperEvent) {
        if self.install.phase != Phase::Running {
            return;
        }
        match ev {
            HelperEvent::Progress(Progress {
                stage,
                pct,
                msg,
                failed,
                enroll_code,
            }) => {
                self.install.quiet = 0;
                if enroll_code.is_some() {
                    self.install.enroll_code = enroll_code;
                }
                self.install.pct = pct.min(100);
                self.install.stage = Some(stage);
                self.install.note = msg;
                if failed {
                    self.install.phase = Phase::Failed;
                    self.install.failed_at = Some(stage);
                } else if stage == Stage::Done {
                    self.install.phase = Phase::Done;
                    self.install.pct = 100;
                }
            }
            HelperEvent::Ended { clean } => {
                // The stream closed without a verdict: a denied authorisation
                // prompt, a crash, a missing helper. All read the same here,
                // and nothing the helper wrote to stderr is shown.
                if !clean || self.install.phase == Phase::Running {
                    self.install.phase = Phase::Failed;
                    self.install.failed_at = self.install.stage.or(Some(Stage::Validate));
                    self.install.note = "the installer stopped before it finished".to_owned();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::{fake_snapshot, Link};

    fn model() -> Model {
        Model::new(Inputs::builtin(true))
    }

    /// Advance to `step` by the honest route, with fixture data.
    fn at(step: Step) -> Model {
        let mut m = model();
        m.update(Message::Begin);
        for target in [
            Step::Keyboard,
            Step::Timezone,
            Step::Network,
            Step::Disk,
            Step::Identity,
            Step::Profile,
            Step::Mode,
            Step::Layout,
            Step::Components,
            Step::Appearance,
            Step::Apps,
            Step::Review,
        ] {
            if m.step == step {
                break;
            }
            match m.step {
                Step::Network => {
                    m.update(Message::NetScanned(fake_snapshot(true)));
                }
                Step::Disk => {
                    m.update(Message::DisksLoaded(Ok(crate::helper::fake_disks())));
                    let id = crate::helper::fake_disks()[1].by_id.clone();
                    m.update(Message::SelectDisk(id));
                }
                Step::Identity => fill_identity(&mut m),
                _ => {}
            }
            m.update(Message::Next);
            assert_eq!(m.step, target, "could not reach {target:?}");
        }
        assert_eq!(m.step, step);
        m
    }

    fn fill_identity(m: &mut Model) {
        m.update(Message::Username("chase".into()));
        m.update(Message::Password(Secret::new("correct horse".into())));
        m.update(Message::Password2(Secret::new("correct horse".into())));
    }

    fn review_ready() -> Model {
        let mut m = at(Step::Review);
        let id = m.disk.clone().unwrap();
        m.update(Message::Confirm(id));
        m
    }

    #[test]
    fn steps_are_d07s_and_in_order() {
        let numbers: Vec<u8> = Step::ALL.iter().map(|s| s.number()).collect();
        assert_eq!(numbers, [0, 1, 1, 2, 3, 4, 4, 5, 6, 7, 10, 8, 10, 9, 13, 14]);
        for enc in [false, true] {
            assert_eq!(Step::Welcome.prev(enc), None);
            assert_eq!(Step::Install.next(enc), None);
        }
        for w in Step::ALL.windows(2) {
            assert_eq!(w[0].next(true), Some(w[1]));
            assert_eq!(w[1].prev(true), Some(w[0]));
        }
        // Off: the passphrase step is stepped over in both directions.
        assert_eq!(Step::Disk.next(false), Some(Step::Identity));
        assert_eq!(Step::Identity.prev(false), Some(Step::Disk));
        assert_eq!(Step::Disk.next(true), Some(Step::Passphrase));
        assert_eq!(Step::Identity.prev(true), Some(Step::Passphrase));
    }

    #[test]
    fn welcome_hands_off_to_language_only_from_step_zero() {
        let mut m = model();
        assert_eq!(m.step, Step::Welcome);
        assert!(!m.can_next(), "step 0 advances only on the welcome hand-off");
        m.update(Message::Next);
        assert_eq!(m.step, Step::Welcome);
        m.update(Message::Begin);
        assert_eq!(m.step, Step::Language);
        m.update(Message::Begin);
        assert_eq!(m.step, Step::Language, "a second Begin does nothing");
    }

    #[test]
    fn you_cannot_go_back_into_the_animation() {
        let mut m = at(Step::Language);
        assert!(!m.can_back());
        m.update(Message::Back);
        assert_eq!(m.step, Step::Language);
        m.update(Message::Key(Key::Escape));
        assert_eq!(m.step, Step::Language);
    }

    #[test]
    fn next_and_back_walk_the_whole_flow_and_undo_it() {
        let mut m = at(Step::Review);
        for expected in [
            Step::Apps,
            Step::Appearance,
            Step::Components,
            Step::Layout,
            Step::Mode,
            Step::Profile,
            Step::Identity,
            Step::Disk,
            Step::Network,
            Step::Timezone,
            Step::Keyboard,
            Step::Language,
        ] {
            m.update(Message::Back);
            assert_eq!(m.step, expected);
        }
    }

    #[test]
    fn entering_a_step_asks_for_what_it_needs_once() {
        let mut m = at(Step::Language);
        m.update(Message::Next);
        assert_eq!(m.step, Step::Keyboard);
        let fx = m.update(Message::Next);
        assert!(matches!(
            fx.as_slice(),
            [Effect::ReadClock(z), Effect::Focus(ids::ZONE_SEARCH)] if z == "Europe/Berlin"
        ));
        let fx = m.update(Message::Next);
        assert!(matches!(fx.as_slice(), [Effect::NetScan]));
        assert_eq!(m.net, Load::Loading);
        m.update(Message::NetScanned(fake_snapshot(false)));
        // Going back and forward again does not rescan a step that has answered.
        m.update(Message::Back);
        let fx = m.update(Message::Next);
        assert!(fx.is_empty());
    }

    #[test]
    fn network_is_skippable_even_offline_and_says_so() {
        let mut m = at(Step::Network);
        m.update(Message::NetScanned(Snapshot {
            link: Link::Offline,
            ..Snapshot::default()
        }));
        assert!(!m.online());
        assert!(m.can_next(), "step 3 is skippable");
        m.update(Message::Next);
        assert_eq!(m.step, Step::Disk);
    }

    #[test]
    fn disk_needs_a_choice_from_the_helpers_list_and_never_a_free_path() {
        let mut m = at(Step::Disk);
        assert!(!m.can_next());
        m.update(Message::DisksLoaded(Ok(crate::helper::fake_disks())));
        assert!(
            !m.can_next(),
            "nothing is preselected: erasing must be deliberate"
        );
        m.update(Message::SelectDisk("/dev/sda".into()));
        assert_eq!(m.disk, None);
        m.update(Message::SelectDisk("../sda".into()));
        assert_eq!(m.disk, None);
        let id = crate::helper::fake_disks()[0].by_id.clone();
        m.update(Message::SelectDisk(id.clone()));
        assert_eq!(m.disk.as_deref(), Some(id.as_str()));
        assert!(m.can_next());
    }

    #[test]
    fn a_disk_below_the_minimum_cannot_be_chosen() {
        let mut m = at(Step::Disk);
        let small = Disk {
            by_id: "virtio-vda-test".into(),
            model: String::new(),
            size_bytes: 8 << 30,
            partitions: vec![],
        };
        let mut v = vec![small.clone()];
        m.update(Message::DisksLoaded(Ok(v.clone())));
        m.update(Message::SelectDisk(small.by_id.clone()));
        assert_eq!(m.disk, None);
        assert!(!m.can_next());
        v.push(crate::helper::fake_disks().remove(1));
        m.update(Message::DisksLoaded(Ok(v)));
        m.update(Message::Key(Key::Down));
        assert_ne!(m.disk.as_deref(), Some(small.by_id.as_str()));
        assert!(m.can_next());
    }

    #[test]
    fn arrow_keys_move_the_disk_choice() {
        let mut m = at(Step::Disk);
        m.update(Message::DisksLoaded(Ok(crate::helper::fake_disks())));
        m.update(Message::Key(Key::Down));
        assert_eq!(m.disk, Some(crate::helper::fake_disks()[0].by_id.clone()));
        m.update(Message::Key(Key::Down));
        m.update(Message::Key(Key::Down));
        assert_eq!(m.disk, Some(crate::helper::fake_disks()[1].by_id.clone()));
        m.update(Message::Key(Key::Up));
        assert_eq!(m.disk, Some(crate::helper::fake_disks()[0].by_id.clone()));
    }

    #[test]
    fn a_failed_disk_listing_can_be_retried() {
        let mut m = at(Step::Disk);
        m.update(Message::DisksLoaded(Err(
            "the install helper is not available".into()
        )));
        assert!(matches!(m.disks, Load::Failed(_)));
        let fx = m.update(Message::ReloadDisks);
        assert!(matches!(fx.as_slice(), [Effect::LoadDisks]));
    }

    #[test]
    fn a_disk_that_vanishes_from_the_listing_is_dropped_from_the_choice() {
        let mut m = at(Step::Disk);
        m.update(Message::DisksLoaded(Ok(crate::helper::fake_disks())));
        m.update(Message::SelectDisk(crate::helper::fake_disks()[0].by_id.clone()));
        m.update(Message::Confirm("x".into()));
        m.update(Message::DisksLoaded(Ok(vec![
            crate::helper::fake_disks()[1].clone()
        ])));
        assert_eq!(m.disk, None);
        assert!(m.confirm.is_empty());
    }

    #[test]
    fn identity_gates_on_the_helpers_own_patterns_and_matching_passwords() {
        let mut m = at(Step::Identity);
        assert!(!m.can_next());
        for bad in ["root", "Chase", "1a", ""] {
            m.update(Message::Username(bad.into()));
            assert!(m.identity_problem().is_some(), "{bad:?}");
        }
        m.update(Message::Username("chase".into()));
        m.update(Message::Password(Secret::new("hunter22".into())));
        m.update(Message::Password2(Secret::new("hunter33".into())));
        assert_eq!(m.identity_problem(), Some("The two passwords are not the same."));
        assert!(!m.can_next());
        m.update(Message::Password2(Secret::new("hunter22".into())));
        assert!(m.can_next());
        m.update(Message::Hostname("Bad Host".into()));
        assert!(!m.can_next());
        m.update(Message::Hostname("eclipse-1".into()));
        assert!(m.can_next());
        m.update(Message::Password(Secret::new("a\nroot:x".into())));
        m.update(Message::Password2(Secret::new("a\nroot:x".into())));
        assert!(
            !m.can_next(),
            "a newline in a password is refused before it can be sent"
        );
    }

    #[test]
    fn problems_never_quote_the_input() {
        let mut m = at(Step::Identity);
        m.update(Message::Username("SECRETNAME".into()));
        assert!(!m.identity_problem().unwrap().contains("SECRETNAME"));
    }

    #[test]
    fn standard_is_the_default_and_agentic_is_selectable() {
        let mut m = at(Step::Profile);
        assert_eq!(m.profile, Profile::Standard);
        for p in [Profile::Minimal, Profile::Full] {
            m.update(Message::Profile(p));
            assert_eq!(m.profile, Profile::Standard, "{p:?} must not be selectable");
        }
        m.update(Message::Profile(Profile::Agentic));
        assert_eq!(m.profile, Profile::Agentic);
        assert!(m.can_next());
        m.update(Message::Profile(Profile::Standard));
        assert!(m.can_next());
    }

    #[test]
    fn the_agentic_plan_carries_the_agents_flag_and_standard_does_not() {
        for (p, agents) in [(Profile::Agentic, true), (Profile::Standard, false)] {
            let mut m = review_ready();
            m.update(Message::Profile(p));
            let fx = m.update(Message::Apply);
            let r = fx.iter().find_map(|e| match e {
                Effect::Apply(r) => Some(r),
                _ => None,
            });
            let r = r.expect("a request");
            assert_eq!((r.plan.profile, r.plan.agents), (p, agents));
        }
    }

    /// The `Config` effects among `fx`, as (key, value).
    fn writes(fx: &[Effect]) -> Vec<(&'static str, Value)> {
        fx.iter()
            .filter_map(|e| match e {
                Effect::Config { key, value } => Some((*key, value.clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_choice_steps_start_from_the_profile_and_standard_is_continue_continue() {
        let mut m = at(Step::Profile);
        assert_eq!(m.choices, Choices::for_profile(Profile::Standard));
        for step in [
            Step::Mode,
            Step::Layout,
            Step::Components,
            Step::Appearance,
            Step::Apps,
            Step::Review,
        ] {
            assert!(m.can_next() || step == Step::Review);
            m.update(Message::Next);
            assert_eq!(m.step, step);
        }
        assert_eq!(m.choices.mode, Mode::Hybrid);
        assert_eq!(m.choices.tiling, Tiling::Radiant);
    }

    #[test]
    fn choosing_a_profile_reseeds_every_later_step_and_rewrites_the_seed() {
        for p in [Profile::Minimal, Profile::Full, Profile::Agentic] {
            let mut m = at(Step::Profile);
            m.choices.mode = Mode::De;
            m.choices.apps[3] = true;
            let mut fx = Vec::new();
            m.set_profile(p, &mut fx);
            assert_eq!(m.choices, Choices::for_profile(p), "{p:?}");
            let keys: Vec<&str> = writes(&fx).into_iter().map(|(k, _)| k).collect();
            assert_eq!(keys, choices::SEED_KEYS, "{p:?}");

            // Picking the same one again keeps what was changed since.
            m.choices.blur = Blur::Off;
            let mut fx = Vec::new();
            m.set_profile(p, &mut fx);
            assert!(fx.is_empty() && m.choices.blur == Blur::Off);
        }
    }

    #[test]
    fn each_choice_changes_the_model_writes_its_key_and_reaches_the_plan() {
        let mut m = review_ready();
        let mut seen = Vec::new();
        for msg in [
            Message::SetMode(Mode::De),
            Message::SetTiling(Tiling::Dwindle),
            Message::SetSlot(0, "waybar"),
            Message::SetSlot(1, "fuzzel"),
            Message::SetSlot(2, "none"),
            Message::SetRounded(false),
            Message::SetBlur(Blur::Glass),
            Message::SetAnimations(true),
            Message::SetBarPosition(BarPosition::Bottom),
            Message::ToggleApp(0),
            Message::ToggleApp(7),
        ] {
            seen.extend(writes(&m.update(msg)));
        }
        assert_eq!(
            seen,
            [
                ("mode", json!("de")),
                ("general.layout", json!("dwindle")),
                ("components.bar", json!("waybar")),
                ("components.launcher", json!("fuzzel")),
                ("components.notifications", json!("none")),
                ("decoration.rounding", json!(0)),
                ("decoration.blur.mode", json!("glass")),
                ("animations.preset", json!("smooth")),
                ("bar.position", json!("bottom")),
            ],
            "applications are packages, so toggling one writes nothing"
        );
        // A choice the slot does not offer is refused.
        assert!(m.update(Message::SetSlot(2, "waybar")).is_empty());
        assert!(m.update(Message::SetSlot(9, "waybar")).is_empty());
        assert_eq!(m.choices.slots[2], "none");

        let fx = m.update(Message::Apply);
        let plan = fx
            .iter()
            .find_map(|e| match e {
                Effect::Apply(r) => Some(r.plan.clone()),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            plan.candidates,
            ["waybar", "fuzzel", "app-browser", "app-printing"]
        );
        // The final seed carries every change.
        let last: std::collections::HashMap<_, _> = writes(&fx).into_iter().collect();
        assert_eq!(last["mode"], json!("de"));
        assert_eq!(last["bar.position"], json!("bottom"));
        assert_eq!(last["components.bar"], json!("waybar"));
    }

    #[test]
    fn arrows_move_the_mode_and_layout_selection() {
        let mut m = at(Step::Mode);
        m.update(Message::Key(Key::Down));
        assert_eq!(m.choices.mode, Mode::De);
        m.update(Message::Key(Key::Up));
        m.update(Message::Key(Key::Up));
        assert_eq!(m.choices.mode, Mode::Wm);
        let mut m = at(Step::Layout);
        m.update(Message::Key(Key::Down));
        assert_eq!(m.choices.tiling, Tiling::Dwindle);
    }

    #[test]
    fn apply_is_disabled_until_the_disks_name_is_typed_again() {
        let mut m = at(Step::Review);
        assert!(!m.can_apply());
        assert!(m.update(Message::Apply).is_empty());
        assert_eq!(m.step, Step::Review);

        let id = m.disk.clone().unwrap();
        // A prefix, a different case, a trailing space and the other disk's name
        // do not count.
        for wrong in [
            id[..id.len() - 1].to_owned(),
            id.to_uppercase(),
            format!("{id} "),
            crate::helper::fake_disks()[0].by_id.clone(),
        ] {
            m.update(Message::Confirm(wrong));
            assert!(!m.can_apply());
            assert!(m.update(Message::Apply).is_empty());
            assert!(m.update(Message::Key(Key::Enter)).is_empty());
            assert_eq!(m.step, Step::Review);
        }

        m.update(Message::Confirm(id));
        assert!(m.can_apply());
    }

    #[test]
    fn changing_the_disk_clears_the_typed_confirmation() {
        let mut m = review_ready();
        assert!(m.confirmed());
        for _ in 0..8 {
            m.update(Message::Back);
        }
        assert_eq!(m.step, Step::Disk);
        m.update(Message::SelectDisk(crate::helper::fake_disks()[0].by_id.clone()));
        assert!(m.confirm.is_empty());
    }

    #[test]
    fn apply_sends_one_request_and_empties_every_password_buffer() {
        let mut m = review_ready();
        let fx = m.update(Message::Apply);
        assert_eq!(m.step, Step::Install);
        assert_eq!(m.install.phase, Phase::Running);
        assert!(
            m.password.is_empty(),
            "the password buffer must be cleared after send"
        );
        assert!(m.password2.is_empty());
        assert!(m.passphrase.is_empty());

        let requests: Vec<&Request> = fx
            .iter()
            .filter_map(|e| match e {
                Effect::Apply(r) => Some(&**r),
                _ => None,
            })
            .collect();
        assert_eq!(requests.len(), 1);
        let r = requests[0];
        assert_eq!(r.password.as_str(), "correct horse");
        assert_eq!(r.plan.disk_by_id, crate::helper::fake_disks()[1].by_id);
        assert_eq!(r.plan.profile, Profile::Standard);
        assert_eq!(r.plan.locale, "en_US.UTF-8");
        assert_eq!(r.plan.timezone, "Europe/Berlin");
        assert_eq!(r.plan.username, "chase");
        // The plan carries catalog ids, never a package or a unit.
        assert_eq!(r.plan.candidates, ["ec-hyperion-bar", "ec-launcher", "ec-toasts"]);

        // The config writes come first, and only the wizard's own keys: the
        // whole seed, then the two `setup.` records.
        let keys: Vec<&str> = fx
            .iter()
            .filter_map(|e| match e {
                Effect::Config { key, .. } => Some(*key),
                _ => None,
            })
            .collect();
        let mut want: Vec<&str> = choices::SEED_KEYS.to_vec();
        want.extend(["setup.profile", "setup.complete"]);
        assert_eq!(keys, want);
        assert!(matches!(fx.last(), Some(Effect::Apply(_))));

        // A second Apply does nothing: nothing to send, and not in Review.
        assert!(m.update(Message::Apply).is_empty());
    }

    #[test]
    fn nothing_printable_from_the_model_or_the_effects_shows_a_secret() {
        let mut m = review_ready();
        m.update(Message::Password(Secret::new("tr0ub4dor-secret".into())));
        m.update(Message::Password2(Secret::new("tr0ub4dor-secret".into())));
        let printed = format!("{m:?} {:?}", Message::Password(m.password.clone()));
        assert!(!printed.contains("tr0ub4dor"));
        let fx = m.update(Message::Apply);
        assert!(!format!("{fx:?}").contains("tr0ub4dor"));
    }

    #[test]
    fn a_wifi_passphrase_is_cleared_after_join_and_never_survives_a_failure() {
        let mut m = at(Step::Network);
        m.update(Message::NetScanned(fake_snapshot(false)));
        m.update(Message::SelectAp("Lighthouse".into()));
        assert!(!m.can_join(), "too short to be a WPA passphrase");
        m.update(Message::Passphrase(Secret::new("hunter2".into())));
        assert!(!m.can_join());
        m.update(Message::Passphrase(Secret::new("correct horse".into())));
        assert!(m.can_join());
        let fx = m.update(Message::Join);
        assert!(m.passphrase.is_empty());
        assert!(m.joining);
        assert!(
            matches!(&fx[..], [Effect::NetJoin { ssid, secure: true, passphrase }]
            if ssid == "Lighthouse" && passphrase.as_str() == "correct horse")
        );
        assert!(!m.can_next(), "no leaving mid-join");
        m.update(Message::Joined(false));
        assert!(m.join_failed && !m.joining && m.passphrase.is_empty());
        m.update(Message::Joined(true));
        assert!(!m.join_failed);
    }

    #[test]
    fn an_open_network_needs_no_passphrase() {
        let mut m = at(Step::Network);
        m.update(Message::NetScanned(fake_snapshot(false)));
        m.update(Message::SelectAp("Cafe Meridian".into()));
        assert!(m.can_join());
    }

    #[test]
    fn choosing_a_language_writes_the_keyboard_live() {
        let mut m = at(Step::Language);
        let de = LANGUAGES.iter().position(|l| l.locale == "de_DE.UTF-8").unwrap();
        let fx = m.update(Message::Language(de));
        assert_eq!(m.layout, "de");
        assert_eq!(m.locale(), "de_DE.UTF-8");
        let writes: Vec<(&str, &Value)> = fx
            .iter()
            .filter_map(|e| match e {
                Effect::Config { key, value } => Some((*key, value)),
                _ => None,
            })
            .collect();
        assert_eq!(writes[0], ("input.kb-layout", &json!("de")));
        assert_eq!(writes[1], ("input.kb-variant", &json!("")));
        m.update(Message::Variant(Some("nodeadkeys".into())));
        assert_eq!(m.variant.as_deref(), Some("nodeadkeys"));
        m.update(Message::Variant(Some("no-such-variant".into())));
        assert_eq!(m.variant.as_deref(), Some("nodeadkeys"));
        m.update(Message::Layout("xx".into()));
        assert_eq!(m.layout, "de");
    }

    #[test]
    fn a_refused_keyboard_write_blocks_next_but_no_socket_does_not() {
        let mut m = at(Step::Keyboard);
        m.update(Message::ConfigResult(
            config::KB_LAYOUT,
            Err(WriteError::NoSocket),
        ));
        assert_eq!(m.kb_live, KbLive::Offline);
        assert!(m.can_next());
        m.update(Message::ConfigResult(
            config::KB_LAYOUT,
            Err(WriteError::Rejected),
        ));
        assert_eq!(m.kb_live, KbLive::Refused);
        assert!(!m.can_next());
        m.update(Message::Layout("us".into()));
        assert_eq!(m.kb_live, KbLive::Idle);
        m.update(Message::ConfigResult(config::KB_LAYOUT, Ok(())));
        assert_eq!(m.kb_live, KbLive::Live);
    }

    #[test]
    fn the_layout_filter_narrows_the_list() {
        let mut m = at(Step::Keyboard);
        m.update(Message::KbFilter("ger".into()));
        let v = m.visible_layouts();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].code, "de");
    }

    #[test]
    fn a_timezone_comes_only_from_the_list() {
        let mut m = at(Step::Timezone);
        let fx = m.update(Message::Zone("Asia/Tokyo".into()));
        assert_eq!(m.zone, "Asia/Tokyo");
        assert!(matches!(fx.as_slice(), [Effect::ReadClock(z)] if z == "Asia/Tokyo"));
        for bad in ["../../etc/passwd", "/etc/localtime", "Mars/Olympus", ""] {
            assert!(m.update(Message::Zone(bad.into())).is_empty());
            assert_eq!(m.zone, "Asia/Tokyo");
        }
        // A stale clock reading for another zone is dropped.
        m.update(Message::ZoneClock(
            "Europe/Berlin".into(),
            Some(ZoneClock {
                time: "00:00".into(),
                offset: "+0100".into(),
            }),
        ));
        assert_eq!(m.zone_clock, None);
    }

    #[test]
    fn typing_a_place_picks_the_best_match_and_reads_its_clock() {
        let mut m = at(Step::Timezone);
        assert_eq!(m.zone, "Europe/Berlin", "the guess is preselected");
        assert!(m.zone_results().is_empty(), "nothing typed, nothing listed");

        let fx = m.update(Message::ZoneQuery("New York".into()));
        assert_eq!(m.zone, "America/New_York");
        assert!(matches!(fx.as_slice(), [Effect::ReadClock(z)] if z == "America/New_York"));

        m.update(Message::ZoneQuery("us eastern".into()));
        assert_eq!(m.zone, "America/New_York", "a choice still in the results stays");

        m.update(Message::ZoneQuery("Tokyo".into()));
        assert_eq!(m.zone, "Asia/Tokyo");

        let fx = m.update(Message::ZoneQuery("us pacific".into()));
        assert_eq!(m.zone, "America/Los_Angeles");
        assert_eq!(fx.len(), 1);

        // No match, or an emptied box, leaves the choice alone.
        let fx = m.update(Message::ZoneQuery("atlantis".into()));
        assert!(fx.is_empty() && m.zone_results().is_empty());
        assert_eq!(m.zone, "America/Los_Angeles");
        m.update(Message::ZoneQuery(String::new()));
        assert_eq!(m.zone, "America/Los_Angeles");
        assert!(m.can_next());
    }

    #[test]
    fn arrow_keys_walk_the_search_results() {
        let mut m = at(Step::Timezone);
        m.update(Message::Zone("Asia/Tokyo".into()));
        m.update(Message::ZoneQuery("eur".into()));
        let first = m.zone_results()[0].zone.clone();
        assert_eq!(m.zone, first);
        m.update(Message::Key(Key::Down));
        let second = m.zone_results()[1].zone.clone();
        assert_eq!(m.zone, second);
        m.update(Message::Key(Key::Up));
        assert_eq!(m.zone, first);
    }

    #[test]
    fn more_options_shut_again_on_every_step_change() {
        let mut m = at(Step::Keyboard);
        m.update(Message::More(true));
        assert!(m.more);
        m.update(Message::Next);
        assert!(!m.more);
    }

    #[test]
    fn an_empty_disk_list_is_a_state_that_can_be_rescanned() {
        let mut m = at(Step::Disk);
        m.update(Message::DisksLoaded(Ok(vec![])));
        assert!(matches!(&m.disks, Load::Ready(v) if v.is_empty()));
        assert!(!m.can_next(), "no disk, no way forward");
        assert!(m.selected_disk().is_none());
        m.update(Message::Key(Key::Down));
        assert_eq!(m.disk, None);
        let fx = m.update(Message::ReloadDisks);
        assert!(matches!(fx.as_slice(), [Effect::LoadDisks]));
        assert_eq!(m.disks, Load::Loading);
        m.update(Message::DisksLoaded(Ok(crate::helper::fake_disks())));
        assert!(matches!(&m.disks, Load::Ready(v) if !v.is_empty()));
    }

    #[test]
    fn helper_progress_drives_the_install_to_done() {
        let mut m = review_ready();
        m.update(Message::Apply);
        let p = |stage, pct, failed| {
            Message::Helper(HelperEvent::Progress(Progress {
                stage,
                pct,
                msg: "x".into(),
                failed,
                enroll_code: None,
            }))
        };
        m.update(p(Stage::Pacstrap, 40, false));
        assert_eq!((m.install.phase, m.install.pct), (Phase::Running, 40));
        m.update(p(Stage::Done, 100, false));
        assert_eq!(m.install.phase, Phase::Done);
        m.update(Message::Helper(HelperEvent::Ended { clean: true }));
        assert_eq!(m.install.phase, Phase::Done);
        assert!(!m.can_back(), "no going back over a finished install");
    }

    #[test]
    fn a_failure_names_its_stage_and_back_lands_on_identity_to_retype_the_password() {
        let mut m = review_ready();
        m.update(Message::Apply);
        m.update(Message::Helper(HelperEvent::Progress(Progress {
            stage: Stage::Pacstrap,
            pct: 44,
            msg: "package download failed".into(),
            failed: true,
            enroll_code: None,
        })));
        assert_eq!(m.install.phase, Phase::Failed);
        assert_eq!(m.install.failed_at, Some(Stage::Pacstrap));
        assert!(touched_disk(Stage::Pacstrap));
        assert!(!touched_disk(Stage::Preflight));
        assert!(m.can_back());
        m.update(Message::Back);
        assert_eq!(m.step, Step::Identity);
        assert_eq!(m.install.phase, Phase::Idle);
        assert!(
            !m.can_next(),
            "the password was cleared, so it has to be entered again"
        );
    }

    #[test]
    fn a_stream_that_ends_without_a_verdict_is_a_failure_with_a_fixed_sentence() {
        let mut m = review_ready();
        m.update(Message::Apply);
        m.update(Message::Helper(HelperEvent::Ended { clean: false }));
        assert_eq!(m.install.phase, Phase::Failed);
        assert_eq!(m.install.note, "the installer stopped before it finished");
    }

    #[test]
    fn restart_is_offered_only_when_the_install_is_over() {
        let mut m = review_ready();
        m.update(Message::Apply);
        assert!(m.update(Message::Restart).is_empty());
        assert!(m.update(Message::Key(Key::Enter)).is_empty());
        m.update(Message::Helper(HelperEvent::Progress(Progress {
            stage: Stage::Done,
            pct: 100,
            msg: "installed".into(),
            failed: false,
            enroll_code: None,
        })));
        let fx = m.update(Message::Restart);
        assert!(matches!(fx.as_slice(), [Effect::Reboot]));
        // Not twice.
        assert!(m.update(Message::Restart).is_empty());
        m.update(Message::Restarted(Err("the restart was refused".into())));
        assert!(m.install.restart_error.is_some());
    }

    #[test]
    fn restart_is_offered_after_a_failure_but_enter_does_not_fire_it() {
        let mut m = review_ready();
        m.update(Message::Apply);
        m.update(Message::Helper(HelperEvent::Ended { clean: false }));
        assert_eq!(m.install.phase, Phase::Failed);
        assert!(m.update(Message::Key(Key::Enter)).is_empty());
        let fx = m.update(Message::Restart);
        assert!(matches!(fx.as_slice(), [Effect::Reboot]));
    }

    #[test]
    fn enter_advances_and_escape_goes_back_and_tab_moves_focus() {
        let mut m = at(Step::Language);
        m.update(Message::Key(Key::Enter));
        assert_eq!(m.step, Step::Keyboard);
        m.update(Message::Key(Key::Escape));
        assert_eq!(m.step, Step::Language);
        assert!(matches!(
            m.update(Message::Key(Key::Tab)).as_slice(),
            [Effect::FocusNext]
        ));
        assert!(matches!(
            m.update(Message::Key(Key::BackTab)).as_slice(),
            [Effect::FocusPrev]
        ));
    }

    #[test]
    fn entering_review_and_identity_focuses_the_field_that_is_wanted() {
        let mut m = at(Step::Disk);
        m.update(Message::DisksLoaded(Ok(crate::helper::fake_disks())));
        m.update(Message::SelectDisk(crate::helper::fake_disks()[1].by_id.clone()));
        let fx = m.update(Message::Next);
        assert!(matches!(fx.as_slice(), [Effect::Focus(ids::USERNAME)]));
    }

    #[test]
    fn stage_order_puts_confirm_before_the_first_write() {
        assert!(stage_rank(Stage::Confirm) < stage_rank(Stage::Partition));
        assert!(stage_rank(Stage::Validate) < stage_rank(Stage::Preflight));
        assert_eq!(STAGE_ORDER.last(), Some(&Stage::Done));
    }
    #[test]
    fn arrows_do_nothing_on_the_keyboard_step_while_the_list_is_hidden() {
        let mut m = at(Step::Keyboard);
        let before = m.layout.clone();
        m.update(Message::More(true));
        assert!(m.update(Message::Key(Key::Down)).is_empty());
        assert_eq!(m.layout, before);
    }

    #[test]
    fn arrows_move_one_row_from_a_layout_the_filter_hides() {
        let mut m = at(Step::Keyboard);
        m.update(Message::Layout("us".into()));
        let pos = m.layouts.iter().position(|l| l.code == "us").unwrap();
        m.update(Message::KbFilter("zzzz-no-such".into()));
        assert!(m.visible_layouts().is_empty());
        m.update(Message::Key(Key::Down));
        assert_eq!(m.layout, m.layouts[pos + 1].code);
        m.update(Message::Key(Key::Up));
        assert_eq!(m.layout, m.layouts[pos].code);
    }

    #[test]
    fn enter_in_the_keyboard_test_field_advances_and_in_the_filter_applies_it() {
        // The test field submits `Key(Enter)`: the step is complete, so it advances.
        let mut m = at(Step::Keyboard);
        m.update(Message::Key(Key::Enter));
        assert_eq!(m.step, Step::Keyboard.next(false).unwrap());

        // The filter picks the first layout it shows and hands focus to the
        // test field; the step has not moved yet.
        let mut m = at(Step::Keyboard);
        m.update(Message::KbFilter("ger".into()));
        let first = m.visible_layouts()[0].code.clone();
        let fx = m.update(Message::KbFilterSubmit);
        assert_eq!(m.layout, first);
        assert_eq!(m.step, Step::Keyboard);
        assert!(fx
            .iter()
            .any(|e| matches!(e, Effect::Focus(id) if *id == ids::KB_TEST)));

        // With nothing typed it is a plain Enter.
        let mut m = at(Step::Keyboard);
        m.update(Message::KbFilterSubmit);
        assert_eq!(m.step, Step::Keyboard.next(false).unwrap());

        // A filter that matches nothing leaves the layout alone and still moves on.
        let mut m = at(Step::Keyboard);
        let before = m.layout.clone();
        m.update(Message::KbFilter("zzzz-no-such".into()));
        m.update(Message::KbFilterSubmit);
        assert_eq!(m.layout, before);
        assert_eq!(m.step, Step::Keyboard.next(false).unwrap());
    }

    #[test]
    fn enter_in_the_last_identity_field_advances_or_surfaces_the_problem() {
        let mut m = at(Step::Identity);
        fill_identity(&mut m);
        m.update(Message::Key(Key::Enter));
        assert_eq!(m.step, Step::Identity.next(false).unwrap());

        // A bad host name is the problem, and Enter from that field says so too.
        let mut m = at(Step::Identity);
        fill_identity(&mut m);
        m.hostname = "Bad Host".into();
        m.update(Message::Key(Key::Enter));
        assert_eq!(m.step, Step::Identity);
        assert!(m.more);
    }

    #[test]
    fn the_host_name_follows_the_user_until_typed() {
        let mut m = model();
        assert_eq!(m.hostname, "eclipse-7f3a");
        m.update(Message::Username("chase".into()));
        assert_eq!(m.hostname, "chase-framework");
        m.update(Message::Hostname("desk".into()));
        m.update(Message::Username("robin".into()));
        assert_eq!(m.hostname, "desk");
    }

    #[test]
    fn a_bad_hidden_host_name_is_brought_into_view() {
        let mut m = at(Step::Identity);
        fill_identity(&mut m);
        m.hostname = "Bad Host".into();
        assert!(!m.more);

        // Enter from the last password field lands on the host name first.
        let fx = m.update(Message::Key(Key::Enter));
        assert_eq!(m.step, Step::Identity);
        assert!(m.more);
        assert!(fx
            .iter()
            .any(|e| matches!(e, Effect::Focus(id) if *id == ids::HOSTNAME)));

        // It cannot be hidden again while it is the problem.
        m.update(Message::More(false));
        assert!(m.more);

        // Continue does the same from a closed state.
        m.more = false;
        m.update(Message::Next);
        assert!(m.more);

        m.update(Message::Hostname("eclipse-1".into()));
        m.update(Message::More(false));
        assert!(!m.more);
        m.update(Message::Next);
        assert_eq!(m.step, Step::Profile);
    }

    #[test]
    fn the_clock_runs_only_while_the_install_runs_and_resets_on_a_report() {
        let mut m = at(Step::Review);
        m.update(Message::Tick);
        assert_eq!(m.install.elapsed, 0, "not installing yet");
        m.step = Step::Install;
        m.install.phase = Phase::Running;
        m.update(Message::Tick);
        m.update(Message::Tick);
        assert_eq!((m.install.elapsed, m.install.quiet), (2, 2));
        m.update(Message::Helper(HelperEvent::Progress(Progress {
            stage: Stage::Pacstrap,
            pct: 30,
            msg: "installing packages".into(),
            failed: false,
            enroll_code: None,
        })));
        assert_eq!((m.install.elapsed, m.install.quiet), (2, 0));
    }

    // ----------------------------------------------------- disk encryption

    use std::sync::atomic::{AtomicU8, Ordering};

    static SEED: AtomicU8 = AtomicU8::new(1);

    /// Deterministic but different on every call.
    fn counting_entropy() -> Option<[u8; 20]> {
        let n = SEED.fetch_add(1, Ordering::SeqCst);
        let mut b = [0u8; 20];
        for (i, x) in b.iter_mut().enumerate() {
            *x = n.wrapping_mul(37).wrapping_add(i as u8 * 11);
        }
        Some(b)
    }

    fn no_entropy() -> Option<[u8; 20]> {
        None
    }

    const PASS: &str = "correct horse battery";

    fn encrypted(step: Step) -> Model {
        let mut m = model();
        m.entropy = counting_entropy;
        m.update(Message::Begin);
        m.update(Message::ToggleEncrypt(true));
        // Walk by hand so the flow goes through the passphrase step.
        let route = [
            Step::Keyboard,
            Step::Timezone,
            Step::Network,
            Step::Disk,
            Step::Passphrase,
            Step::Identity,
            Step::Profile,
            Step::Mode,
            Step::Layout,
            Step::Components,
            Step::Appearance,
            Step::Apps,
            Step::Review,
        ];
        for target in route {
            if m.step == step {
                break;
            }
            match m.step {
                Step::Network => {
                    m.update(Message::NetScanned(fake_snapshot(true)));
                }
                Step::Disk => {
                    m.update(Message::DisksLoaded(Ok(crate::helper::fake_disks())));
                    let id = crate::helper::fake_disks()[1].by_id.clone();
                    m.update(Message::SelectDisk(id));
                }
                Step::Passphrase => fill_pass(&mut m),
                Step::Identity => fill_identity(&mut m),
                _ => {}
            }
            m.update(Message::Next);
            assert_eq!(m.step, target, "could not reach {target:?}");
        }
        assert_eq!(m.step, step);
        m
    }

    fn fill_pass(m: &mut Model) {
        m.update(Message::DiskPass(Secret::new(PASS.into())));
        m.update(Message::DiskPass2(Secret::new(PASS.into())));
    }

    #[test]
    fn encryption_is_off_by_default_and_holds_nothing() {
        let m = model();
        assert!(!m.encrypt && !m.recovery_saved);
        assert!(m.disk_pass.is_empty() && m.disk_pass2.is_empty() && m.recovery_key.is_empty());
        assert!(!m.recovery_blocks_apply());
    }

    #[test]
    fn ticking_on_makes_a_valid_key_and_each_tick_makes_a_new_one() {
        let mut m = model();
        m.entropy = counting_entropy;
        m.update(Message::ToggleEncrypt(true));
        assert!(m.encrypt && valid_recovery_key(m.recovery_key.as_str()));
        assert!(m.recovery_blocks_apply());
        let first = m.recovery_key.as_str().to_owned();
        m.update(Message::ToggleEncrypt(true));
        assert_eq!(
            m.recovery_key.as_str(),
            first,
            "ticking an already ticked box is a no-op"
        );
        m.update(Message::ToggleEncrypt(false));
        m.update(Message::ToggleEncrypt(true));
        assert!(valid_recovery_key(m.recovery_key.as_str()));
        assert_ne!(m.recovery_key.as_str(), first);
    }

    #[test]
    fn no_randomness_means_no_encryption() {
        let mut m = model();
        m.entropy = no_entropy;
        m.update(Message::ToggleEncrypt(true));
        assert!(!m.encrypt && m.recovery_key.is_empty());
    }

    #[test]
    fn unticking_wipes_every_secret() {
        let mut m = model();
        m.entropy = counting_entropy;
        m.update(Message::ToggleEncrypt(true));
        fill_pass(&mut m);
        m.update(Message::RecoverySaved(true));
        assert!(m.recovery_saved && !m.recovery_blocks_apply());
        m.update(Message::ToggleEncrypt(false));
        assert!(!m.encrypt && !m.recovery_saved);
        assert!(m.disk_pass.is_empty() && m.disk_pass2.is_empty() && m.recovery_key.is_empty());
        // With it off, secrets are not even accepted.
        m.update(Message::DiskPass(Secret::new(PASS.into())));
        m.update(Message::RecoverySaved(true));
        assert!(m.disk_pass.is_empty() && !m.recovery_saved);
    }

    #[test]
    fn the_flow_skips_the_passphrase_step_when_off() {
        let mut m = at(Step::Disk);
        m.update(Message::DisksLoaded(Ok(crate::helper::fake_disks())));
        let id = crate::helper::fake_disks()[1].by_id.clone();
        m.update(Message::SelectDisk(id));
        m.update(Message::Next);
        assert_eq!(m.step, Step::Identity);
        m.update(Message::Back);
        assert_eq!(m.step, Step::Disk);
        m.update(Message::Key(Key::Enter));
        assert_eq!(m.step, Step::Identity);
        m.update(Message::Key(Key::Escape));
        assert_eq!(m.step, Step::Disk);
    }

    #[test]
    fn the_flow_goes_through_the_passphrase_step_when_on() {
        let mut m = encrypted(Step::Disk);
        m.update(Message::DisksLoaded(Ok(crate::helper::fake_disks())));
        let id = crate::helper::fake_disks()[1].by_id.clone();
        m.update(Message::SelectDisk(id));
        let fx = m.update(Message::Next);
        assert_eq!(m.step, Step::Passphrase);
        assert_eq!(Step::Passphrase.title(), "Passphrase");
        assert!(matches!(fx.as_slice(), [Effect::Focus(ids::DISK_PASS)]));
        fill_pass(&mut m);
        m.update(Message::Key(Key::Enter));
        assert_eq!(m.step, Step::Identity);
        m.update(Message::Back);
        assert_eq!(m.step, Step::Passphrase);
        m.update(Message::Back);
        assert_eq!(m.step, Step::Disk);
        assert!(!m.disk_pass.is_empty(), "going back keeps what was typed");
    }

    #[test]
    fn progress_counts_only_the_active_steps() {
        let off = at(Step::Review);
        assert_eq!((off.position(), off.counted()), (Some(13), 13));
        let id = at(Step::Identity);
        assert_eq!(id.position(), Some(6));
        let on = encrypted(Step::Review);
        assert_eq!((on.position(), on.counted()), (Some(14), 14));
        let pass = encrypted(Step::Passphrase);
        assert_eq!(pass.position(), Some(6));
        assert_eq!(encrypted(Step::Identity).position(), Some(7));
        assert_eq!(model().position(), None);
        // Every active step is numbered 1..=counted with no gap, either way.
        for enc in [false, true] {
            let active: Vec<usize> = Step::ALL.iter().filter_map(|s| s.position(enc)).collect();
            assert_eq!(active, (1..=Step::counted(enc)).collect::<Vec<_>>());
        }
    }

    #[test]
    fn the_passphrase_step_needs_a_long_enough_matching_passphrase() {
        let mut m = encrypted(Step::Passphrase);
        assert!(!m.can_next());
        assert!(m.passphrase_problem().is_some());
        m.update(Message::DiskPass(Secret::new("short".into())));
        m.update(Message::DiskPass2(Secret::new("short".into())));
        assert!(!m.can_next(), "too short");
        assert_eq!(
            m.passphrase_problem(),
            Some("The passphrase needs at least 10 characters.")
        );
        m.update(Message::DiskPass(Secret::new(PASS.into())));
        assert!(!m.can_next(), "does not match");
        assert_eq!(
            m.passphrase_problem(),
            Some("The two passphrases are not the same.")
        );
        m.update(Message::DiskPass2(Secret::new(PASS.into())));
        assert!(m.can_next() && m.passphrase_problem().is_none());
        m.update(Message::DiskPass(Secret::new("a line\nbreak here".into())));
        m.update(Message::DiskPass2(Secret::new("a line\nbreak here".into())));
        assert!(!m.can_next(), "no line breaks");
        assert!(!m.passphrase_problem().unwrap().contains("break here"));
    }

    #[test]
    fn review_is_held_until_the_key_is_saved() {
        let mut m = encrypted(Step::Review);
        let id = m.disk.clone().unwrap();
        m.update(Message::Confirm(id));
        assert!(m.recovery_blocks_apply() && !m.can_apply());
        assert!(m.update(Message::Apply).is_empty());
        assert_eq!(m.step, Step::Review);
        m.update(Message::RecoverySaved(true));
        assert!(!m.recovery_blocks_apply() && m.can_apply());
        m.update(Message::RecoverySaved(false));
        assert!(!m.can_apply());
    }

    #[test]
    fn the_request_carries_the_secrets_and_the_model_keeps_none() {
        let mut m = encrypted(Step::Review);
        let id = m.disk.clone().unwrap();
        m.update(Message::Confirm(id));
        m.update(Message::RecoverySaved(true));
        let key = m.recovery_key.as_str().to_owned();
        let fx = m.update(Message::Apply);
        let req = fx
            .into_iter()
            .find_map(|e| match e {
                Effect::Apply(r) => Some(r),
                _ => None,
            })
            .expect("an apply effect");
        assert!(req.plan.encrypt);
        assert_eq!(req.passphrase.as_str(), PASS);
        assert_eq!(req.recovery_key.as_str(), key);
        assert!(m.disk_pass.is_empty() && m.disk_pass2.is_empty() && m.recovery_key.is_empty());
        assert!(m.password.is_empty() && !m.recovery_saved);
        assert!(m.encrypt, "the choice stays; the secrets do not");
    }

    #[test]
    fn with_encryption_off_the_request_carries_no_secrets() {
        let mut m = review_ready();
        let fx = m.update(Message::Apply);
        let req = fx
            .into_iter()
            .find_map(|e| match e {
                Effect::Apply(r) => Some(r),
                _ => None,
            })
            .expect("an apply effect");
        assert!(!req.plan.encrypt);
        assert!(req.passphrase.is_empty() && req.recovery_key.is_empty());
    }

    #[test]
    fn a_failed_install_goes_back_to_a_fresh_key_and_the_passphrase() {
        let mut m = encrypted(Step::Review);
        let id = m.disk.clone().unwrap();
        m.update(Message::Confirm(id));
        m.update(Message::RecoverySaved(true));
        let old = m.recovery_key.as_str().to_owned();
        assert!(!old.is_empty());
        m.update(Message::Apply);
        m.install.phase = Phase::Failed;
        m.update(Message::Back);
        assert_eq!(m.step, Step::Passphrase);
        assert!(valid_recovery_key(m.recovery_key.as_str()));
        assert_ne!(m.recovery_key.as_str(), old);
        assert!(!m.recovery_saved && m.disk_pass.is_empty());
        assert!(!m.can_next());
    }

    #[test]
    fn secrets_never_show_in_debug_output() {
        let mut m = encrypted(Step::Passphrase);
        fill_pass(&mut m);
        let key = m.recovery_key.as_str().to_owned();
        let text = format!("{m:?}");
        assert!(!text.contains(PASS) && !text.contains(&key));
        for msg in [
            Message::DiskPass(Secret::new(PASS.into())),
            Message::DiskPass2(Secret::new(PASS.into())),
        ] {
            assert!(!format!("{msg:?}").contains(PASS));
        }
    }

    #[test]
    fn changing_profile_or_disk_neither_leaks_nor_drops_the_encryption_state() {
        let mut m = encrypted(Step::Disk);
        fill_pass(&mut m);
        let key = m.recovery_key.as_str().to_owned();
        m.update(Message::RecoverySaved(true));
        let other = crate::helper::fake_disks()[0].by_id.clone();
        m.update(Message::SelectDisk(other));
        m.update(Message::Profile(Profile::Standard));
        assert!(m.encrypt && m.recovery_key.as_str() == key && m.disk_pass.as_str() == PASS);
        let text = format!("{m:?}");
        assert!(!text.contains(PASS) && !text.contains(&key));
        // And unticking afterwards leaves nothing behind.
        m.update(Message::ToggleEncrypt(false));
        assert!(m.disk_pass.is_empty() && m.recovery_key.is_empty() && !m.recovery_saved);
    }
}
