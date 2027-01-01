# Known bugs

Bugs that are understood, reproducible, and not yet fixed. A bug leaves this
file when the fix lands, not when a cause is identified — if it is diagnosed
but unfixed it stays here with the diagnosis attached.

Each entry carries the file and line where the fault lives, how to reproduce
it, and the proposed fix. "Proposed" means exactly that: nobody has committed
to it yet, and an entry with no proposal is more honest than one with a guess.

Found 2026-09-11 by `eclipse-ui-prober` against the recomposed launcher.
LAUNCH-01 through LAUNCH-04 were fixed on 2026-09-13 and removed from this file.
RAISE-01 was fixed on 2026-09-18 and removed.
BLUR-01, LAUNCH-05, and TERM-01 were fixed on 2026-09-22 and removed.
HW-01 through HW-07 (the first Framework install, 2026-09-19) and PKG-01/PKG-02
(updating a live install, 2026-09-22), PKG-03, PKG-04 and CFG-01 were fixed and removed on 2026-09-23; the
rules they left behind are kept below. The full write-ups are in git history
(this file at `20d8e3a`) and `docs/internal/handoff/2026-09-19-greeter-to-abyss.md`.
BLUR-02 and TILE-01 were fixed on 2026-09-23 and removed. BLUR-02 came back and
was fixed for real on 2026-09-28: the line was ec-toasts' idle 1 px
transparent layer, which the compositor blurred; the stack now has no surface
while empty.
TRAY-01 was fixed on 2026-10-06 and removed: the Settings pane remembers
the tray ids it has listed this session.
GLASS-03 (ADR 0127 `set_clip` v2), PROT-01 (COMP-19 TCB hooks wired, e6510f86),
SEC-03 (secret windows withheld; the open bind is ADR 0094's decision), SEC-01 (bind allowlist d2e1597a; password fields skip the IME, ADR 0139; not yet
tried with a real IME), IND-01 (touch and stylus on a lock pill are the compositor's), GPU-01, GPU-02 (94bf0d86) and SEC-04 (full-path exe match, d2e1597a) were found
fixed in the 2026-12-08 staleness sweep and removed.
BLUR-01's fix (opaque sheets, because clients could not tell whether blur was on)
is superseded on 2026-09-29 (C-14): panes read `decoration.blur.mode` and only tint.

---

# First real-hardware install — Framework 13, 2026-09-19

Every bug found taking the 2026.09.19 ISO to a working session on the owner's
Framework 13 (HW-01..HW-07) is fixed. What they leave behind:

- **A shipped bind must name a binary in `eclipseos-meta`'s dependency
  closure** (was HW-04). `default_binds()` spawns `apotheosis` (Super+Q,
  Super+Return) and `ec-launcher` (Super+E, Super+R). `default_bind_spawns_name_shipped_binaries` enforces it against
  `packaging/pkg/eclipseos/PKGBUILD`.
- **User units are enabled by `abyss-session.target.wants/` symlinks the
  packages ship** (was HW-02), not by a user-preset, which only takes effect
  on `systemctl --user preset-all`.
- **A dependency only the dev box has is not a dependency the image has**
  (was HW-01, `xorg-xwayland`).

## H264-01: a malformed H.264 stream panics the media helper

`rust_h264` 0.6.1 panics at `src/cabac.rs:980` on input the `h264` fuzz target can
find within a minute. The panic is in the media helper process, not the terminal.
`apotheosis/fuzz/smoke.sh` lets `h264` warn without failing the job until it is
fixed, which also hides new failures in our wrapper. Proposed: report it upstream.

## MKV-01: hostile block sizes overflow in `matroska-demuxer`

`matroska-demuxer` 0.8.1 computes `stream_position()? + block_size` unchecked
(`lib.rs:1577`, `next_frame`). With overflow checks on, a crafted file panics
the media helper. Found by the `mkv_demux` fuzz target, which warns instead of
failing until this is fixed. Proposed: upgrade or patch the crate in its own PR.

## AV1-01: a malformed AV1 stream aborts the media helper

`rav1d` 1.1.0 panics at `src/decode.rs:4997` (`Option::unwrap` on `None`) on
input the `av1_obu` fuzz target finds within a minute. The panic cannot cross the
`extern "C"` API, so the helper process aborts and the terminal reports
`helper-crashed`. Release builds are affected, not only debug ones. Proposed:
reduce the input, report it upstream, and take the fixed release.

## AV1-02: `rav1d` leaks a placeholder picture on every drain

`dav1d_get_picture` and `dav1d_picture_unref` both write an allocated, empty
picture back into the caller's struct (48 bytes each). No public call frees it,
so `Decoder::drain` (`apotheosis/crates/apoth-media/src/av1.rs`) leaks on every
packet for the life of the helper. Proposed: report it upstream with AV1-01.

`apotheosis/fuzz/smoke.sh` lets `av1_obu` warn without failing the job until
both are fixed.

## Still open from this install

- **`eclipseos-postinstall.sh` on an archinstall btrfs layout is untested.**
  It used to mount the root partition plainly, landing in the top-level
  subvolume. It now mounts the subvolume holding `/etc` (`@` in archinstall's
  layout), then everything the installed `/etc/fstab` names, under `/mnt`
  (2026-10-06). Nobody has walked a btrfs install through it yet; only ext4
  has been. This entry leaves when one has.
- **Remote access is opt-in at install time.** Both script installers
  (`install-eclipseos.sh`, `eclipseos-postinstall.sh`) ask whether to enable sshd. They run on a tty, where nothing pastes, so they
  take no key: password login is allowed from private, link-local and tailnet
  (CGNAT) addresses only, keys from anywhere, never root (2026-10-20; was one
  pasted key, 2026-10-06). `tailscale` is still in no EclipseOS package set; it was what
  made the Framework install debuggable, but sshd on the LAN covers the same
  need without a third-party account. The graphical installer (`ec-setup`)
  deliberately has no remote-access step: whoever installs is at the machine
  (owner decision, 2026-10-18).
  The remote-shell add-on (ADR 0133) is the one place Tailscale is used, and only if the owner
  installs it: an `optdepends`, never a dependency of `eclipseos-meta` or of the add-on, detected
  at run time, with a pointer to Tailscale's own setup guide when it is missing (2026-11-29).

---

# Screen capture — found building blur modes, 2026-09-27

## BLUR-03: a blurred rectangle frames the toast stack

Found 2026-09-28 fixing BLUR-02. While cards show, the compositor blurs the
whole ec-toasts layer (404 x stack height), including the transparent
gaps around and between the rounded cards, so a square blurred slab shows
behind them. Layers are blurred wherever they leave the surface uncovered
(`abyss/crates/ec-abyss-render/src/lib.rs`, the layer pass of `collect_elements`); the toasts surface is larger than what it draws.
**Repro:** translucent window top-right, `notify-send` twice; see the slab
around both cards. **Compositor half fixed 2026-10-06:** abyss implements
`ext_background_effect_v1`
(`abyss/crates/ec-abyss/src/protocols/standard/background_effect.rs`), and a
committed blur region replaces the whole-surface backdrop, live and in
captures. **Still open:** ec-toasts must set a region per card. That is
frontend (`eclipse-frontend`), and the entry leaves when it lands.
**Blocked 2026-10-06 on iced_layershell 0.19.1:** the connection is reachable
(`Settings::with_connection` takes a shared `wayland_client::Connection`, so a
second event queue can bind `ext_background_effect_manager_v1`), but the
layer surface's `wl_surface` is not. `window::run` / raw-handle actions fall
through (`WindowAction::_ => {}` in `multi_window.rs`), and the only callback
into the window, `SetInputRegion`, hands out a `WlRegion`. Smallest fix: a
`LayerShellCustomAction` that runs a `Fn(&WlSurface)` callback (modelled on
`SetInputRegion`), upstream or as a `[patch]`; the rest is client-side only.

**Glass mode, 2026-11-01:** with `eclipse_glass_v1` (ADR 0081), each toast
card is its own pane, and panes replace the layer's whole-surface glass, so the
slab is gone in `glass` mode. The vendored iced_layershell hook
(`shell/vendor/PATCHES.md`) also clears the block above. **Still open in
`frost` mode**, where no panes are drawn and ec-toasts sets no
background-effect region.

---

# Glass panes — found landing `eclipse_glass_v1`, 2026-11-01

ADR 0081, PR #166. Every entry here is open. None blocks the merge: each one
either falls back to how things looked before the change, or is a
visual-polish gap.

## GLASS-02: panes are not clipped to the window's rounded mask

A window pane is clipped to the surface rectangle, not to the window's corner
radius (`insert_panes`, `abyss/crates/ec-abyss-render/src/lib.rs`). On the
Settings pages checked, no pane reaches a corner. One that does (a full-bleed
card, a client with a large radius) shows square glass outside the rounded
corner.
**Proposed:** pass the window's rounding into the pane draw as a second SDF
and take the min.

## GLASS-04: ec-greeter-ui does not repaint when the capability flips

Fixed everywhere else: `ec_ui::glass::capability_changes` wakes the app on a
real flip, and ec-hyperion-bar, ec-launcher, ec-toasts, ec-cheatsheet,
ec-settings, ec-secret-prompt and ec-lock subscribe to it. Watched in the
headless session on the bar and the launcher (glass → off → glass redrew with
no other input); the other five rely on reading iced_winit, iced_layershell
and iced_sessionlock, where any message redraws every window.

**Open:** `ec-greeter-ui` carries its own copy of the glass client (it may not
depend on `ec-ui`) and binds the manager with a plain `Dispatch`, so it has no
wake. It is a fresh process per login and the blur mode cannot change while it
is on screen, so this is likely never reached. Port only if that changes.

## GLASS-05: a toast's pane pops at the end of its fade

`glass_card` and `glass_ground` (`shell/crates/ec-ui/src/widget/parts.rs`)
always send `alpha = 255`. A toast's text fades out, and its glass disappears
in one frame when the card is removed.
**Proposed:** `glass::Pane` already has `.alpha(u8)`. `glass_card` and
`glass_ground` should take an alpha and pass it through, and the toast stack
should feed it from its fade value.
**Update 2026-11-06:** `ec-toasts/src/pane.rs` now passes alpha through, so the pane
should fade with the card. Not yet confirmed visually: captures now draw panes
(6599ae3a).

## GLASS-06: controls still drawing their own ground

These still draw a client fill in glass mode, so they read as dark flat
fields next to glass:
- **Settings dropdowns.** iced `pick_list` in `ec-settings` (`app.rs`,
  `taskbar.rs`, `animations.rs`, `pinned.rs`), the "pop"/"glide" pickers.
  The picker's overlay menu is a separate popup surface.
- **`prompt_cell`** and **`list_row`** in `ec-ui` (`list_row` has no
  ground at all).
- **ec-policy-viewer.** It is on the bind allowlist, but none of its views
  push panes yet.

Frontend work (`eclipse-frontend`). Each one leaves this list when converted.

## GLASS-07: focused-pane rim step is subtle

`glass::look()` (`abyss/crates/ec-abyss-render/src/glass.rs`) lifts the
focused rim to about 77, against about 60 for plain. On a busy backdrop the
current Settings page and the focused chip are hard to tell from their
neighbours. The proposal is to tune the focused rim to about 1.4× plain,
still with no fill brightening beyond the existing lift and no gold
(STYLE.md: glassy, not glowy). It needs an owner look before the numbers
change.

## GLASS-08: unproven limits and modes

- **64-pane cap.** Settings pages have been observed at 15–24 panes. A page
  over the cap never reaches the compositor. `ec_ui::glass` drops panes past
  64 and logs the count, so the panes at the end of the list are left with no
  ground. No page is known to hit the cap, and it has not been tested at the
  limit.
- **Blur and frost unchanged.** The no-capability fallback in `blur` and
  `frost` mode has only been compared by eye in one Settings screenshot. There
  is no pixel diff against main.
- **Cost unmeasured.** ADR 0081 says the per-pane pass is "well inside
  COMP-02 §10". `abyss/bench` has not been run with panes.

## GLASS-09: paperwork

- ADR 0081 is still `proposed`. It becomes accepted when the owner merges
  PR #166.
- COMP-02 §9 and COMP-06 §1 need the Appendix A row for client-declared panes
  (ADR 0081, Consequences).
- `shell/vendor/` patches must be re-applied on any iced_layershell bump
  (`shell/vendor/PATCHES.md`). Upstreaming `SurfaceHook` would retire the
  vendor copy.

---

## Probing notes for the launcher

The Hyprland-host probing recipe (`hyprctl`, `ydotool` scale) that used to sit
here is retired with the Hyprland dev host. One note still holds: the journal
is silent under both `-t ec-launcher` and `-t abyss` for the
whole of a launcher probe. That is correct, not a fault: the launcher holds no
capability, and logging the query would violate the never-log-human-input
invariant. Visual state is the only oracle here, so silence is never evidence
of a dead control in this crate.

---

# Agent seats — found landing M13, 2026-10-06

## XWL-01: X11 gaps left after the 2026-10 game audit

Fixed in that pass: physical motion reaches `zwp_relative_pointer`
(Proton mouse-look), and the pre-map fullscreen request is honoured, from a
pre-map `_NET_WM_STATE` message, from an undecorated screen-sized window
(KWin's "legacy fullscreen") or from a tiled window resizing to the screen
(`abyss/crates/ec-abyss/src/xwayland/xwm.rs`). Still open:
- **Pre-map `_NET_WM_STATE` property alone.** Smithay 0.7.0 never reads the
  property a client writes on a withdrawn window (it tracks only states the
  WM set). A *decorated* window that asks for fullscreen this way maps tiled.
  Wine's fullscreen windows are undecorated and screen-sized, so they are
  caught by the legacy rule. **Proposed:** a Smithay bump, or read the property in a patched
  `update_properties`.
- **`zwp_xwayland_keyboard_grab_v1` is not advertised: decided 2026-10-12,
  by design.** Smithay's grab only pins keyboard focus to the X surface.
  abyss's binding filter still runs first, so shortcut pass-through would
  also need the filter bypassed. X is one untrusted domain (ADR 0026), so
  any X client could take that grab. Nothing in use needs it. If an app
  ever does, the design is a per-app opt-in, default off, with the session
  lock, trusted prompts and a reserved escape chord always exempt.
- **X restack requests are dropped** (`configure_request` ignores `Reorder`).
- **`scaling "client"` takes one scale at Xwayland start**, so outputs with
  mixed scales are wrong until restart (documented in `xwayland/mod.rs`).

## SEAT-01: a new agent seat is announced to every connected client

Narrowed 2026-10-11: `protocols/agent/seat_global.rs` now admits an agent's
`wl_seat` only to clients owning a window its seat capabilities can act on.
Two residues remain, both upstream-blocked on wayland-backend 0.3.17:

- **Timing leak.** The libwayland backend does not filter the announcement
  made while a global is created, so every client connected at that moment
  is told a `wl_seat` appeared. It binds a nameless, device-less decoy and
  learns nothing of the agent, but it learns *that* a seat was made, and
  when. **Repro:** keep a client connected that lists globals as they appear,
  start an agent, call `get_seat`; the client receives a `wl_seat` global.
- **Leaked display.** `get_global_handler` frees a global's user data while
  the `wl_global` still points at it, so agent seat globals live on a hidden
  display (`seat::HIDDEN`) that is leaked and never torn down: one
  `wl_global` per agent seat ever made, one display per thread.

**Proposed:** fix upstream (filter the creation-time announcement; keep the
user data alive in `get_global_handler`), then drop the decoy and the leak.

## SEAT-02: xdg_activation from agent-launched clients is not checked

COMP-04 §7 says an agent-launched client cannot steal human focus through
`xdg_activation`. `protocols/standard/activation.rs` has no notion of
which client an agent launched (agents cannot launch yet), so the rule is not
enforced. It becomes live with agent `launch` (COMP-08); fix it there.


## TASK-01: policyd authenticates its peers by executable, not by unit

policyd now creates a task only from `create_task` on a preview it issued
(`ec-policyd/src/dispatch.rs`, A-08 §5.2); the compositor's commit slot that
sends it is the console wave's T1 (`docs/internal/console-plan.md`).

`policyd.sock` used to admit any session-uid peer. It now gives each
connection a role from the peer's executable (`ec-policyd/src/peer.rs`):
`/usr/bin/ec-abyss`, `ec-agentd` or `ec-brokerd`, and refuses everything
else and everything under `agents.slice`. Two things remain:

- It is an exe check, not the F-05 unit check, because the compositor must
  stay in its logind session scope and so cannot be a unit. A same-uid
  process that can `ptrace` abyss defeats it; that is outside what any
  socket check can stop (Yama `ptrace_scope` ≥ 1 is assumed).
- Dev sessions run binaries from `target/`, which only the `dev-peers`
  feature accepts. Build `ec-policyd --features dev-peers` for `cargo run`;
  the package build never enables it. `packaging/install-session.sh --agents`
  symlinks the session into `target/release` too, so it refuses a policyd or
  brokerd whose `--build-info` is not `dev-peers`.

## BROKER-01: brokerd gaps against S-08

`abyss/crates/ec-brokerd/` lands milestone 19 with these known gaps.

- **No TPM sealing.** Only the software/mock sealer and the Argon2id
  passphrase fallback exist; the daemon uses the passphrase one. S-08 §9.1
  (policy-signed PCR sealing) is open.
- **Peer identity is an exe-path check**, not the F-05 cgroup check, for the
  reason TASK-01 gives for policyd. The proxy's binary name is a guess until
  M20 lands.
- **Transient plaintext outside locked memory.** The CBOR response buffer
  that carries a value to its consumer, the receive buffer for an `add`, and
  the cipher key schedule on the stack are zeroed after use but are not
  `mlock`ed. `RLIMIT_MEMLOCK` must also cover the store (unit sets it).
- **`bound_to` matching choices the spec does not make:** a binding with no
  port means 443 only; `app:<id>` is a third binding form for `field_fill`
  into native apps; `materialize` does not consult `bound_to` (a sandbox env
  var has no host).
- **No swap scan.** The S-08 §8 swap scan on a synthetic run is not
  automated. (`ec-secret add` exists now.)


# Agent batches, generations and locks — found landing M14, 2026-10-06

## BATCH-01: a step that fails while running leaves the steps before it applied

`atomic::commit` asks `policy::enforce::dry_run` about every step (steps 1 and
3 to 8, `seat.atomic` on each target included) before any runs, so a policy
refusal, a prompt or a deferral anywhere in the batch runs nothing. What the
dry run cannot foresee is a step failing as it executes (a `keysym` the keymap
cannot type, the client gone): the steps before it stay applied and the commit
answers `partial:<n>`. Also: `max_frames` is validated and carried, but
delivery is synchronous (0 frames), and an open batch is abandoned after 5 s,
a constant the spec does not give. A prompt or deferral inside a batch is
refused (`needs_prompt:<i>` / `needs_defer:<i>`): owner decision 2026-10-11,
the spec does not say.

## GEN-01: generations track what a toplevel reports, not its tree

COMP-09's semantic tree exists (`protocols/semantic/`) but is not wired into
generations, so a toplevel's generation bumps on a
change of app id, title, geometry, workspace, output or the
maximized/fullscreen/floating/minimized bits (`generation.rs`). A change
inside the client's content that moves none of those is not seen. Needs the
semantic tree's commit counter folded into the hash.

## LOCK-01: a compat lock's routing is human-seat focus only, and queued input can be discarded

`protocols/agent/lock.rs` queues the human's keys, buttons, scrolls, touch
points and tablet tip/button events for the locked window and replays them on
release, and routes the lock holder's acts on that window through the human
seat (`Origin::AgentCompat`, COMP-04 §8). Open: the routed act needs the
human's keyboard focus already on the window (an agent seat may not steal it),
so an agent cannot give an X11 window keys on its own; a `seat-compat lock`
window with no lock held is still acted on through the agent seat; a routed
touch counts as human activity for the idle timer (`inject_touch_*`); and a
tablet tip held while the cursor was on the window but released after it left
is delivered unpaired; an agent button pressed on a code the human already
holds is released with the lock. Queued input is discarded, not delivered, if the
human's focus has left the window by release.

## WAIT-01: wait_for has no semantic or terminal predicates

`node`, `text_contains`, `node_gone` (COMP-09) and `command_finished` are
refused `invalid_argument` "unsupported"; `waited` is not audited beyond the
request's own record. A wait is woken after every loop dispatch round
(`wait::wake` from `agent::flush`) plus one deadline timer, not polled, but
each round with a wait pending evaluates it in full: there is no dirty flag
for scene changes yet.

**Blocked on decisions (spec sweep 2026-12-08), not on code.** The three
semantic predicates and `command_finished` (a command block with `ext.ended`
in the terminal toplevel's tree) must read the same filtered snapshot
`get_tree` gives, so a secret node looks exactly like a missing one
(`node_gone` true, `node` false). That needs the TCB hook `read_tree` wired
with a capability check, which is owner-reviewed, not delegated. To settle
first: (1) P-07 §5 makes every `node` field optional and combinable; COMP-08 §3
reads as one of state/role/name; (2) the gate for a tree read is `scene.wait`
alone, or `scene.tree`/`scene.tree.secret` (VOL1 §2.1), while `read_tree`'s
comment says `scene.read`; (3) `get_tree` is not in the `eclipse_agent_v1` XML
yet (SEM-01); (4) which node id `waited` returns for `text_contains` and
`command_finished`; (5) whether `waited` is audited.

---

# Semantic protocol — found landing M22, 2026-10-06

## SEM-01: the semantic tree is stored but nothing consumes it yet

`protocols/semantic/` serves `eclipse_semantic_v1` and exposes
`capture_facts`, `read_tree`, `request_action`/`take_done` and `focus_hint`,
but the three consumers are TCB or agent-protocol code that has not been
switched over. As of 2026-11-10 `render/capture.rs::semantics_for` calls
`semantic::capture_facts` and the `eclipse_agent_v1` XML carries `get_tree`;
whether `eclipse_agent_seat_v1.action` forwards to a publisher was not
re-checked. Until they do, node-level redaction is not
live and agents cannot read or act on a native tree. **Proposed:** the
TCB-HOOKs in `protocols/semantic/mod.rs`, in that order.

## SEM-02: gaps against COMP-09 §3

- **Commit coalescing** ("at most one visible generation per frame") is not
  done: every `commit` that changes something is published at once.
- **Popup rectangles** are clamped to the toplevel's `bbox()`, not validated
  against the popup's actual geometry, so a menu extending past the window
  has its node rectangle pulled inside it.
- **`registryd` export** of native trees does not exist.
- **`ext.irreversible`** is dropped always: the S-06 taxonomy is not in the
  table until M18.
- **A tree that vanishes holding a secret** (publisher destroyed, replaced)
  keeps its surface covered whole until the surface dies. This is the
  ratchet, and it will cover a legitimate restart of a login window's
  publisher.
- **Staleness** is a surface resize since the last structural commit, only
  while a secret is known; COMP-02 A-10's "surface's current generation" has
  no other definition in the tree today.


## QUEUE-01: the decision queue is the prompt sequence, not a list

COMP-10 §3.13 (Appendix F-12) describes a list of every parked prompt, each
expanding to its full prompt. Consent prompts in v1 have no "decide later",
so the oldest parked prompt is always on screen whenever the seat is free,
and `trusted_ui::queue::open` (Super+Space, `show_decisions`) brings it
forward with Deny focused. A list view needs deferral first.

---

# Protected surfaces — found landing B1 (console wave), 2026-10-06

## PROT-02: gaps against COMP-19

- **Origin is a tag on the state, not a field on every event.** The entry
  point sets `AbyssState::input_origin` for its duration and the deliveries
  read it; an event no entry point tagged reads as `injected` (refused on a
  protected surface in a release build). The control socket's `type_text` and
  `click_at` and `zwp_virtual_keyboard` do not exist yet, so `scripted` and the
  keyboard half of `virtual` have no producer, and `agent_compat` has none
  either: compat locks hold the *human's* input, they do not route agent acts
  through the human seat (LOCK-01). The tags and the drop are ready for them.
- **A toplevel holding a protected subsurface takes no non-physical keys, and
  an agent cannot focus it.** The keyboard focus is the toplevel, and the
  compositor cannot tell which widget the client routes a key to, so the
  whole toplevel is refused. COMP-19 does not say; this is the safe reading.
- **A slot on a popup or a layer surface has no rectangle** (`slot_rect` is
  `None`): only toplevels and their subsurfaces are located.
- **Touch inside a slot's rectangle is dropped, not a click.** COMP-19 §6
  names the pointer.
- **`both continuation and resumes`** has no protocol error in COMP-19 §2: the
  draft is refused (`state(refused, refused)`) and not stored.
- **The fifth slot of a client** is the protocol error `slot_exists`; §8 says
  only "at most 4".
- **A focus change with no input event behind it** (a window mapping, closing)
  may focus a protected surface; only focus caused by an event of a
  non-physical origin is refused.
- **`ec-abyss-wlcs` does not enable `ec-abyss/wlcs`.** Doing so from the
  workspace would unify the feature into every `cargo test --workspace`, and
  the "injected is refused" test would stop running; a conformance run must
  pass `--features ec-abyss/wlcs` itself.

## AGENTD-01: agentd gaps against A-08 and A-01

- **The sandbox has no network and no egress.** Landlock, seccomp,
  `no_new_privs`, `--cap-drop ALL`, `fs.read` binds and `MemoryMax`/`TasksMax`/
  `CPUQuota` on the scope are in (`ec-agentd/src/sandbox.rs`, `launcher.rs`; VOL1
  §7, A-07 §2, §6); the agent runs with `--unshare-net`. A-07's
  `sandbox { net.egress ... }` needs the S-09 egress proxy (milestone 20), which
  does not exist, so a package declaring `net.egress` is refused at launch,
  reason `egress_unavailable` (`Exited{failed}`). So is an unreadable or unknown
  `sandbox { }` key, an `fs.read` that reaches `~/.ssh` and the like
  (`fs_read_forbidden`), and an `fs.write` outside the scratch
  (`fs_write_outside_scratch`). A kernel without Landlock refuses every launch
  (`sandbox_unavailable`); there is no degraded mode outside `dev-unsandboxed`.
  Not done: the filesystem allow-list is built from the manifest's declarations,
  not from the signed grants (agentd does not decode grants); seccomp is a
  fixed deny-list, with no per-package profile; Landlock does not restrict
  `connect()` to a unix socket path before ABI 9 (the MCP socket is the only one
  bound in, so it does not matter); the slice is `agents-<pkg>.slice`, not
  VOL1 §7's `agents.slice/agent-<id>.slice`.
- **agentd's unit allows `AF_NETLINK`.** Agents launch through
  `systemd-run --scope`, so bwrap runs in `ec-agentd.service`'s process tree
  and inherits its `RestrictAddressFamilies`; bwrap brings the sandbox's loopback
  up over `NETLINK_ROUTE`, so the unit allows `AF_UNIX AF_NETLINK` (a launcher
  test holds the two together). The agent's own seccomp then denies every
  netlink protocol but `NETLINK_ROUTE`. Moving the launch to a transient service
  would keep agentd at `AF_UNIX` but loses the scope's child process the reaper
  waits on. Two VOL1 C-00 seccomp items are not enforced: `bind` on families
  other than `AF_UNIX` (seccomp cannot read the sockaddr; it needs Landlock's
  network rules, ABI 4) and denying `pidfd_getfd` and `personality`.
- **Agent chain is a summary.** An agent post carries `min_trust` from the
  task (always `standard` today) and the agent principal as head. Nothing feeds
  the real S-07 chain in, so `min_trust` never reads `untrusted`.
- **No continuation context.** A-08 §5.3's first `context` message is not
  written: agentd is not given the predecessor's summary or chain.
- **Session records are MCP-level, not model-level.** agentd writes
  `$XDG_STATE_HOME/eclipse/sessions/<task>/record.jsonl` (0700/0600, append-only,
  30-day retention, removed by `delete_session`): every request and response on
  the task's MCP socket plus every conversation message, which now includes
  `inference.complete` calls and the router's answers (ADR 0076), so a model
  reply is in the record as the MCP result. The model's own thinking and any
  context an agent keeps without sending it through agentd are not in it. I-02's
  `Model` provenance links are not stamped into the audit chain yet: the call
  and reply exist in the session record only, and agentd emits no audit record
  for an inference call. A task resumed with
  `resumes` gets the extra tool `session.restore` (once; the old entries and
  then the boundary marker). The record stops at 32 MiB per task. Not done:
  `list_sessions` marks `eligible` from the manifest's `resumable` (default true
  for `local`, false otherwise, F-24), the install, and a record on disk, but not
  from the close reason (agentd is not told an S-11 I3/I5/I6 closure, A-08
  §5.4); the first `human` message carrying an optional new instruction and
  the slot's statement are policyd's and the console's, not agentd's; a resumed
  task's `min_trust` is copied from the old task, which today is always
  `standard` (the previous bullet), or `untrusted` when the old task is unknown
  to agentd; the console divider for `resumes` is the console's.
- **A task open at restart is closed.** agentd marks it `closed`, reason
  `agentd_restart`, and sends policyd `Exited{failed}` once the link is up
  (queued until then). The agent's scope is not reaped by name or by search.
- **`pending_decisions` per task is 0.** Only the global count reaches agentd
  (`decisions_pending`), and A-08 §7's per-task figure has no source.
- **`ec-ipc` has no `decisions_pending` event kind.** agentd reads that
  stream on its own connection instead of through `ec_ipc::Client`.
- **Quota breach audit body.** A breach is a `channel` record with
  `op: "quota_exceeded"` and `msg_id: 0`; the C2 contract names only
  `post|read`. policyd must accept the third op.
- **SIGTERM stops agents; SIGKILL does not.** A crashed agentd leaves agent
  scopes running until their tasks close.


## SLOT-01: commit slot gaps against COMP-19

- **Occlusion is by windows only.** A layer surface above the host (a
  panel, a notification) does not count as occluding the slot. The card is
  not drawn while a window overlaps it, rather than drawn dimmed (§7), because
  the trusted pass composites above every client.
- **Whole-window exclusion.** A window holding any protected surface is
  left out of capture and out of every agent's scene as a whole, not just
  its protected subtree (`render/capture.rs`, `policy/scene.rs`). Stricter
  than §4 and §1; the console's panes are all protected anyway.
- **`slot_arm_ms` is the default.** The compiled table carries no value for
  it, so every slot arms after 500 ms.
- **Resume restores nothing yet.** policyd and the slot accept `resumes`
  (A-08 §5.4); agentd's session record and `session.restore()` are the next
  commit.

## CONSOLE-01: console wave client pieces are unproven against live peers

- `ec-console-client::protected` has never run against abyss: its protocol XML
  is a client-only copy written from COMP-19 §2, and the `state` event's
  numeric order (previewing=0 .. refused=4) is assumed from the spec's list.
  Compare with `ec-protocols`' canonical file when B1 lands.
- `ec-console-client::console` parses replies tolerantly from assumed JSON
  shapes (see the B3 hand-off); agentd's real server (B2) is the authority.
- `ec-ref-agent` expects `task.inbox` to return `{messages, closed}` as the
  bare result, `structuredContent`, or JSON text in `content[0].text`.
- `ipc::hooks` stubs fail closed (`agent_install` refuses, the queue never
  opens, the pending count is 0) until main wires the TCB side.

## INFER-01: inference router gaps (ADR 0076)

- **The Claude Code backend's sandbox has not run against real bwrap.** The
  bwrap argv (no token in it) and the session lifecycle are tested against a
  fake `claude`; the token hand-off (`--perms 0400 --file <fd>`) and the
  Landlock allow-list for a real `claude` are first exercised on the owner's
  machine. If `claude` needs a path the allow-list lacks, the session fails at
  start with the helper's reason in `journalctl --user -u ec-inferenced`.
- **The Claude Code process has an unrestricted network namespace** until the
  S-09 egress proxy (M20). It holds no files and no secret beyond its own token.
- **The token sits in that process's environment** for the session's life
  (readable by same-uid processes through `/proc/<pid>/environ`), and a revoked
  token does not affect a warm session until it restarts.
- **A stopped router leaves session directories behind** (SIGTERM runs no
  destructors); `--die-with-parent` ends the `claude` processes, and the next
  start sweeps the directories. They hold no token.
- **`cost_usd` is passed through as Claude Code reports it**, which may be a
  per-session running total rather than per turn. It is logged, not audited:
  I-02 `Model` provenance records are not written yet (AGENTD-01).

# Second hardware install — Intel + NVIDIA laptop, 2026-11-02

## INST-01: the installed system does not trust the packaging key

**Update 2026-12-10:** not reproduced. On a fresh VM install of the 2026.11.23 ISO, `pacman -Sy` on the
installed system succeeded against the signed EclipseOS repo. The text below is the original report.

The first `pacman -Sy` on a freshly installed system (`eclipseos-meta` 0.1.1-1)
fails, so nothing can be installed or updated from the repos:

```
error: eclipseos: key "D9D44958A6BEFBAE5962F11272915A6EA2689111" is unknown
error: key "D9D44958A6BEFBAE5962F11272915A6EA2689111" could not be looked up remotely
error: failed to synchronize all databases (invalid or corrupted database (PGP signature))
```

`packaging/pacman/eclipseos.conf` sets `SigLevel = Required DatabaseRequired`,
so the sync stops at the `[eclipseos]` database. The key cannot be fetched
because its only uid is `packaging@eclipseos.invalid`; it has to be on the disk.

**Where:** not located. `installer/crates/ec-setup-helper/src/stages.rs:484`
already adds and locally signs the key in the target's keyring after pacstrap,
yet the key was unknown on this install. Either that step did not take effect
or this ISO predates it. The install log,
`/var/log/eclipseos-install/install.log`, is root-only and has not been read,
and the ISO's build date was not recorded.

**Reproduce:** install from the ISO, boot it, run `sudo pacman -Sy`. Seen once.

**Workaround:** on the installed system, with the key exported from a machine
that already trusts it:

```
sudo pacman-key --add eclipseos-packaging.asc
sudo pacman-key --lsign-key D9D44958A6BEFBAE5962F11272915A6EA2689111
```

**Proposed:** none until the install log shows which case this is.

## INST-02: the installed mirrorlist is full of literal `\1` lines

**Update 2026-12-10: cause found and fixed in the tree; not yet confirmed on a rebuilt ISO.**
Reproduced on a fresh install of the 2026.11.23 ISO in the VM harness (every mirror line came
out as `\1//host/...`). The source is
`packaging/iso/airootfs/etc/pacman.d/hooks/uncomment-mirrors.hook`: its `Exec` wrote the
backreference as `\\1` inside a double-quoted `sh -c`, and pacman hands that to sed unchanged, so
sed wrote a literal `\1` in place of `Server = https:`. The hook now uses
`sed -i '/^#Server = https:/s/^#//'`, which needs no backslash. Checked on a sample list only.
The text below is the original report.

On the same install, 425 lines of `/etc/pacman.d/mirrorlist` start with a
literal `\1` where `Server = https:` belongs, and pacman warns about them on
every run:

```
\1//fastly.mirror.pkgbuild.com/$repo/os/$arch
warning: config file /etc/pacman.d/mirrorlist, line 23: directive '\1//ftpmirror...
```

Syncing still works because six valid `Server` lines remain at the top of the
file (the first at line 9). Those six are the only mirrors in use, and the
warnings show up in all pacman output.

**Where:** not located. The file's mtime is 19:22 and the install ran at 21:43
the same day, so it may have come from the ISO rather than the install. The one
matching edit in `packaging/iso/` or the setup helper,
`packaging/iso/airootfs/etc/pacman.d/hooks/uncomment-mirrors.hook:16`, has a
valid `sed -E` expression and would not produce this as written. Since
1917f169 it runs inside `sh -c "…\\1…"`, so the `\1` survives only if libalpm's
`Exec` word-splitting turns `\\` into `\` inside double quotes (believed, not
tested). To settle it, run the hook through a real pacman transaction in a
scratch root and `grep -c '^\\1'` the result.

**Reproduce:** on the installed system, `grep -c '^\\1' /etc/pacman.d/mirrorlist`.
Seen once.

**Workaround:** delete the `\1` lines; the valid mirrors are enough. Not yet
tried here.

**Proposed:** none until the source of the file is known.


---

# Zoom on alayna-laptop-2 (hybrid Intel + NVIDIA), 2026-11-06

Symptoms: extra blank/white windows, a frozen meeting view (audio continues),
odd stacking. Only that machine; Zoom is fine on the dev box. Zoom 7.2.1 (Qt 6.8,
xcb via XWayland), eclipseos-abyss 0.1.7 built 2026-11-06, which already has
`2881070` (transients follow parent, Zoom floats). Not diagnosed: ZOOM-01 and
ZOOM-02 are leads, not causes. (ZOOM-03, apps living in the bar's cgroup, was fixed by
`app_scope`: launches now get their own `app-*.scope`.)

## ZOOM-01 — X11 errors on every Zoom window map

**Where:** `abyss/crates/ec-abyss/src/xwayland/xwm.rs` (`map_window_request`,
`mapped_override_redirect_window`); the log lines come from smithay's XWM.

**Seen:** each `x11 window map decision` for Zoom is followed by `Failed to handle
X11 event` + `Got X11 Error` (29 pairs in one boot; also on 2026-11-03/04 boots).
The error code is not logged. Zoom makes and destroys short-lived windows fast, so
the likely shape is a request against a window that is already gone (BadWindow) that
aborts the handler part-way, but that is a guess.

**Reproduce:** join a Zoom meeting on the laptop, `journalctl --user -t ec-abyss -b | rg -B2 "X11 Error"`.

**Proposed:** log the X error code and request opcode (smithay 0.7.0 xwm source
first), then see which handler is dropped.

## ZOOM-02 — two large Zoom windows stack like the blank ones in the photo

**Seen:** during a meeting `_NET_CLIENT_LIST` holds "Zoom Workplace" (1230x723) and
"Meeting" (1188x800), both floating, `WM_STATE` Normal, offset a few px — the
same shape as the two stacked white rounded rects in the user's photo. A third
300x83 "Zoom Workplace" window appeared earlier and was gone later. Which one is
blank is unknown; needs a screenshot while broken.

**Capture when it breaks (do not restart Zoom first):** `grim`, `ec-ctl dump`,
`DISPLAY=:0 xprop -id <win> WM_STATE _NET_WM_STATE _NET_WM_WINDOW_TYPE` per Zoom
window, and the journal for that minute.

**Config trial:** `~/.config/zoomus.conf` `enableAlphaBuffer=false` (Qt asks for an
alpha channel on every window; log says "Alpha channel requested = yes"). Set
2026-11-06, backup `zoomus.conf.bak-claude`; takes effect on next Zoom launch.
Result not yet known.

## ZOOM-04 — Zoom SIGABRT 2026-11-05 21:38, same second the compositor died (closed, owner 2026-12-10)

**Closed 2026-12-10 by the owner:** no compositor crash has been recorded on any test machine, the daily-driven hybrid laptop included, in the months since. The one event coincided with an `ec-abyss` binary being installed over ssh, so the restart was most likely the update. Kept below as history; not tracked as open.

**Seen:** `coredumpctl` shows an `assert` abort in Zoom code called from a libpulse
callback thread (a second Zoom thread was also in `__assert_fail`). It lands the
same second `ec-abyss` died and every Wayland client got EPIPE (21:38:05); an
`ec-abyss` binary had been installed over ssh at 21:37:50, but what stopped the
running compositor is not established. pipewire-pulse stayed up. Reading this as
Zoom asserting while its X connection vanished is an inference from timing, not
proven; nothing shows it crashing on its own. Zoom symbols are stripped; core is
in `/var/lib/systemd/coredump/` on the laptop.

## ZOOM-05 — `_NET_WM_SYNC_REQUEST` was not implemented

Zoom advertises it (`WM_PROTOCOLS`, counter `_NET_WM_SYNC_REQUEST_COUNTER`); smithay
0.7.0 has no support. `xwayland/sync.rs` now sends the request (over a second x11rb
connection) when a managed X11 window's size changes, from both client configure
requests and layout configures. It never waits for the answer, never reads the
counter back and never holds a frame, so it cannot change what Zoom shows; it only
lets us see whether Zoom responds. Holding presentation until the counter catches up
is the part that would matter, and is not done. The spec has no section for it;
the protocol is EWMH.

# Hybrid GPU and rotated outputs on alayna-laptop-2, 2026-11-22

## GPU-03 — `ImportScanout` is refused on this NVIDIA plane (open)

Every format fails the import compositor's test commit with `EINVAL`
(`Mode-setting failed with buffer format .. modifier: Invalid`) on card1 at boot,
so the route falls back to `CpuCopy` on every boot. The imported buffer is
exported with an implicit modifier; the plane declares explicit block-linear
modifiers and LINEAR. The explicit-LINEAR export
(`gpu::linear_scanout_formats`, 16ea05ba) is already in the code, so the
`EINVAL` is with it; the cause is open. KWin avoids importing NVIDIA-allocated buffers into other vendors for a
driver hang; ours has no vendor check.

## GPU-04 — `secondary-compositing` (the `Own` route) showed stripes too (open, unmeasured)

With `#true` the HDMI output was on `own-gpu` and still looked striped. The row probes
were only wired to `CpuCopy`, so whether GPU-01 also explains it is unknown.

## GPU-05 — login handoff (open)

Twice after a greeter session ended: (a) abyss got `EACCES` on every atomic test
because the greeter held DRM master for a few milliseconds longer (`Unable to become
drm master` is logged on good boots too and means nothing); abyss never retries
and stays on a 1024x768 fallback; (b) on 620.73 the HDMI connector reported no modes
(`connector skipped by scan`) after the greeter exited, until a reboot. The greeter's
exit also logs `Failed to restore previous state: Invalid argument`. Seen once each.

## GPU-06 — rotated outputs lose glass (panes fixed in 0.4.2; windows by design)

**Was:** `effects::fb_y_mirrored` was `Some` only for `Normal` and `Flipped180`, so
`insert_panes` drew nothing and the bar lost its glass on a 90 or 270 output. Two defects
hid the result once a mapping existed: the glass program declared `gl_to_phys`, a reserved
GLSL name, so it never compiled; and `blur::rebuild` looked its chain up by the pre-rotation
crop size while it was stored under the rotated texture size, so the lookup failed silently.

**Now:** `effects::pane_fb_map` maps render space to framebuffer space for all eight
transforms and panes draw on every output. Windows, bezel, rings and rounding keep the old
gate, so a rotated window keeps its painted border (C-15) and the trusted prompt still draws
no glass there. A pane on a rotated output blurs the wallpaper only, so its tint differs
from a normal output's, where it also blurs the window glass behind it.

**Verified:** headless pixel checks at normal, 90, 180 and 270 (normal output identical to
before; the pane covers the same area on 90 and 270). Not watched on a real rotated monitor.

## GPU-07 — games stayed on the iGPU in `hybrid` (fixed by ADR 0135, unverified on the laptop)

**Seen:** alayna-laptop-2, 2026-12-04 to 07. Fallout 4 under Proton ran on the Intel iGPU
(`Found device: Intel`, then `Skipping: Device filter`) and used 12.7 GB of the 15 GB of RAM.
`__NV_PRIME_RENDER_OFFLOAD` and the other offload variables changed nothing.

**Cause:** nothing offloaded Steam (no `PrefersNonDefaultGPU`, empty `misc.discrete-gpu-apps`),
and four hand-made drop-ins (`ec-{hyperion-bar,desktop,wallpaper,toasts}.service.d/intel-vulkan.conf`)
set `VK_DRIVER_FILES` to the Intel ICD. The taskbar launches Steam, so the pin reached every
game and the Vulkan loader never offered the RTX. `vulkaninfo` in Steam's runtime listed only
Intel with the pin and the RTX without it.

**Fix:** ADR 0135. Game launchers offload in `hybrid`, offloaded launches drop the Vulkan pins,
and the pane units set `WGPU_POWER_PREF=low`. Owed: confirm on the laptop after the drop-ins are
deleted that DXVK reports the NVIDIA device.

**Also seen the same days, not caused by gpu-mode:** the USB-C hub's DisplayPort connector stopped
negotiating alt-mode (`typec` partner with no alternate modes), and on one boot the NVIDIA card
reported `connected=[]` for its HDMI port (compare GPU-05).

## DRAG-01 — dragging a window across displays was not live (fixed in 0.4.2)

**Was:** ownership of a dragged window (output and workspace) changed only on release,
and drawing was gated on ownership, so the window was cut at the seam and vanished once
fully across. Radiant (tiled) drags could not leave the source output; drop guides and the
home ghost drew only on the source output; `de` edge-tile committed on the owner's output,
not the pointer's; `de` snapping used only the source output's area; a DPMS-off output could
be a drop target; output focus moved mid-drag while keyboard focus was frozen.

**Now:** one overlap rule decides which outputs draw a window (a window across a seam draws
on both, each cut to its own rectangle); the owner cell is gone, and a floating window takes
its scale and transform from the output under its centre. `TileDrag` carries a drop target
per powered output, built once at drag start; over another Radiant output the guides, the
ghost and the drop use that output's tree, and elsewhere the window floats there. `de`
edge-tile moves the window to the preview's output first; snapping uses the output under
the frame centre; powered-off outputs are never targets, including one powered off mid-drag;
output focus follows the pointer again when the drag ends or is cancelled.

**Verified by test only** (synthetic two-output harness, one of them a 1080x1920 portrait at
x=3840): landing, tiled landing, edge-tile, snap, powered-off. Not seen on a real
multi-output screen, and the headless backend has one output. Snapping by the output under
the frame centre is an implementation choice the spec text does not cover.

**Still open:** `select.rs` and `annotation.rs` use the unrotated mode size on a portrait
output; screencopy sizes use the physical mode size; each `CpuCopy` output does a full
read-back per frame and every output is dirtied per pointer motion.

## SEC-05: the clipboard has no sensitivity class and no read check (owner decision 2026-12-10: human paste stays unmediated)

**Decision 2026-12-10:** the owner does not want human copy-paste of passwords prevented. Ordinary paste and the allowlisted data-control managers stay unmediated by design. What remains is the spec's `clipboard.read` / `clipboard.read.secret` check on the agent clipboard path (COMP-08 §8.6, S-01 §2.4), and `eclipse_clipboard_v1` is not in the tree, so there is nothing to gate yet. Build the check with that path. The text below is the original report.

`data_device.rs::ClipboardSource` records provenance and is `#[allow(dead_code)]`
pending "the clipboard policy check (COMP-11, Phase 2)". No `clipboard.read`
capability exists in `policy/` or `ec-policy-eval`; paste to the focused client
is unmediated and a copied password is delivered like any other text.

## SEC-06: enforcement the table promises and the compositor does not do

Checked against the specs on 2026-12-08. Rate counting (COMP-08 §10 step 5,
`enforce.rs` `charge`) and revocation push on task close, human Revoke and
Terminate (`lifecycle.rs`, `link.rs`) are done and were removed from this
entry. What remains:

- **`quota="name:n"` is counted per acting request** (`policy/mod.rs`
  `quota_fits`, charged in `enforce.rs` step 5; ADR 0137 §2). It is a per-grant-line
  ceiling on one capability. No shipped capability sets one yet, and the
  other quotas (`channel.create` per task, the journal's per-window
  counters) are separate and still open.
- **Most `defaults` keys are parsed and reported `not_enforced`**
  (`ec-policyd/src/policy.rs`): `app_trust`, `prompt_timeout`, `defer_timeout`,
  `dedupe_window`, `downgrade_grace`, `provenance_max_links`, the per-hour
  breaker keys and the `egress_upload_*` pair. The spec names no enforcing
  component; by its text the compositor owns the order (COMP-08 §10) and the
  egress proxy the byte caps (S-09), so the work is compositor-side, per key.
- **`irreversible`, `dedupe_exclude` and `profile` nodes are parsed and
  ignored.** The irreversible matcher is blocked on F-03 defect 13.
  `RequestCtx.profile` is hard-coded `""` (`enforce.rs`), so a
  `principal_profile` rule never matches.
- **`trusted_endpoint` is enforced at install only (ADR 0137 §1).** An install
  with a private read (`scene.tree`, `scene.text`, `capture.*`, `fs.read`) and
  `net.egress` to a host outside the list is refused. Not yet done: a
  re-check at preview/create when the table's list shrinks after install; the
  `grant{outcome:rejected}` audit record (the refusal is only a `Refused`
  reply); the `channel.read:*` and `secret.use` warn rows.
- **Owner policy does not bound issuance beyond the intersection**
  (`dispatch.rs`, "no grant ceilings (S-02)"). The spec defines no ceiling
  syntax, so this is a spec gap, not only a code gap.
- **Not confirmed:** revocation reaching the sandbox builder, egress and
  brokerd. Human Revoke/Terminate replies to the asker only; the compositor
  drops its own copy first.

## SEC-07: the policyd issuer key is readable by any same-uid process

`ec-policyd` keeps `issuer.key` 0600 under `~/.local/state/eclipse/policyd`.
Every process running as the session user can read it and sign grants or
policy tables. The threat model names same-uid clients as adversaries
(Vol 1, protected-surface section). See also TASK-01 (ptrace).

