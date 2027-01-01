// SPDX-License-Identifier: AGPL-3.0-only
//! Text that leaves a pane: `pipe`, `capture`, `scrollback.save` and the `block.*` output and
//! command actions (T-13 §4 and §10, AUTOMATION-08, SCROLLBACKSEARCH-31).
//!
//! The text is read on the render thread under the term lock (that thread owns the selection
//! and the term), capped at [`TEXT_BUDGET`], and comes back to main as `NavMsg::Taken`. Main
//! then runs the sink: the clipboard, a private file, a command's stdin, or a viewer in a new
//! tab. No shell runs: argv is exec'd as given, and `{file}` is an exact argument match.
//! Nothing here logs text; sizes, counts and sink kinds only.

use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use apoth_action::Argv;
use apoth_action::enums::{CaptureDest, Source};
use apoth_grid::screen::Screen;
use apoth_proto::params::Extent;
use apoth_term::Term;

use super::App;
use super::clip;
use crate::ctl::path::{ensure_dir, socket_dir};
use crate::ctl::text::{pane_text, rows_text};
use crate::view::{Copied, CopyTarget, ViewCmd};

/// The argument a viewer command uses for the private file's path.
pub(crate) const FILE_TOKEN: &str = "{file}";

/// Longest path a text sink writes to (PATH_MAX, as the `open` targets are held to).
const MAX_PATH: usize = 4096;

/// Where the text is read from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextSource {
    /// The visible screen.
    Visible,
    /// The whole pane: scrollback and screen.
    Scrollback,
    /// The view's selection (empty when there is none).
    Selection,
    /// The output of the newest command block that has output.
    LastOutput,
    /// The command line of the newest command block that has one (memory only, T-13 §1).
    LastCommand,
}

impl TextSource {
    /// The action grammar's source.
    pub(crate) fn of(s: Source) -> TextSource {
        match s {
            Source::Visible => TextSource::Visible,
            Source::Scrollback => TextSource::Scrollback,
            Source::Selection => TextSource::Selection,
            Source::LastCommandOutput => TextSource::LastOutput,
        }
    }
}

/// Where the text goes once main has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TextSink {
    /// The clipboard or primary selection (`clipboard` class).
    Clipboard(CopyTarget),
    /// A private file at an absolute path, replaced atomically.
    File(PathBuf),
    /// A command run in `cwd` with the text on its stdin; its output is discarded.
    Command {
        argv: Vec<String>,
        cwd: Option<PathBuf>,
    },
    /// A viewer (pager or editor) in a new tab, reading the text from a private file.
    Viewer(Vec<String>),
}

/// Rows `[start, end)` of the newest command block that has output (T-13 §1): from its
/// output mark to its end mark, or to the newest row while the command runs. An end mark
/// past column 0 means its row holds output, so that row is included. `None` when no block
/// has output or its rows have been evicted.
pub(crate) fn last_output_rows(t: &Term) -> Option<(usize, usize)> {
    let g = t.grid();
    let last = g.history_rows() + g.rows();
    let b = t.blocks().iter().rev().find(|b| b.output.is_some())?;
    let (start, _) = g.pin_abs(b.output.as_ref()?)?;
    let end = match b.end.as_ref().and_then(|p| g.pin_abs(p)) {
        Some((row, col)) if col > 0 => row + 1,
        Some((row, _)) => row,
        None => last,
    };
    let end = end.min(last);
    Some((start.min(end), end))
}

/// The text `src` names, cut to `budget`, and whether it was cut. `selection` is the view's
/// selected text. `None` when the source names a command block the store does not hold.
pub(crate) fn source_text(
    t: &Term,
    src: TextSource,
    selection: &str,
    budget: usize,
) -> Option<(String, bool)> {
    let g: &Screen = t.grid();
    match src {
        TextSource::Visible => Some(pane_text(g, Extent::Screen, true, budget)),
        TextSource::Scrollback => Some(pane_text(g, Extent::All, true, budget)),
        TextSource::Selection => Some(keep_newest(selection, budget)),
        TextSource::LastOutput => {
            let (from, to) = last_output_rows(t)?;
            Some(rows_text(g, from, to, true, budget))
        }
        TextSource::LastCommand => {
            let line = t.blocks().iter().rev().find_map(|b| b.cmdline.as_deref())?;
            Some((clip(line, budget).to_owned(), line.len() > budget))
        }
    }
}

/// The newest `budget` bytes of `s`, on a character boundary.
fn keep_newest(s: &str, budget: usize) -> (String, bool) {
    if s.len() <= budget {
        return (s.to_owned(), false);
    }
    let mut cut = s.len() - budget;
    while !s.is_char_boundary(cut) {
        cut += 1;
    }
    (s[cut..].to_owned(), true)
}

/// Write `bytes` to `path` as a private file: a new temp file in the same directory (0600),
/// fsynced, then renamed over `path`, so a reader sees the old or the new file, never a part.
/// The path must be absolute; a temp file left by a crash is replaced.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> Result<(), &'static str> {
    if !path.is_absolute() || path.as_os_str().len() > MAX_PATH {
        return Err("the path must be absolute");
    }
    let dir = path.parent().ok_or("the path has no directory")?;
    let name = path.file_name().ok_or("the path has no file name")?;
    let mut tmp_name = OsString::from(".");
    tmp_name.push(name);
    tmp_name.push(format!(".{}.tmp", std::process::id()));
    let tmp = dir.join(tmp_name);
    let _ = std::fs::remove_file(&tmp);
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|_| "cannot create the file")?;
    let written = f.write_all(bytes).and_then(|()| f.sync_all());
    drop(f);
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return Err("cannot write the file");
    }
    std::fs::rename(&tmp, path).map_err(|_| {
        let _ = std::fs::remove_file(&tmp);
        "cannot replace the file"
    })
}

/// A new private file in `dir` (0600, unique name) holding `bytes`; its path.
pub(crate) fn private_file_in(dir: &Path, bytes: &[u8]) -> Result<PathBuf, &'static str> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let path = dir.join(format!("text-{}-{nanos}.txt", std::process::id()));
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .map_err(|_| "cannot create the viewer file")?;
    f.write_all(bytes)
        .and_then(|()| f.sync_all())
        .map_err(|_| "cannot write the viewer file")?;
    Ok(path)
}

/// A viewer command with `file` in place of every `{file}` argument; with none, the file is
/// appended as the last argument. Exact argument matches only: nothing is interpolated.
pub(crate) fn viewer_argv(argv: &[String], file: &Path) -> Vec<String> {
    let f = file.to_string_lossy().into_owned();
    let named = argv.iter().any(|a| a == FILE_TOKEN);
    let mut out: Vec<String> = argv
        .iter()
        .map(|a| {
            if a == FILE_TOKEN {
                f.clone()
            } else {
                a.clone()
            }
        })
        .collect();
    if !named {
        out.push(f);
    }
    out
}

/// The argv an environment variable names (`PAGER`, `VISUAL`, ...), split on ASCII
/// whitespace. `None` when unset, blank, or quoted or escaped: those need a shell, which is
/// never run.
pub(crate) fn parse_env_argv(value: &str) -> Option<Vec<String>> {
    if value.contains(['\'', '"', '\\']) {
        return None;
    }
    let argv: Vec<String> = value.split_ascii_whitespace().map(str::to_owned).collect();
    (!argv.is_empty()).then_some(argv)
}

/// [`parse_env_argv`] of the environment variable `var`.
pub(crate) fn env_argv(var: &str) -> Option<Vec<String>> {
    parse_env_argv(&std::env::var(var).ok()?)
}

/// The private directory viewer files go in (the socket directory: 0700, owned by us).
fn private_dir() -> Option<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let dir = socket_dir(runtime.as_deref())?;
    ensure_dir(&dir).ok()?;
    Some(dir)
}

/// Run `program args` in `cwd` with the terminal's environment less the activation variables,
/// output discarded, and `stdin` (when given) written to its stdin by a thread of its own, so a
/// child that never reads cannot hold the caller. The child is reaped on that thread. Exec'd as
/// given: no shell (AUTOMATION-08).
fn run_command(program: &str, args: &[String], cwd: Option<&Path>, stdin: Option<String>) {
    let mut c = std::process::Command::new(program);
    c.args(args)
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env_remove("XDG_ACTIVATION_TOKEN")
        .env_remove("DESKTOP_STARTUP_ID");
    if let Some(d) = cwd {
        c.current_dir(d);
    }
    match c.spawn() {
        Ok(mut child) => {
            let feed = stdin.map(|text| (child.stdin.take(), text));
            let _ = std::thread::Builder::new()
                .name("apoth-pipe".into())
                .spawn(move || {
                    if let Some((Some(mut pipe), text)) = feed {
                        let _ = pipe.write_all(text.as_bytes());
                    }
                    let _ = child.wait();
                });
        }
        Err(e) => tracing::warn!(error = %e.kind(), "command did not start"),
    }
}

impl App {
    /// Read the text of `source` from the focused pane; main runs `sink` on it later.
    pub(super) fn take_text(&mut self, source: TextSource, sink: TextSink) {
        self.view(ViewCmd::Take { source, sink });
    }

    /// Main's half of a take: run the sink on the text. Text is never logged.
    pub(super) fn on_taken(&mut self, sink: TextSink, text: String, cut: bool) {
        tracing::debug!(bytes = text.len(), cut, "text taken");
        match sink {
            TextSink::Clipboard(target) => {
                if !text.is_empty() {
                    self.on_copied(Copied { target, text });
                }
            }
            TextSink::File(path) => {
                if let Err(reason) = write_private(&path, text.as_bytes()) {
                    tracing::info!(reason, "text not written");
                }
            }
            TextSink::Command { argv, cwd } => self.spawn_command(argv, cwd, Some(text)),
            TextSink::Viewer(argv) => self.open_viewer(&argv, &text),
        }
    }

    /// Start `argv` on a worker with `cwd` and, when given, `stdin` text on its stdin (fed
    /// by a thread of its own, so a child that never reads cannot hold the pool). Its output
    /// is discarded and it is reaped. The environment is the terminal's own, less the
    /// variables the panes set themselves.
    pub(super) fn spawn_command(
        &mut self,
        argv: Vec<String>,
        cwd: Option<PathBuf>,
        stdin: Option<String>,
    ) {
        let Some(program) = argv.first().cloned() else {
            tracing::info!("command has no program");
            return;
        };
        let args: Vec<String> = argv[1..].to_vec();
        let job = move || run_command(&program, &args, cwd.as_deref(), stdin);
        if self.workers.submit(Box::new(job)).is_err() {
            tracing::warn!("worker queue full: command dropped");
        }
    }

    /// Show `text` in a viewer: a private file, then `argv` in a new tab of the focused pane's
    /// directory. The file stays in the runtime directory (0600) until logout.
    fn open_viewer(&mut self, argv: &[String], text: &str) {
        let Some(dir) = private_dir() else {
            tracing::info!("no private directory for the viewer");
            return;
        };
        let file = match private_file_in(&dir, text.as_bytes()) {
            Ok(f) => f,
            Err(reason) => {
                tracing::info!(reason, "viewer not started");
                return;
            }
        };
        let argv = viewer_argv(argv, &file);
        let _ = self.new_tab_with(Some(argv), None, Vec::new());
    }

    /// `pipe {source, argv}`: the source's text on the argv command's stdin.
    pub(super) fn pipe_action(&mut self, source: Source, argv: &Argv) {
        let Some(argv) = self.expand_argv(argv).filter(|a| !a.is_empty()) else {
            tracing::info!("pipe: no command");
            return;
        };
        let cwd = self.inherited_cwd();
        self.take_text(TextSource::of(source), TextSink::Command { argv, cwd });
    }

    /// `capture {source, dest, path, argv}` (T-13 §10). Each destination takes exactly its
    /// own argument: a path for a file, an argv for a command, and an optional viewer argv
    /// for the pager or editor (`PAGER` or `EDITOR` otherwise).
    pub(super) fn capture_action(
        &mut self,
        source: Source,
        dest: CaptureDest,
        path: Option<String>,
        argv: Option<&Argv>,
    ) {
        let src = TextSource::of(source);
        let expanded = match argv {
            Some(a) => match self.expand_argv(a).filter(|v| !v.is_empty()) {
                Some(v) => Some(v),
                None => {
                    tracing::info!("capture: no command");
                    return;
                }
            },
            None => None,
        };
        let sink = match dest {
            CaptureDest::Clipboard if path.is_none() && expanded.is_none() => {
                TextSink::Clipboard(CopyTarget::Clipboard)
            }
            CaptureDest::File if expanded.is_none() => match path.map(PathBuf::from) {
                Some(p) if p.is_absolute() => TextSink::File(p),
                _ => {
                    tracing::info!("capture: file needs an absolute path");
                    return;
                }
            },
            CaptureDest::Command if path.is_none() => match expanded {
                Some(argv) => TextSink::Command {
                    argv,
                    cwd: self.inherited_cwd(),
                },
                None => {
                    tracing::info!("capture: command destination needs an argv");
                    return;
                }
            },
            CaptureDest::Pager | CaptureDest::Editor if path.is_none() => {
                let var = if dest == CaptureDest::Pager {
                    "PAGER"
                } else {
                    "EDITOR"
                };
                match expanded.or_else(|| env_argv(var)) {
                    Some(argv) => TextSink::Viewer(argv),
                    None => {
                        tracing::info!(var, "capture: no viewer");
                        return;
                    }
                }
            }
            _ => {
                tracing::info!(dest = dest.as_str(), "capture: arguments do not fit");
                return;
            }
        };
        self.take_text(src, sink);
    }

    /// `scrollback.save {path}`: the whole pane's text to a private file.
    pub(super) fn scrollback_save(&mut self, path: &str) {
        let p = PathBuf::from(path);
        if !p.is_absolute() {
            tracing::info!("scrollback.save needs an absolute path");
            return;
        }
        self.take_text(TextSource::Scrollback, TextSink::File(p));
    }

    /// `block.copy-output`, `block.pipe-output` and `block.open-output` (T-13 §4): the last
    /// command block's output, to the clipboard, a command, or a viewer.
    pub(super) fn block_output_to(&mut self, sink: TextSink) {
        self.take_text(TextSource::LastOutput, sink);
    }

    /// `block.pipe-output {argv}`: the last command block's output on an argv command's stdin.
    pub(super) fn block_pipe_output(&mut self, argv: &Argv) {
        let Some(argv) = self.expand_argv(argv).filter(|v| !v.is_empty()) else {
            tracing::info!("block.pipe-output: no command");
            return;
        };
        let cwd = self.inherited_cwd();
        self.block_output_to(TextSink::Command { argv, cwd });
    }

    /// `block.open-output {argv}`: the last command block's output in a viewer; `PAGER` when
    /// no argv is given.
    pub(super) fn block_open_output(&mut self, argv: Option<&Argv>) {
        let argv = match argv {
            Some(a) => match self.expand_argv(a).filter(|v| !v.is_empty()) {
                Some(v) => v,
                None => {
                    tracing::info!("block.open-output: no viewer");
                    return;
                }
            },
            None => match env_argv("PAGER") {
                Some(v) => v,
                None => {
                    tracing::info!("block.open-output: PAGER is not set");
                    return;
                }
            },
        };
        self.block_output_to(TextSink::Viewer(argv));
    }

    /// `block.copy-command`: the last command block's command line to the clipboard.
    pub(super) fn block_copy_command(&mut self) {
        self.take_text(
            TextSource::LastCommand,
            TextSink::Clipboard(CopyTarget::Clipboard),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ctl::text::TEXT_BUDGET;
    use apoth_term::{Term, TermConfig};
    use std::time::Instant;

    fn term(rows: usize, bytes: &[u8]) -> Term {
        let mut t = Term::new(TermConfig {
            rows,
            cols: 20,
            ..TermConfig::default()
        });
        t.feed(bytes, Instant::now());
        t
    }

    /// A shell-integrated session: one command with output. The Enter echo (CRLF) comes before
    /// `C`, as a shell's preexec hook runs after it, and `D` comes before the next prompt.
    fn with_block(output_end_newline: bool) -> Term {
        let mut s = Vec::new();
        s.extend_from_slice(b"\x1b]133;A\x07$ \x1b]133;B\x07ls -la\r\n\x1b]133;C\x07");
        s.extend_from_slice(b"alpha\r\nbeta");
        if output_end_newline {
            s.extend_from_slice(b"\r\n");
        }
        s.extend_from_slice(b"\x1b]133;D;0\x07");
        if output_end_newline {
            s.extend_from_slice(b"\x1b]133;A\x07$ ");
        }
        term(8, &s)
    }

    #[test]
    fn last_output_is_the_rows_between_the_marks() {
        let t = with_block(true);
        let (a, b) = last_output_rows(&t).expect("a block with output");
        let (text, cut) = source_text(&t, TextSource::LastOutput, "", TEXT_BUDGET).unwrap();
        assert!(!cut);
        assert_eq!(text, "alpha\nbeta\n", "rows {a}..{b}");
    }

    #[test]
    fn output_without_a_final_newline_keeps_its_last_row() {
        let t = with_block(false);
        let (text, _) = source_text(&t, TextSource::LastOutput, "", TEXT_BUDGET).unwrap();
        assert_eq!(text, "alpha\nbeta\n");
    }

    #[test]
    fn a_running_command_reads_to_the_newest_row() {
        let mut s = Vec::new();
        s.extend_from_slice(b"\x1b]133;A\x07$ \x1b]133;B\x07yes\r\n\x1b]133;C\x07");
        s.extend_from_slice(b"y\r\ny");
        let t = term(8, &s);
        let (text, _) = source_text(&t, TextSource::LastOutput, "", TEXT_BUDGET).unwrap();
        assert_eq!(text, "y\ny\n");
    }

    #[test]
    fn no_block_means_no_output_and_no_command() {
        let t = term(4, b"plain text\r\n");
        assert!(last_output_rows(&t).is_none());
        assert!(source_text(&t, TextSource::LastOutput, "", 99).is_none());
        assert!(source_text(&t, TextSource::LastCommand, "", 99).is_none());
    }

    #[test]
    fn the_command_line_is_taken_from_the_block() {
        let mut s = Vec::new();
        s.extend_from_slice(b"\x1b]133;A\x07$ \x1b]133;B\x07\x1b]133;C;cmdline=ls\x07");
        s.extend_from_slice(b"\r\nout\x1b]133;D;0\x07");
        let t = term(6, &s);
        let (text, cut) = source_text(&t, TextSource::LastCommand, "", 99).unwrap();
        assert_eq!(text, "ls");
        assert!(!cut);
    }

    #[test]
    fn selection_source_keeps_the_newest_bytes() {
        let t = term(2, b"x");
        assert_eq!(
            source_text(&t, TextSource::Selection, "hello", 10),
            Some(("hello".to_owned(), false))
        );
        assert_eq!(
            source_text(&t, TextSource::Selection, "hello", 3),
            Some(("llo".to_owned(), true))
        );
        // A cut never splits a character.
        assert_eq!(keep_newest("aé", 2), ("é".to_owned(), true));
    }

    #[test]
    fn visible_and_scrollback_sources_read_the_grid() {
        let t = term(2, b"one\r\ntwo\r\nthree");
        let (vis, _) = source_text(&t, TextSource::Visible, "", TEXT_BUDGET).unwrap();
        assert_eq!(vis, "two\nthree\n");
        let (all, _) = source_text(&t, TextSource::Scrollback, "", TEXT_BUDGET).unwrap();
        assert_eq!(all, "one\ntwo\nthree\n");
    }

    #[test]
    fn source_mapping_covers_the_grammar() {
        assert_eq!(TextSource::of(Source::Visible), TextSource::Visible);
        assert_eq!(TextSource::of(Source::Scrollback), TextSource::Scrollback);
        assert_eq!(TextSource::of(Source::Selection), TextSource::Selection);
        assert_eq!(
            TextSource::of(Source::LastCommandOutput),
            TextSource::LastOutput
        );
    }

    #[test]
    fn viewer_argv_names_the_file_or_appends_it() {
        let f = Path::new("/run/u/apotheosis/text-1.txt");
        let named = viewer_argv(&["less".into(), "-R".into(), "{file}".into()], f);
        assert_eq!(named, ["less", "-R", "/run/u/apotheosis/text-1.txt"]);
        let appended = viewer_argv(&["less".into(), "-R".into()], f);
        assert_eq!(appended, ["less", "-R", "/run/u/apotheosis/text-1.txt"]);
        // Only an exact argument is replaced.
        let kept = viewer_argv(&["x={file}".into()], f);
        assert_eq!(kept, ["x={file}", "/run/u/apotheosis/text-1.txt"]);
    }

    #[test]
    fn env_argv_refuses_quoting_and_blanks() {
        assert_eq!(
            parse_env_argv("less  -R"),
            Some(vec!["less".into(), "-R".into()])
        );
        assert_eq!(parse_env_argv("   "), None);
        assert_eq!(parse_env_argv("sh -c 'x'"), None);
        assert_eq!(parse_env_argv("a\\b"), None);
    }

    #[test]
    fn a_pipe_delivers_its_text_on_the_command_stdin() {
        // AUTOMATION-08 pipeline: the text reaches a real child's stdin, and the path reaches
        // it as one positional argument, never re-split or interpolated.
        let dir = std::env::temp_dir().join(format!("apoth-pipe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("out with spaces");
        let args = vec![
            "-c".to_owned(),
            "cat > \"$1\"".to_owned(),
            "sh".to_owned(),
            out.to_string_lossy().into_owned(),
        ];
        let text = "first line\nsecond line\n";
        run_command("sh", &args, Some(dir.as_path()), Some(text.to_owned()));
        let deadline = Instant::now() + std::time::Duration::from_secs(20);
        loop {
            if std::fs::read_to_string(&out).is_ok_and(|s| s == text) {
                break;
            }
            assert!(Instant::now() < deadline, "the command never got the text");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn private_writes_are_0600_and_replace_atomically() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("apoth-take-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("out.txt");
        write_private(&target, b"first").unwrap();
        write_private(&target, b"second").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"second");
        let mode = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().collect();
        assert_eq!(left.len(), 1, "no temp file is left behind");
        let p = private_file_in(&dir, b"viewer").unwrap();
        let mode = std::fs::metadata(&p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(std::fs::read(&p).unwrap(), b"viewer");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn private_writes_refuse_relative_paths() {
        assert!(write_private(Path::new("out.txt"), b"x").is_err());
        assert!(write_private(Path::new("/"), b"x").is_err());
    }
}
