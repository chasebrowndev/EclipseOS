// SPDX-License-Identifier: AGPL-3.0-only
//! The Bluetooth page: the radio's switch, and one list of the devices it knows.
//!
//! Not BlueZ, and not a schema key. The picture is `ec_services::bluetooth`'s
//! (ADR 0135): every read is its `watch`, every change is a `Command` sent
//! through its `Client`, and a failure reaches this page only as the daemon's
//! own sentence. The daemon heals what it can; the page says so in one quiet
//! line and offers the one action a human can take.
//!
//! Shape: header (title, subtitle, the radio's switch) → one inset list.
//! Connected devices come first, then paired ones, then nearby ones while
//! discovery has found some. A row is glyph, name, one status line (battery
//! inline) and one primary pill; everything else sits behind its "More", which
//! shows only while the row is hovered. The pairing hints show only when the
//! list is empty. Nothing is said twice.
//!
//! Accent ledger: the one live yellow is the radio switch when it is on. No
//! row is accented; a device that needs a human says so in words.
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
use iced::widget::{column, container, row, text, Column, Row};
use iced::{Alignment, Element, Length, Subscription, Theme};

use ec_ui::theme;
use ec_ui::tokens::art::TILE;
use ec_ui::tokens::{font, size, space};
use ec_ui::widget::art::{self, Glyph, Hue};
use ec_ui::widget::{glass_inset, glass_panel as panel, hover_area, list_row, micro_label, pill, Toggle};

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
    /// The device under the pointer: its "More" shows.
    hovered: Option<String>,
    /// The device whose "More" is open.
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
    /// The pointer entered a row (`Some`) or left it (`None`).
    Hover(Option<String>),
    /// Open or close a device's "More".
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
            fixed: picture.is_some(),
            picture,
            ..Self::empty()
        }
    }
}

impl Bt {
    fn empty() -> Self {
        Self {
            watch: None,
            fixed: true,
            picture: None,
            lost: false,
            asked: None,
            power: None,
            hovered: None,
            overflow: None,
            forgotten: None,
        }
    }

    pub fn apply(&mut self, msg: Msg) {
        match msg {
            Msg::Tick => self.tick(Instant::now()),
            Msg::Send(command) => send(command),
            Msg::Power(on) => {
                self.power = Some((on, Instant::now()));
                send(Command::SetPowered(on));
            }
            Msg::Hover(addr) => self.hovered = addr,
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

    /// The devices the page lists, less one held for its undo.
    fn devices(&self) -> impl Iterator<Item = &DeviceState> + '_ {
        let hidden = self.forgotten.as_ref().map(|f| f.addr.as_str());
        self.picture
            .iter()
            .flat_map(|s| s.devices.iter())
            .filter(move |d| Some(d.addr.as_str()) != hidden)
    }

    /// The one sentence the page says instead of a list, when there is no
    /// list to show. `None` when the list is the whole story.
    fn note(&self) -> Option<String> {
        let starting = self.asked.is_none_or(|a| a.elapsed() < STARTING);
        match &self.picture {
            None if starting || self.lost => Some("Bluetooth is starting\u{2026}".into()),
            None => Some("Bluetooth is not running on this computer.".into()),
            Some(s) if !s.adapter.present => Some("No Bluetooth adapter found.".into()),
            Some(_) if !self.powered() => Some("Turn it on to connect headphones and controllers.".into()),
            Some(_) => None,
        }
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

/// The one status line under a device's name. Battery rides inline. A device
/// that needs a human says why, in the daemon's words, in place of this line.
fn status_line(d: &DeviceState, nearby: bool) -> String {
    if nearby {
        return "Not paired".into();
    }
    match d.health {
        Health::Connecting => "Connecting\u{2026}".into(),
        Health::Healing => "Reconnecting\u{2026}".into(),
        Health::NeedsYou if d.reason.is_empty() => "Needs a look".into(),
        Health::NeedsYou => d.reason.clone(),
        Health::Ok => {
            let state = if d.connected { "Connected" } else { "Paired" };
            match d.battery {
                Some(level) => format!("{state} \u{b7} {level}%"),
                None => state.into(),
            }
        }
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

/// The page's body: one sentence where there is no list, otherwise the list
/// (and the adapter's own word if the radio itself needs one).
pub fn blocks(bt: &Bt, radius: f32, hairline_cards: bool) -> Vec<Element<'static, Message, Theme>> {
    if let Some(sentence) = bt.note() {
        let body: Element<'static, Message, Theme> = if bt.adapter().is_some_and(|a| !a.present) {
            // No adapter is a fact about the machine, so it gets its picture.
            row![
                art::tile(Glyph::Bluetooth, Hue::Devices, TILE, false),
                text(sentence)
                    .font(font::UI)
                    .size(size::BODY)
                    .style(theme::text_secondary)
                    .width(Length::Fill),
            ]
            .spacing(space::CARD)
            .align_y(Alignment::Center)
            .into()
        } else {
            tertiary(&sentence)
        };
        return vec![panel(radius, hairline_cards, body)];
    }
    let mut out = Vec::new();
    if let Some(a) = bt.adapter().filter(|a| a.health != Health::Ok) {
        out.push(adapter_card(a, radius, hairline_cards));
    }
    if bt.devices().next().is_none() && bt.forgotten.is_none() {
        out.push(hints(bt, radius, hairline_cards));
    } else {
        out.push(list(bt));
    }
    out
}

/// The radio itself needs a word: its reason, and the one fix it offers.
fn adapter_card(a: &AdapterState, radius: f32, hairline_cards: bool) -> Element<'static, Message, Theme> {
    let sentence = if !a.reason.is_empty() {
        a.reason.clone()
    } else if a.health == Health::Healing {
        "Bluetooth is reconnecting on its own.".to_owned()
    } else {
        "Bluetooth needs a look.".to_owned()
    };
    let mut r = Row::new().spacing(space::CONTROL_GAP).align_y(Alignment::Center);
    r = r.push(
        text(sentence)
            .font(font::UI)
            .size(size::BODY_SMALL)
            .style(theme::text_secondary)
            .width(Length::Fill),
    );
    if a.action == "Turn Bluetooth on" {
        r = r.push(pill(
            &a.action,
            false,
            Message::Bt(Msg::Send(Command::SetPowered(true))),
        ));
    }
    panel(radius, hairline_cards, r)
}

/// The first-run card: how to put a device in pairing mode. Shown only while
/// the list is empty; once a device is here, the list is the page.
fn hints(bt: &Bt, radius: f32, hairline_cards: bool) -> Element<'static, Message, Theme> {
    let discovering = bt.adapter().is_some_and(|a| a.discovering);
    let mut col = Column::new().spacing(space::ROW_Y);
    if discovering {
        col = col.push(tertiary("Searching\u{2026}"));
    }
    col = col.push(tertiary(
        "Earbuds: open the case and hold the button on its back.",
    ));
    col = col.push(tertiary(
        "Controllers: hold PS and Create until the light flashes.",
    ));
    panel(radius, hairline_cards, col)
}

/// The one list: connected devices first, then paired ones, then the nearby
/// ones. A caption names each section only when two of them are showing.
fn list(bt: &Bt) -> Element<'static, Message, Theme> {
    let mut paired: Vec<&DeviceState> = bt.devices().filter(|d| d.paired).collect();
    paired.sort_by_key(|d| !d.connected);
    let nearby: Vec<&DeviceState> = bt.devices().filter(|d| !d.paired).collect();
    let both = !paired.is_empty() && !nearby.is_empty();

    let mut body = Column::new().spacing(space::ROW_Y);
    if let Some(f) = &bt.forgotten {
        body = body.push(list_row(
            &format!("Forgot {}", f.name),
            pill("Undo", false, Message::Bt(Msg::Undo)),
        ));
    }
    if both {
        body = body.push(caption("My devices"));
    }
    for d in &paired {
        body = body.push(device_row(bt, d, false));
    }
    if both {
        body = body.push(caption("Nearby"));
    }
    for d in &nearby {
        body = body.push(device_row(bt, d, true));
    }
    glass_inset(body)
}

fn caption(label: &str) -> Element<'static, Message, Theme> {
    container(micro_label(label))
        .padding([space::ROW_Y, space::CARD])
        .width(Length::Fill)
        .into()
}

/// One device: glyph, name, status line, and the one primary pill. A paired
/// device also has a "More", shown while the row is hovered or open.
fn device_row(bt: &Bt, d: &DeviceState, nearby: bool) -> Element<'static, Message, Theme> {
    let addr = d.addr.clone();
    let open = !nearby && bt.overflow.as_deref() == Some(addr.as_str());
    let hovered = bt.hovered.as_deref() == Some(addr.as_str());

    let mut right = Row::new().spacing(space::CONTROL_GAP).align_y(Alignment::Center);
    if let Some(primary) = primary(d, nearby) {
        right = right.push(primary);
    }
    if !nearby && (hovered || open) {
        right = right.push(pill("More", open, Message::Bt(Msg::Overflow(addr.clone()))));
    }

    let details = column![
        text(name_of(d))
            .font(font::UI_MEDIUM)
            .size(size::BODY)
            .style(theme::text_primary),
        text(status_line(d, nearby))
            .font(font::UI)
            .size(size::BODY_SMALL)
            .style(theme::text_secondary),
    ]
    .spacing(space::LINE_GAP)
    .width(Length::Fill);

    let main = row![art::tile(glyph(d), Hue::Devices, TILE, false), details, right]
        .spacing(space::CARD)
        .align_y(Alignment::Center);
    let mut body = column![main].spacing(space::ROW_Y);
    if open {
        body = body.push(overflow(d));
    }
    let card = container(body)
        .padding([space::ROW_Y, space::CARD])
        .width(Length::Fill);
    if nearby {
        card.into()
    } else {
        hover_area(
            card,
            Message::Bt(Msg::Hover(Some(addr))),
            Message::Bt(Msg::Hover(None)),
        )
    }
}

/// The one pill a row offers the human next: pair a nearby device, connect a
/// paired one, or the daemon's fix when it has stopped and wants a human.
/// A connected or healing device offers none; its status line is the news.
fn primary(d: &DeviceState, nearby: bool) -> Option<Element<'static, Message, Theme>> {
    let addr = d.addr.clone();
    if nearby {
        return Some(pill("Pair", false, Message::Bt(Msg::Send(Command::Pair(addr)))));
    }
    match d.health {
        Health::NeedsYou => {
            fix(&d.action, &addr).map(|cmd| pill(&d.action, false, Message::Bt(Msg::Send(cmd))))
        }
        Health::Connecting | Health::Healing => None,
        Health::Ok if d.connected => None,
        Health::Ok => Some(pill(
            "Connect",
            false,
            Message::Bt(Msg::Send(Command::Connect(addr))),
        )),
    }
}

/// The "More" of a paired device: what it can do besides its one pill. The
/// fix is never repeated here.
fn overflow(d: &DeviceState) -> Element<'static, Message, Theme> {
    let addr = d.addr.clone();
    let mut r = Row::new().spacing(space::CONTROL_GAP).align_y(Alignment::Center);
    if d.connected {
        r = r.push(pill(
            "Disconnect",
            false,
            Message::Bt(Msg::Send(Command::Disconnect(addr.clone()))),
        ));
    }
    let fixed_here = d.health == Health::NeedsYou && d.action == "Pair again";
    if d.paired && !fixed_here {
        r = r.push(pill(
            "Pair again",
            false,
            Message::Bt(Msg::Send(Command::Pair(addr.clone()))),
        ));
    }
    r = r.push(pill(
        "Forget",
        false,
        Message::Bt(Msg::Forget {
            addr,
            name: name_of(d),
        }),
    ));
    r.into()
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
                adapter: adapter(true, true),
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

    fn bt_with(picture: Option<State>) -> Bt {
        Bt {
            picture,
            ..Bt::empty()
        }
    }

    fn device(addr: &str) -> DeviceState {
        DeviceState {
            addr: addr.into(),
            name: "Device".into(),
            kind: BtKind::Other,
            paired: false,
            trusted: false,
            connected: false,
            battery: None,
            health: Health::Ok,
            reason: String::new(),
            action: String::new(),
        }
    }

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
    fn the_page_says_one_plain_sentence_when_there_is_no_list() {
        let mut bt = bt_with(None);
        assert_eq!(bt.note().as_deref(), Some("Bluetooth is starting\u{2026}"));
        bt.picture = Some(State {
            adapter: AdapterState {
                present: false,
                ..AdapterState::default()
            },
            devices: Vec::new(),
        });
        assert_eq!(bt.note().as_deref(), Some("No Bluetooth adapter found."));
        bt.picture = Some(State {
            adapter: AdapterState {
                present: true,
                powered: false,
                ..AdapterState::default()
            },
            devices: Vec::new(),
        });
        assert!(bt.note().is_some_and(|s| s.starts_with("Turn it on")));
        bt.picture = Some(State {
            adapter: AdapterState {
                present: true,
                powered: true,
                ..AdapterState::default()
            },
            devices: Vec::new(),
        });
        assert_eq!(bt.note(), None);
    }

    #[test]
    fn a_connected_device_says_so_with_its_battery_inline() {
        let d = DeviceState {
            connected: true,
            battery: Some(84),
            paired: true,
            ..device("AA:00:00:00:00:01")
        };
        assert_eq!(status_line(&d, false), "Connected \u{b7} 84%");
        let healing = DeviceState {
            health: Health::Healing,
            ..d.clone()
        };
        assert_eq!(status_line(&healing, false), "Reconnecting\u{2026}");
    }

    #[test]
    fn a_device_that_needs_a_human_says_the_daemons_reason() {
        let d = DeviceState {
            health: Health::NeedsYou,
            reason: "The saved pairing no longer works.".into(),
            ..device("AA:00:00:00:00:01")
        };
        assert_eq!(status_line(&d, false), "The saved pairing no longer works.");
    }

    #[cfg(debug_assertions)]
    #[test]
    fn a_forgotten_device_is_hidden_until_its_undo_lapses() {
        let mut bt = bt_with(Some(fixture::named("connected")));
        let before = bt.devices().count();
        bt.apply(Msg::Forget {
            addr: "AA:00:00:00:00:02".into(),
            name: "MX Keys".into(),
        });
        assert_eq!(bt.devices().count(), before - 1);
        bt.apply(Msg::Undo);
        assert_eq!(bt.devices().count(), before);
    }
}
