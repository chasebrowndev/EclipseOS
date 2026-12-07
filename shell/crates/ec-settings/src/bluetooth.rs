// SPDX-License-Identifier: AGPL-3.0-only
//! The Bluetooth page: the radio, the devices it knows, and the ones nearby.
//!
//! Not BlueZ, and not a schema key. The picture is `ec_services::bluetooth`'s
//! (ADR 0135): every read is its `watch`, every change is a `Command` sent
//! through its `Client`, and a failure reaches this page only as the daemon's
//! own sentence. The daemon heals what it can. This page says so quietly and
//! offers the one action a human can take.
//!
//! Shape: header (the radio's switch, the status chip) → hero (a status grid:
//! the radio's reading, then each device that is connected or needs a look) →
//! "My devices" (an inset list) → "Nearby" (a glass card, because it is the
//! list still being filled in). No two neighbours share a silhouette.
//!
//! Accent ledger: the one live yellow is the device the daemon is working on
//! right now (connecting, reconnecting, or stopped and waiting for the human).
//! It is the lit cell in the hero, and nothing else on the page is accented.
//!
//! Discovery is a lease, not a button. The feed subscription holds a
//! connection for as long as this page is shown and asks for discovery on it;
//! the lease ends with that connection, when the subscription goes.
//!
//! Undo, not a wall: Forget hides the device and offers "Undo" for a few
//! seconds. Only when that runs out does the daemon hear of it.

use std::time::{Duration, Instant};

use ec_services::bluetooth::{
    self, AdapterState, Client, Command, DeviceState, Health, State, Update, Watch,
};
use ec_services::status::BtKind;
use iced::widget::{column, container, row, text, Column, Row, Space};
use iced::{Alignment, Element, Length, Subscription, Theme};

use ec_ui::theme;
use ec_ui::tokens::art::TILE;
use ec_ui::tokens::{font, size, space};
use ec_ui::widget::art::{self, Glyph, Hue};
use ec_ui::widget::{
    big_value, glass_panel as panel, hairline, inset_list, list_row, micro_label, pick_pill, pill,
    status_cell, status_grid, Toggle,
};

use crate::app::Message;

/// After this long with no picture, the page says Bluetooth is not running
/// rather than starting.
const STARTING: Duration = Duration::from_secs(6);
/// How long a forgotten device can be put back before the daemon hears of it.
const UNDO: Duration = Duration::from_secs(6);
/// How long the radio switch shows what the human asked for before the
/// picture's own word is taken again.
const POWER_HOLD: Duration = Duration::from_secs(4);
/// How often the feed wakes: to flush an undo, and to notice the page closed.
const TICK: Duration = Duration::from_millis(400);
/// At most this many devices in the hero. The list below has them all.
const GRID_MAX: usize = 4;

/// What the page knows: the daemon's last picture, and what the page is
/// doing about it.
pub struct Bt {
    watch: Option<Watch>,
    /// A fixture stands in for the daemon, so the page never opens a watch.
    fixed: bool,
    picture: Option<State>,
    /// The service said it has lost its owner. The page reads that as
    /// starting again, not as a failure: a later picture clears it.
    lost: bool,
    /// When the page first asked: the start of "starting".
    asked: Option<Instant>,
    /// The radio the human asked for, shown until the hold runs out.
    power: Option<(bool, Instant)>,
    /// The device whose overflow row is open.
    overflow: Option<String>,
    /// A device taken off the list, waiting on the undo.
    forgotten: Option<Forgotten>,
}

struct Forgotten {
    addr: String,
    name: String,
    at: Instant,
}

/// What the page's own controls send back to it.
#[derive(Debug, Clone)]
pub enum Msg {
    /// The feed woke. Reads the picture, flushes a lapsed undo.
    Tick,
    /// Send one command to the daemon.
    Send(Command),
    /// The radio switch, live.
    Power(bool),
    /// Open or close a device's overflow row.
    Overflow(String),
    /// Take a device off the list, with an undo.
    Forget { addr: String, name: String },
    /// Put the forgotten device back.
    Undo,
}

impl Default for Bt {
    fn default() -> Self {
        let picture = fixture_picture();
        Self {
            watch: None,
            fixed: picture.is_some(),
            picture,
            lost: false,
            asked: None,
            power: None,
            overflow: None,
            forgotten: None,
        }
    }
}

impl Bt {
    pub fn apply(&mut self, msg: Msg) {
        match msg {
            Msg::Tick => self.tick(Instant::now()),
            Msg::Send(command) => send(command),
            Msg::Power(on) => {
                self.power = Some((on, Instant::now()));
                send(Command::SetPowered(on));
            }
            Msg::Overflow(addr) => {
                let open = self.overflow.as_deref() != Some(addr.as_str());
                self.overflow = open.then_some(addr);
            }
            Msg::Forget { addr, name } => {
                self.flush();
                self.overflow = None;
                self.forgotten = Some(Forgotten {
                    addr,
                    name,
                    at: Instant::now(),
                });
            }
            Msg::Undo => self.forgotten = None,
        }
    }

    fn tick(&mut self, now: Instant) {
        if !self.fixed {
            let watch = self.watch.get_or_insert_with(bluetooth::watch);
            while let Some(update) = watch.try_recv() {
                // Any word but a picture (the daemon gone, for one) leaves no
                // picture: the page says it is starting until one returns.
                match update {
                    Update::State(state) => {
                        self.lost = false;
                        self.picture = Some(state);
                    }
                    _ => {
                        self.lost = true;
                        self.picture = None;
                    }
                }
            }
        }
        if self.asked.is_none() {
            self.asked = Some(now);
        }
        if self
            .forgotten
            .as_ref()
            .is_some_and(|f| now.duration_since(f.at) >= UNDO)
        {
            self.flush();
        }
    }

    /// The forget that was waiting on its undo goes to the daemon now.
    fn flush(&mut self) {
        if let Some(f) = self.forgotten.take() {
            send(Command::Forget(f.addr));
        }
    }

    /// The radio as the page shows it: what the human just asked for, until
    /// the picture agrees or the hold runs out.
    fn powered(&self) -> bool {
        match self.power {
            Some((on, at)) if at.elapsed() < POWER_HOLD => on,
            _ => self.adapter().is_some_and(|a| a.powered),
        }
    }

    fn adapter(&self) -> Option<&AdapterState> {
        self.picture.as_ref().map(|s| &s.adapter)
    }

    /// A radio is there and switched on: the device lists have something to say.
    fn is_on(&self) -> bool {
        self.adapter().is_some_and(|a| a.present) && self.powered()
    }

    /// The devices the page lists, in the daemon's order (connected first),
    /// less one held for its undo.
    fn devices(&self) -> impl Iterator<Item = &DeviceState> + '_ {
        let hidden = self.forgotten.as_ref().map(|f| f.addr.as_str());
        self.picture
            .iter()
            .flat_map(|s| s.devices.iter())
            .filter(move |d| Some(d.addr.as_str()) != hidden)
    }

    /// The first device the daemon is working on, or has stopped on.
    fn lit_addr(&self) -> Option<String> {
        self.devices()
            .find(|d| d.health != Health::Ok)
            .map(|d| d.addr.clone())
    }

    /// The header chip: the radio's state, and the measure that goes with it.
    pub fn status(&self) -> (String, String) {
        let starting = self.asked.is_none_or(|a| a.elapsed() < STARTING);
        match &self.picture {
            None if starting || self.lost => ("starting".into(), "—".into()),
            None => ("unavailable".into(), "not running".into()),
            Some(s) if !s.adapter.present => ("no adapter".into(), "—".into()),
            Some(_) if !self.powered() => ("off".into(), "—".into()),
            Some(s) => {
                let state = match s.adapter.health {
                    Health::NeedsYou => "needs you",
                    Health::Healing => "reconnecting",
                    Health::Ok | Health::Connecting => "on",
                };
                (state.into(), connected_words(self.connected_count()))
            }
        }
    }

    fn connected_count(&self) -> usize {
        self.devices().filter(|d| d.connected).count()
    }

    /// The hero's magnitude, its unit, and the sentence under it. The daemon's
    /// own sentence wins when the radio itself is the thing that stopped.
    fn hero_words(&self) -> (String, String, String) {
        let starting = self.asked.is_none_or(|a| a.elapsed() < STARTING);
        match &self.picture {
            None if starting => ("—".into(), "starting".into(), "Bluetooth is starting…".into()),
            None => (
                "—".into(),
                "unavailable".into(),
                "Bluetooth is not running on this computer. It will show here when it starts.".into(),
            ),
            Some(s) if !s.adapter.present => (
                "—".into(),
                "no adapter".into(),
                "No Bluetooth adapter found. Plug one in, or turn on the wireless switch on the computer."
                    .into(),
            ),
            Some(_) if !self.powered() => (
                "off".into(),
                String::new(),
                "Turn Bluetooth on to connect headphones, controllers and keyboards.".into(),
            ),
            Some(s) => {
                let sentence = match s.adapter.health {
                    Health::Ok if s.adapter.reason.is_empty() => {
                        "Devices reconnect on their own when they are back in range.".to_owned()
                    }
                    Health::Ok => s.adapter.reason.clone(),
                    Health::Connecting | Health::Healing => {
                        "Bluetooth is reconnecting on its own.".to_owned()
                    }
                    Health::NeedsYou if s.adapter.reason.is_empty() => "Bluetooth needs a look.".to_owned(),
                    Health::NeedsYou => s.adapter.reason.clone(),
                };
                (self.connected_count().to_string(), "connected".into(), sentence)
            }
        }
    }
}

/// The picture as the page reads it. Pure, so the chip and the hero agree.
fn connected_words(n: usize) -> String {
    match n {
        0 => "no devices connected".into(),
        1 => "1 connected".into(),
        n => format!("{n} connected"),
    }
}

/// The command behind an action the daemon offers. Only the human's own
/// verbs get a pill; a label with no command gets none, and the sentence
/// above it says why.
fn fix(label: &str, addr: &str) -> Option<Command> {
    match label {
        "Pair again" => Some(Command::Pair(addr.to_owned())),
        "Try again" | "Scan again" => Some(Command::Retry(addr.to_owned())),
        "Turn Bluetooth on" => Some(Command::SetPowered(true)),
        _ => None,
    }
}

/// The name a row shows. A device BlueZ has not named is not an address.
fn name_of(d: &DeviceState) -> String {
    if d.name.trim().is_empty() {
        "Unnamed device".into()
    } else {
        d.name.clone()
    }
}

/// The one-line status under a device's name.
fn line_for(d: &DeviceState) -> String {
    match d.health {
        Health::Connecting => "Connecting…".into(),
        Health::Healing => "Reconnecting…".into(),
        Health::NeedsYou if d.reason.is_empty() => "Needs a look".into(),
        Health::NeedsYou => d.reason.clone(),
        Health::Ok if d.connected => "Connected".into(),
        Health::Ok if d.paired => "Paired".into(),
        Health::Ok => "Not paired".into(),
    }
}

/// The short state for a hero cell, where a sentence would not fit.
fn short_state(d: &DeviceState) -> &'static str {
    match d.health {
        Health::Connecting => "connecting",
        Health::Healing => "reconnecting",
        Health::NeedsYou => "needs you",
        Health::Ok if d.connected => "connected",
        Health::Ok => "paired",
    }
}

/// The glyph a device's kind draws, with controllers named apart from keyboards.
fn glyph(d: &DeviceState) -> Glyph {
    match d.kind {
        BtKind::Audio => Glyph::Headphones,
        BtKind::Input
            if named(
                &d.name,
                &["controller", "dualsense", "dualshock", "gamepad", "xbox"],
            ) =>
        {
            Glyph::Gamepad
        }
        BtKind::Input => Glyph::Keycap,
        BtKind::Phone => Glyph::Panes,
        BtKind::Other => Glyph::Cube,
    }
}

/// ASCII case-insensitive: does `name` contain any of `words`.
fn named(name: &str, words: &[&str]) -> bool {
    let lower = name.to_ascii_lowercase();
    words.iter().any(|w| lower.contains(w))
}

fn battery_words(d: &DeviceState) -> String {
    d.battery
        .map_or_else(String::new, |level| format!("battery {level}%"))
}

fn tertiary(s: &str) -> Element<'static, Message, Theme> {
    text(s.to_owned())
        .font(font::UI)
        .size(size::BODY_SMALL)
        .style(theme::text_tertiary)
        .into()
}

/// Hand a command to the daemon on a connection of its own. Off the UI
/// thread, because a bus call blocks. A refusal is not shown: the picture
/// already says what happened, or nothing did.
fn send(command: Command) {
    std::thread::spawn(move || {
        if let Ok(client) = Client::connect() {
            let _ = client.send(&command);
        }
    });
}

/// The feed: wakes the page, and holds the discovery lease while it is shown.
/// The connection lives on a thread that ends when the subscription does, so
/// the lease ends with the page.
pub fn feed() -> Subscription<Message> {
    Subscription::run(|| {
        iced::stream::channel(8, async move |mut sender| {
            std::thread::spawn(move || {
                let client = Client::connect().ok();
                if let Some(c) = &client {
                    let _ = c.send(&Command::StartDiscovery);
                }
                loop {
                    std::thread::sleep(TICK);
                    if sender.is_closed() || !emit(&mut sender, Message::Bt(Msg::Tick)) {
                        break;
                    }
                }
                if let Some(c) = &client {
                    let _ = c.send(&Command::StopDiscovery);
                }
            });
        })
    })
}

/// Hand one message to the runtime. A full buffer drops it; only a closed one
/// reports `false`.
fn emit(sender: &mut iced::futures::channel::mpsc::Sender<Message>, m: Message) -> bool {
    match sender.try_send(m) {
        Ok(()) => true,
        Err(e) => !e.is_disconnected(),
    }
}

/// The radio switch, for the header. Live: a tap sends the command, and
/// nothing waits for an Apply. With no radio to drive, it shows off and cannot
/// be changed.
pub fn switch(bt: &Bt) -> Element<'static, Message, Theme> {
    if bt.adapter().is_some_and(|a| a.present) {
        Toggle::new(bt.powered(), |on| Message::Bt(Msg::Power(on))).into()
    } else {
        Toggle::locked(false).into()
    }
}

/// The page's body. `narrow` is the sidebar-as-a-list width, where the status
/// grid is one column.
pub fn blocks(
    bt: &Bt,
    radius: f32,
    hairline_cards: bool,
    narrow: bool,
) -> Vec<Element<'static, Message, Theme>> {
    let mut out = vec![hero(bt, radius, hairline_cards, narrow)];
    if bt.is_on() {
        out.push(my_devices(bt));
        out.push(nearby(bt, radius, hairline_cards));
    }
    out
}

fn hero(bt: &Bt, radius: f32, hairline_cards: bool, narrow: bool) -> Element<'static, Message, Theme> {
    let (number, unit, sentence) = bt.hero_words();
    let mut line = Row::new().spacing(space::CONTROL_GAP).align_y(Alignment::Center);
    line = line.push(
        text(sentence)
            .font(font::UI)
            .size(size::BODY_SMALL)
            .style(theme::text_tertiary)
            .width(Length::Fill),
    );
    // The adapter's own fix, if the radio is what stopped.
    if let Some(a) = bt.adapter().filter(|a| a.health != Health::Ok) {
        if let Some(cmd) = fix(&a.action, "") {
            line = line.push(pill(&a.action, false, Message::Bt(Msg::Send(cmd))));
        }
    }
    let head = column![micro_label("radio"), big_value(&number, &unit, false), line,].spacing(space::ROW_Y);

    let lit = bt.lit_addr();
    let cells: Vec<Element<'static, Message, Theme>> = bt
        .devices()
        .filter(|d| d.connected || d.health != Health::Ok)
        .take(GRID_MAX)
        .map(|d| {
            let measure = battery_words(d);
            status_cell(
                &name_of(d),
                short_state(d),
                &measure,
                lit.as_deref() == Some(d.addr.as_str()),
            )
        })
        .collect();
    if cells.is_empty() {
        return panel(radius, hairline_cards, head);
    }
    panel(
        radius,
        hairline_cards,
        column![head, status_grid(cells, if narrow { 1 } else { 2 })].spacing(space::ROW_Y),
    )
}

fn my_devices(bt: &Bt) -> Element<'static, Message, Theme> {
    let mut rows: Vec<Element<'static, Message, Theme>> = Vec::new();
    if let Some(f) = &bt.forgotten {
        rows.push(list_row(
            &format!("Forgot {}", f.name),
            pill("Undo", false, Message::Bt(Msg::Undo)),
        ));
    }
    for d in bt.devices().filter(|d| d.paired) {
        let open = bt.overflow.as_deref() == Some(d.addr.as_str());
        rows.push(device_row(d, open, false));
    }
    if rows.is_empty() {
        rows.push(list_row("none paired", tertiary("pair one from Nearby")));
    }
    inset_list("my devices", rows)
}

fn nearby(bt: &Bt, radius: f32, hairline_cards: bool) -> Element<'static, Message, Theme> {
    let discovering = bt.adapter().is_some_and(|a| a.discovering);
    let found: Vec<Element<'static, Message, Theme>> = bt
        .devices()
        .filter(|d| !d.paired)
        .map(|d| device_row(d, false, true))
        .collect();
    let mut body = Column::new().spacing(space::ROW_Y);
    body = body.push(micro_label("nearby"));
    if found.is_empty() {
        body = body.push(tertiary(if discovering {
            "Searching…"
        } else {
            "Nothing nearby yet."
        }));
    }
    for r in found {
        body = body.push(r);
    }
    body = body.push(hairline());
    body = body.push(tertiary(
        "Earbuds: open the case and hold the button on its back.",
    ));
    body = body.push(tertiary(
        "Controllers: hold PS and Create until the light flashes.",
    ));
    panel(radius, hairline_cards, body)
}

/// One device: its glyph, name, status, battery, and its one primary pill.
/// A paired device also has a "More" for re-pairing and Forget.
fn device_row(d: &DeviceState, open: bool, nearby: bool) -> Element<'static, Message, Theme> {
    let name = name_of(d);
    let details = column![
        text(name)
            .font(font::UI_MEDIUM)
            .size(size::BODY)
            .style(theme::text_primary),
        text(line_for(d))
            .font(font::UI)
            .size(size::BODY_SMALL)
            .style(theme::text_secondary),
    ]
    .spacing(space::LINE_GAP)
    .width(Length::Fill);

    let mut right = Row::new().spacing(space::CONTROL_GAP).align_y(Alignment::Center);
    if let Some(level) = d.battery {
        right = right.push(
            text(format!("{level}%"))
                .font(font::DATA)
                .size(size::MONO)
                .style(theme::text_tertiary),
        );
    }
    right = right.push(primary(d, nearby));
    if !nearby {
        right = right.push(pill("More", open, Message::Bt(Msg::Overflow(d.addr.clone()))));
    }

    let main = row![art::tile(glyph(d), Hue::Devices, TILE, false), details, right,]
        .spacing(space::CARD)
        .align_y(Alignment::Center);

    let mut body = column![main].spacing(space::ROW_Y);
    if open && !nearby {
        body = body.push(
            row![
                pill(
                    "Pair again",
                    false,
                    Message::Bt(Msg::Send(Command::Pair(d.addr.clone()))),
                ),
                pill(
                    "Forget",
                    false,
                    Message::Bt(Msg::Forget {
                        addr: d.addr.clone(),
                        name: name_of(d),
                    }),
                ),
            ]
            .spacing(space::CONTROL_GAP)
            .align_y(Alignment::Center),
        );
    }
    container(body)
        .padding([space::ROW_Y, space::CARD])
        .width(Length::Fill)
        .into()
}

/// The one primary pill for a row: pair it, or connect, disconnect, or the
/// daemon's own fix when it has stopped and wants a human.
fn primary(d: &DeviceState, nearby: bool) -> Element<'static, Message, Theme> {
    let addr = d.addr.clone();
    if nearby {
        return pill("Pair", false, Message::Bt(Msg::Send(Command::Pair(addr))));
    }
    match d.health {
        Health::NeedsYou => match fix(&d.action, &addr) {
            Some(cmd) => pill(&d.action, false, Message::Bt(Msg::Send(cmd))),
            None => Space::new().into(),
        },
        Health::Connecting => pick_pill("Connecting…", false, None),
        Health::Ok | Health::Healing if d.connected => pill(
            "Disconnect",
            false,
            Message::Bt(Msg::Send(Command::Disconnect(addr))),
        ),
        Health::Ok | Health::Healing => {
            pill("Connect", false, Message::Bt(Msg::Send(Command::Connect(addr))))
        }
    }
}

/// A fixture picture, standing in for the daemon, when a debug build is told
/// which one with `EC_BLUETOOTH_FIXTURE`. Release builds never read it.
#[cfg(debug_assertions)]
fn fixture_picture() -> Option<State> {
    let which = std::env::var("EC_BLUETOOTH_FIXTURE").ok()?;
    Some(fixture::named(&which))
}

#[cfg(not(debug_assertions))]
fn fixture_picture() -> Option<State> {
    None
}

/// The screenshot states, drawn from a fixed picture so every case can be
/// seen without a radio. Debug builds only.
#[cfg(debug_assertions)]
mod fixture {
    use super::*;

    fn base(addr: &str, name: &str, kind: BtKind) -> DeviceState {
        DeviceState {
            addr: addr.into(),
            name: name.into(),
            kind,
            paired: false,
            trusted: false,
            connected: false,
            battery: None,
            health: Health::Ok,
            reason: String::new(),
            action: String::new(),
        }
    }

    fn paired(addr: &str, name: &str, kind: BtKind) -> DeviceState {
        DeviceState {
            paired: true,
            trusted: true,
            ..base(addr, name, kind)
        }
    }

    fn adapter(present: bool, powered: bool) -> AdapterState {
        AdapterState {
            present,
            powered,
            discovering: false,
            health: Health::Ok,
            reason: String::new(),
            action: String::new(),
        }
    }

    pub fn named(which: &str) -> State {
        let earbuds = DeviceState {
            connected: true,
            battery: Some(84),
            ..paired("AA:00:00:00:00:01", "Galaxy Buds2", BtKind::Audio)
        };
        let keys = DeviceState {
            connected: true,
            battery: Some(60),
            ..paired("AA:00:00:00:00:02", "MX Keys", BtKind::Input)
        };
        let phone = paired("AA:00:00:00:00:03", "Pixel 9", BtKind::Phone);
        match which {
            "empty" => State {
                adapter: adapter(true, true),
                devices: Vec::new(),
            },
            "off" => State {
                adapter: adapter(true, false),
                devices: vec![paired("AA:00:00:00:00:01", "Galaxy Buds2", BtKind::Audio)],
            },
            "noadapter" => State {
                adapter: adapter(false, false),
                devices: Vec::new(),
            },
            "needs" => State {
                adapter: adapter(true, true),
                devices: vec![
                    earbuds.clone(),
                    DeviceState {
                        health: Health::NeedsYou,
                        reason: "The saved pairing with this device no longer works.".into(),
                        action: "Pair again".into(),
                        ..paired(
                            "AA:00:00:00:00:04",
                            "DualSense Wireless Controller",
                            BtKind::Input,
                        )
                    },
                ],
            },
            "healing" => State {
                adapter: AdapterState {
                    health: Health::Healing,
                    reason: "Bluetooth is not answering.".into(),
                    action: "Wait a moment".into(),
                    ..adapter(true, true)
                },
                devices: vec![
                    keys,
                    DeviceState {
                        health: Health::Healing,
                        ..paired("AA:00:00:00:00:01", "Galaxy Buds2", BtKind::Audio)
                    },
                ],
            },
            "nearby" => State {
                adapter: AdapterState {
                    discovering: true,
                    ..adapter(true, true)
                },
                devices: vec![
                    earbuds,
                    keys,
                    phone,
                    base("AA:00:00:00:00:05", "JBL Flip 6", BtKind::Audio),
                    base("AA:00:00:00:00:06", "Wireless Controller", BtKind::Input),
                ],
            },
            "many" => {
                let mut devices = vec![earbuds, keys];
                for i in 0..10u8 {
                    let addr = format!("AA:00:00:00:01:{i:02X}");
                    let name = format!("Device {}", i + 1);
                    devices.push(if i < 4 {
                        DeviceState {
                            battery: Some(40 + i * 10),
                            ..paired(&addr, &name, BtKind::Other)
                        }
                    } else {
                        paired(&addr, &name, BtKind::Input)
                    });
                }
                State {
                    adapter: adapter(true, true),
                    devices,
                }
            }
            _ => State {
                adapter: adapter(true, true),
                devices: vec![earbuds, keys, phone],
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_daemon_actions_map_to_the_humans_verbs_only() {
        assert_eq!(
            fix("Pair again", "AA:BB:CC:DD:EE:FF"),
            Some(Command::Pair("AA:BB:CC:DD:EE:FF".into()))
        );
        assert_eq!(
            fix("Try again", "AA:BB:CC:DD:EE:FF"),
            Some(Command::Retry("AA:BB:CC:DD:EE:FF".into()))
        );
        assert_eq!(fix("Turn Bluetooth on", ""), Some(Command::SetPowered(true)));
        assert_eq!(fix("Wait a moment", "AA:BB:CC:DD:EE:FF"), None);
        assert_eq!(fix("Restart the computer", "AA:BB:CC:DD:EE:FF"), None);
    }

    #[test]
    fn the_chip_says_what_the_radio_is_in_plain_words() {
        let mut bt = Bt {
            watch: None,
            fixed: true,
            picture: None,
            lost: false,
            asked: None,
            power: None,
            overflow: None,
            forgotten: None,
        };
        assert_eq!(bt.status().0, "starting");
        bt.picture = Some(State {
            adapter: AdapterState {
                present: false,
                ..AdapterState::default()
            },
            devices: Vec::new(),
        });
        assert_eq!(bt.status().0, "no adapter");
        bt.picture = Some(State {
            adapter: AdapterState {
                present: true,
                powered: false,
                ..AdapterState::default()
            },
            devices: Vec::new(),
        });
        assert_eq!(bt.status().0, "off");
    }

    #[cfg(debug_assertions)]
    #[test]
    fn a_forgotten_device_is_hidden_until_its_undo_lapses() {
        let mut bt = Bt {
            watch: None,
            fixed: true,
            picture: Some(fixture::named("connected")),
            lost: false,
            asked: None,
            power: None,
            overflow: None,
            forgotten: None,
        };
        let before = bt.devices().count();
        bt.apply(Msg::Forget {
            addr: "AA:00:00:00:00:02".into(),
            name: "MX Keys".into(),
        });
        assert_eq!(bt.devices().count(), before - 1);
        bt.apply(Msg::Undo);
        assert_eq!(bt.devices().count(), before);
    }

    #[test]
    fn connected_devices_are_counted_in_words() {
        assert_eq!(connected_words(0), "no devices connected");
        assert_eq!(connected_words(1), "1 connected");
        assert_eq!(connected_words(3), "3 connected");
    }
}
