**English** | [Español](README.es.md)

# Decision log (F-08)

One decision per file, `NNNN-slug.md`, format in `TEMPLATE.md`. **Never edited
after acceptance except to change status** — superseding a decision means
writing a new ADR that says so.

| # | Decision | Status |
|---|---|---|
| 0001 | Rust as implementation language | accepted (not yet written up) |
| 0002 | [Custom compositor on Smithay, pinned `=0.7.0`](0002-smithay-not-a-fork.md) | accepted |
| 0003 | Custom Wayland protocol for agent control, not libei/portal | accepted (not yet written up) |
| 0004 | MCP-compatible agent surface from day one | accepted (not yet written up) |
| 0005 | [AGPLv3 + Apache-2.0 SDKs, CLA, commercial dual licence](0005-agpl-plus-commercial.md) | accepted |
| 0006 | No ISO-first; compositor first | accepted (not yet written up) |
| 0007 | [Agent seats default, compat lock fallback](0007-agent-seats-default.md) | accepted |
| 0008 | [Policy in-process from a compiled table; defer is tighten-only](0008-policy-in-process-table.md) | accepted |
| 0009 | [Trusted UI compositor-drawn, never layer-shell](0009-trusted-ui-compositor-drawn.md) | accepted |
| 0010 | WM mode only, no DE in v1 | superseded by 0038 |
| 0011 | Hyprland-style human UX; agent workspaces untiled | accepted (not yet written up) |
| 0012 | Default sensitivity private; app-declared class raise-only | accepted (not yet written up) |
| 0013 | Human keystrokes never logged by content | accepted (not yet written up) |
| 0014 | Cross-agent collaboration via channels with non-forgeable provenance | accepted (not yet written up) |
| 0015 | `registryd` outside TCB; never receives secret surfaces | accepted (not yet written up) |
| 0016 | [Configuration format is KDL](0016-kdl-config.md) | accepted |
| 0017 | [NVIDIA-first GPU baseline; explicit sync mandatory](0017-nvidia-first-gpu-baseline.md) | accepted |
| 0018 | [Single-threaded core owning `AbyssState`](0018-single-threaded-core.md) | accepted |
| 0019 | [Focus-follows-mouse default](0019-focus-follows-mouse-default.md) | accepted |
| 0020 | [Interim quit binding `Super+Shift+Q`](0020-quit-binding-super-shift-q.md) | accepted |
| 0021 | [Per-workspace arena binary tree for tiling](0021-layout-tree.md) | accepted |
| 0022 | [`wlr_data_control` behind a process-name allowlist](0022-data-control-allowlist.md) | accepted |
| 0023 | [Output identity by EDID, layouts persisted per output-set](0023-output-identity-and-persistence.md) | accepted |
| 0024 | [A locker crash leaves the session locked behind a compositor fallback](0024-session-lock-fallback.md) | accepted |
| 0025 | [Direct scanout is off for any frame containing a sensitive surface](0025-direct-scanout-and-redaction.md) | accepted |
| 0026 | [XWayland is one untrusted trust domain, its clipboard a focus-scoped grant](0026-xwayland-trust-domain.md) | accepted |
| 0027 | [Screen capture is denied unless the client is on a process-name allowlist](0027-screencopy-fail-closed.md) | accepted |
| 0028 | [The control socket is owner-only, and window titles cross it](0028-control-socket-authority.md) | accepted |
| 0029 | [`xdg-desktop-portal-wlr` is allowlisted by the user, never by default](0029-portal-capture-allowlist.md) | accepted |
| 0030 | [Two capture protocols coexist, behind one shared gate](0030-ext-image-copy-capture.md) | accepted |
| 0031 | [Resizing a window over the control socket](0031-resize-over-the-control-socket.md) | accepted |
| 0032 | [The systemd session handoff lives in the compositor, behind `--session`](0032-session-handoff-in-compositor.md) | accepted |
| 0033 | [An explicit render-device that does not resolve refuses to start](0033-render-device-override-refuses-on-miss.md) | accepted |
| 0034 | [Terminal emulator: keep the foot fork, extract the publisher as `cataclysm-pub`](0034-terminal-foot-fork-publisher-crate.md) | superseded by 0109 |
| 0035 | [Day-one CI: cloud-only gate, `cargo-deny` interim, mechanized review rules](0035-ci-harness-day-one.md) | accepted |
| 0036 | [Config writes byte-splice the file; the KDL document model does not](0036-config-writes-byte-splice.md) | accepted |
| 0037 | [The security surface moves to its own file, `policy.kdl`](0037-abyss-kdl-policy-kdl-split.md) | accepted |
| 0038 | [The DE userland is native Rust, not Quickshell](0038-de-userland-is-native-rust.md) | accepted |
| 0039 | [Supply-chain exceptions for the iced toolkit](0039-iced-supply-chain-exceptions.md) | accepted |
| 0040 | [Annotation overlays are a compositor pass of their own, not trusted UI](0040-annotation-overlay-pass.md) | accepted |
| 0041 | [Oracle-Eyes runs out of process, on two revocable capabilities](0041-oracle-eyes-out-of-process.md) | accepted |
| 0042 | [Focused output is first-class; keyboard focus derives from it](0042-focused-output-and-pointer-focus.md) | accepted |
| 0043 | [The benchmark harness is hand-rolled, not criterion](0043-hand-rolled-bench-harness.md) | accepted |
| 0044 | [One canonical CBOR profile, hand-rolled, for grants, audit and sockets](0044-canonical-cbor-profile.md) | accepted |
| 0045 | [Grants are COSE_Sign1 over canonical CBOR, Ed25519, embedded payload](0045-grant-signing-cose-sign1.md) | accepted |
| 0046 | [The S-04 §4 audit store is the task/counter journal, built at milestone 10](0046-shared-audit-store-at-m10.md) | accepted |
| 0047 | [The `ec-policy-eval` API surface: what the two processes are allowed to share](0047-policy-eval-api-surface.md) | accepted |
| 0048 | [A task's statement is journalled as a hash, and does not survive a restart](0048-task-statement-is-hashed-not-journalled.md) | accepted |
| 0049 | [Outputs get a stable display number; move-window-to-output-workspace action](0049-output-number-and-move-to-output.md) | accepted |
| 0050 | [Oracle-Eyes may call `get_outputs`](0050-oracle-eyes-reads-get-outputs.md) | accepted |
| 0051 | [An `org.freedesktop.ScreenSaver` service bridges D-Bus idle inhibits to the compositor](0051-screensaver-service-bridges-idle-inhibit.md) | accepted |
| 0052 | [One crate and one package per swappable DE component](0052-one-crate-per-swappable-de-component.md) | accepted |
| 0053 | [The status service gains actions; secrets go through their own prompt process](0053-status-actions-and-secret-prompt.md) | accepted |
| 0054 | [Annotations gain a title and a pick marker](0054-annotation-pick-marker.md) | accepted |
| 0055 | [Oracle-Eyes publishes a status beacon for the taskbar eye](0055-oracle-eyes-status-beacon.md) | accepted |
| 0056 | [Small listed layer surfaces are omitted from capture](0056-capture-hide-layer.md) | accepted |
| 0057 | [`mousebind`: modifier + mouse-button window move/resize](0057-mousebind-alt-drag.md) | accepted |
| 0058 | [Radiant: weighted n-ary tiling with drop zones](0058-radiant-layout.md) | accepted |
| 0059 | [`gesture "drag"`: modifier + touchpad window drag](0059-touchpad-drag-gesture.md) | accepted |
| 0060 | [Setup profiles and the graphical ISO installer](0060-setup-profiles.md) | accepted |
| 0061 | [Destructive-action confirmation and its request channel](0061-trusted-destructive-confirm.md) | accepted |
| 0062 | [Hybrid interaction mode](0062-hybrid-interaction-mode.md) | accepted |
| 0063 | [`agentd` is the sole trusted emitter of agent file-activity events](0063-agent-file-activity.md) | proposed |
| 0064 | [An invalid config at startup drops the bad nodes and starts](0064-start-on-invalid-config.md) | accepted |
| 0065 | [Taskbar widgets, fluid bar motion, and the audio monitor tap](0065-taskbar-widgets.md) | accepted |
| 0066 | [Add-ons: one kind, a manifest, and hooks that stay off](0066-addons.md) | accepted |
| 0067 | [Command widgets run only once the owner approves them in Trusted UI](0067-command-approval.md) | accepted |
| 0068 | [The wallpaper is a core daemon on the Background layer](0068-wallpaper-daemon.md) | accepted |
| 0069 | [The agent stack is one add-on](0069-agent-stack-addon.md) | accepted |
| 0070 | [One umbrella repo, a workspace per product, `ec-` names](0070-umbrella-repo-and-ec-naming.md) | accepted |
| 0071 | [Annotation HUD: liquid-glass presentation, owner colours, error kind](0071-annotation-hud-presentation.md) | accepted |
| 0074 | [Taskbar pinned apps](0074-taskbar-pinned-apps.md) | accepted |
| 0072 | [Oracle Eyes' settings live in abyss.kdl; a changed model command needs approval](0072-oracle-eyes-settings-in-abyss-kdl.md) | accepted |
| 0073 | [Compositor animation system: events, presets, ghosts, transition shaders](0073-compositor-animation-system.md) | accepted |
| 0075 | [brokerd runs as a user service with a per-user store](0075-brokerd-user-service.md) | accepted |
| 0076 | [Inference router with an API backend and a Claude Code backend](0076-inference-router.md) | accepted |
| 0077 | [Per-task accounts, a captured Claude Code login, and the store prompt](0077-per-task-accounts.md) | accepted |
| 0078 | [XWayland defaults to client scaling](0078-xwayland-client-scaling-default.md) | accepted |
| 0079 | [Depth-32 smithay frame windows for ARGB X11 clients](0079-xwayland-argb-frame.md) | accepted |
| 0079 | [Glass for Firefox](0079-firefox-glass-addon.md) | accepted (three ADRs landed as 0079; numbers kept so citations stay valid) |
| 0079 | [The bar's calendar reads events from a provider on the session bus](0079-calendar-provider.md) | accepted |
| 0080 | [Keyed glass for opaque clients](0080-keyed-glass.md) | accepted |
| 0081 | [Compositor-drawn glass panes for DE cells](0081-glass-panes.md) | proposed |
| 0082 | [Oracle Eyes: multi-question screens, rolling context, model and image modes](0082-oracle-eyes-multi-question-context.md) | proposed |
| 0083 | [Annotation HUD draws Latin and Greek](0083-annotation-extended-glyphs.md) | proposed |
| 0084 | [Themes: derived palettes, dark and light as built-in presets](0084-themes.md) | accepted |
| 0084 | [hybrid GPU: each GPU composites its own outputs, with a switchable mode](0084-hybrid-gpu-per-gpu-compositing.md) | accepted (per-GPU clause superseded by 0086); 0084 is shared with Themes, numbers kept so citations stay valid |
| 0085 | [Update and power: the power widget's full upgrade](0085-update-and-power.md) | proposed |
| 0086 | [Outputs on a secondary GPU get a copy by default; native compositing is opt-in](0086-secondary-gpu-copy-default.md) | accepted |
| 0087 | [Abyss hosts the greeter](0087-abyss-hosts-the-greeter.md) | accepted |
| 0088 | [The compositor collects polkit passwords](0088-compositor-polkit-prompt.md) | accepted |
| 0089 | [The machine chooses its login screen](0089-login-screen-settings.md) | accepted |
| 0090 | [DE mode: a stacking desktop with compositor-drawn chrome](0090-de-mode-compositor-chrome.md) | accepted |
| 0091 | [Notifications have modes, a history and one widget](0091-notification-modes-and-history.md) | accepted |
| 0092 | [Adaptive glass: the tint follows the backdrop](0092-adaptive-glass.md) | accepted |
| 0093 | [The compositor takes its own screenshots](0093-built-in-screenshot.md) | accepted |
| 0094 | [Security globals admit by executable path](0094-global-admission-by-executable-path.md) (amends 0022, 0027) | proposed |
| 0095 | [ec-lock: the screen locker is a client, with PAM in it](0095-ec-lock-client-locker.md) | accepted |
| 0096 | [`ecl-desktop-portal`: an in-house, drop-in desktop portal](0096-ecl-desktop-portal.md) | proposed |
| 0097 | [Scoped capture grants and a compositor-drawn capture confirm](0097-scoped-capture-grant-and-trusted-confirm.md) | accepted (amended 2026-11-12) |
| 0098 | [The policy TCB leaves the owner's uid](0098-policy-tcb-out-of-the-owner-uid.md) | proposed |
| 0099 | [One locker holds the session, a dead one is relaunched, and idle may suspend](0099-session-lock-hardening-and-idle-suspend.md) | proposed |
| 0100 | [The portal file chooser is ec-portal driving Fog's picker](0100-portal-file-chooser.md) | proposed |
| 0101 | [A bad Abyss update falls back to the previous build](0101-update-rollback.md) | proposed |
| 0102 | [Panic containment for non-essential features](0102-panic-containment.md) | proposed |
| 0103 | [One workspace and one lockfile for the OS](0103-one-workspace-one-lockfile.md) | proposed |
| 0104 | [Shell pane memory: measure, trim, then decide](0104-shell-process-consolidation.md) | proposed |
| 0105 | [Render thread: measure first, then a numeric rule](0105-render-thread-and-frame-baselines.md) | proposed |
| 0106 | [Redacted screen sharing as a desktop feature](0106-redacted-screen-sharing.md) | proposed |
| 0107 | [A config key's presentation lives beside its schema row](0107-config-schema-single-source.md) | proposed |
| 0108 | [The compositor owns the lid; logind only suspends](0108-compositor-owns-the-lid.md) | accepted |
| 0109 | [Apotheosis: a first-party terminal supersedes the foot fork](0109-apotheosis-supersedes-foot-fork.md) | accepted |
| 0110 | [Apotheosis language rule and system-library allow-list](0110-apotheosis-language-rule.md) | accepted |
| 0111 | [Apotheosis writes its own parser and grid](0111-apotheosis-own-parser-and-grid.md) | proposed |
| 0112 | [Prior art is studied, never copied](0112-apotheosis-prior-art-procedure.md) | accepted |
| 0113 | [`ec-config-schema`: a second product uses the schema types; ec-settings edits the terminal file directly](0113-config-schema-second-source.md) | proposed |
| 0114 | [`ec-cataclysm-pub` becomes `ec-term-pub`; the C ABI is removed](0114-ec-term-pub-rename.md) | proposed |
| 0115 | [The credential signal is ECHO off and ICANON on](0115-credential-signal-echo-off-icanon-on.md) | accepted |
| 0116 | [The terminal's control socket never bypasses seat policy](0116-apotheosis-control-socket-vs-seat-policy.md) | proposed |
| 0117 | [`apotheosis` joins the terminal app class in the default policy](0117-terminal-app-class-in-policy.md) | proposed |
| 0118 | [Media: three tiers, audio over the PulseAudio protocol, nasm at build time](0118-apotheosis-media-scope.md) | accepted |
| 0119 | [Presenter: the wgpu surface only](0119-apotheosis-presenter-wgpu-surface.md) | proposed |
| 0120 | [One process per instance by default; the daemon is opt-in](0120-apotheosis-single-process.md) | proposed |
| 0121 | [Scrollback persistence and disk spill are off by default, encrypted, and sensitivity-aware](0121-apotheosis-scrollback-persistence.md) | proposed |
| 0122 | [No embedded scripting or plugin runtime](0122-apotheosis-no-embedded-scripting.md) | proposed |
| 0123 | [Mux sync by snapshot plus byte-stream tee](0123-apotheosis-mux-sync.md) | proposed |
| 0124 | [`TERM=xterm-apotheosis`](0124-apotheosis-term-name.md) | proposed |
| 0125 | [Pure-Rust XKB backend with libxkbcommon as an optional feature and test oracle](0125-apotheosis-xkb-backend.md) | proposed |
| 0126 | [An iced greeter, a tile layout and Glances](0126-glance-greeter.md) (amends 0089) | proposed |
| 0133 | [Remote shell add-on: a phone terminal over Tailscale](0133-remote-shell-addon.md) | proposed |
| 0134 | [The `remote-shell` hook and its trusted indicator](0134-remote-shell-hook-and-indicator.md) | proposed |
| 0135 | [Game launchers run on the discrete GPU in hybrid mode; panes stay on the iGPU by power preference](0135-game-launchers-offload-in-hybrid.md) | proposed |
| 0136 | [Bluetooth that just works](0136-bluetooth.md) | proposed |
| 0137 | [Close the policy table's unenforced promises](0137-policy-enforcement-gaps.md) | accepted |
| 0139 | [Password and PIN text inputs never reach the input method](0139-smithay-text-input-password.md) | accepted |
| 0140 | [Cancellable update download: the helper's second verb, `staged`](0140-cancellable-update-download.md) | proposed |
| 0141 | [EclipseOS ships no Adwaita](0141-no-adwaita.md) | proposed |
| 0142 | [Night light: a gamma-control daemon, manual switch and fixed schedule](0142-night-light.md) | proposed |
| 0146 | [Restore points: a btrfs snapshot before every update, on by default, opt-out](0146-btrfs-restore-points.md) | proposed |
| 0147 | [Releases and ISOs run end to end in CI, with no sudo on the owner's machine](0147-agent-run-releases.md) | proposed |

Numbers 0001–0015 are the seeded list from F-08 §"Seeded ADRs"; the ones marked
"not yet written up" are decided in the spec and reserved here so numbering
stays stable.
