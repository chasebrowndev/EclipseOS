# Abyss — implementation status

Last updated: 2026-11-19 (resynced against `63c94a05`; rows not named in that pass keep their earlier dates and
may still lag the tree — grep before calling anything missing).

**Spec baseline: v2 + Appendix A applied (2026-09-08).** The amendment set
that previously sat unapplied at the end of VOL2 is now merged inline;
COMP-08 is at v0.2. What changed is mostly the contract the code is measured
against, and the new gaps that opens are recorded in the spec-gaps section;
the code-state rows below carry forward the 2026-09-07 verification pass,
with milestones 6 and 9b re-checked against the tree on 2026-09-08.

The COMP-16 table in `ECLIPSEOS_SPECS_v2_VOL1.md` is the *contract*: what each
milestone must contain and what its exit gate is. It deliberately carries no
status column — a spec that tracks progress stops being a spec. This file is
the progress record, and per F-07 §7 `docs/` is source of truth once code
exists.

Everything below was re-verified against the code on 2026-09-07, not against
the previous revision of this file. The 2026-09-10 revision folds in the first
**real-KMS boot** (see "Real-KMS boot record" below), which retires the single
largest unknown this document has carried since it was written.

---

## Start here (fresh session orientation)

`abyss` is the EclipseOS Wayland compositor: one crate, `abyss/crates/ec-abyss`, built
on Smithay `=0.7.0` as a library (ADR 0002). A single `calloop` loop owns
`AbyssState`; there is no lock on the hot path and no `Rc<RefCell<_>>` scene
graph — children are `u64` handles into plain structs. Three backends sit
behind the `Backend` trait in `backend/`: `winit` (nested, the dev path),
`drm` (KMS/udev/libinput/libseat/GBM/EGL/GLES) and `headless` (wlcs, tests);
`gpu.rs` ranks DRM devices.

Twenty-one crates sit beside it in `abyss/crates/`, plus `abyss/bench/`.
`abyss/crates/ec-ctl` is the human CLI over the JSON-RPC socket;
`abyss/crates/ec-abyss-wlcs` is the conformance shim; `abyss/crates/ec-policyd` and
`abyss/crates/ec-policy-eval` are milestone 10 (TCB). The rest are the DE userland
(COMP-17, F-01 §4), none of it TCB: `ec-ipc` (the client half of COMP-13,
blocking, no async runtime), `ec-ui` (the design system over `iced` 0.14,
where every colour, radius and size is defined once — ADR 0038 chose native
Rust; ADR 0039 records the supply-chain exceptions iced cost), `ec-hyperion-bar` (the
taskbar), `ec-toasts`, `ec-launcher`,
`ec-settings`, `ec-policy-viewer`, `ec-secret-prompt`
(ADR 0053) and `ec-services` (D-Bus services plus the
`ec-screensaver` bin, ADR 0051). Oracle-Eyes, the COMP-18 addon, is a
separate cargo workspace beside this one (`oracle-eyes/` at the repo root). See
`docs/internal/HANDOFF.md` for where the work stands and what comes next.

Phase 1 of COMP-16 is substantially built: milestones 1–9b all have code,
seven of them are exercised, three carry hardware gates that have never been
run. COMP-16 v0.2 added milestones 9c–9f (headless backend, node-level
redaction, window-rules engine, benchmark harness); all four now have code —
9c, 9d and 9e have landed — 9c's `wlcs` gate is now green in CI, which closes
it — and 9f's harness exists with no subjects to point it at until Phase 2.
Milestone 9a (COMP-06 §1 protocol completeness) is done: all fifteen protocols
are implemented and verified live on the socket. What is left in Phase 1 is
blocked on hardware, or is 9f's benchmark subjects;
9b (effects) is done and 9c is done, its `wlcs` suite green on CI as well as
off it.
Phase 2 (milestones 10–25, the agent protocol) has started: milestone 10 landed
on `comp16-m10-policyd` as `abyss/crates/ec-policy-eval/` and `abyss/crates/ec-policyd/` — the
task store, grant issue/revocation and the S-04 §4 audit store. Inside
`abyss/crates/ec-abyss` Phase 2 is partial: `policy/` holds grant admission
(`policy/mod.rs`), the `policyd` link (`policy/link.rs`) and the agent scene
filter (`policy/scene.rs`, whose `class_of` delegates to `policy/classes.rs`; with no
table loaded every surface is `secret`); `audit/` emits provenance to `policyd` (COMP-12);
`protocols/agent/` serves the M11 admission and read-only scene queries; and
`trusted_ui/` holds the erase (COMP-10 §3.10) and command-approval (§3.11)
prompts. The enforcement table (`policy/table.rs`) and `check()` exist, but
`check()` has exactly one caller — agent seat requests (`policy/enforce.rs`);
nothing on the human path (Wayland globals, clipboard, capture) is a policy
decision yet (KNOWNBUGS SEC-01..05). `protocols/semantic/` serves
`eclipse_semantic_v1` (M22, unreviewed). Two things landed early —
frame-level capture redaction (milestones 9d and 22, landed inside milestone 8)
and the capture indicator (milestone 15, same).

**The DRM backend now runs on real KMS.** On 2026-09-10 `ec-abyss --backend drm`
booted on this machine's own hardware (RTX 4060 Ti, `nvidia-open-dkms`), lit
both connected panels on their native modes, ran a real client on them and took
live keyboard input. That closes the question the previous revisions of this
file were organised around. What remains between the tree and Phase 1 exit is
now concrete and enumerable: the *multi-monitor* half of milestone 3's gate
(three panels, hotplug, dock/undock), milestone 4's gate (Firefox/mpv, scanout
actually taken, COMP-14 budgets), milestone 6's gate (suspend/resume, lid), and
the benchmark subjects 9f is waiting on.

**Open vs. not, as of 2026-09-10.** Closed and needing nothing further:
milestones 1, 2, 5, 7, 9, 9a, 9b, 9c, 9e; spec gaps 1, 2, 3, 4 and 5. Partly hardware-verified, with the rest of the
gate still waiting on hardware this box does not have: milestones 3, 4
and 6, plus the multi-GPU half of COMP-01 §11's test plan — all listed under
"Deferred hardware verification", none of them a defect. Genuinely open work
that can be done today: an `ext-foreign-toplevel-list` consumer for milestone
9's bar gate, what COMP-16 v0.2's Phase 1 additions still owe (9f's
benchmark subjects, which cannot exist before the milestones that create
them), and the whole of Phase 2 (milestones 10–25), whose
specification is settled. The directories now exist (`policy/`, `protocols/agent/`, `trusted_ui/`, `ec-policy-eval`, `ec-policyd`, `ec-agentd`); milestones 18, 20 and 24 have no code (no provenance chain, egress crate or virtual outputs). Open and *not*
actionable: gap 6 (three COMP-07 requirements smithay 0.7.0 cannot express —
blocked upstream behind a pinned dependency) and stub 13's `agent-activity`
event, which has no source to fire from until milestone 11 lands.

---

## Phase 1 — daily-driver compositor

| # | Milestone | State | Evidence / what the gate needs |
|---|---|---|---|
| 1 | winit backend; one xdg toplevel; keyboard + pointer; quit binding | **done** | `backend/winit.rs`, `protocols/standard/xdg_shell.rs`, `input/`. Gate run: terminal clients open, type and close cleanly nested under the host session (`./target/debug/ec-abyss --backend winit`). |
| 2 | Config (KDL), dwindle + master layouts, workspaces, floating, bindings, layer-shell | **done** | `abyss/crates/ec-abyss-config` (schema, parse, validate) and `config/` (apply, inotify hot-reload, ADR 0016), `shell/` layouts, `protocols/standard/layer_shell.rs`. Gate run nested: layer-shell bar + launcher + notifier clients run; layouts usable by hand. Config blocks `decoration`, `animations`, `input` and `xwayland` all parse and validate; `decoration` and `animations` now apply in full (milestone 9b), `windowrule` applies except `launching-principal` (stub 7), and `xwayland` is honoured (`enable` gates the spawn, `scaling-client` is applied; `xwayland/mod.rs:193`, `:287`). |
| 3 | DRM backend, multi-output, hotplug, fractional scale, output persistence | **runs on real KMS; gate partially met** | `backend/drm.rs`, `outputs/` (hotplug, layout, persistence), `protocols/standard/fractional_scale.rs`. **Booted on real KMS 2026-09-10**: two connectors, each on its own native mode (HDMI-A-1 1360x768 on crtc 198/plane 52; DP-3 1280x720 on crtc 390/plane 244), a kitty client rendered and typed into, `grim` capture 2640x768. Multi-output composition and per-output modeset are therefore verified. **Still unmet:** three physical monitors, a hotplug event, and a dock/undock cycle restoring a saved layout — this box has two panels and no dock. |
| 4 | dmabuf + explicit sync + direct scanout + VRR; damage tracking complete | **code complete, gate never run** | `protocols/standard/dmabuf.rs`, `drm_syncobj.rs` (registered only when the driver reports `supports_syncobj_eventfd`, else a warning and no global), `render/` damage + `scanout_candidate` (defined `render/mod.rs:821`, called `backend/drm.rs:1146`), VRR via `VrrSupport::Supported` + per-output `vrr` config. Gate needs Firefox and mpv on real KMS and the COMP-14 frame benchmarks, which have never been collected. The 2026-09-10 KMS boot produced the first real frame timings from any backend (`--stats`: 465 frames, ~1 fps idle rising to 38.1 fps under input, render p50 ~500 us, submit p50 ~166 us) — that is the damage tracker and the submit path behaving, not a COMP-14 measurement, and direct scanout was not confirmed taken. |
| 5 | Clipboard, primary selection, data-control, DnD, IME | **done** | `data_device.rs`, `primary_selection.rs`, `data_control.rs` (allowlisted per ADR 0027), `text_input.rs`, `input_method.rs`. Gate run nested: copy/paste across clients including primary; `wl-clipboard` via data-control honours the allowlist. |
| 6 | Session lock, idle, DPMS, power, lid | **code complete, gate never run** | `session_lock.rs`, `idle_notify.rs`, `idle_inhibit.rs`, `output_power.rs`, `outputs/power.rs`. Lock/unlock is exercised nested; suspend/resume and lid handling need real hardware. `lid-close "suspend"` now spawns `systemctl suspend` (`outputs/power.rs`), untested for want of a lid. The locker is `ec-lock` (`shell/crates/ec-lock`, ADR 0095): an `ext_session_lock_v1` client, PAM in-process, shipped as `idle.lock-command`; its view draws the user's tile layout (`view.rs`, `face.rs`; ADR 0126). `ec-lock-trigger` (ec-services) starts it on logind `Lock` (`loginctl lock-session`) and on `PrepareForSleep`, holding a sleep delay of at most 3 s. ec-lock refuses to lock without its PAM service file. |
| 7 | XWayland | **done, with two spec deviations** | `xwayland/{mod,xwm,security,sync}.rs`; rootless, one untrusted trust domain (ADR 0026). Gate run nested with X11 clients. Deviations: started **eagerly at compositor start**, not lazily, and without `-noTouchPointerEmulation` / MIT-SHM off — smithay 0.7.0's `XWayland::spawn` exposes no lazy entry point and no flag parameter (verified in the vendored source, `src/xwayland/xserver.rs:112`). Both are blocked upstream, not oversights. A fullscreen request made before map is honoured (pre-map `_NET_WM_STATE` message, or KWin-style legacy fullscreen for an undecorated screen-sized window); gaps that remain are XWL-01 in `KNOWNBUGS.md`. |
| 8 | Screen sharing via xdg-desktop-portal | **partial** | Two capture protocols behind **one shared fail-closed gate**: `zwlr_screencopy_v1` (`screencopy.rs`) and `ext_image_copy_capture_v1` + `ext_image_capture_source_v1` (`image_copy_capture.rs`), ADRs 0027/0029/0030. Measured against `xdg-desktop-portal-wlr` 0.8.3: 60 frames in 1.18 s. Frame-level redaction verified across 860,343 pixels of a redacted surface, all exactly opaque black. Remaining for the gate: an actual video call. `zwlr_screencopy_v1`'s `overlay_cursor` request now bakes the pointer into the copy (COMP-02 §8 opt-in), suppressed while a trusted prompt holds the seat. `ext_image_copy_capture_v1`'s separate cursor session is still refused (session answered `stopped`/`leave`, `image_copy_capture.rs:329`; the inert `CursorSessionData` is at `:344`) — it needs a metadata cursor stream, not baked-in pixels. |
| 9 | Human IPC, `ec-ctl`, metrics | **done (Phase 1 scope)** | `ipc/` (JSON-RPC 2.0 line-delimited over `$XDG_RUNTIME_DIR/eclipse/abyss.sock`, `SO_PEERCRED` owner-uid gating, ADR 0028), `abyss/crates/ec-abyss-wire/src/gate.rs` authorisation table (re-exported as `ipc::gate`), `ipc/methods.rs` (24 per-method dispatch arms plus one arm forwarding `get_config`/`set_config_value`/`validate_config` to `ipc/config_rpc.rs`, the COMP-13 §3 config surface — 27 implemented methods), `abyss/crates/ec-ctl` (859 lines across `main.rs` and `migrate.rs`, with a `schema_drift` integration test). 7 of the 34 gate rows are deliberately `implemented: false` — all Phase 2 surface, listed below and asserted by the `phase_two_rows_stay_unimplemented` test. `gate.rs` also carries a second table, `CONFIG_FILES`, naming the four files the config methods may touch, for the same no-ambient-authority reason. Gate "waybar driven by our IPC" is fully met: `ec-ctl watch` streams workspace/window/output/focus events, and `ext_foreign_toplevel_list` shipped with milestone 9a, so a bar does enumerate windows it does not own — `hyperion`, the taskbar, does exactly that over `get_windows` and the `subscribe` event stream, and since `429040a` it wakes on compositor events rather than polling and follows `title` changes. |
| 9a | COMP-06 §1 protocol completeness | **done** | All fifteen protocols implemented and confirmed advertised on a live socket: `xdg_decoration`, `xdg_activation`, `wp_single_pixel_buffer`, `zwp_pointer_constraints`, `zwp_relative_pointer`, `zwp_pointer_gestures`, `ext_foreign_toplevel_list`, `wp_security_context`, `zwp_tablet_v2`, `wlr_output_management` (v4), `xdg_foreign` (exporter+importer v2), `wlr_gamma_control`, `content_type`, `wp_alpha_modifier`, `cursor_shape`. Smithay 0.7 has no module for `wlr_output_management` or `wlr_gamma_control`, so those two are hand-written dispatch following `output_power.rs`. Output configuration from the wlr protocol and from the human IPC now share one apply path (`outputs::apply_change`), so the COMP-03 §4 "never disable the last enabled output" refusal cannot be routed around. Real libinput input now reaches `zwp_pointer_gestures` and `zwp_tablet_v2`, and touchscreens reach `wl_touch` (COMP-04 §2, COMP-01 §4.1; `31785c3`, on `bar-live-updates`, not yet merged). Swipes can be bound with the `gesture` config node; the default is 3-finger left/right for `workspace-next`/`workspace-prev`. Tablet tools are added at first proximity-in. Pads (`zwp_tablet_pad`) are not advertised; that is the spec's "full tablet protocol later". Smithay 0.7.0 hardcodes `zwp_tablet_manager_v2` at **v1**, while COMP-06 §1 asks for v2; closing that gap needs a Smithay bump. The swipe path is unit-tested through a fake backend. The touchscreen was checked on hardware on 2026-09-24 (the CSW1322 i2c panel): `wl_touch` down/motion/up reach foot and Firefox with correct coordinates, and a touch serial now starts `xdg_toplevel.move`/`resize` (touch grabs in `input/grabs.rs`), so CSD titlebars drag by finger. Tablet has not been checked on hardware yet. Touch-opened context menus are TOUCH-01 in `KNOWNBUGS.md`. Physical pointer motion now also reaches `zwp_relative_pointer`. Before this, only injected motion did, so Xwayland mouse-look (pointer-warp emulation, XI2 raw motion) was dead in Proton games. A `cursor_position_hint` is now treated as surface-local (`protocols/standard/pointer_constraints_tests.rs`). Remaining gate items are behavioural, not code: a third-party bar listing windows, mouse-look in a Proton game checked on hardware. |
| 9b | *(stretch)* animations, rounding, shadows, dim, blur | **done** | Borders, `active-opacity`/`inactive-opacity`, `dim-inactive`, `rounding` and `shadow` draw (`render/mod.rs`, `render/effects.rs`); rounding is a fragment-shader mask in framebuffer space and the shadow an SDF pixel shader over the grown window rect, both confirmed visually under the winit backend. The `windows` animation interpolates window position from the frame clock (`render/anim.rs`), also confirmed visually, as are `fade` (a newly mapped window's alpha ramps from zero; there is no fade-out, since a closing window is out of the space before the next frame) and `border` (the border colour crossfades on focus change). `workspaces` slides the arriving workspace's windows in from the edge the switch came from (there is no outgoing half — the old workspace's windows are unmapped before the frame is drawn), also confirmed visually. `blur` is a dual-Kawase chain (`render/blur.rs`): the element list below a translucent window is rendered into an offscreen buffer, downsampled `passes` times and upsampled back, and the result spliced in directly beneath that window's surfaces; it is skipped entirely for opaque windows, and any enabled effect (blur included) disqualifies direct scanout. Defaults: `rounding 9` and `blur` are **on** (`blur_ships_enabled`), and blur covers layer-shell surfaces as well as windows (`render/blur.rs`, `BlurKey::Layer`), with a per-window `blur` windowrule override; *(C-14)* a window blurs where its opaque region leaves gaps, not only below alpha 1, and the shadow is two offset gaussian layers, deeper on focus; every animation is off; *(C-16)* the shadow ships on and blur ships in `glass` mode. *(C-17)* A layer surface anchored to all four edges and spanning its output (a scrim, slurp's selection) is never blurred behind. Blur is still skipped for an opaque surface, so an opaque unrounded window keeps its scanout path. Rounding a window necessarily makes it non-opaque, so a rounded window cannot take a scanout plane; that is inherent, not a regression. *(C-13, 2026-09-27)* Blur has a mode, `decoration.blur.mode` `off\|blur\|frost\|glass` (default `blur`): frost (tint + grain) and Liquid Glass (*(C-14, 2026-09-29)* a gentle SDF bevel bend of the blurred backdrop, vibrancy — saturation, luminance compression, near-neutral smoke — a near-white two-lobe hairline rim and dither; no sharp copy; *(C-15)* in glass mode the window border is a glass bezel whose rim takes the border colour, ring-only for opaque windows) are alternative final-draw programs in `render/effects.rs` over the unchanged dual-Kawase backdrop; a mode or tunable change invalidates the cached backdrop, glass widens the invalidation reach by its refraction offset, and the `blur` windowrule takes a mode. `enabled` still loads as a legacy alias and `ec-ctl config migrate` rewrites it. Confirmed visually (nested winit under headless) at scale 1 and 1.5. |
| 9c | `headless` backend (COMP-01 §10) | **done** | `backend/headless.rs` runs: EGL device (hardware render node, else Mesa software), offscreen GLES target, synthetic 60 Hz frame clock, no KMS and no host display server. `ec-abyss --backend headless [--size WxH]` serves a real socket and composites for real, so redaction and pixel comparisons have something to assert on. The conformance harness now exists too: `abyss` is a lib + bin, `backend::headless::run_wlcs` drives a compositor from a `WlcsEvent` channel, `input/inject.rs` feeds synthetic pointer events through abyss's own focus and clamping path (COMP-04 §6), and `abyss/crates/ec-abyss-wlcs` is a `cdylib` exporting `wlcs_server_integration` (verified with `nm -D`). `gate.yml` has a blocking `conformance` job that builds MirServer/wlcs at the pinned SHA and runs it against the library, skipping only what `abyss/ci/wlcs-skip.txt` lists. The suite has now been executed end to end against the library: **RC=0, 555 passed, 319 skipped, 0 failed**, at the CI-default `ulimit -n 1024` and with no raised limit. Getting there required fixing a per-compositor fd leak: a `DisplayHandle` stored in a global’s user data or bind filter is owned by the `Display`, forming a strong reference cycle, so the backend `Arc` never dropped and every fd it owned (epoll, two eventfds, timerfd, the seat’s keymap memfd) leaked — about five per test. wlcs builds one compositor per test inside one process, so the run exhausted the fd table and SIGSEGV’d around test 165. Bind-time code now holds a `WeakDh` (`Weak<DisplayHandle>`) upgraded through an `Arc<DisplayHandle>` owned by `AbyssState`, fail-closed: a handle that no longer upgrades reads as unknown client identity, i.e. a denial. The `conformance` job has since run the suite on CI’s llvmpipe runner and is **green in CI**, not only on a local test box, which is the condition this milestone closed on. **Touch has since landed and the suite is at RC=0, 743 passed, 319 skipped, 0 failed against 85 skip entries** (`abyss/ci/wlcs-skip.txt`, down from 273 — the ratchet only ever loosens). What group 1 (≈170 touch tests) had been called a harness gap really was one, not a COMP-04 fault — `create_touch()` returns `None`, the wlcs FFI passes a null `WlcsTouch*`, and wlcs’s own `Touch::Impl` constructor dereferences it before any event is sent (confirmed empirically: a single touch case run with no skip filter exits 139/SIGSEGV at `[ RUN ]`, before any assertion or compositor code). Closing it took `WlcsEvent::TouchDown/TouchMove/TouchUp`, `Seat::add_touch()`, `inject_touch_*` in `input/inject.rs`, and a real `create_touch()`, plus two non-obvious fixes. First, **wlcs touch coordinates are plain pixels, not 24.8 fixed point**: `include/wlcs/touch.h` declares the hooks as taking `wl_fixed_t` but `src/in_process_server.cpp:271` passes ints, so dividing by 256 put every touch at (0.35, 0.05) and 12 `TouchTest`s missed every surface. The pointer hooks really are fixed point. Second, **a `wl_touch.up` cannot be routed through a destroyed surface**: smithay's `for_each_focused_touch` matches `wl_touch` instances by the focus surface's client, and by the time `CompositorHandler::destroyed` runs the surface is already dead and `Resource::client()` returns `None`, so the event is dropped silently (`wl_touch.cancel` is not a substitute — it carries no id, and wlcs registers no cancel listener). `AbyssState.touch_points` therefore records the `Client` alongside the surface at down time and `release_touch_on` sends `up`+`frame` straight to that client's `wl_touch`, then clears smithay's slot state through the normal `up` path. 168 of the 170 pass; the 2 that do not are the touch twins of `input_seen_by_subsurface_after_parent_unmapped_and_remapped`, whose pointer cases fail identically, so they are rehomed with those. The 319 skips are wlcs declining to run tests whose extensions we do not advertise, and only **42** of them are worth chasing: 244 are `wl_shell`/`zxdg_shell_v6` (dead protocols), 5 `gtk_primary_selection` (superseded), 4 are wlcs’s own `SelfTest`, 24 are the touch gap above — leaving foreign-toplevel (30) and `zwlr_virtual_pointer_v1` (12) as the only genuine unimplemented protocols. *(2026-09-23: the foreign-toplevel 30 exercise the wlr variant, `zwlr_foreign_toplevel_management_v1`, which is deliberately absent — see B3 below; abyss ships `ext_foreign_toplevel_list`. They are a skip by design, not a gap.)* 120 of the 244 hide behind numeric `*InputCombinations` names that `Combine()` flattens to a bare integer; decoding `(index / 2) % 6` against `SurfaceBuilder::all_surface_types()` puts all 120 on `WlShellSurfaceBuilder` or `XdgV6SurfaceBuilder`, so they are not the input-region gap the suite names imply. Foreign-toplevel is in fact implemented and wired — `protocols/standard/foreign_toplevel.rs` implements `ForeignToplevelListHandler` for `AbyssState`, is delegated through `smithay::delegate_foreign_toplevel_list!`, and is fed from the single map funnel in `shell/mod.rs` — and it is unconditional: COMP-06 §1 requires it outright (“taskbars; read by registryd”) and COMP-06 §3 gates only the capture protocols. The capability check that belongs near this protocol is the *agent* one — COMP-08 §10 / COMP-11 §3 map toplevel enumeration to `scene.list` — which governs the agent path, not ordinary Wayland clients. A 20-test bloc then came out in one fix: `Space` positions an element by the origin of its *window geometry*, and a toplevel that never calls `xdg_surface.set_window_geometry` derives that geometry from the bounding box of its whole surface tree, so a client attaching a subsurface that extends left of or above its root silently moves its own geometry origin — and with it the whole window, by up to the subsurface offset. The window jumped +100px after placement, so hit-testing *and* rendering were displaced, which is why the failures looked like input-region and focus-tree bugs across three unrelated suites (`input_seen_by_subsurface_after_parent_unmapped_and_remapped`, `input_seen_by_second_surface_after_drag_off_first_and_up`, and 12 `RegionSurfaceInputCombinations.input_not_seen_after_leaving_region` cases). `AbyssState.geo_loc` now records each element's last-seen `Window::geometry().loc` and `shell::reanchor` (called from `CompositorHandler::commit`) shifts the stored floating rect by any delta, holding `render_location` — the surface origin — constant. Suite: **RC=0, 743 passed, 0 failed against 85 skip entries**. `zwlr_virtual_pointer_v1` then closed the smaller of the two remaining protocol gaps: smithay 0.7 has no module for it, so `protocols/standard/virtual_pointer.rs` writes the dispatches out against the wlr bindings smithay re-exports, following `output_power.rs`. The protocol is frame-batched by design — motion, buttons and axis state queue and nothing is delivered until `frame` — so each device carries a pending batch in `AbyssState.virtual_pointer` (the resource's user data is `&`-only in `Dispatch::request`, so the batch cannot live there), and `frame` replays it through the existing `inject_pointer_*` entry points, keeping idle activity, click-to-focus, cursor clamping and lock suppression. Two details were not guessable: discrete scroll steps must be stored as `discrete * 120` because smithay re-divides by 120 for the legacy `wl_pointer.axis_discrete` event (`wayland/seat/pointer.rs:150`), and `motion_absolute`'s output geometry has to be resolved *before* the pending batch is mutably borrowed or `state` is borrowed twice. Suite: **RC=0, 755 passed, 308 skipped, 0 failed against the same 85 skip entries** — the 12 tests were wlcs skips, not skip-list entries, so the ratchet did not move; foreign-toplevel (30) is now the only genuine unimplemented protocol left. A second bloc of 20 then came out for the same reason the first did — one missing path, not one bug per suite. `pointer_moved` was the *only* code that delivered `wl_pointer` focus, so focus was re-evaluated on device motion and never on a change of scene: a stationary pointer never learned that a window had moved or resized under it, that a subsurface had slid under or out from under it, or that `wl_surface.set_input_region` had shrunk away from beneath it. `AbyssState::refresh_pointer_focus` is the scene-driven twin — hit-test the current pointer location and deliver `motion`+`frame` only when the (surface, rounded surface-relative position) pair actually changed. That guard is load-bearing rather than an optimisation: smithay's `PointerInnerHandle::motion` forwards a same-focus refresh as an unconditional `wl_pointer.motion` (`wayland/seat/pointer.rs:95`), so an unguarded refresh on every commit would spam every strict listener in the suite and turn passing tests red. It is called from `CompositorHandler::commit` — committed state only, which is exactly why `subsurface_does_not_move_when_parent_not_committed` correctly sees nothing — and from `shell::place_at`, deliberately *not* from `arrange`, since `pointer_moved` itself calls `arrange` via focus-follows-mouse and would re-enter motion delivery mid-flight. It changes neither output nor keyboard focus; those are human-motion behaviours, and driving keyboard focus from a commit hook invites recursion. Retired 12 `RegionSurfaceInputCombinations`, 4 `SubsurfaceTest` and 4 `ClientSurfaceEventsTest` entries. Suite: **RC=0, 775 passed, 308 skipped, 0 failed against 65 skip entries**. |
| 9d | Node-level redaction, fail-closed on stale/absent tree | **landed; blocked on a tree source** | `render/capture.rs` carries the node path: `resolve_nodes` is the fail-closed resolver (COMP-02 §7 amended by VOL2 §A-10) — a stale or absent tree with a known `secret` node redacts the *whole* surface, and `Absent` is deliberately distinct from `Present` with an empty node list; node rectangles are mapped surface-local → compositor-logical and clipped. Tests drive it from a synthetic tree. The tree source exists (`protocols/semantic/`, M22) but no shipped client publishes a tree, so every surface still answers "no tree, no secret node known". |
| 9e | Window-rules engine; `class_source`, `irreversible_capable` | **done** | `shell/rules.rs` matches at map time and re-evaluates on commit; all COMP-05 §4 actions and matchers apply except the `launching-principal` matcher (stub 7). `irreversible_capable` is rule-derived: the policy-owned `windowrule "irreversible-capable true\|false"` pins it, otherwise it defaults true for apps whose desktop entry lists `WebBrowser`, `Email`, `TerminalEmulator` or `FileManager` (looked up once per window by app id). `class_source` records which origin raised sensitivity (`CLASS_SOURCE_*` in `shell/rules.rs`: default, X11 classifier, `capture.redact-app-id`, or windowrule index). Both are in `get_windows`; the unit tests the gate names are in `shell::rules::tests` and `config::tests::parses_geometry_and_classification_rules`. The S-06 §3.3 "matching `irreversible` rule" half of the default waits on the irreversible matcher (milestone 18). |
| 9f | Benchmark harness (COMP-14 §2 + A-14 budgets) | **harness landed, no subjects** | `abyss/bench/` exists: a hand-rolled sampler that keeps every sample and reports p50/p99/p99.9/max against the COMP-14 §2.1/§2.1b table encoded as data, plus the counting allocator §3 requires, exiting non-zero on a budget miss (ADR 0043). None of the five subjects §4.1 names can run yet — `check()` and scope match need milestone 16, audit encode 12, tree serialize 22. What runs today is the harness's own timer floor. The §5 baseline/regression machinery is still owed. |
| — | **PHASE 1 EXIT** — 14 consecutive days as the only compositor on real hardware | **not started** | Blocked on the rest of milestone 3's gate, on 4 and 6, and on 9f. Abyss is now *launchable* from any greeter: `ec-abyss --session` plus `packaging/abyss.desktop`, `packaging/abyss-session`, `packaging/abyss-session.target` (ADR 0032). The DRM backend has now booted on real KMS (2026-09-10) as well as under VM/virtio-gpu, but that boot was launched by hand on a VT via `openvt`, not from a greeter, and ran for 60 s under a `timeout`. Nobody has yet used abyss as their session for a whole day, let alone fourteen. |

---

## Phase 2 — agent protocol

Renumbered by COMP-16 v0.2. Old → new: 10→11, 11→13, 12→14, 13→split
across 9d/17/22, 14→15, 15→16, 16→22, 17→24, 18→25. Milestones 10, 12, 19,
20, 21 and 23 are new.

| # | Milestone | State | Evidence |
|---|---|---|---|
| 10 | `policyd` skeleton; task store; grant compilation, issue, revocation | **landed** | `abyss/crates/ec-policy-eval/` holds the canonical CBOR codec (ADR 0044), the A-04 task object and counters, and the grant type; `abyss/crates/ec-policyd/` holds the S-04 §4 audit store (ADR 0046) and the task store that journals before it answers, issues COSE_Sign1 grants (ADR 0045) and revokes a closed task's grants in one record. The `task` record journals the statement as a BLAKE3 hash, never the text (ADR 0048). No socket — that is milestone 11. |
| 11 | Privileged socket; `agentd` skeleton; grant verification; `list_toplevels` | **done** | `protocols/agent/` serves `ec-agent.sock` while the `agents` hook is on, admits grants through `policy::Agent` and answers `list_toplevels`/`get_toplevel`/`hit_test` through `policy::scene`; `abyss/crates/ec-agentd/` is the skeleton client. `get_toplevel`/`hit_test` need `scene.read` and never read a `secret` window (that needs `scene.read.secret` and a per-request prompt, milestone 13); with no policy table `class_of` is `secret` for every window, so nothing is readable yet. Gate: the scope leakage suite (`protocols/agent/leakage.rs`) runs every grant in its matrix against every window, through a test-only class override, and passes; event delivery, `wait_for`, captures and `filter` are `#[ignore]`d until their milestones add those paths. Open fail-open gap: revocation is not pushed from `policyd`, so a revoked grant stays live until it expires. The human socket serves `get_agents`, `pause_agent`, `resume_agent`, `terminate_agent` and `revoke_grants` (`ipc/methods.rs`, over `policy::lifecycle`); `get_agents` omits the recent action count, which only policyd can supply. |
| 12 | Audit spine: append-only journal, req-id chaining, `trace` | **done** | `policyd/src/audit.rs` is the S-04 §4 hash-chained store (built at milestone 10 per ADR 0046), now on the S-04 envelope: all nineteen §1.1 kinds (`policy-eval::audit`), ns `ts`/`mono`, a 16-byte `chain_id`, sealed segments named `audit-<date>-<n>.cbor.zst`. `policyd.sock` ingests one canonical-CBOR emission per packet from the session user and refuses kinds the compositor does not emit (COMP-12 §2). abyss `audit/` emits on that link: `request`/`decision`/`result` for every scene request (a full socket answers `paused` and runs nothing), `lifecycle` on agent start/stop, `focus` on keyboard focus changes (handles only, ringed up to 4096 with a gap marker). `ec-audit` (`ec-audit`) reads the store without changing it: `verify` (chain, `seq`, rotation anchors), `trace --req-id [--principal]`, `query --principal/--kind/--outcome/--since`, as JSON lines; its tests are the M12 gate over synthetic records. Records are written into one reused buffer and copied only when they must queue (COMP-12 §1). Owner rulings 2026-10-01 (VOL1 F-11..F-14): the grant/revoke bodies, `paused` for a stalled agent, the `audit_gap` marker, a 4096-record ring. Still owed, each with the milestone that brings its source: `capture`/`input`/`perception`/`launch`/`policy` producers, and `serial` with the COMP-08 §9 event serial. Retention is next; the SQLite index (queries scan), `replay` and `export` land when something needs them. The 5-minute external anchors are their own milestone, after the anchor destination (S-04 §7 open decision 1) is settled. Emitter authentication is uid-only until abyss runs as a systemd unit and `policyd` checks its cgroup (owner-approved, separate PR). |
| 13 | Agent seats; injection; focus arbitration; `agent-override` chord | **in progress** | `eclipse_agent_seat_v1` (protocol v2, `protocols/agent/seat.rs`): one `wl_seat` per agent, created on `get_seat`, with keyboard/pointer/touch; focus, key, keysym, text (text-input, else keysym typing), pointer, button, axis, touch, click, `preflight`. Every act goes through `policy::enforce` (COMP-08 §10). Agent focus never moves human focus; X11 windows are refused as agent focus; pointer acts reach only the decided window when it is topmost; nothing runs under the lock. Super+Escape pauses every agent and opens the emergency panel; Super+Shift+Escape terminates them. Gate tests in `seat_tests.rs`: wire end to end, isolation property loop, held keys released on teardown. The agent `wl_seat` is announced only to clients owning a window its seat capabilities can act on (`protocols/agent/seat_global.rs`; gate test in `leakage.rs`); clients connected when the seat is made still see a decoy appear (KNOWNBUGS SEAT-01). Generations, atomic batches and `compat_lock` exist (`protocols/agent/{generation,atomic,lock}.rs`); `action` is not wired to `request_action`; xdg_activation from agent-launched clients unchecked. |
| 14 | Atomic batches, `click`, `wait_for`, dedupe, generations | **in progress** | Protocol v3 (`eclipse_agent_seat_v1`, `eclipse_scene_v1`): `begin_atomic`/`commit_atomic`/`abort_atomic` (`protocols/agent/atomic.rs`: steps are queued, checked as a whole at commit, then run in one dispatch; focus loss, a gone or unmapped target, a stale generation or a pause answers every queued request and the commit with the cause and runs nothing), request dedupe (`dedupe.rs`, 60 s, longer for prompted requests, `duplicate` with the original status as detail), toplevel generations (`generation.rs`, in scene events, `result`, `focus_changed`, `hit`; `expected_generation` checked before any act runs), `click` per COMP-08 §4 (node 0 clicks (x, y)), `wait_for`/`cancel_wait`/`waited` (`wait.rs`: toplevel_appears, title_matches, focus, generation_gt, unmapped, idle; woken after each dispatch round and by one deadline timer, not polled), `compat_lock`/`compat_unlock` (`lock.rs`: the human's keys, buttons, scrolls, touch and tablet tip/button input for the locked window are queued and replayed on release, timeout or pause; the holder's own acts on it go through the human seat as `agent_compat`), `action` (`no_such_action` until COMP-09). `policy::enforce` runs dedupe (step 2, `enforce::dedupe`/`admit`, on arrival) and the generation check (step 8, before 8b) itself; `enforce::dry_run` decides every batch step before any runs, so a policy refusal, prompt or deferral anywhere runs nothing; `seat.atomic` and `seat.compat_lock` are in `SEAT_CAPS` with their own scopes and table checks. Gate tests in `seat_tests.rs` (`m14`). The compat-lock indicator (COMP-10 §3.4, `trusted_ui/indicator.rs`): the locked window is outlined in the agent's colour, and a pill under the capture marker names the agent, the seconds left and how many human inputs are held. See KNOWNBUGS BATCH-01, GEN-01, LOCK-01, WAIT-01. |
| 15 | Trusted UI: prompt, emergency panel, phrase | **in progress** | Capture indicator (COMP-10 §3.6) since milestone 8. `trusted_ui/` holds the modal primitive and its owners: erase confirmation (§3.10, ADR 0061), command approval (§3.11, ADR 0067), personal-secret entry (`phrase.rs`, §2: `agent-attention` opens it while unset; stored 0600 in `$XDG_CONFIG_HOME/eclipse/phrase`, outside the config RPC; shown on every prompt; `phrase {set}` event) and the agent consent prompt with its parked-request queue (`consent.rs`, §3.2, COMP-11 §4: five answers, Deny default, scopes shown whole or the prompt is refused, 8 parked per agent). The emergency panel (`panel.rs`, §3.3): overview with Resume all / Terminate all / Change secret phrase, a page per agent with Pause/Resume, Revoke, Terminate and its last 20 actions from `policyd`, confirmations on every destructive control; built on the modal primitive, so phrase, seat hold and capture exclusion apply. Changing a set phrase is offered only there, behind a confirmation. The batch prompt (§3.7, `trusted_ui/batch.rs` over `policy/batch.rs`) enumerates every `(handle, node)` target, 20 to a page, one batch per agent waiting. A left click on the capture marker or a compat-lock pill opens the panel (§3.3); the press reaches no client.
| 16 | Policy table enforcement; prompt and defer paths | **in progress** | `ec-policy-eval::check` (evaluator, hard rules, tighten-only defer) and `table` (canonical CBOR, domain-separated signature). `policyd` compiles the S-02 fast-path subset from `/etc/eclipse/policy/` and `~/.config/eclipse/policy/` (`ec-policyd/src/policy.rs`; shipped `default-policy.kdl` when none), signs it, pushes it after the key offer and on change. abyss verifies against the pinned key, refuses rollback, swaps it in (`policy/table.rs`), audits a `policy` record; with no table `create_agent` is `POLICY_UNAVAILABLE`. Link v2 (`ec-policy-eval/src/link.rs`): table, defer, mint, revoke, terminate, audit tail. Every acting seat request runs it (`policy/enforce.rs`). Gate suites: S-02 §7 golden decisions (`ec-policyd/tests/golden.rs`, 2376 recorded cases, compiled and post-wire tables must agree), p99 under 50 µs in the same file, and the no-mutation suite (`protocols/agent/seat_tests.rs`, every refusing step of COMP-08 §10). policyd mints the on-screen scope from a "for this task" / "unattended 1h" answer on the principal's live task (`TaskStore::mint_from_prompt`; unattended capped at 1 h and the task deadline). Defer: `deny` when the principal has no acting task, else `prompt`, never `fallthrough`; the chain-reading defer predicates (`provenance_contains`) wait on M18 putting the chain on the link. Link `open_task` opens a human-origin task with its first grant atomically and `close_task` cancels it, broadcasting `revoked`; their sender is meant to be the COMP-19 commit slot (A-08 §5.2), which does not exist yet, so nothing in production opens a task (KNOWNBUGS TASK-01). |
| 17 | Policy-driven sensitivity classes; classification races | **in progress** | One `classify()` in `ec-policy-eval/src/classify.rs` (S-05 §3 lattice join: owner `classify "public"` sets the base, every other source only raises; X11 never `secret`), and `trust()` (S-05 §6). `policyd` compiles `classify`/`trust`/`defaults { sensitivity }` into the table (wire format v2); matchers needing the semantic tree are compile errors. abyss holds classes per window (`policy/classes.rs`): raises immediate, downgrades after 500 ms continuously absent, recomputed on map and commit; a parked prompt whose target rose answers `class_changed`; capture redacts policy-`secret` windows while a table is live. Gate tests: monotonicity and order independence (`classify.rs`), the title-flicker race (`leakage.rs`). Not yet: url/node facts (COMP-09), semantic-tree commits as a recompute trigger, the 200-case class golden corpus, the redaction pixel proof across transforms. The manual `sensitive` set remains as the compositor's own raise. |
| 18 | Provenance chain; irreversible matcher | **not started** | Blocked on F-03 (defect 13) for the S-07 §5 `stamper` enum. |
| 19 | `brokerd` | **in progress** | `abyss/crates/ec-brokerd/` (AGPL, TCB): XChaCha20-Poly1305 store with per-secret keys wrapped by a sealed master key behind a `Sealer` trait (software/mock sealer and Argon2id passphrase fallback; no TPM backend, no tss dependency), `bound_to` matching, the three injection modes (`proxy_header` substitution, `field_fill`, `materialize`) plus TOTP, the `secret` audit record, locked-memory plaintext (`mlock`, `MADV_DONTDUMP`, zeroize on drop, `PR_SET_DUMPABLE=0`, `RLIMIT_CORE=0`), the nonce-bound unlock handshake and the `brokerd.sock` wire format. Secrets suite: `abyss/crates/ec-brokerd/tests/secrets_suite.rs`. Not yet: TPM sealer, the compositor's unlock prompt and `seat_secret_fill` call site (TCB-HOOKs), policyd accepting `secret` records from brokerd, the egress proxy as a client. |
| 20 | Per-agent egress proxy; netns + pasta; stub resolver | **not started** | Does not exist in any repo. |
| 21 | `cataclysm-pub` → `ec-term-pub` | **done (unreviewed)** | `abyss/crates/ec-term-pub/` (Apache-2.0; renamed from `ec-cataclysm-pub` and its C ABI removed, ADR 0114): node model with per-surface node ids and a caller-owned parent, line diffing, publish-rate policy, echo-off raise, OSC 133; the P-04 §8 throughput, echo-off and OSC 133 fixtures are Rust tests (`tests/fixtures.rs`) over a COMP-09 mirror tree. Not yet: the node model checked line by line against COMP-09; the Apotheosis publishers (T-17 §4). |
| 22 | `eclipse_semantic_v1` server + reference client | **in progress (unreviewed)** | `ec-protocols/protocols/eclipse-semantic-v1.xml` (Apache-2.0; `semantic` module, `xdg_toplevel` via `wayland-protocols`) and `ec-abyss/src/protocols/semantic/`: `tree.rs` (state-free model: raise-only sensitivity / `ext.irreversible` / `ext.credential` kept per node id so id reuse cannot lower; `password` text discarded for good; echo-off raise with the S-05 grace; rect clamp; 4,000-node budget keeping the focus path; 1 s retention), `mod.rs` (public-socket global, COMP-09 §2 protocol errors, action round trip with a 2 s ack timeout). Reference client `refclient.rs` forwards `ec-term-pub` batches to the wire. Tests: tree + action round trips, every protocol error, the redaction suite's live-tree arm (`tests.rs`, through `resolve_nodes`), COMP-15 §3 fuzz targets as deterministic property loops (`fuzz.rs`; no `cargo-fuzz` harness exists). **Capture is wired:** `render/capture.rs::semantics_for` (`:173`) calls `protocols::semantic::capture_facts` (`:174`). **Still waiting:** `read_tree` (for `eclipse_scene_v1.get_tree`, not in the XML) and `request_action` / `take_done` (for `eclipse_agent_seat_v1.action`) have no non-test callers; `ext.irreversible` validation needs the S-06 taxonomy (`taxonomy_known` is a fail-closed stub returning `false`). |
| 23 | `cataclysm` foot fork | **superseded** (ADR 0109: Apotheosis; see "Apotheosis" below) | Does not exist; vendoring undecided (defect 12, F-07 §1 VERIFY). |
| 24 | Launcher with cgroup attribution; agent workspaces; virtual outputs | **not started** | Virtual outputs are unimplemented; `outputs/` handles physical outputs only. Gated on C-00 §17 open item 1. |
| 25 | MCP surface in `agentd`; SDK; reference agent | **in progress (unreviewed)** | Console wave B2 (docs/internal/console-plan.md, A-08 §5-§13): `abyss/crates/ec-agentd/` is now a lib plus daemon. It links to `policyd` as the `agentd` peer (C2: Provision, TaskState, Revoked, Done, Refused in; PauseTask, CancelTask, Exited and `channel` audit out; redials every second), keeps the task model and a per-task conversation store (`$XDG_STATE_HOME/eclipse/conversations/<task>/`, append-only JSONL, 0700/0600, 30-day sweep, metadata beside it so History survives restart), serves `console.sock` (C5, the A-08 §7 method table and events, no `create_task`/`resume_session`/`unpause_task`/`answer_prompt`, grep-tested) and a per-task `mcp.sock` (C6: `initialize`, `tools/list`, `tools/call` with `task.say`, `task.ask`, `task.inbox`; A-03 §7 quotas on agent posts), and launches agents under `systemd-run --user --scope` plus `bwrap`. Tested against a fake in-process policyd. Agent sandbox (VOL1 §7): the launcher re-execs agentd as `--sandbox-init` inside bwrap to set `no_new_privs`, a Landlock allow-list (package and runtime read-only, scratch read-write, manifest `fs.read`) and a seccomp deny-list (ptrace, mount family, keyring, bpf, perf, module, namespaces, raw/packet sockets), fails closed without Landlock, refuses `net.egress` (`egress_unavailable`, no proxy until M20) and puts `MemoryMax`/`TasksMax`/`CPUQuota` on the scope. Session records and resume (A-08 §5.4, F-21, F-23, A-06 §7): `sessions/<task>/record.jsonl`, `session.restore` for a task provisioned with `resumes`, trust carried, `list_sessions` `eligible`. `ec-ref-agent` restores at start and says how many entries. Not done: the M25 catalog beyond the three task tools plus `session.restore`, the SDK, the egress proxy, grant-derived filesystem rules, model-level records (no inference path), the A-08 §5.3 `context` message. See AGENTD-01. |
| B1 | COMP-19 `eclipse_protected_surface_v1` plumbing (console wave, `internal/console-plan.md` C4) | **built, tests pass; unreviewed** | `ec-protocols/protocols/eclipse-protected-surface-v1.xml` (Apache-2.0, `protected` module) and `ec-abyss/src/protocols/protected/`: public-socket global; handle-based registry in `AbyssState::protected` (surfaces by `u64` handle, slots by id with owner, host, kind, position, compositor-held `Draft`, unpause task); COMP-19 §2/§8 rules (one object per `wl_surface`, one slot per surface, 4 per client, statement at most 1000 chars, `set_draft` 10/s with the latest kept and flushed on a calloop timer, destroy effective at next commit and cancelling the slot). `input/origin.rs`: `Origin` (physical, agent_seat, agent_compat, virtual, scripted, injected) tagged at `process_input_event` (physical), the virtual pointer, and the agent seat; `protected/gate.rs` drops everything but physical at each delivery point (keys, pointer focus and buttons, scroll, touch, tablet), counts for `input_refused` (at most 1/s), refuses non-physical focus onto a protected surface (`shell/focus.rs`, agent seat `focus` is `out_of_scope`), consumes an unmodified physical Enter while a slot exists and a physical press inside the slot rectangle. `ec-abyss` gains the `wlcs` feature (accepts `injected`; off in release). Tests: `protected/tests.rs` (errors, limits, coalescing, origin matrix, Enter isolation, slot rectangle), `seat_tests.rs` (agent seat). **Hooks now forward:** `protected/hooks.rs` calls `trusted_ui::commit` (size, draft change, move, gone, Enter, click); the refused-input record is `audit/`'s. **Not checked off here:** capture exclusion and agent-scene exclusion. See KNOWNBUGS PROT-01. |
| — | **PHASE 2 EXIT** | **not started** | Also depends on `policyd` (S-01..S-04) and `agentd` (A-01, A-02), neither of which exists in any repo. |

---

## DE userland — COMP-17, DP-2, F-01 §4

Started 2026-09-11 against the plan at
`~/.claude/plans/ok-claude-today-we-inherited-cook.md`, which holds the owner's
settled decisions and the build order. Before it, everything the user saw was
a Quickshell/QML config outside the repo; that is retired, and every pane is
now a crate in this workspace. Appendix B's F-01 §4
requires every setting to be reachable from a GUI, with the files still the
source of truth and the GUI writing only through the COMP-13 §1.4 API — never a
parallel one.

| Unit | State | Evidence |
|---|---|---|
| A0 KDL round-trip spike | **done** | verdict at the foot of `docs/internal/handoff/2026-09-11.md`: byte-splice edits round-trip, the `value_repr` trap is real and is handled |
| A1 declarative schema | **done** | `abyss/crates/ec-abyss-config/src/schema.rs`, three-sided anti-drift over `schema::KEYS` (`ac3cb4f`) |
| A2 `abyss.kdl` / `policy.kdl` split | **done** | `a95d657`, ADR 0037. Ownership is refused in both directions at parse time, naming the other file |
| A3 config over the socket | **done** | `ipc/config_rpc.rs`, per-file gate rows, `Policy` rows default-closed (`b63b6ac`) |
| A4 self-write vs. hot-reload | **done** | one `apply_loaded`, no `config-error` storm, a genuine external rewrite still reloads (`6d8f5a8`) |
| A5 `ec-ctl config` + coverage ratchet | **done** | `18b97cf`; `shell/ci/gui-coverage-exceptions.txt` may only shrink |
| `docs/CONFIG.md` | **done** | generated from the schema (`fab0eb3`) |
| B2 `abyss/crates/ec-ipc` | **done** | `5ebe0a9`. Raw fd exposed, non-blocking, no async runtime — it drops into a calloop client loop |
| B1 `shell/crates/ec-ui` | **done** | `a501576`. `tokens.rs` (the style spec's only transcription; its non-colour tokens now live in `abyss/crates/ec-style-tokens` and are re-exported, X2), `theme.rs` (style fns over iced's stock widgets), `widget/` (the 44×25 toggle and the bar chart, written from scratch because the spec fixes their geometry), vendored instanced typefaces under the repo-root `assets/fonts/` |
| B5 settings app | **done** | `770ff33`. Controls generated from `get_config {schema:true}`; `policy.kdl` keys read-only; the Display pane closes stub 15(a) by driving `calibrate_output` |
| B3 taskbar (`ec-hyperion-bar`) | **done** | `3a6f7a5`; renamed from `eclipse-bar` and split so toasts, center and launcher are their own crates (`0eddb2b`, ADR 0052). Chips condense through a ladder (full → name → icon → bare, then `+N`; `c46ff92`). Workspaces, window list and clock on an `iced_layershell` layer surface; refreshed by `subscribe`, not polling. `wlr_foreign_toplevel_management` stays absent — verified 2026-09-11, `wayland-info` advertises no `foreign_toplevel` global with the bar running. Window text is `Window::label()`, so a `Trust::Secret` window reads "Protected window". Tray/audio/network/BT/battery/notification cells arrived with B4 |
| B4 control center + services | **in progress** | Landed: the notification server, system status (network/BT/battery), session control, the bar's status cells, the toast stack (`ec-toasts`), the control center (`ec-center`, `2408781`; removed 2026-11-15, its jobs moved to the bar's widgets), the `.desktop` reader (`c9fab92`) and the launcher GUI over it (`ec-launcher`) — a centred overlay surface that takes the keyboard, filters as you type and refuses a terminal-only entry out loud. Since landed (`360b704`, ADR 0053): the SNI tray (watcher + host, dbusmenu flattened), wifi/Bluetooth pickers and status actions, and `ec-secret-prompt` for passphrases and PINs; the `org.freedesktop.ScreenSaver` bridge (`ec-services/src/screensaver.rs`, ADR 0051); and the launcher now reads `misc.terminal-command` and hides `Terminal=true` entries unless one is configured (`654ad79`, `ee5f76a`). Owed: clipboard history (`smithay-clipboard`, a new dependency and therefore an ask first). Audio is `ec-services::audio` over the PulseAudio native protocol: the default sink and source, both device lists with default switching (the Volume widget's picker, ADR 0065 amendment), per-window mute, and the monitor tap. Notifications (ADR 0091): normal/quiet/DND modes, persisted history with unread count, per-app rules, in-house sounds, and the bar bell as a reveal drawer (mode switch, quick view, scrollable history, `SetViewing` toast suppression); toasts gained hover-pause, icons, markup, grouping and progress. Owed: per-output toast placement, frost-mode BLUR-03 |
| B6 policy viewer | **done** | `1a5d506`. A plain `xdg_toplevel` reading `policy.kdl` off disk, never over the socket — `Policy/Read` stays closed. An empty allowlist renders as a sentence saying every client is denied, never a blank list. The policy-owned set is restated locally with a mirroring test rather than linking `abyss`; no `tests/coverage.rs` (that ratchet is settings-specific) |

Out of scope by decision (plan B7): the compositor-drawn policy editor (that
stays milestone 15), the first-boot overscan offer, and bind/windowrule editing.
Desktop icons (DP-6) and `mode` behaviour (DP-3) were on this list and are now
in progress as DE mode (C-24, ADR 0090). The `mode` key itself has landed;
the taskbar (pager as desktop grid) reads it, and abyss starts `ec-desktop`
(`shell/crates/ec-desktop`, the icon layer) only under `mode "de"`.

The toolkit is iced 0.14 + `iced_layershell` 0.19.1, all Rust, in house — no
Quickshell and no QML (ADR 0038). Blur under a translucent client is abyss's
own `decoration { blur }`, not the toolkit's, and the panes read the
compositor's corner radius over `get_config` (`ec_ui::ipc::fetch_config_radius`, `6d85517`).

---

## Component map (COMP-01..COMP-16)

| Spec | Where the code is | State |
|---|---|---|
| COMP-01 backends | `abyss/crates/ec-abyss/src/backend/{mod,winit,drm,gpu}.rs` | winit exercised; headless exercised by wlcs; DRM verified on real KMS 2026-09-10 (two outputs, native modes, live client). `mod.rs` holds the trait; nothing outside it touches winit/DRM/libinput/GBM types. `gpu.rs` is §4's device ranking, unit-tested over synthetic candidates and observable live with `abyss --list-gpus`. |
| COMP-02 render | `abyss/crates/ec-abyss-render/src/` (14 modules) and `abyss/crates/ec-abyss/src/render/capture.rs` | Damage tracking, direct-scanout candidate selection, frame-level and node-level redaction (`capture.rs`), capture indicator, blur and effects, animations. `sanitize.rs` drops empty rectangles from `FB_DAMAGE_CLIPS` before a DRM commit — the kernel refuses the whole commit with `EINVAL` ("invalid damage clip") on one (COMP-02 §4). |
| COMP-03 outputs | `abyss/crates/ec-abyss/src/outputs/{mod,power,edid,overscan,calibrate,persist}.rs` | Hotplug, layout, EDID identity, overscan calibration, persistence, per-output rules (mode/position/scale/transform/enabled/vrr/lid-close). No virtual outputs (COMP-03 §6, milestone 24). |
| COMP-04 input | `abyss/crates/ec-abyss/src/input/{mod,grabs,idle,inject}.rs` | One human seat: keyboard, pointer, touch, tablet tools, touchpad swipe gestures (`gesture` binds), VT-switch intercept, bindings, move/resize grabs. Device config (COMP-04 §2): global `accel-profile`, `accel-speed`, pointer `scroll-method` and touchpad natural-scroll/tap/tap-and-drag/dwt/click-method/scroll-method, overridden per libinput device name by `input { device "<name>" { } }`, which also carries touchscreen/tablet `calibration`; `input::device_settings` resolves them, `backend/drm.rs` applies them on device add and on every reload. `input/inject.rs` is the wlcs/IPC synthetic-event path, not COMP-04 §6 agent injection. Agent seats live in `protocols/agent/seat.rs`; the override chord pauses every agent (stub 9). |
| COMP-05 shell | `abyss/crates/ec-abyss/src/shell/mod.rs` | radiant (default, weighted n-ary tree, drop-zone drag, priority; ADR 0058) + dwindle classic + master, workspaces, floating, focus. App identity is a `/proc` stopgap (`data_control.rs:15` TODO) — the provenance record is Phase 2. Window rules match at map time and re-evaluate on commit (`shell/rules.rs`), which also produces the `irreversible_capable` and `class_source` toplevel facts (milestone 9e). |
| COMP-06 standard protocols | `abyss/crates/ec-abyss/src/protocols/standard/` (39 modules) | activation, background_effect, capture_event, compositor, data_control, data_device, decoration, dmabuf, drm_syncobj, foreign, foreign_toplevel, fractional_scale, frame_timing, gamma_control, glass, idle_inhibit, idle_notify, image_copy_capture, input_method, layer_shell, output_management, output_power, pointer_constraints, pointer_extra, presentation, primary_selection, screencopy, seat, security_context, session_lock, shm, shortcuts_inhibit, surface_extra, system_bell, tablet, text_input, toplevel_icon, virtual_pointer, xdg_shell. |
| COMP-07 XWayland | `abyss/crates/ec-abyss/src/xwayland/{mod,xwm,security,sync}.rs` | Rootless, eager start; the `xwayland` config block is honoured. |
| COMP-08 agent protocol | `abyss/crates/ec-abyss/src/protocols/agent/`, `abyss/crates/ec-protocols`, `abyss/crates/ec-agentd` | `ec-agent.sock` served while the `agents` hook is on; admission, scene queries and seat requests through `policy/` (see the Phase 2 table, M11–M16). Never exercised end to end on a live session with a human trusted-UI commit. |
| COMP-09 semantic protocol | M22 | Server and reference client written; capture is wired (`capture_facts`); `get_tree` and seat `action` have no non-test callers (see M22). |
| COMP-10 trusted UI | `abyss/crates/ec-abyss/src/trusted_ui/` (17 modules plus `mod.rs`) | Indicator, modal primitive, consent, erase and command-approval prompts, phrase, emergency panel, commit path to `policyd`. No COMP-15 trusted-UI suite. |
| COMP-11 policy | `abyss/crates/ec-policy-eval`, `abyss/crates/ec-policyd` | Milestone 10: task store, grant issue/revoke (see the Phase 2 table). In-compositor `policy/` does grant admission, the agent scene filter, the signed table (`table.rs`) and `check()` for agent seat requests (`enforce.rs`, M16 in progress). `check()` is not called for any human-path operation; rate/quota are uncounted and most `defaults` keys unenforced (KNOWNBUGS SEC-01..06). |
| COMP-12 audit | `abyss/crates/ec-policyd/src/audit.rs` | The S-04 §4 store, landed early at milestone 10 (ADR 0046). Provenance emission from abyss is `abyss/crates/ec-abyss/src/audit/mod.rs` (M12). |
| COMP-13 human IPC + config | `abyss/crates/ec-abyss/src/ipc/`, `abyss/crates/ec-abyss/src/config/` (apply, watch), `abyss/crates/ec-abyss-config` (schema, parse, edit), `abyss/crates/ec-ctl`, `abyss/crates/ec-ipc` | Socket, gate table, event stream, KDL parse + hot-reload, plus (2026-09-11) the §1.4 write API: byte-splice in-place edits, a declarative schema over every key, per-file gate rows after the `policy.kdl` split, `ec-ctl config` verbs, and `abyss/crates/ec-ipc` as the client half. |
| COMP-14 performance | `abyss/bench/` | The harness exists (milestone 9f, ADR 0043): a sampler that keeps every sample and reports p50/p99/p99.9/max, the §2.1/§2.1b budget table as data, and §3's counting allocator so a bench on a no-alloc path fails on its first allocation. Nothing real is plugged into it yet — §4.1's five subjects arrive with the milestones that create them — so the frame budgets milestone 4's gate cites are still unmeasured. §5's per-commit baselines and the >10% regression gate are unbuilt. `--stats` remains a live-run diagnostic, separate from the harness. |
| COMP-15 testing | `cargo test --workspace`, `.github/workflows/gate.yml` | About 5,800 `#[test]` functions across the workspaces (`rg -c`: abyss 2145, apotheosis 1816, shell 1357, installer 283, portal 128; largest crates `ec-abyss` 1024, `ec-services` 343, `ec-abyss-render` 339, `ec-hyperion-bar` 316), enforced by CI. Mostly unit-level. Of the twelve COMP-15 §2 security suites only fragments exist: scope leakage (`protocols/agent/leakage.rs`), the redaction live-tree arm (`protocols/semantic/tests.rs`), `ec-brokerd/tests/secrets_suite.rs`, and `semantic/fuzz.rs` property loops. No compat matrix. |
| COMP-16 milestones | this file | — |
| COMP-18 annotations | `abyss/crates/ec-abyss-render/src/{annotation,select}.rs`, `ipc/methods.rs` | Compositor-drawn annotation pass (above clients and cursor, below trusted UI) and region selector; `annotation_create/update/destroy/clear` gate rows; titles and a pick marker (ADR 0040, ADR 0054). The consumer is Oracle-Eyes (`../oracle-eyes/`, ADR 0041; `get_outputs` allowed by ADR 0050). |
| COMP-19 protected surface | `abyss/crates/ec-abyss/src/protocols/protected/`, `input/origin.rs`, `abyss/crates/ec-protocols/protocols/eclipse-protected-surface-v1.xml` | B1: protocol, registry, input origin, Enter and slot-rectangle isolation. Slot card, arming and commit forward to `trusted_ui::commit`; capture and agent-scene exclusion are open (see B1). |

---

## Known stubs and deliberate omissions

Every `TODO`/`FIXME`/`unimplemented!`/`todo!`/`stub`/`implemented: false` hit
in the tree is accounted for here. There are no `unimplemented!()` or `todo!()`
macros anywhere in the workspace.

1. **No IPC gate row is unimplemented** — `type_text` and `click_at` landed;
   `every_row_is_implemented` (`ec-abyss-wire/src/gate.rs`) pins it.
2. **Manual sensitive set** (`state.rs:284`, the `sensitive` field) is a raise-only stub; policy
   classes (`policy/classes.rs`) raise windows automatically while a table is live (M17).
3. **App identity is a `/proc` read** (`protocols/standard/data_control.rs:15`,
   `TODO(COMP-05)`) — to be replaced by the app identity/provenance record.
   *Unblocked by:* COMP-05 §6 provenance work in Phase 2.
4. **Cursor capture refused** (`image_copy_capture.rs:344`; `CursorSessionData` at `:361` never produces a frame) — a session asking
   for cursor capture is handed back stopped. Matches the `capture.cursor`
   default of `no`; a real implementation waits on the capability model.
5. **xcursor theme on DRM: done, startup-only** (`ec-abyss-render/src/cursor_theme.rs`)
   — opt-in: with `XCURSOR_THEME` unset the pointer is the built-in accent arrow (the
   host's `default` theme is not used). A named theme, `XCURSOR_SIZE`/`XCURSOR_PATH`, the
   `Inherits` chain and `default` are resolved and decoded once when the DRM backend starts, never on the render path.
   Named `wp_cursor_shape_v1` shapes draw the theme image nearest `size x output scale`;
   a shape the theme lacks (or no theme) draws the built-in accent arrow, which moves
   (`cursor_anim.rs`: morph, press, busy spin, grab, not-allowed shake; rests under
   reduce-motion), and the generated Eclipse theme's `wait` is animated. Not played:
   a third-party theme's animations (first frame only). Not reloaded: a theme change needs a restart.
   `render/capture.rs`'s baked-in cursor (`overlay_cursor`) draws the same themed shape: the
   backend installs the decoded theme once (`cursor_theme::install`) and a capture clones the `Arc`.
6. **Effects all draw** *(the `xwayland` block is now honoured — `enable` and `scaling-client`, `xwayland/mod.rs:193`, `:287`)*: `decoration` and `animations` now parse
   and validate in full (`config/mod.rs`), and `active-opacity` /
   `inactive-opacity` / `dim-inactive` / `rounding` render (`render/mod.rs`,
   `window_elements`; the rounded-corner mask itself is
   `render/effects.rs`, a custom texture program bound for the duration of
   each surface's draw, so every subsurface of one window is cut by the same
   rectangle and the window rounds as a single shape — verified nested under
   winit). `shadow` draws as one signed-distance-field pixel-shader element
   per window behind the borders, following the corner radius and discarding
   the region under the window so a translucent window is not darkened by its
   own shadow (also verified nested under winit). Window move animations are
   in `render/anim.rs`: the shell always maps a window at its target, and the
   store hands the render path a shrinking offset, so `scene`/`get_tree`
   never report an interpolated position. The same store drives `fade` (map-in
   alpha ramp, no fade-out) and `border` (focus-change colour crossfade).
   `workspaces` slides an arriving workspace in through the same store.
   `blur` is a dual-Kawase down/upsample chain (`render/blur.rs`) spliced in
   beneath each translucent window; every 9b effect now draws. Agents see target
   geometry, never an interpolated value (COMP-08's rule). Rounding (13) and
   blur now ship **on**; shadow and animations stay off. *Closed* — kept for
   the record.
7. **`windowrule` is complete except `launching-principal`**
   (COMP-05 §4). `shell/rules.rs` matches at map time and re-evaluates on every
   commit; `float`, `tile`, `workspace N`, `size WxH`, `position X,Y`,
   `output NAME`, `opacity F`, `blur true|false`, `fullscreen`, `sensitivity secret|normal` (raise-only),
   `app-trust`, `seat-compat`, `idle-inhibit`, `no-focus-steal` and `no-agent`
   all parse and apply. `no-agent`, `app-trust` and `seat-compat` set state
   nothing reads yet — COMP-08 `list_toplevels` and the COMP-04 §8 focus locks
   consume them; the COMP-07 clamps (X11 never above `standard`, always
   seat-locked) are applied where the rule is stored, not where it is read.
   Matchers `app-id`, `title`, `pid`, `cgroup`, `output`, `workspace` and
   `xwayland` all work; `app-id`/`title`/`cgroup` are full regexes (the `regex`
   crate, linear-time by construction because titles are client-controlled) and
   a pattern that does not compile is refused at parse time with the rule
   dropped whole, so a rule never applies in part. Placement actions get one
   deferred pass: most clients have no `app_id`/`title` at map time, so a
   window without an identity is re-placed on the first commit that carries
   one (`rules::Placed`), and placement is frozen after that. The `fullscreen`
   action fires last of all, so the rectangle it restores to on unfullscreen is
   the one the other rules just chose. Still unimplemented: the
   `launching-principal` matcher (needs COMP-08 launch tracking); it is refused
   at parse time. *Unblocked by:* COMP-08.
8. **Custom modes are refused by `wlr_output_management`** — a
   `set_custom_mode` request with valid dimensions fails the whole
   configuration rather than modesetting outside the connector's own mode
   list. Deliberate (a silent landing on a neighbouring mode is worse), but it
   is a real limitation for anyone using `wlr-randr` with a custom mode.
9. **`agent-override` is bound but inert** — Super+Escape is a built-in
   default bind carrying `Action::AgentOverride` and the config parser still
   refuses to let anyone rebind it, but it is **no longer inert**: `input/mod.rs::agent_override` calls
   `policy::lifecycle::pause_all` and opens the emergency panel. `agent-attention`
   (`SUPER+space`, COMP-13 §1.1 / COMP-10 §3.10) is in exactly the same state:
   a built-in default bind carrying `Action::AgentAttention`, reserved against
   rebinding, whose handler opens phrase entry when no secret is set and
   otherwise only logs until there is a pending decision queue to open. *Unblocked by:* milestone 15.
10. **No lease state** — COMP-08 §4.1 specifies interaction leases and
    enforcement step 6d. Still true: no lease state exists (no `LeaseHolder` type, no `handle →` holder map). *Unblocked by:* milestone 14.
11. **Press-time hit-test resolution — resolved** (node level still open) —
    `eclipse_scene_v1.hit_test` is served (`protocols/agent/mod.rs`, via
    `scene::hit`) and `policy/enforce.rs::resolve_at` resolves a point to a
    window before `check()`; `click_at` is gated `implemented: true`
    (`ec-abyss-wire/src/gate.rs`). Resolving to a semantic `node` waits on
    `read_tree` (M22).
12. **XWayland eager start, no hardening flags** — see milestone 7. Blocked on
    smithay upstream, verified in the vendored source.
13. **`agent-activity` is the one IPC event kind still never emitted.**
    `window`, `output`, `focus` and workspace events fire from
    `outputs/mod.rs`, `shell/mod.rs` and `ipc/methods.rs`; `config-error` now
    fires from `config/watch.rs::reload_now` when a reload is refused.
    **Stub 13 is therefore only partially closed** — `config-error` is done,
    `agent-activity` is not, so this entry stays open. `EventKind::AgentActivity` exists in `ec-ipc/src/lib.rs`
    but nothing emits it; agent clients can now attach (M11), so it can be
    wired from `protocols/agent/`.
14. **No standalone `sandbox` crate** — `abyss/crates/ec-agentd` exists and
    carries the agent sandbox (`src/sandbox.rs`: Landlock, seccomp, bwrap). It
    confines agent processes only; ordinary apps are unconfined.
15. **Overscan compensation has no first-boot offer.** Everything else is
    done. The backend (COMP-03 §2): `outputs/overscan.rs` (re-export of `ec-abyss-render/src/output_overscan.rs`; per-edge insets,
    clamping, the inverse map), `render/overscan.rs` (the scale-and-pad wrap
    plus the corner markers), the wrap wired into both `backend/drm.rs` and
    `backend/winit.rs`, the absolute-pointer inverse in `input/mod.rs`, the
    `calibrate.rs` seat-grabbing state machine, per-panel persistence keyed
    by EDID identity with the hand-written config winning over saved state,
    and both IPC methods (`set_output` with `overscan`, `calibrate_output`
    with `start`/`commit`/`cancel`) plus the `ec-ctl output ID overscan`
    and `ec-ctl output ID calibrate` verbs. The frontend: the Display
    pane in `ec-settings` shows the live insets, edits them against its
    own UI bound (`app.rs`, `THE_UI_BOUND`), and drives calibration on any
    output the user picks with Calibrate / Commit / Cancel
    (`Message::Calibrate` -> `calibrate_output`), including an output plugged
    in long after first boot. Confirmed working on hardware, 2026-09-18.
    **What is left is the first-boot/setup step that *offers* calibration**
    rather than forcing it — the user's explicit call, and still out of scope
    by plan B7. Note that `shell/ci/gui-coverage-exceptions.txt` still lists
    `output`: that entry is now only about per-output modes, scale and
    transform arriving as a collection node, not about overscan.
    Nothing is cropped by this feature at any point: the scene is scaled
    down into an inset rect and the margins are left black. The calibration
    overlay is compositor-drawn, not a layer-shell client, because trusted
    UI has to be.
16. **~~DE panels are opaque, not glass.~~ Resolved** — layer surfaces are in
    the blur path (`BlurKey::Layer`), blur ships on, and `theme::panel` paints
    `GLASS` again, over a `GLASS_DEEP` backdrop when blur is off (`c0545f3`,
    `6d85517`). Original entry: `STYLE.md` §Palette asks for
    `rgba(255,255,255,.035-.06)` over a `backdrop-filter: blur(28-56px)`.
    A Wayland client cannot blur what is behind it, so the glass fill is only
    half the effect and the other half has to come from the compositor —
    but `decoration { blur }` splices its dual-Kawase chain in beneath a
    translucent *window*, and layer surfaces are not in that path (and blur
    is off by default besides). Shipped that way, every panel drew as a flat
    4.5% white wash: grey on black, and unreadable over anything else.
    `ec_ui::theme::panel` therefore paints `SURFACE_0` opaque today —
    the secondary-surface colour `STYLE.md` itself names. The `GLASS` and
    `GLASS_STRONG` tokens are kept, unused, for when this is undone.
    *Unblocked by:* putting layer surfaces in the blur path, after which
    `panel` goes back to `GLASS` and blur stops being opt-in. Owner's call,
    deliberately deferred (2026-09-11) — opaque now, glass later.

17. **No semantic-tree publisher in a shipped client** — `protocols/semantic/`
    exists (M22) and `render/capture.rs::semantics_for` reads it via
    `capture_facts`, but no real client publishes a tree, so every surface still answers "no tree". This is
    the remaining half of milestone 9d: the redaction machinery and its
    fail-closed stale/absent arm are in `render/capture.rs`, driven in tests
    from a synthetic tree, while the real source waits on a publishing client. *Unblocked by:* milestone 22.
18. **Trusted-UI prompt grab** — resolved: `shell/focus.rs` sets
    `prompt_grab_active` from `trusted_ui::holds_seat`.
19. ~~**Clock calendar drawer**~~ — built (ADR 0079): the clock opens a month
    calendar drawer whose events come from an `org.eclipse.Calendar1`
    provider. The planned provider is the Ethereal add-on.

---

## Real-KMS boot record

**2026-09-10.** `ec-abyss --backend drm --stats` booted on this machine's own
hardware for the first time — RTX 4060 Ti, `nvidia-open-dkms`, launched on a
free VT with `openvt -sw` as root, `LIBSEAT_BACKEND=seatd`. Two runs, both
successful. Harness: `/tmp/abyss-kms/run.sh`.

What it proved:

- The libseat session, DRM master acquisition, GBM/EGL/GLES setup, atomic
  modeset, page-flip-driven frame scheduling and libinput keyboard path all
  work on real KMS, on the NVIDIA open driver.
- Both connectors came up on their **own** native modes and stayed there —
  HDMI-A-1 (connector 829) at 1360x768 on crtc 198 / plane 52, DP-3
  (connector 832) at 1280x720 on crtc 390 / plane 244. `Setting new mode`
  fires once per output and sticks.
- A kitty client mapped, rendered, and accepted live keyboard input: the
  second run's screenshot shows `ls` typed at the prompt with its output.
  `grim` exited 0 with a 2640x768 capture spanning both outputs.
- First frame timings from any backend: 465 frames over the run, ~1.0 fps
  idle rising to 38.1 fps while typing, render p50 ~500 us, submit p50
  ~166 us. The variance is damage tracking working, not a stall.

### The bug it found and fixed (COMP-03 §2/§4, commit `e024947`)

Both panels on this box advertise **byte-identical EDIDs**. Output identity is
derived from EDID, and `persist::set_key()` dedupes, so the pair collapsed into
a single `SavedOutput`: the second output was restored onto the first one's
saved mode. The `DrmCompositor` surface was then built for one mode while the
smithay `Output` claimed another, so the primary plane got `SRC_W/H` from one
and `CRTC_W/H` from the other. **NVIDIA primary planes cannot scale**, so every
atomic commit returned `EINVAL` and the backend retried forever — a log that
grew to 2.4 MB in 60 s. The fix keeps the scanout mode and the output mode in
sync via `use_mode`, so `src == dst` on the primary plane. After it, the same
run's deduped log is ~11 KB and the only repeated line is `[x4] config loaded`.

### Two logging traps, both of which have cost a session

- `stats::maybe_report()` calls `tracing::info!(frames, fps, ...)` with **no
  message string**. The journald layer stores those as `F_`-prefixed fields
  (`F_FPS`, `F_FRAMES`, `F_RENDER_P50_US`, `F_SUBMIT_P50_US`) with an *empty*
  `MESSAGE`, so they are invisible to `journalctl -o cat` and to any grep for
  "fps". Read them with
  `journalctl -t ec-abyss -o json | jq 'select(.F_FPS)'`. Their absence from a
  plain log dump is **not** evidence that no frames were submitted.
- `"queueing frame"` (`backend/drm.rs:2560`) is a `warn!` on the **error**
  branch only. A silent journal there means every queue succeeded.

### Cosmetic issues seen during the boot, all still open

None of these stopped the compositor; all are worth fixing before daily-driving.

- `EINVAL` when dropping DRM master on VT-switch-away.
- `ENOENT` reading a mode property blob just after a connector add.
- Duplicate modes in the connector mode list (HDMI-A-1 lists 1920x1080@60 and
  1280x720@60 twice; DP-3 lists 1920x1080@60 and 640x480@60 twice). *Not* an
  ambiguous-PREFERRED bug: `underscan_probe` shows exactly one PREFERRED mode
  per connector. The duplication is the real source of the earlier report.
- `vram=256MiB` in the GPU probe is the PCI BAR size, not real VRAM
  (already recorded as spec gap 2, COMP-01 §4).
- `refresh_mhz` is truncated rather than rounded.

---

## Deferred hardware verification

None of these can run inside the nested dev session; each needs a real TTY
login on the target machine. The first such login happened on 2026-09-10 and
retired part of this list — see "Real-KMS boot record" below for what it
actually covered.

**Done as of 2026-09-10:** the DRM/KMS boot itself (libseat session, DRM
master, GBM/EGL, atomic modeset, page flips, libinput keyboard, VT switch back
out), multi-output composition across two connectors on their own native modes,
and output persistence writing and re-reading `outputs.kdl`.

Still deferred:

- **Milestone 3 gate, remainder** — three monitors, hotplug, dock/undock
  restoring saved layouts. Two panels and no dock on this box.
- **Milestone 4 gate** — Firefox and mpv on KMS; direct scanout actually taken;
  explicit sync path exercised on a driver that reports syncobj eventfd
  support; COMP-14 frame benchmarks collected for the first time.
- **Milestone 6 gate** — suspend/resume across a real logind cycle, laptop lid
  open/close (this machine has no lid; needs different hardware or a synthetic
  ACPI event).
- **Liquid Glass on a real fractional-scale panel** — `decoration.blur.mode
  "glass"` was checked only in a nested winit abyss at scales 1 and 1.5. It has
  not been seen on KMS at a fractional scale, and its frame time against `blur`
  has not been measured on real KMS (M9f harness; C-13, #47).
- **VRR** — `vrr_capable`/`vrr_enabled` paths have never seen a VRR panel.
- **NVIDIA modeset refusal** — `check_nvidia_modeset` (`backend/drm.rs:408`)
  reads `/sys/module/nvidia_drm/parameters/modeset` and refuses to start when
  it is `N` (F-04 §2). The refusal path is untested on the failing
  configuration.
- **`--session` handoff** — `session::import()` /`teardown()` shell out to
  `dbus-update-activation-environment`, `systemctl --user import-environment`
  and `systemctl --user start abyss-session.target`, all best-effort. Never
  run from a greeter.

---

## What it takes to daily-drive Abyss

In rough order:

1. **Boot it from the greeter.** The compositor starts on real KMS and paints
   (2026-09-10). The session path is now fully *staged* on `mainframe`
   (verified 2026-09-18): `packaging/install-session.sh` has run, so
   `/usr/share/wayland-sessions/abyss.desktop` exists with
   `Exec=/usr/local/bin/abyss-session`, the binaries are symlinks into
   `target/release`, and `abyss-session.target`, `ec-hyperion-bar.service`,
   `ec-toasts.service` and `ec-screensaver.service` are installed
   and enabled under `~/.config/systemd/user/` (`oracle-eyes.service` is
   wanted by the target too). `ec-ctl config validate` checks
   `~/.config/eclipse/abyss.kdl`. *(2026-09-23: the dev host now runs abyss as
   its session, and the 2026-09-19 Framework install reached a working
   session from greetd — see `docs/internal/handoff/2026-09-19-greeter-to-abyss.md`.)*

   **The seat question is answered, and the answer is "nothing special".**
   The 2026-09-10 boot needed root and `LIBSEAT_BACKEND=seatd` only because
   `openvt` produces no logind session. A real greeter login does:
   `loginctl` shows `chase` on `seat0` at tty1, and logind puts an ACL
   (`user:chase:rw-`) on `/dev/dri/card1`, so libseat's logind backend hands
   over DRM master with no root, no `seat` group, and no seatd. Membership in
   `video` and `input` is not what makes this work and there is no `seat`
   group on Arch. That is the content of D-01 §5: *a user needs a logind
   session on a seat, and nothing else.*

   **Superseded 2026-09-19: the Framework install logged in to Abyss from
   greetd.** Kept for the record: Every part of the path is staged and every part
   of it is plausible, and none of that is the same as having done it. It is
   the one step that cannot be run from inside the session doing the staging,
   it requires a human at the machine, and until someone does it this line
   stays here. As of 2026-09-18 it has not been done.
2. **Milestone 3, 4 and 6 gates**, most of which want the same session as
   step 1 plus hardware this box does not have (a third panel, a dock, a lid).
3. **Exercise the milestone 9a protocols against real clients** — the globals
   are advertised and the handlers are written, but a third-party bar over
   `ext_foreign_toplevel_list` and mouse-look in a Proton game over
   `pointer_constraints`/`relative_pointer` have not been run.
4. ~~**A real xcursor theme** on DRM~~ — **done** (`cursor_theme.rs`; startup load,
   built-in arrow only for shapes the theme lacks).
5. **Effects (9b)** — optional by COMP-16 Open Decision 1. Borders, opacity,
   dim-inactive, rounding, shadows, blur and all four animations are in;
   nothing of 9b remains unimplemented.
6. **The last COMP-05 §4 rule** — the `launching-principal` matcher (gap 7);
   everything else in §4 now applies.

---

## Spec gaps found

Per the root `CLAUDE.md`: "specs and code disagreeing is a bug in one of them —
do not silently pick." These are recorded, not resolved. None of them has been
fixed by editing either side.

1. ~~**COMP-01 §5 says nothing about the user session manager.**~~ *Closed.*
   The gap was recorded against a stale reading — §5 runs to 14 steps, not 9 —
   but the substance stood: `session.rs` hands off to the systemd user session
   and its docstring calls itself *additive to the spec, not an implementation
   of it* (ADR 0032). §5 now states that session-manager integration is
   deliberately out of scope and points at ADR 0032, so a compositor that never
   talks to one still satisfies the section. Steps 10, 11 and 13 remain
   Phase 2 work with no counterpart in code yet.
2. ~~**COMP-01 §4 GPU ranking.**~~ *Closed — the spec was right and the code
   was taking a shortcut.* `backend/drm.rs` used to call smithay's
   `primary_gpu(&seat_name)`, a different and simpler policy. `backend/gpu.rs`
   now implements §4's ranking directly over every DRM device udev reports for
   the seat: render-capable first, then discrete > integrated > virtual, then
   VRAM, then PCI domain:bus:device.function ascending. The full ranked list
   and the reason are logged at startup.

   Two judgement calls worth knowing about:
   - **Discreteness is decided by PCI topology, not `boot_vga`.** On this
     single-GPU desktop the 4060 Ti is *also* the boot VGA device, so
     `boot_vga` alone would classify it integrated. An integrated GPU hangs
     directly off the host bridge; a discrete card sits behind a PCIe port
     bridge. `boot_vga` is recorded and logged as corroboration only.
   - **VRAM is a hint.** `mem_info_vram_total` where the driver exposes it
     (amdgpu), else the largest prefetchable PCI BAR. The proprietary NVIDIA
     driver publishes neither, and without resizable BAR the aperture reads
     256 MiB on a 8 GiB card. It only ever orders two cards of the same class,
     and it is deterministic.

   §4's hybrid-graphics paragraph is superseded by ADR 0084 (2026-11-02).
   Multi-GPU is pulled forward ahead of v1:
   - With more than one GPU, auto mode picks a primary in this order: the
     device driving a connected internal panel, then `boot_vga`, then the
     ranking.
   - Superseded by ADR 0086: the primary renders every output and copies to
     outputs on another GPU; `misc.secondary-compositing` opts into each GPU
     compositing its own (a frame it cannot import is then copied).
   - `misc.gpu-mode` switches between `integrated`, `hybrid` and `dedicated`,
     and apps reach the dGPU through their desktop entry,
     `misc.discrete-gpu-apps` or the launcher.
   - The old refusal never fired on a real Optimus laptop: the dGPU had an
     HDMI connector, so abyss came up on it with the panel dark.

   The ordering is proven by unit tests over synthetic candidates (hybrid
   laptop, virtual device, VRAM tiebreak, PCI tiebreak, display-only card), so
   it is verified without a second GPU. `abyss --list-gpus` prints the live
   ranking without taking over the display; on this machine it reports
   `1. /dev/dri/card1 [0000:01:00.0 discrete vram=256MiB connectors=4
   render=yes boot_vga=true]`.

   The ordering was also checked against a real second DRM device: loading the
   `vkms` module produced `/dev/dri/card0`, which sorts *first* by path and so
   would beat the 4060 Ti under any enumeration-order policy. The ranking put
   it second, on two independent criteria (no render node, no PCI parent).
   `vkms` cannot be unloaded while a session is running — logind and the
   running compositor both hold the card open — so it stays resident until the
   next logout; nothing autoloads it. **First run on real multi-GPU hardware
   (2026-11-22, alayna-laptop-2: Intel Raptor Lake eDP + DP, RTX 4050 Mobile
   HDMI, nvidia-open 615.78 and 620.73):** the ranking, primary choice and
   the `CpuCopy` route work; `ImportScanout` is refused on this NVIDIA plane
   (see GPU-03 in KNOWNBUGS.md) and the `Own` route (`secondary-compositing`)
   was not measured. The run found two `CpuCopy` bugs, both fixed (GPU-01,
   GPU-02). COMP-01 §11's multi-GPU test plan is otherwise still open.
3. **COMP-06 §1 protocol list vs. the implemented modules.** *Closed.* The
   fifteen missing protocols are implemented (milestone 9a). COMP-06 §1 also
   gained a note that
   `wl_subcompositor` and `xdg_output` are not separate items — both are
   already advertised, `wl_subcompositor` by `CompositorState::new` and
   `xdg_output` by `OutputManagerState::new_with_xdg_output`
   (`state.rs:212`).
4. ~~**COMP-13 §1.2 config validation.**~~ *Closed — the spec was right and
   the code was wrong.* `Config::load` used to log and carry on, always
   returning a usable config. That was worse than either behaviour §1.2
   contemplates: because an unparseable file was skipped and the config was
   built from `Config::default()`, a typo saved mid-edit made hot-reload
   replace the live config with **built-in defaults** — the opposite of "keep
   the last good config. Never half-apply." Validation is now total: every
   refusal is recorded in `Config::errors` as a `ConfigError` carrying
   `file:line:col` and the offending token. Startup (COMP-01 §5 step 3) prints
   them and exits non-zero; `config/watch.rs::reload_now` keeps `state.config`
   untouched, logs, and emits the `config-error` IPC event the spec names.
   **User-visible behaviour change: abyss now refuses to start on an invalid
   config.**
5. ~~**KDL v2 booleans.**~~ *Resolved.* The `kdl` crate is v2, where bare
   `true` and `false` are identifiers rather than values; the spec's examples
   were written in v1 syntax and would not have parsed. The examples were
   swept to `#true` / `#false` and COMP-13 §1.2 now states the rule
   explicitly. The parser was left strict — accepting the bare identifiers
   would have meant blessing a non-KDL syntax in the one place the spec asks
   for total validation.
6. **COMP-07 §1 requires lazy XWayland start**, §5 requires
   `-noTouchPointerEmulation` and no MIT-SHM, and §6's test plan asserts
   "XWayland is not running with no X11 clients". Smithay 0.7.0 cannot express
   any of the three. The spec is right and the code is constrained; the pin
   note in `CLAUDE.md` applies (a version bump is its own PR with its own ADR).
7. **COMP-16 v0.2 splits the old milestone 13** three ways: the fail-closed
   node-level redaction arm to Phase 1 milestone 9d, policy-driven classes
   to milestone 17, and live-tree region redaction to milestone 22. Frame-
   level redaction landing early in milestone 8 was verified and remains
   accurate.

New as of the 2026-09-08 spec baseline. These are gaps the amendments
opened; none is a code regression, and none was introduced by a change to
the tree:

8. **COMP-02 §7 now mandates node-level redaction** (A-10), including the
   fail-closed rule that a stale or absent semantic tree redacts the *whole*
   surface. `render/capture.rs` implements surface-level redaction only.
   Previously this was a milestone 13 item; it is now a requirement of a
   Phase 1 document, which makes the gap visible against COMP-02 rather than
   only against COMP-16. COMP-16 v0.2 sequences it as milestone 9d. *(2026-09-23: closed — 9d's node-level path has
   landed in `render/capture.rs`; only the tree source is owed, stub 17.)*
9. **COMP-05 §1 `Toplevel` gains two fields** (A-12):
   `irreversible_capable: bool` and `class_source: u8`. *(Closed: both are
   produced by `shell/rules.rs` and reported by `get_windows`, milestone 9e.)*
10. **COMP-15 §2's twelve blocking suites do not exist.** Twelve, not ten:
    redaction, seat isolation, trusted UI, enforcement, scope leakage, audit
    completeness, X11 posture, classification races, irreversible matching,
    provenance, secrets, egress — the count in the gate table below was
    always right and this entry was wrong. The five added by A-15 joined
    seven, not five. CI now exists (ADR 0035), so these are *unimplemented*
    rather than *unenforceable* — but the harness cannot run any of the ones
    asserting on pixels or a live socket until milestone 9c lands a headless
    backend. Each is now attached to a COMP-16 v0.2 milestone.
11. **COMP-14 gained five budgets** (A-14) covering `classify()`, the
    irreversible matcher, provenance resolution, and egress proxy latency.
    They join the existing §2 targets in never having been measured, but
    the harness now exists: milestone 9f landed `bench/` with all fourteen
    §2.1/§2.1b budgets encoded as data (ADR 0043). What is missing is
    subjects — `classify()`, the irreversible matcher, provenance and the
    egress proxy are all Phase 2 code — so milestone 4's exit gate stays
    unclosable as written, as it has been since v0.1.
12. **`cataclysm` does not exist** (ADR 0034); `cataclysm-pub` does (M21). Neither
    appears in the workspace, and the foot fork's vendoring and build
    integration are undecided (F-07 §1 VERIFY). Blocks P-04 entirely.
13. **F-03 is marked DONE in the planning index and has no body.** It is the
    document that would have settled the `abyss`/`helios` name fork, which
    was instead resolved by normalization during Appendix A application.
    Until F-03 exists, that resolution rests on an editorial judgment
    recorded only in Appendix A's application record — and the S-07 §5
    `stamper` enum, a protocol-visible string literal, depends on it.

---

## Apotheosis — T-00 §7

The first-party terminal (`apotheosis/`, spec volume
`docs/ECLIPSEOS_SPECS_APOTHEOSIS.md`, ADRs 0109–0125). The milestone *contract*
is T-00 §7; this table is the progress record. Process material (brief,
workflows, research, hand-off) is in `docs/internal/apotheosis/`.

| # | Milestone | State | Evidence |
|---|---|---|---|
| M0 | Research, spec volume, ADRs, spec-trail accepts `T` | **done (spec unfrozen until the owner merges the T-00 PR)** | `docs/internal/apotheosis/research/FEATURE-MATRIX.md` (946 rows from 13 dossiers and 9 topic studies); T-00..T-25 Draft v0.1; W2 review findings in `docs/internal/apotheosis/SPEC-REVIEW.md` |
| M1 | Workspace scaffold, gate, deny, lang-rule, xtask | **done** | `b21763e3`; `apotheosis/ci/lang-rule.sh` |
| X1 | `ec-config-schema` extraction | **done** | `00211bb1`, `9c5b924a`; `abyss/crates/ec-config-schema` |
| M2–M6 | `apoth-vt`, `-unicode`/`-grid`, `-config`/`-action`, `-pty`, `-font` | **done** | `83ce37be`, `0483f316`; goldens, registry and pty tests. 72 of 170 actions have no dispatch handler (below) |
| M7 | `apoth-input`, kbvm default | partial | `83ce37be`. Not built: the xkbcommon oracle feature; the differential CI job is not verified |
| M8–M11 | `apoth-wl` v1, `apoth-term` v1 + testkit, `apoth-render` v1, first light | **done** | `0483f316`, `8cb2c12b`, `98da0bc7`, `6668866e`; `tests/first_light.rs` |
| M12 | Grid v2: reflow, pins, selection, history | partial | `98da0bc7`. Not built: lazy history reflow, cold-page compression |
| M13 | Term v2: all R1 modes, terminfo, fixtures | unknown | no M13-tagged commit; 1,037 fixture files vs the spec's 1,500 target |
| M14–M16 | `apoth-ui` + glass, hot reload + importer, selection/clipboard/IME/DnD | **done** | `8c012129`, `871e3a16`, `9b826c41`; `tests/input_m16.rs` |
| M17 | Perf harness, baselines, first budgets | partial | `8c012129`. Peer baselines and the absolute budget column are not evidenced; PGO is an open owner decision |
| M18 | Daily-drivable alpha (vttest, one-week dogfood) | unknown | an owner gate; nothing in the tree records it. Blocks M31 |
| X2 | Style tokens into a pure crate | **done** | `0314276e`; `abyss/crates/ec-style-tokens` |
| M19–M21 | Theme + glass on Abyss, semantic publishing + `ec-term-pub`, dispatcher/binds/palette | **done** | `c7beda07`, `393a5fd7`; `tests/theme_m19.rs` |
| M22 | Mux v1: tabs, splits, stacks, presets, layouts | partial | `393a5fd7`; `tests/mux_m22.rs`. Not built: what the W6 audit lists under `mux` (below) |
| M23 | Search, copy mode, hints, hyperlinks, capture | **done** | `85d4c7a6`. Shell-integration marks not verified |
| M24 | Security pass, consent bar, paste guard | partial | `85d4c7a6`; `src/security.rs`. Not built: the socket consent path (T-11 §1; the bar itself serves links, rules and remote), so a socket request that needs consent is denied; fuzz coverage of every component is not verified |
| M25 | Graphics 1: kitty static + sixel | **done** | `4d18f90d`; `tests/graphics_m25.rs` |
| M26 | Settings GUI: scalar pages | **done** | `dccb4e6e` |
| M27 | Settings GUI: collection editors | partial | `37e960ef`. Binds, profiles and rules editors only; layouts and grants editors are not evidenced |
| M28 | Profiles, rules, templates, variables, notifications | partial | `048f5b4e`; `tests/rules_m28.rs`. Not built: notifications (`apoth notify`) |
| M29 | Control socket, CLI, second-launch hand-off | partial | `ed2309d4`; `tests/ctl_m29.rs`. `apoth doctor` and `apoth notify` added; not built: `fonts`, `completions`. Hand-off from the compositor works only with the T-12 §4 `launch` grant (below) |
| M30 | Accessibility tree, text model, Orca checklist | partial | `1e5b86a5`; `apoth-a11y/tests`. The Orca checklist is an owner step |
| M31 | Default terminal switch | partial | Switch in #546 (ADR 0143). Not met: W6 audit not clean (below), Orca checklist owed |
| M32 | Graphics 2: animation, placements, icat, iTerm2 | **done** | `9fbfa989`; `tests/graphics_m32.rs` |
| M33 | Floating panes, undo close, session save, quick terminal, R2 glass | partial | `19416557`; `tests/open_m33.rs`. Not evidenced: undo close, session save, quick terminal (`tab.reopen-closed`, `session.*`, `window.toggle-quick-terminal` are unhandled) |
| M34 | Media tier B: helper, AV1, audio, `apoth play` | **done** | `433b9f6b`, `942c8b0f`; `tests/media_m34.rs` |
| M35 | Mux daemon: server mode, snapshot, attach/detach | **done** | `11060455`; `tests/daemon_m35.rs`. Daemon as default is an open owner decision |
| M36 | Media tier C: VA-API | not started | only the `media.hwdec` enum value exists |
| M37 | Remote domains: `apoth ssh`, askpass, SshDomain | **done** | `dc8f3ddc`, `2c121625`; `tests/remote_m37.rs` |
| M38 | Presentation refinements | **done** | `39a4956d`, `950d85f2`; `tests/present_m38.rs`. Partial damage and present timing were deliberately closed as not built; PGO decision open |
| M39 | R2 remainder: OSC 66, BiDi, OSC 5522, fragments, output-match | not started | no OSC 66 or 5522 code |
| X3–X4 | Abyss system-bell, toplevel-icon, shortcuts-inhibit, fifo, commit-timing | **done** | `5c25f981`; `ec-abyss/src/protocols/standard/` |
| X5 | `ec-theme` `terminal_scheme` | **done** | `abyss/crates/ec-theme/src/terminal.rs` |
| X6 | Remote shell add-on (ADR 0133, 0134): phone terminal over Tailscale | **partial** | Lease in the session server (`apotheosis/.../server/lease.rs`, `tests/remote_lease.rs`), gateway (`apoth-gateway`, `tests/e2e.rs`), wasm terminal (`apoth-web`, differential test), page, abyss hook `remote-shell`, `remote_shell_state` and the glass indicator, package `eclipseos-remote-shell`. Not done: audit-chain records (journal only), a tried-on-a-real-phone pass, PNG icons for Android install, image rendering in the page |

"Done" here means the commit and crate evidence is in the tree, as of 2026-11-18; it is not an owner
review. Known gaps across milestones:

- **Actions.** 32 of 170 registry actions have no handler in `run_action` (8 are R2 media and
  quick-terminal actions; the 24 R1 ones include bookmark, mark, workspace and `tab.detach`).
- **Hand-off grant.** A `launch` from the same executable as the running instance, not
  remote and not an interpreter, is granted `spawn` (T-12 §4). Everything else that needs
  consent is denied until the socket consent path (M24) exists.

Apotheosis is the default terminal from #546; `foot` is an optional dependency.

### W6 parity audit (T-24 §5), 2026-12-31

Run against the running terminal on the tree of #543: 386 R1 `must` rows, 200 not proven.
The audit is **not clean**, so M31 is not met. Fix PRs since then have unit and headless tests
but the audit had not yet been re-run, so "fixed" below means claimed in that PR; see the re-audit.

| PR | Rows fixed | Rows fixed in part |
|---|---|---|
| #550 | VTCORE-07, SHELLINTEGRATION-10, SCROLLBACKSEARCH-22 | — |
| #554 | UNICODE-03, UNICODE-04, VTCORE-36 | — |
| #562 | INPUT-01, INPUT-04, INPUT-05, INPUT-06, INPUT-08, INPUT-12, INPUT-24, INPUT-27, INPUT-34, INPUT-35, INPUT-37, INPUT-66, INPUT-72 | INPUT-28 |
| #563 | RENDERING-02, RENDERING-05, RENDERING-26, RENDERING-32, RENDERING-57, VTCORE-17, GRAPHICS-27, FONTS-03 | FONTS-04 |
| #564 | CONFIG-21, CONFIG-33 | SHELLINTEGRATION-07, NAVIGATION-14, AUTOMATION-19, AUTOMATION-20 |
| #565 | CONFIG-02, CONFIG-11, CONFIG-30, CONFIG-41, SCROLLBACKSEARCH-03, SHELLINTEGRATION-01, SHELLINTEGRATION-16, UI-07 | MUX-17 |
| #566 | SECURITY-04, SECURITY-25, SECURITY-26, SECURITY-31, REMOTE-25, INTEGRATION-43, INTEGRATION-51 | — |

#### Re-audit, 2027-01-01

The 200 unproven rows were audited again on the #546 tree (201 R1 rows checked): 62 proven,
139 open. UNICODE-04 and INPUT-24 were fixed afterwards in #567, with unit tests and no
re-audit, which leaves **137 open** (125 partial, 12 missing). The other rows of the first
audit were not run again. The table above was a count from PR descriptions and overstated
the fixes; this one replaces it.

Open although counted as fixed above (18): INPUT-01, INPUT-27, INPUT-34, INPUT-35, RENDERING-05, RENDERING-26, RENDERING-32, GRAPHICS-27, SHELLINTEGRATION-01, SHELLINTEGRATION-10, SHELLINTEGRATION-16, CONFIG-02, CONFIG-21, CONFIG-30, CONFIG-33, UI-07, SECURITY-04, SECURITY-25.

Worst of these: CONFIG-30 and SECURITY-04 fail open. A `security` block using the T-18 §3
spellings (`colour`, `notification`, `user-var`, `hyperlink`) is ignored, and `input-modes
"deny"` has no effect.

Missing outright: VTCORE-42, INPUT-77, INPUT-78, FONTS-10, RENDERING-22, MUX-12, SHELLINTEGRATION-20, NAVIGATION-07, NAVIGATION-18, SECURITY-23, ACCESSIBILITY-35, PACKAGING-33.

| Category | Open rows |
|---|---|
| vt-core | VTCORE-42 |
| input | INPUT-01, INPUT-07, INPUT-09, INPUT-26, INPUT-27, INPUT-34, INPUT-35, INPUT-61, INPUT-64, INPUT-69, INPUT-77, INPUT-78 |
| fonts | FONTS-01, FONTS-04, FONTS-05, FONTS-06, FONTS-10, FONTS-11, FONTS-16, FONTS-20 |
| rendering | RENDERING-05, RENDERING-07, RENDERING-14, RENDERING-19, RENDERING-22, RENDERING-26, RENDERING-30, RENDERING-32 |
| performance | PERFORMANCE-01, PERFORMANCE-04, PERFORMANCE-14, PERFORMANCE-21, PERFORMANCE-26, PERFORMANCE-29, PERFORMANCE-30, PERFORMANCE-35, PERFORMANCE-76, PERFORMANCE-86 |
| graphics | GRAPHICS-08, GRAPHICS-14, GRAPHICS-16, GRAPHICS-27 |
| mux | MUX-02, MUX-04, MUX-11, MUX-12, MUX-13, MUX-14, MUX-15, MUX-17, MUX-22, MUX-28 |
| scrollback-search | SCROLLBACKSEARCH-11, SCROLLBACKSEARCH-12, SCROLLBACKSEARCH-17, SCROLLBACKSEARCH-19, SCROLLBACKSEARCH-23, SCROLLBACKSEARCH-31 |
| shell-integration | SHELLINTEGRATION-01, SHELLINTEGRATION-02, SHELLINTEGRATION-03, SHELLINTEGRATION-07, SHELLINTEGRATION-08, SHELLINTEGRATION-10, SHELLINTEGRATION-16, SHELLINTEGRATION-20 |
| navigation | NAVIGATION-01, NAVIGATION-02, NAVIGATION-05, NAVIGATION-06, NAVIGATION-07, NAVIGATION-08, NAVIGATION-12, NAVIGATION-14, NAVIGATION-15, NAVIGATION-17, NAVIGATION-18, NAVIGATION-19, NAVIGATION-28, NAVIGATION-29 |
| config | CONFIG-01, CONFIG-02, CONFIG-09, CONFIG-16, CONFIG-21, CONFIG-24, CONFIG-25, CONFIG-28, CONFIG-30, CONFIG-32, CONFIG-33 |
| automation | AUTOMATION-07, AUTOMATION-09, AUTOMATION-13, AUTOMATION-14, AUTOMATION-16, AUTOMATION-19, AUTOMATION-20, AUTOMATION-21, AUTOMATION-31, AUTOMATION-36 |
| ui | UI-01, UI-05, UI-06, UI-07, UI-08, UI-12, UI-18, UI-27, UI-46, UI-48 |
| integration | INTEGRATION-01, INTEGRATION-07, INTEGRATION-10, INTEGRATION-13, INTEGRATION-15, INTEGRATION-26, INTEGRATION-33, INTEGRATION-44 |
| security | SECURITY-01, SECURITY-03, SECURITY-04, SECURITY-23, SECURITY-25 |
| accessibility | ACCESSIBILITY-01, ACCESSIBILITY-04, ACCESSIBILITY-09, ACCESSIBILITY-16, ACCESSIBILITY-17, ACCESSIBILITY-35 |
| remote | REMOTE-01, REMOTE-02, REMOTE-03, REMOTE-06 |
| packaging | PACKAGING-33, PACKAGING-36 |

Owner decisions the audit raised, all settled: `keybind` `catch_all` precedence (CONFIG-05),
the `copy-on-select` type (INPUT-39) and OSC 9;9 cwd (SHELLINTEGRATION-13) follow the picks in
`docs/internal/apotheosis/PARITY-NOTES.md`; a profile the user picks may loosen a local
security class, as the spec says (#566).

## Distribution — Tier 6

`docs/design/D-01-base-system.md` is written (2026-09-18) — the first Tier 6
document and the first thing in `docs/design/` that is not the pane mockup. It
covers all six agenda items from `docs/internal/OS_WORK.md`: base package set, kernel,
init and systemd layout, filesystem layout, user and group model, shipped
defaults.

It is **written out of phase on purpose.** F-01 §8 makes phases sequential and
distribution is Phase 6; the justification is in the document's own preamble —
three of its decisions (where `policy.kdl` lives, the unit layout around
`abyss-session.target`, the seat model) are ones abyss code accretes assumptions
about every week they stay unmade. Every personal-scale answer in it is flagged
as such, so the general-audience version is a diff and not a rewrite.

Three answers worth having outside the document:

- **The seat model is "nothing special."** A user needs a logind session on a
  seat and nothing else. `video`/`input` group membership is not what makes
  rootless KMS work — logind's ACL on the DRM node is. There is no `seat` group
  on Arch; `OS_WORK.md`'s reference to one was a guess, and D-01 §5 retires it.
  The 2026-09-10 root + `LIBSEAT_BACKEND=seatd` boot was an artifact of `openvt`
  creating no logind session. The installer therefore does no group management.
- **`/etc/eclipse` is owned by the image**, `~/.config/eclipse` and
  `~/.local/state/eclipse` by the machine. The Eclipse packages deliberately do
  not list the `/etc/eclipse` files in `backup=()`, so the later atomic scheme
  is a no-op migration rather than a `.pacnew` cleanup.
- **`policyd` is a user service**, not a system one — per-user state and a
  per-user issuer key. `Restart=on-failure`, no `StartLimitBurst` escape (a
  fail-closed TCB daemon crash-looping must make the session unusable, not
  degraded), and no socket activation (COMP-11 `check()` is a hot path).

**D-01 §2 was amended the same day** when the ISO target changed. The first
image is not built for `mainframe` (RTX 4060 Ti, `nvidia-open-dkms`) but for a
**Framework 13 AMD Ryzen laptop**: `amdgpu` in-kernel, `amd-ucode`,
`linux-firmware-amdgpu`, no DKMS, stock `mkinitcpio` with the `kms` hook kept,
and no `nvidia-drm.modeset` bootloader parameter — which deletes the
`backend/drm.rs:141` sharp edge from the ISO's critical path entirely. §2 now
carries both machines in a table and says plainly which one D-03 builds for.
F-04 still names NVIDIA as reference hardware; that is now a two-machine split
rather than a single answer, and NVIDIA is the path that needs revalidating
against an image rather than the one the image is made for.

**The first distribution packages actually build.** Landed with PR #19
(`ce2e86f`) and fixed into working order by PR #20 (`2e7824a`): one `makepkg`
run over one source build produces `eclipseos-abyss`, `eclipseos-desktop`,
`eclipseos-policyd` and `eclipseos-meta`, and `namcap` reports no errors against
them. That is F-07 §7 — the packaging the document has described since D-01 now
exists as artefacts rather than as a plan. What it is *not* is evidence that
anything installs or runs from those packages: nobody has installed them onto a
machine and booted the result. A clean build and a clean `namcap` are the floor,
not the gate.

| ID | State |
|---|---|
| D-01 | **written** 2026-09-18; §2 amended same day for the AMD ISO target; its packaging builds clean (see above) |
| D-02 | **written** 2026-09-18 — a signed pacman repo at personal scale; built and consumed for real (see below) |
| D-03 | **written** 2026-09-18 — archiso profile + a hand-written installer; an ISO has been built from it |
| D-04 | **unblocked by D-02**; no D-04 document; the update-rollback mechanism is built (ADR 0101, `packaging/test/update-rollback.sh`) |
| D-05 | **written** 2026-09-23 (`docs/design/D-05-userland.md`); its "no terminal, no portal" caveat is stale: the terminal (`apotheosis/`, shipped as `eclipseos-apotheosis`) and portal (`portal/`, `eclipseos-portal`) now exist in their own workspaces |
| D-06 | blocked on F-04 |
| D-07 | **written** 2026-09-24 (`docs/design/D-07-first-run.md`); the `installer/` workspace (`ec-setup`, `ec-setup-helper`, `ec-setup-plan`, `ec-welcome`) implements it |
| D-08 | the planning index's telemetry document is blocked on F-02; `docs/design/D-08-portal.md` (2026-11-02) reuses the number for the desktop portal, P1 partly built in `portal/` (`ecl-desktop-portal`, `ecl-portal-{core,ctl,proto,screencast,store,ui}`) |

D-03 inherits D-01 §1 as `packages.x86_64`, §2 as `mkinitcpio.conf` plus the
bootloader entry, §3 as the airootfs greetd overlay, §4 as the `/etc/eclipse`
overlay, and §5 as "create a normal user and do nothing else." With no agent
stack, it measures the honest half of the §7 gate: ISO to a working abyss
session in under 30 minutes.

---

## Open merges

**Nothing from this list is open any more.** PR #32 (`bar-live-updates`, "Taskbar live updates,
touch/tablet/gesture input, maximize policy") merged as `eea9fa75`: `31785c3` (touchpad
swipe gestures, touch and tablet input), `a006d2e` and `20d8e3a` (only
floating windows honour `xdg_toplevel.set_maximized`; a maximize from an
unmapped tiled window is ignored; since removed by C-20 and scoped to
`mode "de"` by C-24), `429040a` (hyperion wakes on compositor
events and follows `title` changes). `aa8a4f7`
(keep a tiled window tiled on a client maximize request) never reached `main`; it survives only as `backup/aa8a4f7`.

Merged since the paragraphs below: **#23**–**#25** (2026-09-19: STATUS for
D-02/D-03, a DRM re-entrant flush fix, repo tag fetch), **#27** (2026-09-21:
install-session under sudo, DRM commit and damage-clip fixes, the BLUR-02
write-up), **#28** (2026-09-22: the hyperion split, status actions, the SNI
tray, the secret prompt, blur windowrules), **#29**, **#30** and **#31**
(2026-09-23: rounded glass/borders/blur radius sync, the shadow cache,
Oracle-Eyes multiple-choice picks and the annotation pick marker). **#26**
(Limine on the installed system) was closed unmerged.

History: PR #6 (`fix(abyss): keep the scanout mode and the output mode in sync`,
`comp16-output-identity-modeset` -> `main`) merged on 2026-09-11 with every
check SUCCESS: gate build/fmt/clippy/test, cargo-deny, wlcs (headless), TCB
touch check, spec-citation, owner-only authorship. That was the first CI run
of the `conformance` job, and it is the evidence for the wlcs row below.

`comp03-overscan-compensation` followed it onto `main` and no longer exists as
a branch; the COMP-03 §2 overscan work is landed and working on hardware.

Four more have landed since. **PR #19** merged as `ce2e86f` — the `policyd`
store, the COMP-05/COMP-18 work, and the first distribution packaging per D-01.
**PR #20** merged as `2e7824a`, a follow-up that fixes the PKGBUILD so it
actually builds. **PR #21** merged as `1f12c03` — the signed pacman repo (D-02)
and the archiso profile and installer (D-03), landed as one batch. **PR #22**
merged as `ee4de8d`, the fallout from the first real `mkarchiso` runs.

`v0.1.0` is tagged on `main` and pushed, and has been force-moved twice as the
packaging fixes landed — it now points at `ee4de8d`. It marks a point in the
history, not a claim about readiness; nothing in the Phase 1 exit gate moved
because of it.

**An ISO exists.** `mkarchiso` produced a 1.7G image from the D-03 profile,
carrying the four signed EclipseOS packages, the packaging key, and an
installer that prechecks connectivity before it touches a disk. What PR #22
fixed is what that first build taught: `TrustAll` does not import a key, so
the key has to be added on the build host, on the live medium and in the
installed chroot; a laptop with no ethernet port needs `iwd` on the medium;
the greeter config had to move to `/etc/eclipse/greetd` with a systemd drop-in
because `/etc/greetd/config.toml` is owned by the `greetd` package. The image
has **not** been booted on hardware yet — that is the next step, and until it
happens "an ISO builds" is all this paragraph claims.

---

## Test and gate status

CI runs on every push (`.github/workflows/gate.yml`, cloud runner, no GPU —
ADR 0035). The `gate` job is a required status check.

**Live and blocking:** `cargo fmt --all --check`; `cargo clippy --workspace
--all-targets --all-features -- -D warnings`; `cargo build --workspace
--all-targets`; `cargo test --workspace` (about 5,800 `#[test]` functions across the workspaces: abyss ~2,200, apotheosis ~1,800, shell ~1,360); `cargo deny check
advisories bans licenses sources`; spec-citation check (F-07 §5).

**Live and advisory:** TCB-touch warning (F-07 §4).

**Live and blocking on PRs:** the `gui-coverage` ratchet (`gate.yml:355`,
landed `deaf5184`) — `shell/ci/gui-coverage-exceptions.txt` may not grow and may not
gain an entry even at an unchanged length, so a swap cannot smuggle one in.

The other half of F-01 §4's coverage claim — every `schema::TABLE` path that is
not a collection and not on the exception list has a rendered control — is
asserted by `shell/crates/ec-settings/tests/coverage.rs`, a test over the
settings app's own control registry rather than a workflow step (a CI step
cannot see the registry without linking the crate, and `cargo test
--workspace` already runs).

**Specified and absent.** Every one of these has a CI slot waiting and no
suite to put in it:

| Gate | Required by | Blocked on |
|---|---|---|
| `wlcs` headless conformance | COMP-15 §1 | harness and the blocking `conformance` job exist; the suite ran green off-CI (775 passed / 308 skipped / 0 failed at `ulimit -n 1024`, against 65 skip entries then, 45 in `abyss/ci/wlcs-skip.txt` now; of the skips only foreign-toplevel's 30 are a real gap, the rest being dead protocols and wlcs self-tests); the first CI run of the job reported SUCCESS on PR #6 (merged 2026-09-11) and the job has stayed green in CI since, so this gate is met — it is the one row in this table that is no longer waiting on anything |
| `cargo-fuzz` smoke | COMP-15 §3 | `apotheosis/fuzz` exists; no abyss harness |
| Redaction suite | COMP-15 §2 | partial: `protocols/semantic/tests.rs` has the live-tree arm; `ec-abyss-render/src/redact.rs` has unit tests |
| Seat isolation, audit completeness | COMP-15 §2 | partial: `protocols/agent/seat_tests.rs` (seat isolation over the wire), `ec-audit/tests/trace.rs` (audit chain) |
| Trusted UI, enforcement, X11 posture | COMP-15 §2 | no dedicated suites (unit tests in `trusted_ui/`, `policy/enforce.rs`) |
| Scope leakage | COMP-15 §2 | exists: `protocols/agent/leakage.rs` (listing, `get_toplevel`, `hit_test`, events, `filter`); the `wait_for` and captures arms are `#[ignore]`d until the protocol has them |
| S-05 race harness, S-06 matcher corpus, S-07 algebra, S-09 leak matrix | COMP-15 §2 (A-15) | not verified as existing |
| S-08 broker (secrets) | COMP-15 §2 (A-15) | exists: `ec-brokerd/tests/secrets_suite.rs` |
| Benchmark regression gate | COMP-14 §5 | the 9f harness exists (`abyss/bench/`); its §4.1 subjects and the §5 baseline machinery do not |
| Golden decision suite | F-07 §3 | exists: `ec-policyd/tests/golden.rs` |
| Red team (S-10) | F-07 §3 | S-01..S-07 implemented |
| Client compat matrix | F-07 §3 | self-hosted runner |

Most of these tests are unit-level; several COMP-15 §2 suites are still absent
(table above). **The presence of CI must not be read as coverage.**

**Installer hardware (D-07, D-03 §2):** the helper detects AMD, Intel and NVIDIA
(microcode, Vulkan/VA drivers, nouveau/NVK). Only AMD has been exercised. Intel
and NVIDIA are **untested** until the second machine is run. No part of the
installer has been run against a real disk or a VM yet; the helper's 122 tests
use a fake runner.

## Console wave, B3 (docs/internal/console-plan.md)

| Item | State | Notes |
|---|---|---|
| Human socket: `show_decisions`, `decisions_pending` event, `agent_install {path}` | **built, wired to trusted UI** | A-08 §7. `ipc/hooks.rs` forwards its three seams (open queue, parked count, install_begin) to `trusted_ui::queue::{open,pending}` and `trusted_ui::install::begin` (its doc comments still say "stub"); `ipc/events.rs::decisions_pending_changed` is called by the trusted-UI queue. `show_decisions` is rate-limited to 1/s (error code -32002 `rate_limited`). `agent_install` requires an absolute, existing, canonicalised directory and hands it to the trusted install review. Gate rows: `show_decisions` Command, `agent_install` Privileged |
| `ec-ipc` / `ec-ctl` | **done** | `Client::show_decisions`, `Client::agent_install`, `EventKind::DecisionsPending`, `ec-ctl agent install DIR` |
| `ec-ref-agent` (`abyss/crates/ec-ref-agent`) | **done** | Mechanical MCP client (C6): acknowledges the statement, echoes human messages, asks back on `?`, exits 0 on `closed`. Package at `packaging/agents/ec-ref-agent/`, shipped in `eclipseos-agents` to `/usr/share/eclipse/agents/ec-ref-agent/0.1.0/` |
| `ec-console-client` (`shell/crates/ec-console-client`) | **done, protected-surface half untested against a compositor** | `console` (every A-08 §7 method, C5 events) is tested over a socketpair. `protected` attaches to a foreign `wl_display`/`wl_surface` and has only pure-logic tests; its `protocols/eclipse-protected-surface-v1.xml` is a byte-identical copy of the canonical one in `ec-protocols` |

## Readiness sweep, 2026-12-10

A grep sweep at `v0.4.3` checked the open `KNOWNBUGS.md` items against the tree.
The checklist is `docs/internal/READINESS.md`.

- **Installer:** the line "no part of the installer has been run against a real disk or a VM"
  no longer holds: the VM run below walked a full install. The btrfs postinstall path is still untested.
- **Owner decisions:** SEC-05 (human paste stays unmediated; the agent clipboard check waits for
  the agent clipboard path) and ZOOM-04 (closed, no recorded compositor crash in months).
- **Still open:** SEC-06 (the `defaults` keys), third-party bar and Proton mouse-look never run
  against real clients, GLASS-02/06/07/08/09, ZOOM-01/05.
- **Unclear, no hardware record:** GPU-03/04/05, ZOOM-02.

### VM install run, 2026-12-10

`packaging/iso/test/scenario.py` walked the 2026.11.23 ISO (v0.4.2) end to end in QEMU, Standard
profile, ext4, 20 GiB virtio disk, 2428 s: boot with zero keystrokes, all 13 wizard steps, install
(`install_finished`, progress `done`), the Restart button, reboot to disk, greeter login on seat0, 7/7
user units and 2/2 system units active, 3/3 enabled, `ec-ctl config validate`, limine entries for
linux and linux-lts, openssh present. 37 of 41 checks passed. This is a VM, not hardware; btrfs and a
second disk bus were not run.

The four failures: `erase_granted` and `target_hostname` were harness drift (the erase prompt was removed
by `f1ba1a06`; the default hostname is now `<user>-<model>`, `595f05eb`) and are fixed in the harness.
`packages_installed` failed on INST-02 (cause found, see KNOWNBUGS). `journal_ec_errors` is real and open:
`ec-abyss: Failed to restore previous state. Error: Invalid argument (os error 22)` from smithay's DRM
atomic backend at the greeter-to-session handoff on virtio-gpu; related to GPU-05, not investigated.

The harness itself had drifted from the installer and was repaired: the progress-bar row (y 40 to 48),
Welcome (input is ignored for the first minute, now pressed until the language step shows), the disk step
(nothing preselected, now selected and verified), and the removed erase prompt.

## Landed since the 2026-10 rows

Not yet given their own rows above; each is specified in its ADR.

- **Greeter and login layout** (ADR 0126): `ec-greeter`, `ec-greeter-ui`, `ec-glance`, `ec-layout`, `abyss --kiosk`, the greetd backend, the drag-to-arrange layout editor in `ec-settings`; the lock screen draws the same tile layout.
- **Night light** (ADR 0142, proposed): `ec-nightlight` user unit, a `zwlr_gamma_control_v1` client; `night-light.*` config keys (warmth `temperature` and brightness `dim` as independent controls under one switch, a fixed local-time schedule, no location), `ec-ctl nightlight on|off`. Unit-tested (ramp, schedule, fade, config); a no-op on nested sessions. DRM tint on real hardware and the Settings page are owed.
- **Shell crates** with no row: `ec-desktop`, `ec-wallpaper`, `ec-cheatsheet`, `ec-glass-host`, `ec-steam-glass`.
- **Agent inference path** (ADR 0076): `ec-inferenced`, `ec-inference-wire`, `ec-claude-agent`.
- **ADRs 0100–0108**: portal file chooser, update rollback, panic containment, one workspace one lockfile, shell process consolidation, render thread and frame baselines, redacted screen sharing, config schema single source, compositor owns the lid.
- **Apotheosis**: font zoom, window and tab actions, software H.264/MP4 playback, askpass prompts through `ec-secret-prompt`, stacked glass sheets, launch grant from its own binary.
- **Abyss**: `xdg_toplevel.set_minimized`, animation present-rate cap, stacked glass panes on subsurfaces, DRM output global leak fix.
- **Portal**: OBS buffer flags, first frame kept until streaming, mixed `SelectSources`.
- **Packaging**: Apotheosis shipped; `eclipseos-center` dropped.
