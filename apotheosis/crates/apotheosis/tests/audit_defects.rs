// SPDX-License-Identifier: AGPL-3.0-only
//! Regression gates for rows of the parity audit (FEATURE-MATRIX.md), each run on a hidden
//! headless `ec-abyss` with a temp HOME and XDG tree. Only the captured pids are signalled.
//! Skips (or fails under `APOTH_REQUIRE_SESSION` and `APOTH_REQUIRE_GPU`) without a compositor
//! or GPU, as `ctl_m29.rs` does.
#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn find_abyss() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("APOTH_EC_ABYSS") {
        return Some(PathBuf::from(p));
    }
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|d| d.join("ec-abyss"))
            .find(|p| p.is_file())
    })
}

struct Guard(Child);
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A running compositor and terminal, with the terminal's pid captured at spawn.
struct Session {
    term: Guard,
    _abyss: Guard,
    dir: PathBuf,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Session {
    /// `files` are written under the terminal's HOME before it starts (`.config/eclipse/...`).
    /// `None` when the environment cannot run the test (reason printed).
    fn start(name: &str, files: &[(&str, &str)]) -> Option<Session> {
        Self::start_with(name, files, &[], &[])
    }

    /// As `start`, with `env` set on the terminal (later entries win over the defaults).
    fn start_env(name: &str, files: &[(&str, &str)], env: &[(&str, &str)]) -> Option<Session> {
        Self::start_with(name, files, env, &[])
    }

    /// As `start_env`, with command-line `args` (for example `--layout NAME`).
    fn start_with(
        name: &str,
        files: &[(&str, &str)],
        env: &[(&str, &str)],
        args: &[&str],
    ) -> Option<Session> {
        let Some(abyss) = find_abyss() else {
            assert!(
                std::env::var_os("APOTH_REQUIRE_SESSION").is_none(),
                "ec-abyss not found (required by APOTH_REQUIRE_SESSION)"
            );
            eprintln!("skipping {name}: ec-abyss not found");
            return None;
        };
        let dir = std::env::temp_dir().join(format!("apaud{name}{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sock")).unwrap();
        std::fs::create_dir_all(dir.join("cfg/eclipse")).unwrap();
        std::fs::create_dir_all(dir.join("home/.config/eclipse")).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(
            dir.join("cfg/eclipse/policy.kdl"),
            "misc { scripted-input #true }\n",
        )
        .unwrap();
        for (rel, body) in files {
            let path = dir.join("home/.config/eclipse").join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
        }
        let abyss = Guard(
            Command::new(abyss)
                .args(["--backend", "headless", "--size", "800x600"])
                .env("XDG_RUNTIME_DIR", &dir)
                .env("ECLIPSE_SOCKET_DIR", dir.join("sock"))
                .env("XDG_CONFIG_HOME", dir.join("cfg"))
                .env_remove("WAYLAND_DISPLAY")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn ec-abyss"),
        );
        let wl = dir.join("wayland-1");
        let t0 = Instant::now();
        while !wl.exists() {
            assert!(
                t0.elapsed() < Duration::from_secs(20),
                "compositor never came up"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        let term = Guard(
            Command::new(env!("CARGO_BIN_EXE_apotheosis"))
                .args(args)
                .env_remove("APOTHEOSIS_SOCKET")
                .env("APOTH_TEST_DUMP", dir.join("dump.txt"))
                .env(
                    "DBUS_SESSION_BUS_ADDRESS",
                    "unix:path=/nonexistent/apoth-test-bus",
                )
                .env("ECLIPSE_SOCKET_DIR", dir.join("sock"))
                .env("XDG_RUNTIME_DIR", &dir)
                .env("WAYLAND_DISPLAY", "wayland-1")
                .env("SHELL", "/bin/sh")
                .env("HOME", dir.join("home"))
                .env("XDG_CACHE_HOME", dir.join("home/.cache"))
                .env("XDG_CONFIG_HOME", dir.join("home/.config"))
                .envs(env.iter().copied())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .expect("spawn apotheosis"),
        );
        let mut s = Session {
            term,
            _abyss: abyss,
            dir,
        };
        // The control socket exists once the first window is up; a GPU-less run exits 69.
        let sock = s.ctl_socket();
        let t0 = Instant::now();
        loop {
            if UnixStream::connect(&sock).is_ok() {
                break;
            }
            if let Ok(Some(st)) = s.term.0.try_wait() {
                if st.code() == Some(69) && std::env::var_os("APOTH_REQUIRE_GPU").is_none() {
                    eprintln!("skipping {name}: no usable GPU");
                    return None;
                }
                panic!("apotheosis exited early: {st}");
            }
            assert!(
                t0.elapsed() < Duration::from_secs(40),
                "the terminal never came up"
            );
            std::thread::sleep(Duration::from_millis(200));
        }
        Some(s)
    }

    /// The visible rows of pane `id` as the io thread last wrote them (`dump.txt`, or
    /// `dump.txt.p<id>` for every pane but the first). Empty when not written yet.
    fn grid_of(&self, first: bool, id: u64) -> String {
        let p = if first {
            self.dir.join("dump.txt")
        } else {
            self.dir.join(format!("dump.txt.p{id}"))
        };
        std::fs::read_to_string(p).unwrap_or_default()
    }

    fn pid(&self) -> u32 {
        self.term.0.id()
    }

    /// `$XDG_RUNTIME_DIR/apotheosis/<pid>.sock`, once it exists.
    fn ctl_socket(&self) -> PathBuf {
        let p = self
            .dir
            .join("apotheosis")
            .join(format!("{}.sock", self.pid()));
        let t0 = Instant::now();
        while !p.exists() {
            assert!(t0.elapsed() < Duration::from_secs(40), "no control socket");
            std::thread::sleep(Duration::from_millis(100));
        }
        p
    }

    /// A client past the `hello` handshake.
    fn client(&self) -> Client {
        let mut c = Client::new(&self.ctl_socket());
        let h = c.call("hello", serde_json::json!({"proto": 1, "client": "test"}));
        assert_eq!(h.pointer("/ok/proto"), Some(&serde_json::json!(1)), "{h}");
        c
    }
}

/// The control socket protocol (T-12): one JSON request per line, one JSON reply.
struct Client {
    s: UnixStream,
    buf: Vec<u8>,
    id: u64,
}

impl Client {
    fn new(path: &Path) -> Client {
        let s = UnixStream::connect(path).expect("connect to the control socket");
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        Client {
            s,
            buf: Vec::new(),
            id: 0,
        }
    }

    fn call(&mut self, method: &str, params: serde_json::Value) -> serde_json::Value {
        self.id += 1;
        let id = self.id;
        let line = serde_json::json!({"id": id, "method": method, "params": params});
        self.s.write_all(format!("{line}\n").as_bytes()).unwrap();
        loop {
            while let Some(n) = self.buf.iter().position(|b| *b == b'\n') {
                let l: Vec<u8> = self.buf.drain(..=n).collect();
                let v: serde_json::Value = serde_json::from_slice(&l).expect("reply is JSON");
                if v.get("id") == Some(&serde_json::json!(id)) {
                    return v;
                }
            }
            let mut b = [0u8; 8192];
            let n = self.s.read(&mut b).expect("reply in time");
            assert!(n > 0, "the instance closed the connection");
            self.buf.extend_from_slice(&b[..n]);
        }
    }
}

fn get(c: &mut Client, key: &str) -> serde_json::Value {
    c.call("config.get", serde_json::json!({ "key": key }))
}

/// CONFIG-11: `kill -USR1` reloads the configuration; it does not end the terminal.
#[test]
fn sigusr1_reloads_the_config_and_keeps_the_terminal() {
    let Some(s) = Session::start("usr1", &[]) else {
        return;
    };
    let mut c = s.client();
    assert_eq!(
        get(&mut c, "cursor.style").get("ok"),
        Some(&serde_json::json!("block")),
        "the default cursor style"
    );
    let cfg = s.dir.join("home/.config/eclipse/apotheosis.kdl");
    std::fs::write(&cfg, "version 1\ncursor {\n    style \"bar\"\n}\n").unwrap();
    let st = Command::new("kill")
        .args(["-USR1", &s.pid().to_string()])
        .status()
        .expect("send SIGUSR1");
    assert!(st.success(), "kill -USR1 failed");
    let t0 = Instant::now();
    loop {
        // The socket reply proves the process is still serving: a terminated terminal
        // closes the connection and `call` panics.
        let v = get(&mut c, "cursor.style");
        if v.get("ok") == Some(&serde_json::json!("bar")) {
            break;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(10),
            "SIGUSR1 did not reload the config: {v}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    // And it stays up for a further request after the reload.
    let v = get(&mut c, "cursor.style");
    assert_eq!(v.get("ok"), Some(&serde_json::json!("bar")), "{v}");
}

/// CONFIG-41: an unusable `$SHELL` does not end the terminal; the pane starts the passwd shell.
#[test]
fn an_unusable_shell_env_still_starts_the_terminal() {
    let Some(s) = Session::start_env("shell", &[], &[("SHELL", "/nonexistent/apoth-sh")]) else {
        return;
    };
    let mut c = s.client();
    let v = get(&mut c, "cursor.style");
    assert_eq!(v.get("ok"), Some(&serde_json::json!("block")), "{v}");
}

/// The pane ids of the first tab, in tree order.
fn tab_panes(c: &mut Client) -> Vec<u64> {
    let t = c.call("tree", serde_json::json!({}));
    t.pointer("/ok/windows/0/tabs/0/panes")
        .and_then(serde_json::Value::as_array)
        .map(|ps| ps.iter().filter_map(|p| p.get("id")?.as_u64()).collect())
        .unwrap_or_default()
}

/// MUX-17: every member of a stack runs and keeps its output, expanded or hidden.
#[test]
fn stack_members_keep_their_output_while_hidden() {
    let layout = r#"layout "st" {
    tab "t" {
        stack "v" active=0 {
            pane { argv "sh" "-c" "echo ONE-OUT; exec sleep 100" }
            pane { argv "sh" "-c" "echo TWO-OUT; exec sleep 100" }
            pane { argv "sh" "-c" "echo THREE-OUT; exec sleep 100" }
        }
    }
}
"#;
    let Some(s) = Session::start_with(
        "stack",
        &[("layouts/st.kdl", layout)],
        &[],
        &["--layout", "st"],
    ) else {
        return;
    };
    let mut c = s.client();
    let ids = tab_panes(&mut c);
    assert_eq!(ids.len(), 3, "three stack members: {ids:?}");
    // The process's first pane is not one of the layout's, so every member has `.p<id>`.
    let want = ["ONE-OUT", "TWO-OUT", "THREE-OUT"];
    let t0 = Instant::now();
    for (i, marker) in want.iter().enumerate() {
        let id = ids[i];
        loop {
            let g = s.grid_of(false, id);
            if g.contains(marker) {
                break;
            }
            assert!(
                t0.elapsed() < Duration::from_secs(15),
                "pane {id} never showed {marker}; grid: {g:?}"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// The directory of the built binaries (`apoth` sits beside `apotheosis`).
fn bin_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_apotheosis"))
        .parent()
        .unwrap()
        .to_owned()
}

/// A marker directory removed on drop.
struct Marks(PathBuf);
impl Drop for Marks {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Poll a file until it holds a number; the value.
fn wait_number(p: &Path, within: Duration) -> usize {
    let t0 = Instant::now();
    loop {
        if let Some(n) = std::fs::read_to_string(p)
            .ok()
            .and_then(|t| t.trim().parse::<usize>().ok())
        {
            return n;
        }
        assert!(t0.elapsed() < within, "{} never got a number", p.display());
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// SCROLLBACKSEARCH-03: a live `scrollback.lines` change reaches a pane that is already running.
/// The pane counts its own scrollback with `apoth get-text` (a pane's own rights; an outside
/// client needs consent for `read-content`) at two points the test marks.
#[test]
fn a_live_scrollback_limit_reaches_a_running_pane() {
    if !bin_dir().join("apoth").is_file() {
        assert!(
            std::env::var_os("APOTH_REQUIRE_SESSION").is_none(),
            "the apoth binary is not built (run the workspace tests)"
        );
        eprintln!("skipping: apoth is not built");
        return;
    }
    let marks = Marks(std::env::temp_dir().join(format!("apaudmarks{}", std::process::id())));
    std::fs::create_dir_all(&marks.0).unwrap();
    let m = marks.0.display();
    let script = format!(
        "seq 1 5000; while [ ! -f {m}/go1 ]; do sleep 0.1; done; sleep 2; \
         apoth get-text --extent scrollback | wc -l > {m}/before; \
         while [ ! -f {m}/go2 ]; do sleep 0.1; done; sleep 2; \
         apoth get-text --extent scrollback | wc -l > {m}/after; exec sleep 100"
    );
    let layout = format!(
        "layout \"sb\" {{\n    tab \"t\" {{\n        pane {{ argv \"sh\" \"-c\" \"{script}\" }}\n    }}\n}}\n"
    );
    let path = std::env::join_paths(std::iter::once(bin_dir()).chain(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    )))
    .unwrap();
    let path = path.to_string_lossy().into_owned();
    let Some(s) = Session::start_with(
        "scrollback",
        &[("layouts/sb.kdl", &layout)],
        &[("PATH", &path)],
        &["--layout", "sb"],
    ) else {
        return;
    };
    std::fs::write(marks.0.join("go1"), "").unwrap();
    let before = wait_number(&marks.0.join("before"), Duration::from_secs(30));
    assert!(before > 1500, "history before the change: {before}");
    // The live path: the user's file changes while the pane runs (`config.set` from outside
    // needs `config-write` consent, which a test client does not have).
    std::fs::write(
        s.dir.join("home/.config/eclipse/apotheosis.kdl"),
        "version 1\nscrollback {\n    lines 100\n}\n",
    )
    .unwrap();
    std::fs::write(marks.0.join("go2"), "").unwrap();
    let after = wait_number(&marks.0.join("after"), Duration::from_secs(30));
    // Eviction is by whole pages, so the history falls to about one page, not to 100 lines.
    assert!(
        after < before / 2,
        "the running pane kept {after} of {before} history rows"
    );
}

/// True when the compositor shows a Apotheosis window whose title contains `needle` within
/// `within_ms` (`ec-ctl wait window` polls the window list the abyss keeps).
fn window_title_shows(s: &Session, needle: &str, within_ms: u64) -> bool {
    Command::new("ec-ctl")
        .args([
            "wait",
            "window",
            "--app-id",
            "org.eclipseos.Apotheosis",
            "--title",
            needle,
            "--timeout",
            &within_ms.to_string(),
        ])
        .env("XDG_RUNTIME_DIR", &s.dir)
        .env("ECLIPSE_SOCKET_DIR", s.dir.join("sock"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|st| st.success())
}

/// A layout whose one pane runs `script` (KDL-escaped: backslashes are doubled).
fn one_pane_layout(name: &str, script: &str) -> String {
    let argv = script.replace('\\', "\\\\");
    format!(
        "layout \"{name}\" {{\n    tab \"t\" {{\n        pane {{ argv \"sh\" \"-c\" \"{argv}\" }}\n    }}\n}}\n"
    )
}

/// UI-07: a SetUserVar that a `window.title` template reads refreshes the window title at once.
#[test]
fn a_user_var_refreshes_the_window_title_template() {
    let cfg = "window { title \"W:{title}{if var.x}+Y{else}+N{end}\" }\n";
    let script = "sleep 1; printf '\\033]1337;SetUserVar=x=MQ==\\007'; exec sleep 100";
    let layout = one_pane_layout("uv", script);
    let Some(s) = Session::start_with(
        "uservar",
        &[("apotheosis.kdl", cfg), ("layouts/uv.kdl", &layout)],
        &[],
        &["--layout", "uv"],
    ) else {
        return;
    };
    assert!(
        window_title_shows(&s, "W:", 8000),
        "the title template did not render"
    );
    assert!(
        window_title_shows(&s, "+Y", 6000),
        "SetUserVar alone did not refresh the title template"
    );
}

/// SHELLINTEGRATION-16: SetUserVar and OSC 2 in one write both reach the title (no stale title).
#[test]
fn a_user_var_and_a_title_in_one_write_both_reach_the_window_title() {
    let cfg = "window { title \"W:{title}{if var.x}+Y{else}+N{end}\" }\n";
    let script =
        "sleep 1; printf '\\033]1337;SetUserVar=x=MQ==\\007\\033]2;tt\\007'; exec sleep 100";
    let layout = one_pane_layout("uvt", script);
    let Some(s) = Session::start_with(
        "uvtitle",
        &[("apotheosis.kdl", cfg), ("layouts/uvt.kdl", &layout)],
        &[],
        &["--layout", "uvt"],
    ) else {
        return;
    };
    assert!(
        window_title_shows(&s, "W:tt+Y", 8000),
        "SetUserVar and OSC 2 in one write left a stale window title"
    );
}
