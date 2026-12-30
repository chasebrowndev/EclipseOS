// SPDX-License-Identifier: AGPL-3.0-only
//! Bluetooth and wifi, over the same `ec_services` clients the pages use.

use std::time::{Duration, Instant};

use ec_services::bluetooth::{self, Client, Command, DeviceState, State, Update, Watch};
use ec_services::status::{self, Actions, Event, Events, PairingAgent, WifiDetail};
use serde_json::{json, Value};

use crate::cli::Args;
use crate::{data, done, dry, usage, Fail, Res};

// ---- bluetooth -------------------------------------------------------------

const NOT_RUNNING: &str = "the Bluetooth service (ec-bluetoothd) is not running";

struct Bt {
    watch: Watch,
    client: Client,
    state: State,
}

impl Bt {
    fn open() -> Result<Bt, Fail> {
        let client = Client::connect().map_err(|e| format!("no session bus: {e}"))?;
        let watch = bluetooth::watch();
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            match watch.try_recv() {
                Some(Update::State(state)) => return Ok(Bt { watch, client, state }),
                Some(Update::Unavailable) => break,
                None if Instant::now() >= until => break,
                None => std::thread::sleep(Duration::from_millis(50)),
            }
        }
        Err(Fail::Error(NOT_RUNNING.into()))
    }

    fn send(&self, command: &Command) -> Result<(), Fail> {
        self.client
            .send(command)
            .map_err(|e| Fail::Error(format!("the Bluetooth service refused: {e}")))
    }

    /// Fold pictures until `verdict` answers or `limit` passes (`None`).
    fn until(
        &mut self,
        limit: Duration,
        verdict: impl Fn(&State) -> Option<Result<(), String>>,
    ) -> Result<Option<()>, Fail> {
        let end = Instant::now() + limit;
        loop {
            if let Some(v) = verdict(&self.state) {
                return v.map(Some).map_err(Fail::Error);
            }
            match self.watch.try_recv() {
                Some(Update::State(s)) => self.state = s,
                Some(Update::Unavailable) => return Err(Fail::Error(NOT_RUNNING.into())),
                None if Instant::now() >= end => return Ok(None),
                None => std::thread::sleep(Duration::from_millis(50)),
            }
        }
    }
}

fn picture(state: &State) -> Value {
    serde_json::from_str(&state.to_json()).unwrap_or(Value::Null)
}

fn find<'a>(state: &'a State, addr: &str) -> Option<&'a DeviceState> {
    state.devices.iter().find(|d| d.addr == addr)
}

fn address(a: &Args) -> Result<String, Fail> {
    let [addr] = a.exactly()?;
    bluetooth::canonical(addr).ok_or_else(|| usage("not a Bluetooth address (AA:BB:CC:DD:EE:FF)"))
}

pub fn bt_list(a: &Args) -> Res {
    a.exactly::<0>()?;
    data(picture(&Bt::open()?.state))
}

pub fn bt_on(a: &Args) -> Res {
    power(a, true)
}

pub fn bt_off(a: &Args) -> Res {
    power(a, false)
}

fn power(a: &Args, on: bool) -> Res {
    a.exactly::<0>()?;
    let word = if on { "on" } else { "off" };
    if a.dry_run {
        return dry(json!({"would": format!("turn Bluetooth {word}")}));
    }
    let mut bt = Bt::open()?;
    if !bt.state.adapter.present {
        return Err(Fail::Error("no Bluetooth adapter found".into()));
    }
    if bt.state.adapter.powered == on {
        return done(false, format!("Bluetooth is already {word}."));
    }
    bt.send(&Command::SetPowered(on))?;
    bt.until(Duration::from_secs(10), |s| {
        (s.adapter.powered == on).then_some(Ok(()))
    })?
    .ok_or_else(|| {
        Fail::Error(format!(
            "the radio did not turn {word}: {}",
            bt.state.adapter.reason
        ))
    })?;
    done(true, format!("Bluetooth is {word}."))
}

pub fn bt_scan(a: &Args) -> Res {
    a.exactly::<0>()?;
    let secs: u64 = match a.opt("--seconds") {
        None => 10,
        Some(s) => s
            .parse()
            .ok()
            .filter(|n| (1..=120).contains(n))
            .ok_or_else(|| usage("--seconds takes 1 to 120"))?,
    };
    if a.dry_run {
        return dry(json!({"would": format!("scan for {secs} seconds")}));
    }
    let mut bt = Bt::open()?;
    powered(&bt.state)?;
    // The lease lasts as long as this connection.
    bt.send(&Command::StartDiscovery)?;
    bt.until(Duration::from_secs(secs), |_| None)?;
    let found = picture(&bt.state);
    let _ = bt.client.send(&Command::StopDiscovery);
    data(found)
}

fn powered(state: &State) -> Result<(), Fail> {
    if !state.adapter.present {
        return Err(Fail::Error("no Bluetooth adapter found".into()));
    }
    if !state.adapter.powered {
        return Err(Fail::Error("Bluetooth is off; run `bluetooth on` first".into()));
    }
    Ok(())
}

/// The device's own complaint, if it has one that `before` did not.
fn complaint(state: &State, addr: &str, before: &str) -> Option<String> {
    let d = find(state, addr)?;
    (!d.reason.is_empty() && d.reason != before).then(|| d.reason.clone())
}

/// What the picture says about a pairing asked for.
pub(crate) fn pair_verdict(state: &State, addr: &str, before: &str) -> Option<Result<(), String>> {
    if find(state, addr).is_some_and(|d| d.paired && d.connected) {
        return Some(Ok(()));
    }
    complaint(state, addr, before).map(Err)
}

pub fn bt_pair(a: &Args) -> Res {
    let addr = address(a)?;
    if a.dry_run {
        return dry(json!({"would": "pair, trust and connect", "addr": addr}));
    }
    let mut bt = Bt::open()?;
    powered(&bt.state)?;
    if find(&bt.state, &addr).is_some_and(|d| d.paired && d.connected) {
        return done(false, "Already paired and connected.");
    }
    bt.send(&Command::StartDiscovery)?;
    bt.until(Duration::from_secs(20), |s| find(s, &addr).map(|_| Ok(())))?
        .ok_or_else(|| Fail::Error("device not found; put it in pairing mode and try again".into()))?;
    let before = find(&bt.state, &addr)
        .map(|d| d.reason.clone())
        .unwrap_or_default();
    bt.send(&Command::Pair(addr.clone()))?;
    let answered = bt.until(Duration::from_secs(60), |s| pair_verdict(s, &addr, &before));
    let _ = bt.client.send(&Command::StopDiscovery);
    const HINT: &str = "a device that wants a PIN or a yes needs ec-pairing and a person at the screen";
    match answered {
        Ok(Some(())) => done(true, "Paired and connected."),
        Ok(None) if find(&bt.state, &addr).is_some_and(|d| d.paired) => {
            done(true, "Paired; it has not connected yet.")
        }
        Ok(None) => Err(Fail::Error(format!("pairing was not answered; {HINT}"))),
        Err(Fail::Error(why)) => Err(Fail::Error(format!("{why} ({HINT})"))),
        Err(e) => Err(e),
    }
}

/// Connect, disconnect and forget: one command, then the picture agreeing.
fn act(
    a: &Args,
    verb: &str,
    command: fn(String) -> Command,
    reached: fn(Option<&DeviceState>) -> bool,
) -> Res {
    let addr = address(a)?;
    if a.dry_run {
        return dry(json!({"would": verb, "addr": addr}));
    }
    let mut bt = Bt::open()?;
    let Some(before) = find(&bt.state, &addr).map(|d| d.reason.clone()) else {
        return Err(Fail::Error("no such device; see `bluetooth list`".into()));
    };
    // `disconnect` is sent even to a device that is off: it also stops the reconnecting.
    if verb != "disconnect" && reached(find(&bt.state, &addr)) {
        return done(false, format!("Nothing to {verb}."));
    }
    bt.send(&command(addr.clone()))?;
    let answered = bt.until(Duration::from_secs(30), |s| {
        if reached(find(s, &addr)) {
            return Some(Ok(()));
        }
        complaint(s, &addr, &before).map(Err)
    })?;
    if answered.is_none() {
        let why = find(&bt.state, &addr)
            .map(|d| d.reason.clone())
            .unwrap_or_default();
        return Err(Fail::Error(format!("could not {verb} the device in time. {why}")));
    }
    done(true, format!("Done: {verb}."))
}

pub fn bt_connect(a: &Args) -> Res {
    act(a, "connect", Command::Connect, |d| d.is_some_and(|d| d.connected))
}

pub fn bt_disconnect(a: &Args) -> Res {
    act(a, "disconnect", Command::Disconnect, |d| {
        d.is_some_and(|d| !d.connected)
    })
}

pub fn bt_forget(a: &Args) -> Res {
    act(a, "forget", Command::Forget, |d| {
        d.is_none_or(|d| !d.paired && !d.connected)
    })
}

// ---- wifi ------------------------------------------------------------------

fn network() -> Result<(Actions, Events), Fail> {
    status::actions(PairingAgent::None).map_err(|e| Fail::Error(format!("no system bus: {e}")))
}

/// Read events until `pick` takes one.
fn wait<T>(events: &Events, mut pick: impl FnMut(Event) -> Option<T>) -> Result<T, Fail> {
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        if let Some(t) = events
            .recv_timeout(Duration::from_millis(200))
            .and_then(&mut pick)
        {
            return Ok(t);
        }
    }
    Err(Fail::Error("the network service did not answer".into()))
}

fn saved(actions: &Actions, events: &Events) -> Result<Vec<String>, Fail> {
    actions.wifi_saved();
    wait(events, |e| match e {
        Event::WifiSaved(s) => Some(s),
        _ => None,
    })
}

fn link(actions: &Actions, events: &Events) -> Result<Option<WifiDetail>, Fail> {
    actions.wifi_detail();
    wait(events, |e| match e {
        Event::WifiDetail(d) => Some(d),
        _ => None,
    })
}

fn link_json(d: &WifiDetail) -> Value {
    json!({
        "ssid": d.ssid,
        "interface": d.interface,
        "signal": d.signal,
        "band": d.band(),
        "security": format!("{:?}", d.security),
        "ipv4": d.ipv4,
        "ipv6": d.ipv6,
        "gateway": d.gateway,
        "dns": d.dns,
        "mac": d.mac,
        "link_speed_mbps": d.link_speed_mbps,
        "rx_bytes_per_s": d.rx_rate,
        "tx_bytes_per_s": d.tx_rate,
    })
}

pub fn wifi_list(a: &Args) -> Res {
    a.exactly::<0>()?;
    let (actions, events) = network()?;
    let saved = saved(&actions, &events)?;
    let current = link(&actions, &events)?;
    data(json!({"saved": saved, "current": current.as_ref().map(link_json)}))
}

pub fn wifi_show(a: &Args) -> Res {
    let [ssid] = a.exactly()?;
    let (actions, events) = network()?;
    let is_saved = saved(&actions, &events)?.iter().any(|s| s == ssid);
    let current = link(&actions, &events)?.filter(|d| d.ssid == ssid);
    if !is_saved && current.is_none() {
        return Err(Fail::Error(format!("no saved network called {ssid}")));
    }
    data(json!({
        "ssid": ssid,
        "saved": is_saved,
        "connected": current.is_some(),
        "link": current.as_ref().map(link_json),
    }))
}

pub fn wifi_forget(a: &Args) -> Res {
    let [ssid] = a.exactly()?;
    let (actions, events) = network()?;
    if !saved(&actions, &events)?.iter().any(|s| s == ssid) {
        return Err(Fail::Error(format!("no saved network called {ssid}")));
    }
    if a.dry_run {
        return dry(json!({"would": "forget", "ssid": ssid}));
    }
    actions.wifi_forget(ssid.to_owned());
    // The service reports a refusal, then always resends the list.
    let mut refused = None;
    wait(&events, |e| match e {
        Event::Failed { reason, .. } => {
            refused = Some(reason);
            None
        }
        Event::WifiSaved(_) => Some(()),
        _ => None,
    })?;
    match refused {
        Some(why) => Err(Fail::Error(why)),
        None => done(true, format!("Forgot {ssid}.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ec_services::bluetooth::Health;
    use ec_services::status::BtKind;

    const A: &str = "AA:BB:CC:DD:EE:01";

    fn state(paired: bool, connected: bool, reason: &str) -> State {
        State {
            devices: vec![DeviceState {
                addr: A.into(),
                name: "K".into(),
                kind: BtKind::Input,
                paired,
                trusted: paired,
                connected,
                battery: None,
                health: Health::Ok,
                reason: reason.into(),
                action: String::new(),
            }],
            ..State::default()
        }
    }

    #[test]
    fn pairing_ends_on_success_or_a_new_complaint_only() {
        assert_eq!(pair_verdict(&state(false, false, ""), A, ""), None);
        assert_eq!(pair_verdict(&state(true, true, ""), A, ""), Some(Ok(())));
        assert_eq!(
            pair_verdict(&state(false, false, "no"), A, ""),
            Some(Err("no".into()))
        );
        assert_eq!(pair_verdict(&state(false, false, "old"), A, "old"), None);
    }
}
