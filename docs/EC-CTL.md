<!-- Generated from abyss/crates/ec-ctl/src/table.rs by `cargo test -p ec-ctl`.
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

## Global flags

- `--json`: machine-readable output; errors become {"ok":false,"error":"..."} on stdout
- `--socket PATH`: control socket to use instead of the session's
- `--help`: show help for the command and run nothing (also -h)

## Commands

### `outputs`

```
ec-ctl outputs [--all]
```

list outputs (monitors): id, name, mode, scale, state.

`--json` adds modes, position, transform and overscan.

- `--all`: include virtual outputs

```sh
ec-ctl outputs --json
```

Changes something: no.

### `workspaces`

```
ec-ctl workspaces
```

list workspaces.

```sh
ec-ctl workspaces
```

Changes something: no.

### `windows`

```
ec-ctl windows
```

list windows: handle, workspace, app-id, trust, title.

Windows on each output's active workspace, plus minimized ones.

```sh
ec-ctl windows --json
```

Changes something: no.

### `focused`

```
ec-ctl focused
```

the focused window, per seat.

```sh
ec-ctl focused
```

Changes something: no.

### `metrics`

```
ec-ctl metrics
```

frame timing and counters.

```sh
ec-ctl metrics
```

Changes something: no.

### `graphics`

```
ec-ctl graphics
```

graphics profile in force, the one recommended for this PC, and why.

```sh
ec-ctl graphics
```

Changes something: no.

### `theme`

```
ec-ctl theme
```

the effective colour scheme, theme name and seed colours.

```sh
ec-ctl theme
```

Changes something: no.

### `dump`

```
ec-ctl dump
```

the whole compositor state, as JSON.

```sh
ec-ctl dump
```

Changes something: no.

### `watch`

```
ec-ctl watch [EVENT...]
```

stream events, one JSON object per line, until interrupted.

```sh
ec-ctl watch window focus
```

Changes something: no.

### `focus`

```
ec-ctl focus HANDLE
```

focus a window.

```sh
ec-ctl focus 7
```

Changes something: yes.

### `close`

```
ec-ctl close HANDLE
```

ask a window to close.

```sh
ec-ctl close 7
```

Changes something: yes.

### `float`

```
ec-ctl float HANDLE on|off
```

set a window floating or tiled.

```sh
ec-ctl float 7 on
```

Changes something: yes.

### `move`

```
ec-ctl move HANDLE N
```

move a window to workspace N.

```sh
ec-ctl move 7 2
```

Changes something: yes.

### `workspace`

```
ec-ctl workspace N
```

switch to workspace N.

```sh
ec-ctl workspace 2
```

Changes something: yes.

### `desktops`

```
ec-ctl desktops
```

the desktop grid: shape, active desktop, window counts.

```sh
ec-ctl desktops
```

Changes something: no.

### `desktop`

```
ec-ctl desktop left|right|up|down
```

step along the desktop grid (mode "de" only).

```sh
ec-ctl desktop left
```

Changes something: yes.

### `menu`

```
ec-ctl menu HANDLE X Y
```

open a window's menu at X Y (mode "de" only; works on a minimized window).

```sh
ec-ctl menu 7 100 200
```

Changes something: yes.

### `preview`

```
ec-ctl preview HANDLE X Y W H
```

show a window's hover preview beside the rectangle (mode "de" only).

```sh
ec-ctl preview 7 100 770 120 30
```

Changes something: yes.

### `preview-hide`

```
ec-ctl preview-hide
```

take the hover preview down.

```sh
ec-ctl preview-hide
```

Changes something: yes.

### `thumbs`

```
ec-ctl thumbs HANDLE X Y W H [dim D] [HANDLE X Y W H [dim D]...] [clip X Y W H]
```

show live window thumbnails, each fitted into its slot (mode "de" only).

D is 0 to 1. Thumbnails are cut to the clip rectangle.

```sh
ec-ctl thumbs 7 0 0 200 120 dim 0.5 clip 0 0 800 600
```

Changes something: yes.

### `thumbs-hide`

```
ec-ctl thumbs-hide
```

take the group thumbnails down.

```sh
ec-ctl thumbs-hide
```

Changes something: yes.

### `output ID set`

```
ec-ctl output ID set KEY=VALUE [KEY=VALUE...]
```

change an output's scale, mode, transform, position, enabled or vrr.

ID is the numeric id or the connector name from `ec-ctl outputs`. Keys: scale=N (0 to 10], mode=WxH@R (R in Hz or mHz; one of the output's modes), transform=normal|90|180|270|flipped|flipped-90|flipped-180|flipped-270, position=X,Y (logical pixels), enabled=on|off, vrr=on|off. All pairs are checked before any is applied. There is no --dry-run. Not written to abyss.kdl, but everything except vrr IS remembered in ~/.local/state/eclipse/outputs.kdl and returns at the next login with the same set of monitors; an `output` rule in abyss.kdl overrides it.

```sh
ec-ctl output eDP-1 set scale=1.5
ec-ctl output 1 set mode=2880x1920@120 position=0,0 vrr=on
```

Changes something: yes.

### `output ID overscan`

```
ec-ctl output ID overscan N|top=N,bottom=N,left=N,right=N
```

set overscan compensation in pixels.

ID is the numeric id or connector name. Omitted edges are 0. Remembered per panel unless abyss.kdl sets this output's overscan.

```sh
ec-ctl output HDMI-A-1 overscan top=20,left=10
```

Changes something: yes.

### `output ID calibrate`

```
ec-ctl output ID calibrate [start|commit|cancel]
```

drive the on-screen overscan calibration.

ID is the numeric id or connector name. Default action: start.

```sh
ec-ctl output HDMI-A-1 calibrate
ec-ctl output HDMI-A-1 calibrate commit
```

Changes something: yes.

### `agents`

```
ec-ctl agents
```

live agents, their state and grants.

```sh
ec-ctl agents
```

Changes something: no.

### `agent pause`

```
ec-ctl agent pause ID|--all
```

pause an agent (owner uid only).

- `--all`: every agent, instead of one ID

```sh
ec-ctl agent pause 3
ec-ctl agent pause --all
```

Changes something: yes.

### `agent resume`

```
ec-ctl agent resume ID|--all
```

resume a paused agent (owner uid only).

- `--all`: every agent, instead of one ID

```sh
ec-ctl agent resume --all
```

Changes something: yes.

### `agent terminate`

```
ec-ctl agent terminate ID
```

terminate an agent (owner uid only).

```sh
ec-ctl agent terminate 3
```

Changes something: yes.

### `agent revoke`

```
ec-ctl agent revoke ID
```

revoke an agent's grants (owner uid only).

```sh
ec-ctl agent revoke 3
```

Changes something: yes.

### `agent install`

```
ec-ctl agent install DIR
```

review and install an agent package (decided in a compositor modal).

```sh
ec-ctl agent install ./my-agent
```

Changes something: yes.

### `addons`

```
ec-ctl addons
```

installed add-ons and the hooks they turn on.

```sh
ec-ctl addons
```

Changes something: no.

### `secrets unlock`

```
ec-ctl secrets unlock
```

open the compositor-drawn secrets unlock prompt.

The human answers it on screen; no passphrase passes through ec-ctl.

```sh
ec-ctl secrets unlock
```

Changes something: yes.

### `reload`

```
ec-ctl reload
```

re-read the config files.

```sh
ec-ctl reload
```

Changes something: yes.

### `open-power`

```
ec-ctl open-power
```

open the taskbar's power drawer.

```sh
ec-ctl open-power
```

Changes something: yes.

### `lock`

```
ec-ctl lock [--status]
```

lock the session (runs idle.lock-command; there is no unlock).

`--status` (or `status`) only reports locked, pending and locker_alive.

- `--status`: report the lock state and lock nothing

```sh
ec-ctl lock --status
ec-ctl lock
```

Changes something: yes.

### `nightlight`

```
ec-ctl nightlight on|off
```

set night-light.enabled.

Schedule and temperature are `ec-ctl set night-light.*`.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl nightlight on
```

Changes something: yes.

### `click`

```
ec-ctl click X Y [left|right|middle] [COUNT]
```

scripted click (needs misc.scripted-input in policy.kdl).

- `--physical`: coordinates are output frame pixels (as in a screenshot), not logical pixels
- `--output NAME`: with --physical: which output's frame (default: the focused one)

```sh
ec-ctl click 100 200
ec-ctl click 100 200 right --physical --output eDP-1
```

Changes something: yes.

### `scroll`

```
ec-ctl scroll X Y DX DY
```

scripted scroll (needs misc.scripted-input).

- `--physical`: coordinates are output frame pixels (as in a screenshot), not logical pixels
- `--output NAME`: with --physical: which output's frame (default: the focused one)

```sh
ec-ctl scroll 100 200 0 -3
```

Changes something: yes.

### `drag`

```
ec-ctl drag X1 Y1 X2 Y2 [left|right|middle] [ctrl|alt|shift|logo...] [--steps N] [--hold-ms MS]
```

scripted drag (needs misc.scripted-input).

Modifiers are held throughout.

- `--steps N`: number of motion steps
- `--hold-ms MS`: keep the button down this long at the end
- `--physical`: coordinates are output frame pixels (as in a screenshot), not logical pixels
- `--output NAME`: with --physical: which output's frame (default: the focused one)

```sh
ec-ctl drag 10 10 300 200 --steps 20
```

Changes something: yes.

### `type`

```
ec-ctl type [--] TEXT...
```

scripted typing (needs misc.scripted-input).

Words are joined with spaces. Everything from the first word of TEXT on is typed as is, flags included; write `--` first to type text that starts with a flag such as `--json` or `--help`.

```sh
ec-ctl type hello world
ec-ctl type -- --json
```

Changes something: yes.

### `key`

```
ec-ctl key NAME [ctrl|alt|shift|logo...] | key --down|--up NAME [MOD...] [--timeout MS]
```

scripted key press by keysym name (needs misc.scripted-input).

`--down` holds the chord while this command runs (10000 ms by default, 120000 at most); killing it, or `key --up NAME`, lets go at once.

- `--down`: press and hold
- `--up`: release
- `--timeout MS`: how long --down holds

```sh
ec-ctl key Return
ec-ctl key t ctrl shift
```

Changes something: yes.

### `screenshot`

```
ec-ctl screenshot [--window H | --output NAME | --region X Y W H] [--out PATH] [--clipboard]
```

capture to a PNG and print its path (needs misc.scripted-input).

- `--window H`: one window, by handle
- `--output NAME`: one output, by connector name
- `--region X Y W H`: a rectangle, in logical pixels
- `--out PATH`: where to write (default: a new file in $XDG_RUNTIME_DIR)
- `--clipboard`: also copy the image to the clipboard
- `--no-clipboard`: do not copy it (the default)

```sh
ec-ctl screenshot --output eDP-1 --out shot.png
ec-ctl screenshot --no-clipboard
```

Changes something: yes.

### `wait window`

```
ec-ctl wait window [--app-id ID] [--title TEXT] [--timeout MS]
```

block until a matching window exists, and print it.

- `--app-id ID`: exact app-id
- `--title TEXT`: substring of the title
- `--timeout MS`: give up after (default 10000)

```sh
ec-ctl wait window --app-id foot --timeout 5000
```

Changes something: no. Exit 1: timed out.

### `wait gone`

```
ec-ctl wait gone [--app-id ID] [--title TEXT] [--timeout MS]
```

block until no matching window remains.

- `--app-id ID`: exact app-id
- `--title TEXT`: substring of the title
- `--timeout MS`: give up after (default 10000)

```sh
ec-ctl wait gone --title Untitled
```

Changes something: no. Exit 1: timed out.

### `wait stable`

```
ec-ctl wait stable [--for MS] [--timeout MS]
```

block until the screen stops changing; prints the last capture's path.

Needs misc.scripted-input.

- `--for MS`: how long two captures must be identical apart (default 300)
- `--timeout MS`: give up after (default 10000)

```sh
ec-ctl wait stable --for 500
```

Changes something: no. Exit 1: timed out.

### `config list`

```
ec-ctl config list [--changed] [--file abyss|policy]
```

every setting, its value and its file.

`--json` gives {keys:[{path,file,value,default,source,readable,writable}]}.

- `--changed`: only settings that differ from the default (table output)
- `--file abyss|policy`: only this config file

```sh
ec-ctl config list --changed
ec-ctl config list --json
```

Changes something: no.

### `config describe`

```
ec-ctl config describe PATH
```

one setting: type, range, default, doc.

`--json` gives keys[0] with type, constraints, default, value, doc, writable.

```sh
ec-ctl config describe bar.pinned-apps --json
```

Changes something: no.

### `config get`

```
ec-ctl config get PATH
```

one setting's value, bare.

A list prints space-joined; use `--json` and read .keys[0].value to get the array. `ec-ctl get` is a shorthand.

```sh
ec-ctl get bar.pinned-apps --json
```

Changes something: no.

### `config set`

```
ec-ctl config set KEY=VALUE [KEY=VALUE...] | config set KEY VALUE...
```

write settings (abyss.kdl only); several pairs are one atomic write.

The value is typed by the setting's schema: a string setting takes `true` or `123` as text, a bool takes true|false, a list takes a JSON array of strings ('["a","b"]', '[]' empties it). `ec-ctl set` is a shorthand.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl set mode=de
ec-ctl set bar.pinned-apps='["firefox","foot"]'
ec-ctl config set bar.tray.pinned='[]' --dry-run
```

Changes something: yes. Exit 1: refused, or a dry run with valid:false.

### `config add`

```
ec-ctl config add KEY ITEM...
```

append items to a list setting.

Items already present are skipped (use `set` with a JSON array for a list that needs repeats, such as a command line). Reads then writes the whole list. A list that is unset has no items to add to: `set` it first.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl config add bar.pinned-apps firefox
```

Changes something: yes. Exit 1: refused, not a list setting, unset list, or a dry run with valid:false.

### `config remove`

```
ec-ctl config remove KEY ITEM...
```

take items out of a list setting.

Every occurrence goes; an item that is not there is not an error.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl config remove bar.pinned-apps firefox
```

Changes something: yes. Exit 1: refused, not a list setting, unset list, or a dry run with valid:false.

### `config unset`

```
ec-ctl config unset KEY...
```

remove settings from the file, returning them to their defaults.

`ec-ctl unset` is a shorthand. Several keys are one atomic write. A value set in another file on the search path (/etc/eclipse) still applies.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl unset decoration.rounding
ec-ctl config unset mode --dry-run
```

Changes something: yes. Exit 1: refused, or a dry run with valid:false.

### `config validate`

```
ec-ctl config validate [abyss|policy] [--file abyss|policy]
```

check a config file without applying it.

- `--file abyss|policy`: only this config file

```sh
ec-ctl config validate
ec-ctl config validate policy
```

Changes something: no. Exit 1: the file is invalid.

### `config migrate`

```
ec-ctl config migrate [--only widget-order]
```

split a legacy abyss.kdl into abyss.kdl and policy.kdl.

Edits the files directly; works with the compositor stopped.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid
- `--only widget-order`: just append new built-in widgets to a pinned bar.widgets.order

```sh
ec-ctl config migrate --dry-run
```

Changes something: yes.

### `config widget list`

```
ec-ctl config widget list
```

custom taskbar widgets (bar { widget ... }).

```sh
ec-ctl config widget list --json
```

Changes something: no.

### `config widget set`

```
ec-ctl config widget set NAME exec|stream ARGV0 [ARG...] | NAME source SOURCE [FORMAT] | NAME JSON
```

create or replace a custom widget.

JSON is the entry shape `config widget list --json` prints. From ARGV0 on, every word belongs to the widget's command, so put ec-ctl's own flags before ARGV0 (or before NAME).

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl config widget set up exec uptime -p
ec-ctl config widget set cpu source usage.cpu {}%
ec-ctl config widget set --dry-run tail stream tail -f /tmp/x
```

Changes something: yes. Exit 1: refused, or a dry run with valid:false.

### `config widget rm`

```
ec-ctl config widget rm NAME
```

delete a widget and its custom:NAME ids.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl config widget rm up
```

Changes something: yes.

### `config widget mv`

```
ec-ctl config widget mv NAME INDEX
```

move a widget's block to INDEX (0-based).

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl config widget mv up 0
```

Changes something: yes.

### `config widget rename`

```
ec-ctl config widget rename OLD NEW
```

rename a widget, rewriting custom:OLD ids.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl config widget rename up uptime
```

Changes something: yes.

### `config widget review`

```
ec-ctl config widget review NAME
```

re-open the approval prompt for a widget that is waiting on one.

Only the human at the screen can approve; this cannot.

```sh
ec-ctl config widget review up
```

Changes something: yes.

### `config wallpaper list`

```
ec-ctl config wallpaper list
```

per-output wallpaper overrides.

The wallpaper for all outputs is the wallpaper.path|mode|color settings.

```sh
ec-ctl config wallpaper list --json
```

Changes something: no.

### `config wallpaper set`

```
ec-ctl config wallpaper set OUTPUT KEY=VALUE...
```

override one output's wallpaper.

OUTPUT is a connector name. Keys: path, mode, color (#rrggbb[aa]). Keys not given keep their value; `KEY=` removes that key so it inherits the global setting. A relative path is resolved from the current directory.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl config wallpaper set DP-1 path=/usr/share/backgrounds/a.png mode=fit
```

Changes something: yes. Exit 1: refused, or a dry run with valid:false.

### `config wallpaper rm`

```
ec-ctl config wallpaper rm OUTPUT
```

drop an output's override.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl config wallpaper rm DP-1
```

Changes something: yes.

### `setup reset`

```
ec-ctl setup reset
```

clear setup.complete so ec-setup runs again.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl setup reset --dry-run
```

Changes something: yes.

### `progress start`

```
ec-ctl progress start ID [--label L] [--total BYTES]
```

show a job in the taskbar's progress widget.

The progress commands use the per-user feed socket, not the compositor's.

- `--label L`: what to call it (default: ID)
- `--total BYTES`: size, so that `set` can take bytes

```sh
ec-ctl progress start build --label Building
```

Changes something: yes.

### `progress set`

```
ec-ctl progress set ID 0.4|40%|BYTES [--eta SECS]
```

update a job.

A decimal or percentage is a fraction; a whole number is bytes and needs --total at start.

- `--eta SECS`: your estimate of the seconds left

```sh
ec-ctl progress set build 40% --eta 90
```

Changes something: yes.

### `progress done`

```
ec-ctl progress done ID
```

finish a job normally.

```sh
ec-ctl progress done build
```

Changes something: yes.

### `progress abort`

```
ec-ctl progress abort ID
```

drop a job that failed or was cancelled.

Not recorded as a typical run.

```sh
ec-ctl progress abort build
```

Changes something: yes.

### `progress list`

```
ec-ctl progress list
```

work shown in the progress widget.

```sh
ec-ctl progress list
```

Changes something: no.

### `call`

```
ec-ctl call METHOD [JSON]
```

raw JSON-RPC, for a socket method with no verb.

The params are sent exactly as given.

```sh
ec-ctl call get_outputs '{"all":true}'
```

Changes something: yes.

### `help`

```
ec-ctl help [CMD...]
```

this help; `help --json` is the machine-readable form.

```sh
ec-ctl help config set
ec-ctl help --json
```

Changes something: no.

### `bluetooth list`

```
ec-ctl bluetooth list
```

The radio and every known or nearby device (needs ec-bluetoothd).

```sh
ec-ctl bluetooth list --json
```

Changes something: no.

### `bluetooth on`

```
ec-ctl bluetooth on
```

Power the Bluetooth radio on.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl bluetooth on
```

Changes something: yes.

### `bluetooth off`

```
ec-ctl bluetooth off
```

Power the Bluetooth radio off.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl bluetooth off
```

Changes something: yes.

### `bluetooth scan`

```
ec-ctl bluetooth scan [--seconds N]
```

Look for nearby devices (default 10 s, at most 120), then list.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid
- `--seconds N`: how long to scan

```sh
ec-ctl bluetooth scan --seconds 15
```

Changes something: yes.

### `bluetooth pair`

```
ec-ctl bluetooth pair ADDR
```

Pair, trust and connect. A device that wants a PIN needs a person at the screen.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl bluetooth pair AA:BB:CC:DD:EE:FF
```

Changes something: yes.

### `bluetooth connect`

```
ec-ctl bluetooth connect ADDR
```

Connect a paired device.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl bluetooth connect AA:BB:CC:DD:EE:FF
```

Changes something: yes.

### `bluetooth disconnect`

```
ec-ctl bluetooth disconnect ADDR
```

Disconnect a device and do not reconnect it.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl bluetooth disconnect AA:BB:CC:DD:EE:FF
```

Changes something: yes.

### `bluetooth forget`

```
ec-ctl bluetooth forget ADDR
```

Remove a device and its pairing.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl bluetooth forget AA:BB:CC:DD:EE:FF
```

Changes something: yes.

### `network wifi list`

```
ec-ctl network wifi list
```

Saved wifi networks and the current link.

```sh
ec-ctl network wifi list --json
```

Changes something: no.

### `network wifi show`

```
ec-ctl network wifi show SSID
```

One saved network, with the link's readings if it is the current one.

```sh
ec-ctl network wifi show HomeNet
```

Changes something: no.

### `network wifi forget`

```
ec-ctl network wifi forget SSID
```

Delete a saved wifi network.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl network wifi forget HomeNet
```

Changes something: yes.

### `boot get`

```
ec-ctl boot get
```

The startup screen's settings.

```sh
ec-ctl boot get
```

Changes something: no.

### `boot set`

```
ec-ctl boot set KEY=VALUE...
```

Set menu, messages or palette to on or off (polkit prompt).

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl boot set menu=on messages=off
```

Changes something: yes.

### `boot reset`

```
ec-ctl boot reset
```

Startup settings back to the default (polkit prompt).

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl boot reset
```

Changes something: yes.

### `login get`

```
ec-ctl login get
```

The login screen's settings.

```sh
ec-ctl login get --json
```

Changes something: no.

### `login set`

```
ec-ctl login set KEY=VALUE...
```

wallpaper=PATH|none, theme=current|none, greeting=TEXT, clock=24h|12h|24h-date|12h-date|default, layout=FILE|-|default (polkit prompt).

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl login set clock=24h greeting=Welcome
```

Changes something: yes.

### `login reset`

```
ec-ctl login reset
```

The shipped login screen (polkit prompt).

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl login reset
```

Changes something: yes.

### `lock-layout get`

```
ec-ctl lock-layout get
```

Where the tiles sit on the lock screen.

```sh
ec-ctl lock-layout get
```

Changes something: no.

### `lock-layout set`

```
ec-ctl lock-layout set FILE|-
```

Store a lock screen layout from a file or stdin.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl lock-layout set layout.txt
```

Changes something: yes.

### `lock-layout reset`

```
ec-ctl lock-layout reset
```

The built-in lock screen layout.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl lock-layout reset
```

Changes something: yes.

### `updates check`

```
ec-ctl updates check
```

Ask the package database what is pending.

```sh
ec-ctl updates check --json
```

Changes something: no.

### `updates apply`

```
ec-ctl updates apply --reboot
```

Upgrade all packages, then reboot (polkit prompt). Save your work first.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid
- `--reboot`: required: the machine reboots after the upgrade

```sh
ec-ctl updates apply --reboot
```

Changes something: yes.

### `updates status`

```
ec-ctl updates status
```

This build's version and whether an upgrade is running.

```sh
ec-ctl updates status
```

Changes something: no.

### `history clear`

```
ec-ctl history clear
```

Forget what the launcher and settings search remember.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl history clear
```

Changes something: yes.

### `animations list`

```
ec-ctl animations list
```

The preset, pack presets and overridden events.

```sh
ec-ctl animations list
```

Changes something: no.

### `animations preset`

```
ec-ctl animations preset NAME
```

Choose a preset and clear every per-event override.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl animations preset lively
```

Changes something: yes.

### `animations pack`

```
ec-ctl animations pack NAME
```

Choose an add-on pack's preset.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl animations pack mypack
```

Changes something: yes.

### `animations reset`

```
ec-ctl animations reset [EVENT|--all]
```

Remove one event's override, or all of them.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid
- `--all`: every event override

```sh
ec-ctl animations reset window-open
```

Changes something: yes.

### `terminal bind list`

```
ec-ctl terminal bind list [--table T]
```

Key binds, numbered for set, rm and mv.

- `--table T`: key table (default: the root binds)

```sh
ec-ctl terminal bind list
```

Changes something: no.

### `terminal bind add`

```
ec-ctl terminal bind add [--table T] CHORD ACTION... [--mode M] [--no-repeat] [--release] [--global] [--performable] [--unbind]
```

Add a bind; each ACTION is one quoted argument.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid
- `--table T`: key table (default: the root binds)
- `--mode M`: terminal mode the bind applies in
- `--no-repeat`: do not repeat while held
- `--release`: fire on key release
- `--global`: global bind
- `--performable`: only consume the key if the action can run
- `--unbind`: unbind the chord

```sh
ec-ctl terminal bind add ctrl+shift+t tab.new
```

Changes something: yes.

### `terminal bind set`

```
ec-ctl terminal bind set [--table T] INDEX [--chord C] [--action A]... [--mode M] [--repeat on|off] [--release on|off] [--global on|off] [--performable on|off] [--unbind on|off]
```

Change a bind; --action replaces all its actions.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid
- `--table T`: key table (default: the root binds)
- `--chord C`: new key chord
- `--action A`: action; repeat for several
- `--mode M`: terminal mode the bind applies in
- `--repeat on|off`: repeat while held
- `--release on|off`: fire on key release
- `--global on|off`: global bind
- `--performable on|off`: only consume the key if the action can run
- `--unbind on|off`: unbind the chord

```sh
ec-ctl terminal bind set 0 --chord ctrl+shift+y
```

Changes something: yes.

### `terminal bind rm`

```
ec-ctl terminal bind rm [--table T] INDEX
```

Remove a bind.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid
- `--table T`: key table (default: the root binds)

```sh
ec-ctl terminal bind rm 0
```

Changes something: yes.

### `terminal bind mv`

```
ec-ctl terminal bind mv [--table T] INDEX up|down
```

Move a bind one place.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid
- `--table T`: key table (default: the root binds)

```sh
ec-ctl terminal bind mv 1 up
```

Changes something: yes.

### `terminal table list`

```
ec-ctl terminal table list
```

Key tables.

```sh
ec-ctl terminal table list
```

Changes something: no.

### `terminal table add`

```
ec-ctl terminal table add NAME
```

Add an empty key table.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl terminal table add leader
```

Changes something: yes.

### `terminal table rm`

```
ec-ctl terminal table rm NAME
```

Remove a key table and its binds.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl terminal table rm leader
```

Changes something: yes.

### `terminal rule list`

```
ec-ctl terminal rule list
```

Rules, in the order they run.

```sh
ec-ctl terminal rule list
```

Changes something: no.

### `terminal rule add`

```
ec-ctl terminal rule add NAME --on EVENT [--where EXPR] --do ACTION... [--allow-input] [--allow-spawn]
```

Add a rule.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid
- `--on EVENT`: what triggers the rule
- `--where EXPR`: condition on the event
- `--do ACTION...`: what to do; repeat for several
- `--allow-input`: let the rule send input
- `--allow-spawn`: let the rule start programs

```sh
ec-ctl terminal rule add bell-note --on bell --do 'notify title=ding'
```

Changes something: yes.

### `terminal rule set`

```
ec-ctl terminal rule set NAME [--name NEW] [--on EVENT] [--where EXPR] [--do ACTION]... [--allow-input on|off] [--allow-spawn on|off]
```

Change a rule; --do replaces all its actions.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid
- `--name NEW`: new name
- `--on EVENT`: what triggers the rule
- `--where EXPR`: condition on the event
- `--do ACTION`: what to do; repeat for several
- `--allow-input on|off`: let the rule send input
- `--allow-spawn on|off`: let the rule start programs

```sh
ec-ctl terminal rule set bell-note --on bell
```

Changes something: yes.

### `terminal rule rm`

```
ec-ctl terminal rule rm NAME
```

Remove a rule.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl terminal rule rm bell-note
```

Changes something: yes.

### `terminal rule mv`

```
ec-ctl terminal rule mv NAME up|down
```

Move a rule one place.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl terminal rule mv bell-note up
```

Changes something: yes.

### `terminal profile list`

```
ec-ctl terminal profile list
```

Profiles in the user file.

```sh
ec-ctl terminal profile list
```

Changes something: no.

### `terminal profile add`

```
ec-ctl terminal profile add NAME [--inherits P] [--sticky] [--match JSON]... [--key PATH=VALUE]...
```

Add a profile. A match is JSON with host, job, user, path.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid
- `--inherits P`: parent profile
- `--sticky`: keep the profile once matched
- `--match JSON`: match condition; repeat for several
- `--key PATH=VALUE`: setting the profile overrides

```sh
ec-ctl terminal profile add work --match '{"host":"*.corp"}'
```

Changes something: yes.

### `terminal profile set`

```
ec-ctl terminal profile set NAME [--inherits P] [--sticky on|off] [--match JSON]... [--no-match] [--key PATH=VALUE]... [--unset-key PATH]...
```

Change a profile; --match replaces all matches, --inherits '' clears the parent.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid
- `--inherits P`: parent profile
- `--sticky on|off`: keep the profile once matched
- `--match JSON`: match condition; repeat for several
- `--no-match`: remove all match conditions
- `--key PATH=VALUE`: setting the profile overrides
- `--unset-key PATH`: drop an override

```sh
ec-ctl terminal profile set work --sticky on
```

Changes something: yes.

### `terminal profile rm`

```
ec-ctl terminal profile rm NAME
```

Remove a profile.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl terminal profile rm work
```

Changes something: yes.

### `terminal profile mv`

```
ec-ctl terminal profile mv NAME up|down
```

Move a profile one place.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl terminal profile mv work up
```

Changes something: yes.

### `terminal open list`

```
ec-ctl terminal open list
```

Open-with rules.

```sh
ec-ctl terminal open list
```

Changes something: no.

### `terminal open apps`

```
ec-ctl terminal open apps [MIME]
```

Installed apps and the types they declare.

```sh
ec-ctl terminal open apps image/png
```

Changes something: no.

### `terminal open add`

```
ec-ctl terminal open add MIME HANDLER [PLACEMENT]
```

HANDLER is apoth-icat, apoth-play, opener or a .desktop id; PLACEMENT float, inline or window.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl terminal open add 'image/*' apoth-icat float
```

Changes something: yes.

### `terminal open set`

```
ec-ctl terminal open set MIME [--mime NEW] [--handler H] [--placement P]
```

Change an open-with rule.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid
- `--mime NEW`: new MIME type
- `--handler H`: program that opens it
- `--placement P`: float, inline or window

```sh
ec-ctl terminal open set 'image/*' --placement window
```

Changes something: yes.

### `terminal open rm`

```
ec-ctl terminal open rm MIME
```

Remove an open-with rule.

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl terminal open rm 'image/*'
```

Changes something: yes.

### `terminal get`

```
ec-ctl terminal get KEY
```

A plain terminal setting (`apoth config get`).

```sh
ec-ctl terminal get font.size
```

Changes something: no.

### `terminal set`

```
ec-ctl terminal set KEY=VALUE...
```

Write plain terminal settings (`apoth config set`).

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl terminal set font.size=13
```

Changes something: yes.

### `terminal unset`

```
ec-ctl terminal unset KEY
```

Back to the default (`apoth config unset`).

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl terminal unset font.size
```

Changes something: yes.

### `terminal add`

```
ec-ctl terminal add KEY ITEM
```

Add to a list setting (`apoth config add`).

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl terminal add font.fallback Iosevka
```

Changes something: yes.

### `terminal remove`

```
ec-ctl terminal remove KEY ITEM
```

Remove from a list setting (`apoth config remove`).

- `--dry-run`: report what would happen and write nothing; exit 1 if the result would be invalid

```sh
ec-ctl terminal remove font.fallback Iosevka
```

Changes something: yes.

### `account list`

```
ec-ctl account list [--json]
```

Claude accounts and their kind (never values).

Runs `ec-secret account`. There is no --dry-run.

```sh
ec-ctl account list --json
```

Changes something: no.

### `account login`

```
ec-ctl account login NAME [--json]
```

sign an account in; asks for the code on the terminal.

Runs `ec-secret account`. There is no --dry-run.

```sh
ec-ctl account login work
```

Changes something: yes.

### `account add-key`

```
ec-ctl account add-key NAME [--stdin]
```

store an API key, read from the terminal or stdin, never argv.

Runs `ec-secret account`. There is no --dry-run.

- `--stdin`: read the key from standard input

```sh
ec-ctl account add-key work --stdin
```

Changes something: yes.

### `account remove`

```
ec-ctl account remove NAME --kind claude-code|api-key [--json]
```

remove an account.

Runs `ec-secret account`. There is no --dry-run.

- `--kind claude-code|api-key`: which credential

```sh
ec-ctl account remove work --kind api-key
```

Changes something: yes.
