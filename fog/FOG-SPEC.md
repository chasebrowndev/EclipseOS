# Fog — Specification

Sep 25, 2026 · Kiel · amended Dec 30, 2026 (everyday tools, accessibility, opt-in search index, picker look, Finder and Explorer style navigation)

## Overview

Fog is EclipseOS's native file manager and system file picker. It is a Rust daemon plus an iced UI, dark glass by default, equally at home with a mouse or the keyboard, and configured entirely in KDL. With the fog-activity add-on installed it also shows, at a glance, which files agents are working on.

**Goals**

- Feel instant: first frame within one refresh of the keypress. Cached folders paint before the disk is touched.
- Never lose data: every destructive action is undoable or explicitly confirmed.
- One look everywhere: Fog is also the Open/Save dialog for every app, via xdg-desktop-portal.
- Transparent config: every option has a written default in one KDL file. There are no hidden settings.
- Agent-native: agents act through the same undoable pipeline as the user (via `agentd`), and the user can see where agents are working without the agents spending tokens on it.

**Non-goals (v1)**

- Desktop icons or wallpaper management.
- A search index that is on without the user's choice. The index is opt-in (see Search index).
- Cross-platform support. Fog targets EclipseOS (Linux, Wayland, the EclipseOS compositor).
- Plugin loading of arbitrary native code.
- Reviewing, diffing or reverting agent edits. Fog shows where agents are working, nothing more.

## Implementation guide

Read this section first. The rest of the spec is the reference.

**Workspace layout** (one Cargo workspace)

```
fog/
  crates/
    ec-fog-proto/      # IPC message types, versioned; no I/O
    ec-fog-daemon/     # ec-fogd binary: backends, cache, watch, jobs, journal, thumbnails
    ec-fog-ui/         # iced app: windows, views, input, animation
    ec-fog-widgets/    # virtual list, spring, drag and elide widgets
    fog-cli/        # `fog` binary
    fog-portal/     # xdg-desktop-portal FileChooser backend
    fog-pub/        # eclipse_semantic_v1 publisher
    fog-elevate/    # polkit-spawned root helper (minimal, audited)
    ec-fog-remote/  # one worker process per remote connection: sftp, smb, mtp
    fog-activity/   # agent views; always built, inert until the activity-lens hook is on
    fog-activityd/  # the fog-activity add-on: agentd subscription, replay log, fog.* MCP bridge
    ec-fog-bench/      # latency and frame-time benchmarks
  config/fog.default.kdl
```

**Features**: `mtp` (phones, after release). Base builds must compile and pass tests without it. SFTP and SMB are pure Rust and always built. Agent integration is not a feature: it is the fog-activity add-on (ADR 0066), a separate package.

**Invariants (never violate)**

- `ec-fogd` never runs with privileges. Only `fog-elevate` runs as root, and only for the lifetime of one elevated tab.
- The UI thread never does filesystem I/O or sorting. All of it happens in `ec-fogd`.
- Every file mutation goes through the job queue and the undo journal. Drive mount, unmount and eject go through the job queue too, with no undo (§Mounts). No direct writes from the UI, CLI or portal.
- Renames use `RENAME_NOREPLACE`. No code path may silently overwrite a file.
- Unknown config keys are errors, and the last valid config stays active.
- `fog`, `ec-fogd` and `ec-fog-ui` contain no `agentd` client code. Only `fog-activityd` talks to `agentd`.
- Agents never reach `fogd.sock`. Agent calls arrive only via `agentd`.

**Start here: M0**

1. `ec-fog-proto`: `ListDir`, `DirSnapshot`, `DirDiff`, `Stat` messages, length-prefixed framing, version header.
2. `ec-fog-daemon`: `LocalBackend::list` using `getdents64` (phase 1 only), LRU cache, socket server.
3. `ec-fog-ui`: one window, a virtualized list rendering `DirSnapshot` and applying `DirDiff`.
4. `ec-fog-bench`: cold/warm listing for 1k and 10k entries against the budgets in Performance model.

M0 is done when `ec-fog-bench` meets the 1k/10k budgets. Then follow the milestone table in order.

## Architecture

One long-lived daemon, `ec-fogd`, owns all state and I/O. Every other component is a thin client over a Unix socket.

```mermaid
flowchart LR
  UI[ec-fog-ui<br/>iced windows] --> D
  CLI[fog CLI<br/>user + scripts] --> D
  P[fog-portal<br/>FileChooser backend] --> D
  AG[agentd] --> FA[fog-activityd<br/>MCP bridge + activity] --> D
  D[ec-fogd] --> FS[Local FS<br/>getdents64 / statx / io_uring]
  D --> G[ec-fog-remote workers<br/>sftp, smb, mtp]
  D --> W[inotify]
  D --> T[Thumbnailer pool]
  UI --> PUB[fog-pub<br/>eclipse_semantic_v1]
```

Clients send requests and subscribe to change streams. After the first full listing, `ec-fogd` pushes only diffs.

| Component | Crate | Responsibility |
| --- | --- | --- |
| `ec-fogd` | `ec-fog-daemon` | Directory cache, watching, operation queue, undo journal, thumbnails, mounts, trash |
| `ec-fog-ui` | `ec-fog-ui` | iced frontend: windows, views, input, animation. Holds no authoritative state |
| `fog` | `fog-cli` | Command-line client for the user and user scripts. Not reachable from agent sandboxes |
| `fog-portal` | `fog-portal` | `org.freedesktop.impl.portal.FileChooser` backend. Opens picker windows via `ec-fog-ui` |
| Protocol | `ec-fog-proto` | Shared, versioned message types. serde over length-prefixed frames |
| Publisher | `fog-pub` | Describes Fog's windows (current folder, selection, view) over `eclipse_semantic_v1` (COMP-09) |

Agents never talk to `ec-fogd` directly. `agentd` passes their MCP calls, and streams file-activity events, to `fog-activityd`, which relays calls to `ec-fogd` (see Agent and scripting interface, and Agent activity).

**IPC**

- Socket: `$XDG_RUNTIME_DIR/fog/fogd.sock`, mode 0600. Callers are verified with `SO_PEERCRED`.
- Encoding: length-prefixed frames. Binary (postcard or bincode) for UI traffic, JSON for the CLI.
- Every message carries a protocol version. `ec-fogd` rejects unknown major versions.
- Lifecycle: `ec-fogd` starts as a socket-activated systemd user service at session start. The UI process can be kept warm and pre-spawned so windows open within one frame.

## Filesystem backend

Local paths go through pure Rust and raw syscalls. Remote URIs go through pure-Rust protocol crates in worker processes. No GLib, GVfs or KIO: those were studied as prior art, not used (owner decision, Dec 30, 2026: avoid system package dependencies; crate dependencies are fine).

**Backend trait**

All access goes through a `Backend` trait (`list`, `stat`, `read_range`, `copy`, `move`, `trash`, `watch`) with two implementations. Requests are routed by URI scheme: `file://` goes to `LocalBackend`; `sftp://`, `smb://` and (after release) `mtp://` go to `RemoteBackend`.

**LocalBackend**

- Enumerates with `getdents64`. Its `d_type` field tells file, directory or symlink apart without a stat call.
- Fetches metadata with `statx`, batched through io_uring, only for rows that need it (see Performance model).
- Copies with `copy_file_range`, which reflinks on btrfs/XFS where supported, and falls back to a buffered copy. Sparse files are preserved with `SEEK_DATA`/`SEEK_HOLE`.
- Renames with `renameat2` and `RENAME_NOREPLACE`, so a race never silently overwrites a file.

**RemoteBackend**

- One worker process per connection, `ec-fog-remote`, started and supervised by `ec-fogd` (from KIO's protocol workers): a hung or crashing share never stalls or takes down the daemon, and its jobs fail with a clear message instead.
- SFTP (before release): `russh` and `russh-sftp`. Logins by password, key or the SSH agent. A new host key is shown once for the user to accept and then kept in `~/.ssh/known_hosts`; a changed key is refused with a plain warning.
- SMB (before release): the pure-Rust `smb` crate (smb-rs): SMB 2 and 3, NTLM and Kerberos logins, encryption. It may be adopted only once its licence passes `cargo deny`. Users connect by address (`smb://nas/share`) from the sidebar's Connect to server; finding shares on the network automatically comes later.
- Phones (after release, `mtp` feature): the pure-Rust `mtp-rs` crate over `nusb`. Fog ships its own udev rule so the person at the machine can reach a plugged-in phone. libmtp's per-device quirk list is the reference for phones that bend the protocol.
- Passwords: asked in a Fog sheet with a Remember switch, and saved only to the system keyring through the Secret Service, never to a file (from GVfs's mount operation: the backend asks the app, the app asks the user).
- Opening a remote file in another app: `ec-fogd` copies it to a private cache, opens the copy, and if the app saves it, uploads the change back after asking once (KIO's approach). Fog's own preview and Quick Look read remote files directly.
- Connected servers appear in the sidebar's Drives section with a disconnect button, and are reconnected on demand.

**Trash**

Implemented in-house per the freedesktop Trash spec: `~/.local/share/Trash` for the home filesystem and `$topdir/.Trash-$uid` on other mounts. The `.trashinfo` file is written before the file moves. Remote locations have no trash: deleting there says so and requires confirmation.

**Mounts**

Removable drives are handled via udisks2 over D-Bus (`zbus`): list, mount, unmount and eject, with events pushed to clients. udisks2 is the one system package Fog depends on (owner decision, Dec 30, 2026): mounting needs root, and a well-tested privileged service is safer than a mount helper of Fog's own. Fog never mounts anything itself. Drives mount under `/run/media/$USER`, and a plugged-in drive appears in the sidebar at once.

Mount, unmount and eject are jobs in `ec-fogd`'s queue (owner decision, Dec 31, 2026): they show in the job tray and can be cancelled while they wait. They are never journaled, so they have no undo and no undo bar; the sidebar says how each one went.

- An unmount or eject waits until every queued, running, paused or conflict-blocked job whose source or destination is on one of the drive's mount points has ended. An eject takes every partition of the drive. The tray says it is waiting and for how many jobs (`Waiting`).
- Cancelling the waiting unmount or eject leaves those jobs running.
- While an unmount or eject is pending, new jobs that touch the drive are refused with a plain error, and so is a new mount, unmount or eject of it. The eject cannot be starved or race a new copy. The check and the registration are one step in the daemon.
- Devices are compared by device id (`st_dev`) after symlinks are followed, not by path prefix.

## File operations

Every change to files is a job in `ec-fogd`'s queue with an entry in the undo journal, whether it comes from the UI, the CLI, the picker or an agent. Drive mount, unmount and eject are jobs in the same queue with no undo entry (see Mounts).

```mermaid
stateDiagram-v2
  [*] --> Queued
  Queued --> Running
  Running --> Paused
  Paused --> Running
  Running --> Conflict
  Conflict --> Running: user/agent resolves
  Running --> Done
  Running --> Failed
  Running --> Cancelled
  Done --> [*]
```

**Queue**

- Job types: copy, move, rename, batch rename, trash, permanent delete, mkdir, create file, restore from trash, compress, extract, set permissions, set tags.
- Concurrency: one running job per destination device by default. Jobs on independent devices run in parallel.
- Progress (bytes, files, current path, ETA) streams to all subscribers. The UI shows it in a glass tray.
- Pause and cancel take effect between chunks (default chunk 8 MiB) and between files.

**Conflicts**

- On a name collision, the job pauses in `Conflict` and asks: replace, skip, keep both (`name (2).ext`), or merge (directories). "Apply to all" is offered.
- Headless callers (CLI, agents) must pass a policy up front (`--on-conflict skip|rename|replace|fail`). The default is `fail`.

**Moves across devices**

Copy everything, `fsync` the destination, verify sizes, then remove the sources. A failure partway through leaves the sources intact and cleans up partial destination files.

**Undo journal**

- Stored at `$XDG_STATE_HOME/fog/journal` (append-only). Keeps the last 200 operations or 30 days.
- Undo applies the inverse: rename back, move back, restore from trash, or trash the copies.
- Permanent delete and replace-on-conflict can't be undone, and always require confirmation from a human (see Agent and scripting interface).
- Undo refuses if the target changed since the operation (mtime/inode check), and explains why.

**Batch rename**

- Selecting two or more items and pressing Rename (F2, the context menu or the palette) opens a batch rename sheet instead of the inline field.
- Modes: find and replace (plain text, with an optional regular expression switch), a new name with a number (`Holiday {n}`, start and padding set in the sheet), add text before or after, and change case. Extensions are kept unless the user unticks "Keep extensions".
- The sheet shows every old and new name side by side before anything changes. Names that collide, are empty or contain `/` are marked and the Rename button stays off until none are left.
- It runs as one job with one undo entry. Every rename still uses `RENAME_NOREPLACE`; a name taken by another process mid-job pauses the job in `Conflict`.

**Archives**

- Compress: the context menu offers Compress, which makes `name.zip` beside the selection (one item) or `Archive.zip` (several). The sheet lets the user pick `.zip` or `.tar.zst` instead. Never overwrites: a taken name gets ` (2)`.
- Extract: opening an archive offers Extract here, which unpacks into a new folder named after the archive, so loose files never spill into the current folder. Formats: `.zip`, `.tar`, `.tar.gz`, `.tar.xz`, `.tar.zst`, `.tar.bz2`, `.7z`. Encrypted archives ask for the password in a Fog sheet; it is never logged or stored.
- Browse: Space (Quick Look) on an archive lists its contents without extracting.
- Safety: entries with absolute paths, `..` components or links pointing outside the target are refused and named in the job's result (no zip-slip). Extraction respects free space and stops with a clear message when the disk is full.
- Both are jobs with progress in the tray, cancellable between entries, and undoable (undo trashes the archive or the extracted folder, after the usual mtime/inode check).

**Properties**

- A Properties panel (context menu, `alt+enter`, or the palette) shows, for one item: name, kind, size, location, created, modified and accessed times, owner and group, permissions, link target for a symlink, and the app that opens it (with a Change button that opens the Open with chooser). For a folder, its total size and item count are counted by `ec-fogd` in the background and fill in as they arrive.
- For several items it shows the count, the total size and the shared values, and lets the user change what they share.
- Permissions are shown in plain words (Owner can read and write; Others can read) with an Advanced toggle for the full read/write/execute grid. Changing them is a job and undoable. Items the user doesn't own show permissions read-only, with an Unlock button (see Privileged access).
- The panel is a floating glass sheet on the right of the window, so the list stays visible and the panel follows the selection while open.

**Tags and stars**

- Any file or folder can be starred. Starred items appear together in a Starred place in the sidebar.
- Tags: named colour tags the user creates (a few ship as examples: Red, Orange, Green, Blue, Purple). A file can carry several. Tags show as small dots on the row, and each tag can be pinned to the sidebar as a place.
- Storage: the freedesktop `user.xdg.tags` extended attribute where the filesystem supports it, so tags move with the file; otherwise Fog's own store in `$XDG_STATE_HOME/fog/tags`, keyed by device and inode. Stars are the tag `starred`.
- Adding or removing a tag is a job and undoable. Search and the search index can filter by tag.

## Privileged access

Anything the user's own credentials can't read or write requires authentication, every time, for every caller: UI, CLI, picker or agent.

The password unlock ships in v1 (owner decision, Dec 30, 2026), so a folder only an admin can open is never a dead end.

- `ec-fogd` runs as the user and never holds privileges. A directory that returns `EACCES` shows a locked state with an Unlock button, not an error.
- Authentication goes through polkit (`os.eclipse.fog.elevate`, `auth_admin`, never `auth_admin_keep`).
- A successful prompt opens one **elevated tab**. It ends when the tab closes or after 5 minutes idle. Every destructive operation inside it (move, trash, delete, replace, permission change) prompts again.
- `fog-elevate` is trusted computing base: every change to it gets the owner's line-by-line review (F-07 §4), the same as the TCB paths in the root `CLAUDE.md`, and it is never delegated to a subagent.
- Elevated work runs in `fog-elevate`, a short-lived root helper started via polkit. It exposes only list, stat, read, copy, move, trash, delete and chmod/chown, over a pipe to that one tab, and exits with it.
- Elevated tabs are visually distinct: red-tinted glass and a lock badge in the path bar.
- Agents can request elevation, but a human must answer the polkit prompt. The `fog` CLI never accepts a password.
- Elevated operations are journaled. Undoing one requires authentication again.
- Previews and thumbnails of root-only files are never written to the user's thumbnail cache.

**No resident privilege**

No Fog process holds privileges long-term. `fog-elevate` exists only while an elevated tab is open. Directory watching runs unprivileged in `ec-fogd` (see Performance model), so it only ever sees what the user can see.

## Performance model

Fog never blocks a frame and always has something to draw: cached state first, then diffs, with I/O proportional to what is on screen.

**Latency budgets** (one 60 Hz frame is 16.7 ms; targets are for a mid-range laptop with an NVMe drive)

| Action | Target | How |
| --- | --- | --- |
| Window open (daemon warm) | ≤ 1 frame to first paint | Pre-spawned UI process, cached listing |
| Enter cached folder | ≤ 1 frame | Show cached listing, revalidate in background |
| Enter uncached folder, 1k entries | ≤ 50 ms to full list | `getdents64` + `d_type`, no stat for first paint |
| Enter uncached folder, 100k entries | First rows ≤ 50 ms, complete ≤ 1 s | Streamed batches, sort off the UI thread |
| Keypress to selection move | ≤ 1 frame | UI-local state, no round-trip |
| Thumbnail appears | ≤ 150 ms for visible rows | Placeholder icon first, then fade in |

**Techniques**

1. **Two-phase listing.** Phase 1: names and `d_type` from `getdents64`, enough to draw icons and sort by name. Phase 2: `statx` batched via io_uring for size and mtime, visible rows first, the rest in the background.
2. **Cached listings, revalidated in the background.** `ec-fogd` keeps an LRU of listings (default 256 dirs / 64 MiB). A cached folder paints immediately, then the watcher or a rescan sends diffs.
3. **Watching.** `inotify` on every open and cached directory, well within `max_user_watches` for a 256-directory cache. Opening a cached directory also re-checks its mtime with one `statx`, which catches changes missed while it was unwatched or after a watch-limit overflow. No privileged watcher.
4. **Prefetch.** When the pointer rests on a directory for 120 ms or more, or it gets keyboard focus, `ec-fogd` starts phase 1 for it. It also prefetches the parent and the previously visited sibling.
5. **Thumbnails.** A worker pool sized to CPU cores minus one, prioritized visible, then near-visible, then the rest. Uses the freedesktop thumbnail cache (`~/.cache/thumbnails`), so thumbnails are shared with other apps. Native decoders for images, external thumbnailers for video and PDF.
6. **Virtualized views.** Only visible rows or tiles (plus one screen of overscan) exist as widgets. If the pinned iced version has no suitable virtual list, Fog ships its own in `ec-fog-widgets`.
7. **Sorting.** Natural sort (`file2` before `file10`), computed in `ec-fogd` off the UI thread. Results arrive as index permutations.
8. **Motion hides latency.** Transitions (spring-based, 120–200 ms) start on input, not when the data arrives.
9. **Quick Look.** Space previews the selection in a floating glass overlay; arrow keys move through the selection while it is open, and Space or `Esc` closes it. A toolbar button turns on the preview pane, which shows the same preview beside the list. `ec-fogd` renders previews (images, text with syntax highlighting, first page of a PDF, poster frame for audio and video) and caches them. A text preview's body is set in JetBrains Mono, the terminal's monospace face, so indentation lines up; the rest of Fog, the preview's name and its metadata included, stays Onest.

**Benchmarks in CI**: a `ec-fog-bench` suite measures cold and warm listing of 1k, 10k and 100k-entry directories, and frame times while scrolling. A regression over 10% fails the build.

## UI and navigation

Usable by mouse and keyboard alike, modelled on Finder and File Explorer: every common action is on screen (toolbar, right-click menu, sidebar) and also has a key binding and a command-palette entry. One window per task, with tabs. No split pane (owner decision, Dec 30, 2026): two Fog windows side by side do that job. Menus show each action's shortcut beside it, so the keyboard is learned by using the mouse.

**Layout**

- Toolbar, at the top of the window: Back, Forward and Up buttons, then the path bar, then the search field, then a view switch (list, grid) and a New folder button. Buttons have hover states and tooltips with their shortcut.
- Sidebar, in sections: **Favourites** (Home, Desktop, Documents, Downloads, Pictures, Music, Videos, and folders the user pins by dragging them in), **Starred**, **Recent**, **Drives** (each removable drive with an eject button beside it; network locations when connected), **Tags** (pinned tags), and **Trash**. Collapsible, and each section can be folded.
- Main area: one pane with tabs.
- Path bar: breadcrumbs by default. Typing `/` or `~`, or pressing `Ctrl+L`, turns it into an editable path with completion.
- Preview pane: optional, on the right, fed by the Quick Look renderer.
- Status line: item count, selection size, free space, active jobs.
- Undo bar: after any file operation (copy, move, rename, trash, compress, tag change), a small glass bar at the bottom says what happened ("Moved 3 items to Documents") with an Undo button. It fades after a few seconds or on the next action; `Ctrl+Z` still works after it is gone.

**Back, Forward and Up**

- Each tab keeps its own history of visited folders. Back returns to the previous folder; Forward is enabled after Back and steps forward again, through as many Backs as were taken, back to where the user started. Navigating somewhere new after going Back clears the Forward list, as in a browser.
- Holding or right-clicking Back or Forward shows the history as a list to jump to.
- Up goes to the parent folder (from `/boot` to `/`). It is disabled at `/`.
- Keys: Back is `Alt+Left` and `Backspace`; Forward is `Alt+Right`; Up is `Alt+Up` (and `h`/`Left` in the list). Mouse side buttons go Back and Forward.

**Right-click menus**

- On a file or selection: Open, Open with (the default app first, then other apps, then Choose another app), Cut, Copy, Paste, Rename, Duplicate, Compress, Extract here (archives), Move to Trash, Star, Tags, Copy path, custom actions, and Properties last.
- On empty space: New folder, New file, Paste, Sort by, View, Show hidden files, and Open in terminal (when a terminal custom action exists).
- On a sidebar place: Open in new tab, Remove from Favourites (pinned folders), Eject (drives), Empty Trash (Trash).
- Menus are floating glass, open at the pointer, and close on `Esc` or a click outside. The menu key and `Shift+F10` open the menu for the selection.

**Mouse selection**

- Click selects one item; `Ctrl`-click adds or removes one; `Shift`-click selects a range.
- Dragging from empty space draws a selection box, and the list scrolls when the box reaches an edge.
- Double-click or `Enter` opens.

**Views** (remembered per folder, default from config)

| View | Use |
| --- | --- |
| List | The default. Sortable columns (name, size, modified, type) |
| Grid | Media folders. Thumbnails, adjustable size. Folders that are mostly images or videos open in grid the first time |

The view switch's two cells are bound to `view-list` (`Ctrl+1`) and `view-grid` (`Ctrl+2`), and each cell's tooltip shows its chord.
| Columns (Miller) | Later, after v1. Deep hierarchies, as in Finder's column view. Each column is a virtualized list |

**Keyboard model**

- Movement: arrows and `h j k l`. `Enter`/`l` opens, `h`/`Left` goes up, `Backspace` goes back (see Back, Forward and Up).
- Type-to-filter: typing puts the text in the toolbar's search field and filters the current folder live (fuzzy). `Esc` clears.
- Command palette (`Ctrl+P` / `:`): every action by name, including custom actions.
- Selection: `Space` toggles Quick Look, `v` enters visual/range select, `Ctrl+A` selects all.
- Every built-in action's chords are in `abyss.kdl`'s `fog` block (`fog.bind.<action>`, §Configuration). Hard-coded, and not bindable: `Esc`; the text keys of the name and search fields; the keys of open menus, dialogs and the preview (arrows, Enter, Tab, PageUp and PageDown, and the `y` that confirms an overwrite); typing `/` or `~` to start a path in the filter; the grid's sideways keys (`h`, `l` and the arrows step a cell in the grid, as `parent` and `open` do in the list); and the jobs tray's `p`, `c` and `x` while the tray has focus. Each of these is text, a dialog or overlay control, or a key whose meaning depends on the mode it is in, and one chord maps to one action.

**Search**: the search field is always visible in the toolbar (`Ctrl+F` focuses it). It is a live filter in the current folder, with a one-click "Search everything below" that runs a recursive search; results show each item's folder. The same recursive search is also on `/` in the palette, and walks with `ignore`-style rules and streams results. With the search index on, the same search also returns matches from the index at once, across every indexed folder.

**Search index (opt-in)**

- Off by default. Fog offers it once, the first time it opens, in one sheet: what it does, roughly how much disk it uses, and two buttons, Turn on and Not now. The same choice is a switch in Settings (Fog's section) and the `search.index` key. Not now is remembered and never asked again.
- What it covers: names, kinds, sizes, dates and tags of the user's home folder, plus any folders the user adds. Hidden folders, caches and build output are skipped by default. File contents are a second, separate opt-in (`search.contents`), off even when the index is on.
- How it runs: inside `ec-fogd`, as the user, never with privileges, at idle CPU and I/O priority. It pauses while the system is busy or on battery below 20%, and keeps up through the same inotify watching Fog already uses.
- Where it lives: `$XDG_CACHE_HOME/fog/index`. Turning the index off deletes it. Nothing about the index leaves the machine.
- Elevated tabs and root-only files are never indexed.

**Accessibility and languages**

- Screen readers: every control, row and dialog exposes its role, name and state through AccessKit (AT-SPI on Linux). Rows announce name, kind, size and selection; jobs announce progress at milestones and completion.
- Keyboard: every action stays reachable without a mouse, focus is always visible, and focus order follows the layout.
- Text size follows the system text scale, and layouts reflow instead of clipping. High-contrast and larger-text modes follow the EclipseOS accessibility settings.
- Languages: every user-facing string goes through a message catalog (Fluent), with English as the source. Layout mirrors for right-to-left languages. Dates, numbers and sizes follow the user's locale.

**Window behavior**: Fog sets an app-id (`os.eclipse.fog`) and window hints so Radiant priorities and zones can target it (for example, picker windows float and center).

## Visual design

Glass is the compositor's, and Fog draws none of its own. The window is one lens pane (`ec_ui::glass::root_sole(..).lens(..)`, the same shape as Settings), and the floating surfaces are ec-ui glass panes. Where the compositor draws no glass (blur off, or the session predates it), every ground is solid: an opaque window and opaque sheets with a hairline.

**Layers** (back to front)

1. Window ground: the compositor's lens pane (no client tint over it). Opaque `base` when glass is off.
2. Content: the listing, bare on the window's glass; mostly opaque text, so legibility needs no contrast floor of Fog's own.
3. Floating glass: the places column (ec-ui `sidebar`) and the job tray (`glass_panel`). Sheets (palette, dialogs, name sheet), menus and the drag ghost sit over Fog's own content, which compositor glass cannot blur, so they use ec-ui's near-opaque menu material over a light scrim.
4. Overlays: drag ghost and focus rings, drawn in the same tokens.

**Theming**

- Palette, faces and accent are ec-ui's live theme (ADR 0084), read at draw time, so a theme change reaches the next frame and light mode works. Fog's own tokens are sizes only (row height, column widths, the cursor's inset).
- Corner radius, blur on or off, and the compositor's reduce-motion come from the desktop, read over the control socket (`ec_ui::ipc`). Fog's `appearance` keys (`reduce-motion`, `reduce-transparency`) sit over them: either one snaps the springs, and `reduce-transparency` turns the material off.
- Dark by default. A light variant follows the live theme.

**Icons**: Fog's own pictures (file types, folders, places, the toolbar, the eject cell and the symlink badge) are the shared drawn set, `ec_ui::icons` (docs/ICONS.md), tinted from the theme tokens. Fog does not look them up in the freedesktop icon theme. Application icons (an app's own `Icon=` in "Open with") are the app's and follow the freedesktop theme. Image files show a thumbnail where one exists.

## File picker

`fog-portal` implements `org.freedesktop.impl.portal.FileChooser`, so every portal-aware app (GTK, Qt, Electron, Flatpak) gets Fog as its Open/Save dialog.

- Registered via `~/.local/share/xdg-desktop-portal/portals/fog.portal` and `portals.conf` (`org.freedesktop.impl.portal.FileChooser=fog`), both shipped by EclipseOS.
- Methods: `OpenFile` (single, multiple, directory mode), `SaveFile`, `SaveFiles`. Honors `filters`, `current_filter`, `current_folder`, `current_name`, `choices` and `modal`.
- Picker window: the same UI in a reduced mode, with a filter dropdown and confirm bar at the bottom. It floats centered over the calling app's window (Radiant rule).
- Parent window: `xdg-foreign` makes the picker a transient of the calling app's window.
- The picker opens from the daemon's cache, so it is as fast as the main window.
- Returns `file://` URIs. For sandboxed apps, the portal frontend handles document-portal exports.
- Fallback: if `ec-fogd` is unreachable, `fog-portal` exits with an error so xdg-desktop-portal falls back to the next configured backend (GTK).

**Picker look and search**

The picker is the same base as the Fog window (sidebar, list, glass, keys), but it must look like a dialog at a glance, so nobody mistakes it for a Fog window or the other way round.

- A header row names the request in plain words ("Open a file for Firefox", "Save as"), with the folder's breadcrumbs under it. No tab strip and no job tray.
- A search field sits in the header, always visible, to the right of the title. Typing anywhere in the picker types into it; `Ctrl+F` focuses it. It searches the current folder and everything below it, and the search index too when it is on, with results streaming into the list.
- The bottom confirm bar carries the file name field (Save), the filter dropdown and the accept and cancel buttons. Accept is the only accented control.
- The picker uses a distinct sheet treatment: a slightly deeper tint than the Fog window, a fixed comfortable size centred on the parent, and no window controls besides close.

## Agent and scripting interface

Agents are bwrap-sandboxed and reach the OS only through MCP on their per-agent `agentd` socket. Fog's agent interface is therefore a set of MCP tools that `agentd` passes to `fog-activityd`, which relays them to `ec-fogd`. Without the fog-activity add-on, agents have no Fog tools. The `fog` CLI is for the user and user scripts.

**MCP tools (via `agentd`)**

| Tool | Purpose |
| --- | --- |
| `fog.state` | The focused window's current folder, selection, view and open tabs |
| `fog.open` / `fog.reveal` | Navigate a window / select a file in its folder |
| `fog.select` | Set the selection |
| `fog.pick` | Ask the user to choose. Returns the chosen paths (within the agent's grants) |
| `fog.copy` / `fog.move` / `fog.trash` / `fog.rename` | Queue jobs through `ec-fogd` (undoable, visible in the tray) |
| `fog.undo` / `fog.jobs` | Undo; list or cancel the agent's own jobs |

- Identity is the caller's cgroup principal (`agent-<id>.slice`), stamped by `agentd`. Agents cannot claim an identity. Jobs record the principal and `task_id` (ADR 0048).
- `agentd` checks every path against the agent's `fs.read` / `fs.write` grants before it reaches `ec-fogd`.
- No permanent delete tool is exposed to agents.

**`fog` CLI (user only)**

The same operations as the MCP tools, plus `fog watch`, `fog config`, `fog undo` and `fog rm --permanent`. It talks to `fogd.sock` directly and can't be reached from agent sandboxes. All commands accept `--json`.

**Semantic publishing (`fog-pub`)**

Fog describes its own windows over `eclipse_semantic_v1` (COMP-09): path bar, current folder, selection, view mode and job tray, as nodes in each window's tree. Picker windows carrying a sensitive app's dialog raise their sensitivity level. Redaction follows COMP-02 §7.

**Permissions**

- Agent jobs (trash, move or copy within grants) run without prompts, carry the agent badge in the tray, and are undoable.
- Replace-on-conflict from an agent requires a confirmation click in the UI.
- Anything needing root requires polkit authentication by a human, for every caller (see Privileged access).
- Configurable in KDL. Config can tighten these defaults, never loosen them.

**Custom actions**: commands defined in KDL, shown in the context menu and palette. They run with the selection passed as arguments and in the environment (`FOG_SELECTION`, `FOG_CWD`). No native plugin loading in v1.

## Agent activity (fog-activity add-on)

At a glance, Fog shows which files agents are working on right now and where they have been. It does not diff, review or revert agent edits. The add-on is its own package, which the Agentic install profile selects. It lives in the same window behind a lens pill bar (`User | Claude | Agent-Y | …`) and is drawn purely from `agentd` events, so agents spend no tokens on it.

**Packaging**

- One kind of add-on (ADR 0066). The `fog-activity` package ships `fog-activityd` (the `agentd` activity subscription, the replay log and the `fog.*` MCP bridge), its user unit, and a manifest `/usr/share/eclipse/addons/fog-activity.kdl` naming the `activity-lens` hook.
- Fog always carries the lens views (`fog-activity` crate) because Wayland has no way for one app to draw inside another's window. They are a hook: with no installed manifest naming `activity-lens`, Fog shows no pill bar at all, not an empty one, and opens no connection to `fog-activityd`.
- With the hook on, `ec-fog-ui` reads events and replay logs from `fog-activityd` over its socket. Installing or removing the package turns the lens on or off live; config and state carry over.
- Why not a runtime plugin: Rust has no stable ABI for dynamic loading (ADR 0041).

**Lens pills**

- A glass segmented control at the top center: **User** first, then one pill per agent that has a task in retention, ordered by most recent activity. Hidden entirely when there are no agent tasks.
- Each agent pill shows only its colour dot and name, and breathes while that agent has live events.
- `Ctrl+Shift+1…9` selects a lens. Switching is a 180 ms glass cross-fade that keeps the sidebar, path bar and selection in place. (`Ctrl+1` and `Ctrl+2` are the list and grid views, §UI and navigation, so lenses take the shifted chords.) The chord grammar does not yet bind Shift with a digit (`shift+1` is refused as a config error, since Shift turns the digit into `!`); the lens binding needs that before it ships.
- **User lens** is the normal explorer, with an optional thin colour bar on rows an agent is touching live (can be turned off).
- **Agent lens** adds a second segmented control, **Map · Files · Graph · Detail** (Map is the default), plus a task picker (the live task or any past task in retention) and the replay scrubber.

**Views (agent lens)**

| View | What it shows |
| --- | --- |
| Map | Fog-of-war treemap of the agent's granted subtree. Everything starts frosted. Reads thin the fog. Sweeps pass as a radar wave that thins a whole subtree evenly. Writes fully clear a cell and make it glow in the agent's colour. Heat decays over ~30 s, but cleared areas stay clear for the task. Creates bloom, deletes leave a scorch outline, renames streak between cells |
| Files | The normal explorer scoped to the agent's grants: a live colour bar and change icon on written rows, a faint eye icon on read rows, a one-time shimmer plus "412 read · rg" on a swept folder, ghost rows for deletes, `was:` subtitles for renames, activity dots on ancestor folders |
| Graph | Force-directed graph of touched files: solid nodes for writes, hollow for reads, node size = event count. A sweep is one hub node ("rg · src/") with edges only to matched files. Other edges: co-change (same burst, default 10 s), rename/move, faint parent-folder edges |
| Detail | Swimlane timeline, one lane per file: full ticks for writes, thin ticks for reads, and each sweep as one expandable band spanning its duration. Hover shows path, operation, tool and time. Click reveals the file in Files |

**Intensity rule**: read < sweep < write, in every view. A large grep never looks more significant than a single edit.

**Reads and sweeps** come from `agentd` (see ADR 0063). Reads are exact, both through MCP tools and through fanotify marks on the sandbox's own bind mounts. When one process opens 20 or more distinct files within about 1 s, the burst arrives already collapsed into a single Sweep event. It carries the root folder, file count, duration, tool name, and matches when known (MCP search only).

**Shared behavior**

- **Replay:** the scrubber replays a task's event log at 1–60×, and every view animates from it.
- **Live:** new events animate in within one frame of arriving.
- **Follow mode:** Map and Files track the agent's latest path. Navigating manually pauses it.
- **Multiple agents:** each lens is one agent. In the User lens, a file touched by two agents shows a split bar.
- **Inferred activity** (creates, deletes and renames that the sandbox mount marks can't report) uses dashed marks.
- **No interruptions:** no toasts or notifications by default. A task-end notification is available as an opt-in.
- **Reduce motion:** no breathing, pulses or streaks. Heat is shown as static intensity.

**Data**

- `fog-activityd` subscribes to `agentd`'s activity socket and appends events to `$XDG_STATE_HOME/fog/activity/<task_id>.log` for replay (default retention 7 days).
- Events only. Fog needs no file snapshots or content.
- The agent colour comes from the pending EclipseOS decision (VOL1 L4573).

## Configuration

One KDL file, `$XDG_CONFIG_HOME/eclipse/fog.kdl`, hot-reloaded by `ec-fogd`. Every option is listed with its default in the shipped `fog.default.kdl`.

Keyboard shortcuts are not in `fog.kdl`. They are in EclipseOS's one config, `$XDG_CONFIG_HOME/eclipse/abyss.kdl`, in a `fog` block, with the other EclipseOS shortcuts. `ec-fogd` watches that file too and pushes the shortcuts to running windows, so an edit applies live. Every built-in action is a `fog.bind.<action>` key (`ec-ctl config describe fog.bind.view-list`; `docs/CONFIG.md` lists them all). Its value is one or more chords separated by spaces, and `none` unbinds it. The chord grammar is the one the keys below use, shared by both files.

- Parsed with the `kdl` crate into typed structs. Unknown keys are errors reported with line and column, and the previous valid config stays active.
- A chord held by two actions, or a chord that does not parse, is a reported config error. The setting falls back to its default (a clashing custom binding is dropped), and everything else still applies.
- A `keys` block left in `fog.kdl` from before the move is ignored, with a warning that the shortcuts moved to `abyss.kdl`. The rest of `fog.kdl` still applies.
- `fog config check` validates. `fog config defaults` prints the full default file.
- Theme tokens are inherited from the global EclipseOS theme file. `fog.kdl` only overrides.
- Per-folder view state (sort, view mode) lives in `$XDG_STATE_HOME/fog/views`, not in config.

```kdl
view {
    default "list"
    show-hidden #false
    sort "name" natural=#true dirs-first=#true
}

search {
    index #false      // opt-in; offered once on first open
    contents #false   // separate opt-in, only when index is on
}

performance {
    cache-dirs 256
    cache-mib 64
    prefetch-hover-ms 120
    thumbnail-workers "auto"
}

// Shortcuts are in abyss.kdl, not here. In abyss.kdl:
//
//     fog {
//         bind {
//             palette ": ctrl+p"
//             quick-look "none"
//             view-list "ctrl+1"
//             view-grid "ctrl+2"
//             custom "ctrl+t" "Open in Cataclysm"
//         }
//     }
//
// `custom "<chords>" "<name>"` binds an `action` defined below. Its own
// `key=` also still works.

// Agent job policy. Can only tighten the built-in floor.
agents {
    confirm "replace"
}

// Used only while the activity-lens hook is on; accepted and ignored otherwise.
activity {
    user-lens-marks #true
    default-view "map"
    heat-decay-s 30
    notify-task-end #false
    retention-days 7
}

action "Open in Cataclysm" key="ctrl+t" {
    run "cataclysm" "--cwd" "{cwd}"
}
```

## Desktop interop

Fog follows freedesktop conventions wherever another app would otherwise disagree with it.

| Area | Standard | Behavior |
| --- | --- | --- |
| Drag and drop | Wayland DnD, `text/uri-list` | Drag to or from any app. `Ctrl`/`Shift` pick copy or move |
| Clipboard | `text/uri-list` + `x-special/gnome-copied-files` | Cut and paste work with GTK and Qt file managers |
| File types | shared-mime-info (glob + magic) | Content sniffing happens only in phase 2 and never blocks first paint |
| Open with | `mimeapps.list`, `.desktop` files | Defaults set in Fog are written to `mimeapps.list` |
| Places | XDG user dirs, `~/.config/gtk-3.0/bookmarks` | Bookmarks shared with GTK pickers |
| Recent files | `recently-used.xbel` | Read for a Recent place, written on open |
| Thumbnails | freedesktop thumbnail spec | Cache shared with other apps |
| Trash | freedesktop Trash spec | Compatible with other file managers' trash |
| Default handler | `inode/directory` | EclipseOS sets Fog as the default app for folders |

## Milestones and open questions

Build the daemon and the fast path first. The glass and the picker come after the core feels instant.

| Milestone | Scope | Exit criteria |
| --- | --- | --- |
| M0 — Skeleton | `ec-fog-proto`, `ec-fogd` with LocalBackend listing + cache, minimal iced list view | Budgets met for 1k/10k dirs in `ec-fog-bench` |
| M1 — Daily driver | Job queue, conflicts, trash, undo journal, watching, keyboard model, config | Used as the only file manager for 2 weeks without data loss |
| M2 — Glass | Floating glass layers, theming from the EclipseOS theme, thumbnails, Quick Look | Contrast floor passes; scrolling holds 60 fps with blur on |
| M3 — Picker | `fog-portal`, reduced picker mode, xdg-foreign parenting | Firefox, a GTK4 app, a Qt6 app and a Flatpak all open and save through Fog |
| M4 — Semantic + CLI | `fog` CLI, `fog-pub` over `eclipse_semantic_v1`, custom actions | Fog's tree visible via the semantic protocol; CLI covers all job types |
| M5 — Remote | udisks2 USB mounts, SFTP and SMB in `ec-fog-remote` workers, keyring passwords, open-in-other-app via cache | A USB drive mounts and ejects; an SFTP server and an SMB share browse, copy and open files correctly |
| M9 — Phones (after release) | MTP via `mtp-rs`, udev rule | An Android phone in file-transfer mode browses and copies correctly |
| M7 — Everyday tools | Toolbar with Back, Forward and Up, right-click menus, toolbar search field, sectioned sidebar, undo bar, mouse selection; properties panel, batch rename, archives, tags and stars; elevated tabs (password unlock, `fog-elevate`) | A new user copies, moves, finds and restores files with the mouse alone; each tool works from the right-click menu and the palette, is a job and undoes cleanly |
| M8 — Reach | Accessibility (screen reader, text scale, contrast), translations, opt-in search index with first-open offer | Orca reads every control and row; one non-English locale ships complete; turning the index on and off leaves no data behind |
| M6 — Agents (blocked on `agentd` + ADR 0063) | `fog.*` MCP tools via `agentd`; `fog-activity` add-on: lens pills, Map/Files/Graph/Detail, replay | An agent can find, reveal, move and undo via MCP; a live task's activity shows in every view within one frame |

M7 and M8 come before M6 in build order; M6 waits on `agentd`.

**Open questions**

- [ ] Does the iced version in use have a virtual list that handles 100k rows, or does `ec-fog-widgets` need its own?
- [ ] Should `ec-fog-ui` stay resident (hidden) for instant opens, and what does that cost in memory?
- [ ] ADR 0063: check whether the kernel reports create/delete/rename on fanotify mount marks, and confirm `agentd` holds `CAP_SYS_ADMIN`.
- [ ] The agent colour (VOL1 L4573) must be decided before M6 visuals ship.
- [ ] SMB: does the `smb` crate's licence pass `cargo deny`? If not, SMB waits until a crate that does exists.
- [ ] Archives: is a `.rar` reader with a licence `cargo deny` accepts available, or is `.rar` left out?
- [ ] Accessibility: does the pinned iced expose AccessKit, or does M8 wait on an iced bump (its own PR and ADR)?
