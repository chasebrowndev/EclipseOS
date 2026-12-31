// SPDX-License-Identifier: AGPL-3.0-only
//! The command table: the one description of every `ec-ctl` verb.
//!
//! `ec-ctl help`, `--help`, `help --json` and `docs/EC-CTL.md` are all
//! rendered from [`COMMANDS`], and `main` refuses a command that is not in it
//! or a global flag its row does not list. To add a verb, add a row and its
//! arm in `parse`; then regenerate the doc:
//! `UPDATE_EC_CTL_DOC=1 cargo test -p ec-ctl`.

use std::fmt::Write as _;

use serde_json::{json, Value};

pub struct Flag {
    pub name: &'static str,
    /// Placeholder of the flag's value; `None` for a switch.
    pub value: Option<&'static str>,
    pub doc: &'static str,
}

const fn switch(name: &'static str, doc: &'static str) -> Flag {
    Flag {
        name,
        value: None,
        doc,
    }
}

const fn valued(name: &'static str, value: &'static str, doc: &'static str) -> Flag {
    Flag {
        name,
        value: Some(value),
        doc,
    }
}

pub struct Cmd {
    /// The words that select the command; `*` is a positional before a subverb.
    pub path: &'static [&'static str],
    /// Other spellings that select it.
    pub aliases: &'static [&'static [&'static str]],
    /// The full invocation, after `ec-ctl`.
    pub usage: &'static str,
    pub summary: &'static str,
    pub details: &'static str,
    /// Flags beyond [`GLOBAL_FLAGS`].
    pub flags: &'static [Flag],
    pub examples: &'static [&'static str],
    /// Whether it can change anything (session, files or a process).
    pub mutates: bool,
    /// What exit 1 means beyond "refused or failed".
    pub exit_1: &'static str,
    /// The program that runs this command instead of ec-ctl; empty for none.
    pub forward: &'static str,
}

/// The Settings app's command-line half.
pub const SETTINGS: &str = "ec-settingsctl";
/// The secrets broker's owner CLI.
pub const SECRET: &str = "ec-secret";

/// Accepted by every command.
pub const GLOBAL_FLAGS: &[Flag] = &[
    switch(
        "--json",
        "machine-readable output; errors become {\"ok\":false,\"error\":\"...\"} on stdout",
    ),
    valued(
        "--socket",
        "PATH",
        "control socket to use instead of the session's",
    ),
    switch("--help", "show help for the command and run nothing (also -h)"),
];

const DRY_RUN: Flag = switch(
    "--dry-run",
    "report what would happen and write nothing; exit 1 if the result would be invalid",
);
const FILE: Flag = valued("--file", "abyss|policy", "only this config file");
const PHYSICAL: Flag = switch(
    "--physical",
    "coordinates are output frame pixels (as in a screenshot), not logical pixels",
);
const OUTPUT: Flag = valued(
    "--output",
    "NAME",
    "with --physical: which output's frame (default: the focused one)",
);
const ALL_AGENTS: Flag = switch("--all", "every agent, instead of one ID");

const NONE: Cmd = Cmd {
    path: &[],
    aliases: &[],
    usage: "",
    summary: "",
    details: "",
    flags: &[],
    examples: &[],
    mutates: false,
    exit_1: "",
    forward: "",
};

pub static COMMANDS: &[Cmd] = &[
    Cmd {
        path: &["outputs"],
        usage: "outputs [--all]",
        summary: "list outputs (monitors): id, name, mode, scale, state",
        details: "`--json` adds modes, position, transform and overscan.",
        flags: &[switch("--all", "include virtual outputs")],
        examples: &["outputs --json"],
        ..NONE
    },
    Cmd {
        path: &["workspaces"],
        usage: "workspaces",
        summary: "list workspaces",
        examples: &["workspaces"],
        ..NONE
    },
    Cmd {
        path: &["windows"],
        usage: "windows",
        summary: "list windows: handle, workspace, app-id, trust, title",
        details: "Windows on each output's active workspace, plus minimized ones.",
        examples: &["windows --json"],
        ..NONE
    },
    Cmd {
        path: &["focused"],
        usage: "focused",
        summary: "the focused window, per seat",
        examples: &["focused"],
        ..NONE
    },
    Cmd {
        path: &["metrics"],
        usage: "metrics",
        summary: "frame timing and counters",
        examples: &["metrics"],
        ..NONE
    },
    Cmd {
        path: &["graphics"],
        usage: "graphics",
        summary: "graphics profile in force, the one recommended for this PC, and why",
        examples: &["graphics"],
        ..NONE
    },
    Cmd {
        path: &["theme"],
        usage: "theme",
        summary: "the effective colour scheme, theme name and seed colours",
        examples: &["theme"],
        ..NONE
    },
    Cmd {
        path: &["dump"],
        usage: "dump",
        summary: "the whole compositor state, as JSON",
        examples: &["dump"],
        ..NONE
    },
    Cmd {
        path: &["watch"],
        usage: "watch [EVENT...]",
        summary: "stream events, one JSON object per line, until interrupted",
        examples: &["watch window focus"],
        ..NONE
    },
    Cmd {
        path: &["focus"],
        usage: "focus HANDLE",
        summary: "focus a window",
        examples: &["focus 7"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["close"],
        usage: "close HANDLE",
        summary: "ask a window to close",
        examples: &["close 7"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["float"],
        usage: "float HANDLE on|off",
        summary: "set a window floating or tiled",
        examples: &["float 7 on"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["move"],
        usage: "move HANDLE N",
        summary: "move a window to workspace N",
        examples: &["move 7 2"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["workspace"],
        usage: "workspace N",
        summary: "switch to workspace N",
        examples: &["workspace 2"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["desktops"],
        usage: "desktops",
        summary: "the desktop grid: shape, active desktop, window counts",
        examples: &["desktops"],
        ..NONE
    },
    Cmd {
        path: &["desktop"],
        usage: "desktop left|right|up|down",
        summary: "step along the desktop grid (mode \"de\" only)",
        examples: &["desktop left"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["menu"],
        usage: "menu HANDLE X Y",
        summary: "open a window's menu at X Y (mode \"de\" only; works on a minimized window)",
        examples: &["menu 7 100 200"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["preview"],
        usage: "preview HANDLE X Y W H",
        summary: "show a window's hover preview beside the rectangle (mode \"de\" only)",
        examples: &["preview 7 100 770 120 30"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["preview-hide"],
        usage: "preview-hide",
        summary: "take the hover preview down",
        examples: &["preview-hide"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["thumbs"],
        usage: "thumbs HANDLE X Y W H [dim D] [HANDLE X Y W H [dim D]...] [clip X Y W H]",
        summary: "show live window thumbnails, each fitted into its slot (mode \"de\" only)",
        details: "D is 0 to 1. Thumbnails are cut to the clip rectangle.",
        examples: &["thumbs 7 0 0 200 120 dim 0.5 clip 0 0 800 600"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["thumbs-hide"],
        usage: "thumbs-hide",
        summary: "take the group thumbnails down",
        examples: &["thumbs-hide"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["output", "*", "set"],
        usage: "output ID set KEY=VALUE [KEY=VALUE...]",
        summary: "change an output's scale, mode, transform, position, enabled or vrr",
        details: "ID is the numeric id or the connector name from `ec-ctl outputs`. Keys: \
                  scale=N (0 to 10], mode=WxH@R (R in Hz or mHz; one of the output's modes), \
                  transform=normal|90|180|270|flipped|flipped-90|flipped-180|flipped-270, \
                  position=X,Y (logical pixels), enabled=on|off, vrr=on|off. All pairs are \
                  checked before any is applied. There is no --dry-run. Not written to \
                  abyss.kdl, but everything except vrr IS remembered in \
                  ~/.local/state/eclipse/outputs.kdl and returns at the next login with the \
                  same set of monitors; an `output` rule in abyss.kdl overrides it.",
        examples: &[
            "output eDP-1 set scale=1.5",
            "output 1 set mode=2880x1920@120 position=0,0 vrr=on",
        ],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["output", "*", "overscan"],
        usage: "output ID overscan N|top=N,bottom=N,left=N,right=N",
        summary: "set overscan compensation in pixels",
        details: "ID is the numeric id or connector name. Omitted edges are 0. Remembered per \
                  panel unless abyss.kdl sets this output's overscan.",
        examples: &["output HDMI-A-1 overscan top=20,left=10"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["output", "*", "calibrate"],
        usage: "output ID calibrate [start|commit|cancel]",
        summary: "drive the on-screen overscan calibration",
        details: "ID is the numeric id or connector name. Default action: start.",
        examples: &["output HDMI-A-1 calibrate", "output HDMI-A-1 calibrate commit"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["agents"],
        usage: "agents",
        summary: "live agents, their state and grants",
        examples: &["agents"],
        ..NONE
    },
    Cmd {
        path: &["agent", "pause"],
        usage: "agent pause ID|--all",
        summary: "pause an agent (owner uid only)",
        flags: &[ALL_AGENTS],
        examples: &["agent pause 3", "agent pause --all"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["agent", "resume"],
        usage: "agent resume ID|--all",
        summary: "resume a paused agent (owner uid only)",
        flags: &[ALL_AGENTS],
        examples: &["agent resume --all"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["agent", "terminate"],
        usage: "agent terminate ID",
        summary: "terminate an agent (owner uid only)",
        examples: &["agent terminate 3"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["agent", "revoke"],
        usage: "agent revoke ID",
        summary: "revoke an agent's grants (owner uid only)",
        examples: &["agent revoke 3"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["agent", "install"],
        usage: "agent install DIR",
        summary: "review and install an agent package (decided in a compositor modal)",
        examples: &["agent install ./my-agent"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["addons"],
        usage: "addons",
        summary: "installed add-ons and the hooks they turn on",
        examples: &["addons"],
        ..NONE
    },
    Cmd {
        path: &["secrets", "unlock"],
        usage: "secrets unlock",
        summary: "open the compositor-drawn secrets unlock prompt",
        details: "The human answers it on screen; no passphrase passes through ec-ctl.",
        examples: &["secrets unlock"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["reload"],
        usage: "reload",
        summary: "re-read the config files",
        examples: &["reload"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["open-power"],
        usage: "open-power",
        summary: "open the taskbar's power drawer",
        examples: &["open-power"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["lock"],
        usage: "lock [--status]",
        summary: "lock the session (runs idle.lock-command; there is no unlock)",
        details: "`--status` (or `status`) only reports locked, pending and locker_alive.",
        flags: &[switch("--status", "report the lock state and lock nothing")],
        examples: &["lock --status", "lock"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["nightlight"],
        usage: "nightlight on|off",
        summary: "set night-light.enabled",
        details: "Schedule and temperature are `ec-ctl set night-light.*`.",
        flags: &[DRY_RUN],
        examples: &["nightlight on"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["click"],
        usage: "click X Y [left|right|middle] [COUNT]",
        summary: "scripted click (needs misc.scripted-input in policy.kdl)",
        flags: &[PHYSICAL, OUTPUT],
        examples: &["click 100 200", "click 100 200 right --physical --output eDP-1"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["scroll"],
        usage: "scroll X Y DX DY",
        summary: "scripted scroll (needs misc.scripted-input)",
        flags: &[PHYSICAL, OUTPUT],
        examples: &["scroll 100 200 0 -3"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["drag"],
        usage: "drag X1 Y1 X2 Y2 [left|right|middle] [ctrl|alt|shift|logo...] [--steps N] [--hold-ms MS]",
        summary: "scripted drag (needs misc.scripted-input)",
        details: "Modifiers are held throughout.",
        flags: &[
            valued("--steps", "N", "number of motion steps"),
            valued("--hold-ms", "MS", "keep the button down this long at the end"),
            PHYSICAL,
            OUTPUT,
        ],
        examples: &["drag 10 10 300 200 --steps 20"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["type"],
        usage: "type [--] TEXT...",
        summary: "scripted typing (needs misc.scripted-input)",
        details: "Words are joined with spaces. Everything from the first word of TEXT on is \
                  typed as is, flags included; write `--` first to type text that starts with \
                  a flag such as `--json` or `--help`.",
        examples: &["type hello world", "type -- --json"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["key"],
        usage: "key NAME [ctrl|alt|shift|logo...] | key --down|--up NAME [MOD...] [--timeout MS]",
        summary: "scripted key press by keysym name (needs misc.scripted-input)",
        details: "`--down` holds the chord while this command runs (10000 ms by default, 120000 \
                  at most); killing it, or `key --up NAME`, lets go at once.",
        flags: &[
            switch("--down", "press and hold"),
            switch("--up", "release"),
            valued("--timeout", "MS", "how long --down holds"),
        ],
        examples: &["key Return", "key t ctrl shift"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["screenshot"],
        usage: "screenshot [--window H | --output NAME | --region X Y W H] [--out PATH] [--clipboard]",
        summary: "capture to a PNG and print its path (needs misc.scripted-input)",
        flags: &[
            valued("--window", "H", "one window, by handle"),
            valued("--output", "NAME", "one output, by connector name"),
            valued("--region", "X Y W H", "a rectangle, in logical pixels"),
            valued(
                "--out",
                "PATH",
                "where to write (default: a new file in $XDG_RUNTIME_DIR)",
            ),
            switch("--clipboard", "also copy the image to the clipboard"),
            switch("--no-clipboard", "do not copy it (the default)"),
        ],
        examples: &[
            "screenshot --output eDP-1 --out shot.png",
            "screenshot --no-clipboard",
        ],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["wait", "window"],
        usage: "wait window [--app-id ID] [--title TEXT] [--timeout MS]",
        summary: "block until a matching window exists, and print it",
        flags: &[
            valued("--app-id", "ID", "exact app-id"),
            valued("--title", "TEXT", "substring of the title"),
            valued("--timeout", "MS", "give up after (default 10000)"),
        ],
        examples: &["wait window --app-id foot --timeout 5000"],
        exit_1: "timed out",
        ..NONE
    },
    Cmd {
        path: &["wait", "gone"],
        usage: "wait gone [--app-id ID] [--title TEXT] [--timeout MS]",
        summary: "block until no matching window remains",
        flags: &[
            valued("--app-id", "ID", "exact app-id"),
            valued("--title", "TEXT", "substring of the title"),
            valued("--timeout", "MS", "give up after (default 10000)"),
        ],
        examples: &["wait gone --title Untitled"],
        exit_1: "timed out",
        ..NONE
    },
    Cmd {
        path: &["wait", "stable"],
        usage: "wait stable [--for MS] [--timeout MS]",
        summary: "block until the screen stops changing; prints the last capture's path",
        details: "Needs misc.scripted-input.",
        flags: &[
            valued(
                "--for",
                "MS",
                "how long two captures must be identical apart (default 300)",
            ),
            valued("--timeout", "MS", "give up after (default 10000)"),
        ],
        examples: &["wait stable --for 500"],
        exit_1: "timed out",
        ..NONE
    },
    Cmd {
        path: &["config", "list"],
        aliases: &[&["config"]],
        usage: "config list [--changed] [--file abyss|policy]",
        summary: "every setting, its value and its file",
        details: "`--json` gives {keys:[{path,file,value,default,source,readable,writable}]}.",
        flags: &[
            switch(
                "--changed",
                "only settings that differ from the default (table output)",
            ),
            FILE,
        ],
        examples: &["config list --changed", "config list --json"],
        ..NONE
    },
    Cmd {
        path: &["config", "describe"],
        usage: "config describe PATH",
        summary: "one setting: type, range, default, doc",
        details: "`--json` gives keys[0] with type, constraints, default, value, doc, writable.",
        examples: &["config describe bar.pinned-apps --json"],
        ..NONE
    },
    Cmd {
        path: &["config", "get"],
        aliases: &[&["get"]],
        usage: "config get PATH",
        summary: "one setting's value, bare",
        details: "A list prints space-joined; use `--json` and read .keys[0].value to get the \
                  array. `ec-ctl get` is a shorthand.",
        examples: &["get bar.pinned-apps --json"],
        ..NONE
    },
    Cmd {
        path: &["config", "set"],
        aliases: &[&["set"]],
        usage: "config set KEY=VALUE [KEY=VALUE...] | config set KEY VALUE...",
        summary: "write settings (abyss.kdl only); several pairs are one atomic write",
        details: "The value is typed by the setting's schema: a string setting takes `true` or \
                  `123` as text, a bool takes true|false, a list takes a JSON array of strings \
                  ('[\"a\",\"b\"]', '[]' empties it). `ec-ctl set` is a shorthand.",
        flags: &[DRY_RUN],
        examples: &[
            "set mode=de",
            "set bar.pinned-apps='[\"firefox\",\"foot\"]'",
            "config set bar.tray.pinned='[]' --dry-run",
        ],
        mutates: true,
        exit_1: "refused, or a dry run with valid:false",
        ..NONE
    },
    Cmd {
        path: &["config", "add"],
        usage: "config add KEY ITEM...",
        summary: "append items to a list setting",
        details: "Items already present are skipped (use `set` with a JSON array for a list that \
                  needs repeats, such as a command line). Reads then writes the whole list. A \
                  list that is unset has no items to add to: `set` it first.",
        flags: &[DRY_RUN],
        examples: &["config add bar.pinned-apps firefox"],
        mutates: true,
        exit_1: "refused, not a list setting, unset list, or a dry run with valid:false",
        ..NONE
    },
    Cmd {
        path: &["config", "remove"],
        usage: "config remove KEY ITEM...",
        summary: "take items out of a list setting",
        details: "Every occurrence goes; an item that is not there is not an error.",
        flags: &[DRY_RUN],
        examples: &["config remove bar.pinned-apps firefox"],
        mutates: true,
        exit_1: "refused, not a list setting, unset list, or a dry run with valid:false",
        ..NONE
    },
    Cmd {
        path: &["config", "unset"],
        aliases: &[&["unset"]],
        usage: "config unset KEY...",
        summary: "remove settings from the file, returning them to their defaults",
        details: "`ec-ctl unset` is a shorthand. Several keys are one atomic write. A value set \
                  in another file on the search path (/etc/eclipse) still applies.",
        flags: &[DRY_RUN],
        examples: &["unset decoration.rounding", "config unset mode --dry-run"],
        mutates: true,
        exit_1: "refused, or a dry run with valid:false",
        ..NONE
    },
    Cmd {
        path: &["config", "validate"],
        usage: "config validate [abyss|policy] [--file abyss|policy]",
        summary: "check a config file without applying it",
        flags: &[FILE],
        examples: &["config validate", "config validate policy"],
        exit_1: "the file is invalid",
        ..NONE
    },
    Cmd {
        path: &["config", "migrate"],
        usage: "config migrate [--only widget-order]",
        summary: "split a legacy abyss.kdl into abyss.kdl and policy.kdl",
        details: "Edits the files directly; works with the compositor stopped.",
        flags: &[
            DRY_RUN,
            valued(
                "--only",
                "widget-order",
                "just append new built-in widgets to a pinned bar.widgets.order",
            ),
        ],
        examples: &["config migrate --dry-run"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["config", "widget", "list"],
        aliases: &[&["config", "widget"]],
        usage: "config widget list",
        summary: "custom taskbar widgets (bar { widget ... })",
        examples: &["config widget list --json"],
        ..NONE
    },
    Cmd {
        path: &["config", "widget", "set"],
        usage: "config widget set NAME exec|stream ARGV0 [ARG...] | NAME source SOURCE [FORMAT] | NAME JSON",
        summary: "create or replace a custom widget",
        details: "JSON is the entry shape `config widget list --json` prints. From ARGV0 on, \
                  every word belongs to the widget's command, so put ec-ctl's own flags before \
                  ARGV0 (or before NAME).",
        flags: &[DRY_RUN],
        examples: &[
            "config widget set up exec uptime -p",
            "config widget set cpu source usage.cpu {}%",
            "config widget set --dry-run tail stream tail -f /tmp/x",
        ],
        mutates: true,
        exit_1: "refused, or a dry run with valid:false",
        ..NONE
    },
    Cmd {
        path: &["config", "widget", "rm"],
        aliases: &[&["config", "widget", "remove"]],
        usage: "config widget rm NAME",
        summary: "delete a widget and its custom:NAME ids",
        flags: &[DRY_RUN],
        examples: &["config widget rm up"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["config", "widget", "mv"],
        aliases: &[&["config", "widget", "move"]],
        usage: "config widget mv NAME INDEX",
        summary: "move a widget's block to INDEX (0-based)",
        flags: &[DRY_RUN],
        examples: &["config widget mv up 0"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["config", "widget", "rename"],
        usage: "config widget rename OLD NEW",
        summary: "rename a widget, rewriting custom:OLD ids",
        flags: &[DRY_RUN],
        examples: &["config widget rename up uptime"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["config", "widget", "review"],
        usage: "config widget review NAME",
        summary: "re-open the approval prompt for a widget that is waiting on one",
        details: "Only the human at the screen can approve; this cannot.",
        examples: &["config widget review up"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["config", "wallpaper", "list"],
        aliases: &[&["config", "wallpaper"]],
        usage: "config wallpaper list",
        summary: "per-output wallpaper overrides",
        details: "The wallpaper for all outputs is the wallpaper.path|mode|color settings.",
        examples: &["config wallpaper list --json"],
        ..NONE
    },
    Cmd {
        path: &["config", "wallpaper", "set"],
        usage: "config wallpaper set OUTPUT KEY=VALUE...",
        summary: "override one output's wallpaper",
        details: "OUTPUT is a connector name. Keys: path, mode, color (#rrggbb[aa]). Keys not \
                  given keep their value; `KEY=` removes that key so it inherits the global \
                  setting. A relative path is resolved from the current directory.",
        flags: &[DRY_RUN],
        examples: &["config wallpaper set DP-1 path=/usr/share/backgrounds/a.png mode=fit"],
        mutates: true,
        exit_1: "refused, or a dry run with valid:false",
        ..NONE
    },
    Cmd {
        path: &["config", "wallpaper", "rm"],
        aliases: &[&["config", "wallpaper", "remove"]],
        usage: "config wallpaper rm OUTPUT",
        summary: "drop an output's override",
        flags: &[DRY_RUN],
        examples: &["config wallpaper rm DP-1"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["setup", "reset"],
        usage: "setup reset",
        summary: "clear setup.complete so ec-setup runs again",
        flags: &[DRY_RUN],
        examples: &["setup reset --dry-run"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["progress", "start"],
        usage: "progress start ID [--label L] [--total BYTES]",
        summary: "show a job in the taskbar's progress widget",
        details: "The progress commands use the per-user feed socket, not the compositor's.",
        flags: &[
            valued("--label", "L", "what to call it (default: ID)"),
            valued("--total", "BYTES", "size, so that `set` can take bytes"),
        ],
        examples: &["progress start build --label Building"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["progress", "set"],
        usage: "progress set ID 0.4|40%|BYTES [--eta SECS]",
        summary: "update a job",
        details: "A decimal or percentage is a fraction; a whole number is bytes and needs \
                  --total at start.",
        flags: &[valued("--eta", "SECS", "your estimate of the seconds left")],
        examples: &["progress set build 40% --eta 90"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["progress", "done"],
        usage: "progress done ID",
        summary: "finish a job normally",
        examples: &["progress done build"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["progress", "abort"],
        usage: "progress abort ID",
        summary: "drop a job that failed or was cancelled",
        details: "Not recorded as a typical run.",
        examples: &["progress abort build"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["progress", "list"],
        usage: "progress list",
        summary: "work shown in the progress widget",
        examples: &["progress list"],
        ..NONE
    },
    Cmd {
        path: &["call"],
        usage: "call METHOD [JSON]",
        summary: "raw JSON-RPC, for a socket method with no verb",
        details: "The params are sent exactly as given.",
        examples: &["call get_outputs '{\"all\":true}'"],
        mutates: true,
        ..NONE
    },
    Cmd {
        path: &["help"],
        usage: "help [CMD...]",
        summary: "this help; `help --json` is the machine-readable form",
        examples: &["help config set", "help --json"],
        ..NONE
    },
    Cmd {
        path: &["bluetooth", "list"],
        usage: "bluetooth list",
        summary: "The radio and every known or nearby device (needs ec-bluetoothd)",
        flags: &[],
        examples: &["bluetooth list --json"],
        mutates: false,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["bluetooth", "on"],
        usage: "bluetooth on",
        summary: "Power the Bluetooth radio on",
        flags: &[DRY_RUN],
        examples: &["bluetooth on"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["bluetooth", "off"],
        usage: "bluetooth off",
        summary: "Power the Bluetooth radio off",
        flags: &[DRY_RUN],
        examples: &["bluetooth off"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["bluetooth", "scan"],
        usage: "bluetooth scan [--seconds N]",
        summary: "Look for nearby devices (default 10 s, at most 120), then list",
        flags: &[DRY_RUN, valued("--seconds", "N", "how long to scan")],
        examples: &["bluetooth scan --seconds 15"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["bluetooth", "pair"],
        usage: "bluetooth pair ADDR",
        summary: "Pair, trust and connect. A device that wants a PIN needs a person at the screen",
        flags: &[DRY_RUN],
        examples: &["bluetooth pair AA:BB:CC:DD:EE:FF"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["bluetooth", "connect"],
        usage: "bluetooth connect ADDR",
        summary: "Connect a paired device",
        flags: &[DRY_RUN],
        examples: &["bluetooth connect AA:BB:CC:DD:EE:FF"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["bluetooth", "disconnect"],
        usage: "bluetooth disconnect ADDR",
        summary: "Disconnect a device and do not reconnect it",
        flags: &[DRY_RUN],
        examples: &["bluetooth disconnect AA:BB:CC:DD:EE:FF"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["bluetooth", "forget"],
        usage: "bluetooth forget ADDR",
        summary: "Remove a device and its pairing",
        flags: &[DRY_RUN],
        examples: &["bluetooth forget AA:BB:CC:DD:EE:FF"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["network", "wifi", "list"],
        usage: "network wifi list",
        summary: "Saved wifi networks and the current link",
        flags: &[],
        examples: &["network wifi list --json"],
        mutates: false,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["network", "wifi", "show"],
        usage: "network wifi show SSID",
        summary: "One saved network, with the link's readings if it is the current one",
        flags: &[],
        examples: &["network wifi show HomeNet"],
        mutates: false,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["network", "wifi", "forget"],
        usage: "network wifi forget SSID",
        summary: "Delete a saved wifi network",
        flags: &[DRY_RUN],
        examples: &["network wifi forget HomeNet"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["boot", "get"],
        usage: "boot get",
        summary: "The startup screen's settings",
        flags: &[],
        examples: &["boot get"],
        mutates: false,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["boot", "set"],
        usage: "boot set KEY=VALUE...",
        summary: "Set menu, messages or palette to on or off (polkit prompt)",
        flags: &[DRY_RUN],
        examples: &["boot set menu=on messages=off"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["boot", "reset"],
        usage: "boot reset",
        summary: "Startup settings back to the default (polkit prompt)",
        flags: &[DRY_RUN],
        examples: &["boot reset"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["login", "get"],
        usage: "login get",
        summary: "The login screen's settings",
        flags: &[],
        examples: &["login get --json"],
        mutates: false,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["login", "set"],
        usage: "login set KEY=VALUE...",
        summary: "wallpaper=PATH|none, theme=current|none, greeting=TEXT, clock=24h|12h|24h-date|12h-date|default, layout=FILE|-|default (polkit prompt)",
        flags: &[DRY_RUN],
        examples: &["login set clock=24h greeting=Welcome"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["login", "reset"],
        usage: "login reset",
        summary: "The shipped login screen (polkit prompt)",
        flags: &[DRY_RUN],
        examples: &["login reset"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["lock-layout", "get"],
        usage: "lock-layout get",
        summary: "Where the tiles sit on the lock screen",
        flags: &[],
        examples: &["lock-layout get"],
        mutates: false,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["lock-layout", "set"],
        usage: "lock-layout set FILE|-",
        summary: "Store a lock screen layout from a file or stdin",
        flags: &[DRY_RUN],
        examples: &["lock-layout set layout.txt"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["lock-layout", "reset"],
        usage: "lock-layout reset",
        summary: "The built-in lock screen layout",
        flags: &[DRY_RUN],
        examples: &["lock-layout reset"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["updates", "check"],
        usage: "updates check",
        summary: "Ask the package database what is pending",
        flags: &[],
        examples: &["updates check --json"],
        mutates: false,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["updates", "apply"],
        usage: "updates apply --reboot",
        summary: "Upgrade all packages, then reboot (polkit prompt). Save your work first",
        flags: &[DRY_RUN, switch("--reboot", "required: the machine reboots after the upgrade")],
        examples: &["updates apply --reboot"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["updates", "status"],
        usage: "updates status",
        summary: "This build's version and whether an upgrade is running",
        flags: &[],
        examples: &["updates status"],
        mutates: false,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["history", "clear"],
        usage: "history clear",
        summary: "Forget what the launcher and settings search remember",
        flags: &[DRY_RUN],
        examples: &["history clear"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["animations", "list"],
        usage: "animations list",
        summary: "The preset, pack presets and overridden events",
        flags: &[],
        examples: &["animations list"],
        mutates: false,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["animations", "preset"],
        usage: "animations preset NAME",
        summary: "Choose a preset and clear every per-event override",
        flags: &[DRY_RUN],
        examples: &["animations preset lively"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["animations", "pack"],
        usage: "animations pack NAME",
        summary: "Choose an add-on pack's preset",
        flags: &[DRY_RUN],
        examples: &["animations pack mypack"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["animations", "reset"],
        usage: "animations reset [EVENT|--all]",
        summary: "Remove one event's override, or all of them",
        flags: &[DRY_RUN, switch("--all", "every event override")],
        examples: &["animations reset window-open"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "bind", "list"],
        usage: "terminal bind list [--table T]",
        summary: "Key binds, numbered for set, rm and mv",
        flags: &[valued("--table", "T", "key table (default: the root binds)")],
        examples: &["terminal bind list"],
        mutates: false,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "bind", "add"],
        usage: "terminal bind add [--table T] CHORD ACTION... [--mode M] [--no-repeat] [--release] [--global] [--performable] [--unbind]",
        summary: "Add a bind; each ACTION is one quoted argument",
        flags: &[DRY_RUN, valued("--table", "T", "key table (default: the root binds)"), valued("--mode", "M", "terminal mode the bind applies in"), switch("--no-repeat", "do not repeat while held"), switch("--release", "fire on key release"), switch("--global", "global bind"), switch("--performable", "only consume the key if the action can run"), switch("--unbind", "unbind the chord")],
        examples: &["terminal bind add ctrl+shift+t tab.new"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "bind", "set"],
        usage: "terminal bind set [--table T] INDEX [--chord C] [--action A]... [--mode M] [--repeat on|off] [--release on|off] [--global on|off] [--performable on|off] [--unbind on|off]",
        summary: "Change a bind; --action replaces all its actions",
        flags: &[DRY_RUN, valued("--table", "T", "key table (default: the root binds)"), valued("--chord", "C", "new key chord"), valued("--action", "A", "action; repeat for several"), valued("--mode", "M", "terminal mode the bind applies in"), valued("--repeat", "on|off", "repeat while held"), valued("--release", "on|off", "fire on key release"), valued("--global", "on|off", "global bind"), valued("--performable", "on|off", "only consume the key if the action can run"), valued("--unbind", "on|off", "unbind the chord")],
        examples: &["terminal bind set 0 --chord ctrl+shift+y"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "bind", "rm"],
        usage: "terminal bind rm [--table T] INDEX",
        summary: "Remove a bind",
        flags: &[DRY_RUN, valued("--table", "T", "key table (default: the root binds)")],
        examples: &["terminal bind rm 0"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "bind", "mv"],
        usage: "terminal bind mv [--table T] INDEX up|down",
        summary: "Move a bind one place",
        flags: &[DRY_RUN, valued("--table", "T", "key table (default: the root binds)")],
        examples: &["terminal bind mv 1 up"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "table", "list"],
        usage: "terminal table list",
        summary: "Key tables",
        flags: &[],
        examples: &["terminal table list"],
        mutates: false,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "table", "add"],
        usage: "terminal table add NAME",
        summary: "Add an empty key table",
        flags: &[DRY_RUN],
        examples: &["terminal table add leader"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "table", "rm"],
        usage: "terminal table rm NAME",
        summary: "Remove a key table and its binds",
        flags: &[DRY_RUN],
        examples: &["terminal table rm leader"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "rule", "list"],
        usage: "terminal rule list",
        summary: "Rules, in the order they run",
        flags: &[],
        examples: &["terminal rule list"],
        mutates: false,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "rule", "add"],
        usage: "terminal rule add NAME --on EVENT [--where EXPR] --do ACTION... [--allow-input] [--allow-spawn]",
        summary: "Add a rule",
        flags: &[DRY_RUN, valued("--on", "EVENT", "what triggers the rule"), valued("--where", "EXPR", "condition on the event"), valued("--do", "ACTION...", "what to do; repeat for several"), switch("--allow-input", "let the rule send input"), switch("--allow-spawn", "let the rule start programs")],
        examples: &["terminal rule add bell-note --on bell --do 'notify title=ding'"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "rule", "set"],
        usage: "terminal rule set NAME [--name NEW] [--on EVENT] [--where EXPR] [--do ACTION]... [--allow-input on|off] [--allow-spawn on|off]",
        summary: "Change a rule; --do replaces all its actions",
        flags: &[DRY_RUN, valued("--name", "NEW", "new name"), valued("--on", "EVENT", "what triggers the rule"), valued("--where", "EXPR", "condition on the event"), valued("--do", "ACTION", "what to do; repeat for several"), valued("--allow-input", "on|off", "let the rule send input"), valued("--allow-spawn", "on|off", "let the rule start programs")],
        examples: &["terminal rule set bell-note --on bell"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "rule", "rm"],
        usage: "terminal rule rm NAME",
        summary: "Remove a rule",
        flags: &[DRY_RUN],
        examples: &["terminal rule rm bell-note"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "rule", "mv"],
        usage: "terminal rule mv NAME up|down",
        summary: "Move a rule one place",
        flags: &[DRY_RUN],
        examples: &["terminal rule mv bell-note up"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "profile", "list"],
        usage: "terminal profile list",
        summary: "Profiles in the user file",
        flags: &[],
        examples: &["terminal profile list"],
        mutates: false,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "profile", "add"],
        usage: "terminal profile add NAME [--inherits P] [--sticky] [--match JSON]... [--key PATH=VALUE]...",
        summary: "Add a profile. A match is JSON with host, job, user, path",
        flags: &[DRY_RUN, valued("--inherits", "P", "parent profile"), switch("--sticky", "keep the profile once matched"), valued("--match", "JSON", "match condition; repeat for several"), valued("--key", "PATH=VALUE", "setting the profile overrides")],
        examples: &["terminal profile add work --match '{\"host\":\"*.corp\"}'"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "profile", "set"],
        usage: "terminal profile set NAME [--inherits P] [--sticky on|off] [--match JSON]... [--no-match] [--key PATH=VALUE]... [--unset-key PATH]...",
        summary: "Change a profile; --match replaces all matches, --inherits '' clears the parent",
        flags: &[DRY_RUN, valued("--inherits", "P", "parent profile"), valued("--sticky", "on|off", "keep the profile once matched"), valued("--match", "JSON", "match condition; repeat for several"), switch("--no-match", "remove all match conditions"), valued("--key", "PATH=VALUE", "setting the profile overrides"), valued("--unset-key", "PATH", "drop an override")],
        examples: &["terminal profile set work --sticky on"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "profile", "rm"],
        usage: "terminal profile rm NAME",
        summary: "Remove a profile",
        flags: &[DRY_RUN],
        examples: &["terminal profile rm work"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "profile", "mv"],
        usage: "terminal profile mv NAME up|down",
        summary: "Move a profile one place",
        flags: &[DRY_RUN],
        examples: &["terminal profile mv work up"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "open", "list"],
        usage: "terminal open list",
        summary: "Open-with rules",
        flags: &[],
        examples: &["terminal open list"],
        mutates: false,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "open", "apps"],
        usage: "terminal open apps [MIME]",
        summary: "Installed apps and the types they declare",
        flags: &[],
        examples: &["terminal open apps image/png"],
        mutates: false,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "open", "add"],
        usage: "terminal open add MIME HANDLER [PLACEMENT]",
        summary: "HANDLER is apoth-icat, apoth-play, opener or a .desktop id; PLACEMENT float, inline or window",
        flags: &[DRY_RUN],
        examples: &["terminal open add 'image/*' apoth-icat float"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "open", "set"],
        usage: "terminal open set MIME [--mime NEW] [--handler H] [--placement P]",
        summary: "Change an open-with rule",
        flags: &[DRY_RUN, valued("--mime", "NEW", "new MIME type"), valued("--handler", "H", "program that opens it"), valued("--placement", "P", "float, inline or window")],
        examples: &["terminal open set 'image/*' --placement window"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "open", "rm"],
        usage: "terminal open rm MIME",
        summary: "Remove an open-with rule",
        flags: &[DRY_RUN],
        examples: &["terminal open rm 'image/*'"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "get"],
        usage: "terminal get KEY",
        summary: "A plain terminal setting (`apoth config get`)",
        flags: &[],
        examples: &["terminal get font.size"],
        mutates: false,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "set"],
        usage: "terminal set KEY=VALUE...",
        summary: "Write plain terminal settings (`apoth config set`)",
        flags: &[DRY_RUN],
        examples: &["terminal set font.size=13"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "unset"],
        usage: "terminal unset KEY",
        summary: "Back to the default (`apoth config unset`)",
        flags: &[DRY_RUN],
        examples: &["terminal unset font.size"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "add"],
        usage: "terminal add KEY ITEM",
        summary: "Add to a list setting (`apoth config add`)",
        flags: &[DRY_RUN],
        examples: &["terminal add font.fallback Iosevka"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["terminal", "remove"],
        usage: "terminal remove KEY ITEM",
        summary: "Remove from a list setting (`apoth config remove`)",
        flags: &[DRY_RUN],
        examples: &["terminal remove font.fallback Iosevka"],
        mutates: true,
        forward: SETTINGS,
        ..NONE
    },
    Cmd {
        path: &["account", "list"],
        usage: "account list [--json]",
        summary: "Claude accounts and their kind (never values)",
        details: "Runs `ec-secret account`. There is no --dry-run.",
        flags: &[],
        examples: &["account list --json"],
        mutates: false,
        forward: SECRET,
        ..NONE
    },
    Cmd {
        path: &["account", "login"],
        usage: "account login NAME [--json]",
        summary: "sign an account in; asks for the code on the terminal",
        details: "Runs `ec-secret account`. There is no --dry-run.",
        flags: &[],
        examples: &["account login work"],
        mutates: true,
        forward: SECRET,
        ..NONE
    },
    Cmd {
        path: &["account", "add-key"],
        usage: "account add-key NAME [--stdin]",
        summary: "store an API key, read from the terminal or stdin, never argv",
        details: "Runs `ec-secret account`. There is no --dry-run.",
        flags: &[switch("--stdin", "read the key from standard input")],
        examples: &["account add-key work --stdin"],
        mutates: true,
        forward: SECRET,
        ..NONE
    },
    Cmd {
        path: &["account", "remove"],
        usage: "account remove NAME --kind claude-code|api-key [--json]",
        summary: "remove an account",
        details: "Runs `ec-secret account`. There is no --dry-run.",
        flags: &[valued("--kind", "claude-code|api-key", "which credential")],
        examples: &["account remove work --kind api-key"],
        mutates: true,
        forward: SECRET,
        ..NONE
    },
];

/// The program that runs the group `word`, if ec-ctl does not itself.
pub fn forwarder(word: &str) -> Option<&'static str> {
    COMMANDS
        .iter()
        .find(|c| !c.forward.is_empty() && c.path.first() == Some(&word))
        .map(|c| c.forward)
}

/// How many of `words` it takes to spell out `path`, if they do. A `*` in the
/// path matches any one word.
fn spelled(path: &[&str], words: &[String]) -> bool {
    words.len() >= path.len() && path.iter().zip(words).all(|(p, w)| *p == "*" || p == w)
}

/// The command `words` invokes: the longest path or alias they start with.
pub fn find(words: &[String]) -> Option<&'static Cmd> {
    COMMANDS
        .iter()
        .flat_map(|c| {
            std::iter::once(c.path)
                .chain(c.aliases.iter().copied())
                .map(move |p| (p, c))
        })
        .filter(|(p, _)| spelled(p, words))
        .max_by_key(|(p, _)| p.len())
        .map(|(_, c)| c)
}

/// Commands `help WORDS` is about: those whose path or alias begins with the
/// words. The positional of a `*` may be given or left out.
pub fn matching(words: &[String]) -> Vec<&'static Cmd> {
    fn begins(path: &[&str], words: &[String]) -> bool {
        match (path.split_first(), words.split_first()) {
            (_, None) => true,
            (None, _) => false,
            (Some((&"*", rest)), Some((w, more))) => {
                // A word that is a subverb was not the ID: `help output set`.
                let subverb = COMMANDS.iter().any(|c| matches!(c.path, [_, "*", v] if v == w));
                begins(rest, if subverb { words } else { more })
            }
            (Some((p, rest)), Some((w, more))) => p == w && begins(rest, more),
        }
    }
    // A shorthand is one command: `help set` is `config set`.
    if let [w] = words {
        let short = |c: &&Cmd| w != "config" && c.aliases.iter().any(|a| a.len() == 1 && a[0] == w);
        if let Some(c) = COMMANDS.iter().find(short) {
            return vec![c];
        }
    }
    COMMANDS
        .iter()
        .filter(|c| begins(c.path, words) || c.aliases.iter().any(|a| begins(a, words)))
        .collect()
}

/// The commands `--help` on this command line is asking about: as many of the
/// leading words as name something, else everything.
pub fn for_line(words: &[String]) -> Vec<&'static Cmd> {
    // `config --help` is the group, not its default verb.
    let group = matching(words);
    if !group.is_empty() {
        return group;
    }
    if let Some(c) = find(words) {
        return vec![c];
    }
    (1..words.len())
        .rev()
        .map(|n| matching(&words[..n]))
        .find(|m| !m.is_empty())
        .unwrap_or_else(|| COMMANDS.iter().collect())
}

/// `output ID set`, the command's name without its arguments.
fn name(c: &Cmd) -> String {
    c.path
        .iter()
        .map(|w| if *w == "*" { "ID" } else { w })
        .collect::<Vec<_>>()
        .join(" ")
}

fn flag_usage(f: &Flag) -> String {
    match f.value {
        Some(v) => format!("{} {v}", f.name),
        None => f.name.to_owned(),
    }
}

fn exit_codes(c: &Cmd) -> [(u8, String); 3] {
    let one = if c.exit_1.is_empty() {
        "refused or failed"
    } else {
        c.exit_1
    };
    [(0, "success".into()), (1, one.into()), (2, "usage error".into())]
}

/// `ec-ctl help`: one line per command.
pub fn index() -> String {
    let mut out = String::from("ec-ctl - control the abyss compositor\n\n");
    for c in COMMANDS {
        let _ = writeln!(out, "  ec-ctl {}\n        {}", c.usage, c.summary);
    }
    out.push_str("\nEvery command takes:\n");
    for f in GLOBAL_FLAGS {
        let _ = writeln!(out, "  {:<15} {}", flag_usage(f), f.doc);
    }
    out.push_str("\n`ec-ctl help CMD...` explains one command; `ec-ctl help --json` lists them all.\n");
    out
}

/// Help for one command in full, or a short list for a group.
pub fn render(cmds: &[&Cmd]) -> String {
    let mut out = String::new();
    if let [c] = cmds {
        let _ = writeln!(out, "ec-ctl {}\n\n{}", c.usage, c.summary);
        if !c.details.is_empty() {
            let _ = writeln!(out, "\n{}", c.details);
        }
        out.push_str("\nFlags:\n");
        for f in c.flags.iter().chain(GLOBAL_FLAGS) {
            let _ = writeln!(out, "  {:<18} {}", flag_usage(f), f.doc);
        }
        out.push_str("\nExamples:\n");
        for e in c.examples {
            let _ = writeln!(out, "  ec-ctl {e}");
        }
        let _ = writeln!(
            out,
            "\nChanges something: {}",
            if c.mutates { "yes" } else { "no" }
        );
        let codes: Vec<String> = exit_codes(c).iter().map(|(n, m)| format!("{n} {m}")).collect();
        let _ = writeln!(out, "Exit: {}", codes.join("; "));
    } else {
        for c in cmds {
            let _ = writeln!(out, "  ec-ctl {}\n        {}", c.usage, c.summary);
        }
        out.push_str("\n`ec-ctl help CMD...` explains one of these.\n");
    }
    out
}

/// `ec-ctl help --json`.
pub fn as_json(cmds: &[&Cmd]) -> Value {
    let flag = |f: &Flag| json!({"name": f.name, "value": f.value, "description": f.doc});
    let commands: Vec<Value> = cmds
        .iter()
        .map(|c| {
            let words: Vec<&str> = c.usage.split_whitespace().skip(c.path.len()).collect();
            let description = if c.details.is_empty() {
                c.summary.to_owned()
            } else {
                format!("{}. {}", c.summary, c.details)
            };
            let exit: serde_json::Map<String, Value> = exit_codes(c)
                .iter()
                .map(|(n, m)| (n.to_string(), json!(m)))
                .collect();
            json!({
                "command": name(c),
                "aliases": c.aliases.iter().map(|a| a.join(" ")).collect::<Vec<_>>(),
                "usage": format!("ec-ctl {}", c.usage),
                "args": words.join(" "),
                "flags": c.flags.iter().map(flag).collect::<Vec<_>>(),
                "description": description,
                "examples": c.examples.iter().map(|e| format!("ec-ctl {e}")).collect::<Vec<_>>(),
                "mutates": c.mutates,
                "exit_codes": exit,
            })
        })
        .collect();
    json!({
        "global_flags": GLOBAL_FLAGS.iter().map(flag).collect::<Vec<_>>(),
        "commands": commands,
    })
}

#[cfg(test)]
const DOC_HEAD: &str = r##"<!-- Generated from abyss/crates/ec-ctl/src/table.rs by `cargo test -p ec-ctl`.
     Do not edit by hand: UPDATE_EC_CTL_DOC=1 cargo test -p ec-ctl -->

# ec-ctl

Command-line client of the abyss control socket (COMP-13 §2.3). It holds no
authority of its own; the compositor decides what is allowed.

## For agents

**Discover.** `ec-ctl help --json` lists every command. Settings are described
by the compositor itself:

```sh
ec-ctl config list --json                      # .keys[]: path, value, default, writable
ec-ctl config describe bar.pinned-apps --json  # .keys[0]: type, constraints, doc
```

`writable: false` means the setting lives in `policy.kdl`, which only a human
edits.

**Set, by type.** ec-ctl types the word you pass according to the setting's
schema, so quoting only has to satisfy your shell.

| type | example |
| --- | --- |
| bool | `ec-ctl set night-light.enabled=true` |
| int, float | `ec-ctl set decoration.rounding=12` |
| string, enum, color | `ec-ctl set mode=de` (the text `true` or `123` stays text) |
| string-list | `ec-ctl set bar.pinned-apps='["firefox","foot"]'`, empty with `'[]'` |

Lists can also be edited by item: `ec-ctl config add KEY ITEM...` and
`ec-ctl config remove KEY ITEM...`. Several `KEY=VALUE` pairs in one `set` are
one atomic write. A value that looks like a flag goes after `--`.

**Forwarded groups.** `bluetooth`, `network`, `boot`, `login`, `lock-layout`,
`updates`, `history`, `animations` and `terminal` run `ec-settingsctl`, the
Settings app's own code; `account` runs `ec-secret`. The program must be on
`PATH`. Commands that change system files still raise a polkit prompt, which
needs a person.

**Reset** to the default: `ec-ctl unset KEY...`.

**Dry run.** Add `--dry-run` to a command that lists it. Nothing is written;
the reply carries `valid`, `errors` and `previous`, and the exit status is 1
when `valid` is false. A command that does not list `--dry-run` refuses it.

**Exit codes.** 0 success; 1 refused, failed, invalid or timed out; 2 usage
error (nothing was sent that changes anything).

**Errors.** With `--json`, a failure prints on stdout:

```json
{"ok": false, "error": "value must be in 0..=64 (code -32602)"}
```

A dry run or `config validate` that finds errors prints its normal reply, with
`"valid": false` and `errors: [{file, line, col, message}]`, and exits 1.
"##;

/// `docs/EC-CTL.md`.
#[cfg(test)]
fn doc() -> String {
    let mut out = String::from(DOC_HEAD);
    out.push_str("\n## Global flags\n\n");
    for f in GLOBAL_FLAGS {
        let _ = writeln!(out, "- `{}`: {}", flag_usage(f), f.doc);
    }
    out.push_str("\n## Commands\n");
    for c in COMMANDS {
        let _ = writeln!(out, "\n### `{}`\n", name(c));
        let _ = writeln!(out, "```\nec-ctl {}\n```\n\n{}.", c.usage, c.summary);
        if !c.details.is_empty() {
            let _ = writeln!(out, "\n{}", c.details);
        }
        if !c.flags.is_empty() {
            out.push('\n');
            for f in c.flags {
                let _ = writeln!(out, "- `{}`: {}", flag_usage(f), f.doc);
            }
        }
        out.push_str("\n```sh\n");
        for e in c.examples {
            let _ = writeln!(out, "ec-ctl {e}");
        }
        out.push_str("```\n\n");
        let _ = writeln!(
            out,
            "Changes something: {}.{}",
            if c.mutates { "yes" } else { "no" },
            if c.exit_1.is_empty() {
                String::new()
            } else {
                format!(" Exit 1: {}.", c.exit_1)
            }
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ec_ctl_doc_is_current() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/EC-CTL.md");
        let want = doc();
        if std::env::var_os("UPDATE_EC_CTL_DOC").is_some() {
            std::fs::write(path, &want).expect("write docs/EC-CTL.md");
            return;
        }
        let have = std::fs::read_to_string(path).unwrap_or_default();
        assert!(
            have == want,
            "docs/EC-CTL.md is stale; regenerate with `UPDATE_EC_CTL_DOC=1 cargo test -p ec-ctl`"
        );
    }

    #[test]
    fn every_row_is_complete_and_reachable() {
        for c in COMMANDS {
            let n = name(c);
            assert!(!c.summary.is_empty() && !c.examples.is_empty(), "{n}");
            assert!(c.usage.starts_with(c.path[0]), "{n}");
            let words: Vec<String> = c.path.iter().map(|w| w.replace('*', "1")).collect();
            assert!(std::ptr::eq(find(&words).unwrap(), c), "{n}");
            assert!(matching(&words).iter().any(|m| std::ptr::eq(*m, c)), "{n}");
        }
    }

    #[test]
    fn help_queries_take_groups_ids_and_shorthands() {
        let q = |w: &str| -> Vec<String> {
            let words: Vec<String> = w.split_whitespace().map(str::to_owned).collect();
            matching(&words).iter().map(|c| name(c)).collect()
        };
        assert_eq!(q("set"), ["config set"]);
        assert_eq!(q("config set"), ["config set"]);
        assert_eq!(q("output 1 set"), ["output ID set"]);
        assert_eq!(q("output set"), ["output ID set"]);
        assert_eq!(q("output eDP-1").len(), 3);
        assert!(q("config").len() > 10);
        assert!(q("bogus").is_empty());
    }

    #[test]
    fn json_help_has_the_fields() {
        let v = as_json(&matching(&["config".into(), "unset".into()]));
        let c = &v["commands"][0];
        assert_eq!(c["command"], "config unset");
        assert_eq!(c["mutates"], true);
        assert_eq!(c["flags"][0]["name"], "--dry-run");
        assert_eq!(c["args"], "KEY...");
        assert!(c["exit_codes"]["2"].is_string());
    }
}
