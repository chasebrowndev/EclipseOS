// SPDX-License-Identifier: AGPL-3.0-only
//! The landing page: "About this device". Update status first, then this
//! computer's own readings, then the plain facts about it.
//!
//! Shape: a banner (the update state, a wide band with its tile on the left),
//! one device card (the host's name, then a grid of four readings, three of
//! them drawn against a meter), and one inset list of facts. Three silhouettes,
//! no two alike.
//!
//! Accent ledger: the one live yellow is the update count, drawn only while
//! updates are waiting. Everything else is white at the three text steps and
//! the neutral meter fill.
//!
//! Nothing here needs privilege: the host name, `os-release`, `/proc/cpuinfo`,
//! `/proc/meminfo`, `/proc/uptime`, the battery and GPU under `/sys`, `pci.ids`
//! and `statvfs` of `/` are world-readable, and the display and link readings
//! are the ones the Display and Network pages already hold. They are read once
//! at start, on reload and when the page is opened, never from a `view`. The
//! update state comes from `ec_services::updates` (ADR 0085) on a feed thread
//! that runs only while this page shows.

use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use iced::widget::{column, responsive, row, text, Column, Row, Space};
use iced::{Alignment, Element, Length, Subscription, Theme};

use ec_services::session::{Action, Session};
use ec_services::updates::{self, After, Event, Handle, PendingPkg, Phase, Update};
use ec_ui::theme;
use ec_ui::tokens::{art, color, drawer, font, radius, size, space};
use ec_ui::widget::art::{tile, Glyph, Hue};
use ec_ui::widget::{
    focus_ring, glass_panel as panel, hairline, inset_list, list_row, meter_bar, micro_label, pill, value,
};

use crate::app::{App, Message};
use crate::focus::Focus;

/// What the machine says about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sys {
    pub host: String,
    /// The hardware model from DMI, `Framework Laptop 13 (AMD Ryzen AI 300 Series)`;
    /// empty when the firmware reports nothing usable.
    pub model: String,
    /// The running EclipseOS release, `0.4.3`: this build's own version, so a
    /// dev build reports itself rather than whatever package is installed.
    pub release: String,
    pub kernel: String,
    pub cpu: String,
    /// `(used, total)` bytes of memory.
    pub mem: Option<(u64, u64)>,
    /// `(used, total)` bytes of `/`.
    pub disk: Option<(u64, u64)>,
    pub gpus: Vec<String>,
    pub uptime: Option<u64>,
    /// Charge percent and the kernel's status word, for the first battery.
    pub battery: Option<(u8, String)>,
}

impl Sys {
    pub fn read() -> Sys {
        let read = |p: &str| std::fs::read_to_string(p).unwrap_or_default();
        Sys {
            host: read("/proc/sys/kernel/hostname").trim().to_owned(),
            model: model_name(
                read("/sys/class/dmi/id/sys_vendor").trim(),
                read("/sys/class/dmi/id/product_name").trim(),
            ),
            release: env!("CARGO_PKG_VERSION").to_owned(),
            kernel: read("/proc/sys/kernel/osrelease").trim().to_owned(),
            cpu: parse_cpu(&read("/proc/cpuinfo")),
            mem: parse_meminfo(&read("/proc/meminfo")),
            disk: ec_services::usage::disk_bytes(Path::new("/")),
            gpus: gpus(),
            uptime: parse_uptime(&read("/proc/uptime")),
            battery: battery(),
        }
    }
}

/// The model line from DMI's vendor and product: the vendor leads unless the
/// product already starts with it, and the placeholders firmware ships when
/// it was never filled in give nothing.
pub fn model_name(vendor: &str, product: &str) -> String {
    const JUNK: [&str; 5] = [
        "",
        "to be filled by o.e.m.",
        "system product name",
        "default string",
        "system manufacturer",
    ];
    let junk = |s: &str| JUNK.contains(&s.to_lowercase().as_str());
    match (junk(vendor), junk(product)) {
        (_, true) => String::new(),
        (true, false) => product.to_owned(),
        (false, false) if product.to_lowercase().starts_with(&vendor.to_lowercase()) => product.to_owned(),
        (false, false) => format!("{vendor} {product}"),
    }
}

/// `EclipseOS v0.4.3`.
pub fn os_label(release: &str) -> String {
    format!("EclipseOS v{release}")
}

/// Whole seconds of `/proc/uptime`'s first field.
pub fn parse_uptime(s: &str) -> Option<u64> {
    let secs: f64 = s.split_whitespace().next()?.parse().ok()?;
    (secs.is_finite() && secs >= 0.0).then_some(secs as u64)
}

/// `3 d 4 h`, `4 h 12 m`, `12 m`: the two largest units that are not zero.
pub fn uptime_text(secs: u64) -> String {
    let (d, h, m) = (secs / 86_400, secs % 86_400 / 3_600, secs % 3_600 / 60);
    match (d, h) {
        (0, 0) => format!("{m} m"),
        (0, h) => format!("{h} h {m} m"),
        (d, h) => format!("{d} d {h} h"),
    }
}

/// The processor's marketing name without its marks, and the thread count:
/// `AMD Ryzen AI 7 350 w/ Radeon 860M \u{b7} 16 threads`.
pub fn parse_cpu(cpuinfo: &str) -> String {
    let model = cpuinfo
        .lines()
        .find_map(|l| l.strip_prefix("model name"))
        .and_then(|l| l.split_once(':'))
        .map(|(_, v)| v.replace("(R)", "").replace("(TM)", "").replace("(tm)", ""))
        .map(|v| v.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default();
    let threads = cpuinfo.lines().filter(|l| l.starts_with("processor")).count();
    match (model.is_empty(), threads) {
        (true, _) => String::new(),
        (false, 0) => model,
        (false, 1) => format!("{model} \u{b7} 1 thread"),
        (false, n) => format!("{model} \u{b7} {n} threads"),
    }
}

/// `(used, total)` bytes from `/proc/meminfo`: total less what is available.
pub fn parse_meminfo(s: &str) -> Option<(u64, u64)> {
    let kib = |key: &str| -> Option<u64> {
        s.lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))?
            .split_whitespace()
            .next()?
            .parse::<u64>()
            .ok()
    };
    let total = kib("MemTotal")?.checked_mul(1024)?;
    let avail = kib("MemAvailable")?.checked_mul(1024)?;
    (total > 0).then_some((total.saturating_sub(avail), total))
}

/// `7.4 GiB`, `1.8 TiB`, `512 MiB`.
pub fn bytes_text(b: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = b as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    match u {
        0..=2 => format!("{v:.0} {}", UNITS[u]),
        _ => format!("{v:.1} {}", UNITS[u]),
    }
}

fn battery() -> Option<(u8, String)> {
    let dir = std::fs::read_dir("/sys/class/power_supply").ok()?;
    let mut paths: Vec<_> = dir.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        let read = |f: &str| std::fs::read_to_string(p.join(f)).unwrap_or_default();
        if read("type").trim() != "Battery" {
            continue;
        }
        let pct: u8 = read("capacity").trim().parse().ok()?;
        return Some((pct.min(100), read("status").trim().to_owned()));
    }
    None
}

/// The kernel's battery status as a short phrase.
pub fn battery_state(status: &str) -> String {
    match status {
        "Charging" => "charging",
        "Discharging" => "on battery",
        "Full" => "fully charged",
        "Not charging" => "plugged in",
        "" => "",
        other => return other.to_lowercase(),
    }
    .to_owned()
}

/// The name `pci.ids` gives a PCI vendor and device: `AMD Radeon 880M / 890M`.
/// The vendor's bracketed short name leads (`AMD/ATI` reads `AMD`), the
/// device's bracketed marketing name follows when it has one.
pub fn pci_name(pci_ids: &str, vendor: &str, device: &str) -> Option<String> {
    let (vendor, device) = (vendor.trim_start_matches("0x"), device.trim_start_matches("0x"));
    let mut vname: Option<&str> = None;
    let mut dname: Option<&str> = None;
    for line in pci_ids.lines() {
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix('\t') {
            if vname.is_some() && !rest.starts_with('\t') {
                if let Some(name) = rest.strip_prefix(device).and_then(|n| n.strip_prefix("  ")) {
                    dname = Some(name.trim());
                    break;
                }
            }
        } else if vname.is_some() {
            break;
        } else if let Some(name) = line.strip_prefix(vendor).and_then(|n| n.strip_prefix("  ")) {
            vname = Some(name.trim());
        }
    }
    let bracket = |s: &str| -> Option<String> {
        let (a, b) = (s.rfind('[')?, s.rfind(']')?);
        (a < b).then(|| s[a + 1..b].to_owned())
    };
    let vshort = vname.map(|v| {
        let v = bracket(v).unwrap_or_else(|| v.to_owned());
        let v = v.split('/').next().unwrap_or(&v).trim();
        let v = v.trim_end_matches(" Corporation").trim_end_matches(", Inc.");
        v.trim().to_owned()
    })?;
    let dshort = dname.map(|d| bracket(d).unwrap_or_else(|| d.to_owned()));
    Some(match dshort {
        Some(d) if d.starts_with(&vshort) => d,
        Some(d) => format!("{vshort} {d}"),
        None => vshort,
    })
}

/// A vendor's name by PCI id, for a machine without `pci.ids`.
fn vendor_name(id: &str) -> Option<&'static str> {
    Some(match id.trim().trim_start_matches("0x") {
        "1002" => "AMD",
        "8086" => "Intel",
        "10de" => "NVIDIA",
        _ => return None,
    })
}

/// Every GPU the kernel's DRM class lists, by the name `pci.ids` gives it.
fn gpus() -> Vec<String> {
    let ids = ["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids"]
        .iter()
        .find_map(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();
    let Ok(dir) = std::fs::read_dir("/sys/class/drm") else {
        return Vec::new();
    };
    let mut cards: Vec<_> = dir
        .flatten()
        .filter(|e| {
            let n = e.file_name();
            let n = n.to_string_lossy();
            n.strip_prefix("card")
                .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
        })
        .map(|e| e.path().join("device"))
        .collect();
    cards.sort();
    let mut out: Vec<String> = Vec::new();
    for dev in cards {
        let read = |f: &str| std::fs::read_to_string(dev.join(f)).unwrap_or_default();
        let (vendor, device) = (read("vendor"), read("device"));
        let name = pci_name(&ids, vendor.trim(), device.trim()).or_else(|| {
            let driver = std::fs::read_link(dev.join("driver")).ok()?;
            let driver = driver.file_name()?.to_string_lossy().into_owned();
            Some(match vendor_name(&vendor) {
                Some(v) => format!("{v} graphics ({driver})"),
                None => driver,
            })
        });
        if let Some(n) = name {
            if !out.contains(&n) {
                out.push(n);
            }
        }
    }
    out
}

/// Where an "Update & reboot" the human asked for stands.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Apply {
    #[default]
    Idle,
    /// The upgrade is running; the machine reboots when it exits 0.
    Running,
    /// It exited 0 and the reboot was requested.
    Installed,
    /// Refused, or failed: the reason, and the machine stays up.
    Failed(String),
}

/// The command channel into the feed thread, which owns the update service's
/// handle (a `Handle` is not `Sync`). Carried through a `Message`.
#[derive(Clone)]
pub struct CmdTx(Sender<Cmd>);

/// What the page asks the feed thread (which owns the `Handle`) to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmd {
    /// Start the upgrade (`After::Reboot`).
    Apply,
    /// Cancel the download.
    Cancel,
}

impl std::fmt::Debug for CmdTx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CmdTx")
    }
}

/// The update state the page shows, and the two-step "Update & reboot" the
/// bar's power widget also offers (ADR 0085). Pure: every transition is a
/// method, so the state machine is tested without a window or a service.
#[derive(Debug, Clone, Default)]
pub struct Upgrade {
    /// The last check; `None` until the feed answers.
    pub check: Option<Update>,
    /// Whether logind offers Reboot. Without it the button is never drawn.
    pub reboot_offered: bool,
    /// The button has been pressed once and awaits Confirm or Cancel.
    pub confirm: bool,
    pub apply: Apply,
    /// How far the running upgrade is, 0..1; `None` is unknown (the bar then
    /// shows its empty track, no number).
    pub progress: Option<f32>,
    /// The helper's stage while an upgrade runs; `None` until it announces one.
    pub phase: Option<Phase>,
    /// Cancel was asked and the outcome has not arrived.
    pub cancelling: bool,
    cmd: Option<CmdTx>,
}

impl Upgrade {
    /// An upgrade is running, or has installed and the machine is restarting.
    pub fn busy(&self) -> bool {
        matches!(self.apply, Apply::Running | Apply::Installed)
    }

    /// The button may be pressed: an Eclipse package is pending (what the bar
    /// requires), logind offers Reboot, the feed is connected, and nothing runs.
    pub fn can_update(&self) -> bool {
        self.cmd.is_some()
            && self.reboot_offered
            && !self.busy()
            && matches!(
                self.check,
                Some(Update::Pending {
                    eclipse_pending: true,
                    ..
                })
            )
    }

    /// Fold a service update: a check result, or an event of the apply.
    pub fn fold(&mut self, update: Update) {
        match update {
            Update::Event(Event::Started { .. }) => {
                self.apply = Apply::Running;
                self.progress = None;
                self.phase = None;
                self.cancelling = false;
            }
            Update::Event(Event::Phase(p)) => {
                if self.apply == Apply::Running {
                    self.phase = Some(p);
                    if p == Phase::Installing {
                        self.cancelling = false;
                    }
                }
            }
            // The download was cancelled: back to the idle banner, the update
            // still pending. Nothing was installed and nothing is scary.
            Update::Event(Event::Cancelled) => {
                self.apply = Apply::Idle;
                self.progress = None;
                self.phase = None;
                self.cancelling = false;
            }
            Update::Event(Event::Refused { reason } | Event::Failed { reason }) => {
                self.apply = Apply::Failed(reason);
                self.phase = None;
                self.cancelling = false;
            }
            Update::Event(Event::Installed { .. }) => {
                self.apply = Apply::Installed;
                self.phase = None;
                self.cancelling = false;
            }
            check @ (Update::Pending { .. } | Update::Unavailable) => self.check = Some(check),
        }
        if !self.can_update() {
            self.confirm = false;
        }
    }

    /// Cancel is offered only while the helper is downloading, nothing is
    /// installed, and no cancel is already on its way.
    pub fn can_cancel(&self) -> bool {
        self.cmd.is_some()
            && self.apply == Apply::Running
            && self.phase == Some(Phase::Downloading)
            && !self.cancelling
    }

    /// The Cancel button was pressed. `true` once: the request is sent and the
    /// page says "Cancelling" until the outcome arrives; a second click finds
    /// no button and does nothing.
    pub fn cancel_run(&mut self) -> bool {
        if !self.can_cancel() {
            return false;
        }
        self.cancelling = true;
        match &self.cmd {
            Some(c) => c.0.send(Cmd::Cancel).is_ok(),
            None => false,
        }
    }

    /// The service refused the cancel: the install began first. Drop the button.
    pub fn cancel_refused(&mut self) {
        self.cancelling = false;
        if self.apply == Apply::Running {
            self.phase = Some(Phase::Installing);
        }
    }

    /// The service's fraction for the running upgrade: clamped to 0..1, and
    /// kept only while one runs.
    pub fn fold_progress(&mut self, fraction: Option<f32>) {
        self.progress = fraction
            .filter(|f| f.is_finite() && self.busy())
            .map(|f| f.clamp(0.0, 1.0));
    }

    pub fn ready(&mut self, cmd: CmdTx) {
        self.cmd = Some(cmd);
    }

    /// The first press: Confirm and Cancel replace the button. Nothing runs.
    pub fn ask(&mut self) {
        if self.can_update() {
            self.confirm = true;
            self.apply = Apply::Idle;
        }
    }

    pub fn cancel(&mut self) {
        self.confirm = false;
    }

    /// The second press. `true` once, and only from the Confirm step while the
    /// update is still offered; the state is Running at once, so a second
    /// click finds no Confirm step and does nothing. The service's own
    /// single-flight ticket is the second guard.
    pub fn confirmed(&mut self) -> bool {
        if !self.confirm || !self.can_update() {
            return false;
        }
        self.confirm = false;
        self.apply = Apply::Running;
        self.progress = None;
        self.phase = None;
        self.cancelling = false;
        match &self.cmd {
            Some(c) => c.0.send(Cmd::Apply).is_ok(),
            None => false,
        }
    }

    /// The pending Eclipse release, if the check found one: `0.4.4`.
    pub fn release(&self) -> Option<String> {
        match &self.check {
            Some(Update::Pending {
                eclipse_pending: true,
                eclipse,
                ..
            }) => release_version(eclipse),
            _ => None,
        }
    }

    /// The release notes page for the pending release.
    pub fn notes_url(&self) -> Option<String> {
        notes_url(&self.release()?)
    }

    /// The page was left: forget a pending Confirm.
    pub fn leave(&mut self) {
        self.confirm = false;
    }
}

/// Where a release's notes live: GitHub releases carry them, tagged `v0.4.3`.
/// The one place this URL is written; only a validated version is appended.
const NOTES_URL: &str = "https://github.com/chasebrowndev/EclipseOS/releases/tag/v";

/// `0.4.4` as numbers, or `None` unless it is digits and single dots only.
fn version_parts(v: &str) -> Option<Vec<u64>> {
    if v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    v.split('.').map(|p| p.parse().ok()).collect()
}

/// The release version a pending package moves to: its new version without
/// the epoch (`1:`) and the package release (`-1`). `None` unless what is
/// left is `[0-9.]` only.
fn pkgver(new: &str) -> Option<String> {
    let v = new.rsplit_once(':').map_or(new, |(_, v)| v);
    let v = v.rsplit_once('-').map_or(v, |(v, _)| v);
    version_parts(v).map(|_| v.to_owned())
}

/// The release the Eclipse packages move to. Every `eclipseos-*` package
/// shares one `pkgver`; if they disagree, the highest.
pub fn release_version(eclipse: &[PendingPkg]) -> Option<String> {
    eclipse
        .iter()
        .filter_map(|p| pkgver(&p.new))
        .max_by_key(|v| version_parts(v))
}

/// The notes page for a validated version.
pub fn notes_url(version: &str) -> Option<String> {
    version_parts(version).map(|_| format!("{NOTES_URL}{version}"))
}

/// Opens `url` in the user's browser: `xdg-open` with a fixed argv, spawned
/// and reaped on its own thread, so nothing waits in `view` or `update`.
pub fn open_url(url: String) {
    std::thread::spawn(move || {
        let child = std::process::Command::new("xdg-open")
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        if let Ok(mut c) = child {
            let _ = c.wait();
        }
    });
}

/// One pass of the feed thread: forward what the service delivered, and start
/// the apply a Confirm asked for. `send(None)` only asks whether the page is
/// still listening; `false` ends the feed.
pub fn pump_once(
    handle: &Handle,
    cmds: &Receiver<Cmd>,
    last_progress: &mut Option<f32>,
    send: &mut dyn FnMut(Option<Message>) -> bool,
) -> bool {
    while let Some(u) = handle.try_recv() {
        if !send(Some(Message::Updates(u))) {
            return false;
        }
    }
    while let Ok(cmd) = cmds.try_recv() {
        match cmd {
            Cmd::Apply => handle.apply(After::Reboot),
            Cmd::Cancel => {
                // The service accepts it only while downloading; a refusal
                // means the install began first.
                if !handle.cancel() && !send(Some(Message::UpdateCancelRefused)) {
                    return false;
                }
            }
        }
    }
    // The fraction the service computed for the bar's job, sent when it moves.
    let now = handle.progress();
    if now != *last_progress {
        *last_progress = now;
        if !send(Some(Message::UpdateProgress(now))) {
            return false;
        }
    }
    send(None)
}

/// The update feed: runs `ec_services::updates` on its own thread, forwards
/// every result and event, and takes the apply command. The service runs
/// `checkupdates` once when it starts and every half hour after, so opening
/// the page rechecks. It lives while the page shows, or while an upgrade runs.
pub fn feed() -> Subscription<Message> {
    Subscription::run(|| {
        iced::stream::channel(16, async move |mut sender| {
            std::thread::spawn(move || {
                let mut send = |m: Option<Message>| match m {
                    Some(m) => match sender.try_send(m) {
                        Ok(()) => true,
                        Err(e) => !e.is_disconnected(),
                    },
                    None => !sender.is_closed(),
                };
                let (tx, rx) = mpsc::channel();
                if !send(Some(Message::UpdateReady(CmdTx(tx)))) {
                    return;
                }
                let offered = Session::connect()
                    .map(|s| s.availability(Action::Reboot).offered())
                    .unwrap_or(false);
                if !send(Some(Message::UpdateReboot(offered))) {
                    return;
                }
                let handle = updates::spawn();
                let mut last = None;
                while pump_once(&handle, &rx, &mut last, &mut send) {
                    std::thread::sleep(Duration::from_millis(250));
                }
            });
        })
    })
}

/// What the banner says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub title: String,
    /// The release, `v0.4.4`: the page's one live yellow, after the title.
    pub release: Option<String>,
    pub detail: String,
    /// An update waits or runs: the banner wears the arrow.
    pub arrow: bool,
}

/// The banner's words. A full release is the update, so there is no count.
pub fn update_summary(state: Option<&Update>, apply: &Apply) -> Summary {
    let say = |title: &str, release: Option<String>, detail: &str| Summary {
        title: title.into(),
        release,
        detail: detail.into(),
        arrow: false,
    };
    let release = match state {
        Some(Update::Pending {
            eclipse_pending: true,
            eclipse,
            ..
        }) => release_version(eclipse).map(|v| format!("v{v}")),
        _ => None,
    };
    match apply {
        Apply::Running => {
            return Summary {
                arrow: true,
                ..say("Updating", release, "")
            };
        }
        Apply::Installed => return say("Update installed", None, "Restarting now."),
        _ => {}
    }
    match state {
        None => say("Checking for updates", None, "Asking the package database."),
        Some(Update::Unavailable) => say(
            "Unable to check for updates",
            None,
            "The check did not finish. It needs checkupdates (pacman-contrib) and a network link.",
        ),
        // Events are folded into `Apply`; they are never a check result.
        Some(Update::Event(_)) => say("Checking for updates", None, ""),
        Some(Update::Pending { total: 0, .. }) => say("Up to date", None, "No updates are waiting."),
        Some(Update::Pending { eclipse_pending, .. }) => {
            let detail = match apply {
                Apply::Failed(reason) => format!("Couldn't update: {reason}. The computer is still running."),
                _ if *eclipse_pending => String::new(),
                _ => "System packages only; no Eclipse release is waiting.".into(),
            };
            if *eclipse_pending {
                Summary {
                    title: "Update available".into(),
                    release,
                    detail,
                    arrow: true,
                }
            } else {
                Summary {
                    title: "System updates available".into(),
                    release: None,
                    detail,
                    arrow: true,
                }
            }
        }
    }
}

/// The page's blocks, under its header.
pub fn blocks(app: &App) -> Vec<Element<'_, Message, Theme>> {
    vec![banner(app), device(app), facts(app)]
}

/// How many columns `n` equal cells take in `width`: as many as fit at `min_w`,
/// then spread evenly over the rows that needs, so five cells are 3 + 2 and
/// not 4 + 1. A continuous function of the width, with no threshold of its own.
pub fn columns(width: f32, min_w: f32, gap: f32, n: usize) -> usize {
    if n == 0 || !width.is_finite() {
        return 1;
    }
    let fit = (((width + gap) / (min_w + gap)).floor().max(1.0) as usize).min(n);
    let rows = n.div_ceil(fit);
    n.div_ceil(rows)
}

/// `n` cells built by `make`, in rows of [`columns`] equal columns.
fn grid<'a>(
    n: usize,
    min_w: f32,
    gap: f32,
    make: impl Fn(usize) -> Element<'a, Message, Theme> + 'a,
) -> Element<'a, Message, Theme> {
    responsive(move |size| {
        let cols = columns(size.width, min_w, gap, n);
        let mut out = Column::new().spacing(gap).width(Length::Fill);
        let mut i = 0;
        while i < n {
            let mut r = Row::new().spacing(gap).width(Length::Fill);
            for c in 0..cols {
                r = r.push(if i + c < n {
                    make(i + c)
                } else {
                    Space::new().width(Length::Fill).into()
                });
            }
            out = out.push(r);
            i += cols;
        }
        out.into()
    })
    .height(Length::Shrink)
    .into()
}

fn text_line<'a>(
    s: impl Into<String>,
    f: iced::Font,
    px: f32,
    style: fn(&Theme) -> iced::widget::text::Style,
) -> Element<'a, Message, Theme> {
    text(s.into()).font(f).size(px).style(style).into()
}

/// The banner's mark: the up-arrow tile (a step brighter, like the current
/// page's) while an update waits or runs, the neutral cube tile otherwise, so
/// the arrow means "update waiting". The same glass tile as every other.
fn banner_mark<'a>(arrow: bool) -> Element<'a, Message, Theme> {
    if arrow {
        tile(Glyph::ArrowUp, Hue::Home, art::HERO_TILE, true)
    } else {
        tile(Glyph::Cube, Hue::Home, art::HERO_TILE, false)
    }
}

/// The update banner: its mark, the state in words, the buttons, and the
/// release in the page's one yellow.
fn banner(app: &App) -> Element<'_, Message, Theme> {
    let up = &app.upgrade;
    let mut sum = update_summary(up.check.as_ref(), &up.apply);
    if up.cancelling {
        sum.detail = "Cancelling".into();
    }
    let mut head_parts: Vec<Element<'_, Message, Theme>> = vec![text_line(
        if sum.release.is_some() {
            format!("{}:", sum.title)
        } else {
            sum.title.clone()
        },
        font::UI_SEMIBOLD,
        art::HOST_SIZE,
        theme::text_primary,
    )];
    if let Some(v) = &sum.release {
        // The one live yellow: the release that is waiting.
        head_parts.push(text_line(
            v.clone(),
            font::UI_SEMIBOLD,
            art::HOST_SIZE,
            theme::text_accent,
        ));
    }
    let head = Row::with_children(head_parts)
        .spacing(space::PILL_GAP)
        .align_y(Alignment::End)
        .wrap()
        .vertical_spacing(space::LINE_GAP);
    // The title and its detail sit close; the bar and the buttons stand off
    // from them by the row gap, the same step between each block of the card.
    let mut text_block = column![head].spacing(space::LINE_GAP);
    if !sum.detail.is_empty() {
        text_block = text_block.push(text_line(
            sum.detail,
            font::UI,
            size::BODY_SMALL,
            theme::text_secondary,
        ));
    }
    let mut words = column![text_block];
    if matches!(up.apply, Apply::Running) {
        // The service's own fraction; unknown is the empty track, no number.
        let f = up.progress.unwrap_or(0.0);
        words = words.push(
            responsive(move |s| meter_bar(s.width, f, color::text_secondary()))
                .height(Length::Fixed(drawer::METER_H)),
        );
    }
    let mut words = words.spacing(space::ROW_Y).width(Length::Fill);
    let ring = |label: &str, msg: Message, f: Focus| {
        focus_ring(
            pill(label, false, msg),
            app.focus == Some(f),
            radius::PILL,
            Length::Shrink,
        )
    };
    let mut actions: Vec<Element<'_, Message, Theme>> = Vec::new();
    if up.can_update() && up.confirm {
        actions.push(text_line(
            "Upgrade all packages and reboot now? Save your work.",
            font::UI_MEDIUM,
            size::BODY_SMALL,
            theme::text_primary,
        ));
        actions.push(ring("Confirm", Message::UpdateConfirm, Focus::UpdateConfirm));
        actions.push(ring("Cancel", Message::UpdateCancel, Focus::UpdateCancel));
    } else {
        if up.can_update() {
            actions.push(ring("Update & reboot", Message::UpdateAsk, Focus::UpdateAsk));
        }
        if up.notes_url().is_some() && !matches!(up.apply, Apply::Installed) {
            actions.push(ring("Changelog", Message::UpdateNotes, Focus::UpdateNotes));
        }
        // Only while downloading: once the install begins it cannot be undone.
        if up.can_cancel() {
            actions.push(ring("Cancel", Message::UpdateCancelRun, Focus::UpdateCancelRun));
        }
    }
    if !actions.is_empty() {
        words = words.push(
            Row::with_children(actions)
                .spacing(space::PILL_GAP)
                .align_y(Alignment::Center)
                .wrap()
                .vertical_spacing(space::PILL_GAP),
        );
    }
    panel(
        app.glass_radius,
        app.hairline_cards,
        row![banner_mark(sum.arrow), words]
            .spacing(space::CARD)
            .align_y(Alignment::Center),
    )
}

/// One cell of the status grid: a subject, its reading, an optional meter and
/// a line under it.
fn cell<'a>(
    subject: &str,
    reading: String,
    detail: String,
    fraction: Option<f32>,
) -> Element<'a, Message, Theme> {
    let mut col = column![
        micro_label(subject),
        text_line(reading, font::UI_MEDIUM, size::PROMPT, theme::text_primary),
    ]
    .spacing(space::LINE_GAP * 2.0)
    .width(Length::Fill);
    if let Some(f) = fraction {
        col = col.push(
            responsive(move |s| meter_bar(s.width, f, color::text_secondary()))
                .height(Length::Fixed(drawer::METER_H)),
        );
    }
    col.push(text_line(
        detail,
        font::UI,
        size::BODY_SMALL,
        theme::text_tertiary,
    ))
    .into()
}

/// The device card: the host's name and what it runs, then four readings.
fn device(app: &App) -> Element<'_, Message, Theme> {
    let sys = &app.sys;
    let host = if sys.host.is_empty() {
        "This computer"
    } else {
        sys.host.as_str()
    };
    let head = row![
        tile(Glyph::Monitor, Hue::Home, art::HERO_TILE, false),
        column![
            text_line(host, font::UI_SEMIBOLD, art::HOST_SIZE, theme::text_primary),
            text_line(
                if sys.model.is_empty() {
                    os_label(&sys.release)
                } else {
                    sys.model.clone()
                },
                font::UI,
                size::BODY_SMALL,
                theme::text_secondary,
            ),
        ]
        .spacing(space::LINE_GAP),
    ]
    .spacing(space::CARD)
    .align_y(Alignment::Center);

    let frac = |(used, total): (u64, u64)| used as f32 / total as f32;
    let memory = match sys.mem {
        Some(m) => (
            bytes_text(m.0),
            format!("of usable {} in use", bytes_text(m.1)),
            Some(frac(m)),
        ),
        None => ("\u{2014}".into(), "not reported".into(), None),
    };
    let storage = match sys.disk {
        Some(d) => (
            bytes_text(d.0),
            format!("of usable {} used on /", bytes_text(d.1)),
            Some(frac(d)),
        ),
        None => ("\u{2014}".into(), "not reported".into(), None),
    };
    let power = match &sys.battery {
        Some((pct, status)) => (
            format!("{pct} %"),
            Some(battery_state(status))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "battery".into()),
            Some(f32::from(*pct) / 100.0),
        ),
        None => ("No battery".into(), "mains power".into(), None),
    };
    let up = (
        sys.uptime.map_or("\u{2014}".to_owned(), uptime_text),
        "since boot".to_owned(),
        None,
    );
    let cells = [
        ("Memory", memory),
        ("Storage", storage),
        (if sys.battery.is_some() { "Battery" } else { "Power" }, power),
        ("Uptime", up),
    ];
    panel(
        app.glass_radius,
        app.hairline_cards,
        column![
            head,
            hairline(),
            grid(cells.len(), art::CELL_MIN_W, space::BLOCK, move |i| {
                let (subject, (reading, detail, f)) = &cells[i];
                cell(subject, reading.clone(), detail.clone(), *f)
            }),
        ]
        .spacing(space::BLOCK),
    )
}

/// `1.9`, `2`, `1.25`: a scale without trailing zeros.
pub fn scale_text(scale: f64) -> String {
    let s = format!("{scale:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// The plain facts, one hairline row each.
fn facts(app: &App) -> Element<'_, Message, Theme> {
    let sys = &app.sys;
    let mut rows: Vec<Element<'_, Message, Theme>> = Vec::new();
    let mut add = |label: &str, v: &str| {
        if !v.is_empty() {
            rows.push(list_row(label, value(v)));
        }
    };
    add("Operating System", &os_label(&sys.release));
    add("Kernel", &sys.kernel);
    add("Processor", &sys.cpu);
    for g in &sys.gpus {
        add("Graphics", g);
    }
    let on: Vec<_> = app.outputs.iter().filter(|o| o.enabled).collect();
    for o in &on {
        let label = if on.len() > 1 { o.name.as_str() } else { "Display" };
        add(
            label,
            &format!("{} \u{b7} scale {}", o.mode_display(), scale_text(o.scale)),
        );
    }
    let (state, link) = app.net.chip();
    add(
        "Network",
        &if link == "\u{2014}" {
            state
        } else {
            format!("{state} \u{b7} {link}")
        },
    );
    inset_list("This computer", rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ec_services::updates::PendingPkg;

    #[test]
    fn the_model_leads_with_the_vendor_and_skips_firmware_placeholders() {
        assert_eq!(
            model_name("Framework", "Laptop 13 (AMD Ryzen AI 300 Series)"),
            "Framework Laptop 13 (AMD Ryzen AI 300 Series)"
        );
        assert_eq!(model_name("LENOVO", "LENOVO 21A1"), "LENOVO 21A1");
        assert_eq!(model_name("To Be Filled By O.E.M.", "Desk"), "Desk");
        assert_eq!(model_name("ASUS", "System Product Name"), "");
        assert_eq!(model_name("", ""), "");
    }

    #[test]
    fn uptime_reads_the_first_field_and_refuses_junk() {
        assert_eq!(parse_uptime("12345.67 9999.00\n"), Some(12345));
        assert_eq!(parse_uptime(""), None);
        assert_eq!(parse_uptime("nan 1"), None);
        assert_eq!(parse_uptime("-4 1"), None);
    }

    #[test]
    fn uptime_names_its_two_largest_units() {
        assert_eq!(uptime_text(0), "0 m");
        assert_eq!(uptime_text(59 * 60), "59 m");
        assert_eq!(uptime_text(4 * 3600 + 12 * 60), "4 h 12 m");
        assert_eq!(uptime_text(3 * 86_400 + 4 * 3600 + 59), "3 d 4 h");
    }

    #[test]
    fn the_cpu_loses_its_marks_and_counts_threads() {
        let t = "processor\t: 0\nmodel name\t: Intel(R) Core(TM) i7-1260P\nprocessor\t: 1\nmodel name\t: x\n";
        assert_eq!(parse_cpu(t), "Intel Core i7-1260P \u{b7} 2 threads");
        assert_eq!(parse_cpu("processor : 0\n"), "");
    }

    #[test]
    fn memory_in_use_is_total_less_available() {
        let t = "MemTotal:       32000000 kB\nMemFree: 1 kB\nMemAvailable:   16000000 kB\n";
        assert_eq!(parse_meminfo(t), Some((16_000_000 * 1024, 32_000_000 * 1024)));
        assert_eq!(parse_meminfo("MemTotal: 5 kB\n"), None);
        assert_eq!(parse_meminfo(""), None);
    }

    #[test]
    fn sizes_pick_a_unit() {
        assert_eq!(bytes_text(512 * 1024 * 1024), "512 MiB");
        assert_eq!(bytes_text(8 * 1024 * 1024 * 1024 + 512 * 1024 * 1024), "8.5 GiB");
        assert_eq!(bytes_text(0), "0 B");
    }

    #[test]
    fn a_gpu_is_named_from_pci_ids() {
        let ids = "# comment\n8086  Intel Corporation\n\t46a6  Alder Lake-P GT2 [Iris Xe Graphics]\n\
                   1002  Advanced Micro Devices, Inc. [AMD/ATI]\n\t1114  Strix [Radeon 880M / 890M]\n\t\t1043 8a2b  sub\n\t1115  Other\n\
                   10de  NVIDIA Corporation\n";
        assert_eq!(
            pci_name(ids, "0x1002", "0x1114").as_deref(),
            Some("AMD Radeon 880M / 890M")
        );
        assert_eq!(
            pci_name(ids, "0x8086", "0x46a6").as_deref(),
            Some("Intel Iris Xe Graphics")
        );
        // An unknown device keeps the vendor; an unknown vendor is nothing.
        assert_eq!(pci_name(ids, "0x1002", "0xffff").as_deref(), Some("AMD"));
        assert_eq!(pci_name(ids, "0x1234", "0x0001"), None);
        assert_eq!(pci_name("", "0x1002", "0x1114"), None);
    }

    #[test]
    fn battery_words() {
        assert_eq!(battery_state("Discharging"), "on battery");
        assert_eq!(battery_state("Charging"), "charging");
        assert_eq!(battery_state("Weird"), "weird");
    }

    fn pkg(n: &str) -> PendingPkg {
        PendingPkg {
            name: n.into(),
            old: "1".into(),
            new: "2".into(),
        }
    }

    #[test]
    fn the_banner_states_each_update_case() {
        let idle = Apply::Idle;
        let t = |u: Option<Update>| update_summary(u.as_ref(), &idle);
        assert_eq!(t(None).title, "Checking for updates");
        assert_eq!(t(Some(Update::Unavailable)).title, "Unable to check for updates");
        let none = Update::Pending {
            total: 0,
            eclipse_pending: false,
            eclipse: vec![],
        };
        assert_eq!(t(Some(none)).title, "Up to date");
        let sys = t(Some(Update::Pending {
            total: 4,
            eclipse_pending: false,
            eclipse: vec![],
        }));
        assert_eq!(
            (sys.title.as_str(), sys.release),
            ("System updates available", None)
        );
        assert!(sys.detail.contains("no Eclipse release"));
        let ec = t(Some(Update::Pending {
            total: 6,
            eclipse_pending: true,
            eclipse: vec![pkg_to("eclipseos-abyss", "0.4.4-1"), pkg_to("ec-ctl", "0.4.4-1")],
        }));
        assert_eq!(
            (ec.title.as_str(), ec.release.as_deref()),
            ("Update available", Some("v0.4.4"))
        );
        assert!(ec.detail.is_empty(), "{}", ec.detail);
    }

    fn pkg_to(n: &str, new: &str) -> PendingPkg {
        PendingPkg {
            name: n.into(),
            old: "0.4.3-1".into(),
            new: new.into(),
        }
    }

    #[test]
    fn the_release_is_the_highest_pkgver_without_epoch_or_pkgrel() {
        let one = [pkg_to("eclipseos-abyss", "0.4.4-1")];
        assert_eq!(release_version(&one).as_deref(), Some("0.4.4"));
        let mixed = [
            pkg_to("eclipseos-abyss", "1:0.4.9-2"),
            pkg_to("eclipseos-toasts", "0.4.10-1"),
            pkg_to("ec-ctl", "0.4.4-3"),
        ];
        // 0.4.10 is higher than 0.4.9 numerically, not as text.
        assert_eq!(release_version(&mixed).as_deref(), Some("0.4.10"));
        // A version with anything but digits and dots is dropped.
        let junk = [
            pkg_to("eclipseos-abyss", "0.4.4+git.abc-1"),
            pkg_to("ec-ctl", "0.5.0-1"),
        ];
        assert_eq!(release_version(&junk).as_deref(), Some("0.5.0"));
        assert_eq!(release_version(&[pkg_to("ec-ctl", "../x-1")]), None);
        assert_eq!(release_version(&[]), None);
    }

    #[test]
    fn the_notes_url_is_built_only_from_a_clean_version() {
        assert_eq!(
            notes_url("0.4.4").as_deref(),
            Some("https://github.com/chasebrowndev/EclipseOS/releases/tag/v0.4.4")
        );
        for bad in [
            "",
            "0.4.4/../x",
            "v0.4.4",
            "0.4.4 -a",
            "0..4",
            "1.2;rm",
            "0.4.4\n",
        ] {
            assert_eq!(notes_url(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn notes_are_offered_only_for_an_eclipse_release() {
        let up = Upgrade {
            check: Some(Update::Pending {
                total: 9,
                eclipse_pending: true,
                eclipse: vec![pkg_to("eclipseos-abyss", "0.4.4-1")],
            }),
            ..Upgrade::default()
        };
        assert!(up.notes_url().unwrap().ends_with("/v0.4.4"));
        let sys = Upgrade {
            check: Some(Update::Pending {
                total: 9,
                eclipse_pending: false,
                eclipse: vec![],
            }),
            ..Upgrade::default()
        };
        assert!(sys.notes_url().is_none());
    }

    fn eclipse_pending() -> Update {
        Update::Pending {
            total: 3,
            eclipse_pending: true,
            eclipse: vec![pkg("eclipseos-abyss")],
        }
    }

    /// A ready upgrade whose commands land in the returned receiver.
    fn ready() -> (Upgrade, Receiver<Cmd>) {
        let (tx, rx) = mpsc::channel();
        let mut u = Upgrade::default();
        u.ready(CmdTx(tx));
        u.reboot_offered = true;
        u.fold(eclipse_pending());
        (u, rx)
    }

    #[test]
    fn the_button_needs_an_eclipse_update_logind_and_the_feed() {
        let (mut u, _rx) = ready();
        assert!(u.can_update());
        u.reboot_offered = false;
        assert!(!u.can_update());
        u.reboot_offered = true;
        u.fold(Update::Pending {
            total: 5,
            eclipse_pending: false,
            eclipse: vec![],
        });
        assert!(!u.can_update(), "system packages alone are not offered");
        assert!(!Upgrade::default().can_update());
    }

    #[test]
    fn one_press_only_asks_and_cancel_forgets() {
        let (mut u, rx) = ready();
        u.ask();
        assert!(u.confirm);
        u.cancel();
        assert!(!u.confirm);
        assert!(!u.confirmed(), "no Confirm step, nothing runs");
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn confirm_starts_once_and_a_second_click_does_nothing() {
        let (mut u, rx) = ready();
        u.ask();
        assert!(u.confirmed());
        assert_eq!(u.apply, Apply::Running);
        assert!(u.busy() && !u.can_update());
        assert!(!u.confirmed());
        u.ask();
        assert!(!u.confirm, "busy: no new Confirm step");
        assert!(
            rx.try_recv().is_ok() && rx.try_recv().is_err(),
            "exactly one command"
        );
    }

    #[test]
    fn progress_is_clamped_known_only_while_running_and_reset_per_run() {
        let (mut u, _rx) = ready();
        u.fold_progress(Some(0.3));
        assert_eq!(u.progress, None, "nothing runs yet");
        u.ask();
        assert!(u.confirmed());
        u.fold_progress(Some(0.4));
        assert_eq!(u.progress, Some(0.4));
        u.fold_progress(Some(7.0));
        assert_eq!(u.progress, Some(1.0));
        u.fold_progress(Some(-1.0));
        assert_eq!(u.progress, Some(0.0));
        u.fold_progress(Some(f32::NAN));
        assert_eq!(u.progress, None);
        u.fold_progress(Some(0.6));
        u.fold(Update::Event(Event::Started { then: After::Reboot }));
        assert_eq!(u.progress, None, "a new run starts unknown");
        u.fold_progress(Some(0.6));
        u.fold(Update::Event(Event::Failed { reason: "x".into() }));
        u.fold_progress(Some(0.9));
        assert_eq!(u.progress, None, "idle again: nothing to show");
    }

    #[test]
    fn a_failure_keeps_the_machine_up_and_allows_another_try() {
        let (mut u, _rx) = ready();
        u.ask();
        assert!(u.confirmed());
        u.fold(Update::Event(Event::Failed {
            reason: "the upgrade exited with status 1".into(),
        }));
        assert_eq!(u.apply, Apply::Failed("the upgrade exited with status 1".into()));
        assert!(!u.busy() && u.can_update());
        let sum = update_summary(u.check.as_ref(), &u.apply);
        assert!(sum.detail.contains("exited with status 1") && sum.detail.contains("still running"));
        u.fold(Update::Event(Event::Refused {
            reason: "an update is already running".into(),
        }));
        assert!(matches!(u.apply, Apply::Failed(_)));
    }

    fn running() -> (Upgrade, Receiver<Cmd>) {
        let (mut u, rx) = ready();
        u.ask();
        assert!(u.confirmed());
        assert_eq!(rx.try_recv(), Ok(Cmd::Apply));
        u.fold(Update::Event(Event::Started { then: After::Reboot }));
        (u, rx)
    }

    #[test]
    fn cancel_is_offered_only_while_downloading() {
        let (mut u, _rx) = running();
        assert!(!u.can_cancel(), "no phase announced yet");
        u.fold(Update::Event(Event::Phase(Phase::Downloading)));
        assert!(u.can_cancel());
        u.fold(Update::Event(Event::Phase(Phase::Installing)));
        assert!(!u.can_cancel(), "installing is final");
        assert!(u.busy(), "the bar and Changelog stay");
        // Not running: a phase event is ignored.
        let (mut idle, _rx) = ready();
        idle.fold(Update::Event(Event::Phase(Phase::Downloading)));
        assert_eq!(idle.phase, None);
        assert!(!idle.can_cancel());
    }

    #[test]
    fn cancel_fires_once_and_says_so_until_the_outcome() {
        let (mut u, rx) = running();
        u.fold(Update::Event(Event::Phase(Phase::Downloading)));
        assert!(u.cancel_run());
        assert!(u.cancelling && !u.can_cancel());
        assert!(!u.cancel_run(), "a second click does nothing");
        assert_eq!(rx.try_recv(), Ok(Cmd::Cancel));
        assert!(rx.try_recv().is_err(), "exactly one command");
    }

    #[test]
    fn cancelled_returns_to_the_idle_banner_with_the_update_still_pending() {
        let (mut u, _rx) = running();
        u.fold(Update::Event(Event::Phase(Phase::Downloading)));
        u.fold_progress(Some(0.4));
        assert!(u.cancel_run());
        u.fold(Update::Event(Event::Cancelled));
        assert_eq!(u.apply, Apply::Idle);
        assert!(!u.busy() && !u.cancelling && u.phase.is_none() && u.progress.is_none());
        assert!(u.can_update(), "the update is still offered");
        let s = update_summary(u.check.as_ref(), &u.apply);
        assert_eq!(
            (s.title.as_str(), s.release.as_deref()),
            ("Update available", Some("v2"))
        );
        assert!(!s.detail.contains("ouldn"), "nothing scary: {}", s.detail);
    }

    #[test]
    fn a_refused_cancel_drops_the_button_and_a_failure_clears_the_phase() {
        let (mut u, _rx) = running();
        u.fold(Update::Event(Event::Phase(Phase::Downloading)));
        assert!(u.cancel_run());
        u.cancel_refused();
        assert!(!u.can_cancel() && !u.cancelling);
        assert_eq!(u.phase, Some(Phase::Installing));
        u.fold(Update::Event(Event::Failed { reason: "x".into() }));
        assert_eq!(u.phase, None);
    }

    #[test]
    fn phase_and_cancelled_are_never_stored_as_a_check_result() {
        let (mut u, _rx) = ready();
        let before = u.check.clone();
        u.fold(Update::Event(Event::Phase(Phase::Downloading)));
        u.fold(Update::Event(Event::Cancelled));
        assert_eq!(u.check, before);
    }

    #[test]
    fn started_and_installed_events_read_as_running_and_restarting() {
        let (mut u, _rx) = ready();
        u.fold(Update::Event(Event::Started { then: After::Reboot }));
        assert_eq!(u.apply, Apply::Running);
        assert_eq!(update_summary(u.check.as_ref(), &u.apply).title, "Updating");
        u.fold(Update::Event(Event::Installed { then: After::Reboot }));
        assert_eq!(
            update_summary(u.check.as_ref(), &u.apply).title,
            "Update installed"
        );
        assert!(u.busy());
    }

    #[test]
    fn losing_the_update_or_leaving_drops_the_confirm_step() {
        let (mut u, _rx) = ready();
        u.ask();
        u.fold(Update::Unavailable);
        assert!(!u.confirm);
        let (mut u, _rx) = ready();
        u.ask();
        u.leave();
        assert!(!u.confirm);
    }

    mod driver {
        //! The feed's pump against the real service with fake seams: never
        //! pkexec, pacman or logind.
        use super::*;
        use ec_ipc::progress::Request as FeedRequest;
        use ec_services::updates::{spawn_with, Captured, Deps, Feed, Power, RunError, Runner};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex};
        use std::time::Instant;

        struct Fake {
            streamed: Mutex<Vec<Vec<String>>>,
            exit: i32,
        }
        impl Runner for Fake {
            fn capture(&self, argv: &[String], _: Duration) -> Result<Captured, RunError> {
                assert_eq!(argv[0], "checkupdates");
                Ok(Captured {
                    code: Some(0),
                    stdout: "eclipseos-abyss 1-1 -> 2-1\nglibc 1-1 -> 2-1\n".into(),
                })
            }
            fn stream(
                &self,
                argv: &[String],
                _: Duration,
                _: &mut dyn FnMut(&str),
            ) -> Result<Option<i32>, RunError> {
                self.streamed.lock().unwrap().push(argv.to_vec());
                Ok(Some(self.exit))
            }
        }
        struct NoFeed;
        impl Feed for NoFeed {
            fn send(&self, _: FeedRequest) {}
        }
        struct CountPower(AtomicUsize);
        impl Power for CountPower {
            fn perform(&self, _: After) -> Result<(), String> {
                self.0.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        }

        /// Drives the pump until `done`, folding what it forwards into an Upgrade.
        fn run(exit: i32, done: impl Fn(&Upgrade) -> bool) -> (Upgrade, Arc<Fake>, Arc<CountPower>) {
            let fake = Arc::new(Fake {
                streamed: Mutex::new(Vec::new()),
                exit,
            });
            let power = Arc::new(CountPower(AtomicUsize::new(0)));
            let handle = spawn_with(
                Deps {
                    runner: fake.clone(),
                    feed: Arc::new(NoFeed),
                    power: power.clone(),
                },
                Duration::from_secs(3600),
            );
            let (tx, rx) = mpsc::channel();
            let mut up = Upgrade::default();
            up.ready(CmdTx(tx));
            up.reboot_offered = true;
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut asked = false;
            let mut last = None;
            while !done(&up) {
                assert!(Instant::now() < deadline, "timed out: {up:?}");
                let mut got = Vec::new();
                let mut prog = None;
                pump_once(&handle, &rx, &mut last, &mut |m| {
                    match m {
                        Some(Message::Updates(u)) => got.push(Some(u)),
                        Some(Message::UpdateProgress(p)) => prog = Some(p),
                        _ => {}
                    }
                    true
                });
                for u in got.into_iter().flatten() {
                    up.fold(u);
                }
                if let Some(p) = prog {
                    up.fold_progress(p);
                }
                if up.can_update() && !asked {
                    asked = true;
                    up.ask();
                    assert!(up.confirmed());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            (up, fake, power)
        }

        #[test]
        fn a_confirmed_update_runs_the_helper_once_then_reboots() {
            let (up, fake, power) = run(0, |u| u.apply == Apply::Installed);
            assert_eq!(up.apply, Apply::Installed);
            let calls = fake.streamed.lock().unwrap().clone();
            assert_eq!(calls.len(), 1);
            assert_eq!(calls[0], ec_services::updates::plan(true).unwrap());
            std::thread::sleep(Duration::from_millis(100));
            assert_eq!(power.0.load(Ordering::SeqCst), 1);
        }

        #[test]
        fn a_failed_update_never_reboots() {
            let (up, _fake, power) = run(1, |u| matches!(u.apply, Apply::Failed(_)));
            assert!(matches!(up.apply, Apply::Failed(_)));
            std::thread::sleep(Duration::from_millis(100));
            assert_eq!(power.0.load(Ordering::SeqCst), 0);
        }
    }

    #[test]
    fn scales_drop_trailing_zeros() {
        assert_eq!(scale_text(2.0), "2");
        assert_eq!(scale_text(1.898438), "1.9");
        assert_eq!(scale_text(1.25), "1.25");
    }

    #[test]
    fn columns_are_continuous_and_balanced() {
        // Five cells never read 4 + 1.
        assert_eq!(columns(848.0, 156.0, 6.0, 5), 5);
        assert_eq!(columns(700.0, 156.0, 6.0, 5), 3);
        assert_eq!(columns(300.0, 156.0, 6.0, 5), 1);
        assert_eq!(columns(10.0, 156.0, 6.0, 5), 1);
        assert_eq!(columns(f32::NAN, 156.0, 6.0, 5), 1);
        assert_eq!(columns(900.0, 200.0, 18.0, 4), 4);
        assert_eq!(columns(500.0, 200.0, 18.0, 4), 2);
        // Non-increasing as the width shrinks, one step at a time never to zero.
        let mut last = usize::MAX;
        for w in (0..1200).rev().step_by(7) {
            let c = columns(w as f32, 160.0, 6.0, 6);
            assert!((1..=6).contains(&c) && c <= last, "{w}: {c} after {last}");
            last = c;
        }
    }
}
