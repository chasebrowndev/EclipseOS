// SPDX-License-Identifier: AGPL-3.0-only
//! Eclipse system updates for the taskbar's power widget: "Update & reboot"
//! and "Update & power off" (ADR 0085).
//!
//! The widget offers the item only while an Eclipse package update is pending.
//! Running it is always a full upgrade, `pacman -Syu`, of every pending package.
//! A subset upgrade is a partial upgrade, and a partial upgrade can leave a
//! shared library out of step with the packages that link against it, so the
//! count the widget shows is the total of all pending packages.
//!
//! The upgrade runs through `pkexec` on polkit action `org.eclipse.update.apply`,
//! whose helper `/usr/lib/eclipse/ec-update-apply` accepts exactly `all` and
//! execs pacman itself. Progress goes to the progress feed as job
//! `eclipse-update`. Only exit status 0 leads to the power action, through
//! logind; every other outcome leaves the machine running.
//!
//! Discovery is ours: `pacman -Sy` into a private database, under
//! `unshare --map-root-user` so it needs no root and never touches the system's
//! sync database, then `pacman -Qu` against it. It runs on start, every
//! [`CHECK_INTERVAL`], and on [`Handle::refresh`]; a host where it cannot run
//! reports [`Update::Unavailable`]. Telling the human about what it finds is
//! [`crate::update_notify`].
//!
//! Like every watcher here: one thread, an `mpsc` channel to the GUI, and
//! [`Handle::try_recv`]. Nothing here is in the TCB. It holds no capability;
//! the privileged step is pkexec, polkit and the helper.
//!
//! The process, feed and power seams are traits so the tests never run pacman
//! or touch logind.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use ec_ipc::progress::{socket_path, Request as FeedRequest};

use crate::session::{Action, Session};
use crate::update_notify::Announcer;

/// How often pending updates are rediscovered while the service runs.
pub const CHECK_INTERVAL: Duration = Duration::from_secs(30 * 60);
/// The sync can take a while on a slow link. Past this it is killed and the
/// check reads as unavailable.
const CHECK_TIMEOUT: Duration = Duration::from_secs(300);
/// Feed sends are best effort and must never stall the upgrade.
const FEED_TIMEOUT: Duration = Duration::from_millis(500);
const POLL: Duration = Duration::from_millis(20);
/// The longest one upgrade may run. Generous: a full pacman run with a large
/// download fits well inside it. Past it the group is killed, so a hung pacman
/// or a stuck polkit prompt cannot hold the single-flight ticket until restart.
const APPLY_TIMEOUT: Duration = Duration::from_secs(45 * 60);

/// How far the running upgrade is, 0..1, as the same tracker that feeds the
/// bar's progress job computes it (download then transaction). One shared
/// cell: the apply thread writes, the [`Handle`] reads. `None` is unknown (no
/// `Total Download Size` seen yet, or nothing running), never a made-up zero.
#[derive(Debug, Clone)]
pub struct Progress(Arc<AtomicU32>);

/// The cell's "unknown": an f32 NaN pattern no clamped value can equal.
const UNKNOWN: u32 = u32::MAX;

impl Default for Progress {
    fn default() -> Self {
        Self(Arc::new(AtomicU32::new(UNKNOWN)))
    }
}

impl Progress {
    /// Record a fraction, clamped to 0..1; a NaN or infinity is unknown.
    pub fn set(&self, fraction: Option<f32>) {
        let bits = match fraction {
            Some(f) if f.is_finite() => f.clamp(0.0, 1.0).to_bits(),
            _ => UNKNOWN,
        };
        self.0.store(bits, Ordering::Release);
    }

    pub fn get(&self) -> Option<f32> {
        match self.0.load(Ordering::Acquire) {
            UNKNOWN => None,
            bits => Some(f32::from_bits(bits)),
        }
    }
}

/// Which stage of a staged upgrade the helper reports (ADR 0085 amendment).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// pacman is refreshing the sync databases and downloading. Nothing is
    /// installed yet; this is the only phase that can be cancelled.
    Downloading,
    /// The transaction has begun. Never cancellable.
    Installing,
}

/// A line the helper prints at a phase boundary. Parsed strictly: the whole
/// line must match, so pacman's own output can never be mistaken for one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker {
    Download,
    Install,
    Cancelled,
}

/// Reads a helper phase marker line.
pub fn parse_phase_marker(line: &str) -> Option<Marker> {
    match line.trim_end() {
        "ec-update-phase: download" => Some(Marker::Download),
        "ec-update-phase: install" => Some(Marker::Install),
        "ec-update-phase: cancelled" => Some(Marker::Cancelled),
        _ => None,
    }
}

const C_IDLE: u8 = 0;
const C_DOWNLOADING: u8 = 1;
const C_CANCEL_REQUESTED: u8 = 2;
const C_INSTALLING: u8 = 3;

/// The client's side of the cancel contract: the running upgrade's phase, and
/// the one-way request to stop it. A cancel can be requested only while the
/// helper has said it is downloading; once it says `install` the state latches
/// and every later request is refused. The runner turns an accepted request
/// into the line `cancel` on the helper's stdin. One shared cell: the apply
/// thread and the runner write the phase, the [`Handle`] requests.
#[derive(Debug, Clone, Default)]
pub struct Control(Arc<AtomicU8>);

impl Control {
    fn reset(&self) {
        self.0.store(C_IDLE, Ordering::Release);
    }

    /// The helper announced the download phase.
    fn enter_download(&self) {
        let _ = self
            .0
            .compare_exchange(C_IDLE, C_DOWNLOADING, Ordering::AcqRel, Ordering::Acquire);
    }

    /// The helper announced the install phase. Final, even over a pending
    /// cancel request: the helper has passed its decision point.
    fn enter_install(&self) {
        self.0.store(C_INSTALLING, Ordering::Release);
    }

    /// Ask the helper to stop the download. `true` only if the request was
    /// accepted: the download phase is running and no cancel is pending.
    pub fn request_cancel(&self) -> bool {
        self.0
            .compare_exchange(
                C_DOWNLOADING,
                C_CANCEL_REQUESTED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
    }

    /// Whether an accepted cancel is waiting to be sent to the helper.
    pub fn cancel_requested(&self) -> bool {
        self.0.load(Ordering::Acquire) == C_CANCEL_REQUESTED
    }

    /// The phase the helper last announced; `None` before the first marker.
    pub fn phase(&self) -> Option<Phase> {
        match self.0.load(Ordering::Acquire) {
            C_DOWNLOADING | C_CANCEL_REQUESTED => Some(Phase::Downloading),
            C_INSTALLING => Some(Phase::Installing),
            _ => None,
        }
    }
}

/// The progress job the upgrade reports under.
pub const JOB_ID: &str = "eclipse-update";
const JOB_LABEL: &str = "EclipseOS update";
const PKEXEC: &str = "/usr/bin/pkexec";
/// The polkit helper. Its path is the `exec.path` annotation of
/// `org.eclipse.update.apply`; keep the two in step.
pub const HELPER: &str = "/usr/lib/eclipse/ec-update-apply";

/// One package with a pending update, as `pacman -Qu` names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingPkg {
    pub name: String,
    pub old: String,
    pub new: String,
}

/// The power action that follows a successful upgrade.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum After {
    Reboot,
    PowerOff,
}

/// Something that happened to an apply request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The upgrade is running.
    Started { then: After },
    /// The helper entered a phase. `Downloading` is the only time a cancel is
    /// accepted; `Installing` is final.
    Phase(Phase),
    /// The download was cancelled at the human's request: nothing was
    /// installed, no power action was requested.
    Cancelled,
    /// Refused before anything ran: no Eclipse update pending, a discovery that
    /// is not known yet, or an upgrade already in flight.
    Refused { reason: String },
    /// The upgrade exited 0 and the power action is being requested.
    Installed { then: After },
    /// The upgrade did not finish, or logind refused the power action after
    /// it did. In the first case no power action was requested.
    Failed { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Update {
    /// The current state. `total` counts every pending package, all of which
    /// the upgrade installs. `eclipse_pending` says whether an Eclipse package
    /// is among them, and `eclipse` lists those. The widget offers the item
    /// only when `eclipse_pending` is true.
    Pending {
        total: usize,
        eclipse_pending: bool,
        eclipse: Vec<PendingPkg>,
    },
    /// The check could not run or failed. Nothing may be offered.
    Unavailable,
    Event(Event),
}

/// Why a process could not be run to a result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunError {
    /// The program is not installed.
    Missing,
    TimedOut,
    Io(String),
}

/// A finished process: its exit code (`None` if a signal ended it) and stdout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Captured {
    pub code: Option<i32>,
    pub stdout: String,
}

/// Runs argv, never through a shell. Implemented for real by [`SystemRunner`]
/// and by a fake in the tests.
pub trait Runner: Send + Sync {
    /// The private database directory for one check, held until the returned
    /// guard drops. The default is a path nothing is written to, for fakes.
    fn check_db(&self) -> io::Result<(PathBuf, Option<File>)> {
        Ok((PathBuf::from("/nonexistent/updates-db"), None))
    }
    /// Runs to completion or `timeout`, collecting stdout.
    fn capture(&self, argv: &[String], timeout: Duration) -> Result<Captured, RunError>;
    /// Runs to completion or `timeout`, calling `line` for each stdout line as
    /// it arrives. On timeout the process group is killed and `TimedOut` is
    /// returned.
    fn stream(
        &self,
        argv: &[String],
        timeout: Duration,
        line: &mut dyn FnMut(&str),
    ) -> Result<Option<i32>, RunError>;
    /// [`Runner::stream`] with a live cancel channel: when `control` has an
    /// accepted cancel request, the runner sends the helper the line `cancel`
    /// and closes its stdin. The default runs without a channel.
    fn stream_controlled(
        &self,
        argv: &[String],
        timeout: Duration,
        _control: &Control,
        line: &mut dyn FnMut(&str),
    ) -> Result<Option<i32>, RunError> {
        self.stream(argv, timeout, line)
    }
}

/// Where progress reports go. The real one is the progress feed socket.
pub trait Feed: Send + Sync {
    fn send(&self, req: FeedRequest);
}

/// The power action, after a successful upgrade. The real one is logind.
pub trait Power: Send + Sync {
    fn perform(&self, then: After) -> Result<(), String>;
}

/// The seams a service runs with.
#[derive(Clone)]
pub struct Deps {
    pub runner: Arc<dyn Runner>,
    pub feed: Arc<dyn Feed>,
    pub power: Arc<dyn Power>,
}

/// The real process runner. Each child leads its own process group, so a
/// timeout kills everything it started, and stdin and stderr are discarded:
/// pacman's errors are not ours to log.
pub struct SystemRunner;

fn spawn_group(argv: &[String], stdin_pipe: bool) -> Result<Child, RunError> {
    let (program, args) = argv
        .split_first()
        .ok_or_else(|| RunError::Io("empty argv".into()))?;
    Command::new(program)
        .args(args)
        .stdin(if stdin_pipe { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => RunError::Missing,
            kind => RunError::Io(format!("{kind:?}")),
        })
}

fn kill_group(child: &Child) {
    if let Ok(pid) = libc::pid_t::try_from(child.id()) {
        // SAFETY: killpg is a plain syscall; a group that is already gone
        // gives ESRCH, which we ignore.
        unsafe {
            libc::killpg(pid, libc::SIGKILL);
        }
    }
}

impl Runner for SystemRunner {
    /// `$XDG_CACHE_HOME/eclipse/updates-db`, kept between checks so an
    /// unchanged database is not downloaded again. The lock keeps the bar and
    /// Settings out of each other's way.
    fn check_db(&self) -> io::Result<(PathBuf, Option<File>)> {
        let base = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        let dir = base.join("eclipse/updates-db");
        std::fs::create_dir_all(&dir)?;
        let lock = File::create(dir.join("check.lock"))?;
        // SAFETY: flock on a descriptor we own; released when it closes.
        if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // pacman's own lock, left behind by a check that was killed. Ours is
        // held, so nothing else is using it.
        let _ = std::fs::remove_file(dir.join("db.lck"));
        match std::os::unix::fs::symlink("/var/lib/pacman/local", dir.join("local")) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
        Ok((dir, Some(lock)))
    }

    fn capture(&self, argv: &[String], timeout: Duration) -> Result<Captured, RunError> {
        let mut child = spawn_group(argv, false)?;
        let Some(mut out) = child.stdout.take() else {
            kill_group(&child);
            let _ = child.wait();
            return Err(RunError::Io("no stdout pipe".into()));
        };
        // Read on its own thread so a chatty child cannot wedge the poll loop.
        let reader = thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = out.read_to_end(&mut bytes);
            String::from_utf8_lossy(&bytes).into_owned()
        });
        let deadline = Instant::now() + timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() >= deadline => {
                    kill_group(&child);
                    let _ = child.wait();
                    let _ = reader.join();
                    return Err(RunError::TimedOut);
                }
                Ok(None) => thread::sleep(POLL),
                Err(e) => {
                    kill_group(&child);
                    let _ = child.wait();
                    let _ = reader.join();
                    return Err(RunError::Io(format!("{:?}", e.kind())));
                }
            }
        };
        let stdout = reader.join().unwrap_or_default();
        Ok(Captured {
            code: status.code(),
            stdout,
        })
    }

    fn stream(
        &self,
        argv: &[String],
        timeout: Duration,
        line: &mut dyn FnMut(&str),
    ) -> Result<Option<i32>, RunError> {
        stream_child(argv, timeout, None, line)
    }

    fn stream_controlled(
        &self,
        argv: &[String],
        timeout: Duration,
        control: &Control,
        line: &mut dyn FnMut(&str),
    ) -> Result<Option<i32>, RunError> {
        stream_child(argv, timeout, Some(control), line)
    }
}

/// How often a controlled stream looks for a cancel request.
const CONTROL_POLL: Duration = Duration::from_millis(50);

/// Streams a child's stdout lines under a deadline. With a `control`, the
/// child's stdin is a pipe that stays open for the whole run (the helper reads
/// its end as a cancel), and an accepted cancel request is written once as
/// the line `cancel` and the pipe closed. Without one, stdin is /dev/null.
fn stream_child(
    argv: &[String],
    timeout: Duration,
    control: Option<&Control>,
    line: &mut dyn FnMut(&str),
) -> Result<Option<i32>, RunError> {
    {
        let mut child = spawn_group(argv, control.is_some())?;
        let mut cancel_pipe = child.stdin.take();
        let Some(out) = child.stdout.take() else {
            kill_group(&child);
            let _ = child.wait();
            return Err(RunError::Io("no stdout pipe".into()));
        };
        // Lines are read on their own thread so the deadline is enforced here,
        // on the thread that owns the child. The reader ends at EOF, or when
        // the kill closes the pipe; if it outlives us it is detached.
        let (tx, rx) = mpsc::channel::<Result<Vec<u8>, io::ErrorKind>>();
        thread::spawn(move || {
            let mut reader = BufReader::new(out);
            loop {
                let mut buf = Vec::new();
                match reader.read_until(b'\n', &mut buf) {
                    Ok(0) => break,
                    Ok(_) => {
                        if tx.send(Ok(buf)).is_err() {
                            break;
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) => {
                        let _ = tx.send(Err(e.kind()));
                        break;
                    }
                }
            }
        });
        let deadline = Instant::now() + timeout;
        let mut failed = None;
        while Instant::now() < deadline {
            // An accepted cancel is sent once: the line, then EOF. A write
            // error (the helper already ended) is nothing to act on.
            if control.is_some_and(Control::cancel_requested) {
                if let Some(mut pipe) = cancel_pipe.take() {
                    let _ = pipe.write_all(b"cancel\n");
                }
            }
            let wait = deadline
                .saturating_duration_since(Instant::now())
                .min(CONTROL_POLL);
            match rx.recv_timeout(wait) {
                Ok(Ok(buf)) => line(String::from_utf8_lossy(&buf).trim_end_matches(['\n', '\r'])),
                Ok(Err(kind)) => {
                    failed = Some(kind);
                    break;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        loop {
            if let Some(kind) = failed {
                kill_group(&child);
                let _ = child.wait();
                return Err(RunError::Io(format!("{kind:?}")));
            }
            match child.try_wait() {
                Ok(Some(status)) => return Ok(status.code()),
                Ok(None) if Instant::now() >= deadline => {
                    kill_group(&child);
                    let _ = child.wait();
                    return Err(RunError::TimedOut);
                }
                Ok(None) => thread::sleep(POLL),
                Err(e) => {
                    kill_group(&child);
                    let _ = child.wait();
                    return Err(RunError::Io(format!("{:?}", e.kind())));
                }
            }
        }
    }
}

/// The progress feed over its unix socket. Best effort: a missing or busy
/// feed never stops an upgrade.
pub struct SocketFeed {
    path: Option<PathBuf>,
}

impl SocketFeed {
    pub fn session() -> Self {
        Self { path: socket_path() }
    }
}

impl Feed for SocketFeed {
    fn send(&self, req: FeedRequest) {
        let Some(path) = &self.path else { return };
        let Ok(line) = req.encode() else { return };
        let Ok(mut stream) = UnixStream::connect(path) else {
            return;
        };
        let _ = stream.set_read_timeout(Some(FEED_TIMEOUT));
        let _ = stream.set_write_timeout(Some(FEED_TIMEOUT));
        if stream.write_all(format!("{line}\n").as_bytes()).is_ok() {
            // The reply is not needed; reading it keeps the server's write
            // from ever seeing a closed peer mid-request.
            let mut reply = [0u8; 256];
            let _ = stream.read(&mut reply);
        }
    }
}

/// Power through logind. Called only after a successful upgrade. Not
/// interactive: a polkit challenge fails here rather than prompting the human
/// at a moment they are not looking at the bar.
pub struct LogindPower;

impl Power for LogindPower {
    fn perform(&self, then: After) -> Result<(), String> {
        let action = match then {
            After::Reboot => Action::Reboot,
            After::PowerOff => Action::PowerOff,
        };
        let session = Session::connect().map_err(|e| e.to_string())?;
        session.perform(action, false).map_err(|e| e.to_string())
    }
}

/// A package name a pending list may carry: `[a-z0-9@._+-]+`, no leading `-`.
/// Lines naming anything else are dropped from the list.
pub fn valid_pkg_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'@' | b'.' | b'_' | b'+' | b'-'))
}

/// Parses `pacman -Qu` output: `name old -> new`, one per line. Lines that
/// do not have that shape, names that fail [`valid_pkg_name`], and packages
/// pacman holds back (`[ignored]`) are dropped.
pub fn parse_pending(text: &str) -> Vec<PendingPkg> {
    text.lines()
        .filter_map(|line| {
            let mut it = line.split_whitespace();
            let (name, old, arrow, new) = (it.next()?, it.next()?, it.next()?, it.next()?);
            if arrow != "->" || it.next().is_some() || !valid_pkg_name(name) {
                return None;
            }
            // A leading `-` would read as an option to `vercmp`.
            if old.starts_with('-') || new.starts_with('-') {
                return None;
            }
            Some(PendingPkg {
                name: name.to_owned(),
                old: old.to_owned(),
                new: new.to_owned(),
            })
        })
        .collect()
}

/// Whether a package is an Eclipse package: `eclipseos` itself, anything
/// `eclipseos-*` (every package the repo builds, see `packaging/pkg/eclipseos`),
/// or anything `ec-*`.
pub fn is_eclipse(name: &str) -> bool {
    name == "eclipseos" || name.starts_with("eclipseos-") || name.starts_with("ec-")
}

/// Builds the state from the pending list.
pub fn classify(pending: Vec<PendingPkg>) -> Update {
    let total = pending.len();
    let eclipse: Vec<PendingPkg> = pending.into_iter().filter(|p| is_eclipse(&p.name)).collect();
    Update::Pending {
        total,
        eclipse_pending: !eclipse.is_empty(),
        eclipse,
    }
}

/// The one verb this client sends the helper: the full upgrade in a download
/// phase and an install phase, cancellable only in the first. The helper's
/// other verb, `all`, is the same upgrade in one uncancellable step; this
/// client no longer uses it.
pub const HELPER_VERB: &str = "staged";

/// The helper argv for the full upgrade. Refused unless an Eclipse update is
/// pending, so no apply can run for a state the widget was never allowed to
/// offer.
pub fn plan(pending: bool) -> Result<Vec<String>, String> {
    if !pending {
        return Err("no Eclipse update is pending".into());
    }
    Ok(vec![PKEXEC.to_owned(), HELPER.to_owned(), HELPER_VERB.to_owned()])
}

/// Reads a pacman transaction line, `(3/12) upgrading foo`, as a fraction.
/// Only the transaction verbs count; the check and load phases restart
/// their own numbering and would make the bar jump back.
pub fn upgrade_fraction(line: &str) -> Option<f32> {
    let rest = line.strip_prefix('(')?;
    let (done, rest) = rest.split_once('/')?;
    let (total, rest) = rest.split_once(')')?;
    let verb = rest.split_whitespace().next()?;
    if !matches!(verb, "upgrading" | "installing" | "reinstalling" | "removing") {
        return None;
    }
    let done: u32 = done.parse().ok()?;
    let total: u32 = total.parse().ok()?;
    (total > 0 && (1..=total).contains(&done)).then(|| done as f32 / total as f32)
}

/// Share of the job's bar given to the download phase, when pacman has said
/// how much it will download. The transaction fills the rest.
const DOWNLOAD_WEIGHT: f32 = 0.5;

/// Parses a byte size as pacman prints it: `214.35 MiB`, `120 KiB`, `80 B`.
fn parse_size(num: &str, unit: &str) -> Option<u64> {
    let n: f64 = num.parse().ok()?;
    let mult = match unit {
        "B" => 1.0,
        "KiB" => 1024.0,
        "MiB" => 1024.0 * 1024.0,
        "GiB" => 1024.0 * 1024.0 * 1024.0,
        "TiB" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    (n.is_finite() && n >= 0.0).then_some((n * mult) as u64)
}

/// `Total Download Size:   214.35 MiB`, in bytes.
pub fn parse_total_download(line: &str) -> Option<u64> {
    let rest = line.trim().strip_prefix("Total Download Size:")?;
    let mut it = rest.split_whitespace();
    let (num, unit) = (it.next()?, it.next()?);
    if it.next().is_some() {
        return None;
    }
    parse_size(num, unit)
}

/// One finished or in-flight download line of pacman's progress display:
/// ` glibc-2.40-1-x86_64   9.1 MiB  15.2 MiB/s 00:01 [#####------]  45%`.
/// `size` is the file's size, `percent` how much of it has arrived.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadLine {
    pub size: u64,
    pub percent: u8,
}

/// Reads a download progress line. pacman redraws a bar with `\r`, so only
/// the text after the last one is the current state.
pub fn parse_download_line(line: &str) -> Option<DownloadLine> {
    let line = line.rsplit('\r').next().unwrap_or(line);
    // From the right: percent, bar, time, rate unit, rate, size unit, size, name.
    let mut t = line.split_whitespace().rev();
    let percent: u8 = t.next()?.strip_suffix('%')?.parse().ok().filter(|p| *p <= 100)?;
    let bar = t.next()?;
    if !(bar.starts_with('[') && bar.ends_with(']')) {
        return None;
    }
    if !t.next()?.contains(':') {
        return None;
    }
    if !t.next()?.ends_with("/s") {
        return None;
    }
    t.next()?.parse::<f64>().ok()?;
    let unit = t.next()?;
    let num = t.next()?;
    t.next()?; // the file name
    Some(DownloadLine {
        size: parse_size(num, unit)?,
        percent,
    })
}

/// Accumulates pacman's download lines into bytes done against the announced
/// total. Without a `Total Download Size` line it has no fraction to give.
#[derive(Debug, Default)]
pub struct DownloadTracker {
    total: Option<u64>,
    completed: u64,
    current: u64,
}

impl DownloadTracker {
    /// Feeds one output line. `true` when it was a download line or the total.
    pub fn feed(&mut self, line: &str) -> bool {
        if let Some(total) = parse_total_download(line) {
            // A zero total (the install phase's "nothing to download") must not
            // erase the download phase's: the bar would jump back.
            if total > 0 {
                self.total = Some(total);
            }
            return true;
        }
        let Some(d) = parse_download_line(line) else {
            return false;
        };
        if d.percent == 100 {
            self.completed = self.completed.saturating_add(d.size);
            self.current = 0;
        } else {
            self.current = d.size / 100 * u64::from(d.percent);
        }
        true
    }

    pub fn has_total(&self) -> bool {
        self.total.is_some()
    }

    /// Fraction of the announced download that has arrived.
    pub fn fraction(&self) -> Option<f32> {
        let total = self.total?;
        let done = self.completed.saturating_add(self.current);
        Some((done as f64 / total as f64).min(1.0) as f32)
    }
}

/// Syncs the private database and lists what is pending. `None` when either
/// step fails: a host that cannot say what is pending is not offered an update.
pub fn check(runner: &dyn Runner) -> Option<Vec<PendingPkg>> {
    let (db, _lock) = runner.check_db().ok()?;
    let db = db.to_str()?;
    let sync = [
        "unshare",
        "--map-root-user",
        "--",
        "pacman",
        "-Sy",
        // pacman's download user does not exist inside the namespace.
        "--disable-sandbox",
        "--dbpath",
        db,
        "--logfile",
        "/dev/null",
    ]
    .map(str::to_owned);
    if runner.capture(&sync, CHECK_TIMEOUT).ok()?.code != Some(0) {
        return None;
    }
    let query = ["pacman", "-Qu", "--dbpath", db].map(str::to_owned);
    let got = runner.capture(&query, CHECK_TIMEOUT).ok()?;
    match got.code {
        Some(0) => Some(parse_pending(&got.stdout)),
        // pacman exits 1 with no output when nothing is pending.
        Some(1) if got.stdout.trim().is_empty() => Some(Vec::new()),
        _ => None,
    }
}

pub fn discover(runner: &dyn Runner) -> Update {
    check(runner).map_or(Update::Unavailable, classify)
}

/// Single-flight: at most one upgrade at a time. The ticket is released when
/// dropped, including when its worker thread panics or never starts.
#[derive(Debug, Default, Clone)]
pub struct Flight(Arc<AtomicBool>);

#[derive(Debug)]
pub struct Ticket(Arc<AtomicBool>);

impl Flight {
    pub fn try_begin(&self) -> Option<Ticket> {
        self.0
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Ticket(Arc::clone(&self.0)))
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn emit(out: &Sender<Update>, event: Event) {
    let _ = out.send(Update::Event(event));
}

/// Runs the upgrade, then, only on exit status 0, the power action. Every
/// other outcome, a timeout included, ends with `Failed` and no power request.
pub fn run_apply(deps: &Deps, argv: &[String], then: After, out: &Sender<Update>, timeout: Duration) {
    run_apply_tracked(
        deps,
        argv,
        then,
        out,
        timeout,
        &Progress::default(),
        &Control::default(),
    );
}

/// [`run_apply`], also publishing each fraction it reports to the feed on
/// `progress`: the same numbers, computed once. `control` carries the phase
/// the helper announces and takes the cancel request (see [`Control`]).
pub fn run_apply_tracked(
    deps: &Deps,
    argv: &[String],
    then: After,
    out: &Sender<Update>,
    timeout: Duration,
    progress: &Progress,
    control: &Control,
) {
    progress.set(None);
    control.reset();
    emit(out, Event::Started { then });
    deps.feed.send(FeedRequest::Start {
        id: JOB_ID.to_owned(),
        label: JOB_LABEL.to_owned(),
        total: None,
    });
    let mut last = None;
    let mut download = DownloadTracker::default();
    let mut said_cancelled = false;
    let result = deps
        .runner
        .stream_controlled(argv, timeout, control, &mut |line| {
            if let Some(marker) = parse_phase_marker(line) {
                match marker {
                    Marker::Download => {
                        control.enter_download();
                        emit(out, Event::Phase(Phase::Downloading));
                    }
                    Marker::Install => {
                        control.enter_install();
                        emit(out, Event::Phase(Phase::Installing));
                    }
                    Marker::Cancelled => said_cancelled = true,
                }
                return;
            }
            // With a known download size the bar is download then transaction;
            // without one it is the transaction alone, as before.
            let fraction = if download.feed(line) {
                download.fraction().map(|d| d * DOWNLOAD_WEIGHT)
            } else {
                upgrade_fraction(line).map(|t| {
                    if download.has_total() {
                        DOWNLOAD_WEIGHT + (1.0 - DOWNLOAD_WEIGHT) * t
                    } else {
                        t
                    }
                })
            };
            if let Some(fraction) = fraction {
                if last != Some(fraction) {
                    last = Some(fraction);
                    progress.set(Some(fraction));
                    deps.feed.send(FeedRequest::Fraction {
                        id: JOB_ID.to_owned(),
                        fraction,
                        eta: None,
                    });
                }
            }
        });
    // Only a clean exit is a finished run; anything else must not teach the
    // progress history what an upgrade "normally" takes.
    let id = JOB_ID.to_owned();
    // A cancel is real only when the helper both said so and used its own
    // status, and had not begun installing. Anything else is a failure.
    let cancelled =
        said_cancelled && matches!(result, Ok(Some(3))) && control.phase() != Some(Phase::Installing);
    deps.feed.send(if matches!(result, Ok(Some(0))) {
        FeedRequest::Done { id }
    } else {
        FeedRequest::Abort { id }
    });
    match result {
        _ if cancelled => emit(out, Event::Cancelled),
        // A run that reported a cancel never powers, whatever else it says.
        Ok(Some(0)) if !said_cancelled => {
            emit(out, Event::Installed { then });
            if let Err(reason) = deps.power.perform(then) {
                emit(
                    out,
                    Event::Failed {
                        reason: format!("updated, but the power action was refused: {reason}"),
                    },
                );
            }
        }
        Ok(Some(code)) => emit(
            out,
            Event::Failed {
                reason: format!("the upgrade exited with status {code}"),
            },
        ),
        Ok(None) => emit(
            out,
            Event::Failed {
                reason: "the upgrade was killed by a signal".into(),
            },
        ),
        Err(RunError::Missing) => emit(
            out,
            Event::Failed {
                reason: "pkexec is not installed".into(),
            },
        ),
        Err(RunError::TimedOut) => emit(
            out,
            Event::Failed {
                reason: "the upgrade timed out".into(),
            },
        ),
        Err(RunError::Io(kind)) => emit(
            out,
            Event::Failed {
                reason: format!("the upgrade could not run ({kind})"),
            },
        ),
    }
}

enum Msg {
    Refresh,
    Apply { then: After },
    Reminders(Option<Duration>),
}

/// The GUI's end of the update service.
pub struct Handle {
    updates: Receiver<Update>,
    commands: Sender<Msg>,
    progress: Progress,
    control: Control,
}

impl Handle {
    /// The next update or event, if one is waiting. Never blocks.
    pub fn try_recv(&self) -> Option<Update> {
        self.updates.try_recv().ok()
    }

    /// Rediscover pending updates now. The result arrives as an
    /// [`Update::Pending`] or [`Update::Unavailable`], sent only when it differs
    /// from the last one.
    pub fn refresh(&self) {
        let _ = self.commands.send(Msg::Refresh);
    }

    /// Announce pending updates, reminding about ordinary ones at most once per
    /// `every`; `None` is off, and the start. Only one process should ask.
    pub fn set_reminders(&self, every: Option<Duration>) {
        let _ = self.commands.send(Msg::Reminders(every));
    }

    /// How far the running upgrade is; `None` while unknown or idle.
    pub fn progress(&self) -> Option<f32> {
        self.progress.get()
    }

    /// Ask the running upgrade to stop. Accepted only while the helper is
    /// downloading (nothing installed yet); returns whether it was. Never
    /// blocks and never signals a process: the request reaches the root helper
    /// as a line on its stdin. The outcome arrives as [`Event::Cancelled`]; a
    /// request that loses the race with the install phase is simply overtaken
    /// by [`Event::Phase`]`(Installing)` and the upgrade completes.
    pub fn cancel(&self) -> bool {
        self.control.request_cancel()
    }

    /// The phase of the running upgrade; `None` before the helper announces
    /// one, and when idle. The Overview offers Cancel only on `Downloading`.
    pub fn phase(&self) -> Option<Phase> {
        self.control.phase()
    }

    /// Start the full upgrade, then `then` on success. Refusals and outcomes
    /// come back as [`Update::Event`]; this never blocks.
    pub fn apply(&self, then: After) {
        let _ = self.commands.send(Msg::Apply { then });
    }
}

/// Starts the service with the real runner, feed and logind.
pub fn spawn() -> Handle {
    spawn_with(
        Deps {
            runner: Arc::new(SystemRunner),
            feed: Arc::new(SocketFeed::session()),
            power: Arc::new(LogindPower),
        },
        CHECK_INTERVAL,
    )
}

/// Starts the service with injected seams and a rediscovery interval.
pub fn spawn_with(deps: Deps, interval: Duration) -> Handle {
    let (updates_tx, updates_rx) = mpsc::channel();
    let (commands_tx, commands_rx) = mpsc::channel();
    let progress = Progress::default();
    let shared = progress.clone();
    let control = Control::default();
    let shared_control = control.clone();
    let spawned = thread::Builder::new()
        .name("eclipse-updates".into())
        .spawn(move || serve(commands_rx, updates_tx, deps, interval, shared, shared_control));
    if let Err(e) = spawned {
        eprintln!("eclipse-updates: service not started: {e}");
    }
    Handle {
        updates: updates_rx,
        commands: commands_tx,
        progress,
        control,
    }
}

struct Service {
    deps: Deps,
    out: Sender<Update>,
    flight: Flight,
    /// The last discovery result. Apply reads its `eclipse_pending`, so an
    /// apply always acts on what the widget last showed.
    current: Option<Update>,
    /// The full list behind `current`, Arch packages included.
    pending: Vec<PendingPkg>,
    announcer: Announcer,
    progress: Progress,
    control: Control,
}

fn serve(
    commands: Receiver<Msg>,
    out: Sender<Update>,
    deps: Deps,
    interval: Duration,
    progress: Progress,
    control: Control,
) {
    let mut service = Service {
        deps,
        out,
        flight: Flight::default(),
        current: None,
        pending: Vec::new(),
        announcer: Announcer::default(),
        progress,
        control,
    };
    service.refresh();
    loop {
        match commands.recv_timeout(interval) {
            Ok(Msg::Refresh) | Err(RecvTimeoutError::Timeout) => service.refresh(),
            Ok(Msg::Apply { then }) => service.apply(then),
            Ok(Msg::Reminders(every)) => service.remind_every(every),
            // The handle is gone: nobody is listening.
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

impl Service {
    fn refresh(&mut self) {
        let found = check(self.deps.runner.as_ref());
        self.pending = found.clone().unwrap_or_default();
        let next = found.map_or(Update::Unavailable, classify);
        if self.current.as_ref() != Some(&next) {
            let _ = self.out.send(next.clone());
        }
        self.current = Some(next);
        self.announcer.consider(self.deps.runner.as_ref(), &self.pending);
    }

    fn remind_every(&mut self, every: Option<Duration>) {
        if self.announcer.set_every(every) {
            self.announcer.consider(self.deps.runner.as_ref(), &self.pending);
        }
    }

    fn apply(&self, then: After) {
        let waiting = matches!(&self.current, Some(Update::Pending { total: 1.., .. }));
        let argv = match plan(waiting) {
            Ok(argv) => argv,
            Err(reason) => return emit(&self.out, Event::Refused { reason }),
        };
        let Some(ticket) = self.flight.try_begin() else {
            return emit(
                &self.out,
                Event::Refused {
                    reason: "an update is already running".into(),
                },
            );
        };
        let deps = self.deps.clone();
        let out = self.out.clone();
        let progress = self.progress.clone();
        let control = self.control.clone();
        let spawned = thread::Builder::new()
            .name("eclipse-update-apply".into())
            .spawn(move || {
                let _ticket = ticket;
                run_apply_tracked(&deps, &argv, then, &out, APPLY_TIMEOUT, &progress, &control);
            });
        if let Err(e) = spawned {
            eprintln!("eclipse-updates: apply not started: {e}");
            // The closure, and with it the ticket, was dropped by the failed
            // spawn, so the flight is free again.
            emit(
                &self.out,
                Event::Failed {
                    reason: "the upgrade could not start".into(),
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    type CancelScript = (Vec<String>, Result<Option<i32>, RunError>);
    type ControlHook = Box<dyn Fn(&Control) + Send + Sync>;
    type CaptureFn = Box<dyn Fn(&[String]) -> Result<Captured, RunError> + Send + Sync>;

    /// Fake runner: `capture` answers from a closure, `stream` replays fixed
    /// lines and returns a fixed result. Every argv is recorded.
    struct FakeRunner {
        capture: CaptureFn,
        lines: Vec<String>,
        stream_result: Result<Option<i32>, RunError>,
        stream_delay: Duration,
        calls: Mutex<Vec<Vec<String>>>,
        /// `stream_controlled` waits for a cancel request after the lines
        /// (up to 3 s); on one it replays these lines and returns the result.
        on_cancel: Option<CancelScript>,
        /// Called after the lines, with the control, in `stream_controlled`.
        after_lines: Option<ControlHook>,
    }

    impl FakeRunner {
        fn new(capture: CaptureFn) -> Self {
            Self {
                capture,
                lines: Vec::new(),
                stream_result: Ok(Some(0)),
                stream_delay: Duration::ZERO,
                calls: Mutex::new(Vec::new()),
                on_cancel: None,
                after_lines: None,
            }
        }

        fn cancellable(mut self, lines: &[&str], result: Result<Option<i32>, RunError>) -> Self {
            self.on_cancel = Some((lines.iter().map(|s| (*s).to_owned()).collect(), result));
            self
        }

        fn streaming(mut self, lines: &[&str], result: Result<Option<i32>, RunError>) -> Self {
            self.lines = lines.iter().map(|s| (*s).to_owned()).collect();
            self.stream_result = result;
            self
        }

        fn delayed(mut self, d: Duration) -> Self {
            self.stream_delay = d;
            self
        }

        fn calls(&self) -> Vec<Vec<String>> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl Runner for FakeRunner {
        fn capture(&self, argv: &[String], _timeout: Duration) -> Result<Captured, RunError> {
            self.calls.lock().unwrap().push(argv.to_vec());
            (self.capture)(argv)
        }

        fn stream(
            &self,
            argv: &[String],
            timeout: Duration,
            line: &mut dyn FnMut(&str),
        ) -> Result<Option<i32>, RunError> {
            self.calls.lock().unwrap().push(argv.to_vec());
            // Like the real runner: a process that outlives the timeout is
            // killed at it and reported as timed out.
            if self.stream_delay > timeout {
                thread::sleep(timeout);
                return Err(RunError::TimedOut);
            }
            if !self.stream_delay.is_zero() {
                thread::sleep(self.stream_delay);
            }
            for l in &self.lines {
                line(l);
            }
            self.stream_result.clone()
        }

        fn stream_controlled(
            &self,
            argv: &[String],
            timeout: Duration,
            control: &Control,
            line: &mut dyn FnMut(&str),
        ) -> Result<Option<i32>, RunError> {
            if let Some((after, result)) = &self.on_cancel {
                self.calls.lock().unwrap().push(argv.to_vec());
                for l in &self.lines {
                    line(l);
                }
                let deadline = Instant::now() + timeout.min(Duration::from_secs(3));
                while !control.cancel_requested() {
                    if Instant::now() >= deadline {
                        return Err(RunError::TimedOut);
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                for l in after {
                    line(l);
                }
                return result.clone();
            }
            let r = self.stream(argv, timeout, line);
            if let Some(hook) = &self.after_lines {
                hook(control);
            }
            r
        }
    }

    #[derive(Default)]
    struct RecordFeed(Mutex<Vec<FeedRequest>>);

    impl Feed for RecordFeed {
        fn send(&self, req: FeedRequest) {
            self.0.lock().unwrap().push(req);
        }
    }

    struct FakePower {
        reply: Result<(), String>,
        calls: Mutex<Vec<After>>,
    }

    impl FakePower {
        fn ok() -> Self {
            Self {
                reply: Ok(()),
                calls: Mutex::new(Vec::new()),
            }
        }
        fn refusing() -> Self {
            Self {
                reply: Err("interactive authentication required".into()),
                calls: Mutex::new(Vec::new()),
            }
        }
        fn calls(&self) -> Vec<After> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl Power for FakePower {
        fn perform(&self, then: After) -> Result<(), String> {
            self.calls.lock().unwrap().push(then);
            self.reply.clone()
        }
    }

    fn pkg(name: &str) -> PendingPkg {
        PendingPkg {
            name: name.into(),
            old: "1-1".into(),
            new: "2-1".into(),
        }
    }

    fn argv(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|s| (*s).to_owned()).collect()
    }

    fn captured(code: Option<i32>, stdout: &str) -> Result<Captured, RunError> {
        Ok(Captured {
            code,
            stdout: stdout.into(),
        })
    }

    const CHECK_OUT: &str = "eclipseos-abyss 0.1.1-1 -> 0.1.1-2\nglibc 2.40-1 -> 2.41-1\n";

    /// Answers a check: the sync succeeds and the query shows `list`.
    fn listing(list: &'static str) -> FakeRunner {
        FakeRunner::new(Box::new(move |argv: &[String]| match argv[0].as_str() {
            "unshare" => captured(Some(0), ""),
            "pacman" => captured(Some(i32::from(list.is_empty())), list),
            _ => Err(RunError::Missing),
        }))
    }

    /// Two pending, one Eclipse.
    fn eclipse_runner() -> FakeRunner {
        listing(CHECK_OUT)
    }

    fn deps(runner: FakeRunner, feed: Arc<RecordFeed>, power: Arc<FakePower>) -> (Deps, Arc<FakeRunner>) {
        let runner = Arc::new(runner);
        let d = Deps {
            runner: runner.clone(),
            feed,
            power,
        };
        (d, runner)
    }

    /// Waits for the handle to deliver an update matching `want`.
    fn wait_for(handle: &Handle, want: impl Fn(&Update) -> bool) -> Update {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(u) = handle.try_recv() {
                if want(&u) {
                    return u;
                }
            }
            assert!(Instant::now() < deadline, "timed out waiting for an update");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn pending_lines_parse_and_bad_or_held_ones_drop() {
        let text = "eclipseos-abyss 0.1.1-1 -> 0.1.1-2\n\
                    linux 6.1-1 -> 6.2-1 [ignored]\n\
                    Evil;rm 1 -> 2\n\
                    -rf 1 -> 2\n\
                    not an update line\n\
                    \n\
                    ec-ctl 1 -> 2\n";
        let got: Vec<String> = parse_pending(text).into_iter().map(|p| p.name).collect();
        assert_eq!(got, ["eclipseos-abyss", "ec-ctl"]);
        let first = &parse_pending(text)[0];
        assert_eq!((first.old.as_str(), first.new.as_str()), ("0.1.1-1", "0.1.1-2"));
    }

    #[test]
    fn eclipse_matcher_covers_the_repo_names() {
        for name in [
            "eclipseos",
            "eclipseos-abyss",
            "eclipseos-hyperion",
            "ec-ctl",
            "ec-claude-agent",
        ] {
            assert!(is_eclipse(name), "{name}");
        }
        for name in [
            "eclipseosx",
            "linux",
            "glibc",
            "ec2-api-tools",
            "xec-foo",
            "eclipse",
        ] {
            assert!(!is_eclipse(name), "{name}");
        }
    }

    #[test]
    fn classify_counts_every_pending_package_and_flags_eclipse() {
        let pending = vec![
            pkg("eclipseos-abyss"),
            pkg("glibc"),
            pkg("linux"),
            pkg("eclipseos-hyperion"),
            pkg("readline"),
        ];
        let Update::Pending {
            total,
            eclipse_pending,
            eclipse,
        } = classify(pending)
        else {
            panic!("expected Pending");
        };
        assert_eq!(total, 5);
        assert!(eclipse_pending);
        let names: Vec<_> = eclipse.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["eclipseos-abyss", "eclipseos-hyperion"]);

        assert_eq!(
            classify(vec![pkg("glibc")]),
            Update::Pending {
                total: 1,
                eclipse_pending: false,
                eclipse: vec![],
            }
        );
    }

    #[test]
    fn plan_is_always_the_full_upgrade() {
        assert_eq!(plan(true).unwrap(), argv(&[PKEXEC, HELPER, "staged"]));
        // One fixed verb, no pass-through: exactly pkexec, the helper, the verb.
        assert_eq!(plan(true).unwrap().len(), 3);
    }

    #[test]
    fn plan_refuses_without_an_eclipse_update() {
        assert!(plan(false).is_err());
    }

    #[test]
    fn progress_reads_transaction_lines_only() {
        assert_eq!(upgrade_fraction("(2/5) upgrading eclipseos-abyss"), Some(0.4));
        assert_eq!(upgrade_fraction("(4/4) installing glibc"), Some(1.0));
        assert_eq!(upgrade_fraction("(1/3) checking keys in keyring"), None);
        assert_eq!(upgrade_fraction("(1/3) loading package files"), None);
        assert_eq!(upgrade_fraction("(0/3) upgrading x"), None);
        assert_eq!(upgrade_fraction("(4/3) upgrading x"), None);
        assert_eq!(upgrade_fraction("upgrading x"), None);
        assert_eq!(upgrade_fraction(":: Synchronizing package databases"), None);
    }

    #[test]
    fn total_download_size_line_parses() {
        assert_eq!(
            parse_total_download("Total Download Size:   214.35 MiB"),
            Some((214.35 * 1024.0 * 1024.0) as u64)
        );
        assert_eq!(parse_total_download("Total Download Size:    0.00 MiB"), Some(0));
        assert_eq!(parse_total_download("Total Download Size:  12 KiB"), Some(12288));
        assert_eq!(parse_total_download("Total Installed Size:  900.00 MiB"), None);
        assert_eq!(parse_total_download("Total Download Size:   12 parsecs"), None);
        assert_eq!(parse_total_download("Total Download Size:   1 MiB extra"), None);
    }

    #[test]
    fn download_lines_parse_from_real_pacman_output() {
        let l =
            " glibc-2.40+r16+gaa533d58b1-1-x86_64   9.1 MiB  15.2 MiB/s 00:01 [######################]  45%";
        let d = parse_download_line(l).expect("parses");
        assert_eq!(d.percent, 45);
        assert_eq!(d.size, (9.1 * 1024.0 * 1024.0) as u64);
        let l = " core.db                          120.5 KiB  1203 KiB/s 00:00 [######################] 100%";
        assert_eq!(
            parse_download_line(l),
            Some(DownloadLine {
                size: (120.5 * 1024.0) as u64,
                percent: 100
            })
        );
        // A redrawn bar arrives as one line of carriage-return updates.
        let l = " foo-1-x86_64  2.0 MiB  1.0 MiB/s 00:02 [###---]  10%\r foo-1-x86_64  2.0 MiB  1.0 MiB/s 00:01 [######] 100%";
        assert_eq!(parse_download_line(l).unwrap().percent, 100);
    }

    #[test]
    fn non_download_lines_are_not_download_lines() {
        for l in [
            "",
            ":: Retrieving packages...",
            "(2/5) upgrading eclipseos-abyss",
            "Total Download Size:   214.35 MiB",
            " name 1 MiB 1 MiB/s 00:01 ###  50%",
            " name 1 MiB 1 MiB/s 00:01 [##]  101%",
            " name 1 MiB 1 MiB 00:01 [##]  50%",
            " name 1 parsec 1 MiB/s 00:01 [##]  50%",
            "[##]  50%",
            "50%",
        ] {
            assert_eq!(parse_download_line(l), None, "{l:?}");
        }
    }

    #[test]
    fn download_tracker_sums_files_against_the_announced_total() {
        let mut d = DownloadTracker::default();
        assert!(!d.feed(":: Retrieving packages..."));
        assert_eq!(d.fraction(), None, "no total, no fraction");
        assert!(d.feed("Total Download Size:   10.00 MiB"));
        assert_eq!(d.fraction(), Some(0.0));
        assert!(d.feed(" a-1-x86_64   4.0 MiB  1.0 MiB/s 00:04 [######] 100%"));
        assert_eq!(d.fraction(), Some(0.4));
        assert!(d.feed(" b-1-x86_64   6.0 MiB  1.0 MiB/s 00:03 [###---]  50%"));
        assert!((d.fraction().unwrap() - 0.7).abs() < 0.01);
        assert!(d.feed(" b-1-x86_64   6.0 MiB  1.0 MiB/s 00:00 [######] 100%"));
        assert_eq!(d.fraction(), Some(1.0));
        assert!(d.has_total());
    }

    #[test]
    fn upgrade_bar_is_download_then_transaction_when_a_total_is_known() {
        let feed = Arc::new(RecordFeed::default());
        let runner = FakeRunner::new(Box::new(|_| captured(Some(0), ""))).streaming(
            &[
                "Total Download Size:   10.00 MiB",
                " a-1-x86_64   10.0 MiB  1.0 MiB/s 00:04 [######] 100%",
                "(1/2) upgrading a",
                "(2/2) upgrading b",
            ],
            Ok(Some(0)),
        );
        let power = Arc::new(FakePower::ok());
        let (d, _) = deps(runner, feed.clone(), power);
        let (tx, _rx) = mpsc::channel();
        run_apply(&d, &argv(&["x"]), After::Reboot, &tx, Duration::from_secs(5));
        let fractions: Vec<f32> = feed
            .0
            .lock()
            .unwrap()
            .iter()
            .filter_map(|r| match r {
                FeedRequest::Fraction { fraction, .. } => Some(*fraction),
                _ => None,
            })
            .collect();
        assert_eq!(fractions, vec![0.0, 0.5, 0.75, 1.0]);
    }

    #[test]
    fn progress_cell_clamps_and_reads_unknown() {
        let p = Progress::default();
        assert_eq!(p.get(), None);
        p.set(Some(0.4));
        assert_eq!(p.get(), Some(0.4));
        p.set(Some(1.7));
        assert_eq!(p.get(), Some(1.0));
        p.set(Some(-2.0));
        assert_eq!(p.get(), Some(0.0));
        p.set(Some(f32::NAN));
        assert_eq!(p.get(), None);
        p.set(Some(0.5));
        p.set(None);
        assert_eq!(p.get(), None);
    }

    #[test]
    fn a_tracked_apply_publishes_the_same_fractions_the_feed_gets() {
        let runner = FakeRunner::new(Box::new(|_| Err(RunError::Missing))).streaming(
            &[
                "Total Download Size:   10.00 MiB",
                " a-1-x86_64   10.0 MiB  1.0 MiB/s 00:04 [######] 100%",
                "(1/2) upgrading a",
            ],
            Ok(Some(1)),
        );
        let (d, _) = deps(runner, Arc::new(RecordFeed::default()), Arc::new(FakePower::ok()));
        let (tx, _rx) = mpsc::channel();
        let p = Progress::default();
        p.set(Some(0.9));
        run_apply_tracked(
            &d,
            &argv(&["x"]),
            After::Reboot,
            &tx,
            Duration::from_secs(5),
            &p,
            &Control::default(),
        );
        // Reset at the start, then the last fraction reported: download done
        // (0.5) then the first of two transaction steps (0.75).
        assert_eq!(p.get(), Some(0.75));
    }

    const DL: &str = "ec-update-phase: download";
    const INST: &str = "ec-update-phase: install";
    const CANCELLED: &str = "ec-update-phase: cancelled";

    #[test]
    fn phase_markers_parse_strictly() {
        assert_eq!(parse_phase_marker(DL), Some(Marker::Download));
        assert_eq!(parse_phase_marker(INST), Some(Marker::Install));
        assert_eq!(parse_phase_marker(CANCELLED), Some(Marker::Cancelled));
        assert_eq!(
            parse_phase_marker("ec-update-phase: install\r"),
            Some(Marker::Install)
        );
        for bad in [
            "",
            "ec-update-phase:install",
            "ec-update-phase: install now",
            " ec-update-phase: install",
            "EC-UPDATE-PHASE: install",
            "ec-update-phase: ",
            "(1/2) installing ec-update-phase: install",
            "installing ec-update-phase: download",
        ] {
            assert_eq!(parse_phase_marker(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn control_accepts_a_cancel_only_while_downloading() {
        let c = Control::default();
        assert_eq!(c.phase(), None);
        assert!(!c.request_cancel(), "before the helper says anything");
        c.enter_download();
        assert_eq!(c.phase(), Some(Phase::Downloading));
        assert!(c.request_cancel());
        assert!(c.cancel_requested());
        assert!(!c.request_cancel(), "one request at a time");
        c.enter_install();
        assert_eq!(c.phase(), Some(Phase::Installing));
        assert!(!c.cancel_requested(), "install overtakes a pending request");
        assert!(!c.request_cancel(), "refused once installing");
        c.enter_download();
        assert_eq!(c.phase(), Some(Phase::Installing), "the latch never reopens");
        c.reset();
        assert_eq!(c.phase(), None);
    }

    #[test]
    fn cancel_during_download_stops_and_never_powers() {
        let feed = Arc::new(RecordFeed::default());
        let power = Arc::new(FakePower::ok());
        let runner = FakeRunner::new(Box::new(|_| Err(RunError::Missing)))
            .streaming(&[DL, "Total Download Size:   10.00 MiB"], Ok(Some(0)))
            .cancellable(&[CANCELLED], Ok(Some(3)));
        let (d, _) = deps(runner, feed.clone(), power.clone());
        let (tx, rx) = mpsc::channel();
        let control = Control::default();
        let c2 = control.clone();
        let canceller = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(3);
            while !c2.request_cancel() {
                assert!(Instant::now() < deadline);
                thread::sleep(Duration::from_millis(5));
            }
        });
        run_apply_tracked(
            &d,
            &argv(&[PKEXEC, HELPER, "staged"]),
            After::Reboot,
            &tx,
            APPLY_TIMEOUT,
            &Progress::default(),
            &control,
        );
        canceller.join().unwrap();
        drop(tx);
        assert!(power.calls().is_empty(), "a cancelled download never powers");
        let events: Vec<Update> = rx.try_iter().collect();
        assert_eq!(
            events,
            vec![
                Update::Event(Event::Started { then: After::Reboot }),
                Update::Event(Event::Phase(Phase::Downloading)),
                Update::Event(Event::Cancelled),
            ]
        );
        assert_eq!(
            feed.0.lock().unwrap().last(),
            Some(&FeedRequest::Abort { id: JOB_ID.into() })
        );
    }

    #[test]
    fn cancel_after_install_starts_is_refused_and_the_upgrade_completes() {
        let feed = Arc::new(RecordFeed::default());
        let power = Arc::new(FakePower::ok());
        let accepted = Arc::new(Mutex::new(Vec::new()));
        let seen = accepted.clone();
        let mut runner = FakeRunner::new(Box::new(|_| Err(RunError::Missing))).streaming(
            &[
                DL,
                "Total Download Size:   10.00 MiB",
                INST,
                "(1/2) upgrading a",
                "(2/2) upgrading b",
            ],
            Ok(Some(0)),
        );
        runner.after_lines = Some(Box::new(move |c| seen.lock().unwrap().push(c.request_cancel())));
        let (d, _) = deps(runner, feed, power.clone());
        let (tx, rx) = mpsc::channel();
        run_apply(
            &d,
            &argv(&[PKEXEC, HELPER, "staged"]),
            After::Reboot,
            &tx,
            APPLY_TIMEOUT,
        );
        drop(tx);
        assert_eq!(
            *accepted.lock().unwrap(),
            vec![false],
            "no cancel once installing"
        );
        assert_eq!(power.calls(), vec![After::Reboot]);
        let events: Vec<Update> = rx.try_iter().collect();
        assert_eq!(
            events,
            vec![
                Update::Event(Event::Started { then: After::Reboot }),
                Update::Event(Event::Phase(Phase::Downloading)),
                Update::Event(Event::Phase(Phase::Installing)),
                Update::Event(Event::Installed { then: After::Reboot }),
            ]
        );
    }

    #[test]
    fn a_cancel_request_overtaken_by_install_is_not_a_cancel() {
        // Accepted during download, but the helper had passed its decision
        // point: it announces install and finishes. No Cancelled, power runs.
        let power = Arc::new(FakePower::ok());
        let runner = FakeRunner::new(Box::new(|_| Err(RunError::Missing)))
            .streaming(&[DL], Ok(Some(0)))
            .cancellable(&[INST, "(1/1) upgrading a"], Ok(Some(0)));
        let (d, _) = deps(runner, Arc::new(RecordFeed::default()), power.clone());
        let (tx, rx) = mpsc::channel();
        let control = Control::default();
        let c2 = control.clone();
        let t = thread::spawn(move || {
            while !c2.request_cancel() {
                thread::sleep(Duration::from_millis(5));
            }
        });
        run_apply_tracked(
            &d,
            &argv(&["x"]),
            After::PowerOff,
            &tx,
            APPLY_TIMEOUT,
            &Progress::default(),
            &control,
        );
        t.join().unwrap();
        drop(tx);
        let events: Vec<Update> = rx.try_iter().collect();
        assert!(!events.contains(&Update::Event(Event::Cancelled)));
        assert_eq!(
            events.last(),
            Some(&Update::Event(Event::Installed {
                then: After::PowerOff
            }))
        );
        assert_eq!(power.calls(), vec![After::PowerOff]);
    }

    #[test]
    fn exit_three_without_the_marker_or_after_install_is_a_failure() {
        for lines in [&[DL][..], &[DL, INST, CANCELLED][..]] {
            let power = Arc::new(FakePower::ok());
            let runner = FakeRunner::new(Box::new(|_| Err(RunError::Missing))).streaming(lines, Ok(Some(3)));
            let (d, _) = deps(runner, Arc::new(RecordFeed::default()), power.clone());
            let (tx, rx) = mpsc::channel();
            run_apply(&d, &argv(&["x"]), After::Reboot, &tx, APPLY_TIMEOUT);
            drop(tx);
            assert!(power.calls().is_empty());
            let last = rx.try_iter().last();
            assert!(
                matches!(last, Some(Update::Event(Event::Failed { .. }))),
                "{last:?}"
            );
        }
    }

    #[test]
    fn a_cancelled_marker_with_exit_zero_never_powers() {
        let power = Arc::new(FakePower::ok());
        let runner =
            FakeRunner::new(Box::new(|_| Err(RunError::Missing))).streaming(&[DL, CANCELLED], Ok(Some(0)));
        let (d, _) = deps(runner, Arc::new(RecordFeed::default()), power.clone());
        let (tx, _rx) = mpsc::channel();
        run_apply(&d, &argv(&["x"]), After::Reboot, &tx, APPLY_TIMEOUT);
        assert!(power.calls().is_empty());
    }

    #[test]
    fn the_bar_survives_a_zero_total_in_the_install_phase() {
        let runner = FakeRunner::new(Box::new(|_| Err(RunError::Missing))).streaming(
            &[
                DL,
                "Total Download Size:   10.00 MiB",
                " a-1-x86_64   10.0 MiB  1.0 MiB/s 00:04 [######] 100%",
                INST,
                "Total Download Size:   0.00 MiB",
                "(1/2) upgrading a",
            ],
            Ok(Some(1)),
        );
        let (d, _) = deps(runner, Arc::new(RecordFeed::default()), Arc::new(FakePower::ok()));
        let (tx, _rx) = mpsc::channel();
        let p = Progress::default();
        run_apply_tracked(
            &d,
            &argv(&["x"]),
            After::Reboot,
            &tx,
            APPLY_TIMEOUT,
            &p,
            &Control::default(),
        );
        assert_eq!(p.get(), Some(0.75));
    }

    #[test]
    fn handle_cancel_through_the_service_never_reboots() {
        let power = Arc::new(FakePower::ok());
        let runner = eclipse_runner()
            .streaming(&[DL], Ok(Some(0)))
            .cancellable(&[CANCELLED], Ok(Some(3)));
        let (d, _) = deps(runner, Arc::new(RecordFeed::default()), power.clone());
        let handle = spawn_with(d, Duration::from_secs(3600));
        wait_for(&handle, |u| matches!(u, Update::Pending { .. }));
        assert!(!handle.cancel(), "nothing is running yet");
        handle.apply(After::Reboot);
        wait_for(&handle, |u| *u == Update::Event(Event::Phase(Phase::Downloading)));
        assert_eq!(handle.phase(), Some(Phase::Downloading));
        assert!(handle.cancel());
        wait_for(&handle, |u| *u == Update::Event(Event::Cancelled));
        assert!(power.calls().is_empty());
    }

    #[test]
    fn the_real_runner_sends_cancel_on_stdin_and_only_when_asked() {
        let control = Control::default();
        control.enter_download();
        let c2 = control.clone();
        let t = thread::spawn(move || {
            thread::sleep(Duration::from_millis(150));
            assert!(c2.request_cancel());
        });
        let mut lines = Vec::new();
        let r = SystemRunner.stream_controlled(
            &argv(&["sh", "-c", "echo up; read l; echo got:$l; exit 3"]),
            Duration::from_secs(10),
            &control,
            &mut |l| lines.push(l.to_owned()),
        );
        t.join().unwrap();
        assert!(matches!(r, Ok(Some(3))), "{r:?}");
        assert_eq!(lines, vec!["up", "got:cancel"]);
    }

    #[test]
    fn the_real_runner_keeps_stdin_open_without_a_cancel() {
        // The helper treats EOF as a cancel, so a controlled run must not
        // close its pipe early: `read` here blocks until the timeout.
        let r = SystemRunner.stream_controlled(
            &argv(&["sh", "-c", "read l; echo eof"]),
            Duration::from_millis(400),
            &Control::default(),
            &mut |_| {},
        );
        assert!(matches!(r, Err(RunError::TimedOut)), "{r:?}");
    }

    #[test]
    fn flight_admits_one_upgrade_at_a_time() {
        let flight = Flight::default();
        let first = flight.try_begin().expect("first ticket");
        assert!(flight.try_begin().is_none());
        drop(first);
        assert!(flight.try_begin().is_some());
    }

    #[test]
    fn an_unavailable_check_is_reported_once_without_retry_loop() {
        let runner = FakeRunner::new(Box::new(|_| Err(RunError::Missing)));
        assert_eq!(discover(&runner), Update::Unavailable);
        assert_eq!(runner.calls().len(), 1, "one probe, no loop");
    }

    #[test]
    fn a_failed_step_is_unavailable_and_an_empty_list_is_up_to_date() {
        let failing = FakeRunner::new(Box::new(|_| captured(Some(1), "boom")));
        assert_eq!(discover(&failing), Update::Unavailable);
        assert_eq!(failing.calls().len(), 1, "no query after a failed sync");
        assert_eq!(
            discover(&listing("")),
            Update::Pending {
                total: 0,
                eclipse_pending: false,
                eclipse: vec![],
            }
        );
    }

    #[test]
    fn the_check_never_touches_the_system_database() {
        let runner = eclipse_runner();
        discover(&runner);
        let calls = runner.calls();
        assert_eq!(calls[0][..2], argv(&["unshare", "--map-root-user"]));
        for call in &calls {
            assert!(call.contains(&"--dbpath".to_owned()), "{call:?}");
        }
    }

    #[test]
    fn discovery_reports_the_total_and_the_eclipse_subset() {
        let Update::Pending {
            total,
            eclipse_pending,
            eclipse,
        } = discover(&eclipse_runner())
        else {
            panic!("expected Pending");
        };
        assert_eq!(total, 2);
        assert!(eclipse_pending);
        let names: Vec<_> = eclipse.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["eclipseos-abyss"]);
    }

    #[test]
    fn success_runs_the_upgrade_then_powers_off() {
        let feed = Arc::new(RecordFeed::default());
        let power = Arc::new(FakePower::ok());
        let runner = FakeRunner::new(Box::new(|_| Err(RunError::Missing))).streaming(
            &["(1/2) upgrading eclipseos-abyss", "(2/2) upgrading glibc"],
            Ok(Some(0)),
        );
        let (d, runner) = deps(runner, feed.clone(), power.clone());
        let (tx, rx) = mpsc::channel();
        let args = argv(&[PKEXEC, HELPER, "all"]);
        run_apply(&d, &args, After::PowerOff, &tx, APPLY_TIMEOUT);
        drop(tx);

        assert_eq!(runner.calls(), vec![args]);
        assert_eq!(power.calls(), vec![After::PowerOff]);
        let events: Vec<Update> = rx.try_iter().collect();
        assert_eq!(
            events,
            vec![
                Update::Event(Event::Started {
                    then: After::PowerOff
                }),
                Update::Event(Event::Installed {
                    then: After::PowerOff
                }),
            ]
        );
        let reqs = feed.0.lock().unwrap().clone();
        assert_eq!(
            reqs,
            vec![
                FeedRequest::Start {
                    id: JOB_ID.into(),
                    label: JOB_LABEL.into(),
                    total: None
                },
                FeedRequest::Fraction {
                    id: JOB_ID.into(),
                    fraction: 0.5,
                    eta: None
                },
                FeedRequest::Fraction {
                    id: JOB_ID.into(),
                    fraction: 1.0,
                    eta: None
                },
                FeedRequest::Done { id: JOB_ID.into() },
            ]
        );
    }

    /// The owner's rule: a failed upgrade never reaches the power action.
    #[test]
    fn failed_upgrade_never_powers_the_machine() {
        for result in [
            Ok(Some(1)),
            Ok(None),
            Err(RunError::Missing),
            Err(RunError::TimedOut),
            Err(RunError::Io("PermissionDenied".into())),
        ] {
            let feed = Arc::new(RecordFeed::default());
            let power = Arc::new(FakePower::ok());
            let runner = FakeRunner::new(Box::new(|_| Err(RunError::Missing))).streaming(&[], result.clone());
            let (d, _) = deps(runner, feed, power.clone());
            let (tx, rx) = mpsc::channel();
            run_apply(
                &d,
                &argv(&[PKEXEC, HELPER, "all"]),
                After::Reboot,
                &tx,
                APPLY_TIMEOUT,
            );
            drop(tx);
            assert!(power.calls().is_empty(), "power ran after {result:?}");
            let last = rx.try_iter().last().expect("an event");
            assert!(
                matches!(last, Update::Event(Event::Failed { .. })),
                "{result:?} ended with {last:?}"
            );
        }
    }

    #[test]
    fn refused_power_after_a_good_upgrade_is_reported_as_failed() {
        let feed = Arc::new(RecordFeed::default());
        let power = Arc::new(FakePower::refusing());
        let runner = FakeRunner::new(Box::new(|_| Err(RunError::Missing))).streaming(&[], Ok(Some(0)));
        let (d, _) = deps(runner, feed, power.clone());
        let (tx, rx) = mpsc::channel();
        run_apply(
            &d,
            &argv(&[PKEXEC, HELPER, "all"]),
            After::Reboot,
            &tx,
            APPLY_TIMEOUT,
        );
        drop(tx);
        assert_eq!(power.calls(), vec![After::Reboot]);
        let events: Vec<Update> = rx.try_iter().collect();
        assert!(matches!(events.last(), Some(Update::Event(Event::Failed { .. }))));
        assert!(events.contains(&Update::Event(Event::Installed { then: After::Reboot })));
    }

    #[test]
    fn a_hung_upgrade_fails_at_the_timeout_and_never_powers() {
        let feed = Arc::new(RecordFeed::default());
        let power = Arc::new(FakePower::ok());
        let runner = FakeRunner::new(Box::new(|_| Err(RunError::Missing)))
            .streaming(&[], Ok(Some(0)))
            .delayed(Duration::from_secs(3600));
        let (d, _) = deps(runner, feed.clone(), power.clone());
        let (tx, rx) = mpsc::channel();
        run_apply(
            &d,
            &argv(&[PKEXEC, HELPER, "all"]),
            After::PowerOff,
            &tx,
            Duration::from_millis(50),
        );
        drop(tx);
        assert!(power.calls().is_empty());
        let events: Vec<Update> = rx.try_iter().collect();
        assert_eq!(
            events.last(),
            Some(&Update::Event(Event::Failed {
                reason: "the upgrade timed out".into()
            }))
        );
        assert_eq!(
            feed.0.lock().unwrap().last(),
            Some(&FeedRequest::Abort { id: JOB_ID.into() }),
            "the widget job ends with the upgrade"
        );
    }

    #[test]
    fn the_real_runner_kills_a_child_at_its_timeout() {
        let started = Instant::now();
        let r = SystemRunner.stream(&argv(&["sleep", "30"]), Duration::from_millis(100), &mut |_| {});
        assert!(matches!(r, Err(RunError::TimedOut)), "{r:?}");
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn the_real_runner_passes_lines_and_status_within_the_timeout() {
        let mut lines = Vec::new();
        let r = SystemRunner.stream(
            &argv(&["sh", "-c", "printf 'a\\r\\nb\\n'; exit 3"]),
            Duration::from_secs(10),
            &mut |l| lines.push(l.to_owned()),
        );
        assert!(matches!(r, Ok(Some(3))), "{r:?}");
        assert_eq!(lines, vec!["a", "b"]);
    }

    #[test]
    fn apply_with_nothing_pending_is_refused() {
        let feed = Arc::new(RecordFeed::default());
        let power = Arc::new(FakePower::ok());
        let (d, runner) = deps(listing(""), feed, power.clone());
        let handle = spawn_with(d, Duration::from_secs(3600));
        handle.apply(After::PowerOff);
        let ev = wait_for(&handle, |u| matches!(u, Update::Event(_)));
        assert!(matches!(ev, Update::Event(Event::Refused { .. })));
        assert!(power.calls().is_empty());
        assert!(runner.calls().iter().all(|c| c[0] != PKEXEC));
    }

    #[test]
    fn apply_with_only_arch_updates_pending_runs() {
        let feed = Arc::new(RecordFeed::default());
        let power = Arc::new(FakePower::ok());
        let (d, runner) = deps(listing("glibc 2.40-1 -> 2.41-1\n"), feed, power.clone());
        let handle = spawn_with(d, Duration::from_secs(3600));
        wait_for(&handle, |u| matches!(u, Update::Pending { .. }));
        handle.apply(After::Reboot);
        wait_for(&handle, |u| matches!(u, Update::Event(Event::Installed { .. })));
        assert!(runner.calls().iter().any(|c| c[0] == PKEXEC));
    }

    #[test]
    fn service_applies_then_powers_on_success() {
        let feed = Arc::new(RecordFeed::default());
        let power = Arc::new(FakePower::ok());
        let runner = eclipse_runner().streaming(&["(1/2) upgrading eclipseos-abyss"], Ok(Some(0)));
        let (d, runner) = deps(runner, feed, power.clone());
        let handle = spawn_with(d, Duration::from_secs(3600));
        wait_for(&handle, |u| matches!(u, Update::Pending { .. }));
        handle.apply(After::Reboot);
        wait_for(&handle, |u| matches!(u, Update::Event(Event::Installed { .. })));
        let deadline = Instant::now() + Duration::from_secs(5);
        while power.calls().is_empty() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(power.calls(), vec![After::Reboot]);
        let pkexec_call = runner
            .calls()
            .into_iter()
            .find(|c| c[0] == PKEXEC)
            .expect("pkexec ran");
        assert_eq!(pkexec_call, argv(&[PKEXEC, HELPER, "staged"]));
    }

    #[test]
    fn a_second_apply_while_one_runs_is_refused() {
        let feed = Arc::new(RecordFeed::default());
        let power = Arc::new(FakePower::ok());
        let runner = eclipse_runner()
            .streaming(&[], Ok(Some(1)))
            .delayed(Duration::from_millis(400));
        let (d, _) = deps(runner, feed, power.clone());
        let handle = spawn_with(d, Duration::from_secs(3600));
        wait_for(&handle, |u| matches!(u, Update::Pending { .. }));
        handle.apply(After::PowerOff);
        handle.apply(After::PowerOff);
        let refused = wait_for(&handle, |u| matches!(u, Update::Event(Event::Refused { .. })));
        assert_eq!(
            refused,
            Update::Event(Event::Refused {
                reason: "an update is already running".into()
            })
        );
        wait_for(&handle, |u| matches!(u, Update::Event(Event::Failed { .. })));
        assert!(power.calls().is_empty());
    }

    /// Exercises the real runner against this host's pacman. Needs network, so
    /// it is ignored by default.
    #[test]
    #[ignore = "syncs package databases over the network"]
    fn real_discovery_runs_on_this_host() {
        let update = discover(&SystemRunner);
        assert!(matches!(update, Update::Pending { .. }), "{update:?}");
    }

    #[test]
    fn feed_socket_is_best_effort_when_absent() {
        // No socket path (no runtime dir): sends are dropped, never panic.
        SocketFeed { path: None }.send(FeedRequest::Done { id: JOB_ID.into() });
    }
}
