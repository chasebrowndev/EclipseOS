// SPDX-License-Identifier: AGPL-3.0-only
//! Native versus wasm (ADR 0133): every golden fixture of `apoth-testkit` is replayed through
//! the native `Term` and through the `apoth-web` wasm module under `node`, in several
//! chunkings, and the plain-data observations are compared cell for cell.
//!
//! What runs:
//! * `term`: the fixture's steps on a standalone probe pane (the wasm build's `probe`
//!   feature), observed through the page's own read-out (`apw_render`), plus replies, events,
//!   image placements, DECRQM answers and scrollback. Compared with `execute::<TermDriver>`
//!   point for point: every field, no tolerance.
//! * `mux`: the same fixture as a server stream (snapshot, `Tee`, `Resized`) delivered
//!   through `apw_feed_mux` in 1-, 7- and whole-stream chunks; the pane's read-out must equal
//!   the standalone run's. Replies and events are not part of a mirror and `hold` depends on
//!   the receiver's clock, so those are not compared here.
//! * `keys`: key, text, paste and mouse encodings in several modes against the native build
//!   of the same encoders; the record encoders byte for byte.
//!
//! Skips (with a message): no `node`, or no wasm32-unknown-unknown standard library. Set
//! `APOTH_WEB_REQUIRE=1` (CI) to make a skip a failure. `APOTH_WEB_WASM=<file>` uses a
//! prebuilt module (it must have been built with `--features probe`).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use apoth_input::InputModes;
use apoth_proto::mux::{MUX_MAJOR, MUX_MINOR, PaneEntry, ServerMsg};
use apoth_term::{Term, TermConfig};
use apoth_testkit::adapter::TermDriver;
use apoth_testkit::fixture::{Fixture, Step};
use apoth_testkit::runner::{Chunking, Driver, Point, chunkings, execute, split};
use apoth_testkit::snapshot::{CellInfo, Snapshot};
use apoth_testkit::{fixtures_dir, load_fixtures};
use apoth_web::{Session, keys};
use serde_json::{Value, json};

fn skip(why: &str) -> bool {
    assert!(
        std::env::var_os("APOTH_WEB_REQUIRE").is_none(),
        "apoth-web differential test cannot run and APOTH_WEB_REQUIRE is set: {why}"
    );
    eprintln!("SKIPPED apoth-web differential test: {why}");
    true
}

fn hex(b: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        let _ = write!(s, "{x:02x}");
    }
    s
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap_or(0))
        .collect()
}

/// `node` and the wasm module, or why not.
fn setup() -> Result<(PathBuf, PathBuf), String> {
    let node = Command::new("node")
        .arg("--version")
        .output()
        .map_err(|e| format!("node is not available ({e})"))?;
    if !node.status.success() {
        return Err("node is not usable".into());
    }
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/differential.js");
    if let Some(p) = std::env::var_os("APOTH_WEB_WASM") {
        return Ok((script, PathBuf::from(p)));
    }
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let sysroot = Command::new("rustc")
        .args([
            "--print",
            "target-libdir",
            "--target",
            "wasm32-unknown-unknown",
        ])
        .output()
        .map_err(|e| format!("rustc is not available ({e})"))?;
    let libdir = String::from_utf8_lossy(&sysroot.stdout).trim().to_string();
    if !Path::new(&libdir).is_dir() {
        return Err(
            "the wasm32-unknown-unknown target is not installed (rustup target add)".into(),
        );
    }
    let target_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("apoth-web-wasm");
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let st = Command::new(cargo)
        .args([
            "build",
            "-j",
            "2",
            "--quiet",
            "--lib",
            "--features",
            "probe",
            "--target",
        ])
        .arg("wasm32-unknown-unknown")
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--target-dir")
        .arg(&target_dir)
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .status()
        .map_err(|e| format!("cargo is not available ({e})"))?;
    assert!(st.success(), "building apoth-web for wasm32 failed");
    Ok((
        script,
        target_dir.join("wasm32-unknown-unknown/debug/apoth_web.wasm"),
    ))
}

// ---- canonical forms (must equal differential.js) -------------------------------------

fn canon(c: &CellInfo) -> String {
    let link = c.link.as_ref().map_or(String::new(), |u| format!("L{u}"));
    let s = [
        c.ch.as_str(),
        c.wide.name(),
        &c.fg,
        &c.bg,
        &c.ulc,
        &c.ul,
        &c.attrs,
        &link,
    ]
    .join("\x1f");
    if s == "\x1fnarrow\x1fdefault\x1fdefault\x1fdefault\x1fnone\x1f\x1f" {
        String::new()
    } else {
        s
    }
}

fn row_canon(row: &[CellInfo]) -> String {
    row.iter().map(canon).collect::<Vec<_>>().join("\x1e")
}

fn decrqm_query(mode: &str) -> Vec<u8> {
    let (private, num) = match mode.strip_prefix('?') {
        Some(n) => (true, n),
        None => (false, mode),
    };
    format!("\x1b[{}{num}$p", if private { "?" } else { "" }).into_bytes()
}

fn parse_decrpm(reply: &[u8], mode: &str) -> Result<u8, String> {
    let text = String::from_utf8_lossy(reply);
    let want = format!(
        "\x1b[{}{};",
        if mode.starts_with('?') { "?" } else { "" },
        mode.trim_start_matches('?')
    );
    text.strip_prefix(&want)
        .and_then(|r| r.strip_suffix("$y"))
        .and_then(|v| v.parse::<u8>().ok())
        .ok_or_else(|| format!("DECRQM {mode}: unexpected reply {text:?}"))
}

// ---- plans ------------------------------------------------------------------------------

fn version_of(fx: &Fixture) -> (u32, u32, u32) {
    match fx.version.as_deref() {
        None => TermConfig::default().version,
        Some(v) => {
            let mut it = v.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
            (
                it.next().unwrap_or(0),
                it.next().unwrap_or(0),
                it.next().unwrap_or(0),
            )
        }
    }
}

/// The steps of `execute`, as ops for the node driver.
fn term_run(fx: &Fixture, ch: Chunking, id: &str) -> Value {
    let mut ops = Vec::new();
    let mut clock = 0u64;
    for m in &fx.modes_init {
        let q = match m.strip_prefix('?') {
            Some(n) => format!("\x1b[?{n}h"),
            None => format!("\x1b[{m}h"),
        };
        ops.push(json!({"t": "feed", "hex": hex(q.as_bytes()), "at": clock}));
    }
    ops.push(json!({"t": "discard"}));
    let obs = |name: &str, modes: &[(String, u8)]| {
        json!({"t": "obs", "name": name,
               "modes": modes.iter().map(|(m, _)| hex(&decrqm_query(m))).collect::<Vec<_>>()})
    };
    for step in &fx.steps {
        match step {
            Step::Feed { bytes, at } => {
                if let Some(a) = at {
                    clock = *a;
                }
                if bytes.is_empty() {
                    ops.push(json!({"t": "feed", "hex": "", "at": clock}));
                }
                for (a, b) in split(bytes.len(), ch) {
                    ops.push(json!({"t": "feed", "hex": hex(&bytes[a..b]), "at": clock}));
                }
            }
            Step::Resize { rows, cols } => {
                ops.push(json!({"t": "resize", "rows": rows, "cols": cols}));
            }
            Step::Checkpoint { name, expect } => ops.push(obs(name, &expect.modes)),
        }
    }
    ops.push(obs("final", &fx.expect.modes));
    let v = version_of(fx);
    json!({"id": id, "kind": "term", "rows": fx.rows, "cols": fx.cols,
           "version": [v.0, v.1, v.2], "ops": ops})
}

/// A server's stream for the fixture: snapshot after the first feed step (when the term is
/// at a ground point, else at the start), then everything after as `Tee` and `Resized`.
fn mux_stream(fx: &Fixture) -> Vec<u8> {
    // A mux snapshot does not carry images or a chunked image transfer in flight
    // (`apoth_term::snapshot`, "Not carried yet"): the server denies those classes, so no
    // snapshot ever has any. Graphics fixtures are therefore delivered whole as `Tee`
    // after a snapshot of the pristine terminal instead of being cut mid-stream.
    if fx.path.components().any(|c| c.as_os_str() == "graphics") {
        return mux_stream_from_start(fx);
    }
    let epoch = Instant::now();
    let at = |ms: u64| epoch + Duration::from_millis(ms);
    let v = version_of(fx);
    let mut t = Term::new(TermConfig {
        rows: fx.rows,
        cols: fx.cols,
        version: v,
        ..TermConfig::default()
    });
    let mut clock = 0u64;
    for m in &fx.modes_init {
        let q = match m.strip_prefix('?') {
            Some(n) => format!("\x1b[?{n}h"),
            None => format!("\x1b[{m}h"),
        };
        t.feed(q.as_bytes(), at(0));
    }
    let mut out = ServerMsg::Welcome {
        major: MUX_MAJOR,
        minor: MUX_MINOR,
        caps: vec![],
        session: "differential".into(),
        view: 1,
    }
    .encode();
    out.extend(
        ServerMsg::Panes(vec![PaneEntry {
            pane: 1,
            rows: fx.rows as u16,
            cols: fx.cols as u16,
            alive: true,
            views: 1,
        }])
        .encode(),
    );
    let snapshot = |t: &mut Term, out: &mut Vec<u8>, now: Instant| -> bool {
        t.replies().take_all();
        let Ok(img) = t.snapshot(now) else {
            return false;
        };
        out.extend(
            ServerMsg::SnapBegin {
                pane: 1,
                seq: 0,
                read_only: false,
                state: img.state,
            }
            .encode(),
        );
        for (i, pages) in img.pages.iter().enumerate() {
            for pg in pages {
                out.extend(
                    ServerMsg::SnapPage {
                        pane: 1,
                        screen: i as u8,
                        bytes: pg.clone(),
                    }
                    .encode(),
                );
            }
        }
        out.extend(ServerMsg::SnapEnd { pane: 1 }.encode());
        true
    };
    let mut seq = 0u64;
    let mut snapped = false;
    let mut first_feed = true;
    for step in &fx.steps {
        match step {
            Step::Feed { bytes, at: a } => {
                if let Some(a) = a {
                    clock = *a;
                }
                for (x, y) in split(bytes.len(), Chunking::Size(7)) {
                    t.feed(&bytes[x..y], at(clock));
                    if snapped {
                        out.extend(
                            ServerMsg::Tee {
                                pane: 1,
                                seq,
                                bytes: bytes[x..y].to_vec(),
                            }
                            .encode(),
                        );
                        seq += 1;
                    } else if first_feed && y == bytes.len() {
                        // The snapshot is what the stream carries of everything so far.
                    }
                }
                if !snapped && first_feed {
                    first_feed = false;
                    snapped = snapshot(&mut t, &mut out, at(clock));
                    if !snapped {
                        // Not at a ground point: start the stream from nothing instead.
                        return mux_stream_from_start(fx);
                    }
                }
            }
            Step::Resize { rows, cols } => {
                let _ = t.resize(*rows, *cols);
                if !snapped {
                    snapped = snapshot(&mut t, &mut out, at(clock));
                    if !snapped {
                        return mux_stream_from_start(fx);
                    }
                } else {
                    out.extend(
                        ServerMsg::Resized {
                            pane: 1,
                            seq,
                            rows: *rows as u16,
                            cols: *cols as u16,
                        }
                        .encode(),
                    );
                    seq += 1;
                }
            }
            Step::Checkpoint { .. } => {}
        }
    }
    if !snapped {
        assert!(
            snapshot(&mut t, &mut out, at(clock)),
            "idle term refused a snapshot"
        );
    }
    out
}

/// Snapshot of the pristine terminal, then every fixture byte as `Tee`.
fn mux_stream_from_start(fx: &Fixture) -> Vec<u8> {
    let epoch = Instant::now();
    let v = version_of(fx);
    let t = Term::new(TermConfig {
        rows: fx.rows,
        cols: fx.cols,
        version: v,
        ..TermConfig::default()
    });
    let mut out = ServerMsg::Panes(vec![]).encode();
    let img = t.snapshot(epoch).expect("a new terminal is at ground");
    out.extend(
        ServerMsg::SnapBegin {
            pane: 1,
            seq: 0,
            read_only: false,
            state: img.state,
        }
        .encode(),
    );
    for (i, pages) in img.pages.iter().enumerate() {
        for pg in pages {
            out.extend(
                ServerMsg::SnapPage {
                    pane: 1,
                    screen: i as u8,
                    bytes: pg.clone(),
                }
                .encode(),
            );
        }
    }
    out.extend(ServerMsg::SnapEnd { pane: 1 }.encode());
    let seq = std::cell::Cell::new(0u64);
    let tee = |out: &mut Vec<u8>, b: &[u8]| {
        out.extend(
            ServerMsg::Tee {
                pane: 1,
                seq: seq.get(),
                bytes: b.to_vec(),
            }
            .encode(),
        );
        seq.set(seq.get() + 1);
    };
    for m in &fx.modes_init {
        let q = match m.strip_prefix('?') {
            Some(n) => format!("\x1b[?{n}h"),
            None => format!("\x1b[{m}h"),
        };
        tee(&mut out, q.as_bytes());
    }
    for step in &fx.steps {
        match step {
            Step::Feed { bytes, .. } => {
                for (x, y) in split(bytes.len(), Chunking::Size(7)) {
                    tee(&mut out, &bytes[x..y]);
                }
            }
            Step::Resize { rows, cols } => {
                out.extend(
                    ServerMsg::Resized {
                        pane: 1,
                        seq: seq.get(),
                        rows: *rows as u16,
                        cols: *cols as u16,
                    }
                    .encode(),
                );
                seq.set(seq.get() + 1);
            }
            Step::Checkpoint { .. } => {}
        }
    }
    out
}

// ---- comparison -------------------------------------------------------------------------

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().map(|x| s(x).to_string()).collect())
        .unwrap_or_default()
}

fn diff_cells(label: &str, want: &[String], got: &[String]) -> Option<String> {
    if want == got {
        return None;
    }
    for (y, (w, g)) in want.iter().zip(got).enumerate() {
        if w != g {
            let (wc, gc): (Vec<_>, Vec<_>) = (w.split('\x1e').collect(), g.split('\x1e').collect());
            for (x, (a, b)) in wc.iter().zip(&gc).enumerate() {
                if a != b {
                    return Some(format!("{label}: cell ({y},{x}) native {a:?} wasm {b:?}"));
                }
            }
            return Some(format!(
                "{label}: row {y} width native {} wasm {}",
                wc.len(),
                gc.len()
            ));
        }
    }
    Some(format!(
        "{label}: {} rows native, {} wasm",
        want.len(),
        got.len()
    ))
}

fn compare_point(native: &Point, w: &Value) -> Option<String> {
    let at = &native.name;
    let n: &Snapshot = &native.snap;
    let ctx = |m: String| Some(format!("at `{at}`: {m}"));
    if w["rows"] != json!(n.rows) || w["cols"] != json!(n.cols) {
        return ctx(format!(
            "size native {}x{} wasm {}x{}",
            n.rows, n.cols, w["rows"], w["cols"]
        ));
    }
    let nrows: Vec<String> = n.cells.iter().map(|r| row_canon(r)).collect();
    if let Some(d) = diff_cells("cells", &nrows, &strings(&w["cells"])) {
        return ctx(d);
    }
    let c = &w["cursor"];
    if c["row"] != json!(n.cursor.row)
        || c["col"] != json!(n.cursor.col)
        || c["visible"] != json!(n.cursor.visible)
        || c["shape"] != json!(n.cursor.shape)
    {
        return ctx(format!("cursor native {:?} wasm {c}", n.cursor));
    }
    if w["alt"] != json!(n.alt) || w["hold"] != json!(n.hold) {
        return ctx(format!(
            "alt/hold native {}/{} wasm {}/{}",
            n.alt, n.hold, w["alt"], w["hold"]
        ));
    }
    if strings(&w["scrollback"]) != n.scrollback {
        return ctx(format!(
            "scrollback native {:?} wasm {:?}",
            n.scrollback, w["scrollback"]
        ));
    }
    if !w["readoutHistoryMismatch"].is_null() {
        return ctx(format!(
            "scrolled read-out disagrees with history at row {}",
            w["readoutHistoryMismatch"]
        ));
    }
    if strings(&w["images"]) != n.images {
        return ctx(format!(
            "images native {:?} wasm {:?}",
            n.images, w["images"]
        ));
    }
    let replies = unhex(s(&w["replies"]));
    if replies != native.replies {
        return ctx(format!(
            "replies native {:?} wasm {:?}",
            String::from_utf8_lossy(&native.replies),
            String::from_utf8_lossy(&replies)
        ));
    }
    if strings(&w["events"]) != native.events {
        return ctx(format!(
            "events native {:?} wasm {:?}",
            native.events, w["events"]
        ));
    }
    let wm = strings(&w["modes"]);
    for (i, (m, v)) in native.modes.iter().enumerate() {
        match parse_decrpm(&unhex(wm.get(i).map_or("", String::as_str)), m) {
            Ok(g) if g == *v => {}
            other => return ctx(format!("mode {m} native {v} wasm {other:?}")),
        }
    }
    None
}

// ---- key cases --------------------------------------------------------------------------

const SETUPS: &[&str] = &[
    "",
    "\x1b[?1h\x1b=",
    "\x1b[>1u",
    "\x1b[>31u",
    "\x1b[>4;2m",
    "\x1b[?1000h\x1b[?1006h",
    "\x1b[?1003h",
    "\x1b[?1002h\x1b[?1015h",
    "\x1b[?2004h",
];

fn native_modes(setup: &str) -> InputModes {
    let mut t = Term::new(TermConfig::default());
    t.feed(setup.as_bytes(), Instant::now());
    t.input_mirror().load()
}

fn key_cases() -> Vec<Value> {
    let mut cases = Vec::new();
    let mut codes: Vec<(u32, &str)> = vec![
        ('a' as u32, "a"),
        (' ' as u32, " "),
        ('1' as u32, "1"),
        (';' as u32, ";"),
        ('é' as u32, "é"),
        ('日' as u32, "日"),
        ('c' as u32, ""),
    ];
    for id in 1..=15 {
        codes.push((keys::NAMED + id, ""));
    }
    for n in [1, 4, 5, 12, 13, 24, 35] {
        codes.push((keys::F + n, ""));
    }
    for setup in SETUPS {
        for &(code, text) in &codes {
            for mods in [0u8, 1, 2, 3, 4, 5, 6, 7, 8] {
                for kind in [0u8, 1, 2] {
                    if kind != 0 && mods > 2 {
                        continue;
                    }
                    cases.push(
                        json!({"t": "key", "setup": hex(setup.as_bytes()), "reset": hex(b"\x1bc"),
                        "code": code, "mods": mods, "kind": kind, "text": text,
                        "shifted": if code == 'a' as u32 { 'A' as u32 } else { 0 },
                        "base": if code == 'é' as u32 { 'e' as u32 } else { 0 }}),
                    );
                }
            }
        }
        for text in ["hi", "é\u{1b}", "", "日本", "a\u{7f}b"] {
            cases.push(json!({"t": "text", "setup": hex(setup.as_bytes()), "reset": hex(b"\x1bc"), "text": text}));
        }
        for p in [
            &b"a\nb"[..],
            b"a\r\nb\r",
            b"x\x1b[201~y",
            b"\xff\xfe ok",
            b"\x07bell\x7f",
            b"",
        ] {
            cases.push(json!({"t": "paste", "setup": hex(setup.as_bytes()), "reset": hex(b"\x1bc"), "hex": hex(p)}));
        }
        for button in [0u8, 1, 2, 3, 4, 5, 6, 9] {
            for kind in [0u8, 1, 2] {
                for mods in [0u8, 1, 4] {
                    cases.push(json!({"t": "mouse", "setup": hex(setup.as_bytes()), "reset": hex(b"\x1bc"),
                        "button": button, "kind": kind, "mods": mods, "col": 3, "row": 9, "px": 31, "py": 150}));
                }
            }
        }
        cases.push(
            json!({"t": "mouse", "setup": hex(setup.as_bytes()), "reset": hex(b"\x1bc"),
            "button": 0, "kind": 0, "mods": 0, "col": 300, "row": 400, "px": 3000, "py": 4000}),
        );
    }
    cases
}

fn native_case(c: &Value) -> Vec<u8> {
    let modes = native_modes(&String::from_utf8_lossy(&unhex(s(&c["setup"]))));
    let u = |k: &str| c[k].as_u64().unwrap_or(0) as u32;
    match s(&c["t"]) {
        "key" => keys::key(
            modes,
            u("code"),
            u("mods") as u8,
            u("kind") as u8,
            s(&c["text"]),
            u("shifted"),
            u("base"),
        ),
        "text" => keys::text(modes, s(&c["text"])),
        "paste" => keys::paste(modes, &unhex(s(&c["hex"]))),
        "mouse" => keys::mouse(
            modes,
            u("button") as u8,
            u("kind") as u8,
            u("mods") as u8,
            (u("col"), u("row")),
            (u("px"), u("py")),
        ),
        _ => Vec::new(),
    }
}

// ---- the test ---------------------------------------------------------------------------

/// Fixtures per node process: the mux streams carry whole page images, so the plan for the
/// full suite would not fit on a small disk. Streams live in files that go after the batch.
const BATCH: usize = 40;

/// How the mux stream is cut when delivered. Streams carry whole page images (about 1 MiB), so
/// one-byte and seven-byte deliveries run on every 25th fixture only; the terminal itself is
/// fed in 1-, 7-, 4096-byte, whole and random chunks for every fixture.
fn mux_chunks(i: usize) -> Vec<usize> {
    if i.is_multiple_of(25) {
        vec![0, 1, 7, 977]
    } else {
        vec![0, 977]
    }
}

/// Run `runs` through node; results by run id.
fn node(script: &Path, wasm: &Path, runs: &[Value], tag: &str) -> BTreeMap<String, Value> {
    let plan_path =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("apoth-web-plan-{tag}.json"));
    std::fs::write(&plan_path, json!({"runs": runs}).to_string()).expect("write plan");
    let out = Command::new("node")
        .arg("--max-old-space-size=4096")
        .arg(script)
        .arg(wasm)
        .arg(&plan_path)
        .stderr(Stdio::inherit())
        .output()
        .expect("run node");
    let _ = std::fs::remove_file(&plan_path);
    assert!(out.status.success(), "node failed");
    let results: Vec<Value> = serde_json::from_slice(&out.stdout).expect("node output is JSON");
    results
        .into_iter()
        .map(|r| (s(&r["id"]).to_string(), r))
        .collect()
}

#[derive(Default)]
struct Tally {
    failures: Vec<String>,
    compared: usize,
    matched_fixtures: usize,
    skipped: Vec<String>,
}

fn run_batch(
    script: &Path,
    wasm: &Path,
    fixtures: &[Fixture],
    range: std::ops::Range<usize>,
    tag: usize,
    t: &mut Tally,
) {
    let probe = TermDriver::create(24, 80, None);
    let tmp = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("apoth-web-streams-{tag}"));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).expect("tmp dir");

    let mut runs: Vec<Value> = Vec::new();
    let mut term_meta: BTreeMap<String, (usize, Chunking)> = BTreeMap::new();
    let mut mux_meta: BTreeMap<String, usize> = BTreeMap::new();
    for i in range {
        let fx = &fixtures[i];
        if let Some(r) = fx.requires.iter().find(|r| !probe.has_feature(r)) {
            t.skipped.push(format!("{} (requires `{r}`)", fx.id));
            continue;
        }
        for ch in chunkings(&fx.id) {
            let id = format!("term:{}:{ch}", fx.id);
            runs.push(term_run(fx, ch, &id));
            term_meta.insert(id, (i, ch));
        }
        let file = tmp.join(format!("{i}.bin"));
        std::fs::write(&file, mux_stream(fx)).expect("write stream");
        for chunk in mux_chunks(i) {
            let id = format!("mux:{}:{chunk}", fx.id);
            runs.push(json!({"id": id, "kind": "mux", "file": file, "chunk": chunk}));
            mux_meta.insert(id, i);
        }
    }
    let by_id = node(script, wasm, &runs, &format!("b{tag}"));
    let _ = std::fs::remove_dir_all(&tmp);

    let mut failed = std::collections::BTreeSet::new();
    let mut seen = std::collections::BTreeSet::new();
    for (id, (i, ch)) in &term_meta {
        let fx = &fixtures[*i];
        seen.insert(*i);
        let native = execute::<TermDriver>(fx, *ch).expect("native run");
        let Some(r) = by_id.get(id) else {
            t.failures.push(format!("{id}: no result"));
            failed.insert(*i);
            continue;
        };
        if let Some(e) = r.get("error") {
            t.failures.push(format!("{id}: wasm error {e}"));
            failed.insert(*i);
            continue;
        }
        let obs = r["obs"].as_array().cloned().unwrap_or_default();
        t.compared += 1;
        if obs.len() != native.len() {
            t.failures.push(format!(
                "{id}: {} observations native, {} wasm",
                native.len(),
                obs.len()
            ));
            failed.insert(*i);
            continue;
        }
        for (p, w) in native.iter().zip(&obs) {
            if let Some(d) = compare_point(p, w) {
                t.failures
                    .push(format!("{id} ({}): {d}", fx.path.display()));
                failed.insert(*i);
                break;
            }
        }
    }

    // mux runs against the standalone wasm run of the same fixture (whole chunking)
    for (id, i) in &mux_meta {
        let fx = &fixtures[*i];
        let Some(m) = by_id.get(id).and_then(|r| r.get("mux")) else {
            t.failures
                .push(format!("{id}: no mux result ({:?})", by_id.get(id)));
            failed.insert(*i);
            continue;
        };
        let term_id = format!("term:{}:whole", fx.id);
        let Some(fin) = by_id
            .get(&term_id)
            .and_then(|r| r["obs"].as_array())
            .and_then(|o| o.last())
        else {
            continue;
        };
        t.compared += 1;
        let status = m["status"].as_u64().unwrap_or(0);
        if status & (8 | 16) != 0 {
            t.failures.push(format!("{id}: mux status {status:#x}"));
            failed.insert(*i);
            continue;
        }
        let same = |k: &str| m[k] == fin[k];
        let ok = same("rows")
            && same("cols")
            && same("cells")
            && same("cursor")
            && same("alt")
            && same("histSamples");
        if !ok {
            let d = diff_cells("cells", &strings(&fin["cells"]), &strings(&m["cells"]));
            t.failures.push(format!(
                "{id} ({}): mux view differs from the standalone run: {}",
                fx.path.display(),
                d.unwrap_or_else(|| format!(
                    "cursor/alt/size/scrollback {} vs {}",
                    m["cursor"], fin["cursor"]
                ))
            ));
            failed.insert(*i);
        }
    }
    t.matched_fixtures += seen.len() - failed.len();
}

#[test]
fn wasm_matches_native_on_every_fixture() {
    let (script, wasm) = match setup() {
        Ok(x) => x,
        Err(why) => {
            skip(&why);
            return;
        }
    };
    let fixtures = load_fixtures(&fixtures_dir()).expect("fixtures load");
    let mut t = Tally::default();
    let mut start = 0;
    while start < fixtures.len() {
        let end = (start + BATCH).min(fixtures.len());
        run_batch(&script, &wasm, &fixtures, start..end, start / BATCH, &mut t);
        start = end;
    }
    let Tally {
        mut failures,
        compared,
        matched_fixtures,
        skipped,
    } = t;

    // keys, text, paste, mouse and the record encoders
    let cases = key_cases();
    let runs = vec![
        json!({"id": "keys", "kind": "keys", "cases": cases}),
        json!({"id": "enc", "kind": "enc", "client": "apoth-web", "pane": 3, "rows": 50,
               "cols": 120, "cw": 9, "ch": 18, "hex": hex(b"ls -l\r")}),
    ];
    let by_id = node(&script, &wasm, &runs, "keys");
    if let Some(k) = by_id.get("keys") {
        let got = strings(&k["keys"]);
        if got.len() != cases.len() {
            failures.push(format!(
                "keys: {} results for {} cases",
                got.len(),
                cases.len()
            ));
        } else {
            let mut bad = 0;
            for (c, g) in cases.iter().zip(&got) {
                let want = hex(&native_case(c));
                if &want != g {
                    bad += 1;
                    if bad <= 5 {
                        failures.push(format!("keys: {c} native {want} wasm {g}"));
                    }
                }
            }
            if bad > 5 {
                failures.push(format!("keys: {bad} mismatches in all"));
            }
        }
    } else {
        failures.push(format!("keys: no result ({:?})", by_id.get("keys")));
    }
    if let Some(e) = by_id.get("enc").and_then(|r| r.get("enc")) {
        let want = [
            ("hello", Session::encode_hello("apoth-web")),
            ("attach", Session::encode_attach()),
            ("detach", Session::encode_detach()),
            ("resync", Session::encode_resync(3)),
            ("resize", Session::encode_resize(3, 50, 120, 9, 18)),
            ("input", Session::encode_input(3, b"ls -l\r")),
        ];
        for (k, w) in want {
            if s(&e[k]) != hex(&w) {
                failures.push(format!("encoder {k}: native {} wasm {}", hex(&w), e[k]));
            }
        }
        if e["abi"] != json!(apoth_web::abi::ABI_VERSION) {
            failures.push("abi version differs".into());
        }
    } else {
        failures.push(format!("enc: no result ({:?})", by_id.get("enc")));
    }

    let mut report = String::new();
    let _ = writeln!(
        report,
        "apoth-web differential: {} fixtures run, {} skipped, {} comparisons, {} fixtures fully matching, {} key/text/paste/mouse cases",
        fixtures.len() - skipped.len(),
        skipped.len(),
        compared,
        matched_fixtures,
        cases.len()
    );
    for x in &skipped {
        let _ = writeln!(report, "  skipped: {x}");
    }
    eprintln!("{report}");
    assert!(
        failures.is_empty(),
        "{} differences (first 25):\n{}",
        failures.len(),
        failures
            .iter()
            .take(25)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
