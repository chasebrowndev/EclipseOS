# EclipseOS — Specification Bundle, Volume 1 of 2

**Foundation, compositor, and policy core.** Tiers 0, 1, and the S-01..S-04
core of Tier 2, plus P-01 (the semantic tree schema everything references).

Volume 2 holds the security semantics (S-05..S-11), perception (P-02..P-07),
the agent gateway (A-01..A-07), and **Appendix A — amendments that are not
yet applied inline to the documents in this volume.**

> Anything in this volume marked DONE may still have a pending amendment in
> Volume 2's Appendix A. Check it before implementing. The documents with
> pending changes are: S-01, S-02, S-03, S-04, P-01, COMP-02, COMP-05,
> COMP-08, COMP-09, COMP-10, COMP-12, COMP-14, COMP-15, F-02.

The full planning index is reproduced in both volumes so either can start a
session on its own.


---

<!-- ===== FILE: PLANNING_INDEX.md ===== -->

# Planning Index — All Documents

Status legend: **DONE** · **NEXT** · planned · deferred (post-v1)

Ordering rule: a document is written only after its dependencies, because
downstream specs inherit decisions. Numbers are stable identifiers, not
priority.

---

## Tier 0 — Foundation

| ID | Document | Status | Depends on |
|---|---|---|---|
| F-01 | Charter (goals, non-goals, phases, quality gates) | **DONE** (CHARTER.md) | — |
| F-02 | Threat model | **DONE** | F-01 |
| F-03 | Naming & trademark resolution | **DONE** | — |
| F-04 | Reference hardware & performance baseline | **DONE** | — |
| F-05 | Licensing (AGPL dual vs source-available), CLA, commercial tier | **DONE** | F-01 |
| F-06 | Glossary & naming conventions (principal, handle, capability, grant, class) | **DONE** | F-02 |
| F-07 | Repo layout, branching, CI/CD, release engineering | **DONE** | F-05 |
| F-08 | Decision log (ADR format & index) | **DONE** | — |

## Tier 1 — Compositor (`abyss`)

| ID | Document | Status | Depends on |
|---|---|---|---|
| C-00 | Compositor master spec | **DONE** | F-01, F-02 |
| COMP-01 | Core, backend, process model, startup, crash resilience | **DONE** | C-00 |
| COMP-02 | Rendering: damage, scanout, sync, scaling, redaction, effects | **DONE** | C-00 |
| COMP-03 | Outputs: hotplug, layout, virtual outputs, power | **DONE** | C-00 |
| COMP-04 | Input & seats: multi-seat, injection, focus arbitration, override | **DONE** | C-00, F-02 |
| COMP-05 | Window management: layouts, workspaces, rules, identity, launch | **DONE** | C-00 |
| COMP-06 | Standard protocol support matrix | **DONE** | C-00 |
| COMP-07 | XWayland | **DONE** | C-00 |
| COMP-08 | `eclipse_agent_v1` protocol (full XML) | **DONE (v0.2)** | C-00, F-02, S-01 |
| COMP-09 | `eclipse_semantic_v1` protocol (full XML) | **DONE** | C-00, P-01 |
| COMP-10 | Trusted UI: prompts, indicators, anti-spoof, emergency panel | **DONE** | F-02 |
| COMP-11 | Policy enforcement hooks & table format | **DONE** | S-01 |
| COMP-12 | Audit & provenance emission | **DONE** | S-04 |
| COMP-13 | IPC & configuration schema (KDL) | **DONE** | C-00 |
| COMP-14 | Performance targets & benchmarking | **DONE** | F-04 |
| COMP-15 | Testing, fuzzing, client compat matrix | **DONE** | C-00 |
| COMP-16 | Milestones & sequencing | **DONE** | C-00 |
| COMP-17 | Desktop profiles: WM and DE interaction modes, setup profiles, component slots | Draft v0.2 *(amended DA-01, 2026-09-24)* | C-00, COMP-13 |
| COMP-18 | Annotation overlays: the untrusted compositor-drawn text pass | Draft v0.2 (ADR 0040/0041) *(amended C-08, 2026-09-23)* | C-00, COMP-10, COMP-13 |

## Tier 2 — Security & Policy (`policyd`)

| ID | Document | Status | Depends on |
|---|---|---|---|
| S-01 | Capability model & grant format (signing, time-boxing, scoping) | **DONE** | F-02 |
| S-02 | Policy language & compiler (rules → enforcement table) | **DONE** | S-01 |
| S-03 | Sandbox profiles (bubblewrap, Landlock, seccomp, cgroups, netns) | **DONE** | F-02 |
| S-04 | Audit schema, storage, hash chaining, retention, query | **DONE** | S-01 |
| S-05 | Sensitivity classification: classes, rules, app trust classes | **DONE** | F-02 |
| S-06 | Irreversible-action taxonomy & HITL rules | **DONE** | S-05 |
| S-07 | Provenance model (surface → agent → channel → action) | **DONE** | F-02 |
| S-08 | Secrets handling: keyring, credential brokering for agents | **DONE** | S-03 |
| S-09 | Network egress policy & enforcement | **DONE** | S-03 |
| S-10 | Red-team suite: injection corpus, escape attempts, redaction proofs | **DONE** | S-01..S-07 |
| S-11 | Incident response: detection, kill switch, forensics from audit | **DONE** | S-04 |
| S-12 | Supply chain: crate vetting, package signing, model pinning, reproducible builds | planned | F-07, A-07 |
| ↳ | *S-12 must **consume**, not re-decide: package signing, lockfile pinning, no-network-at-install, and reproducible package builds are already fixed by A-07 §4 (A3-05); the
`deny.toml` advisory, license, ban and source policy is already fixed by
ADR 0035. S-12 may supersede `deny.toml`, but must say so explicitly rather
than silently restating it.* | | |
| S-13 | Update & rollback security (system + policy + model updates) | planned | S-12 |

## Tier 3 — Perception (`registryd`)

| ID | Document | Status | Depends on |
|---|---|---|---|
| P-01 | Unified semantic tree schema (roles, states, actions, sensitivity) | **DONE** | F-02 |
| P-02 | AT-SPI2 bridge: aggregation, caching, coordinate join, quirks | **DONE** | P-01 |
| P-03 | Toolkit bridges: GTK4, Qt6, Electron/Chromium, Firefox | planned | COMP-09 |
| P-04 | Terminal perception: text grid, TUI structure, scrollback | **DONE** | P-01 |
| P-05 | Tree pruning, ranking, relevance, token budgeting | **DONE** | P-01 |
| P-06 | Vision fallback: when, OCR/detection pipeline, element synthesis | planned | P-01, P-05 |
| P-07 | Change detection: damage, generations, diffing, `wait_for` predicates | **DONE** | P-01 |
| P-08 | Web perception: DOM a11y tree, iframes, shadow DOM, scrolling | **NEXT** | P-02 |
| P-09 | Perception benchmark suite & accuracy metrics | planned | P-01..P-08 |

## Tier 4 — Agent Gateway (`agentd`)

| ID | Document | Status | Depends on |
|---|---|---|---|
| A-01 | Gateway architecture, agent lifecycle, authentication | **DONE** | S-01 |
| A-02 | MCP surface: tool schemas, mapping to protocol requests | **DONE** | COMP-08 |
| A-03 | Channels: message passing, provenance stamping, quotas | **DONE** | S-07 |
| A-04 | Session & task model: what an agent "run" is, cancellation, resume | **DONE** | A-01 |
| A-05 | Error taxonomy & retry semantics (incl. request-id dedupe) | **DONE** | COMP-08 |
| A-06 | Agent SDK (Rust + Python): ergonomics, idempotence helpers | **DONE** | A-02 |
| A-07 | Agent packaging & manifest (declared capabilities, review) | **DONE** | S-01 |

## Tier 5 — Inference & Routing

| ID | Document | Status | Depends on |
|---|---|---|---|
| I-01 | Local model serving: runtime, GPU/VRAM sharing with compositor | planned | F-04 |
| I-02 | Router: rules first, cost/latency/quality policy, provider abstraction | planned | I-01 |
| I-03 | Classifier: task definition, features, ratchet constraint, eval harness | planned | S-02, S-04 |
| I-04 | Training data pipeline from audit log; labeling; privacy | planned | S-04 |
| I-05 | Model supply chain: pinning, signing, update policy, rollback | planned | S-12 |
| I-06 | Budgets, quotas, spend controls | planned | I-02 |
| I-07 | Provider integration (Anthropic first; agnostic?) | planned | I-02 |

## Tier 6 — Base System & Distribution

| ID | Document | Status | Depends on |
|---|---|---|---|
| D-01 | Base package set, kernel config & patches, init/systemd layout | written, `docs/design/D-01-base-system.md` *(amended C-08, 2026-09-23)* | F-01 |
| D-02 | Package repository: build infra, signing, mirrors | written, `docs/design/D-02-package-repository.md` *(amended C-08, 2026-09-23)* | F-07, S-12 |
| D-03 | ISO build (archiso) & installer | written, `docs/design/D-03-installation-media.md` *(amended C-08, 2026-09-23)* | D-01 |
| D-04 | Update strategy: rolling vs snapshots, atomic updates, rollback | planned | D-02 |
| D-05 | Default userland: bar, launcher, terminal (`cataclysm`, P-04), portal, notifications, **settings GUI** | planned; **bar pulled forward into Phase 1** (B-08). *(amended C-06, 2026-09-23)* Native Rust/iced (ADR 0038), one crate per swappable component (ADR 0052): bar `hyperion`, `ec-toasts`, `ec-center`, `ec-launcher`, `ec-settings`, `ec-policy-viewer`, `ec-secret-prompt` (ADR 0053) | C-00, P-04, COMP-17 |
| D-06 | Hardware support matrix, GPU drivers, firmware | planned | F-04 |
| D-07 | First-run experience & agent onboarding | written, `docs/design/D-07-first-run.md` *(added DA-04, 2026-09-24)* | D-03, COMP-17 |
| D-08 | Telemetry & crash reporting (opt-in; privacy stance) | planned | F-02 |

## Tier 7 — Cross-cutting

| ID | Document | Status | Depends on |
|---|---|---|---|
| X-01 | Performance engineering: boot, memory, GPU contention, thermals | planned | F-04 |
| X-02 | Observability: logs, metrics, tracing across all daemons | planned | S-04 |
| X-03 | Accessibility for humans (we own the a11y stack; do not regress it) | planned | P-01, P-02 |
| X-04 | Internationalization: keymaps, IME, RTL, locale | planned | COMP-04 |
| X-05 | Backup, state, and disaster recovery | planned | D-04 |
| X-06 | End-to-end benchmark suite (the §7 quality gate tasks) | planned | P-09, A-06 |
| X-07 | Documentation plan: user, agent developer, contributor, security | planned | A-06 |
| X-08 | Community, governance, contribution, security disclosure policy | planned | F-05 |

## Tier T — Terminal (`apotheosis`)

Written in their own volume, `docs/ECLIPSEOS_SPECS_APOTHEOSIS.md` (ADR 0109,
which supersedes ADR 0034 and the `cataclysm` rows above at milestone M31).

| ID | Document | Status | Depends on |
|---|---|---|---|
| T-00 | Apotheosis master: goals, language rule, crate map, release tiers, milestones | written (Draft v0.2) | F-05, F-07, COMP-13 |
| T-01..T-07 | Parser, grid, terminal semantics, Unicode, input, fonts, renderer | written (Draft v0.2) | T-00 |
| T-08..T-12 | Glass interface, Wayland client, configuration, actions, control socket | written (Draft v0.2) | T-00, COMP-06, COMP-13, `docs/STYLE.md` |
| T-13..T-16 | Mux, shell integration and navigation, graphics, media | written (Draft v0.2) | T-02, T-03, T-07 |
| T-17..T-22 | EclipseOS integration, security, terminfo, accessibility, sessions, remote | written (Draft v0.2) | P-04, COMP-09, COMP-11, S-05, X-03 |
| T-23..T-25 | Performance budgets, packaging and default switch, test infrastructure | written (Draft v0.2) | F-04, D-01, D-05 |

## Tier 8 — Deferred (post-v1, tracked so they are not forgotten)

| ID | Document | Depends on |
|---|---|---|
| Z-01 | Native desktop environment / shell *(amended C-06, 2026-09-23)* partly pulled forward by ADR 0038: the D-05 userland is native Rust) | v1 ship |
| Z-02 | Cross-agent scene grants (agent *groups* superseded by A-04 §10 task nesting) | A-03 in use |
| Z-03 | Multi-user & enterprise deployment | v1 ship |
| Z-04 | Remote agents (network MCP) & fleet management | S-09 |
| Z-05 | HDR & color management | COMP-02 |
| Z-06 | Compositor hot-restart preserving clients | COMP-01 |
| Z-07 | Formal verification of the enforcement path | S-02 |
| Z-08 | Vulkan renderer | COMP-02 |

---

## Critical Path

The original critical path (S-01 → COMP-08/S-02 → A-01/A-02 → enforcement)
is **complete as specification**. What remains splits into two independent
chains that do not block each other:

```
IMPLEMENTATION (unblocked now)
  COMP-01..07  Phase 1 daily-driver compositor
    └─ COMP-16 milestones 1-9f ── amendments landed: COMP-02 §7 (A-10),
                                  COMP-05 (A-12, A3-07). Both are code
                                  deltas against the existing tree.
  COMP-08 v0.2 ── Phase 2 milestones 10-25 are no longer spec-blocked

SPECIFICATION (remaining)
    └─ P-08 web  ─┐
       P-06 vision ┼─ P-09 perception benchmark
       P-03 toolkit┘
    └─ S-12 supply chain ─ S-13 update security ─ I-05 model supply chain
    └─ I-01 local serving ─ I-02 router ─ I-03 classifier
```

Phase 2 implementation was blocked on Appendix A because COMP-08 v0.2
changes wire signatures. That block is cleared.

**COMP-16 is at v0.2, re-sequenced 2026-09-08.** Phase 1 gained milestones
9c–9f — the headless backend (COMP-01 §10), node-level redaction, the
window-rules engine, and the benchmark harness — all of them Phase 1
requirements in Phase 1 documents that had no milestone. Phase 2 was
renumbered 10–25 to give slots to `brokerd`, the per-agent egress proxy,
the task store, `cataclysm-pub` and `cataclysm`, and to attach each of the
twelve COMP-15 §2 suites to the milestone that builds what it asserts on.
Phase 1 does not close in this revision: the DRM backend has run only
under VM/virtio-gpu, and milestone 3's gate requires real hardware.

## New Components Introduced in Session 2

These are real build artifacts with no owning Tier 6 document yet. Each now
has a COMP-16 milestone (10, 19, 20, 21, 23); each still needs to appear in
D-01/D-05:

| Component | Introduced by | Note |
|---|---|---|
| `brokerd` | S-08 §2 | Separate TCB daemon for secrets; TPM-sealed store |
| `cataclysm` | P-04 §1, ADR 0034 | Terminal emulator (foot fork); publishes the grid. Not TCB. |
| `cataclysm-pub` | ADR 0034 | Rust crate, C ABI: semantic publisher shared by `cataclysm` and `abyss` |
| per-agent egress proxy | S-09 §2 | Userspace proxy with stub resolver and optional MITM |
| task store | A-04 §6 | Journaled task objects and counters inside `policyd` |

## Progress

Session 1 (2026-09-05): F-06, F-08, S-01, P-01, COMP-09, COMP-08, S-02,
S-03, S-04 written. Tiers 0 and 1 complete.

Session 2 (2026-09-05): S-05..S-11, A-01..A-07, P-02, P-04, P-05, P-07
written. **Tiers 2 (except S-12/S-13) and 4 complete.** Four amendment sets
were produced and collected in Appendix A.

Session 3 (2026-09-08): **Appendix A applied inline.** All 42 amendments
(A-01..A-16, A2-01..A2-11, A3-01..A3-15) are merged into the documents they
touch; Appendix A is retained as a historical record and is no longer a
reading prerequisite. COMP-08 is now **v0.2**. Three defects were found and
resolved during application — see the application record at the head of
Appendix A.

Two scope decisions were taken in session 2 and are reflected in COMP-16
v0.2:
- **A-04**: the task object; one active task per principal; a task boundary
  is a process boundary. Sequenced as milestone 10.
- **P-04 / ADR 0034**: EclipseOS ships `cataclysm`, a foot fork, with the
  semantic publisher extracted to `cataclysm-pub`, a Rust crate with a C ABI
  shared with `abyss`. A from-scratch emulator is deferred, not rejected.
  Sequenced as milestones 21 and 23.

Remaining: S-12, S-13; P-03, P-06, P-08, P-09; all of Tiers 5, 6, 7.

## Suggested Writing Order (remaining)

1. **P-08** web perception — the browser is where most agent work lands and
   is the largest open fidelity question.
2. **P-06** vision fallback — everything AT-SPI cannot reach; the S-06
   confidence gates assume it exists.
3. **P-03** toolkit bridges, then **P-09** benchmark suite (last, so it can
   measure the full source mix).
4. **S-12, S-13** supply chain and update security — gate any public
   release; A-07 §4 already fixes several of their inputs.
5. Tier 5 (I-01..I-07), then Tiers 6 and 7.

~~Before any of the above: apply Appendix A.~~ Done, session 3.

~~Ahead of all of the above: re-sequence COMP-16.~~ Done 2026-09-08;
COMP-16 is at v0.2. The implementation queue is now Phase 1 remediation
(9c–9f), which is code, not planning.

---

<!-- ===== FILE: CHARTER.md ===== -->

# EclipseOS — Project Charter (Draft v0.1)

Status: DRAFT — awaiting owner decisions marked [DECISION].
Owner: You. Planning partner: Claude. Builders: same two.

---

## 1. Vision

An Arch-based operating system designed from the compositor up for AI agents as
the primary operator, with humans as supervisors. Agents perceive the system
through structured, semantic state rather than pixels wherever possible, act
through a first-class control API, and operate inside a deterministic security
model that cannot be talked past.

## 2. Goals (v1)

1. **Agent-native perception.** A system-wide semantic registry of windows,
   elements, text, and state, aggregated from the compositor, accessibility
   layer, and cooperating applications, with relevance filtering so agents
   receive what matters, not raw trees.
2. **Agent-native action.** A control API (focus, input, launch, file, shell,
   network) exposed through a compositor we control, with atomic multi-step
   actions and rollback where feasible.
3. **Deterministic security.** Capability-scoped agents, per-agent sandboxing,
   mandatory audit of every action, human confirmation for irreversible
   operations. A classifier may accelerate decisions; it never *makes* them.
4. **Hybrid inference.** Small local models (1–2B) for routing, classification,
   and fast paths; cloud models for reasoning. Routing is observable and
   overridable.
5. **Quality bar.** Nothing ships publicly until it meets the standard in §7.

## 3. Non-Goals (v1)

- Cost leadership or token-economics marketing. Capability is the goal.
- Supporting every application. Non-cooperating apps get a vision fallback,
  not a fork.
- Desktop-environment *breadth*. EclipseOS ships one opinionated desktop with
  two interaction modes (COMP-17) and does not aim to support many desktop
  environments. **Amended B-01 (2026-09-10): beginner-friendliness and theming
  are no longer non-goals** — see §4 "Configurable without a text editor". GUI
  installer polish remains deferred, but see B-01's open decision 2.
- Multi-user or enterprise deployment. v1 is single-user: the owner.
  **Open (B-01 decision 1):** this sits in tension with the configurability
  commitment in §4, which implies users beyond the owner. ~~Settle before COMP-17
  is written~~ Settle before COMP-17 leaves draft *(amended C-08, 2026-09-23)* —
  COMP-17 is written, Draft v0.1, and the decision is still open. It
  determines how much of D-05 and D-07 is v1 scope.
- Training foundation models. We fine-tune small models at most, and only
  after we have real data.

## 4. Principles

- **Quality over speed.** No workaround that degrades correctness or
  performance ships. Workarounds that are purely sequencing are allowed.
- **Compositor is the center.** Anything that needs deep integration goes
  through the compositor. Everything else is a normal package.
- **Everything on screen is untrusted input.** Design as if every rendered
  string is adversarial.
- **Observable by default.** Every agent action, perception query, and routing
  decision is logged in a structured, queryable form.
- **Dogfood constantly.** The owner runs this daily from the first bootable
  build. Bugs that block daily use outrank features.
- **Configurable without a text editor.** *(Added B-02, 2026-09-10.)* Every
  setting a user is expected to change is reachable from a GUI, in both
  interaction modes (COMP-17), out of the box. Configuration files remain the
  source of truth and remain hand-editable — the GUI is a client of the same
  validated write path (COMP-13 §1.4), never a parallel one.

  Consequences, which are not optional once this principle stands: the settings
  GUI is a v1 deliverable rather than furniture; the COMP-13 config write API is
  load-bearing rather than convenience; D-07 (first-run experience) can no
  longer be a Phase 6 afterthought; and §7 should gain a companion gate to the
  30-minute install gate — *a user can reach a working configuration without
  editing a file* (proposed, not yet written).
- **Parity between the terminal and the GUI.** *(Added B-09, 2026-09-10.)*
  Every setting is reachable both ways: from a shell, and from a graphical
  control. Neither front end is the privileged one, and neither may be the only
  way to reach a capability. See COMP-13 §1.5 for the mechanism and the honest
  asymmetry it rests on.

## 5. Architecture Pillars

| Pillar | Description | Owns |
|---|---|---|
| Compositor | Wayland compositor with an agent protocol extension: surface/element enumeration, input injection, focus control, screenshot on demand. | Perception source of truth, action execution |
| Registry daemon | Aggregates compositor surfaces, AT-SPI2 trees, and cooperating-app registrations into one queryable model. Prunes and ranks by relevance. | Semantic state |
| Policy engine | Deterministic capability + rule enforcement. Sandboxing (bubblewrap / Landlock / seccomp). Audit log. Human-in-the-loop gates. | Security |
| Inference layer | Local model server (1–2B), classifier, router to cloud. Telemetry on cost/latency/accuracy. | Routing |
| Agent SDK / protocol | Stable API agents link against. Likely MCP-compatible so existing agents work day one. | Developer surface |
| Base system | Arch base, custom repo, archiso build, systemd units, defaults, installer. | Distribution |

## 6. Foundational Decisions

Decided 2026-09-04 unless marked open.

- **Language: Rust.** Compile-time memory safety in a security-critical,
  untrusted-input-parsing component; better fit for a type-enforced
  capability model; safer long-term refactoring for a solo maintainer.
  Cost: slower initial velocity, younger compositor ecosystem than wlroots.
- **Compositor: custom, built on Smithay from scratch.** Not a niri fork.
  Rationale: charter principle "compositor is the center" — perception and
  action primitives must be first-class in the architecture, not retrofitted
  onto a human-oriented window manager. Cost: months before first login;
  accepted explicitly against the quality-over-speed principle.
- **Input/perception mechanism: custom Wayland protocol extension** in our
  compositor. Not libei / xdg-desktop-portal. Full control over semantics,
  latency, and policy hooks. Cost: nothing else speaks it; we own the spec.
- **Agent protocol: MCP-compatible from day one.** Existing agents work
  without an adapter layer.
- **License: AGPLv3 + CLA, dual-licensed commercially** (F-05, decided).
  All system code including the TCB is AGPL; protocol definitions and agent
  SDKs are Apache-2.0 so third-party agents are not forced to AGPL. No
  open-core component; classifier weights ship open.
- **Name: EclipseOS** (F-05 §8). USPTO wordmark search returns no results;
  this is not a clearance and does not cover registered "ECLIPSE" marks.
  Accepted risk; professional search required before organisational revenue.
- **Reference hardware: decided** (F-04). i5 10th gen / 64 GB DDR4 /
  RTX 4060 Ti 8 GB. NVIDIA-first; Intel tested on the iGPU; AMD validated
  before release. 8 GB VRAM is the binding constraint on local inference.

## 7. Quality Standard for Public Release

"Real quality standard" must be falsifiable. Proposed gates; edit them:

- Owner has used it as a daily driver for ≥ 90 consecutive days.
- Zero known data-loss bugs. Zero known sandbox escapes.
- Agent completes a defined benchmark suite (≥ 20 realistic tasks across
  browser, terminal, files, and one GUI app) at ≥ 95% success with zero
  unauthorized actions.
- Every action in the audit log is reconstructible to its causing agent,
  prompt, and policy decision.
- Fresh install from ISO to working agent session in under 30 minutes with
  documentation only.
- Cold boot to agent-ready under 20 seconds on reference hardware.

## 8. Phases and Gates

Solo capacity means phases are **sequential**, not parallel. Each has an
exit gate. Do not start the next until the gate is met.

**Phase 0 — Charter & decisions (now).**
Exit: §6 decisions made (done except name, hardware, commercial tier);
threat model written; reference hardware chosen.

*(Former "minimal ISO" phase removed: owner already daily-drives stock Arch,
so there is no distribution gap to close first. ISO/installer work moves to
Phase 6.)*

**Phase 1 — Compositor.**
Smithay-based compositor reaching daily-driver parity for the owner's
workflow (multi-monitor, keyboard-driven tiling, XWayland, screen sharing,
clipboard, idle/lock). No agent protocol yet — a compositor you cannot live
in is not a foundation.
Exit: owner replaces current compositor with it full time.

**Phase 2 — Agent protocol.**
Custom Wayland extension: surface/element enumeration, focus control, input
injection, on-demand capture, event subscription. Policy hook points stubbed.
Exit: a test agent can open an app, type, click, and read window state via
the protocol alone, over MCP.

**Phase 3 — Registry daemon + perception.**
AT-SPI2 aggregation, cooperating-app registration, pruning/ranking,
vision fallback for opaque surfaces.
Exit: a benchmark set of 10 apps yields correct element maps; token budget
per query measured and documented.

**Phase 4 — Policy engine + audit.**
Capability model, sandbox profiles, deterministic rules, HITL gates, audit
store. Adversarial test suite for injection.
Exit: red-team suite passes; every action logged and attributable.

**Phase 5 — Inference & routing.**
Local model server, rule-based router first, telemetry.
Exit: measured latency/cost/accuracy per route; router overridable.

**Phase 6 — SDK, distribution, docs, hardening toward §7.**
archiso build, signed repo, installer, SDK polish, documentation.
Exit: §7 gates met.

## 9. Workstreams (future delegation targets)

Each becomes an Opus manager's scope with its own spec, ADRs, and tests,
once Phase 2 exists. Until then, workstreams are documents, not teams.

1. Compositor & action layer
2. Perception & registry
3. Security & policy
4. Inference & routing
5. Agent SDK & protocol
6. Base system & distribution
7. Performance
8. Documentation, licensing, community

## 10. Known Risks

| Risk | Severity | Mitigation |
|---|---|---|
| Solo bandwidth; multi-year scope | High | Sequential phases, hard gates, no parallel work until Phase 2 |
| Non-cooperating apps have no semantic tree | High | Vision fallback is a first-class path, not an afterthought |
| Prompt injection via screen content | High | Deterministic policy; classifier advisory only; HITL for irreversible ops |
| Compositor fork drifts from upstream | Medium | Keep agent protocol as a separable module; rebase regularly |
| Wayland ecosystem changes (ext protocols, libei) | Medium | Track upstream; prefer standard protocols where they don't cost capability |
| Trademark conflict on name | Medium | Resolve in Phase 0 |
| Scope creep from "everything" | High | Non-goals list is binding; additions require a charter amendment |

## 11. Working Method

- One planning session per workstream, each producing a spec document.
- Decisions recorded as ADRs in `decisions/` with context, options,
  choice, consequences.
- This charter is amended, not silently overridden. Changes are logged.
- Claude holds prior positions across sessions unless given new evidence.

## 12. Open Questions for Owner

1. ~~License~~ — DONE (F-05).
2. ~~Project name~~ — DONE: EclipseOS (F-05 §8).
3. Reference hardware (GPU matters for local inference and compositor).
4. Edit §7 until it's a standard you'd actually refuse to ship below.
5. Are the cloud models fixed (Anthropic only) or provider-agnostic?
6. ~~Threat model~~ — DONE (THREAT_MODEL.md).
7. Reference hardware — DONE (F-04): i5 10th gen, 64 GB, RTX 4060 Ti 8 GB,
   NVIDIA-first GPU strategy. Display refresh rate still open.


---

<!-- ===== FILE: THREAT_MODEL.md ===== -->

# Threat Model (Draft v0.1)

Scope: the whole system as chartered — compositor, `agentd`, `registryd`,
`policyd`, inference layer, agent SDK — for the v1 deployment: a single
human owner, one machine, multiple agents, cloud and local models.

This document settles assumptions left open in CHARTER.md and
COMPOSITOR.md, and is the input to the Security & Policy spec.

---

## 1. What We Are Protecting (Assets)

| Asset | Examples | Why it matters |
|---|---|---|
| A1 Credentials & secrets | Passwords, session cookies, SSH/GPG keys, API keys, TOTP codes, password-manager UI | Total compromise if leaked |
| A2 Private content | Email, documents, chat, browsing, financial data, health data | Privacy, extortion, legal |
| A3 Irreversible actions | Sending messages, payments, deleting files, `git push --force`, publishing, account changes | Cannot be undone; direct real-world harm |
| A4 System integrity | Kernel, bootloader, compositor, `policyd`, policy tables, audit log, package trust | If these go, nothing below holds |
| A5 Audit truth | The log's completeness and immutability | Needed to detect, investigate, and train the classifier |
| A6 Human agency | The human's ability to see what agents do and stop them | The core promise of the product |
| A7 Compute & money | GPU time, cloud API spend | Abuse cost |

---

## 2. Principals and Trust Levels

| Principal | Trust | Notes |
|---|---|---|
| P0 Human owner | Full | Root of authority. Can be deceived (phishing via agent-produced UI) but not malicious. |
| P1 Compositor (`abyss`) | Trusted computing base | Enforces policy, draws trusted UI, mediates all input/capture. Must be smallest possible. |
| P2 `policyd` | TCB | Compiles policy, stores audit, runs slow-path decisions. |
| P3 `agentd` | Semi-trusted | Multiplexes agents; authenticates them; must not be able to escalate an agent's capabilities beyond what `policyd` granted. Compromise of `agentd` = compromise of every agent's granted capabilities, but not more. |
| P4 `registryd` | Semi-trusted | Reads trees and captures; a compromise leaks perception (A1, A2) but cannot act. Deliberately has no action capabilities. |
| P5 Agents | **Untrusted** | Every agent is treated as potentially compromised at all times. This is not paranoia: an agent is a program whose control flow is determined by text it reads, some of which is attacker-controlled. |
| P6 Applications | Untrusted, per-app trust class | Firefox rendering an attacker's page is P6 carrying attacker content. Apps can lie in their semantic trees. |
| P7 Cloud model providers | Untrusted for confidentiality; semi-trusted for output | Anything sent leaves the machine. Output is treated like P5 output. |
| P8 Local models | Untrusted for correctness | Fooled easily; small. Advisory only (ratchet rule). |
| P9 Remote attacker | Hostile | Reaches the system through content agents read, packages, network services, or supply chain. |

Key stance: **P5 is untrusted even when it is "our" agent running "our" prompt.** Prompt injection makes the distinction between a malicious agent and a hijacked agent meaningless at enforcement time.

---

## 3. Trust Boundaries

```
                 ┌──────────────── TCB ────────────────┐
  P0 human ──►   │  abyss (compositor)   policyd       │
  physical input │  trusted UI, seats,    policy table  │
                 │  capture, enforcement  audit store   │
                 └───────▲──────────▲────────▲──────────┘
                         │ priv sock│ IPC    │ audit
                    ┌────┴────┐ ┌───┴────┐   │
                    │ agentd  │ │registryd│   │
                    └────▲────┘ └───▲────┘   │
                   MCP   │          │ AT-SPI / captures
                 ┌───────┴───────┐  │
                 │  P5 agents    │  │  ┌────────────┐
                 │ (sandboxed)   │  └──┤ P6 apps    │
                 └───────┬───────┘     └────────────┘
                         │ network
                 ┌───────┴───────┐
                 │ P7 cloud LLMs │
                 └───────────────┘
```

Boundaries that must hold:
- B1: Agents cannot reach the compositor except through `agentd` → privileged socket. No agent ever holds the privileged socket.
- B2: Agents cannot reach `policyd` or the audit store at all.
- B3: Agents run in per-agent sandboxes (§7) and cannot read other agents' state, the human's home directory beyond granted paths, or each other's sockets.
- B4: `registryd` has read-only capabilities; it cannot inject or launch.
- B5: Nothing an app renders can become a compositor instruction. Semantic trees are data; actions on them are still gated.
- B6: Trusted UI is unforgeable: drawn by P1, focused only by the human seat.

---

## 4. Attack Surfaces

| Surface | Entry | Reaches |
|---|---|---|
| S1 Rendered content | Web pages, emails, documents, chat, file names, window titles, a11y trees | Agent context (prompt injection) |
| S2 Semantic tree spoofing | App publishes false roles/names/rects via `eclipse_semantic_v1` or AT-SPI | Agent targeting (click the wrong thing), redaction bypass if sensitivity is app-declared |
| S3 Agent protocol | Every `eclipse_agent_v1` request | Compositor parser and enforcement logic (memory safety, logic bugs) |
| S4 MCP surface | Agent ↔ `agentd` | `agentd` parser; capability confusion |
| S5 Model outputs | Cloud/local responses | Agent control flow; `policyd` slow path if the classifier consumes them |
| S6 Capture paths | screencopy, portal, `eclipse_capture_v1` | A1/A2 exfiltration |
| S7 Clipboard | Read/write via protocol or data-control | A1 (password managers paste), A2 |
| S8 Launch & shell | `launch`, agent-run shells | A3, A4 |
| S9 Filesystem | Agent sandbox mounts | A1 (keys, cookie DBs), A2, A4 |
| S10 Network | Agent egress; remote MCP if ever enabled | A1/A2 exfil, C2 |
| S11 Policy & config | Policy files, compositor config, rules | A4 (an agent that can edit policy owns the system) |
| S12 Supply chain | Packages, model weights, Rust crates, AUR | A4 |
| S13 XWayland | X11 clients see each other's input/windows | A1/A2 across X11 apps |
| S14 Physical / local | Someone at the keyboard, USB devices | Out of scope for v1 beyond screen lock |

---

## 5. Threats and Mitigations

Format: threat → what an attacker gains → mitigation (component) → residual.

### T1 Prompt injection via rendered content (S1) — **primary threat**
Attacker controls text the agent reads (web page, email, file name, a11y
name). Agent's model follows it: exfiltrates data, performs actions, changes
its own task.
- Mitigation, structural: agents are P5. They only ever get the
  capabilities `policyd` granted for the task; a hijacked agent cannot
  request more (B1, B2). `capture.secret`, `clipboard.read` on secret
  sources, `launch` of shells, and network egress beyond an allowlist are
  not granted to general-purpose agents by default.
- Mitigation, deterministic: irreversible-action classes (§8) always
  `prompt`. A hijacked agent that tries to send/pay/delete hits trusted UI.
- Mitigation, provenance: `registryd` tags every string it delivers with
  its source (surface handle, node, app trust class). The SDK exposes this
  so agent frameworks can wrap untrusted content; `policyd` uses source in
  slow-path decisions (text from a `public` web surface influencing a
  `launch` is a red flag).
- Mitigation, advisory: classifier flags injection-shaped content and
  off-task action sequences → `prompt`/`deny` (ratchet rule).
- Residual: an agent with legitimately granted read on private data and
  legitimately granted `clipboard.write` can be induced to move data from
  one window to another within its grants. Bounded by grants, not
  eliminated. Accepted; documented in SDK guidance.

### T2 Semantic tree spoofing (S2)
A malicious or compromised app publishes a fake tree: a "Cancel" button
labeled "OK", a node whose rect covers another window, a password field
marked `public`.
- Mitigation: node rects are clamped to the publishing surface's geometry
  by the compositor; a node can never point outside its own window.
- Mitigation: app-declared sensitivity can only *raise* the class, never
  lower it below the rule-assigned class. Rules and `policyd` own the floor.
- Mitigation: trust class per app (rule-assigned). Trees from `untrusted`
  apps are delivered with that flag; actions targeting them get stricter
  `defer` treatment.
- Residual: an app lying about its own button labels can mislead an agent
  within that app. The app could equally mislead a human. Accepted.

### T3 Compositor exploitation via protocol (S3)
Malformed requests trigger memory corruption or logic bypass in P1.
- Mitigation: Rust; fuzzing of every request handler in CI (COMP-15);
  privileged socket reachable only from `agentd` (defense in depth — a
  malicious agent must first compromise `agentd`).
- Mitigation: enforcement checks are performed on the parsed request
  *before* any state mutation; no partial application.
- Residual: logic bugs. Mitigated by the agent-protocol test suite and
  redaction proofs (COMP-15).

### T4 `agentd` compromise (S4)
An agent exploits `agentd` and inherits the privileged socket.
- Mitigation: capability sets are bound in the compositor per agent object
  at `create_agent` time from a `policyd`-signed grant; `agentd` cannot
  mint capabilities. A compromised `agentd` can misuse any *already
  granted* capability of any connected agent, nothing more.
- Mitigation: `agentd` itself runs sandboxed (no home access, no network
  unless remote MCP is enabled).
- Mitigation: high-value capabilities (`capture.secret`, `seat.focus.human`,
  `output.virtual`) additionally require per-request trusted-UI prompt or
  time-boxed grants, so even a compromised `agentd` cannot use them silently.
- Residual: aggregate of all live grants. Reduced by keeping grants
  minimal and short-lived.

### T5 Perception exfiltration (S6, S7)
Agent (or `registryd`) reads secrets from captures, trees, or clipboard and
sends them to P7 or P9.
- Mitigation: sensitivity classes enforced on every read path (tree, text,
  capture, clipboard) in the compositor. Default class is `normal`;
  `secret` for password managers, auth prompts, terminals showing key
  material (rule-based, plus app-declared raise), and any node with role
  `password`.
- Mitigation: agents get `scene.read` (public+normal) only when the task
  needs a human-facing app; `capture.secret` is never granted to
  general-purpose agents; `clipboard.read` is gated on the source
  toplevel's class.
- Mitigation: network egress for agents is allowlisted per agent (§7);
  exfil to arbitrary hosts fails at the sandbox.
- Mitigation: every capture is hashed and logged; every tree/text read is
  logged with the node set. Exfiltration is at least detectable.
- Residual: data sent to the *legitimate* cloud model provider is by
  definition disclosed to P7. Documented; the router lets the owner pin
  sensitive tasks to local models.

### T6 Irreversible actions (S8, A3)
Agent sends, pays, deletes, publishes, or force-pushes — by mistake or
under T1.
- Mitigation: an **irreversible-action class** (§8) is always `prompt`
  through trusted UI for general-purpose agents. Agents that need
  unattended irreversible actions get an explicit, per-target, time-boxed
  grant (e.g., "may send email to @company.com for 2 h").
- Mitigation: semantic actions carry role/name; `policyd` matches known
  irreversible verbs and app-specific rules. Coordinate clicks on
  vision-only surfaces in irreversible-capable apps default to `prompt`
  because intent cannot be inferred.
- Mitigation: request-id dedupe prevents double-execution on retry
  (COMP §0.5).
- Residual: novel irreversible actions not in the class list. Classifier
  helps; audit makes them visible after the fact. Accepted with the
  expectation that the list grows from audit data.

### T7 Agent escapes sandbox / modifies TCB (S9, S11, A4)
Agent edits policy, compositor config, its own grant, or installs packages.
- Mitigation: policy and config files are owned by the human's identity
  and mounted read-only (or not at all) in every agent sandbox. Policy
  changes require a trusted-UI confirmation even when initiated by the
  human through an agent ("apply this rule change" is itself `prompt`).
- Mitigation: no agent gets a shell with the human's uid. `launch` runs in
  the agent's sandbox and cgroup slice. Package installation is a
  `prompt`-class action.
- Mitigation: Landlock + seccomp + bubblewrap namespaces; per-agent
  writable scratch; explicit read grants for anything else.
- Residual: kernel bugs. Standard Linux residual.

### T8 Cross-agent interference and *ambient* access
Agent A reads or tampers with agent B's state, input, or windows **without a
grant**. The risk is T1 amplification: if any agent can read every other
agent by default, one injected web page compromises the whole fleet.
- Mitigation: cross-agent access is **default-deny but grantable** (§7.5).
  Isolation is the default, not the rule. Collaboration is designed for.
- Mitigation: per-agent seats (no input crossover), per-agent sandboxes and
  sockets, per-agent scene filtering (`list_toplevels` returns what the
  agent is *granted* to see — grants may include another agent's
  workspace).
- Mitigation: shared data carries a **provenance chain** (§7.5) so B knows
  a string originated with A and before that with an untrusted surface;
  `policyd` reads the chain in irreversible-action decisions, preventing a
  hijacked A from laundering untrusted content into a trusted instruction
  for B.
- Residual: within a group (§7.5), the blast radius is the group. That is
  an explicit, per-group choice by the owner.
- Residual: shared apps. Two agents granted the same browser window can
  step on each other. Atomic batches and generation checks make this a
  clean failure, not a mis-click.

### T9 Human deception via agent-driven UI (A6)
An agent (hijacked or not) draws a fake consent dialog, or manipulates a
real app to look like trusted UI, to trick the human into approving.
- Mitigation: trusted UI is compositor-drawn above everything, with a
  distinctive, configurable secret element (a phrase or image only the
  compositor knows) shown on every real prompt. Clients cannot render into
  that layer.
- Mitigation: prompts are focused only by the human seat; agents cannot
  answer or dismiss them.
- Mitigation: the persistent activity indicator shows which agent is
  active and which windows it is touching.
- Residual: human habituation ("click OK"). Prompt design must make the
  irreversible ones visually distinct and rate-limit their frequency;
  frequent prompting is a bug to be fixed by better grants, not accepted.

### T10 Model-provider or model-output attacks (S5)
Cloud output includes tool calls or content crafted to misuse capabilities;
a poisoned local classifier model.
- Mitigation: model output is P5 output; nothing changes at enforcement.
- Mitigation: ratchet rule — the classifier cannot grant.
- Mitigation: model weights are signed and pinned (S12).
- Residual: none beyond T1.

### T11 Audit tampering (A5)
Agent or compromised component deletes or alters records.
- Mitigation: agents have no path to the audit store (B2). Records flow
  compositor → `policyd` over a lossless channel; the compositor stalls the
  offending *agent* on backpressure, never drops.
- Mitigation: append-only store with hash chaining; periodic anchors
  written to a location outside any agent sandbox.
- Residual: `policyd` compromise. TCB residual.

### T12 Resource abuse (A7)
Agent spins up virtual outputs, floods input, streams captures at 60 fps,
burns cloud spend.
- Mitigation: per-agent rate limits on requests, input events, capture FPS;
  quotas on virtual outputs and workspaces; cloud spend budgets per agent in
  the router with hard stops.

### T13 XWayland (S13)
X11 apps observe each other.
- Mitigation: X11 is a separate trust domain; all X11 toplevels default to
  `normal`; agents interacting with X11 apps are flagged in audit; secret
  material should not be displayed in X11 apps (documented limitation).
- Residual: inherent to X11. Accepted; XWayland is a compatibility path.

### T14 Supply chain (S12)
Malicious crate, package, or model.
- Mitigation: `cargo vet`/`cargo audit` in CI; vendored lockfile; signed
  repo; model weights hashed and pinned; AUR excluded from the TCB.
- Residual: standard.

---

## 6. Decisions This Model Settles

| Question | Decision | Basis |
|---|---|---|
| Default sensitivity class | **`normal`**. `public` by rule only. | T5: fail closed on unknown apps. |
| Human keystroke logging | **Never by content.** Focus events only. | Building a keylogger into the TCB creates an A1 asset the TCB must then protect; not worth it. |
| Can app-declared sensitivity lower the class? | **No.** Raise only. | T2. |
| Are semantic trees trusted? | **No.** Data with provenance; actions still gated. | T2, B5. |
| Can `agentd` mint capabilities? | **No.** `policyd`-signed grants bound in compositor. | T4. |
| Classifier authority | **Tighten only** (ratchet). | T10. |
| Irreversible actions for general agents | **Always `prompt`.** | T6. |
| Agent network egress | **Allowlist per agent**, default: model provider endpoints only. | T5. |
| Agent filesystem | **Sandboxed**, per-agent scratch + explicit read grants; policy/config never mounted. | T7. |
| Remote agents over TCP in v1 | **No.** | Removes S10 for v1. |
| Agent access to audit | **None.** | T11. |
| Trusted-UI anti-spoof | **Owner-set secret phrase/image** on every real prompt. | T9. |

---

## 7. Sandbox Baseline (input to Security spec)

Every agent process runs under:
- systemd transient scope in slice `agents.slice/agent-<id>.slice` (cgroup
  identity is the principal identity for `launch` correlation).
- bubblewrap: new user/pid/ipc/uts/net namespaces; read-only root; tmpfs
  home; explicit bind mounts for granted paths.
- Landlock: filesystem allow-list matching the grants.
- seccomp: default deny list for `ptrace`, `mount`, `kexec`, keyring
  syscalls, raw sockets.
- Network: `slirp4netns`/`pasta` with an egress allowlist; no ingress.
- No access to `$WAYLAND_DISPLAY`, `$DISPLAY`, the privileged socket, the
  session bus (a filtered proxy if a task needs D-Bus), or `~/.ssh`,
  `~/.gnupg`, browser profile dirs, password-manager data.
- Only the MCP socket is bind-mounted in.

Apps launched *by* an agent inherit the agent's sandbox by default; a rule
may launch specific apps outside it (e.g., the human's real browser) with
the window bound to the agent's grants.

---

## 7.5 Cross-Agent Collaboration (message passing)

Decided 2026-09-04: collaboration happens through **explicit message
passing**, not shared state. Direct cross-agent scene/state grants and
agent groups are deferred (see §10).

**Model.** `agentd` hosts named channels. An agent with a `channel.post`
grant for channel C publishes structured messages; an agent with
`channel.read` for C receives them. No agent can enumerate channels it has
no grant for. Channels are the only sanctioned inter-agent path; sandboxes
still block sockets, shared memory, and filesystem crossover.

**Why messages rather than shared state.** B usually needs A's
*conclusion*, not A's scratch context. Messages are auditable, carry
provenance, are versionable, and keep the blast radius of a hijacked agent
at one agent plus whatever it posted — rather than every agent's full
context.

**Message envelope.**
```
{ id, channel, from_agent, ts, schema, body,
  provenance: [ {source: surface_handle|node|url|model|agent, trust_class,
                 ts}, ... ] }
```
**Provenance is mandatory and non-forgeable.** `agentd` stamps `from_agent`
and appends to, never replaces, the chain: if A read a `public` web surface
and posts a derived string, B receives the chain showing the untrusted
origin. An agent cannot claim cleaner provenance than its inputs.

**Policy consequences.**
- `policyd` reads the provenance chain in irreversible-action decisions.
  Content originating from an untrusted surface does not become
  trustworthy by transiting an agent. This is the specific defense against
  a hijacked A laundering an injected instruction into a trusted-looking
  instruction for B.
- Channel grants are per-agent, per-channel, directional (post/read),
  time-boxable, and audited like any capability.
- Message rate and size are quota'd per agent (T12).

**Persistence.** Channels are session-scoped by default with a bounded ring
buffer; a channel may be marked durable by rule, in which case its store
lives outside every agent sandbox and is reachable only through the grant.

**Not included.** No agent reads another's memory, prompt, scratch
filesystem, or window contents. If B needs to see A's window, that is a
scene grant — deferred per §10.

**New capabilities:** `channel.post:<name>`, `channel.read:<name>`,
`channel.create`.

---

## 8. Irreversible-Action Class (initial)

Semantic actions or synthesized inputs targeting nodes/apps that match:
- Communication send: email, chat, SMS, social post/publish, comment.
- Financial: pay, transfer, purchase, subscribe, checkout, approve invoice.
- Destructive: delete (non-trash), empty trash, format, `rm -rf`, force
  push, drop table, revoke, uninstall.
- Identity/account: change password, add device, grant permission, share,
  change 2FA, log out others.
- System: package install/remove, service enable/disable, policy or config
  edit, firmware.
- Commitments: submit form on `public`-class web surface where the form
  contains payment or identity fields; sign; agree.

Matching sources: node role+name patterns, app-specific rules, URL patterns
for browsers, shell command patterns for terminals. Coordinate-only actions
in apps that *can* perform these default to `prompt`.

---

## 9. Out of Scope for v1

- Multi-user machines.
- Physical attackers beyond screen lock.
- Malicious owner.
- Side channels (timing, GPU memory) between agents.
- Formal verification of the enforcement path (desirable later).

---

## 10. Open Decisions

1. ~~Per-app trust classes.~~ **Closed.** Three classes — `untrusted`,
   `standard`, `trusted` — plus the implicit `human` provenance level.
   Assignment is **by owner rule only**, with no runtime promotion path
   (S-05 §6). A promotable trust class is a trust class an attacker can
   promote.
2. ~~Time-box defaults for high-value grants.~~ **Closed.** 1 h for
   unattended prompt-class grants, renewable only via a fresh prompt
   (adopted in S-01 §4).
3. D-Bus policy: filtered proxy (xdg-dbus-proxy) allowlist contents.
   **Still open.**
4. ~~Whether `registryd` runs inside the TCB.~~ **Closed as proposed** —
   semi-trusted. `secret`-class trees are never delivered to `registryd`
   (S-05 §8), so it never holds secret material and does not need TCB
   status.
5. Prompt-frequency budget before it counts as a design defect (proposed:
   >3 prompts per task = fix the grants). **Still open.**
6. **Deferred collaboration mechanisms**, to revisit once channels are in
   use: (a) cross-agent scene grants (B may read A's workspace/toplevels)
   — **still deferred**; (b) ~~agent groups with a shared principal,
   workspace, and grant set~~ — **superseded** by A-04 §10 task nesting.
   The group is the task subtree, with the subset and rollup rules defined
   there; the manager/subagent pattern is served by nesting and needs no
   separate group object.


---

<!-- ===== FILE: F-04_F-07_HARDWARE_REPO.md ===== -->

# F-04 Reference Hardware & F-07 Repo / CI Conventions

---

# F-04 — Reference Hardware & Performance Baseline

Decided 2026-09-05.

## 1. Reference machine

| Component | Spec |
|---|---|
| CPU | Intel Core i5, 10th gen (+ iGPU, used for Intel-path testing) |
| RAM | 64 GB DDR4 |
| GPU | NVIDIA RTX 4060 Ti, 8 GB VRAM |
| Display | **[OPEN]** refresh rate — pins the input-latency target |

All COMP-14 performance targets are measured on this machine. A number
without this machine attached to it is not a target.

*(added C-09, 2026-09-23)* This is the **performance** reference, not the
install target. D-03 (`docs/design/D-03-installation-media.md`) builds its
first ISO for one Framework 13 AMD laptop. The two roles are distinct: F-04
fixes where COMP-14 numbers are measured; D-03 fixes what the image boots on.
Whether the Framework also becomes a performance reference (an AMD/laptop
column in COMP-14) is left open (Appendix C).

## 2. GPU strategy: NVIDIA-first

Rationale: designing against the most constrained target beats retrofitting
it later, which is why NVIDIA-on-Wayland has the reputation it does.

Baseline assumptions (COMP-02 is written to these):
- **Explicit sync (`linux-drm-syncobj-v1`) is mandatory.** No implicit-sync
  fallback path is designed for or relied on.
- **No assumption of direct scanout or overlay-plane availability.**
  Composition must be correct and fast without them; they are an
  optimization detected at runtime.
- Buffer allocation via GBM with modifier negotiation; nothing
  vendor-specific.

Honest limit of this approach: NVIDIA-first does not surface Intel/AMD
quirks (modifier negotiation differences, older Intel plane limits, AMD VRR
behavior). Therefore:
- **Intel**: tested regularly on the reference machine's iGPU so the path
  does not silently rot.
- **AMD**: a v1 support target, validated before release rather than
  continuously during development.

## 3. VRAM budget (8 GB, shared with the desktop)

This is the binding constraint on the whole inference design.

| Consumer | Budget |
|---|---|
| Compositor buffers, 3 outputs @ 1440p + apps | ~2 GB |
| Browser / GUI apps in agent workspaces | ~2 GB |
| Local model (1–2B, Q8) + KV cache | ~2 GB |
| Headroom / spikes | ~2 GB |

Consequences for I-01:
- The local model gets an **explicit VRAM budget with an eviction policy**;
  it may not assume it stays resident.
- Nothing larger than ~2B at Q8 runs resident. Larger local models are a
  different-hardware story, not a v1 one.
- Model load/unload latency must be measured; if eviction thrashes, the
  router (I-02) prefers cloud over local rather than stalling the desktop.

## 4. CPU consequences

A 10th-gen i5 running compositor + four daemons + agents makes the COMP-14
targets achievable but not free. Therefore:
- Damage tracking is a **requirement**, not an optimization.
- No daemon may do per-frame work. `registryd`/`policyd` are event-driven.
- The policy hot path stays in-process, table-lookup only (S-02 §1).

## 5. Open

1. Display refresh rate (pins the ≤1-frame input-latency target: 16.7 ms
   @60 Hz vs 6.9 ms @144 Hz).
2. Whether a second test machine (AMD) is acquired before v1 or borrowed.

---

# F-07 — Repository, Branching & CI

## 1. Repository shape

**Monorepo**, Cargo workspace. The protocol crate is shared by four
components and cross-cutting changes are constant; separate repos would
mean version-juggling for no benefit at this team size.

```
/
  Cargo.toml                  # workspace
  CLAUDE.md                   # root invariants + build/test commands
  docs/                       # all specs (CHARTER, COMP-*, S-*, P-*, …)
  decisions/                  # ADRs (F-08 format)
  .github/workflows/          # CI (F-07 §3)
  deny.toml                   # dependency policy (interim; ADR 0035)
  rust-toolchain.toml         # pinned toolchain; CI and dev must not drift
  crates/
    abyss/                   # compositor            [TCB]
    policyd/                  # policy + audit        [TCB]
    ec-policy-eval/              # shared evaluator crate (linked by both)
    agentd/                   # agent gateway
    registryd/                # perception aggregation
    proto-agent/              # eclipse_agent_v1 bindings (generated)
    proto-semantic/           # eclipse_semantic_v1 bindings (generated)
    audit/                    # audit store, hash chain, index, verify tool
    sandbox/                  # grant → bwrap/Landlock/seccomp compiler
    cataclysm-pub/            # semantic publisher, C ABI (ADR 0034)
    sdk-rust/                 # agent SDK
    sdk-python/               # agent SDK
  tests/
    golden/                   # S-02 golden decision suite
    wlcs/                     # conformance harness
    compat/                   # client compatibility matrix
    redteam/                  # S-10 injection & escape corpus
  fuzz/                       # cargo-fuzz targets
  bench/                      # COMP-14 benchmarks
```

## 2. Branching

Trunk-based. Short-lived branches named for the milestone they implement
(`comp16-m03-multi-output`, `s02-evaluator`). Merge on green CI. No
long-running feature branches — with one reviewer they rot.

## 3. CI

Runs on every push. Self-hosted runner on the reference machine for
anything needing a GPU; cloud runner for the rest.

**From day one** (`.github/workflows/gate.yml`, cloud runner, no GPU —
ADR 0035):
- `cargo fmt --all --check`
- `cargo clippy --workspace --all-targets --all-features -- -D warnings`
- `cargo build --workspace --all-targets`
- `cargo test --workspace`
- `cargo deny check advisories bans licenses sources` — interim supply-chain
  gate, config in `deny.toml`. **S-12 consumes this, it does not re-decide
  it** (ADR 0035).
- TCB-touch warning (§4) and spec-citation check (§5), both mechanized.

The `gate` job must be a required status check in branch protection. A
workflow that is not required is a report, not a gate.

**Added as they become possible:**
| Gate | Added after |
|---|---|
| `wlcs` headless conformance | COMP-16 milestone 9c (headless backend) |
| `cargo-fuzz` smoke run (protocol handlers) | proto crates exist (COMP-16 milestone 22) |
| Golden decision suite (evaluator ≡ compositor) | S-02 implemented (COMP-16 milestone 16) |
| `cargo vet` (crate vetting; `cargo deny` already covers advisories) | S-12 |
| Benchmark regression gate (COMP-14 targets) | COMP-16 milestone 9f (benchmark harness) |
| Redteam suite (S-10) | S-01..S-07 implemented |
| Client compat matrix | milestone 7 (done) + a self-hosted runner |

Benchmarks gate on regression, not absolute numbers: a >10% frame-time or
latency regression fails the build.

**VERIFY (ADR 0034):** `cataclysm` is a foot fork in C and does not live in
the Cargo workspace. Where it is vendored is undecided — proposed:
`vendor/cataclysm/` as a submodule. D-01/D-05 need the answer.

## 4. Merge policy

| Area | Review |
|---|---|
| `abyss` enforcement path, `policyd`, `ec-policy-eval`, `sandbox` | **Owner reads every line.** No exceptions. |
| Everything else | Merge on green CI; owner reviews at leisure |

Write this down because in six months you will not remember which crates
were TCB.

**TCB paths.** This list is authoritative; the CI job derives its match from
it and not the reverse.

| Path | Component |
|---|---|
| `abyss/crates/ec-policyd/` | policy + audit daemon (S-01..S-04; not yet created) |
| `abyss/crates/ec-policy-eval/` | shared evaluator (S-02; not yet created) |
| `crates/sandbox/` | grant → sandbox compiler (S-03; not yet created) |
| `crates/brokerd/` | secrets broker (S-08 §2; not yet created) |
| `abyss/crates/ec-abyss/src/policy/` | in-process enforcement hooks (COMP-11; not yet created) |
| `abyss/crates/ec-abyss/src/trusted_ui/` | trusted UI (COMP-10; not yet created) |
| `abyss/crates/ec-abyss/src/audit/` | audit emission (COMP-12; not yet created) |
| `abyss/crates/ec-abyss/src/render/capture.rs` | redaction (COMP-02 §7) |

Checked against the tree 2026-09-08: `abyss/crates/ec-abyss/src/render/capture.rs` is
the only row that exists today. The rest are the paths their milestones must
create; each is annotated above, and the `tcb-review` regex in `gate.yml`
matches this table row for row. Adding a TCB path means editing both.

`cataclysm` is **not** TCB — it holds secret material but enforces nothing,
and S-05's raise-only rule means it cannot lower a class. Ordinary review.

A CI job warns on any PR touching these paths. It warns rather than blocks
by design (ADR 0035): with one reviewer a hard block is a click to dismiss,
and the value is the reminder, not the barrier.

## 5. Commits & PRs

- Conventional commits (`feat(abyss): …`, `fix(policyd): …`).
- Every PR body cites the spec section it implements. **CI-enforced and
  blocking** (ADR 0035). Required form:
  `(Implements|Fixes|Amends) <ID> §<n>`, where `<ID>` matches
  `(COMP|S|P|A|F|I|D|X|T)-[0-9]{2}` — e.g. `Implements COMP-08 §4`. Several
  citations per body are fine; one must match. This is what makes the
  spec→code trail auditable when work is delegated to an agent rather than
  typed by hand, which is why it is a hard failure and not a convention.
- Every PR that changes behavior specified in a doc updates the doc in the
  same PR, or explains why not.

## 6. `CLAUDE.md`

Root file states invariants; per-crate files state local context. Root
content:

*(amended C-08, 2026-09-23)* The invariant list below is synced with the
root `CLAUDE.md` as it stands.

```markdown
# Invariants (never violate; if a task seems to require it, stop and ask)
- No ambient authority. Every operation requires a capability check.
- Ratchet rule: classifier/defer may only tighten a decision, never grant.
- No state mutation before `check()` returns Allow. Policy is fail-closed:
  unknown request, missing table entry, or an unavailable `policyd` = deny.
- App-declared sensitivity may only raise a class, never lower it. Default
  class is `normal`.
- `password`-role values are never delivered, logged, or stored.
- Human input is never logged by content (keystrokes, clipboard, IME).
- Single-threaded core. One `calloop` loop owns `AbyssState`. No locks on
  the hot path; blocking work goes to a pool and returns by channel.
- Handle-based state. No `Rc<RefCell<_>>` graph — plain structs owned by
  `AbyssState`, children referenced by `u64` handle/index.
- Backends live behind the backend trait (`backend/`). Nothing outside it
  may touch winit, DRM, libinput or GBM types directly.
- Trusted UI is compositor-drawn, never a layer-shell client.
- No allocation in the input-delivery or policy-check hot paths.
- SPDX header on every source file: AGPL-3.0-only (system crates) or
  Apache-2.0 (protocol crates, SDKs — F-05 §3).
- Specs and code disagreeing is a bug in one of them — do not silently pick.

# Build / test  (exactly what CI runs — .github/workflows/gate.yml)
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo build --workspace --all-targets
cargo test --workspace
cargo deny check advisories bans licenses sources
If you change one, change both. A local gate that differs from CI is worse
than no local gate.

# PR bodies
Must cite a spec section: "Implements COMP-08 §4". CI blocks without it.

# Where things are
docs/COMPOSITOR.md      compositor master spec
docs/COMP-08_*.md       agent protocol
docs/S-01_*.md          capability model
...
```

Per-crate `CLAUDE.md` names the governing spec, the crate's invariants, and
whether it is TCB.

## 7. Open

1. ~~Self-hosted runner setup.~~ **Closed by ADR 0035.** Day-one CI is
   cloud-only and uses no GPU, so there is nothing to contend for; COMP-14 §5
   already places GPU benchmarks nightly. Reopen when a benchmark harness
   exists (STATUS defect 11) — that is the first thing that will need the
   runner.
2. Whether `docs/` is the source of truth or mirrors an external planning
   repo. Proposed: `docs/` is source of truth once code starts.


---

<!-- ===== FILE: F-05_LICENSING.md ===== -->

# F-05 — Licensing, CLA & Commercial Terms (Draft v0.1)

Decided 2026-09-05. Depends on: F-01. Consumed by: F-07, X-08, D-02.

**Not legal advice.** This records intent. Before taking money from any
organization, have a lawyer review the licence texts, the CLA, and the
trademark position.

---

## 1. Decision

**AGPLv3 for all first-party code, with a contributor licence agreement,
dual-licensed commercially.**

- Everyone may use, modify, and redistribute EclipseOS under AGPLv3, at no
  cost, forever. No feature gating, no nag screens, no time limits, no
  telemetry-based enforcement.
- Organisations that will not or cannot comply with AGPLv3 — or that want
  support, indemnity, or proprietary modifications — buy a commercial
  licence.
- Nothing breaks if nobody pays. The paid path exists because AGPL
  compliance is something legal departments cannot ignore, not because the
  software degrades. (This is the WinRAR spirit with actual leverage:
  WinRAR's honour system works only because the source is closed and cannot
  be forked; an open-source project has no such lock, so the leverage has
  to come from the licence itself.)

## 2. Why AGPL and not the alternatives

| Option | Rejected because |
|---|---|
| MIT / Apache | No revenue mechanism; anyone may ship a closed fork. |
| GPLv3 | Companies may modify and use internally without publishing; the paid path is weak for an OS nobody runs as a service. |
| Open core | Closing security-relevant components (classifier, policy rules) undercuts the trust story the product depends on. |
| BSL / FSL (source-available) | Not OSI open source. For an OS asking users to trust it with system-level agent control, the resulting fight over the "open source" label is more expensive than the extra revenue. |
| Proprietary + nagware (WinRAR) | Contradicts open source; a nag screen in the compositor of a security product is untenable. |

AGPL's network clause matters here specifically for the case worth
charging for: a company building a hosted agent service on top of
EclipseOS must publish its modifications or buy a licence.

## 3. Scope — what is AGPL

**All of it, including everything security-relevant.** The TCB must be
auditable or the product's central claim is unverifiable.

| Component | Licence |
|---|---|
| `abyss`, `policyd`, `ec-policy-eval`, `sandbox`, `agentd`, `registryd` | AGPLv3 |
| Protocol definitions (`eclipse_agent_v1`, `eclipse_semantic_v1`) | **Permissive (Apache-2.0 or MIT)** — see §4 |
| SDKs (`sdk-rust`, `sdk-python`) | **Permissive (Apache-2.0)** — see §4 |
| Toolkit bridges (P-03), upstreamed patches | Licence of the upstream project |
| Default policy rulesets, classifier weights | AGPLv3 / open weights (§5) |
| Documentation | CC BY-SA 4.0 |
| Packaging, ISO build scripts | AGPLv3 |

## 4. Why SDK and protocol are permissive

An agent linking the SDK would otherwise be forced to AGPL. That kills
third-party agent development, which is the ecosystem the project needs.
Protocol definitions and client SDKs are therefore Apache-2.0 so anyone may
write agents under any licence. The line: **anything that runs as part of
the system is AGPL; anything an external agent links against is Apache-2.0.**

Apache-2.0 rather than MIT for the patent grant.

## 5. Classifier weights

Weights are trained on the owner's audit data (S-04 §6, I-04). Default:
released under AGPLv3 alongside the code, or a permissive open-weights
licence if a court-tested weights licence emerges. Not withheld as an
open-core component — a security decision component that users cannot
inspect contradicts §3.

**[OPEN]** Whether models trained on *other users'* contributed audit data
(if that ever exists) need separate terms and consent. Revisit before any
data collection beyond the owner's own machine.

## 6. Contributor Licence Agreement

Dual-licensing is impossible without holding the rights, so a CLA is
required **before accepting the first external contribution.** Retrofitting
one is often impossible.

- Form: Apache ICLA-derived, granting the project a perpetual,
  irrevocable copyright and patent licence with the right to relicense.
  Contributors retain their copyright.
- Corporate CCLA for contributions made on company time.
- Mechanism: CLA-bot on pull requests; no merge without a signature.
- Alternative considered: DCO only (no relicensing rights), which would
  forfeit dual-licensing. Rejected given §1.
- Honesty requirement: the CLA's purpose — that the project sells
  commercial licences of contributed code — is stated plainly in
  CONTRIBUTING.md. Contributors deserve to know before they sign.

## 7. Commercial licence — what it includes

Not defined in detail until there is a customer, but the shape:
- Proprietary-terms licence removing AGPL obligations.
- Support with response-time terms.
- Indemnity.
- Not: extra features, earlier releases, or anything that makes the AGPL
  version second-class. Feature parity is a commitment.

**[OPEN]** Pricing, and whether a size threshold (e.g. under N employees or
revenue) is licence-free by policy.

## 8. Trademark

The name and logo are **not** licensed by the AGPL. Standard practice
(Firefox/Iceweasel, Red Hat/CentOS): forks may use the code, not the brand.

Status: a USPTO wordmark search for "EclipseOS" returns no results
(2026-09-05). This is not a clearance — it does not cover the registered
"ECLIPSE" marks in software classes, and infringement turns on likelihood
of confusion, not exact string match. Accepted risk for a personal project;
**get a professional clearance search before taking organisational money.**

**[OPEN]** Whether to file for the mark, and whether to hold it personally
or in an entity.

## 9. Third-party obligations

- Smithay (MIT) and most Rust crates are permissive — compatible.
- Any GPLv2-only dependency is **incompatible with AGPLv3** and must be
  avoided or replaced; `cargo deny` gates this in CI (F-07 §3, S-12).
- Linux kernel patches (D-01) are GPLv2 and stay GPLv2, distributed
  separately from AGPL userspace.

## 10. Files to create

`LICENSE` (AGPL-3.0), `LICENSE-APACHE` (SDK/protocol crates), `NOTICE`,
`CONTRIBUTING.md` (CLA rationale), `TRADEMARK.md`, SPDX headers on every
source file, `cargo-deny` config.

## 11. Open Items

1. Legal review of licence texts and CLA before commercial sales.
2. Professional trademark clearance before organisational revenue (§8).
3. Commercial pricing and any small-org exemption (§7).
4. Terms for models trained on contributed data (§5).
5. Entity formation — needed to hold copyright assignments and sell
   licences; sole proprietorship works initially.


---

<!-- ===== FILE: F-06_F-08_GLOSSARY_ADR.md ===== -->

# F-06 Glossary & F-08 Decision Records

## F-06 — Glossary (canonical terms; use these exactly in all specs and code)

| Term | Meaning | Not to be confused with |
|---|---|---|
| **Principal** | An identity that can hold capabilities: `human`, `agent:<id>`, `system:<daemon>`, later `group:<id>` | user (a Unix uid) |
| **Agent** | An untrusted program controlling the desktop through `agentd`; sandboxed; holds grants | model (the LLM an agent calls) |
| **Capability** | Named permission (`scene.tree`, `seat.key`…), optionally scoped | grant |
| **Grant** | Signed, time-boxed statement that a principal holds capabilities under scopes/quotas | capability |
| **Scope** | Constraint on targets a capability applies to | sensitivity class |
| **Sensitivity class** | `public` / `normal` / `secret` (named `private` before 2026-11; the old word is still accepted in policy files, grants and window rules), assigned per toplevel and per node; floor set by rules | trust class |
| **Trust class** | `trusted` / `standard` / `untrusted`, per app, describes how much to believe its content/tree | sensitivity class |
| **Handle** | Stable `u64` id of a toplevel for the session | pid, node id |
| **Node** | Element of a semantic tree | widget (toolkit-internal object) |
| **Generation** | Monotonic counter per handle bumped on structural/geometry change | `value_rev` (text-only changes) |
| **Seat** | A Wayland input identity; one human seat, one per agent | keyboard/pointer device |
| **Atomic batch** | Input sequence applied with no interleaving or focus change | transaction (no rollback of app effects) |
| **Enforcement table** | Compiled policy the compositor evaluates in-process | policy file |
| **Outcome** | `allow / deny / prompt / defer` | result status |
| **Prompt** | Trusted-UI consent request to the human | LLM prompt |
| **Defer** | Slow-path decision by `policyd`, tighten-only | prompt |
| **Ratchet rule** | Classifier/defer may only tighten, never grant | — |
| **Provenance** | Ordered chain of sources a piece of data passed through | audit |
| **Channel** | Named message stream between agents in `agentd` | Wayland event stream |
| **Trusted UI** | Compositor-drawn surfaces above all clients | layer-shell |
| **TCB** | `abyss` + `policyd` | `agentd`, `registryd` (semi-trusted) |
| **Perception** | Reading system state (scene, tree, text, capture) | vision (one perception source) |
| **Action** | Semantic action on a node (`activate`…) or synthesized input | irreversible action (a policy taxonomy) |
| **Irreversible action** | Taxonomy id (`communication.send`…) matched by policy | destructive (subset) |
| **Human override** | Reserved chord pausing all agent seats | screen lock |

Process names: `abyss` (compositor), `agentd`, `registryd`, `policyd`.
Protocol names: `eclipse_agent_v1`, `eclipse_semantic_v1` (rename with
project name per F-03).

---

## F-08 — Architecture Decision Records

Location: `decisions/NNNN-slug.md`. One decision per file. Never edited
after acceptance except to change status; superseding is a new ADR.

```markdown
# NNNN — <Title>
Status: proposed | accepted | superseded by NNNN | rejected
Date: YYYY-MM-DD
Deciders: <owner>, Claude (advisory)

## Context
What forces are at play; what we know; what we don't.

## Options
1. …  (pros / cons)
2. …

## Decision
What we chose, in one paragraph.

## Consequences
What becomes easier, harder, or forbidden. What we now owe (tests, docs).

## Revisit when
Concrete trigger that should reopen this.
```

Seeded ADRs (from decisions already made):
```
0001 Rust as implementation language
0002 Custom compositor on Smithay, not a fork
0003 Custom Wayland protocol for agent control, not libei/portal
0004 MCP-compatible agent surface from day one
0005 Dual license AGPLv3 + commercial (tentative)
0006 No ISO-first; compositor first
0007 Agent seats default, compat lock fallback
0008 Policy enforced in-process from compiled table; defer is tighten-only
0009 Trusted UI compositor-drawn, never layer-shell
0010 WM mode only, no DE in v1
0011 Hyprland-style human UX; agent workspaces untiled
0012 Default sensitivity private; app-declared class raise-only
0013 Human keystrokes never logged by content
0014 Cross-agent collaboration via channels with non-forgeable provenance
0015 registryd outside TCB; never receives secret surfaces
```


---

<!-- ===== FILE: COMPOSITOR.md ===== -->

# Compositor — Master Design Specification (Draft v0.1)

Component codename: `abyss` (placeholder; see charter §6 name decision).
Language: Rust. Foundation: Smithay. Event loop: calloop.
Scope: Charter Phases 1 (daily-driver compositor) and 2 (agent protocol).

Sub-documents to be written (one per §):
COMP-01 Core & Backend · COMP-02 Rendering · COMP-03 Outputs · COMP-04 Input
& Seats · COMP-05 Window Management · COMP-06 Standard Protocols · COMP-07
XWayland · COMP-08 Agent Protocol (`eclipse_agent_v1`) · COMP-09 Semantic
Protocol (`eclipse_semantic_v1`) · COMP-10 Trusted UI · COMP-11 Policy
Enforcement Hooks · COMP-12 Audit & Provenance · COMP-13 IPC & Configuration ·
COMP-14 Performance · COMP-15 Testing & Fuzzing · COMP-16 Milestones.

---

## 0. Design Thesis

Every existing compositor treats input as coming from one human at one seat,
and treats the screen as an opaque array of pixels. This compositor treats:

- **Input as multi-principal.** Humans and agents are separate principals
  with separate seats, separate focus, and separate permissions. Their
  input never silently interleaves.
- **Surfaces as semantic objects.** Each toplevel has an identity, an owner
  process, a title, an app id, a geometry in global space, a *sensitivity
  class*, and (when the app cooperates) a live element tree.
- **Capture and injection as audited, capability-gated operations**, never
  ambient abilities.
- **The compositor as the only trusted UI.** Consent prompts and security
  indicators are drawn by the compositor itself in a layer clients cannot
  cover or spoof.

Everything below follows from these four commitments.

---

## 0.5 Perception & Reliability Model (cross-cutting)

### Sources of truth, in preference order
1. **Compositor**: surface geometry (global logical px), scale, stacking,
   focus, app id, title, pid, popups. Known exactly, no image analysis.
2. **Native semantic tree** (`eclipse_semantic_v1`): apps publish widgets
   and actions; stored in the compositor; queries are memory reads.
3. **AT-SPI2 tree** via `registryd`: browsers expose the DOM a11y tree,
   GTK/Qt expose widget trees, terminals expose text grids.
4. **Vision** via `registryd`: only for surfaces/nodes with no semantic
   data (canvas, games, custom-drawn). Never the default.

### The coordinate join
AT-SPI on Wayland cannot report global element positions (clients don't
know their window position). `registryd` joins surface-local element rects
with compositor toplevel geometry and scale to yield clickable global
coordinates. This join is only possible with compositor cooperation and is
a core reason the compositor is the center of the design.

### Action preference
1. Semantic action by node id (`activate`, `set_value`, `focus`) — app
   performs it natively; immune to layout shift, overlap, animation, scale.
2. Text commit via `text_input_v3` to a focused field.
3. Synthesized pointer/keyboard at coordinates — fallback only.

### Reliability guarantees (compositor-provided)
- Stable `u64` surface handles, never reused per session; node ids stable
  within a tree generation.
- **Generation-checked actions**: tree queries return a generation; actions
  carry the observed generation; mismatch → `stale_generation`, no
  execution. Check-and-act.
- **Atomic batches**: no human input or focus change interleaves; target
  loss aborts the whole batch with a report.
- **`wait_for`**: server-side conditions (toplevel appears, title matches,
  semantic predicate) replace polling and sleeps.
- **Request-id deduplication**: a retry with the same agent request id
  within the dedupe window returns the cached result and does not
  re-execute. Exactly-once *input delivery*.
- **Result events carry post-action state** (focus handle, generation) to
  avoid follow-up queries.
- **Change detection without a model**: damage events and capture content
  hashes.

### Explicit non-guarantee
App-level idempotence (clicking "Send" twice sends twice) is not a
compositor property. The compositor guarantees the intended input reached
the intended target as it existed when observed, exactly once. Gating
repeatable-vs-irreversible actions is `policyd`'s job (HITL rules).

---

## 1. Core Architecture & Backend (COMP-01)

### 1.1 Process model
Single compositor process. Privileged helper processes are separate:

| Process | Role | Privilege |
|---|---|---|
| `abyss` | Compositor: DRM, input, rendering, protocol servers | User, with DRM/input via logind/seatd |
| `agentd` | Agent gateway: speaks `eclipse_agent_v1` to compositor as a privileged client, exposes MCP to agents | User; holds the agent socket |
| `registryd` | Semantic aggregation (AT-SPI2 + `eclipse_semantic_v1` + vision fallback) | User; separate doc (Perception) |
| `policyd` | Compiles policy, serves decisions, stores audit | User; separate doc (Security) |

Rationale: compositor crash = session loss, so the compositor stays small.
Anything that can crash without killing the display lives outside.

### 1.2 Smithay modules used
- `backend::drm` (KMS/atomic), `backend::session::libseat`, `backend::udev`
- `backend::libinput` for input devices
- `backend::renderer::gles` (v1), `backend::renderer::vulkan` (later)
- `backend::winit` and `backend::headless` for development and CI
- `wayland::compositor`, `shell::xdg`, `shell::wlr_layer`, `seat`, `output`,
  `shm`, `dmabuf`, `presentation`, `viewporter`, `fractional_scale`,
  `xdg_decoration`, `pointer_constraints`, `relative_pointer`,
  `input_method`, `text_input`, `selection::data_device`,
  `selection::primary_selection`, `session_lock`, `idle_inhibit`,
  `idle_notify`, `foreign_toplevel_list`, `security_context`,
  `xdg_activation`, `keyboard_shortcuts_inhibit`
- `desktop::{Space, Window, LayerSurface, PopupManager}`
- `xwayland::{XWayland, X11Wm}`

Verify against current Smithay at project start: screencopy /
`ext-image-copy-capture` support status determines whether capture is
implemented via Smithay's helpers or our own renderer path.

### 1.3 Startup sequence
1. Acquire session (libseat), enumerate GPUs (udev), pick primary render node.
2. Init renderer, load cursor theme, load config.
3. Create Wayland display and socket `wayland-N`; create **second** listening
   socket `$XDG_RUNTIME_DIR/eclipse/ec-agent.sock` restricted by filesystem permissions and used only
   by `agentd`.
4. Start XWayland lazily on first X11 client.
5. Spawn `agentd`, `registryd`, `policyd` as systemd user units (compositor
   does not exec them directly; it signals readiness via `sd_notify`).
6. Restore output layout and workspace state from previous session.

### 1.4 Crash resilience
- Compositor state snapshot (outputs, workspaces, toplevel → workspace
  mapping) written on change to ~~`$XDG_RUNTIME_DIR/abyss/state`~~
  `$XDG_RUNTIME_DIR/eclipse/state` *(amended C-09, 2026-09-23: matches COMP-01
  §7 and the code's runtime namespace, `$XDG_RUNTIME_DIR/eclipse/abyss.sock`.
  No snapshot is written yet; runtime vs state dir stays open, COMP-01 §12
  item 2)*.
- On restart, clients are gone (Wayland limitation), but layout is restored
  so re-launched apps land where they were. *(amended ADR 0131, 2026-11-25:
  after an unclean end the shell may offer to reopen the previous apps, from a
  manifest in `$XDG_STATE_HOME/eclipse/session.json`, since the runtime dir
  does not survive a reboot. The user consents each time; clients are
  relaunched through the normal launcher and policy path with fresh grants,
  never restored.)*
- Panic handler: log, dump state, attempt to switch VT so the machine is not
  bricked.

Open: whether to pursue compositor hot-restart preserving clients (requires
client-side support via `wp_linux_drm_syncobj` + session-restore protocols;
not v1).

---

## 2. Rendering (COMP-02)

### 2.1 Pipeline
- Damage-tracked rendering: only redraw dirty regions per output.
- Direct scanout for fullscreen and single-surface cases (bypass composition).
- Overlay planes for cursor and, where hardware allows, video surfaces.
- Explicit synchronization (`linux-drm-syncobj-v1`) required for correctness
  on modern NVIDIA/Intel; implicit sync fallback.
- Fractional scaling per output with `wp_fractional_scale_v1`; integer
  scale fallback for legacy clients via `wp_viewporter`.
- VRR/adaptive sync per output, toggleable.
- Color: sRGB only in v1. HDR and color management are Phase 7 candidates.

### 2.2 Agent-specific rendering requirements
- **Off-screen render targets for agent workspaces**: agents may operate
  windows on a virtual output that is never scanned out. Rendering cost
  must be bounded (render on demand for capture, not every frame).
- **Per-surface capture path** that renders a single toplevel (and its
  popups) to a buffer without neighbors, cursor, or decorations, at a
  requested scale and format. This is the primary vision-fallback input.
- **Redaction compositing**: surfaces with sensitivity `secret` are replaced
  by a solid placeholder in any capture not authorized for that class.
- **Trusted overlay layer**: rendered last, above all client layers
  including `overlay` layer-shell surfaces, cannot be covered.

### 2.3 Renderer abstraction
Trait over GLES and Vulkan so v1 ships GLES and Vulkan can land without
touching protocol code.

---

## 3. Outputs (COMP-03)

- Hotplug, mode setting, arbitrary layout in global coordinate space.
- Per-output: scale, transform, VRR, position, enabled, preferred mode.
- Output configuration via `wlr-output-management` for existing tools and
  via native IPC.
- **Virtual outputs**: created at runtime, not connected to a connector, any
  resolution, used for agent workspaces and headless testing. A virtual
  output is a first-class output to clients; they cannot tell the difference.
- Output identity persisted by EDID hash + connector so layouts survive
  reboots.
- Power management (DPMS) with idle-notify integration; agents can hold an
  idle inhibitor **only through a capability**.

---

## 4. Input & Seats (COMP-04)

### 4.1 Multi-seat model
- **Human seat** `seat0`: all physical devices from libinput.
- **Agent seats** `agent-<id>`: created per agent connection, each with a
  virtual keyboard, virtual pointer, and optional virtual touch. Each has
  its own keyboard and pointer focus.
- Consequence: an agent can type into window B while the human types into
  window A. Focus for the human is unaffected by agent activity.
- Known risk: some clients (notably GTK3 and older Qt) mishandle a second
  seat. Mitigation: a per-app compatibility flag that routes agent input
  through the human seat with focus-stealing under a lock (§4.4).

### 4.2 Human input
- libinput: keyboards, mice, touchpads (gestures), touchscreens, tablets
  (basic; full tablet protocol later).
- Keymaps via xkbcommon; per-seat layout; runtime switching.
- Pointer constraints and relative pointer for games/CAD.
- Keyboard shortcuts inhibitor honored, with a compositor-reserved escape.
- Compositor keybindings: configurable, evaluated before client delivery.

### 4.3 Synthetic input (agents)
- Injection primitives: key press/release by keycode or by keysym with
  automatic keymap mapping; text commit (via text-input protocol when
  supported by the focused client, else keysym sequence); pointer motion
  absolute (global coords) or relative; button; axis (scroll) discrete and
  continuous; touch down/up/motion.
- Every synthetic event carries a **provenance tag** internally (agent id,
  request id) that flows into audit. Clients do not see the tag (Wayland has
  no field for it); the seat identity is the client-visible signal.
- Rate limiting per agent seat, configurable, to prevent input floods.
- **Atomic sequences**: a batch of input events applied within one frame
  with the guarantee that no human input interleaves and no focus change
  occurs mid-batch. If focus changes (window closed), the batch aborts and
  reports the failure.

### 4.4 Focus arbitration
- Human focus follows the human seat only. Agents cannot move human focus
  without the `focus.human` capability, which triggers trusted UI
  notification.
- Agent focus is per agent seat and set explicitly by request.
- Focus-steal lock (compat mode): agent acquires exclusive focus on a
  toplevel for N ms; human input to that toplevel is queued, not dropped,
  and delivered after release. Trusted UI shows an indicator.

### 4.5 Human override
- Reserved global chord (default `Super+Escape`) that cannot be inhibited
  by any client or agent: pauses all agent seats, surfaces the agent
  activity panel. This is the emergency brake and is implemented in the
  compositor input path before any client delivery.

---

## 5. Window Management (COMP-05)

### 5.1 Model
- Workspaces per output, dynamic. Each workspace has an **owner
  principal**: human or a specific agent. Agent-owned workspaces are hidden
  from the human's workspace switcher by default and may live on virtual
  outputs.
- Layout, human workspaces (decided 2026-09-04, Hyprland-style UX):
  **dwindle** (binary-split tiling) as default, **master** as alternative,
  floating layer, gaps, per-workspace layout selection. "Hyprland-style"
  is a statement about human UX only; nothing from Hyprland's code,
  architecture, or IPC is inherited.
- Layout, agent workspaces (proposed): **no tiling.** Each toplevel gets
  its requested size, placed non-overlapping on a virtual output that
  grows to fit; no gaps, no animations, no decorations. Geometry must not
  change between an agent's query and its action unless the client itself
  changes it. Layout engine is a trait so both coexist.
- Visuals (Hyprland-style): animations (open/close/move/workspace switch),
  rounded corners, borders with active/inactive colors, shadows, dim
  inactive, background blur for transparent surfaces and layer-shell.
  Blur is multi-pass and must cooperate with damage tracking and disable
  direct scanout for affected regions; scheduled as Phase 1 stretch
  (milestone 9b), not in the daily-driver exit gate.
- Rules engine: match on app id, title, pid, cgroup, launching principal →
  workspace, floating, size, opacity, sensitivity class, seat compat flags.

### 5.2 Toplevel identity
Every toplevel gets a stable **surface handle** (`u64`, never reused within
a session) exposed to agents. Associated metadata:

```
handle, app_id, title, pid, cgroup, launching_principal,
workspace, output, geometry (global logical px), scale,
state {focused_by: [seats], minimized, maximized, fullscreen, floating},  // maximized: false outside `mode "de"` (C-20, C-24)
sensitivity: {public | normal | secret},
semantic: {none | atspi | native}, parent (for dialogs), children (popups)
```

`launching_principal` is set when the app was spawned via the compositor's
launch request (agent or human); otherwise inferred from cgroup when the
process was started by `agentd`'s per-agent slice.

### 5.3 Agent-driven window operations
Move, resize, set workspace, set output, minimize, close (graceful
`xdg_toplevel.close`), fullscreen, float — all capability-gated and
audited. Killing a client process is **not** a compositor operation; it goes
through `policyd`.

### 5.4 Launch
`launch(argv, env, principal, workspace_hint)` runs the process inside a
systemd transient scope under the agent's slice, so cgroup ↔ principal
mapping is exact. The first toplevel from that pid is associated with the
request and returned to the agent. Timeout configurable.

---

## 5.5 Shell mode

**WM mode only** (decided 2026-09-04). Config file + user-chosen
bar/launcher/notifier via layer-shell and the human IPC (§13). No native
DE, no DE-mode IPC. The compositor should not preclude a shell process
later — keep the human IPC surface clean and the config schema
machine-readable — but no work is spent on it now.

*(amended C-06, 2026-09-23)* Superseded in part. B-03 added a DE mode
(COMP-17), and ADR 0038 pulled part of Z-01 forward: the default userland is
native Rust (iced), one crate per swappable component (ADR 0052) — `hyperion`
(bar), `ec-toasts`, `ec-launcher`,
`ec-settings`, `ec-policy-viewer`, `ec-secret-prompt`. They are
ordinary Wayland clients of the human IPC; none is trusted UI (§10).

---

## 6. Standard Protocol Support (COMP-06)

Required for daily-driver parity (Phase 1 exit):

| Protocol | Notes |
|---|---|
| `wl_compositor`, `wl_subcompositor`, `wl_shm`, `wl_seat`, `wl_output`, `wl_data_device` | Core |
| `xdg_shell`, `xdg_decoration`, `xdg_activation`, `xdg_output` | Windows |
| `wlr_layer_shell` | Bars, notifications, lockers |
| `zwp_linux_dmabuf_v1`, `linux-drm-syncobj-v1` | GPU buffers |
| `wp_presentation`, `wp_viewporter`, `wp_fractional_scale_v1` | Rendering |
| `zwp_pointer_constraints`, `zwp_relative_pointer` | Games, CAD |
| `text_input_v3`, `input_method_v2` | IMEs; also the preferred agent text path |
| `zwp_primary_selection`, `wlr_data_control` | Clipboard managers |
| `ext_session_lock_v1` | Screen lock |
| `ext_idle_notify_v1`, `zwp_idle_inhibit` | Power |
| `ext_foreign_toplevel_list_v1` | Taskbars; also read by `registryd` |
| `wp_security_context_v1` | Sandboxed clients (Flatpak) |
| `zwp_tablet_v2` | Basic tablet |
| `wlr_output_management`, `wlr_output_power_management` | Existing config tools |
| `wlr_screencopy` / `ext_image_copy_capture_v1` | Screen sharing via xdg-desktop-portal; **gated by capability and sensitivity** |
| `zwlr_virtual_pointer`, `zwp_virtual_keyboard` | **Disabled by default.** Ambient injection is exactly what we are replacing. Enabled only for whitelisted clients. |

Clipboard: agents read/write the clipboard through `eclipse_agent_v1`, not
`wlr_data_control`, so it is audited and can be gated by sensitivity.

---

## 7. XWayland (COMP-07)

- Rootless XWayland via Smithay `X11Wm`, started lazily.
- X11 windows get surface handles like native toplevels. Semantic layer is
  weaker (AT-SPI via the X11 app if it supports it; otherwise vision).
- Scaling: ~~XWayland scaled by compositor; optional per-app "let X11 handle
  DPI" mode.~~ *(ADR 0078)* X11 clients handle DPI by default; compositor
  upscaling is the opt-out (COMP-07 §4).
- X11 clients cannot participate in `eclipse_semantic_v1`; they are always
  `semantic: atspi|none`.
- Security: X11 clients can snoop each other. Policy default: X11 windows
  are `normal` and X11 is a separate trust domain; an agent talking to an
  X11 app is flagged in audit.

---

## 8. Agent Protocol `eclipse_agent_v1` (COMP-08)

### 8.1 Transport and trust
- A Wayland protocol served **only** on the `ec-agent.sock` socket.
  Connections on the normal socket never see these globals.
- `agentd` is the sole intended client. It authenticates agents, assigns
  agent ids and capability sets (from `policyd`), and multiplexes.
- Each agent gets a distinct protocol object tree so the compositor can
  attribute every request to an agent id for audit and rate limiting.

### 8.2 Object model
```
eclipse_agent_manager_v1
  ├─ create_agent(id, capabilities) → eclipse_agent_v1
eclipse_agent_v1
  ├─ get_seat() → eclipse_agent_seat_v1
  ├─ get_scene() → eclipse_scene_v1
  ├─ get_capture() → eclipse_capture_v1
  ├─ get_clipboard() → eclipse_clipboard_v1
  ├─ get_launcher() → eclipse_launcher_v1
  ├─ get_workspace_ctl() → eclipse_workspace_v1
  ├─ subscribe(event_mask) → eclipse_events_v1
  └─ destroy
```

### 8.3 `eclipse_scene_v1` — perception
Requests:
- `list_outputs` → outputs with geometry, scale, virtual flag.
- `list_toplevels(filter)` → array of toplevel metadata (§5.2), filter by
  workspace/output/app_id/principal/visibility.
- `get_toplevel(handle)` → full metadata + child popups + decoration geometry.
- `get_tree(handle, depth, filter)` → native semantic tree if the app speaks
  `eclipse_semantic_v1` (§9); otherwise returns `semantic: atspi|none` and
  the agent goes to `registryd`.
- `hit_test(x, y)` → (handle, local coords, semantic node id if available).
- `get_text(handle, node)` → text content for native semantic nodes.
- `wait_for(condition, timeout)` → server-side wait on toplevel
  appearance, title change, focus, or semantic node predicate. Avoids
  polling; a key latency win.

All geometry is in global logical pixels; physical pixel conversion is
provided per output.

### 8.4 `eclipse_agent_seat_v1` — action
- `focus(handle)`; `key(keycode|keysym, state)`; `text(string)`;
  `pointer_motion(abs|rel)`; `button(code, state)`; `axis(...)`;
  `touch(...)`; `begin_atomic` / `commit_atomic` / `abort_atomic`.
- `click(handle, node|point)`: composite convenience — focus, move, press,
  release, all atomic, all one audit record.
- Every request returns a `result` event with `request_id`, status, and
  the post-action focus handle so agents do not re-query.
- Errors are structured: `no_capability`, `rate_limited`, `focus_lost`,
  `sensitivity_denied`, `policy_denied(reason_code)`, `client_gone`.

### 8.5 `eclipse_capture_v1`
- `capture_toplevel(handle, scale, format, region?)` → dmabuf or shm buffer.
- `capture_output(output, ...)`; `capture_region(global_rect)`.
- Redaction applied per sensitivity and capability (§2.2).
- Cursor excluded by default; opt-in.
- Continuous capture (`stream`) exists for vision agents, damage-driven,
  with a max FPS per agent.

### 8.6 `eclipse_clipboard_v1`
`read(mime)`, `write(mime, data)`, `list_mimes`; audited; gated by
sensitivity of the source toplevel of the current selection.

### 8.7 `eclipse_launcher_v1`
`launch(argv, env, workspace_hint, principal)` per §5.4. Returns a
`launched(handle)` or `timeout` event.

### 8.8 `eclipse_workspace_v1`
Create/destroy agent workspaces, move toplevels, create virtual outputs
(capability `output.virtual`).

### 8.9 `eclipse_events_v1`
Subscription mask: `toplevel_added/removed/changed`, `focus_changed(seat)`,
`workspace_changed`, `output_changed`, `semantic_changed(handle)`,
`damage(handle)` (throttled), `human_override`, `policy_prompt_result`.
Events carry serials for ordering against `result` events.

### 8.10 Capabilities (initial set; finalized by threat model)
```
scene.read            scene.read.normal   scene.read.secret
scene.tree            scene.text
seat.key              seat.pointer         seat.text
seat.focus.agent      seat.focus.human     seat.atomic
capture.toplevel      capture.output       capture.stream
capture.normal       capture.secret
clipboard.read        clipboard.write
launch                workspace.manage     output.virtual
window.move_resize    window.close         idle.inhibit
```
Capabilities are granted per agent by `policyd`, may be time-boxed, may
require a trusted-UI prompt on first use, and are enforced **inside the
compositor** on every request (deterministic; no model in the loop).

### 8.11 Versioning
Protocol is versioned per Wayland conventions. Breaking changes bump the
interface name (`_v2`). `agentd` translates between MCP tool schema
versions and protocol versions so agents are insulated.

---

## 9. Semantic Protocol `eclipse_semantic_v1` (COMP-09)

For cooperating applications (our own, and patches upstreamed to toolkits).

- A client attaches a `eclipse_semantic_surface_v1` to an `xdg_toplevel` and
  publishes a node tree: `node_id, role, name, description, value, states,
  rect (surface-local), actions[], children[]`.
- Incremental updates (`node_changed`, `node_added`, `node_removed`) with a
  generation counter; the compositor stores the tree and serves it to
  agents via `get_tree`, so a query is a memory read, not an IPC round trip
  to the app.
- Actions: `activate`, `set_value`, `focus`, `scroll_to`, `expand`, plus
  custom. The compositor forwards an `action_requested` event to the client;
  the client performs it natively. This is more reliable than synthesized
  clicks and is preferred by `agentd` when available.
- Sensitivity per node (`secret` for password fields) so redaction is
  granular, not per-window.
- Roles and states mirror the AT-SPI2/ARIA vocabulary so `registryd` can
  unify native and AT-SPI trees without translation loss.
- GTK4 and Qt6 bridges (shipping an a11y backend that speaks this protocol)
  are Perception-workstream deliverables, not compositor ones, but the
  protocol is designed here so they have a target.

---

## 10. Trusted UI (COMP-10)

The compositor's own rendering, above all clients. Not a layer-shell client
(those can be spoofed by any client that binds layer-shell).

Surfaces:
- **Agent activity indicator**: persistent, small, per output. Shows which
  agents are active, which seats have focus where, and pulses on injection.
  Cannot be disabled while any agent seat exists.
- **Consent prompts**: capability first-use, sensitivity escalation,
  irreversible-operation confirmation (as classified by `policyd`). Rendered
  with a compositor-owned keyboard grab on the human seat; agents cannot
  answer them (their seats are excluded from the prompt's focus).
- **Focus-steal indicator** during compat-mode locks.
- **Emergency panel** on human override: list of agents, pause/resume/kill.
- **Sensitivity badge** on windows classified `secret` when an agent with
  `scene.read` is connected, so the human knows what is hidden.

Rendering uses a minimal internal widget set; no toolkit dependency inside
the compositor process.

---

## 11. Policy Enforcement Hooks (COMP-11)

Division of labor:
- `policyd` **compiles** policy (rulesets, capability grants, sensitivity
  classification of apps, HITL rules) into a compact table and pushes it to
  the compositor over IPC on change.
- The compositor **enforces** the table on every request synchronously,
  in-process, with no IPC in the hot path. Denials are immediate.
- Requests that the table marks `prompt` are suspended, a trusted-UI prompt
  is shown, and the request resumes or fails on the human's answer.
  Suspended requests have a timeout.
- Requests that the table marks `defer` are sent to `policyd` for a
  decision (the slow path: classifier-assisted, may consult context). The
  compositor bounds this with a timeout and a fail-closed default.
  **Ratchet rule:** a `defer` decision may resolve to `deny` or `prompt`,
  or fall through to the table's underlying `allow`; the classifier can
  only tighten, never grant. A compromised or fooled classifier therefore
  degrades to rules-only enforcement, never to expanded access.
- Sensitivity classification of a toplevel is set by rule (app id, title
  pattern), by the app itself via `eclipse_semantic_v1`, or by `policyd` at
  runtime; the compositor stores the current class and applies it to
  capture, tree, text, and clipboard paths.

Assumption pending threat model: default sensitivity is `normal`;
`public` must be opted into by rule.

---

## 12. Audit & Provenance (COMP-12)

- Every `eclipse_agent_v1` request produces an audit record:
  `{ts, agent_id, request_id, interface, request, args (with secrets
  elided), target handle(s), policy decision, result, latency}`.
- Every synthetic input event is linked to its request id; every focus
  change records which seat caused it.
- Records are emitted to `policyd` over a lossless local channel
  (SOCK_SEQPACKET, backpressure → compositor stalls the *agent*, never the
  human).
- Capture requests record a content hash of the delivered buffer so a later
  investigation can prove what an agent saw.
- Human input is **not** logged by content (keystrokes), only by focus
  events, to avoid building a keylogger. Threat model to confirm.

---

## 13. IPC & Configuration (COMP-13)

- Config file: KDL or TOML (decision open; KDL is the niri precedent and
  reads well for rules). Hot-reload on change with validation; invalid
  config keeps the last good one.
- Human-facing IPC: Unix socket with a JSON-RPC surface for bars, launchers,
  and scripts: list workspaces, focus, move, output config, reload. This is
  *not* the agent path and has no injection ability.
- `agentd` IPC: the privileged Wayland socket (§8.1). `agentd` exposes MCP
  over `$XDG_RUNTIME_DIR/abyss/mcp.sock` and optionally TCP+auth for
  remote agents (off by default).
- `policyd` IPC: policy table push, `defer` decisions, audit stream.

---

## 14. Performance Targets (COMP-14)

Measured on reference hardware (charter open item). Targets, not hopes:

| Metric | Target |
|---|---|
| Human input → frame submitted | ≤ 1 frame (≤ 16.7 ms @ 60 Hz, ≤ 6.9 ms @ 144 Hz) |
| Frame time, idle desktop, 3 outputs | ≤ 1 ms CPU, ≤ 2 ms GPU |
| `list_toplevels` (50 windows) | ≤ 1 ms |
| `get_tree` native semantic (5k nodes) | ≤ 5 ms |
| `click` atomic, request → result | ≤ 3 ms + one frame |
| `capture_toplevel` 1080p to dmabuf | ≤ 8 ms |
| `wait_for` wake-up latency | ≤ 1 ms after condition |
| Compositor RSS, 50 windows | ≤ 150 MB |
| Agent seats supported concurrently | ≥ 64 without measurable frame-time impact when idle |

Continuous benchmarking in CI on the headless backend; regressions block merge.

---

## 15. Testing & Fuzzing (COMP-15)

- **Conformance**: run `wlcs` (Wayland Conformance Suite) against the
  headless backend in CI.
- **Protocol fuzzing**: `cargo-fuzz` harnesses on every request handler for
  both the public and agent sockets. Wayland arg parsing is untrusted input.
- **Agent protocol test suite**: a reference agent that exercises every
  request and asserts on events, results, and audit records. Doubles as the
  compat suite for future protocol versions.
- **Client compatibility matrix**: Firefox, Chromium, Electron (VS Code),
  GTK3/4 apps, Qt5/6 apps, foot/alacritty/kitty, mpv, Steam + one Proton
  game, LibreOffice, a Java app, XWayland-only app. Multi-seat behavior is
  tested per client and recorded in the compat-flag rules.
- **Sensitivity/redaction tests**: prove a `secret` surface never appears
  in any capture path lacking the capability, including via output capture
  overlap and popups.
- **Injection isolation tests**: prove human input is never delivered on an
  agent seat and vice versa; prove atomic batches abort on focus loss.
- **Soak**: 72-hour run with synthetic agents at rate limits; zero leaks,
  no frame-time drift.

---

## 16. Milestones (COMP-16)

The milestone contract — scope, ordering, owner document and exit gate for
each — is **COMP-16**, and is not restated here. Phase 1 is milestones
1–9f; Phase 2 is 10–25.

Duplicating the gates across two documents is how they drifted. This
section previously gave milestone 9 the exit gate "owner switches full
time", while COMP-16 gives milestone 9 "a bar driven by our IPC" and
makes the full-time switch part of PHASE 1 EXIT, behind 14 consecutive
days on real hardware. **COMP-16's wording governs**, and this section
carries no gates so it cannot disagree again.

---

## 17. Decisions & Open Items (this document)

Decided 2026-09-04:
- Agent seats are the default input model; per-app compat fallback to
  human-seat-with-lock (§4.1, §4.4).
- Policy enforced in-process from a compiled table; `defer` path only for
  explicitly marked requests, fail-closed (§11).
- Trusted UI is compositor-drawn, never a layer-shell client (§10).
- ~~WM mode only; no DE (§5.5).~~ *(amended C-06, 2026-09-23)* WM and DE
  modes (COMP-17); the DE userland is native Rust, pulled forward by ADR 0038
  (§5.5).
- Hyprland-style: dwindle default, master alternative, Hyprland-class
  visuals as Phase 1 stretch (§5.1).
- Config format: **KDL** with Hyprland-like block structure. hyprlang is
  not reimplemented; Hyprland-config compatibility is a non-goal (§13).
- Default sensitivity class: `normal` (settled in THREAT_MODEL §6).
- Human keystrokes are never logged by content (THREAT_MODEL §6, S-04 §2).
- GPU baseline: NVIDIA-first; explicit sync mandatory, no implicit-sync
  fallback, no assumption of direct scanout or overlay planes (F-04 §2).

Open:
1. Agent-workspace layout: no-tiling growable virtual output (proposed
   §5.1). **Blocks COMP-16 milestone 24 — must be decided before that
   milestone starts**, because no mechanized exit gate can be written
   against an undecided layout model. Confirm.
2. Vulkan in v1 or later (proposed: later).
3. Remote agents over TCP in v1 (proposed: no — also settled in
   THREAT_MODEL §6; retained here only as a compositor-side note).


---

<!-- ===== FILE: COMP-01_CORE.md ===== -->

# COMP-01 — Core Architecture, Backend & Lifecycle (Draft v0.1)

Depends on: COMPOSITOR.md (C-00), F-04. Consumed by: COMP-02..07, COMP-13,
COMP-16, A-01.

Crate: `abyss/crates/ec-abyss`. TCB. Language: Rust. Foundation: Smithay.
Event loop: `calloop`.

---

## 1. Process Model

Single compositor process. Everything that may crash without killing the
display lives outside it.

| Process | Unit | Role | Trust |
|---|---|---|---|
| `abyss` | `abyss.service` (user) | DRM, input, rendering, protocol servers, policy enforcement | TCB |
| `policyd` | `ec-policyd.service` (ADR 0070) | Policy compilation, audit store, defer path | TCB |
| `agentd` | `eclipse-agentd.service` | Agent gateway, MCP surface | semi-trusted |
| `registryd` | `eclipse-registryd.service` | AT-SPI aggregation, coordinate join, vision fallback | semi-trusted |

All are **systemd user units**. `abyss` does not `exec` them; it declares
readiness with `sd_notify(READY=1)` and the others are ordered
`After=abyss.service` with `BindsTo=` so they stop when it stops.

Rationale for keeping `abyss` small: a crash ends the session (Wayland
clients cannot survive compositor loss). Every line in this process is a
line that can take down your desktop, and it is also TCB, so it is a line
that must be reviewed by hand (F-07 §4).

---

## 2. Crate Layout (internal modules)

```
abyss/
  main.rs           argument parsing, logging, session bring-up
  state.rs          AbyssState — the single mutable root
  backend/
    drm.rs          udev + DRM/KMS, device selection (§4), hotplug
    winit.rs        nested dev backend
    headless.rs     CI backend (no GPU)
    session.rs      libseat wrapper, VT switch, device pause/resume
  render/           (COMP-02)
  outputs/          (COMP-03)
  input/            (COMP-04)
  shell/            (COMP-05) xdg, layer-shell, popups, layout
  protocols/
    standard/       (COMP-06)
    agent/          (COMP-08) — privileged socket only
    semantic/       (COMP-09)
  policy/           (COMP-11) table eval — links `ec-policy-eval` crate
  audit/            (COMP-12) emission only; store lives in `policyd`
  trusted_ui/       (COMP-10)
  ipc/              (COMP-13) human JSON-RPC socket
  xwayland/         (COMP-07)
  config/           (COMP-13) KDL parse, validate, hot-reload
```

---

## 3. State & Event Loop

- **Single-threaded core.** One `calloop` loop owns `AbyssState`; no locks
  on the hot path. Concurrency where it pays: a render thread per GPU
  (COMP-02) and blocking work (config parse, screenshot encode, audit
  serialization) on a small `rayon`-style pool, communicating by channel
  back into the loop.
- **No `Rc<RefCell<>>` graph.** State is a tree of plain structs owned by
  `AbyssState`; children are referenced by index/handle (`u64` surface
  handles per C-00 §5.2), not by pointer. This keeps borrow-checker pain
  low and makes state snapshotting (§7) trivial.
- Event sources registered on the loop: libseat, udev monitor, libinput,
  DRM device fds, Wayland display fd (public), Wayland display fd
  (privileged), `policyd` IPC socket, `registryd` IPC socket, human IPC
  socket, config inotify, timer wheel.
- **Frame scheduling** is per-output, driven by DRM page-flip completion
  (COMP-02); the loop never busy-waits.
- Hot-path budget (F-04 §4): no allocation in input delivery or policy
  check paths; both are `#[inline]`-friendly and benchmarked in `bench/`.

---

## 4. GPU / Device Selection

**Decided 2026-09-05: auto-select the best GPU; user may override.**

Deterministic ranking, applied to all DRM render-capable devices found via
udev:

1. Discrete before integrated (PCI class + `boot_vga` attribute + whether
   the device is on the CPU's root complex).
2. Larger VRAM (`drm` sysfs / device query).
3. Stable tiebreak: PCI domain:bus:device.function, ascending.

Selection is logged at startup with the full ranked list and the reason.

Override, highest precedence first:
1. `--render-device /dev/dri/renderD128` CLI flag.
2. `ECLIPSE_RENDER_DEVICE` env var (one-off testing).
3. Config: `render_device "pci:0000:01:00.0"` or a card path (COMP-13).

**Multi-GPU: the primary GPU renders, secondary outputs get a copy** (ADR 0084,
2026-11-02, clause superseded by ADR 0086-secondary-gpu-copy-default; amends the original "not supported in v1"). `misc.gpu-mode` chooses
`integrated`, `hybrid` (default) or `dedicated`. The primary GPU owns the
default dmabuf feedback, explicit sync and capture. In `integrated` and
`hybrid` it is the GPU driving a connected internal panel, then `boot_vga`,
then the ranking above; in `dedicated` it is the discrete GPU. The overrides
above pin the primary. By default (ADR 0086) the primary renders every
output and a copy goes to the scanout buffer of an output on another GPU;
`misc.secondary-compositing` opts that GPU into compositing its own outputs,
and then a frame whose surface it cannot import still falls back to the copy.
`dedicated` always copies to iGPU outputs. Client dmabuf feedback offers the
primary's formats plus a shared-format (LINEAR in practice) tranche.

**Laptops are a target** (decided 2026-09-05), scoped as:

| Class | v1 status |
|---|---|
| Single-GPU laptops (integrated only) | **Fully supported.** Same path as desktop with a different device, plus §8.5 mobile concerns. |
| Hybrid dGPU laptops (Optimus, AMD switchable) | **Supported (ADR 0084).** The primary GPU renders every screen and copies to the others (opt-in native compositing, ADR 0086). Apps run on the iGPU unless their desktop entry or `misc.discrete-gpu-apps` asks for the dGPU. Runtime hot-add of a whole GPU is not handled. |

*Original 2026-09-05 scoping, superseded by ADR 0084:* hybrid support was
to ship later as an experimental feature. To keep that from
being a rewrite, the render path is **abstracted over a device set from day
one**: no global "the GPU" singleton, buffers carry their source device,
and the renderer trait (COMP-02) takes a device handle. Implementing
cross-device sharing later then means filling in an existing seam rather
than restructuring.

Rationale: cross-device dmabuf sharing with per-vendor modifier
negotiation, per-client offload, and DRM leases is a large bug surface, and
NVIDIA Optimus — the worst case — is also our reference vendor. Paying the
architectural cost now and the implementation cost later is the cheap
ordering.

**Revisit when** single-GPU laptop support is stable and the compositor is
a daily driver.

NVIDIA specifics (F-04 §2): require `nvidia-drm.modeset=1`; refuse to start
on NVIDIA without it, with an explicit error naming the kernel parameter.
Explicit sync is mandatory; there is no implicit-sync fallback path.

### 4.1 Mobile concerns (single-GPU laptops, v1)

- **Lid switch**: via libinput; configurable action (suspend / turn off
  internal output / ignore) with the "external display connected" case
  handled separately. *(amended ADR 0108, 2026-11-12)* The compositor is the
  only lid handler: logind ignores the lid (`HandleLidSwitch*=ignore`) and only
  performs the suspend. The default, "turn off internal output", suspends
  instead when no other output is on, and when the last other output goes away
  while the lid is closed.
- **Internal panel identity**: eDP connectors are matched by connector
  name, not EDID hash, since some panels report no serial.
- **DPMS and idle**: aggressive defaults on battery; `ext_idle_notify`
  timeouts differ on AC vs battery.
- **Battery-aware behaviour**: on battery, cap agent capture stream FPS,
  reduce compositor repaint on unfocused outputs, and let the router
  (I-02) prefer cloud over local inference — a 1–2B model on battery is a
  meaningful power draw.
- **Suspend/resume**: connectors re-probed on resume; a laptop that
  suspends with an external monitor and resumes without it must not
  restore a layout referencing a missing output.
- **Touchpad**: full libinput gesture support is a COMP-04 requirement, not
  optional, once laptops are a target.
- **Keyboard backlight / brightness keys**: handled via logind, not
  directly.

---

## 5. Startup Sequence

```
1. Parse args, init logging (tracing → journald, env-filtered).
2. Acquire session via libseat. Fail → exit with diagnostic.
3. Load + validate config (COMP-13). ~~Invalid → exit at startup
   (unlike hot-reload, where the last good config is kept).~~
   *(amended ADR 0064, 2026-09-25)* Invalid → drop the rejected nodes
   (defaults apply), start, and show the errors in-session; `policy.kdl`
   errors, policy-owned keys misplaced in `abyss.kdl` and `render-device`
   still refuse to start. A refused `xwayland` setting starts with Xwayland
   off; a refused `idle` lock setting starts with auto-lock off and says so
   first.
4. Enumerate DRM devices (udev), rank, select (§4), open, set master.
5. Init renderer on the selected device (COMP-02).
6. Enumerate connectors, restore saved output layout (§7), set modes.
7. Init libinput on the seat; load keymap.
8. Create the Wayland display; bind standard globals (COMP-06).
9. Create the public socket `wayland-N`; export $WAYLAND_DISPLAY.
10. Create the privileged socket at
    $XDG_RUNTIME_DIR/eclipse/ec-agent.sock, mode 0600, owned by the
    user. Agent globals are advertised only on this socket.
11. Connect to policyd (§6). Non-blocking.
12. Open human IPC socket (COMP-13).
13. sd_notify(READY=1). Start XWayland lazily on first X11 client.
14. Run the loop.
```

Steps 3 and 4 are the two that fail on new hardware; both emit a single
actionable error rather than a backtrace.

---

## 6. Daemon Coupling & Degraded Mode

**Decided 2026-09-05: the compositor starts without `policyd` and runs in
degraded mode. No agent connection is accepted until policy is live.**

**Amended 2026-09-30 (ADR 0069, Appendix F): the agent stack is an add-on.**
The rows below apply only while the `agents` hook (ADR 0066) is on. With it
off, which is the default whenever `eclipseos-agents` is not installed, there is
nothing to degrade from. That is the normal state, and no indicator is shown.

| Condition | Behaviour |
|---|---|
| `agents` hook off | Full human desktop. No privileged socket is created and no agent or `eclipse_semantic_v1` global is advertised on any socket. abyss does not try to reach `policyd`. No "agents disabled" indicator, and the agent lifecycle methods (`get_agents` and the rest) are refused as hook-bound. The `agent-override` and `agent-attention` chords stay: the first is the trusted-UI escape (COMP-04 §6), and the second opens phrase entry and the decision queue (COMP-10 §3.10). Turning the hook off while agents are live behaves as "`agentd` dies" (below), and then the socket is removed. |
| `policyd` not yet connected | Full human desktop. Privileged socket exists but `create_agent` fails with `POLICY_UNAVAILABLE`. Trusted UI shows a persistent "agents disabled" indicator. |
| `policyd` connects, pushes signed table | Agents may connect. Indicator clears. |
| `policyd` dies while agents are live | **Fail closed for agents:** all agent seats paused (as in human override, C-00 §4.5), in-flight requests return `paused`, no new requests accepted. Human session continues untouched. Reconnect resumes. |
| `policyd` pushes an invalid/unsigned table | Rejected; previous table stays live; error surfaced in trusted UI and journal. |
| `agentd` dies | Its agents' objects are destroyed; seats and agent workspaces torn down; human session untouched. |
| `registryd` dies | `get_tree` for `atspi` sources returns `source_unavailable`; native trees unaffected; agents keep running. |

Rationale: a policy misconfiguration must not lock you out of your own
machine, and an unpoliced agent must never run. Those two requirements are
satisfiable simultaneously, so we satisfy both.

The `policyd` public key used to verify grants and tables (S-01 §6) is
received over IPC from a peer abyss has authenticated *(amended F-05,
2026-09-30)*. abyss dials `policyd`'s socket when the `agents` hook turns on,
and requires the peer to have the session user's uid (`SO_PEERCRED`) and to
be a member of the `ec-policyd.service` cgroup (ADR 0070). Only then does it accept the key.
That key is pinned for the session: a reconnect presenting a different key is
refused and surfaced in trusted UI and the journal. A process impersonating
`policyd` therefore cannot supply its own key. Agent sandboxes can reach
neither the socket nor `policyd`'s state directory. Unsandboxed code running
as the same user is outside this boundary, as it is everywhere else in S-01.
The earlier root-owned `/etc/eclipse/policyd.pub` is withdrawn, because
`policyd` is a user service that generates its issuer key per user (D-01
§3.4).

---

## 7. Session State & Crash Resilience

- **Snapshot** written to `$XDG_RUNTIME_DIR/eclipse/state` (atomic
  write-and-rename) whenever output layout, workspace set, or
  workspace↔toplevel mapping changes, coalesced to ≤1 write/second:
  output layout keyed by EDID hash + connector, workspace list, per-app
  placement history, focused workspace per output.
- On restart, layout and workspaces are restored. Clients are gone —
  Wayland has no client-survivable restart — but relaunched apps land where
  they were via the rules engine (COMP-05).
- **Panic handler**: log the panic and a state dump to journald, attempt
  `libseat` VT switch to a free console so the machine is usable, then
  abort. Never leave the GPU in modeset limbo.
- **Watchdog**: `WatchdogSec` in the unit; the loop pings each iteration.
  A wedged compositor is restarted rather than left frozen.
- Client-preserving hot restart is explicitly **out of scope** (Z-06).

---

## 8. Session Management

- VT switch: release DRM master and pause input devices on `libseat`
  disable; reacquire and restore modes on enable. Agent seats are paused
  across a VT switch and resumed after.
- Suspend/resume: DPMS off, release devices, re-probe connectors on resume
  (layout may have changed). A layout referencing an output that is gone on
  resume must degrade gracefully, not crash or blank (§4.1).
- Lid close/open on laptops per §4.1.
- Logout: `xdg_toplevel.close` to every client, 5 s grace, then terminate
  the session scope.

---

## 9. Logging & Observability (feeds X-02)

- `tracing` with structured fields; journald sink; per-module env filter.
- Every agent request logs at `debug` with `req_id`; audit is separate
  (COMP-12) and is not a log.
- Metrics counters exported over the human IPC (frame times, protocol
  request counts, policy decision latencies) for a bar or `eclipse-top`.
- `--dump-state` on the human IPC returns the full state tree as JSON for
  debugging.

---

## 10. Backends

| Backend | Use | Notes |
|---|---|---|
| `drm` | real hardware, VM (virtio-gpu) | production path |
| `winit` | nested in an existing session | milestone 1 and fast iteration |
| `headless` | CI | `wlcs` conformance, protocol tests, no GPU |

The backend is a trait; everything above it is backend-agnostic. CI runs
the full protocol and policy suites on `headless`, so most of the codebase
is testable without a GPU (F-07 §3).

---

## 11. Test Plan (into COMP-15)

- Startup on: NVIDIA (reference), Intel iGPU (override), virtio-gpu (VM),
  headless. Assert device ranking picks the 4060 Ti unaided.
- Single-GPU laptop: lid close/open with and without external display;
  suspend with external, resume without; battery vs AC idle timeouts;
  touchpad gestures.
- Hybrid laptop (ADR 0084): the panel's iGPU is chosen as primary unaided.
  The built-in panel and the dGPU's external port both light, each composited
  by its own GPU. HDMI hotplug on the dGPU, a window moved across the two, and
  an app launched on the dGPU all render. VT switch and back restores both
  devices. `integrated` leaves the dGPU unopened and `dedicated` composites
  everything on it.
- Degraded mode: start without `policyd`; assert human desktop works and
  `create_agent` fails; start `policyd`; assert agents connect.
- `policyd` kill while agents live: assert seats pause, human unaffected,
  resume on reconnect.
- Privileged socket: assert a normal client on `wayland-N` cannot bind
  agent globals; assert socket mode is 0600.
- VT switch and suspend/resume with agents active.
- Snapshot/restore of a 3-output, 9-workspace layout.
- Panic injection: assert VT switch happens and journal contains the dump.

---

## 12. Open Decisions

1. ~~Whether `abyss` should refuse to start if the config names a
   `render_device` that does not exist, or fall back to auto-selection with
   a warning. Proposed: refuse — silent fallback hides typos.~~ **Resolved by
   ADR 0033** *(amended C-08, 2026-09-23)*: an explicit `render-device` that does
   not resolve refuses to start.
2. Snapshot location: `$XDG_RUNTIME_DIR` (lost on reboot) vs
   `$XDG_STATE_HOME` (survives). Proposed: state dir for layout, runtime
   dir for volatile focus state.
3. Whether degraded mode should be visually loud (persistent banner) or
   quiet (small indicator). Proposed: small indicator; a banner trains you
   to ignore banners.
4. Watchdog interval (proposed: 10 s, ping per loop iteration).
5. ~~Lid-close default when an external display is connected (proposed:
   turn off internal output, keep session running).~~ *Resolved ADR 0108:*
   turn off the internal output and keep the session running; with no other
   output, suspend.
6. Whether battery-aware agent throttling is policy (policyd) or
   compositor-local. Proposed: compositor-local for capture FPS; router
   handles inference (I-02).


---

<!-- ===== FILE: COMP-02_RENDERING.md ===== -->

# COMP-02 — Rendering (Draft v0.1)

Depends on: COMP-01, F-04 (NVIDIA-first). Consumed by: COMP-03, COMP-05,
COMP-08 (capture), COMP-10, COMP-14.

---

## 1. Decisions

| Decision | Choice | Rationale |
|---|---|---|
| Renderer API v1 | **GLES 2/3** via Smithay `GlesRenderer` | Mature, works on all three vendors, fastest path to daily driver. Vulkan is cleaner for explicit sync but Smithay's Vulkan renderer is young; we would debug it ourselves. |
| Abstraction | **`Renderer` trait taking a device handle** | Vulkan lands later without touching call sites; also the multi-GPU seam (COMP-01 §4). |
| Blur | **Render graph designed for it now, implemented in milestone 9b** | Retrofitting blur means rewriting damage tracking. Designing for it costs a pass abstraction; not implementing it costs nothing at runtime. |
| Color | **sRGB output, linear compositing math** | HDR (Z-05) needs a linear working space; doing the math in linear now costs one shader detail and avoids a pipeline rewrite later. |
| Sync | **Explicit only** (`linux-drm-syncobj-v1`) | NVIDIA baseline (F-04 §2). No implicit-sync path is designed or maintained. |

---

## 2. Frame Pipeline

Per output, driven by DRM page-flip completion — never a timer, never a
spin.

```
page_flip_done(output)
  └─ schedule_repaint(output, deadline = next_vblank - render_estimate)
       └─ at deadline:
            1. collect damage (§3)
            2. if damage empty and no animation → skip frame entirely
            3. assign surfaces to planes (§5); try direct scanout
            4. build render graph (§4)
            5. execute passes into the output buffer
            6. submit DRM atomic commit with an out-fence
            7. send frame callbacks + presentation feedback
```

`render_estimate` is an EWMA of recent frame render times per output, so
the compositor renders as late as safely possible (lower latency), backing
off when it starts missing. Target: human input → frame submitted within
one frame (COMP-14).

Idle desktops render nothing. This is the primary reason the F-04 CPU is
adequate.

---

## 3. Damage Tracking

- Per-output damage accumulated from: client surface damage, surface
  move/resize/stacking changes, cursor movement (unless on a plane),
  animation ticks, trusted-UI updates.
- Damage is kept as a small region set (≤8 rects, merged beyond that) in
  output-local coordinates after transform/scale.
- **Age-aware buffering**: with N-buffered outputs, track per-buffer damage
  age so only the region changed since *that* buffer was last used is
  redrawn.
- **Blur invalidation rule** (the reason blur must be designed in): a
  blurred surface samples what is behind it, so damage behind a blurred
  region must be expanded to cover the blurred region plus the blur kernel
  radius. The damage subsystem therefore takes a list of "sampling
  regions" that expand damage, rather than assuming damage is local. Even
  with blur disabled, the abstraction is present and free.

---

## 4. Render Graph

A frame is a short list of passes. Passes are declared, then executed, so
the pass list can be inspected for redaction correctness (§7) and for
capture reuse (§8).

```
Pass = Clear | SurfaceTree{ layer, surfaces } | Effect{ kind, region }
     | TrustedUI | CursorFallback
```

Layer order (bottom to top): background layer-shell, bottom layer-shell,
tiled/floating toplevels in stacking order (with per-surface effects),
top layer-shell, fullscreen override, overlay layer-shell, drag icon,
cursor (if not on a plane), **TrustedUI last, always**.

*(amended C-02, 2026-09-23)* As built (`render/`, `backend/`), bottom to top:
background and bottom layer-shell; per toplevel in stacking order: blur
backdrop, shadow, glow *(C-11)*, border, surface tree (rounded mask), dim
overlay; top layer-shell; overlay layer-shell; input-method popup; cursor;
**annotation pass** (COMP-18 §1.1); region selector; **TrustedUI last,
always**. A fullscreen toplevel that owns its output is drawn above the top
layer, not above overlay. While the session is locked the lock surfaces replace
everything below TrustedUI. *(amended ADR 0129, 2026-11-19)* "Everything" includes the windows and layers: the one
exception is the compositor's own wallpaper, drawn beneath the lock surface of a locker that
asks for `eclipse_glass_v1` panes in `glass` mode, so its glass blurs the wallpaper and nothing
else. No window, layer, popup or other client content is ever drawn or sampled under lock. A translucent layer surface gets its blur
backdrop directly beneath it (§9). The drag icon is not yet drawn (code owed).

*(amended ADR 0104, 2026-11-12)* Beneath everything, the compositor draws the
wallpaper (`wallpaper.*` in `abyss.kdl`), class `public`; a background
layer-shell client still draws over it. Capture passes draw it too, bottom-most.
*(amended ADR 0129, 2026-12-04)* While the session is locked, the same element shows
`wallpaper.lock-path` when that is set (else the desktop picture): the lock screen's own
picture, under the lock's glass. Unlock brings the desktop picture back. A lock picture that
fails falls back to the desktop picture, then the colour. Nothing else changes.

Trusted UI is a pass, not a client surface, and nothing can be scheduled
after it (COMP-10, T9).

---

## 5. Planes & Direct Scanout

- **Direct scanout** when a single surface covers the output, its buffer is
  scanout-capable with a compatible modifier, no effects apply, and no
  trusted-UI or overlay content is present. Disabled the moment a prompt or
  indicator is drawn — correctness over the optimization.
- **Cursor plane** when the cursor buffer fits hardware limits; otherwise
  composited (`CursorFallback`).
- **Overlay planes** used opportunistically for video-like surfaces where
  the hardware allows.
- Per F-04 §2, **no plane availability is assumed**. Plane assignment is a
  runtime capability probe with a full-composition fallback that must meet
  frame budget on its own.

---

## 6. Buffers, Modifiers, Sync

- Client buffers: `wl_shm` and `zwp_linux_dmabuf_v1`. dmabuf is the
  expected path; shm is supported and slow.
- Modifier negotiation via `dmabuf` feedback: advertise the render device's
  supported modifiers, with scanout-capable tranches for surfaces likely to
  be scanned out.
- Allocation via GBM. Nothing vendor-specific (F-04 §2).
- **Explicit sync**: acquire/release timeline points per surface commit.
  A client that has not signalled its acquire point by the render deadline
  is skipped for that frame using its previous buffer, and logged; it never
  stalls the compositor.
- Buffers carry their source device handle (COMP-01 §4 seam).

---

## 7. Redaction (security-critical)

Surfaces whose sensitivity class exceeds the requester's authorization are
replaced during composition — not blurred, not blacked out afterwards, but
never rendered into the target buffer at all. A solid placeholder of the
surface's geometry is drawn instead.

Rules:
- Applies to capture targets (COMP-08 §5), never to the physical output the
  human is looking at.
  *(added C-24, 2026-11-05)* A window thumbnail is a pixel operation (S-05 §4)
  even when the human is its only viewer: previews, the switcher and the
  overview (COMP-05 §7.1) go through this path, and the placeholder is what
  they show. A window's live surface on the physical output is still not
  redacted.
- Redaction is decided when the pass list is built, before any GPU work,
  and the decision is recorded in the pass list so tests can assert on it
  without reading pixels.
- Popups and subsurfaces inherit their parent's class.
- A surface that is partially occluded by a `secret` surface still cannot
  leak it: redaction happens per-surface in the pass list, so occlusion
  culling never "sees through" a redacted surface.
- Content hash (COMP-08 §5) is computed after redaction.
- Redaction operates at two granularities. A **surface** whose class
  exceeds authorization is replaced wholesale. A **node** classified
  `secret` inside a surface that is not (S-05 §4) produces a redaction
  rectangle in the surface's local coordinates, transformed with the
  surface and clipped to it, filled with a solid placeholder before the
  surface is composited into the capture target.
- Node rectangles come from the semantic tree and are therefore only as
  accurate as the tree. If the tree for a surface is stale (`generation`
  older than the surface's current generation) or absent while a `secret`
  node is known to exist, the **whole surface** is redacted. Fail closed at
  the surface level rather than trusting a stale rectangle.
- Both decisions are recorded in the pass list (rule above) with the
  rectangle list, so tests assert on geometry without reading pixels.

Test requirement (COMP-15): for every capture path, prove a `secret`
surface never contributes a pixel without `capture.secret`.

---

## 8. Capture Rendering

- `capture_toplevel`: renders one surface tree (plus its popups) to an
  offscreen target at requested scale/format, without neighbours,
  background, decorations, or cursor unless asked. Reuses the pass
  builder, not the output pipeline.
- `capture_output` / `capture_region`: full pass list into an offscreen
  target with redaction applied.
  *(added C-24, 2026-11-05)* The pass list includes titlebars (COMP-05 §7.1).
  A window redacted wholesale has its titlebar redacted with it, so its title
  and icon never reach the target. The window menu, switcher, overview and
  previews are never in a capture pass list.
- **On-demand only for offscreen (virtual) outputs**: an agent workspace on
  a virtual output renders when captured or when a client needs a frame
  callback, not every vblank. Otherwise 64 agent seats would each cost a
  render loop (COMP-14 target).
- `stream`: damage-driven, capped by the grant's FPS quota; a stream with
  no damage emits nothing rather than duplicate frames.
- Format conversion (RGBA/BGRA/NV12) and scaling happen on GPU in the same
  pass to avoid a CPU readback where possible; dmabuf export preferred over
  shm.

---

## 9. Effects (milestone 9b)

~~All optional, all off by default until 9b, all designed for now:~~
*(amended C-01, 2026-09-23)* All optional and all built (9b is at parity).
Defaults (`config/schema.rs`): **blur on** (`decoration.blur`, size 8,
~~2~~ *(C-14)* 4 passes), **rounding 13**, border 2; shadows, glow and dim-inactive
off, ~~animations off~~ *(C-18)* animations on (`preset "smooth"`); active and
inactive opacity 1.0.

| Effect | Implementation | Cost note |
|---|---|---|
| Rounded corners | Fragment-shader mask in the surface pass | Negligible; disables direct scanout for that surface |
| Borders | Quad pass around surface geometry. *(C-15)* In `glass` mode a tiled or floating window's border is a glass bezel instead: its backdrop grows by `border-size` (radius rounding + border), the painted ring is skipped, the lens bends only inside the ring, the hairline takes the border colour (following the focus crossfade) and a faint seam marks where glass meets content. An opaque window gets a ring-only backdrop; fullscreen and rotated outputs keep the painted border (a `de` maximized window wears the bezel like a lone tile, C-24 as amended) | Negligible; a bezel on an opaque window costs a ring-only blur and damages only the four ring strips |
| Shadows | ~~Pre-blurred nine-slice texture~~ *(C-11)* SDF pixel shader over the bordered rect grown by `range`; drawn only outside it, so a translucent window is not darkened by its own shadow. *(C-14)* Two gaussian layers — a tight contact shadow and a wide ambient one — dropped downward by ≈0.3·`range`, still excluded under the unshifted rect; deeper and wider on the focused window, following the border's focus crossfade | Cheap; expands damage (grown downward by the drop) |
| Glow *(added C-11)* | The shadow's ~~pixel shader~~ *(C-14)* original single-ring pixel shader (not the dropped two-layer one), tinted with the window's border colour (following its focus crossfade) and scaled by `strength`; reaches a fixed 24 logical px, drawn only outside the bordered rect, below the border and surface; `active` / `inactive` gate it per focus state | Cheap; expands damage |
| Dim inactive | Colour multiply in the surface pass | Negligible |
| Blur | Dual-Kawase downsample/upsample, N passes on the region behind translucent surfaces | Expensive; expands damage by kernel radius; disables direct scanout; skipped entirely when the blurred surface is opaque |
| Animations | ~~Interpolated geometry~~ *(C-18)* Per-event transitions (offset, scale, alpha; add-on transition shaders, ADR 0073) driven by the frame clock; leaving and closing windows drawn as ghosts | Forces repaint while running; must not extend past the animation; idle keeps direct scanout |

*(added C-01, 2026-09-23)* Blur applies only behind a translucent surface.
A toplevel is translucent when its alpha (`active-opacity` /
`inactive-opacity`, or an `opacity` rule) is below 1.0 *(C-14)* **or** its
surfaces' opaque region leaves part of its geometry uncovered (ignoring the
corners the rounding mask hides); a buffer without an alpha channel counts
as fully opaque. Content is never faded to obtain glass, *(C-21)* except
within a user-written `translucent-region` rule's strip (COMP-05 §4): for a
client that submits opaque buffers, the top `top` logical px draw at the rule's
alpha with the window's blur mode behind them, overriding the client's opaque
region and an empty `ext_background_effect_v1` area for that strip only. *(C-23)*
A keyed strip (a rule with `key=`, or a client strip over `set_client_strips`)
fades no content: only pixels exactly equal to a declared key colour take that
key's alpha, so text and icons stay opaque. Keys apply inside the declared region
(the strip, the whole window while the client reports a browser-owned page, or
everywhere for a key flagged so) and over the client's popups. A `blur`
rule (COMP-05 §4) overrides the global switch for that window but never blurs an
opaque one. Layer-shell surfaces get a backdrop wherever their opaque region
leaves glass. Rounding applies to that backdrop: `decoration.rounding` by
default; a layer anchored to three edges or to an opposite pair stays square,
unless it holds a positive exclusive zone (the bar), which uses
`bar.rounding`. The COMP-14 §6 shedding order is unchanged.
*(amended ADR 0127, 2026-11-19)* `eclipse_glass_v1` version 2 adds `set_clip`: a pane flagged `clipped` keeps its whole outline for shape, radius and rim but is drawn only inside the surface's clip rectangle, so a pane cut by a scroll viewport ends in a straight, unrounded cut.
*(amended ADR 0130, 2026-11-25)* `eclipse_glass_v1` version 3 adds `set_joins`: records `{a, b, radius}` (pane indices, join radius in logical px, capped at 64) that ask the compositor to draw touching panes as one shape. A shape is drawn as a smooth union of its members' rounded boxes, so a concave fillet and a single outline follow from the distance field; each fragment takes bend, bezel, strength and rim from its nearest member. Joins chain, `set_panes` clears pending joins, and they are double-buffered with the panes. Limits: at most 64 joins per surface and 16 panes per shape (the 16 lowest indices keep the shape; the rest draw alone). A join between panes that do not touch, a clipped pane or a cell pane is ignored. An out-of-range or self join is `bad_join`; more than 64 is `too_many_joins`. Unjoined panes render exactly as before, and a compositor below version 3 draws joined panes apart.

*(amended ADR 0141, 2026-12-16)* `eclipse_lens_v1` (new, version 1; `eclipse_lens_manager_v1` is its global, bound by the same shell allow-list as `eclipse_glass_v1`) gives a layer surface whose glass is a lens (a shaped layer, or a thin sheet) its own `set_bevel_scale(scale)`, the same clamp (0.0..=4.0, non-finite 1.0), double-buffered on `wl_surface.commit`, default 1.0. It sits beside `ext_background_effect_v1`, which carries no field to extend.
*(amended ADR 0141, 2026-12-16)* `eclipse_glass_v1` version 4 adds `set_bevel_scale(scale)`, a fixed-point multiplier clamped to 0.0..=4.0 (non-finite is 1.0). It scales the lens bevel band of this surface's panes that take the global `decoration.blur.glass.lens.bevel`; 0.0 is a flat edge (no band, no bend). Refraction, rim and dispersion stay global, and the existing lens caps apply after the scale. It is double-buffered with the panes, persists across `set_panes`, and defaults to 1.0, so a client that never sends it, or binds below version 4, is drawn as before.

*(added C-13, 2026-09-27)* Blur has a **mode**, `decoration.blur.mode`:
`off | blur | frost | glass`, default `blur`. All three drawing modes share
the dual-Kawase backdrop above and differ only in the shader that draws it
under the surface: `blur` is the rounded mask alone; `frost` adds a tint
(`decoration.blur.frost.tint`) and fine grain; `glass` ("Liquid Glass")
refracts the backdrop through a rounded-box SDF bevel — ~~the bevel band
refracts the *unblurred* backdrop (level 0 of the chain, kept per glass
surface only) and fades into the blurred backdrop across the interior~~
*(C-14)* the bevel bends the *blurred* backdrop only, a gentle roll-off
confined to the bevel with the interior undistorted — with
chromatic dispersion in the bevel band (default 0) and a specular rim
(`decoration.blur.glass` tunables). *(C-14)* Glass also applies vibrancy
(saturation ≈1.7 about Rec.709 luma, soft luminance compression, a
near-neutral smoke), a near-white hairline rim of ≈1.25 physical px with a
top-left and a weaker bottom-right lobe, and ±0.5/255 dither against banding. *(C-25)* Glass and frost backdrops adapt their tint to the blurred backdrop's mean luminance, measured on the GPU and never read back (`decoration.blur.adaptive`, ADR 0092). `off` draws no backdrop and expands no damage. Every rule in
this section — translucent-only, layer opaque regions, rounding, direct
scanout, COMP-14 §6 shedding (which sheds every mode) — applies to all
modes alike. Where glass samples beyond the kernel footprint, the §3
damage expansion grows by its maximum refraction offset.
`decoration.blur.enabled` is kept as a legacy alias (`false` ⇒ `off`,
`true` ⇒ `blur`) and rewritten by `ec-ctl config migrate`.

~~Animations are geometry-only in v1.~~ *(C-18)* Animations are render-only:
the shell maps at target geometry and the transition exists only in the
composited frame (ADR 0073); ghosts of leaving or closed windows are never
listed, hit-tested or captured, and `capture.rs` never reads animation state.
**They must not affect what an agent
sees**: `scene`/`get_tree` geometry reports the *target* geometry, not the
interpolated one, so an agent never clicks where a window was mid-flight.
This is the single most important interaction between effects and the agent
protocol.

*(2026-12-29, owner ruling)* `window-open` also offers `rise` and `drop` (from
off the bottom or top edge) and `window-close` offers `swipe-down` and
`swipe-up`. Prompts have their own events, `prompt-open` (default `rise`,
spring) and `prompt-close` (default `swipe-down`, calm), which cover the OS's
prompt windows and the compositor-drawn prompts (COMP-10 §5).

---

## 10. Performance Targets (restated from COMP-14, measured on F-04 hw)

| Metric | Target |
|---|---|
| Idle desktop, 3 outputs | 0 frames rendered |
| Frame time, typical desktop, no effects | ≤1 ms CPU, ≤2 ms GPU |
| Frame time with blur on one surface | ≤4 ms GPU |
| `capture_toplevel` 1080p → dmabuf | ≤8 ms |
| Direct scanout hit rate, fullscreen video | >95% of frames |
| Missed-frame rate, 144 Hz, typical load | <0.1% |

Benchmarks live in `bench/` and gate CI on regression (F-07 §3).

---

## 11. Test Plan (into COMP-15)

- Damage correctness: property test that rendering only damaged regions
  produces the same buffer as a full redraw (headless, pixel compare).
- Blur damage expansion: assert damage behind a blurred surface expands
  correctly; assert no expansion when blur is off.
- Redaction: §7 test requirement; assert on pass lists *and* pixels.
- Explicit sync: client that never signals its fence must not stall the
  compositor; assert frame continues with the previous buffer.
- Scanout: assert fallback path meets frame budget with planes disabled.
- Animation/agent interaction: assert `get_tree` geometry equals target
  geometry during an animation. *(C-18)* Assert ghosts are neither listed
  nor hit-tested, and that an idle output renders no frames.
- Vendor matrix: NVIDIA (reference), Intel iGPU, virtio-gpu.

---

## 12. Open Decisions

1. Number of output buffers (2 vs 3). Proposed: 3 with age-aware damage,
   2 on low-memory systems.
2. Blur algorithm: dual-Kawase (proposed) vs Gaussian separable.
3. Whether shm clients get a fast path or are simply accepted as slow.
   Proposed: accepted as slow; no optimization effort in v1.
4. Vulkan renderer timing (Z-08). Revisit when GLES limits are measured,
   not before.


---

<!-- ===== FILE: COMP-03_OUTPUTS.md ===== -->

# COMP-03 — Outputs (Draft v0.1)

Depends on: COMP-01, COMP-02. Consumed by: COMP-05, COMP-08, COMP-13.

---

## 1. Model

An **output** is a rectangle in the global logical coordinate space with a
scale, transform, and refresh rate. Physical outputs map to DRM connectors;
virtual outputs have no connector and may never be scanned out.

```
Output {
  id: u32, name: String,             // "DP-1", "virtual-1"
  kind: Physical{connector, edid_hash} | Virtual,
  position: (i32, i32),              // global logical
  mode: {w, h, refresh_mhz},
  scale: f64,                        // fractional allowed
  transform: Normal|90|180|270|Flipped*,
  vrr: bool, enabled: bool,
  visible: Inset{t,r,b,l},           // B-06; zero = the whole mode
  owner: Principal,                  // human, or agent:<id> for virtual
}
```

Global space is in **logical pixels**. Every geometry an agent sees
(COMP-08 §3) is in this space; per-output scale converts to physical.

### 1.1 Visible region *(added B-06, 2026-09-10)*

`visible` insets the region of the output that is actually used, for overscan
compensation on displays that crop — televisions above all. It is persisted in
`outputs.kdl` alongside mode, position, scale, transform, enabled and vrr,
under the same output identity scheme, and it is exposed in the settings GUI as
a screen-edges selector (COMP-17).

**Scale and pad; nothing is ever cropped.** The scene is scaled down into the
inset rectangle and the margins are left black. Every pixel the user would have
seen is still on screen, smaller — which is the point on a television, where
the alternative is silently losing the edges of what the compositor drew.

*(Amended 2026-09-11. B-06 as first written specified letterbox — composite into
the inset and lose what falls outside — with scale-to-fit as an opt-in. The
implementation chose scale-and-pad instead and is the better answer for the
hardware this exists for. The spec is corrected to match the code; the cost
below is the price, and it is accepted deliberately rather than discovered.)*

**Cost: scale-and-pad requires a GLES pass**, because NVIDIA primary planes
cannot scale, so **an output with a non-zero inset cannot take direct scanout**
(COMP-02). An output at zero inset is unaffected and the default frame path is
unchanged. This is inherent to not cropping, not a defect.

**Driver first where it exists.** Where the DRM connector exposes `underscan`,
`underscan hborder` and `underscan vborder`, those may be used instead and cost
nothing. On the reference hardware they are absent — `underscan_probe` confirms
nvidia-open exposes none of the three — so the compositor path above is the one
that runs.

**`visible` changes the output's logical geometry, not merely its rendering.**
It is a COMP-03 property and not a COMP-02 one. It must flow into layer-shell
exclusive zones, window placement (COMP-05), pointer clamping and cursor
confinement (COMP-04 §6), fullscreen sizing — a fullscreen window fills the
visible region, never the raw mode — and capture region geometry (COMP-02 §7).
An implementation that insets only the render path produces windows placed
off-screen and a cursor that walks into the black.

**Calibration is compositor-drawn, not a layer-shell client.** The overlay the
user drags the edges with grabs the seat and paints in the very coordinate
space it is remapping; a client cannot reliably draw a region whose
logical-to-physical mapping is changing underneath it, and it cannot hold the
seat.

> **VERIFY — the conclusion is right, the stated reason may not be.** The
> implementation note justifies this as "trusted UI has to be". Calibration is
> not a security surface: no authority is granted by dragging a screen edge, so
> COMP-10's anti-spoofing requirements do not apply and it should not be
> counted as a COMP-10 §3 surface. The seat grab and the coordinate-space
> argument are sufficient on their own. Worth settling, so a later reader does
> not infer that any compositor-drawn overlay is therefore trusted UI.

**Persistence is per panel, keyed by EDID identity** (§2), with hand-written
configuration winning over saved calibration state.

---

## 2. Identity & Persistence

- Physical outputs are identified by `hash(EDID manufacturer + model +
  serial)` plus connector name as a fallback when EDID is absent or
  duplicated (cheap monitors and some eDP panels report no serial —
  COMP-01 §4.1).
- Layout is persisted per *output set*: the saved configuration is keyed by
  the sorted set of present output identities, so docking, undocking, and
  moving between desks each restore their own layout without manual
  reconfiguration.
- Persistence lives in `$XDG_STATE_HOME/eclipse/outputs.kdl`, written
  atomically, coalesced to ≤1 write/s.

---

## 3. Hotplug

```
udev event → re-probe connectors → diff against current set
  ├─ added:   look up saved layout for the new set; if none, place to the
  │           right of the rightmost output at its preferred mode
  ├─ removed: move its workspaces to the fallback output (§5); never
  │           destroy a workspace because a monitor was unplugged
  └─ changed: re-apply mode/scale; a change to an output's logical width
              shifts the outputs to its right by the difference, so no gap
              opens or closes unevenly (rotating and rotating back restores
              the layout)
```

The layout is kept normalized: after any change the bounding box of the
enabled outputs starts at (0,0), and a gap along an axis (no output covering
it) is closed. A layout containing a hand-written `position` is left as
written.

All layout changes are applied in a **single atomic DRM commit** where
possible so the desktop does not flash through intermediate states.

A resume-with-different-outputs case (laptop suspended docked, resumed
undocked) is the same code path as hotplug, run once at resume.

---

## 4. Configuration

Declarative in KDL (COMP-13), matched by identity or glob:

```kdl
output "DP-1" {
  mode "2560x1440@144"
  position 0 0
  scale 1.0
  vrr true
}
output "eDP-*" {
  scale 1.5
  lid-close "off"        // off | suspend | ignore
}
```

Runtime changes via:
- `wlr-output-management` (so existing tools like `wdisplays`,
  `kanshi` work), and
- the human IPC (COMP-13).

Both are the same code path; the config file is canonical and runtime
changes are persisted back to `outputs.kdl`, not to the user's config.

Invalid configurations (mode not supported, outputs overlapping, all
outputs disabled) are rejected with the previous layout retained. **The
compositor never leaves the human with no enabled output**; disabling the
last one is refused. When the last enabled output disappears (unplugged, or
all that remain were disabled) or the session resumes with none enabled, the
internal panel, else any connected physical output, is enabled whatever the
saved or configured enablement says. Only physical outputs count while any
physical output exists; the virtual output (§5) does not.

---

## 5. Fallback Output

There is always exactly one *fallback output*: the primary physical output
if any is enabled, else a virtual output created automatically. Workspaces
whose output disappears move here rather than being destroyed. This
guarantees no window is ever unreachable, which matters more when agents
are creating workspaces the human may not be watching.

---

## 6. Virtual Outputs

Created by agents with `output.virtual` (S-01 §2.5) or by the human for
testing/headless work.

- Arbitrary size, including sizes no monitor supports; **growable** at
  runtime (`resize_virtual_output`) — this is what makes the untiled agent
  workspace layout work (COMPOSITOR §5.1).
- Never scanned out. Rendered **on demand only** (COMP-02 §8): when
  captured, or when a client on it needs a frame callback. An idle agent
  workspace costs nothing.
- Clients cannot distinguish a virtual output from a physical one.
- Quota per agent (default 2, grant-configurable). Counted against the
  agent, released on agent exit.
- Not shown in the human's output list or workspace switcher unless the
  human asks (`ec-ctl outputs --all`).
- A virtual output may be *promoted* to visible: mirrored into a floating
  window on a physical output so the human can watch an agent work. This is
  a human-initiated action only.

---

## 7. Power Management

- DPMS per output, driven by `ext_idle_notify_v1` timeouts.
- Timeouts differ on AC vs battery (COMP-01 §4.1).
- `zwp_idle_inhibit` honoured for clients; agents need `idle.inhibit`
  (S-01 §2.5) and cannot hold it silently — the trusted-UI indicator shows
  when an agent is preventing sleep.
- Agent activity does **not** by itself inhibit idle. An agent working on a
  virtual output while the human is away should let the screens sleep;
  virtual outputs are unaffected by DPMS since they are never scanned out.
- `wlr-output-power-management` supported for external tools.

---

## 8. VRR

Per-output toggle. Enabled: the compositor commits frames as they are
ready within the panel's range. Interaction with the agent path: VRR is
disabled while a capture stream is active on that output, because variable
timing makes stream FPS quotas meaningless.

---

## 9. Test Plan (into COMP-15)

- Hotplug add/remove/change with 1, 2, 3 outputs; assert single atomic
  commit and no workspace loss.
- Output-set keyed layouts: dock/undock cycle restores both layouts.
- Refuse to disable the last output.
- EDID-less panel identified by connector name.
- Virtual output: create, grow, capture, destroy; assert zero frames
  rendered while idle and uncaptured.
- Quota enforcement on `output.virtual`.
- Suspend docked → resume undocked.
- Fractional scale 1.25/1.5/1.75 with a mix of scale-aware and legacy
  clients.

---

## 10. Open Decisions

1. Default placement for a newly attached output (proposed: right of
   rightmost, preferred mode).
2. Whether runtime changes persist automatically (proposed: yes, to
   `outputs.kdl`, separate from the user's config file).
3. Mirroring/clone mode in v1 (proposed: yes, simple duplicate; needed for
   presentations).
4. Maximum virtual output dimensions (proposed: 16384² clamped by renderer
   limits).


---

<!-- ===== FILE: COMP-04_INPUT_SEATS.md ===== -->

# COMP-04 — Input & Seats (Draft v0.1)

Depends on: COMP-01, THREAT_MODEL, S-01. Consumed by: COMP-05, COMP-08,
COMP-10.

The subsystem where the agent-native design most departs from every other
compositor. Read C-00 §4 first; this is the detail.

---

## 1. Seat Model

| Seat | Devices | Focus | Created |
|---|---|---|---|
| `seat0` (human) | all libinput devices | independent | at startup, always exists |
| `agent-<id>` | virtual keyboard, pointer, optional touch | independent | on `get_seat`, destroyed with the agent |

Consequences:
- An agent types into window B while the human types into window A. Neither
  sees the other's events.
- Each seat has its own keyboard focus, pointer focus, keymap, and
  modifier state.
- `wl_seat` capability advertisement differs per seat (agent seats
  advertise keyboard+pointer, touch only if granted).

**Human input is never synthesized and never logged by content**
(THREAT_MODEL §6). Synthetic events exist only on agent seats.

---

## 2. Human Input Path

```
libinput event → session filter (paused during VT switch)
  → compositor bindings (§5) → focus resolution → client delivery
```

- Devices: keyboard, pointer, touchpad, touchscreen, tablet, switch (lid).
- Per-device config (COMP-13): accel profile and speed, natural scroll,
  tap-to-click, tap-and-drag, disable-while-typing, click method, scroll
  method, calibration.
  *(amended C-03, 2026-09-23; built 2026-09-30)* Global keys under
  `input { }` (`accel-profile`, `accel-speed`, `scroll-method`, and
  `touchpad { natural-scroll; tap-to-click; tap-and-drag; dwt;
  click-method; scroll-method }`) apply to every libinput device that
  supports them. A `device "<libinput name>" { }` block overrides them key
  by key for that device; `calibration` (six floats) is accepted only
  inside a device block.
- **Touchpad gestures are required, not optional** (laptops are a target,
  COMP-01 §4.1): 3/4-finger swipe and pinch, delivered to
  `zwp_pointer_gestures` for clients and bindable for compositor actions
  (workspace switch, overview).
  *(amended C-03, 2026-09-23)* Only **swipe** is bindable:
  `gesture "swipe" 3|4 "left"|"right"|"up"|"down" { action }`; defaults are
  3-finger left → `workspace-next`, right → `workspace-prev`. A bound finger
  count belongs to the compositor for the whole swipe, claimed at begin; the
  direction is decided at end past a 100 px threshold. Unbound swipes, pinch
  and hold pass through to clients over `zwp_pointer_gestures`. Fails closed:
  under the session lock no gesture reaches a client or runs an action; an
  active region selector claims every swipe and drops pinch and hold.
  *(amended C-12, 2026-09-24)* A touchpad **drag** is bindable too:
  `gesture "drag" 2|3|4 "<modifiers>" { move-window; }`, default
  `gesture "drag" 2 "Super" { move-window; }`, at least one modifier
  required, `{ none; }` to switch a finger count off. With exactly those
  modifiers held when the gesture begins, over a draggable window, the whole
  gesture moves that window (the Radiant tile drag, or a floating move) and
  none of it reaches the client; otherwise it is the client's whole. Two
  fingers are taken from finger scroll, three and four from swipe. A finger
  count cannot be both swiped and dragged; the config refuses the second.
  The session lock blocks and cancels it (ADR 0059).
- *(added C-03, 2026-09-23)* Touchscreen and tablet tools map absolute
  coordinates onto the output under the pointer, else the focused output,
  corrected for overscan (COMP-03 §1.1). Touch is delivered as `wl_touch`,
  tablets over `zwp_tablet_v2`. The lid switch drives COMP-01 lid handling;
  the tablet-mode switch is logged only.
- Keymap via xkbcommon; per-seat layout; runtime switch; layout-per-window
  optional.
- `pointer_constraints` + `relative_pointer` for games and CAD.
- `keyboard_shortcuts_inhibit` honoured, **except** the reserved chord
  (§6) which no client may inhibit.

Latency: input is processed at arrival and triggers a repaint schedule; it
never waits for the next frame to be *read*. Target ≤1 frame to submission
(COMP-14).

---

## 3. Agent Input Path

```
eclipse_agent_seat_v1 request
  → enforcement order (COMP-08 §10)
  → synthetic event on the agent's seat
  → focus resolution on that seat → client delivery
  → audit record with req_id (COMP-12)
```

Primitives per COMP-08 §4. Notes on the ones with real complexity:

**`text`** — preference order:
1. `text_input_v3` commit to the focused text field, if the client bound
   it. Correct for IMEs, non-Latin scripts, emoji, and long strings.
2. `keysym` sequence synthesized against the seat's keymap, temporarily
   remapping unused keycodes for characters the layout cannot produce.
3. Fail with `unsupported`; the agent may fall back to clipboard paste if
   granted (COMP-08 §12.1).

The path used is reported in `result.detail` so agents can adapt.

**Modifier state** is per seat and explicitly tracked; an agent that
presses Shift and never releases it does not affect the human, and its own
stuck modifier is cleared when its atomic batch ends or its seat is
destroyed.

**Rate limiting** per grant constraints (S-01 §4), enforced before
execution; excess returns `rate_limited` with `retry_after_ms`.

---

## 4. Atomic Batches

`begin_atomic` … `commit_atomic` (COMP-08 §4).

Guarantees:
- All queued events are delivered within `max_frames` frames.
- No human input to the *target surface* is interleaved: human events for
  that surface are queued and delivered after the batch completes.
- No focus change on the agent's seat occurs mid-batch.
- If the target surface is destroyed, unmapped, or loses agent focus, the
  entire batch is discarded and `focus_lost` is returned. **Nothing is
  partially applied.**
- Batches have a hard timeout (`max_frames`, default 4); exceeding it
  aborts.

This is the mechanism that makes multi-step interactions reliable in the
presence of a human using the machine at the same time.

---

## 5. Compositor Bindings

- Bindings are evaluated before client delivery, per seat. Agent seats have
  **no** bindings — an agent cannot trigger a workspace switch by pressing
  Super, only by calling the workspace API. This prevents an injected
  keystroke sequence from driving the compositor.
- Configurable in KDL (COMP-13) with modifiers, keysyms, and mouse
  bindings; `bindsym`-style with a dispatcher name and arguments.
- Repeat/hold bindings supported (e.g. hold to show overview).

---

## 6. Human Override (safety-critical)

Reserved chord, default `Super+Escape`, configurable but **not
disableable**.

- Evaluated in the input path **before** any client delivery, binding
  lookup, or inhibitor check. No client, no agent, no config can intercept
  it.
- Effect: all agent seats are paused immediately; in-flight atomic batches
  abort; new agent requests return `paused`; the emergency panel opens
  (COMP-10).
- Resume is explicit, from the panel, on the human seat only.
- Pressing it when no agents are running still opens the panel, so the
  muscle memory is reliable.

Second reserved chord, `Super+Shift+Escape`: pause **and** terminate all
agent processes via `policyd`. For when pausing is not enough.

---

## 7. Focus Arbitration

| Case | Rule |
|---|---|
| Human focus | Follows the human seat only. **Default: focus-follows-mouse**; click-to-focus configurable. Agents cannot change it without `seat.focus.human` (prompt-class). |
| Agent focus | Set explicitly per agent seat via `focus`; scoped to what the agent may see (S-01 §3). |
| `xdg_activation` | A client requesting activation gets it only if the requesting principal may focus the target; agent-launched clients cannot steal human focus. |
| Compat lock | For apps flagged as multi-seat-broken (§8), the agent takes an exclusive lock on the toplevel; human input to that surface is **queued, not dropped**, and delivered on release. Trusted UI shows an indicator. Lock has a timeout. |
| Overlap | Two agents focusing the same surface is allowed; their input is still separated by seat. Generation checks make conflicting actions fail cleanly (COMP §0.5). |

---

## 8. Multi-Seat Compatibility

Known risk (C-00 §4.1): some clients assume one seat. Handling:

- A per-app compat flag in the rules engine (COMP-05): `seat-compat
  "multi" | "lock"`. Default `multi`.
- The compat matrix (COMP-15) tests each client in the matrix with a second
  seat and records the correct flag; results ship as default rules.
- Detection heuristics for the unlisted case: a client that never binds the
  second `wl_seat`, or that crashes/misroutes on a second seat's focus, is
  logged so the flag can be set. No automatic switching — silent behaviour
  changes are worse than a known-bad interaction.
- XWayland clients are **always** `lock`: X11 has a single input model and
  cannot represent a second seat (COMP-07).

---

## 9. Test Plan (into COMP-15)

- Isolation: human keystrokes never appear on an agent seat and vice
  versa; property-tested under load.
- Atomic batch: abort on target close mid-batch; assert nothing applied;
  assert queued human input delivered after.
- Override chord: works while a client holds a shortcuts inhibitor, while
  fullscreen, while an agent floods input, and while a modal prompt is up.
- Stuck modifier: agent presses and holds Shift, is killed; assert human
  seat unaffected and agent modifier state cleared.
- Rate limits: assert `rate_limited` before any event is delivered.
- Text path: assert IME path used where supported, keysym fallback
  otherwise, correct result for non-Latin and emoji.
- Compat lock: human input queued and delivered in order.
- Touchpad gestures on the laptop test config.

---

## 10. Open Decisions

1. ~~Default focus model~~ — **decided 2026-09-05: focus-follows-mouse**,
   click-to-focus configurable.
2. Whether agent seats should advertise touch by default (proposed: no).
3. Compat-lock default timeout (proposed: 2 s, grant-overridable).
4. Whether a second reserved chord for kill-all is worth the muscle-memory
   cost (proposed: yes, §6).


---

<!-- ===== FILE: COMP-05_WINDOW_MANAGEMENT.md ===== -->

# COMP-05 — Window Management (Draft v0.1)

Depends on: COMP-01..04. Consumed by: COMP-08, COMP-13, P-02.

---

## 1. Toplevel Identity

Every mapped toplevel (xdg or XWayland) gets a **handle**: `u64`, assigned
on map, never reused within a session. This is the only identifier agents
ever use; pids and titles change, handles do not.

```
Toplevel {
  handle, app_id, title, pid, cgroup,
  launching_principal,               // §6
  workspace, output, geometry, scale,
  states: {focused_by[], minimized, maximized, fullscreen, floating,
           urgent, sticky},           // maximized: false outside `mode "de"` (C-20, C-24)
  sensitivity: public|normal|secret,     // S-05, default normal
  app_trust: trusted|standard|untrusted,  // S-05
  semantic: none|atspi|native,
  seat_compat: multi|lock,                // COMP-04 §8
  irreversible_capable: bool,             // S-06 §3.3; from rules, default
                                          // true for browsers, mail clients,
                                          // terminals, file managers, and any
                                          // app with a matching irreversible rule
  class_source: u8,                       // which rule produced sensitivity
                                          // (audit/debug only)
  parent, popups[],
  generation,                             // P-01 §4
}
```

`generation` bumps on geometry, state, or structural change — the value
agents check against (COMP §0.5).

---

## 2. Workspaces

- Dynamic, per output. Created on demand, destroyed when empty unless
  named or pinned.
- Every workspace has an **owner principal**: `human` or `agent:<id>`.
- Human workspaces are in the switcher and on physical outputs.
- Agent workspaces default to a virtual output (COMP-03 §6), are hidden
  from the human switcher, and are listed only via `ec-ctl` or the
  agent activity panel (COMP-10).
- A workspace whose output disappears moves to the fallback output
  (COMP-03 §5). Workspaces are never destroyed by hardware changes.
- Named workspaces persist in the session snapshot (COMP-01 §7).
- *(added C-24, 2026-11-05)* As built, each output has a fixed ten human
  workspaces (`workspace <1..10>`), not dynamic ones. Under `mode "de"` these
  are the desktops: the pager and desktop grid (§7.1) lay out the same ten (the
  taskbar's pager draws only the occupied desktops and the active one), and
  no second model exists. Agent workspaces stay out of the pager, grid,
  switcher and overview.

---

## 3. Layout

Layout is a trait; two implementations plus floating in v1.
*(amended C-10, 2026-09-24)* Three: radiant (default), dwindle, master.

### 3.1 Human workspaces — Hyprland-style
- **dwindle** (default): binary split, each new window splits the focused
  one; split direction follows the larger dimension unless forced.
  *(amended C-10, 2026-09-24)* No longer the default; kept as **Dwindle
  Classic**, computed from the in-order window sequence (window i halves
  the remaining area along its longer side), ignoring weights. The default
  is **radiant**. Under radiant a new window still splits the focused one
  along its larger dimension, but the tree is n-ary and weighted: a split
  holds any number of children along one axis, each with a weight, and a
  child's share of the axis is its weight over the sum. A split with one
  child collapses; a child split on its parent's axis is flattened into it,
  so three columns are three siblings, not a nested pair. Per-window
  **priority** is the window's weight, 1..9, raised and lowered by
  `priority-up` / `priority-down` (default Super+Shift+Up/Down); 1,1,2 gives
  1/4, 1/4, 2/4. Dragging a tiled window keeps its tile reserved and drops
  it by the dragged window's position: the landing spot is whichever
  candidate drop (a side of another tile, which splits that tile on that
  side; another tile's centre, which swaps the two; an edge of the tiling
  area, which adds a full-height column or full-width row; or back home)
  has its result rect centred nearest the dragged window's centre, with
  hysteresis so the target does not flicker. An edge is aimed at by
  overhanging it, through a strip `drop-edge-band` wide. With its centre off
  the output the window goes back home. A floating window tiles on drop only
  with Super held. While dragging, the compositor draws the tile outlines,
  edge strips and a ghost of the landing rect, and the drop is exactly that
  ghost (`drop-guides`, `drop-guide-color`, `drop-edge-band`). ADR 0058.
- **master**: one master area plus a stack; master count and ratio
  adjustable.
- **floating layer** above the tiled layer, per-window togglable.
  *(added 2026-11-03)* A tiled window's configure carries `xdg_toplevel`
  `TiledLeft/Right/Top/Bottom`; a floating or fullscreen window's does not.
  Without them clients such as foot treat a tile as floating and snap its
  size to whole cells, leaving it up to a cell short of its neighbour.
- Gaps (inner/outer), border width, per-workspace layout override.
- Resize by keyboard (adjust split ratio) and mouse (drag borders).
  *(amended C-10, 2026-09-24)* Under radiant a tiled window has a weight,
  not a split ratio: resize (keyboard priority, or the `resize` method)
  sets the weight that yields the wanted share. Under dwindle and master
  a tiled window is not resizable (the `resize` method refuses).
- Fullscreen: two modes — real fullscreen (client informed) and "maximize
  to output" (client not informed), as Hyprland distinguishes.
  *(amended C-04, 2026-09-23)* As built, maximize is the client's
  `xdg_toplevel.set_maximized`, and the client is informed. The window
  becomes floating and fills the output's usable area (the output minus
  layer-shell exclusive zones), with no gap and no border, recomputed on every
  arrange. `unset_maximized` restores its prior floating rect, or its tile.
  One exception: a request from a tiled window that has no buffer yet (a
  restored session state, e.g. Firefox) is ignored — it keeps its tile and is
  configured without `Maximized`. Fullscreen takes the full output and wins
  over maximized; leaving fullscreen returns to maximized. There is no
  maximize or fullscreen bind action yet (code owed).
  *(superseded C-20, 2026-10-13)* There is no maximize. A window is
  minimized (out of the layout, restorable from the taskbar), in the layout
  (tiled, or floating by placement), or fullscreen. A client's
  `xdg_toplevel.set_maximized` is answered with a configure that does not
  carry `Maximized` and leaves the window where it was. An X11
  `_NET_WM_STATE_MAXIMIZED_*` request is declined, and the property is cleared
  so the client sees it. A window alone on a workspace already fills it as a
  tile, so maximize only added a second, floating "almost fullscreen" that
  kept rounded corners and hid nothing. Fullscreen windows are drawn square.
  *(amended C-24, 2026-11-05)* C-20 holds under `mode "wm"` and `mode "hybrid"`.
  Under `mode "de"` every window is stacking, so maximize has a job again and
  there is a fourth state. `set_maximized` and X11
  `_NET_WM_STATE_MAXIMIZED_HORZ`/`_VERT` are honoured: the window fills the
  usable area (the output minus layer-shell exclusive zones), recomputed on every
  arrange, and leaving maximize restores its prior rect. *(amended 2026-11-08)*
  It takes the frame of a lone tile: the usable area inset by `gaps-out`, with
  the normal border or glass bezel, rounded corners, shadow and titlebar. Flush
  and square it read as running into the inset taskbar. Fullscreen wins over maximized. C-19 is unchanged. As built, X11 maximize
  is both axes together: smithay 0.7 delivers and writes
  `_NET_WM_STATE_MAXIMIZED_HORZ` and `_VERT` only as a pair, so a single-axis
  request never reaches the compositor. The shell's placement carries the axes
  separately for when it can.
  An agent's `set_state(maximized)` stays refused in every mode, so C-24 gives
  agents nothing new.
  *(added C-24, 2026-11-05)* Under `mode "de"` no window is tiled and the layouts
  above do not apply. Tile binds do nothing, and entering the mode floats each
  tiled window at its current rect. Leaving it re-tiles those windows where they
  were and drops de-only placements. Dragging a window to an output edge or
  corner quick-tiles it to a half or a quarter, with a preview. A quick-tiled
  window is still floating: it has a rect and a restore rect, its configure
  carries `Tiled*` for the edges it touches, and dragging it away restores its
  size under the pointer.
  *(amended 2026-11-09)* A quick-tiled window looks like a tile, not a flush
  square: it sits in the `tiling_area` (usable area inset by `gaps-out`), with
  `gaps-in` between neighbours, the border or glass bezel, and
  `decoration.rounding`. Tiling a half over a fully maximized window on the
  same workspace and output sends that window to the opposite half, if free,
  keeping its restore rect. Quarters, the top-edge maximize, the dragged
  window, fullscreen windows and other outputs are not affected.
  *(added C-19, 2026-10-13)* A fullscreen window is the top of its
  workspace's stack. Only its own dialogs (an xdg parent or an X11
  `WM_TRANSIENT_FOR`, transitively) are drawn above it. Focus that restacks
  (a click, a bind, IPC, activation, or a newly mapped window taking focus)
  moving to any other window on that workspace ends the fullscreen, and the
  client is told. Passive focus (focus-follows-mouse, the scene refresh)
  never does. A new window blocked from taking focus (§5) maps behind it and
  is marked urgent instead. An X11 window still gets fullscreen from a
  pre-map `_NET_WM_STATE` message, or from the undecorated, origin-anchored,
  output-covering "legacy fullscreen" rule (COMP-07 §5).
- *(added C-04, 2026-09-23)* Default placement floats dialogs (an xdg parent,
  an X11 transient, or a dialog/utility/toolbar/splash window type) and
  fixed-size toplevels (min == max, both non-zero, judged once a buffer
  exists; ADR 0053). An explicit `float` or `tile` rule overrides either.

### 3.2 Agent workspaces — untiled
- Each toplevel gets its requested size; placed non-overlapping on a
  growable virtual output (COMP-03 §6).
- No gaps, no decorations, no animations.
- **Geometry stability is a hard requirement**: once placed, a toplevel
  does not move because another window appeared. New windows extend the
  output instead. This is what makes an agent's observed coordinates valid
  when it acts on them.
- Human-initiated inspection (promoting a virtual output, COMP-03 §6) does
  not reflow anything.

---

## 4. Rules Engine

~~Matched at map time, re-evaluated on title change.~~ *(C-22)* Matched at map
time. Placement actions (`float`, `tile`, `size`, `position`, `output`,
`workspace`, `fullscreen`) apply once, at map. Property actions (`opacity`,
`blur`, `translucent-region`, …) re-apply on every surface commit and when the
window is floated or tiled, so a matcher on live state follows it. Matchers add
`floating #true|#false` (on a workspace's floating list now; a fullscreen window
counts as floating).

```kdl
windowrule "float" {
  app-id "pavucontrol|org.gnome.Calculator"
}
windowrule "workspace 3" {
  app-id "firefox" title ~"^Meet —"
}
windowrule "sensitivity secret" {
  app-id "org.keepassxc.KeePassXC"
}
windowrule "seat-compat lock" {
  app-id "some-gtk3-app"
}
windowrule "no-agent" {                 // agents cannot see or touch it
  app-id "org.signal.Signal"
}
```

Matchers: `app-id`, `title` (regex), `pid`, `cgroup`,
`launching-principal`, `output`, `workspace`, `xwayland`.
Actions: float/tile, size, position, workspace, output, opacity, fullscreen,
sensitivity, app-trust, seat-compat, no-agent, no-focus-steal, idle-inhibit.

*(amended C-04, 2026-09-23)* As built (`RULE_ACTIONS`, `config/schema.rs`):
actions add **`blur true|false`**, a per-window override of
`decoration.blur.enabled` that never blurs an opaque window (COMP-02 §9).
*(amended C-13, 2026-09-27)* `blur` also takes a mode,
`off|blur|frost|glass`, overriding `decoration.blur.mode` for that window;
`false` is `off`, and `true` is the global mode, or `blur` when that is `off`.
`sensitivity` (raise-only: `normal`, `secret`), `app-trust` (`standard`,
`trusted`), `seat-compat` and `no-agent` are policy-owned and live in
`policy.kdl`; the rest live in `abyss.kdl` (ADR 0037). `output` matches by
glob. `launching-principal` is refused as a config error until COMP-08
launch tracking exists (code owed).

`no-agent` is worth calling out: it removes a window from every agent's
scene entirely — not merely redacted, but absent from `list_toplevels`,
`hit_test`, and events. The escape hatch for windows you never want an
agent to know exist.

---

## 5. Focus

- Human: **focus-follows-mouse** by default (COMP-04 §7, decided
  2026-09-05); click-to-focus configurable. Focus does not follow the mouse
  across an output boundary while a drag is in progress.
- Focus history per workspace for `alt-tab`-style cycling and for restoring
  focus when a window closes.
- `xdg_activation`: honoured only when the requesting principal may focus
  the target (COMP-04 §7). Otherwise the window is marked `urgent`.
- Agent focus is per agent seat and never changes human focus.

---

## 6. Launch & Principal Attribution

`eclipse_launcher_v1.launch` (COMP-08 §7):

1. `policyd`-checked against the `launch` capability and its argv scope.
2. Process started in a systemd transient scope inside the agent's slice:
   `agents.slice/agent-<id>.slice/launch-<req_id>.scope`.
3. Sandbox applied per S-03 §5 (nested profile) unless
   `launch.outside_sandbox` was granted and prompted.
4. The compositor watches for the first toplevel whose cgroup is under that
   scope, binds it to the request, and returns `launched(handle, pid,
   cgroup)`.
5. `launching_principal` is set from the cgroup, not from a client claim.

Cgroup-based attribution is the point: a client cannot lie about who
started it, and the `principal:launched_by_self` scope (S-01 §3) is
therefore trustworthy.

Timeout (default 10 s) → `launch_failed(timeout)`; the process is **not**
killed, since some apps are slow, but it is no longer bound to the request.

**Accessibility enablement is rule-driven.** Several toolkits publish an
AT-SPI tree only when told to at process start (`QT_ACCESSIBILITY=1`,
Chromium's `--force-renderer-accessibility`, and the equivalents in
P-02 §3). Launch rules may therefore inject per-app environment and argv
additions. This is **off by default** for any app with no agent grant: a11y
enablement costs memory and CPU in the target process and widens what a
compromised `registryd` could read, so it is paid for only where an agent
actually needs perception. Rules name the app and the variables explicitly;
there is no blanket "enable everywhere" switch.

---

## 7. Window Operations

| Operation | Human | Agent |
|---|---|---|
| move/resize/float/fullscreen | bindings, mouse | `window.control`, scoped |
| move to workspace/output | bindings | `workspace.manage` / `window.control` |
| close | binding | `close` → `xdg_toplevel.close` (graceful only) |
| kill process | `ec-ctl` | **not a compositor operation** — goes via `policyd` with `window.kill` |
| minimize | binding | `window.control` |

Agents never get SIGKILL through the compositor. Terminating a process is a
policy decision with its own capability and audit record.

### 7.1 Compositor chrome under `mode "de"` *(added C-24, 2026-11-05; ADR 0090)*

Abyss draws the desktop's window chrome: **titlebars** (icon, title, minimize,
maximize, close) on human workspaces, for windows using server-side decoration;
the **window menu**; the **Alt-Tab switcher**; the **overview** (present windows,
desktop grid); **hover previews** the bar asks for; **hot corners**. A client that
explicitly chose client-side decoration keeps its own titlebar and reaches the
menu through `xdg_toplevel.show_window_menu`. `mode "wm"` and `"hybrid"` draw none
of this. Agent workspaces stay undecorated (§3.2).

- **This chrome is not trusted UI.** It is ordinary furniture drawn by the
  compositor and carries client-supplied text. It is not in `trusted_ui/`, uses
  none of COMP-10's palette, layout or phrase, and is drawn before the TrustedUI
  pass (COMP-02 §4), so a prompt always covers it. Titles pass through the
  overlay text sanitizer. Being compositor-drawn confers no trust.
- **Geometry.** A toplevel's geometry (§1, COMP-08) stays the client content
  rect in every mode. The titlebar sits above it, in a frame rect that placement,
  snapping and maximize use. Adding a titlebar never shifts an agent's
  coordinates, and a titlebar's appearing or leaving does not itself bump
  `generation` unless the content rect moved.
- **Shade and hit-testing.** A window shaded to its bar sends its client nothing
  and keeps its size. Its content is not drawn, not captured and not a hit target
  for the human or an agent. A point on a titlebar hits no window for an agent
  (`hit_test` returns handle 0), and agent pointer input does not land on what is
  beneath the bar.
- **Thumbnails.** Rendered by the compositor for the human; no pixel reaches a
  client. Class is decided before any GPU work (COMP-02 §7, S-05 §4): a `secret`
  window is a placeholder, a `secret` node in a `normal` window is a redaction
  rectangle, and stale trees fail closed to the whole surface. Disabled under
  session lock. A thumbnail is on Corpus C's capture-path list.
- **Titles on the physical output.** A `secret` window's title still shows in its
  titlebar, the switcher and the taskbar, as the window itself does. It does not
  reach capture targets (COMP-02 §8).
- **Desktop grid and the menu on the socket.** *(added M6)* The desktop grid is
  the ten human workspaces laid out by `general.desktop-rows` (§2); the
  directional switch and `open_window_menu` are owner-socket methods (COMP-13
  §2.1), and `get_desktop_grid` reports counts only. The window menu may be
  opened on a minimized window by the taskbar chip; it is no part of any
  capture pass list.
- **Input.** The switcher, overview and menu act on human input, with one
  exception: `open_window_menu` (owner socket, `de` only, refused under session
  lock) opens the menu without a device, and a scripted click on a row then acts
  as any scripted click does (`Origin::Scripted`, never reaching a protected
  surface, COMP-13 §2.2). Their
  activation is a human focus change, not an `xdg_activation` request, so §5's
  urgent fallback does not apply to it.

---

## 8. Popups & Subsurfaces

- `xdg_popup` positioned per its positioner with constraint adjustment;
  grabs honoured.
- Popups inherit their parent's sensitivity, app-trust, and `no-agent`
  status.
- Popups appear in the parent's semantic tree as nodes (COMP-09 §3), not as
  separate toplevels — agents think in windows.
- Subsurfaces are composited as part of the parent; they are not separate
  handles.

---

## 9. Session Restore

On restart (COMP-01 §7), the snapshot restores workspaces, names, output
assignment, and per-app placement history. Relaunched apps are placed by
the rules engine plus placement history. Agent workspaces are **not**
restored — agents and their grants are session-scoped (S-01 §5).

---

## 10. Test Plan (into COMP-15)

- Handle stability: 10k map/unmap cycles, assert no reuse.
- Agent workspace geometry stability: open 20 windows, assert no existing
  window's geometry changed; assert output grew.
- `no-agent`: assert the window is absent from `list_toplevels`,
  `hit_test`, events, and captures for every agent.
- Launch attribution: assert `launching_principal` from cgroup; assert a
  client that spoofs app_id cannot claim another principal.
- Rules: title-change re-evaluation; conflicting rules resolved by order.
- Focus-follows-mouse across outputs and during drags.
- Workspace survives output removal.

---

## 11. Open Decisions

1. Whether empty unnamed workspaces are destroyed immediately or after a
   grace period (proposed: immediately).
2. dwindle split direction heuristic (proposed: split the longer dimension;
   `preselect` binding to force).
3. Whether `no-agent` windows should be visibly marked in trusted UI
   (proposed: yes, a small badge, so you can confirm the rule is active).
4. Agent workspace growth direction (proposed: right, then wrap downward at
   a configured max width).


---

<!-- ===== FILE: COMP-06_07_PROTOCOLS_XWAYLAND.md ===== -->

# COMP-06 — Standard Protocol Support (Draft v0.1)

Depends on: COMP-01..05. Consumed by: COMP-15 (compat matrix), D-05.

Scope: every protocol needed for the Phase 1 exit gate (owner switches full
time), plus the security-relevant decisions about which protocols we
deliberately do **not** implement.

---

## 1. Required for Phase 1

Completing this table is owned by COMP-16 milestone 9a. `wl_subcompositor`
ships with `wl_compositor` (one Smithay global pair) and `xdg_output` with
`wl_output`; they are not separate work items.

| Protocol | Version | Notes |
|---|---|---|
| `wl_compositor`, `wl_subcompositor`, `wl_shm`, `wl_seat`, `wl_output`, `wl_data_device_manager` | core | Multiple seats advertised (COMP-04 §1) |
| `xdg_shell` | 6 | toplevels, popups, positioners |
| `xdg_decoration` | 1 | prefer server-side; client-side honoured |
| `xdg_activation` | 1 | gated per COMP-05 §5 |
| `xdg_output` | 3 | logical geometry; superseded by `wl_output` v4 but clients still use it |
| `wlr_layer_shell` | 5 | bars, launchers, notifications, lock fallback |
| `zwp_linux_dmabuf` | 5 | feedback with per-surface tranches (COMP-02 §6) |
| `linux_drm_syncobj` | 1 | **mandatory** (F-04 §2) |
| `wp_presentation` | 2 | timing feedback |
| `wp_viewporter` | 1 | scaling for legacy clients |
| `wp_fractional_scale` | 1 | fractional scaling |
| `wp_single_pixel_buffer` | 1 | trivial, used by many toolkits |
| `zwp_pointer_constraints`, `zwp_relative_pointer` | 1 | games, CAD |
| `zwp_pointer_gestures` | 3 | touchpad gestures (laptops) |
| `text_input_v3`, `input_method_v2` | — | IMEs; also the preferred agent text path (COMP-04 §3) |
| `zwp_primary_selection` | 1 | middle-click paste |
| `wlr_data_control` | 1 | clipboard managers |
| `ext_session_lock` | 1 | screen lock |
| `ext_idle_notify`, `zwp_idle_inhibit` | 1 | power (COMP-03 §7) |
| `ext_foreign_toplevel_list` | 1 | taskbars; read by `registryd` |
| `wp_security_context` | 1 | sandboxed clients; carries agent identity for nested launches (S-03 §5) |
| `zwp_tablet_v2` | 2 | basic tablet |
| `wlr_output_management` | 4 | `wdisplays`, `kanshi` |
| `wlr_output_power_management` | 1 | DPMS tools |
| `xdg_foreign` | 2 | cross-app window embedding (dialogs) |
| `wlr_screencopy` / `ext_image_copy_capture` | 3 / 1 | screen sharing via portal — **capability- and sensitivity-gated** (§3) |
| `wlr_gamma_control` | 1 | night light |
| `content_type`, `wp_alpha_modifier`, `cursor_shape` | 1 | small, expected by modern toolkits |
| `xdg_system_bell` *(X3)* | 1 | a ring marks the window urgent (never focuses) and emits a `window` event, `change: "bell"`; coalesced to one per 50 ms; abyss plays no sound |
| `xdg_toplevel_icon` *(X3)* | 1 | icon lives in the surface's committed state; `get_windows` returns its themed name as `icon`; advisory chrome, never identity |
| `zwp_keyboard_shortcuts_inhibit` *(X4)* | 1 | activated on creation; while the inhibiting surface has keyboard focus every binding goes to the client except `agent-override`, `agent-terminate`, `agent-attention` and VT switch (COMP-04 §6) |
| `wp_fifo`, `wp_commit_timing` *(X4)* | 1 | smithay managed mode; barriers and due timers are released after each presented frame, a future target arms a one-shot wake-up |
| `ext_background_effect` *(added BLUR-03, 2026-10-06)* | 1 | client-specified blur region; `blur` advertised only while `decoration.blur.mode` is not `off`; a committed region replaces the compositor's whole-surface backdrop (COMP-02 §9), in captures too; a region that is one box covering the whole window geometry is drawn as the compositor's own backdrop, so in `glass` mode it gets the bezel (C-15) like any other window |

## 2. Deliberately Not Implemented

| Protocol | Reason |
|---|---|
| `zwlr_virtual_pointer`, `zwp_virtual_keyboard` | **Ambient input injection is exactly what this project replaces.** Any client could inject input with no capability, no scope, no audit. Disabled by default; enabled only for an explicit client allowlist in config, with a trusted-UI indicator while active. |
| `wlr_foreign_toplevel_management` | Allows arbitrary clients to close/focus/fullscreen any window. Read-only `ext_foreign_toplevel_list` covers taskbars; management goes through the human IPC or the agent protocol, both audited. |
| `wlr_export_dmabuf` | Superseded by screencopy/image-copy-capture; one fewer capture path to secure. |
| `wl_drm` (legacy) | Superseded by dmabuf. |

Rationale: every capture and injection path is an attack surface (S6, T5).
Fewer paths, each gated, beats broad compatibility.

## 3. Capture Gating

`wlr_screencopy` and `ext_image_copy_capture` are how xdg-desktop-portal
does screen sharing, so they must work — but they are not ambient:

- A client requesting capture triggers the portal's own picker, and the
  compositor applies **redaction by sensitivity** (COMP-02 §7) regardless
  of what the portal selected. A `secret` window in a shared screen is a
  placeholder, always.
- Agents never use these protocols; they use `eclipse_capture_v1`, which is
  capability-gated and audited. A client on the public socket cannot reach
  the agent capture path.
- Active capture is shown in trusted UI (COMP-10) — persistent, not a
  transient toast.

## 4. Clipboard

- Human clipboard is normal `wl_data_device` + primary selection.
- `wlr_data_control` for clipboard managers, allowlisted by config since it
  reads everything.
- **Agents do not use `wlr_data_control`.** They use
  `eclipse_clipboard_v1` (COMP-08 §6), which is audited and gated on the
  source window's sensitivity class.
- The clipboard's source toplevel and its class are tracked so
  `clipboard.read` on a `secret` source requires `clipboard.read.secret`.

## 5. Test Plan
- `wlcs` conformance in CI (F-07 §3).
- Compat matrix (COMP-15) exercises each protocol against the real clients
  that use it.
- Assert virtual-keyboard/pointer globals are absent for non-allowlisted
  clients.
- Assert redaction applies to portal screen sharing.

## 6. Open Decisions
1. `wlr_foreign_toplevel_management` for a taskbar that wants click-to-close
   (proposed: no; use human IPC).
2. Whether the virtual-keyboard allowlist is worth having at all
   (proposed: yes, for `wtype`-style scripting and IME edge cases).

---

# COMP-07 — XWayland (Draft v0.1)

Depends on: COMP-01, COMP-05, THREAT_MODEL T13.

## 1. Model

Rootless XWayland via Smithay's `X11Wm`, started lazily on first X11 client
and shut down when the last one exits.

X11 toplevels get handles and appear in `list_toplevels` like native ones,
with `xwayland=true`. Override-redirect windows (menus, tooltips) are
mapped as popups of their parent where the hint allows, else as unmanaged
surfaces excluded from the agent scene.

## 2. Security Posture

X11 is a **separate trust domain**. Within XWayland, clients can read each
other's input and window contents; nothing the compositor does changes
that.

Consequences, all enforced:
- All X11 toplevels default to `sensitivity: normal` and
  `app_trust: standard` at best; a rule may raise but the default never
  drops to `public`.
- X11 windows are **never** classified `secret`: their class stays
  `normal`. *(ADR 0106 amendment)* A rule may still mark an X11 window
  `secret` **for capture redaction only**: the compositor then withholds
  it from every compositor-mediated capture (screen share, recording,
  screenshot), exactly as for a native `secret` window, and the class stays
  `normal` for every other purpose (agent scene, policy). This is not
  isolation: any other X11 client can still read the window through the X
  server, and the user docs say so. Secret material still belongs in
  native clients.
- `seat_compat` is always `lock` (COMP-04 §8) — X11 has one input model and
  cannot represent a second seat. Agent input to X11 windows therefore
  takes an exclusive focus lock, with the trusted-UI indicator.
- Agent interaction with an X11 window is flagged in audit
  (`ext.xwayland=true` on the record) so investigations can see that the
  isolation guarantees were weaker.
- Documented limitation in the user docs, not buried.

## 3. Perception

- `semantic: atspi | none`. X11 apps cannot bind `eclipse_semantic_v1`.
- AT-SPI still works for X11 apps that support it (most GTK/Qt apps do,
  including under XWayland); `registryd` handles them through the same
  bridge (P-02) with the coordinate join using the compositor's geometry
  for the XWayland surface.
- Vision fallback (P-06) is more often needed here.

## 4. Scaling

- ~~XWayland is scaled by the compositor by default: X11 clients render at
  scale 1 and are upscaled, which is blurry but always correct.~~
  *(ADR 0078)* XWayland defaults to client scaling: X11 clients get
  `Xft.dpi`-style hints for the output's scale and render natively, so
  games and DPI-aware apps are sharp. `xwayland { scaling "compositor" }`
  restores upscaling (blurry, but DPI-unaware apps keep their size).
- Per-app rule `xwayland-scaling "client"` sets `Xft.dpi`/`GDK_SCALE`-style
  hints and lets the client render natively for apps that handle DPI well.
  *(ADR 0078: implemented as the global `xwayland.scaling` key; a per-app
  rule is not implemented.)*
- Mixed-DPI multi-output with X11 clients is a known-imperfect area; the
  compositor picks the scale of the output the window is mostly on.

## 5. Other Behaviours

- Clipboard bridged both directions between X11 and Wayland selections,
  including primary.
- DnD bridged.
- Fullscreen, override-redirect, and `_NET_WM_STATE` hints mapped onto
  native state where meaningful.
- `_NET_WM_PID` is **not** trusted for principal attribution; cgroup is
  (COMP-05 §6).
- Xwayland is started with `-noTouchPointerEmulation` and without
  `MIT-SHM` to trim surface area where it costs nothing.

## 6. Test Plan
- Compat matrix X11 entries: a Java/Swing app, an old GTK2 app, Steam, one
  Proton game.
- Assert `secret` classification on an X11 window is refused and logged.
- Assert `seat_compat=lock` is forced and cannot be overridden by rule.
- Clipboard round-trip X11 ↔ Wayland including primary selection.
- Lazy start/stop: assert XWayland is not running with no X11 clients.

## 7. Open Decisions
1. Whether to support XWayland-native scaling (`-scale`) once it stabilises
   upstream (proposed: track it, adopt when reliable).
2. Whether to offer a config toggle disabling XWayland entirely for users
   who want the stronger isolation (proposed: yes).


---

<!-- ===== FILE: COMP-08_AGENT_PROTOCOL.md ===== -->

# COMP-08 — `eclipse_agent_v1` Protocol (Draft v0.2)

Depends on: C-00 §8, S-01, P-01, COMP-09. Consumed by: A-01, A-02, A-05,
COMP-11, COMP-12.

Privileged Wayland protocol served only on `$XDG_RUNTIME_DIR/eclipse/ec-agent.sock`. Sole intended
client: `agentd`. Every object is attributed to one agent principal.

Conventions: all requests that act carry `req_id: uint` (agent-assigned,
unique per agent within the dedupe window) and, where relevant,
`expected_generation: uint`. Every acting request produces exactly one
`result` event. Geometry is global logical px unless stated.

---

## 1. `eclipse_agent_manager_v1` (global)

```
request create_agent(id: new_id<eclipse_agent_v1>, grant: array<u8>)
  -- grant = COSE_Sign1 CBOR (S-01 §4). Compositor verifies signature,
  -- expiry, principal. On failure: protocol error INVALID_GRANT.
event   revoked(principal: string, reason: uint)   -- informational to agentd
event   dedupe_window(seconds: uint)
```

## 2. `eclipse_agent_v1`

```
request get_seat(id: new_id<eclipse_agent_seat_v1>)
request get_scene(id: new_id<eclipse_scene_v1>)
request get_capture(id: new_id<eclipse_capture_v1>)
request get_clipboard(id: new_id<eclipse_clipboard_v1>)
request get_launcher(id: new_id<eclipse_launcher_v1>)
request get_workspace_ctl(id: new_id<eclipse_workspace_v1>)
request subscribe(id: new_id<eclipse_events_v1>, mask: uint)
request add_grant(grant: array<u8>)         -- additional signed grant
request destroy()                           -- revokes everything, destroys seat/workspaces

event   capabilities(caps: array<string>)   -- effective set after grants
event   result(req_id: uint, status: uint, detail: string,
               focus_handle: uint, generation: uint, latency_us: uint)
event   grant_expired(grant_id: string)
event   paused(reason: uint)                -- human override (COMP §4.5)
event   resumed()
```

### 2.1 `result.status` (shared by all interfaces)
```
0  ok
1  no_capability          detail: capability name
2  out_of_scope           detail: scope that failed
3  rate_limited           detail: retry_after_ms
4  stale_generation       detail: current generation
5  focus_lost             (atomic batch aborted)
6  client_gone
7  client_timeout         (semantic action not acked)
8  no_such_action
9  sensitivity_denied     detail: class
10 policy_denied          detail: reason_code (S-02)
11 prompt_denied          (human said no)
12 prompt_timeout
13 revoked
14 paused                 (human override active)
15 invalid_argument
16 quota_exceeded         detail: quota name
17 duplicate              (req_id seen; result replayed, no execution)
18 deferred_timeout       (policyd slow path timed out → fail-closed)
19 class_changed          (read spanned a sensitivity raise; nothing delivered)
20 broker_locked          (S-08 §2)
21 secret_rotated
22 batch_exhausted        (preflight token does not cover this target)
23 circuit_breaker        (S-06 §8; agent is being paused)
24 provenance_required    (acting request arrived with no resolvable chain)
25 task_closed            (principal's task is closed or draining; class: denied)
```

### 2.2 Dedupe
The compositor keeps `(agent, req_id) → result` for `dedupe_window` (default
60 s). A repeated `req_id` returns the stored result with status
`duplicate`+original status in `detail` and executes nothing.

For any request that entered the prompt path, retention is instead
`max(dedupe_window, prompt_timeout + 30 s)` (A-05 §3). A prompt can take
120 s; a 60 s dedupe window expires while the human is still deciding, so a
client retry after a slow prompt would execute the action a second time.
The retention rule is a function of how long the request could have been
suspended, not of the default window.

---

## 3. `eclipse_scene_v1`

```
request list_outputs(req_id)
event   output(req_id, id: uint, name: string, x, y, w, h: int, scale: fixed,
               transform: uint, virtual: uint, owner: string)
event   outputs_done(req_id)

request list_toplevels(req_id, filter: string)   -- KDL filter (S-01 §3 scope grammar)
event   toplevel(req_id, handle: uint, app_id: string, title: string,
                 pid: uint, workspace: uint, output: uint,
                 x, y, w, h: int, scale: fixed,
                 states: uint, sensitivity: uint, semantic: uint,
                 parent: uint, generation: uint, app_trust: uint,
                 launched_by_self: uint)
event   toplevels_done(req_id)

request get_toplevel(req_id, handle)
event   toplevel_detail(req_id, ... as above ..., decor_x, decor_y, decor_w, decor_h: int,
                        popups: array<uint>, focused_by_seats: array<string>)

request get_tree(req_id, handle, mode: uint, budget: uint, expected_generation)
  -- mode: 0 full, 1 pruned (registryd assists), 2 diff_since(expected_generation)
event   tree(req_id, handle, generation: uint, value_rev: uint,
             complete: uint, source_mix: uint, app_trust: uint,
             placement: array<u8>, cbor: array<u8>)   -- P-01 Tree, CBOR
  -- For semantic=atspi|none the compositor returns tree with nodes=[] and
  -- source_mix=0; agentd then consults registryd (P-02). Placement is
  -- always returned so registryd can do the join.

request get_text(req_id, handle, node: uint, mode: uint)   -- 0 node, 1 subtree reading order
event   text(req_id, handle, node, value_rev, text: string, truncated: uint)

request hit_test(req_id, x, y: int)
event   hit(req_id, handle, local_x, local_y: int, node: uint, generation: uint)

request wait_for(req_id, predicate: string, timeout_ms: uint)
  -- predicate KDL: toplevel_appears{app_id, title}, title_matches{handle, regex},
  --   focus{seat, handle}, node{handle, id, state|role|name}, generation_gt{handle, n},
  --   text_contains{handle, node, needle}, unmapped{handle},
  --   idle{handle, ms}, command_finished{handle, exit_code?},
  --   node_gone{handle, id}
event   waited(req_id, satisfied: uint, handle, node, generation)
  -- `generation` is the generation **at satisfaction** (P-07 §5.3), not at
  -- request time and not at delivery. An agent that acts on it is acting on
  -- the state the predicate actually observed.
request cancel_wait(req_id)

event   provenance(req_id, chain_id: array<u8>, min_trust: uint,
                   max_sensitivity: uint, len: uint, head_kind: uint)
  -- Emitted immediately before every tree/text/hit/toplevel_detail event.
  -- chain_id is 16 bytes. The agent may not construct one.
```

Visibility: every response is filtered to the agent's `scene.list` scope
and sensitivity class. Nothing outside scope appears, including in
`hit_test` (returns handle=0). A request naming a handle the agent cannot
see (out of scope, `no-agent`, or never existed) returns exactly what an
unknown handle returns, `invalid_argument` with detail `handle`, by the same
code path; `out_of_scope` is only for a visible target that a held
capability's own scope excludes *(amended F-07, 2026-10-01)*.

---

## 4. `eclipse_agent_seat_v1`

One virtual seat per agent, created lazily. Compat fallback per app rule
routes through the human seat under lock (COMP §4.4).

```
request focus(req_id, handle, expected_generation)
request key(req_id, keycode: uint, state: uint, mods: uint)
request keysym(req_id, keysym: uint, state: uint)        -- mapped via seat keymap; may emit multiple keycodes
request text(req_id, handle, node: uint, text: string, expected_generation)
  -- path: text_input_v3 commit to focused field if client supports it;
  -- else keysym sequence. Detail reports which path.
request pointer_abs(req_id, x, y: int)
request pointer_rel(req_id, dx, dy: fixed)
request button(req_id, button: uint, state: uint)
request axis(req_id, axis: uint, value: fixed, discrete: int, source: uint)
request touch_down(req_id, touch_id: int, x, y) / touch_up / touch_motion

request begin_atomic(req_id, max_frames: uint)
request commit_atomic(req_id)
request abort_atomic(req_id)
  -- Events queued between begin and commit are applied within ≤max_frames
  -- with no human input or focus change interleaved on the target. Any
  -- focus loss → whole batch aborted, result focus_lost.

request click(req_id, handle, node: uint, x, y: int, button: uint, expected_generation)
  -- Composite: focus → pointer to node center (or x,y if node=0) → press → release,
  -- atomic. If node has action `activate` and the grant includes seat.action,
  -- the compositor prefers the semantic action (detail reports "semantic").
request action(req_id, handle, node: uint, verb: uint, args: string, expected_generation)
  -- Semantic action via COMP-09 §4.

request compat_lock(req_id, handle, timeout_ms)   -- explicit focus-steal lock
request compat_unlock(req_id)

event   focus_changed(handle, generation)
event   keymap(fd, size)                          -- the seat's active keymap
```

Rate limits per grant constraints; excess → `rate_limited`.

### 4.1 Provenance on acting requests

Every **acting** request carries a trailing argument:

```
provenance_ids: array<u8>    -- CBOR array of chain_ids the agent asserts
                             -- as inputs to this action. Recorded verbatim;
                             -- the compositor resolves each against its own
                             -- stamped set and uses the resolved union for
                             -- policy. Unresolvable ids → recorded as
                             -- claimed-only and flagged provenance_mismatch.
```

This applies to `focus`, `key`, `keysym`, `text`, `pointer_abs`,
`pointer_rel`, `button`, `axis`, `touch_down`, `touch_up`, `touch_motion`,
`click`, `action`, `launch`, `write` (clipboard), and the mutating
`eclipse_workspace_v1` requests. The argument is appended to each of those
signatures; nothing else in the signature changes.

An empty array is legal and means "no asserted inputs". **It does not mean
trusted.** Policy may match `provenance_absent` on it (S-02 §3), and the
shipped default rule makes a blind irreversible action `prompt`.

### 4.2 `preflight` — batch approval

```
request preflight(req_id, taxonomy_id: string, handles: array<uint>,
                  nodes: array<uint>, summary: string)
event   batch_token(req_id, token: uint, covered: uint, expires_ms: uint)
```

Approval mints a token bound to the enumerated `(handle, node)` set.
Subsequent acting requests carry `token`; a target outside the set returns
`batch_exhausted`. Single-use per target, expires with the task (S-06 §6).
`summary` is agent text and is rendered untrusted (COMP-10 §3.7).

### 4.3 `secret_fill`

```
request secret_fill(req_id, handle, node: uint, secret_name: string,
                    expected_generation)
```

Preconditions, all checked **before any value is read from `brokerd`**:
node role is `password`, or `textfield` with `ext.credential=true`; the
target's `app_id`/`url` matches the secret's `bound_to`; the principal holds
`secret.use:<name>` and `seat.text` in scope; the app is on the owner's
`field_fill` list (S-08 §3.2).

Failure modes: `no_capability`, `out_of_scope`, `invalid_argument`,
`broker_locked`, `secret_rotated`, `stale_generation`.

The value is committed on the agent's seat and the buffer zeroed.
`result.detail` carries `"filled:<len>"` and nothing else.

---

## 5. `eclipse_capture_v1`

```
request capture_toplevel(req_id, handle, scale: fixed, format: uint,
                         region_x, region_y, region_w, region_h: int, cursor: uint)
request capture_output(req_id, output, scale, format, cursor)
request capture_region(req_id, x, y, w, h, scale, format, cursor)
request stream_start(req_id, handle_or_output, max_fps: uint, scale, format)
request stream_stop(req_id)

event   frame(req_id, buffer: fd|wl_buffer, width, height, stride, format,
              content_hash: array<u8>, redacted_regions: array<int>, generation)
event   stream_frame(req_id, ...same...)
```
Redaction (COMP §2.2) is applied before hashing. `redacted_regions` tells the
agent where placeholders are.

---

## 6. `eclipse_clipboard_v1`

```
request list_mimes(req_id)         event mimes(req_id, mimes: array<string>, source_handle, source_class)
request read(req_id, mime)          event data(req_id, fd, size)
request write(req_id, mime, fd, size)
```
`read` on a `secret`-class source requires `clipboard.read.secret` (prompt).

---

## 7. `eclipse_launcher_v1`

```
request launch(req_id, argv: array<string>, env: array<string>,
               workspace_hint: uint, outside_sandbox: uint, timeout_ms)
event   launched(req_id, handle, pid, cgroup: string)
event   launch_failed(req_id, reason: uint)
```
Process runs in a systemd transient scope under the agent's slice; the first
toplevel from that cgroup is bound to the request.

---

## 8. `eclipse_workspace_v1`

```
request create_workspace(req_id, output, layout: uint)   event workspace_created(req_id, id)
request destroy_workspace(req_id, id)
request move_toplevel(req_id, handle, workspace, expected_generation)
request set_geometry(req_id, handle, x, y, w, h, expected_generation)
request set_state(req_id, handle, state: uint, value: uint)   -- minimized|maximized|fullscreen|floating; maximized is refused in every mode (C-20, C-24)
request close(req_id, handle)                                 -- xdg_toplevel.close (graceful)
request create_virtual_output(req_id, w, h, scale)   event virtual_output_created(req_id, id)
request resize_virtual_output(req_id, id, w, h)
request destroy_virtual_output(req_id, id)
```

---

## 9. `eclipse_events_v1`

```
mask bits: TOPLEVEL_ADDED 1, TOPLEVEL_REMOVED 2, TOPLEVEL_CHANGED 4,
           FOCUS 8, WORKSPACE 16, OUTPUT 32, SEMANTIC 64, DAMAGE 128,
           OVERRIDE 256, PROMPT_RESULT 512, GRANT 1024

event toplevel_added(serial, handle, app_id, title, workspace, output, ...)
event toplevel_removed(serial, handle)
event toplevel_changed(serial, handle, changed_fields: uint, ...)
event focus_changed(serial, seat: string, handle)
event workspace_changed(serial, id, output, active: uint)
event output_changed(serial, id, change: uint)
event semantic_changed(serial, handle, generation, value_rev)
event damage(serial, handle, x, y, w, h)          -- throttled to ≤ 10/s per handle
event human_override(serial, active: uint)
event prompt_result(serial, req_id, approved: uint)
event grant_changed(serial, grant_id, added: uint)
request set_mask(mask)
request ack(serial)     -- optional flow control; compositor drops DAMAGE if unacked backlog > N
```
Serials are shared with `result` events for total ordering per agent.

---

## 10. Enforcement Order (every acting request)

1. Parse & validate args → `invalid_argument`.
2. Dedupe lookup → `duplicate`.
3. Paused? → `paused`.
4. Capability + scope (S-01) → `no_capability` / `out_of_scope`.
5. Rate/quota → `rate_limited` / `quota_exceeded`.
6.  Sensitivity of target vs class caps → `sensitivity_denied`.
6b. Resolve `provenance_ids` → chain summary. Unresolvable → record
    mismatch.
6c. Circuit-breaker counters (S-06 §8) → `circuit_breaker` (+ pause).
7.  Enforcement table (COMP-11/S-02): allow → 8; deny → `policy_denied`;
    prompt → batch token check first (S-06 §6), else trusted UI, await;
    defer → `policyd`, await ≤ timeout, fail-closed → `deferred_timeout`.
8.  Generation check → `stale_generation`.
8b. Re-check sensitivity class (it may have risen during a prompt) →
    `class_changed`. This second check is **mandatory**: a prompt can take
    120 s and the target can navigate in that time.
9.  Execute (atomic if batched). Emit `result`. Emit audit (COMP-12).

Step 8b is the one to be careful about in implementation. A prompt answered
"allow" for a Gmail send button is not an allow for whatever now occupies
that node id.

No state mutation before step 9.

---

## 11. Versioning & Extension

Wayland interface versioning; new requests append. Breaking: `_v2`.
`agentd` pins the compositor version it targets and translates MCP tool
schemas (A-02) accordingly.

## 12. Open Decisions

1. `text` fallback when neither text_input nor a usable keymap path exists
   (e.g., emoji on a client without IME support). Proposed: `unsupported`
   status and let the agent choose clipboard paste (if granted).
2. Should `click` ever auto-prefer semantic action, or only when the agent
   asks? Proposed: auto-prefer, reported in `detail`. Added in v0.2: when
   `click` resolves to a semantic action, the irreversible taxonomy is
   matched against the **action**, not the coordinates, so the
   app-capable coordinate fallback (S-06 §3.3) does not fire. That is the
   main reason to prefer semantic, and it is why the proposal stands.
3. Dedupe window 60 s vs per-grant configurable. Proposed: configurable,
   60 s default, max 600 s.


---

<!-- ===== FILE: COMP-09_SEMANTIC_PROTOCOL.md ===== -->

# COMP-09 — `eclipse_semantic_v1` Protocol (Draft v0.1)

Depends on: P-01, C-00 §9. Consumed by: P-03 toolkit bridges, A-02.

A Wayland protocol extension by which a client publishes a live semantic
tree for one of its toplevels to the compositor. The compositor stores it
and serves it to agents (`eclipse_scene_v1.get_tree`) and to `registryd`.
Available on the **public** socket; any client may publish about its own
surfaces only.

---

## 1. Design Constraints

- Publishing is **cheap for the client**: incremental updates, no
  round-trips per node, batched in one `commit`.
- The compositor holds the authoritative copy; agent queries never touch
  the client.
- A client can only describe its own surfaces; it cannot reference another
  client's surface (enforced by object ownership).
- Everything the client says is data (T2). Rects are clamped; sensitivity
  can only be raised; `password` values are discarded.

---

## 2. Interfaces

### `eclipse_semantic_manager_v1` (global)
```
request get_semantic_surface(id: new_id<eclipse_semantic_surface_v1>,
                             toplevel: xdg_toplevel)
  -- one per toplevel; second call → protocol error ALREADY_EXISTS
request destroy()
event   capabilities(flags: uint)  -- bitmask: ACTIONS, DIFF, SENSITIVITY
```

### `eclipse_semantic_surface_v1`
```
request set_root(node: uint)
request add_node(node: uint, parent: uint, index: uint)
request remove_node(node: uint)           -- removes subtree
request move_node(node: uint, new_parent: uint, index: uint)

request set_role(node: uint, role: uint)              -- enum per P-01 §1.1
request set_name(node: uint, name: string)
request set_description(node: uint, desc: string)
request set_rect(node: uint, x: int, y: int, w: int, h: int)  -- surface-local logical
request set_states(node: uint, states: array<uint>)    -- full set, replaces
request set_value_text(node: uint, text: string, cursor: int,
                       sel_start: int, sel_end: int)
request set_value_number(node: uint, value: fixed, min: fixed, max: fixed, step: fixed)
request set_value_url(node: uint, href: string)
request clear_value(node: uint)
request set_actions(node: uint, verbs: array<uint>)    -- full set, replaces
request set_action_label(node: uint, verb: uint, label: string)
request set_sensitivity(node: uint, class: uint)      -- raise only
request set_ext(node: uint, key: string, value: string) -- bounded count/size

request commit()
  -- atomically applies all pending changes as one generation bump (if
  -- structural) or value revision (if value-only). Nothing is visible to
  -- agents until commit.

request ack_action(serial: uint, status: uint)
  -- client reports result of an action_requested

event   action_requested(serial: uint, node: uint, verb: uint, args: string)
  -- compositor asks the client to perform a semantic action on behalf of
  -- an agent (already policy-checked). Client MUST ack within timeout
  -- (default 2 s) or the compositor reports `client_timeout` to the agent.

event   focus_hint(node: uint)   -- compositor tells client which node an
  -- agent seat is targeting for text commit, so toolkits can route
  -- text_input to the right widget when their internal focus differs.

event   budget_exceeded()        -- tree exceeds node budget; client should
  -- prune (e.g., virtualize offscreen lists). Compositor truncates anyway.

request destroy()
```

Reserved keys in the client-settable extension set (`set_ext`):

```
ext.irreversible = "<taxonomy_id>"   -- raise only; S-06 §3.4
ext.credential   = bool              -- this field takes a credential; S-08 §3.2
```

Both are **raise-only**, on the same footing as `set_sensitivity`: a client
may declare a node irreversible or credential-bearing, but may not clear a
classification the policy assigned. Attempting to lower either is protocol
error `LOWER_CLASSIFICATION`.

Protocol errors: `INVALID_NODE`, `INVALID_PARENT`, `CYCLE`, `ALREADY_EXISTS`,
`NOT_OWNER`, `LOWER_CLASSIFICATION`, `EXT_LIMIT`, `UNCOMMITTED_DESTROY`.

`LOWER_CLASSIFICATION` is the v0.1 error `LOWER_SENSITIVITY`, renamed in
v0.2 because it now covers three classifications rather than one. **The
wire code is unchanged**; only the name is.

---

## 3. Compositor Behavior

- Maintains `Tree` (P-01 §2) per surface with `generation` and `value_rev`.
- On `commit`: validate (no cycles, parents exist, root set), clamp rects
  to surface bounds (flag `ext.clamped`), apply sensitivity floor from
  S-05 rules (client raises only), discard `Text` values for `password`,
  bump generation if any structural/rect/role/state/action change,
  else bump `value_rev`.
- Validates `ext.irreversible` against the compiled taxonomy (S-06 §2).
  An unknown id is **dropped** with a `budget_exceeded`-style warning to the
  client rather than accepted, so a client cannot invent a category that no
  rule matches and thereby route an action around the matcher.
- Node budget: default 4,000 (P-01 §10.1). Beyond it, the compositor keeps
  the subtree containing focus and the first N in document order, marks
  `complete=false`, emits `budget_exceeded`.
- Rate: commits coalesced to at most one visible generation per frame.
- Popups (`xdg_popup`) of the toplevel are represented by the client as
  `popup`/`menu` nodes with rects in the toplevel's coordinate space; the
  compositor validates against the popup's actual geometry.
- On surface unmap: tree retained for 1 s (so an agent's in-flight query
  gets `client_gone` rather than nothing), then dropped.
- Native trees are exposed to `registryd` over its IPC so it can unify with
  AT-SPI for apps that publish both (native wins per node id space; AT-SPI
  fills gaps only if the client sets `ext.atspi_merge=true`).

---

## 4. Action Semantics

Agent → compositor `seat.action(handle, node, verb, args, expected_generation)`:

1. `check` capability & scope (S-01); enforcement table (COMP-11).
2. Generation check → `stale_generation` on mismatch.
3. Node must list `verb` in `actions` → else `no_such_action`.
4. Emit `action_requested(serial, node, verb, args)` to the client.
5. Await `ack_action(serial, status)`; forward `result` to the agent with
   post-action `generation`, focus handle.
6. Audit record includes serial, node, verb, status, latency.

Why route through the client instead of synthesizing a click: reliability
under animation/overlap, exact intent (activate vs. context menu), no
pointer movement for the human to see, and correct behavior for widgets
whose hit area differs from their visual rect.

---

## 5. Toolkit Bridge Requirements (for P-03)

A bridge is an a11y backend in the toolkit process that mirrors the
toolkit's accessible tree into this protocol. Requirements:
- Emit stable node ids tied to widget identity (pointer/handle hash with
  reuse guard).
- Batch all changes per frame into one `commit`.
- Implement `action_requested` by invoking the toolkit's accessible action.
- Publish `rect` in surface-local logical coordinates *including* CSD
  offsets.
- Set `role=password` for secret entry widgets; never publish their text.
- Honor `budget_exceeded` by virtualizing lists (publish visible + margin).

Targets: GTK4 (via `gtk_accessible` backend), Qt6 (via `QAccessible`
bridge plugin), Chromium/Electron (via a Ozone/Wayland platform a11y
sink), Firefox (via widget/gtk a11y). Feasibility per target is P-03's job;
the protocol assumes only that each toolkit already has an accessible tree,
which all four do.

---

## 6. Test Plan (into COMP-15)

- Reference client that publishes a synthetic tree and asserts round-trip
  through `get_tree`.
- Fuzz all requests (cycles, huge trees, negative rects, id reuse).
- Sensitivity: attempt to lower → protocol error; `password` text discarded.
- Action round-trip latency ≤ 3 ms compositor-side (excluding client).
- Budget behavior: 100k-node publish → truncated deterministically.

---

## 7. Open Decisions

1. Coordinates as `int` logical px vs `fixed` (sub-pixel). Proposed: `int`.
2. Whether to allow clients to publish trees for `wlr_layer_shell` surfaces
   (bars, launchers). Proposed: yes in v1.1; v1 toplevels only.
3. `ext` limits: 16 keys × 256 bytes per node proposed.


---

<!-- ===== FILE: COMP-10_TRUSTED_UI.md ===== -->

# COMP-10 — Trusted UI (Draft v0.1)

Depends on: COMP-02, COMP-04, THREAT_MODEL (T9, A6), S-01, S-02.
Consumed by: COMP-11, S-06.

The compositor's own rendering, above every client. The only surface in the
system the human can trust, and therefore the anchor for every consent
decision and every "what is happening right now" question.

---

## 1. Why It Is Not a Client

A layer-shell client can be impersonated: any client may bind
`wlr_layer_shell` and draw something that looks like a consent dialog. If
consent lived in a client, a hijacked agent could induce an app to render a
fake prompt and harvest an approval (T9).

Therefore trusted UI is:
- A **render pass**, always last (COMP-02 §4). Nothing can be scheduled
  above it.
- Focusable only by the human seat. Agent seats are excluded from its
  focus set entirely — an agent cannot answer, dismiss, or even see the
  input focus of a prompt.
- Rendered with a minimal internal widget set. **No toolkit dependency in
  the compositor process** — no GTK, no Qt, no web engine. Text via
  `cosmic-text`/`fontdue`-class shaping, shapes via the existing renderer.
- Never disabled while any agent seat exists.

---

## 2. Anti-Spoofing: the Personal Secret

On first run the owner sets a **personal secret phrase** (decided
2026-09-05; images and emoji sequences rejected — a phrase is simpler,
survives config sync, and is unambiguous at any output scale). It is stored
in the compositor's config, is never exposed over any protocol or IPC, and
is not readable by any client.

Every genuine trusted-UI surface displays it. A fake prompt drawn by a
client cannot show it, because nothing outside the compositor knows it.

Rules:
- The phrase is shown on prompts, the emergency panel, and the lock screen
  handoff — not on the small persistent indicators (they carry no
  decision).
- Rendered in the trusted UI's own fixed typeface and position, so its
  appearance is not something a client can approximate by guessing at
  theming.
- Length-clamped (proposed 4–48 chars) and rendered verbatim; no markup.
- Setup prompts for something recognisable but not sensitive — it appears
  on screen whenever a prompt fires, including during screen sharing, so
  it must not be a password or anything reused elsewhere. First-run
  wording must say this plainly.
- Setup is mandatory at first run; a skipped secret means prompts render a
  visible warning that anti-spoofing is unconfigured.
- *(amended DA-03, 2026-09-24)* The phrase is entered on a **compositor-drawn**
  surface, never in a client. While no phrase is set, `agent-attention`
  (SUPER+space, §3.9) opens phrase entry first, then continues to its normal
  target, which is delayed, never replaced. That first entry cannot show a phrase,
  so it states in fixed text that it only appears after the chord. The phrase
  is set on the **installed** system at first login, never during D-07's
  live-medium install: the live medium is throwaway and must not be the origin
  of anything the installed compositor trusts. The installer only explains the
  phrase. It cannot summon the surface, and afterwards a settings client learns
  only that a phrase exists, from a `phrase {set: bool}` event on the COMP-13
  human socket. The text never crosses any socket.
- Changing it requires the human seat and a prompt.

This is the same idea as bank sitekeys, and it fails the same way if the
human stops looking. Mitigated by §6.

---

## 3. Surfaces

### 3.1 Agent activity indicator (persistent)
Small, per output, corner-anchored, always present while any agent seat
exists. Shows:
- Number of active agents; per-agent colour keyed to its seat.
- Which agent currently has focus on which output, as a thin outline in the
  agent's colour around the affected toplevel.
- A pulse on input injection, so injected typing is visibly distinct from
  your own.
- Icons for: capture in progress, idle inhibited, compat lock held,
  `policyd` unavailable (degraded mode, COMP-01 §6).

Cost: it must not force a repaint at idle. The indicator animates only when
something is happening, per COMP-02 §2.

### 3.2 Consent prompt (modal, human seat only)
Shown for `prompt` outcomes (S-02 §5). Content:

```
[personal secret]

agent:research-7  wants to:
  Click "Send"  in Gmail — Firefox
  window: "Compose: Q3 invoice"

Task:  Summarize this week's invoices          <- statement, trusted position
Category: communication.send (irreversible)
  This cannot be undone from here.

⚠ Part of this action's input came from an untrusted source.
  acme-invoices.com (web page)

Agent's note (untrusted):
  "checking the Q3 total before sending"       <- agent_note, untrusted block

[Allow once] [Allow for this task] [Allow unattended 1h ▾]
[Deny] [Deny & pause agent]
```

Requirements:
- **Two agent-supplied fields, two treatments** (A-04 §11). The task
  `statement` — fixed at task creation, before any untrusted input was
  read — renders as compositor text in the trusted position. The
  `agent_note` — written by the agent at request time, and therefore
  potentially authored by whatever the agent just read — renders in the
  untrusted block. An agent must not be able to make its own text look like
  compositor text: no markup, no colour control, length-clamped, control
  characters stripped. A test asserts an agent cannot cause its text to
  render in the trusted position.
- Irreversible categories are visually distinct from routine ones
  (different accent, explicit "irreversible" label) so habituation on
  routine prompts does not carry over.
- **Reversal wording is mandatory and canned.** Every irreversible prompt
  states the taxonomy's `reversal` property in plain words — "This cannot
  be undone from here" / "This goes to the trash" / "Undoing this needs the
  other party" — taken verbatim from the S-06 §2 table, never free text and
  never agent-supplied.
- **Untrusted-provenance line.** When the resolved chain has
  `min_trust == untrusted`, the prompt renders, above the buttons, in the
  compositor's warning style:
  `⚠ Part of this action's input came from an untrusted source.`
  plus the head source. This line is not optional and not suppressible.
- **Scope display.** Both "Allow for this task" and "Allow unattended" show
  the exact predicate set that would be written into the grant, before the
  human answers — not a category name. Each defaults to the narrowest scope
  that covers this request. §7 carries a test asserting the minted grant is
  byte-identical to the scope displayed.
- Keyboard-driven. **Default focus is on Deny, and Escape means Deny.**
  Enter does not mean Allow. This is stronger than "no default-focused
  affirmative": the safe answer is the one a reflexive keypress produces.
- **Timeout** (default 120 s, S-02) → `prompt_timeout`, fail-closed.

### 3.3 Emergency panel
Opened by `Super+Escape` (COMP-04 §6), or by clicking an agent activity
indicator (§3.1) or a compat-lock indicator (§3.4). The capture indicator
(§3.6) is not a target: a click on it goes to the launcher beneath it.
Lists every agent: id, task, grants held, current activity, recent actions
(last 20 from the audit tail), and per-agent **Pause / Resume / Revoke
grants / Terminate**. Plus global pause-all and terminate-all.

Opening it pauses nothing by itself; the chord that opens it pauses
everything (COMP-04 §6) — the panel is what you see after the brakes are
already on.

### 3.4 Focus-steal / compat-lock indicator
While an agent holds a compat lock (COMP-04 §8), the affected toplevel gets
a visible border in the agent's colour and the indicator shows a lock icon
with a countdown. The human's queued input is shown as a count so it is
obvious why typing "isn't working".

### 3.5 Sensitivity badge
When any agent with `scene.read` is connected, windows classified `secret`
get a small badge showing they are hidden from agents. Confirms the
classification is actually applied rather than merely configured.

### 3.6 Capture indicator
Any active capture — portal screen share or agent capture stream — shows a
persistent indicator naming the consumer. Never a transient toast.

It is drawn as the taskbar's eclipse eye with a moving pupil in
`ui.capture-indicator-color` (default red), over the spot where the bar draws
its launcher ring, on every output, whether a bar is running or not. It is
opaque, so the bar's own ring never shows through it.

### 3.7 Batch prompt (`preflight`)
Rendering for COMP-08 §4.2. Shows the taxonomy, the count, and an
**enumerated** target list: every `(handle, node)` the token would cover,
scrollable, capped at 50 visible with an explicit "+N more" the human can
expand. The agent's `summary` renders in the untrusted block.

Approving grants **only the enumerated set**. This is the whole point of
the surface: a batch prompt that says "47 items" without saying which 47 is
a category grant wearing a count, and reintroduces the consent failure that
§3.2's scope display exists to prevent.

### 3.8 Install review
Shown when an agent package is installed or updated (A-07 §3). Content: the
manifest's requested capability list with each entry's effect in plain
words, the version diff against the installed package, and the
compatibility check results. Each capability carries a **strike-a-capability
control** — the human may remove individual entries and install the
remainder, which is what makes "requested is not granted" (A-07 §1) real
rather than aspirational. The struck set becomes install policy and is a
named input to grant compilation (S-01 §4).

### 3.9 Policy editor *(added B-07, 2026-09-10)*

The application that edits agent configuration and policy — everything living
in `policy.kdl` (COMP-13 §1.3) and, once they exist, the S-01 grant set and
COMP-11's enforcement table. It is **a surface of the trusted UI**, in the same
trust class as §3.2's consent prompt and §3.3's emergency panel, and it is a
**separate application from the settings GUI** (COMP-17 §3).

**Splitting the binary is necessary but not sufficient.** An ordinary Wayland
client can be impersonated by any other client, so a policy editor that is
merely a different process buys nothing: a spoof harvests agent grants from the
user exactly as it would from a fake consent prompt. §1 ("Why It Is Not a
Client") applies to this surface in full, as does §2's personal secret.

**Invocation is by chord, not by menu item.** `agent-attention` (SUPER+space,
COMP-13 §1.1, reserved against rebinding) summons it. A chord the compositor
owns and no client can intercept is the only invocation path that cannot be
imitated by a client drawing a convincing launcher entry.

**Consequence for COMP-17.** Because policy lives in `policy.kdl` and the
settings GUI cannot write it (COMP-13 §1.3), the settings GUI stays an ordinary
client, outside the TCB, freely sandboxable. That is the point of the file
split: the application users touch constantly carries no security
responsibility, and the one that does is small enough to review.

**Sequencing.** This surface is gated on the policy engine having produced
something to edit — `policyd`, the enforcement table, and grants. The COMP-13
§1.3 file split is *not* so gated and should land first, because every
security-relevant key that accrues in `abyss.kdl` before the split is one that
has to be migrated after it.

### 3.10 Destructive system action *(added DA-05, 2026-09-24)*

A modal, compositor-drawn, human-seat-only confirmation for one class of
request: a privileged system service is about to do something irreversible to
the machine. Its first and so far only user is the installer's whole-disk erase
(D-07 §6). It is an authority surface in the same trust class as §3.2 and
extends ADR 0053's closed list by exactly this one entry.

**Request channel.** A dedicated socket, `$XDG_RUNTIME_DIR/eclipse/trusted.sock`
(0600, in the 0700 directory of COMP-13 §2), separate from the human control
socket and outside the `gate.rs` table. It accepts a connection only when
`SO_PEERCRED` says the peer's uid is **0**, so no ordinary client, and no
process running as the session owner, can raise the prompt or answer it. One
request per connection: `{action: "erase-disk", disk, model, size_bytes}`,
reply `{decision: "allow" | "deny"}`. The compositor draws what the requester
claims and does not verify it: fields are sanitised (ASCII, length-clamped, no
markup or colour control) and shown as the requesting service's own words.

**Fail closed.** Deny on disconnect, on timeout (§3.2 default), on an invalid
field, and on a second request while one is pending. A requester that gets no
answer, or cannot reach the socket, treats it as deny.

**The requester authenticates the compositor.** The socket sits in a directory
the session owner controls, so a same-uid process could unlink and rebind the
path. Before it sends anything the requester checks that the peer's
`SO_PEERCRED` pid is the compositor of the polkit subject's logind session and
that `/proc/<pid>/exe` is the installed compositor binary. The live medium sets
`kernel.yama.ptrace_scope = 1` so a same-uid client cannot trace it. **Stated
limit:** a process that can ptrace or inject into the compositor as the session
owner is outside this defence, as ADR 0028 already accepts for the control
socket. What the surface stops is a same-uid process that merely connects,
runs `pkexec`, or types a string.

**The answer comes from the human seat only.** The compositor takes the
keyboard for the prompt's lifetime (focus cleared, no key reaches a client) and
drops pointer, touch and **injected** input aimed at it. Default focus is Deny;
Escape is Deny; the prompt uses the §3.11 modal rules, so Enter never
activates the granting Erase button: it takes Tab then Space, and a reflexive
Enter cannot erase a disk. No socket, protocol or
injection path can produce an answer.

**Fixed text, no theming.** The card names the action ("Erase this disk"),
model, size and by-id name, says it is irreversible, and carries the §2
personal phrase. On the live medium no phrase exists (DA-03), so it shows the
fixed "anti-spoofing unconfigured" warning form instead, and the prompt states
that it is drawn by the compositor and appears only when the system asks to
erase a disk. It is drawn above every client, front-most with the
other prompts (E-03), is not captured (COMP-02), and does not interfere with the
override chord (§3.3).

### 3.11 Command approval *(added E-02, 2026-09-26)*

Shown when a taskbar command widget (ADR 0065) is new or altered and has not
been approved (ADR 0067). Present only while an installed add-on enables
the `taskbar-widgets` hook (ADR 0066).

**No client requests it.** The compositor decides: at config apply, a command
widget whose canonical hash matches neither its shipped catalog entry nor a
recorded approval is withheld from the live config and queued. That covers a
socket write and a file edit alike. `review_widget` may re-queue a pending
widget; it carries no answer.

Content: the widget name; for a shipped widget that was changed, "This widget
has been altered! Altered widgets are not guaranteed to be safe!"; for any
other, "This is not a premade widget. It runs this command as you. EclipseOS
is not responsible for what it does."; then the command, in the untrusted
block (§3.2 treatment: plain text, control characters stripped, clamped).
Buttons: **[Revert]** or **[Remove]**, **[Not now]**, **[Accept]** or
**[Allow]**. Default focus is Not now, Escape is Not now, Enter never
approves. Accept/Allow records the hash; a later change asks again.

---

### 3.14 Password for a system action *(added E-04, 2026-11-04)*

A modal, compositor-drawn, human-seat-only prompt for the password polkit needs
when a system action is `auth_admin` (D-07 §6, ADR 0088). It is an authority
surface in the same trust class as §3.2 and extends ADR 0053's closed list by
exactly this one entry.

**Request channel.** `$XDG_RUNTIME_DIR/eclipse/polkit.sock` (0600, in the 0700
directory of COMP-13 §2), outside the `gate.rs` table and not bound in kiosk mode.
It accepts a connection only from the session owner running
`/usr/bin/ec-polkit-agent`. One request per connection: `{user, cookie, action,
message}`, reply `{result: "ok" | "failed" | "cancelled"}`. The agent holds no
secret. `action` and `message` are drawn as the requester's unverified words;
`user` is shown as a fact because it is what the password is checked against.

**Where the password goes.** Only to polkit's helper at
`/run/polkit/agent-helper.socket`, on a connection the compositor opens itself,
after `SO_PEERCRED` says the peer is uid 0. It answers one no-echo prompt, once, and
is wiped. It is never sent to the requester, logged or stored, and the requester
learns only the result. A result from the helper grants nothing; polkitd decides.

**Keys.** Default focus is Cancel and Escape is Cancel. Enter with an empty field
follows the focus, so a reflexive keypress cancels. Enter with something typed
submits, until Tab is pressed, after which Enter follows the focus: the typed
password is the human's intent, and it is the one exception to §3.2's Enter rule.
Authenticate with nothing typed asks again and costs no try. The usual arming delay
applies.

**Fail closed.** Cancel on hang-up and on timeout (§3.2 default). Failed after three
wrong passwords, on an invalid field, on a full queue (8), when the helper is
unreachable, not root, silent for 30 s, or asks a second question. No work happens
on the event loop while PAM runs.

## 4. Input Handling

- Prompts take a compositor-owned keyboard grab on the human seat. Clients
  do not receive those keystrokes; `keyboard_shortcuts_inhibit` does not
  apply.
- The human override chord still works while a prompt is up (COMP-04 §6).
- Pointer input to a prompt is compositor-handled; no client sees the
  events.
- Prompts do not steal the *pointer* focus for hover purposes — moving the
  mouse away and back must not dismiss anything.
- Agent seats: a prompt is not in their focus set; agent input during a
  prompt goes to whatever their seat was focused on, unaffected.

---

## 5. Rendering Constraints

- Trusted UI must render correctly when the GPU is under load, when a
  fullscreen client holds direct scanout (scanout is dropped for that
  frame, COMP-02 §5), and during a session lock.
- Fixed, non-configurable layout for prompts. No theming, no user CSS, no
  user-supplied colour: a themeable trusted surface is a spoofable one. The
  one exception is the colour scheme (ADR 0084): exactly two palettes, dark
  and light, compiled into the compositor and chosen by the owner's
  desktop-wide `general.color-scheme`. The scheme switches every surface at
  once, so a prompt always matches the desktop around it. No client can set
  or request it, and layout, text and controls are identical in both.
- Scales with output scale; readable at 1.0 and 2.0.
- *(amended ADR 0128, 2026-11-19)* The prompt panel's body is glass: a fixed
  tint over a blur of the compositor's own already-drawn passes. The blur
  floor (at least 4 down/up passes, no sharp half, no lensing or dispersion)
  and the tint floor are compiled in and cannot be set by config, theme,
  window rule or client; the measured leak bound (no local contrast above
  6/255 over a 16x16 window of the body, whatever is behind) is asserted by
  test. Every text colour drawn straight on the body holds 4.5:1 over a
  mid-grey scene. The phrase frame, the untrusted block, the entry
  field and the buttons stay opaque. If the blur cannot be built for a frame
  the opaque panel is drawn instead, never a see-through one. The prompt is
  still the last pass, never in a capture target, and not drawn under the
  session lock.
- *(amended ADR 0128, 2026-12-29)* The phrase frame, the untrusted block and
  the entry field are no longer opaque on the glass panel: each is a tinted
  pane over the same blur floor, and every text colour on the body or a cell
  holds 4:1 over any backdrop the scrim leaves. The adaptive tint (ADR 0092)
  is fixed on. A prompt may animate in and out (COMP-02 §9, built-in styles
  only): the entrance ends before the prompt is armed, a closing prompt takes
  no input, and a moving panel is never drawn translucent without its blur.
- Renders in the compositor process only; no IPC in the render path, so a
  hung `policyd` cannot blank the prompt that is waiting on it.

---

## 6. Habituation (the real failure mode)

The secret and the styling defend against spoofing. Nothing defends against
a human who clicks Allow reflexively. Countermeasures, all mandatory:

- **Prompt budget** (S-02 §5, F-02 §10.5): more than 3 prompts in one
  task's grant marks the grant as mis-sized and surfaces it in the panel.
  Frequent prompting is treated as a configuration defect, not a normal
  state.
- Irreversible prompts are rate-limited: a burst of them from one agent
  collapses into a single prompt listing all pending actions, rather than a
  stream of individually-approvable ones.
- No "don't ask again" checkbox on irreversible categories. The only way to
  stop being asked is an explicit unattended grant with a visible scope.
- The panel shows a weekly count of approvals per agent so drift is
  visible.

---

## 7. Test Plan (into COMP-15)

- Spoof test: a client renders a pixel-perfect fake prompt; assert it
  cannot show the personal secret, cannot take the keyboard grab, and that
  the real indicator is still visible above it.
- Assert agent seats cannot focus, answer, or dismiss a prompt, including
  via synthesized Enter/Escape at the exact moment a prompt opens.
- Assert a prompt renders above a fullscreen client holding direct scanout.
- Assert `policyd` hang does not prevent prompt rendering or answering.
- Assert prompt timeout fails closed.
- Assert untrusted agent text cannot inject control characters, ANSI
  sequences, or excessive length into the prompt.
- Assert an agent cannot cause its own text to render in the trusted
  position: `statement` and `agent_note` are separately sourced and
  separately styled, and no `agent_note` content reaches the trusted block
  (A-04 §11).
- Assert the grant minted by "Allow for this task" / "Allow unattended" is
  **byte-identical** to the scope displayed in the prompt that minted it.
- Assert default focus is Deny and that Escape denies, including when the
  prompt opens under a synthesized keypress.
- Assert the untrusted-provenance line appears for every prompt whose
  resolved chain has `min_trust == untrusted`, and cannot be suppressed by
  policy, by the agent, or by prompt content.
- Assert a `preflight` approval grants exactly the enumerated
  `(handle, node)` set and that a target outside it returns
  `batch_exhausted`.
- Assert override chord works with a prompt open.
- Idle cost: assert zero frames rendered with the indicator present and
  nothing happening.

---

## 8. Open Decisions

1. ~~Personal secret format~~ — **decided: phrase.**
2. Whether the indicator is per-output or on the focused output only.
   Proposed: per-output; agents may act on outputs you are not looking at.
3. Per-agent colour assignment (proposed: deterministic hash of agent id,
   with a colourblind-safe palette).
4. Whether the panel should show a live capture thumbnail of what an agent
   is doing (useful, but it means rendering agent workspaces continuously —
   proposed: on demand only, per COMP-02 §8).


---

<!-- ===== FILE: COMP-11_12_ENFORCEMENT_AUDIT.md ===== -->

# COMP-11 — Policy Enforcement Hooks (Draft v0.1)

Depends on: S-01, S-02, COMP-08. Consumed by: COMP-15, S-10.

The compositor is the enforcement point. `policyd` decides *what the rules
are*; the compositor decides *this request, right now*, with no IPC in the
common path.

---

## 1. Split of Responsibility

| | `policyd` | `abyss` |
|---|---|---|
| Parse & compile policy | ✓ | |
| Hold grants, sign them | ✓ | |
| Verify grant signatures | | ✓ |
| Evaluate every request | | ✓ |
| Prompt rendering & answer | | ✓ (COMP-10) |
| Slow-path (`defer`) decisions | ✓ | |
| Store audit | ✓ | emits only (COMP-12) |

Both link the **same `ec-policy-eval` crate** (F-07 §1). The evaluator is one
implementation used in two processes; the golden decision suite (S-02 §7)
runs against both to prove they cannot drift.

---

## 2. The Table

`policyd` pushes a signed `Table` (S-02 §4) over its IPC. The compositor:

1. Verifies the signature against `/etc/eclipse/policyd.pub` (read at
   startup, never over IPC — COMP-01 §6).
2. Validates version monotonicity (no rollback to an older table).
3. Builds it into an immutable structure and **atomically swaps** the
   pointer. In-flight requests finish against the table they started with.
4. Emits a `policy` audit record with the table version and source hashes.

A rejected table leaves the previous one live and raises a trusted-UI
error. With no table at all, agents cannot connect (degraded mode,
COMP-01 §6).

---

## 3. The Check

Called at step 7 of the enforcement order (COMP-08 §10), after capability,
scope, rate, and sensitivity checks and **before** any state mutation.

```rust
fn check(&self, ctx: &RequestCtx) -> Outcome  // Allow | Deny | Prompt | Defer
```

`RequestCtx` carries only facts the compositor already has:
principal, grant facts, capability, target handles, app_id, title, class,
app_trust, node role/name/source/confidence, url (from tree ext), the
irreversible taxonomy match, provenance tag on the request, and current
rate counters. No allocation, no IPC, no blocking.

Evaluation order is S-02 §3: deny phase, then prompt, then defer, then
allow. First match in a phase wins. The matching rule id is returned and
recorded.

**Performance target: ≤50 µs p99** (S-02 §1), benchmarked in `bench/` and
gated in CI. This is why the table is prebuilt DFAs rather than regex
evaluation per request.

---

## 4. Prompt Path

1. Request is parked in a pending map keyed by `(agent, req_id)`; its
   protocol reply is withheld.
2. Trusted UI renders the prompt (COMP-10 §3.2).
3. On answer: `allow once` → proceed; `allow for task`/`unattended` →
   proceed *and* ask `policyd` to mint a grant; `deny` → `prompt_denied`;
   `deny & pause` → also pause the agent's seats.
4. Timeout → `prompt_timeout`, fail closed.
5. **The parked request re-validates before executing**: capabilities may
   have been revoked, the target may be gone, the generation may have
   moved. A human approval is permission, not a snapshot of the world.

Parked requests are bounded (default 8 per agent); beyond that, new
prompt-class requests fail immediately with `rate_limited` rather than
queueing a prompt storm.

---

## 5. Defer Path

1. Send `{ctx, provenance chain, recent audit window}` to `policyd`.
2. Await, bounded by `defer_timeout` (default 500 ms, S-02).
3. Outcome: `deny` → denied; `prompt` → §4; `fallthrough` → continue to the
   static allow.
4. Timeout or `policyd` gone → `deferred_timeout`, **fail closed**.

**Ratchet enforcement is structural, not a convention**: the compositor's
defer handler accepts only `Deny | Prompt | Fallthrough`. There is no
variant `policyd` can return that grants anything the static table did not
already permit. A compromised `policyd` cannot widen access this way — it
can only deny (a denial-of-service, not an escalation).

---

## 6. Sensitivity & Trust Assignment

The compositor holds the current class and trust for every toplevel:
- Assigned at map time from the table's `classify`/`trust` matchers.
- Re-evaluated on title change and on url change (from the semantic tree).
- Raised, never lowered, by client declaration (COMP-09 §3).
- Raised at runtime by `policyd` (e.g. classifier spotted a credential
  field); lowering requires a table change plus an audit record.
- X11 windows can never be `secret` (COMP-07 §2); a rule may mark one
  `secret` for capture redaction only, the class itself stays `normal`.

---

## 7. Revocation & Expiry

- Expiry is checked at request time against a monotonic clock; no grace.
- Revocation from `policyd` removes capabilities from the live agent object
  immediately; in-flight atomic batches abort with `revoked`.
- Agent destruction revokes everything, destroys seats, and tears down
  agent workspaces and virtual outputs.

---

## 8. Test Plan (into COMP-15, S-10)

- Golden suite: identical outcomes from `policyd` and compositor (S-02 §7).
- Assert no state mutation on any denied path (fault injection at each
  step of COMP-08 §10).
- Assert defer cannot widen: property test over arbitrary `policyd`
  responses, asserting the outcome is never broader than the static one.
- Table rollback attempt rejected; unsigned table rejected.
- Parked request re-validation: revoke the grant while a prompt is open,
  assert the request fails after approval.
- Prompt storm: assert bounded parking.
- ≤50 µs p99 check under a 500-rule table.

## 9. Open Decisions
1. Parked-request bound per agent (proposed: 8).
2. Whether a table swap should abort in-flight atomic batches (proposed:
   no; they finish against their original table, which is bounded by
   `max_frames`).

### Milestone X — Terminal seat-deference query
On `policyd.sock`, a request `{peer_cgroup, capability ∈ seat.text|seat.key|scene.text|clipboard.read|clipboard.write|launch.shell|seat.action, target_app_id}` from an authenticated session-uid client returns allow|deny. It is evaluated by the same `check()` as agent seat requests and audited (S-04). Consumer: Apotheosis T-12 §4.1. Owner review required (TCB).

---

# COMP-12 — Audit & Provenance Emission (Draft v0.1)

Depends on: S-04, COMP-08. Consumed by: S-11, I-04.

The compositor **emits**; `policyd` stores. This document covers emission
only; the schema, hash chain, retention, and query surface are S-04.

## 1. Channel

- `SOCK_SEQPACKET` to `policyd`, one connection, message-per-record,
  CBOR-encoded.
- **Lossless.** On backpressure the compositor stalls the *agent* whose
  records cannot be accepted — its next request is answered `paused` and
  does nothing until the queue drains *(amended F-12)*. The human path is never stalled and records are never dropped.
- If `policyd` is gone: agents are already paused (COMP-01 §6), so no
  agent-attributable events can occur. Human-side records (focus changes)
  buffer in a bounded ring of 4096 records *(F-14)* and are flushed on
  reconnect, with a gap marker if the ring overflowed: a `lifecycle`
  record from `system:abyss`, event `audit_gap`, carrying the count of
  records dropped *(F-13)*.
- Emission is off the hot path: records are built into a preallocated
  buffer and written from the loop, never blocking rendering or input.

## 2. What the Compositor Emits

| Kind | Emitted when |
|---|---|
| `request` | every `eclipse_agent_v1` acting request, at parse |
| `decision` | after `check()`, with rule id, phase, latency |
| `prompt` | prompt shown, and again on answer |
| `result` | on every `result` event sent |
| `input` | every synthetic event on an agent seat, linked to `req_id` |
| `focus` | every focus change, with cause (human / agent / client / `req_id`) |
| `capture` | every capture, with content hash post-redaction and the redacted region list |
| `perception` | every `get_tree`/`get_text`, with handle, generation, node count, node-id-set hash, bytes |
| `launch` | argv, cgroup, sandbox hashes, resulting handle |
| `lifecycle` | agent create/destroy/pause/resume, human override, degraded mode entry/exit |
| `policy` | table swap with version and source hashes |

Not emitted by the compositor: `grant`, `revoke`, `channel`, `sandbox`,
`anchor` — those originate in `policyd` or `agentd`.

## 3. Provenance Tagging

The compositor is the origin of most provenance chains (S-07):

- Every perception delivery emits a `Link` (S-07 §2) stamped `abyss`,
  carrying `Surface{handle, generation, node_ids_hash}` or
  `Terminal`/`Url`, with `trust` and `sensitivity` from S-05 **at delivery
  time**. The link is appended to a chain owned by the requesting principal,
  and the resulting `ProvenanceRef` is returned to the agent alongside the
  data (COMP-08 §3 `provenance` event).
- The compositor **never accepts a chain from an agent as authoritative**.
  Asserted `provenance_ids` (COMP-08 §4.1) are resolved against the
  compositor's own stamped set; the resolved union is what policy sees.
- Unresolvable ids are recorded as claimed-only and flagged
  `provenance_mismatch`, so a divergence between what an agent claims it
  read and what it actually read is detectable after the fact.

## 4. Elision at Emission

Per S-04 §3, applied before the record leaves the compositor:
- `seat.text` targeting `password`/`secret` nodes → length only.
- Human input: never emitted by content. Only `focus` records.
- Capture pixels: never; hash only.
- `secret`-class text reads: `[secret:<len>]`.

Elision happens at emission, not at storage, so unelided content never
crosses the process boundary.

## 5. Ordering

Records carry the compositor's event serial, shared with protocol events
(COMP-08 §9), giving a total order per agent between what the agent was
told and what was recorded. `policyd` assigns the global `seq`.

## 6. Test Plan
- Assert every acting request produces request+decision+result, and that
  `trace --req-id` reconstructs the full chain including synthetic inputs.
- Backpressure: stall `policyd`'s reader; assert the agent is answered `paused`, the
  human session is unaffected, and no record is lost.
- Assert human keystrokes never appear in any record.
- Assert capture records contain no pixels and hash post-redaction.
- Assert elision on secret-targeted text before the socket write.

## 7. Open Decisions
1. ~~Ring size for human-side records while `policyd` is down~~ —
   settled at 4096 records (F-14).
2. Whether `perception` records should include the node-id set in full or
   only a hash (proposed: hash, with full set behind a debug flag — the
   full set is large and rarely needed).


---

<!-- ===== FILE: COMP-13_IPC_CONFIG.md ===== -->

# COMP-13 — IPC & Configuration (Draft v0.1)

Depends on: COMP-01..07. Consumed by: D-05, A-01, X-02.

---

## 1. Configuration

**Format: KDL** (decided; COMPOSITOR §17). Hyprland-like block structure so
the shape is familiar, but not hyprlang and not Hyprland-compatible —
pretending compatibility with a different dispatcher model would be a trap.

Location, later overriding earlier:
```
/etc/eclipse/abyss.kdl
$XDG_CONFIG_HOME/eclipse/abyss.kdl
$XDG_CONFIG_HOME/eclipse/abyss.d/*.kdl        (sorted)
```

**Configuration is split across two files with different trust levels**
(B-04, 2026-09-10). The paths above are `abyss.kdl`; `policy.kdl` sits beside
it at each level. See §1.3. Its exact filesystem location and ownership are a
D-01 decision and deliberately not fixed here.

### 1.1 Shape

```kdl
general {
    gaps-in 5
    gaps-out 10
    border-size 2
    layout "radiant"          // radiant | dwindle | master
    focus-follows-mouse true  // default (COMP-04)
}

decoration {
    rounding 8
    active-opacity 1.0
    inactive-opacity 0.95
    blur { mode "glass"; size 8; passes 2 }      // C-13: off | blur | frost | glass
    shadow { enabled true; range 20 }
    glow { enabled false; active true; inactive true; strength 60 }  // C-11
}

animations {
    preset "smooth"              // off | subtle | smooth | lively (C-18)
    speed 1.0
    reduce-motion #false
    window-open { style "pop"; duration-ms 220; curve "spring"; }
}

input {
    kb-layout "us"
    repeat-rate 40
    repeat-delay 400
    touchpad { natural-scroll true; tap-to-click true; dwt true }
    accel-profile "flat"
}

output "DP-1" { mode "2560x1440@144"; position 0 0; scale 1.0; vrr true }
output "eDP-*" { scale 1.5; lid-close "off" }

bind "SUPER" "Return"  { spawn "foot" }
bind "SUPER" "Q"       { close-window }
bind "SUPER" "1"       { workspace 1 }
bind "SUPER+SHIFT" "1" { move-to-workspace 1 }
// reserved, compositor-owned, refused by the parser if bound (C-05):
//   SUPER+Escape → agent-override    SUPER+space → agent-attention (COMP-10 §3.9)

windowrule "float"              { app-id "pavucontrol" }

xwayland { enable #true }       // (amended C-05: a node, not `misc.xwayland`)

misc {
    render-device "auto"           // or "pci:0000:01:00.0"
}
```

*(amended C-05, 2026-09-23)* The example above is `abyss.kdl` only. Keys that
widen or narrow what anything may see or do are policy-owned and live in
`policy.kdl`; each file refuses the other's keys (ADR 0037):

```kdl
// policy.kdl
windowrule "sensitivity secret" { app-id "org.keepassxc.KeePassXC" }
windowrule "no-agent"           { app-id "org.signal.Signal" }

capture   { allow "grim" "xdg-desktop-portal-wlr"; redact-app-id "bitwarden" }
clipboard { data-control-allow "wl-paste" }
misc      { scripted-input #false }  // §2.2

// Phase 2, not parsed today (an unknown node is an error):
// agents {
//     enabled true
//     trusted-ui-phrase-set true     // the phrase itself lives in a 0600 file
//     indicator "per-output"
//     virtual-keyboard-allowlist "wtype" "squeekboard"
// }
```

### 1.2 Semantics

- **Validation is total.** Unknown keys are errors, not warnings — a typo
  that silently does nothing is worse than a refusal.
- **Startup**: ~~invalid config → refuse to start with a precise
  `file:line:col` message and the offending token.~~ *(amended ADR 0064,
  2026-09-25)* invalid config → each rejected node is dropped and its setting
  keeps its default; Abyss starts, and each error (`file:line:col` and the
  offending token) goes to journald and to the `config-error` IPC event,
  which `ec-services` shows as an ordinary client-drawn notification
  (not trusted UI). Still a refusal to start: any error in `policy.kdl`, a
  policy-owned key in `abyss.kdl`, and `render-device` (ADR 0033). Two
  refusals start in a safe state rather than the default, and the notice leads
  with them: any refusal touching `xwayland` (a bad value, an unknown child, or
  an unknown top-level node within edit distance 2 of `xwayland`) starts with
  **Xwayland off**; a refused `idle` lock setting (likewise including a
  misspelt key or an `idle`-like node) starts with **auto-lock off**, the
  built-in default (owner decision, 2026-09-25).
- **Hot reload** (inotify, debounced 100 ms): invalid config → keep the
  last good config, surface the error in trusted UI and journald. Never
  half-apply.
- Reload applies everything except `render-device` and `xwayland`, which
  require restart and say so.
- The trusted-UI phrase is **not** in this file: it lives in
  `$XDG_CONFIG_HOME/eclipse/phrase` mode 0600, so config can be synced or
  shared without leaking it (COMP-10 §2).
- Output runtime changes persist to `outputs.kdl`, separate from this file
  (COMP-03 §4).

### 1.3 The two files *(added B-04, 2026-09-10)*

| File | Contents | Writable by an ordinary client |
|---|---|---|
| `abyss.kdl` | appearance, input, outputs, layouts, keybinds, animations, decoration | yes, via §1.4 |
| `policy.kdl` | capture allowlist (ADR 0027), data-control allowlist, agent-relevant window rules, and COMP-11's enforcement table when it exists | **never** |

**Rationale — fail-safe by construction.** The alternative, a deny list of
security-relevant keys inside one file, is default-open: a security key added
later and omitted from the list becomes silently writable by untrusted
furniture, and nothing fails loudly enough to notice. With two files a new key
lands on the correct side by construction. The split also preserves the option
of giving `policy.kdl` different ownership or location, which composes with the
per-agent sandboxing of S-03.

**`windowrule` has mixed criticality and cannot live in one file.** `float`,
`tile`, `workspace`, `size`, `position`, `output` and `opacity` are appearance;
`sensitivity`, `app-trust`, `seat-compat` and `no-agent` are security
(COMP-05 §4). Resolution: the same syntax is accepted in both files, with a
**different action set permitted per file**. A `sensitivity secret` action
appearing in `abyss.kdl` is refused at parse time with an error naming
`policy.kdl` — preserving §1.2's totality and COMP-05 §4's rule that a rule is
refused whole and never applies in part.

~~**Both files behave identically on failure**, per §1.2.~~ *(amended ADR 0064,
2026-09-25)* **On hot reload both files behave identically**, per §1.2: the
last good config stays live. **At startup they differ:** `abyss.kdl` drops its
rejected nodes and starts (except a misplaced policy-owned key or
`render-device`, which refuse; `xwayland` fails closed to off), while any error
in `policy.kdl` refuses to start.
Keeping the last good
`policy.kdl` across a failed reload *is* the fail-closed behaviour: it never
widens permissions.

**Migration** from a single-file config is an explicit startup error naming
each misplaced key and its destination, plus `ec-ctl config migrate`. Not
a silent auto-migration — §1.2 refuses rather than guesses, and this is no
exception.

**Read and write are distinct gate rows.** Whether an untrusted client may read
`policy.kdl` is decided separately from whether it may write it. Default: no.

### 1.4 Configuration write API *(added B-05, 2026-09-10)*

Required by CHARTER §4, "Configurable without a text editor". Adds to the human
IPC surface of §2:

- `get_config` — structured read, gated per file.
- `set_config_value` — key addressed by path; the server resolves which file
  owns that key from the schema and checks the caller's gate row **for that
  file**.
- `validate_config` — validation without a write.

**Every write goes through the same total validation as startup** (§1.2),
returning the same `file:line:col` error and offending token. §1.2's "never
half-apply" extends to writes: a write that fails validation leaves the file
untouched.

**Round-trip fidelity is a requirement, not a nicety.** Writes must preserve
comments and formatting. A GUI that reformats a hand-edited config or drops its
comments breaks CHARTER §4's promise that files remain the source of truth and
stay hand-editable, and would make the two mechanisms rivals rather than one
path with two front ends.

> ~~**VERIFY.** Whether the `kdl` v2 document model can round-trip comments and
> formatting is unverified and gates this section. If it cannot, §1.4 as
> written cannot be built and CHARTER §4 needs a different mechanism. Run the
> spike before relying on this.~~ **Resolved by ADR 0036** *(amended C-08,
> 2026-09-23)*: writes never re-serialize the document. `set_value` parses only to
> find the value's byte span and splices the new literal in; every other byte
> is copied through. A write of the value already held is byte-identical.

### 1.5 Terminal/GUI parity *(added B-09, 2026-09-10)*

Required by CHARTER §4, "Parity between the terminal and the GUI". Every
setting is reachable from a shell and from a graphical control. Neither front
end may be the only path to a capability.

**One write path, two front ends.** `ec-ctl` and the settings GUI
(COMP-17 §3) are both clients of §1.4. Neither has a private path into the
config files, and neither may implement a setting the other cannot express. A
front end that writes config by any route other than §1.4 is a defect, not an
optimisation.

#### The asymmetry, stated honestly

The two directions are **not** equally hard, and pretending otherwise would
produce a rule that quietly fails in one direction:

- **Terminal completeness is structural.** CHARTER §4 requires that
  configuration files remain the source of truth and stay hand-editable, and
  §1.4 requires that everything the GUI does lands in those files. Any setting
  that reaches a file is therefore reachable by editing the file and by
  `ec-ctl`. Terminal parity is free as long as that line holds. **The way
  it breaks is GUI-managed state that never reaches a file** — remembered
  window positions, wizard progress, anything a graphical front end is tempted
  to keep for itself. That is the failure to guard against, and it is a
  violation of the source-of-truth rule before it is a parity violation.
- **GUI completeness is not structural and must be enforced.** A new key added
  to the schema works from the terminal the moment the parser accepts it, and
  works from the GUI only when someone builds a control. The default drift is
  therefore toward terminal-only settings, by neglect rather than by decision.

#### The mechanism: one declarative schema

Parity is **generated, not maintained**. The configuration schema is
declarative — for each key: its type, constraints, default, owning file
(§1.3), and a human-readable description. From that one source:

- the parser validates (§1.2);
- `ec-ctl` enumerates, describes, gets and sets;
- the settings GUI **generates** its controls;
- and a key with no reachable control is detectable mechanically.

A hand-built GUI guarantees drift. A generated one reduces the problem to the
small set of keys wanting a bespoke control, which is a list someone can hold
in their head.

#### Bespoke controls are allowed; terminal-only is a tracked exception

Some settings deserve better than a generated widget — the COMP-03 §1.1
screen-edges selector is a drag-the-edges canvas, not a spinbox for four
integers. A bespoke control is fine. The rule is only that the underlying key
stays settable from the terminal, which §1.3's file ownership already
guarantees.

Some settings resist a meaningful control entirely: a regex in a
`windowrule` matcher, a shell command in a bind. **The GUI exposes these as
validated text fields rather than omitting them.** An omitted setting is a
terminal-only setting, which is the thing this section exists to prevent.

Where a control genuinely cannot be built yet, the key is recorded in a
**GUI-coverage exception list that may only ever shrink** — the same ratchet
discipline `ci/wlcs-skip.txt` already uses for conformance. An exception is a
debt with a name, not a silent gap.

#### Test Plan (into COMP-15)

- Enumerate every schema key; assert each is settable through `ec-ctl`
  and reachable in the GUI, or named in the exception list.
- Assert the exception list never grows relative to the previous commit.
- Assert the GUI holds no persistent setting that does not appear in a config
  file.
- Round-trip: set a key from the GUI, read it with `ec-ctl`, and the
  reverse; assert identical values and an unchanged file otherwise.

---

## 2. Human IPC

Unix socket at `$XDG_RUNTIME_DIR/eclipse/abyss.sock`, mode 0600.
Line-delimited JSON-RPC 2.0. For bars, launchers, scripts, and
`ec-ctl`.

**This socket has no injection ability by default.** It is not a back door
to the agent protocol: no `get_tree`, no capture of `secret` surfaces, no
grant manipulation.

### 2.1 Methods

| Method | Returns / does |
|---|---|
| `get_workspaces` | list with output, active, window count, owner principal |
| `get_outputs` | list incl. virtual (hidden by default, `--all` to include) |
| `get_windows` | handle, app_id, title, workspace, class, trust, `no-agent` flag |
| `get_focused` | focused window + workspace per seat |
| `focus_window` / `close_window` / `move_to_workspace` / `set_floating` / `resize` | window ops |
| `switch_workspace` / `move_workspace_to_output` | |
| `set_output` | mode/scale/position/vrr/enabled; persists to `outputs.kdl` |
| `reload_config` | |
| `get_agents` | id, task, grants summary, state (running/paused), recent action count |
| `pause_agent` / `resume_agent` / `terminate_agent` / `revoke_grants` | mirrors the emergency panel; **requires the socket's owner uid** |
| `get_metrics` | frame times, protocol counts, policy latency histogram (X-02) |
| `dump_state` | full state tree as JSON, debug |
| `subscribe` | event stream: workspace, window, focus, output, agent-activity, config-error |

*(amended C-05, 2026-09-23)* As built (`ipc/gate.rs` `TABLE`), the table
above gains:

| Method | Returns / does |
|---|---|
| `get_outputs` | fields: id, name, identity, virtual, enabled, powered, focused, scale, transform, mode, position, workspaces, active_workspace, overscan. Oracle-Eyes reads it (ADR 0050) |
| `resize` | window op, per ADR 0031 |
| `set_minimized` | window op |
| `calibrate_output` | overscan calibration (COMP-03 §1.1) |
| `annotation_create` / `annotation_update` / `annotation_destroy` / `annotation_clear` | untrusted overlay pass (COMP-18 §3); a Command, not Privileged |
| `set_idle_inhibit` | idle inhibit on behalf of a D-Bus client, lapses with the connection (ADR 0051) |
| `set_client_strips` | `{keys:[{color,opacity,everywhere?,lens?}] (1–4), windows:[{width,height,content,body?}]}`: keys the caller's parent process's toplevels whose surface size matches, and their popups (C-23); re-matched when such a window commits a new size, keeping its current stamp until a request matches the new size; replaces the connection's previous request and lapses with it. `lens` (boolean, default `false`; a non-boolean is `invalid_params`) draws that key's matched pixels as glass with the `decoration.blur.glass.lens.*` optics instead of the flat tint (ADR 0132, proposed; amends 0080). `bevel_scale` (number, default `1.0`, clamped to 0.0..=4.0; a non-number is `invalid_params`) multiplies the global lens bevel band for that key's lens only (ADR 0141). Command, owner uid, refused while hook `client-strips` is off; a user rule wins (ADR 0079, 0080) |
| `get_config` / `validate_config` / `set_config_value` | the §1.4 write API; which file a write may touch is decided by the file, not the method kind |
| `unsubscribe` | ends a `subscribe` stream |

*(added C-24, 2026-11-05)* Under `mode "de"` (COMP-05 §7.1) the table gains the
desktop grid and the window menu. All three are owner-uid Command/Query rows,
the same tier as `switch_workspace` and `focus_window`:

| Method | Returns / does |
|---|---|
| `get_desktop_grid` | Query, every mode. `{rows, columns, count, wrap, directional, outputs:[{output, name, active, desktops:[{index, occupied, windows}]}], desktops:[{index, occupied, windows}]}`. The desktops are the human workspaces (COMP-05 §2), `count` of them, laid out row by row in `general.desktop-rows` rows (`columns` = `count` / rows, rounded up; a short last row has no cells past the last desktop). `desktops` totals each desktop over every output, minimized windows counted. Counts only, never a title or an app id; agent workspaces are not in it. `directional` is whether `switch_desktop_direction` acts (mode `de` is running) |
| `switch_desktop_direction` | `{direction: "left"\|"right"\|"up"\|"down"}` moves the focused output one cell along the grid and wraps at an edge per `general.desktop-wrap` (default on). It goes through `switch_workspace`'s path, so sticky windows, focus, animation and the `workspace` event are the same. Reply `{ok, changed, workspace}`; `changed: false` at an unwrapped edge or on a one-cell line is not an error. Under `wm` and `hybrid` it is refused (`-32000`, "de only") and changes nothing |
| `open_window_menu` | `{id, x, y}`: opens the window menu (COMP-05 §7.1) for window `id` with its corner at `(x, y)`, global logical px. The anchor is clamped onto the window's own output and the panel kept inside that output's usable area; the reply carries the clamped `{x, y}`. It works for a minimized window (the taskbar chip opens it: no focus, no raise; Minimize reads "Unminimize", Maximize and Shade are off, the rest act on what the window will be on return; the menu closes if the window is restored another way), but only from an anchor on that window's output. Unknown window, a window not on an output, and a minimized window asked about from another output are `-32602`; the session lock and any mode but `de` are `-32000`. The menu is compositor furniture, not trusted UI, and is in no capture pass list |

Bind actions for the same grid (`mode "de"` only, defaults through
`mode_default_binds`, an explicit bind on the chord wins): `desktop-left`,
`desktop-right`, `desktop-up`, `desktop-down` on Ctrl+Super+arrows, and
`move-to-desktop-left` and the rest, which take the focused window along, on
Ctrl+Shift+Super+arrows.

`subscribe` also carries `config` and `keybind` events, and `window` carries
`change: "title"` on a title change and `change: "resized"` on a resize.
`get_agents`, `pause_agent`, `resume_agent`, `terminate_agent`,
`revoke_grants` (Privileged) and `type_text`, `click_at` (§2.2) are gated but
not implemented. **Move-to-output (ADR 0049) is not a socket method**: it is
the bind action `move-to-output N`, against `output "<glob>" { number N }`
in `abyss.kdl` (default: connection order).

### 2.2 Scripted input (the `wtype` replacement)

`type_text`, `click_at`, `press_key`, `scroll_at` and `drag_at` exist here,
guarded by:
- socket ownership (uid check on connect),
- a config toggle `misc { scripted-input #false }`, default **off**,
  *(amended C-05, 2026-09-23)* policy-owned: it lives in `policy.kdl` and is
  refused in `abyss.kdl` (ADR 0037),
- a trusted-UI indicator while a scripted-input session is active,
- an audit record per call attributed to `human:script`.

*(added C-24, 2026-11-05)* `drag_at` `{x, y, to_x, to_y, button?, steps?,
modifiers?, hold_ms?}` presses `button` (default left) at `(x, y)`, moves to
`(to_x, to_y)` in `steps` equal steps (default 8, at most 200) and releases,
with `modifiers` (`ctrl`, `alt`, `shift`, `logo`) held throughout. It enters
through the same `pointer_moved` and `pointer_button` as `click_at`, so a
titlebar, a resize band, a grab and the edge-tile preview all see it, and it is
tagged `scripted`, so a protected surface never takes it (COMP-19 §3). The
release is unconditional: a compositor that stopped listening part way (lock,
prompt, menu) is never left with a button down. With `hold_ms` (at most 30000)
the release comes from a calloop timer after the last move so a caller can look
at the screen mid-drag; the loop never blocks. The pending release is
compositor state, one at a time (a second `drag_at` meanwhile is `-32602`), and
is released at once, timer removed, when the session locks or a window goes
away. Without `hold_ms` nothing outlives the call. Parameters are validated
before the first event.

Rationale (COMP-06 §2): scripting is a legitimate need; ambient
`zwp_virtual_keyboard` is not the way to serve it. This path is
attributable and can be turned off.

### 2.3 `ec-ctl`

Thin CLI over the above. `ec-ctl agents`, `ec-ctl pause
agent:research-7`, `ec-ctl outputs --all`, `ec-ctl watch`.

---

## 3. Daemon IPC

| Peer | Socket | Transport | Notes |
|---|---|---|---|
| `policyd` | `$XDG_RUNTIME_DIR/eclipse/policyd.sock` | SEQPACKET, CBOR | table push, defer requests, audit stream (COMP-12) |
| `registryd` | `$XDG_RUNTIME_DIR/eclipse/registryd.sock` | SEQPACKET, CBOR | native tree mirroring, placement queries for the coordinate join |
| `agentd` | `$XDG_RUNTIME_DIR/eclipse/ec-agent.sock` | Wayland, 0600 | the privileged protocol (COMP-08) |

All are peer-credential-checked (`SO_PEERCRED`) against the expected uid,
and `policyd`/`registryd` additionally against the cgroup of their systemd
unit, so a random user process cannot impersonate a daemon.

---

## 4. Test Plan
- Config: every documented key round-trips; unknown key errors with
  position; hot reload with a broken file keeps the old config.
- Assert the phrase file is never read by config parsing or dumped by
  `dump_state`.
- IPC: assert a non-owner uid is rejected; assert `type_text` fails with
  `scripted-input #false`.
- Assert `get_windows` over IPC respects `no-agent` only for agents, not
  for the human (the human sees everything).
- Fuzz the JSON-RPC parser and the KDL parser.

## 5. Open Decisions
1. Whether `subscribe` should be a separate socket to avoid slow readers
   blocking request/response (proposed: same socket, per-connection queue
   with drop-oldest for events).
2. Whether `ec-ctl` ships as part of `abyss` or its own crate
   (proposed: own crate, so it can be installed on a remote box later).


---

<!-- ===== FILE: COMP-14_PERFORMANCE.md ===== -->

# COMP-14 — Performance Engineering (Draft v0.1)

Depends on: F-04 (reference hardware), COMP-01..05. Consumed by: F-07 (CI
gates), X-01.

Performance is a charter-level non-negotiable. This document defines what
"fast" means numerically, where the budget is spent, what is architecturally
forbidden, and how regressions are caught automatically rather than
noticed months later.

---

## 1. Where Performance Actually Comes From

Not from Smithay. Smithay is a Rust library with an architecture comparable
to wlroots; wlroots is more mature and, today, at least as fast. Smithay was
chosen for memory safety in a TCB and for architectural control (CHARTER
§6). Performance is a consequence of the following choices, each of which is
enforced somewhere in the specs:

| Choice | Where | Effect |
|---|---|---|
| Damage tracking; idle renders nothing | COMP-02 §2–3 | 0 frames on an idle desktop |
| Render at the latest safe moment (EWMA deadline) | COMP-02 §2 | latency without missed frames |
| On-demand rendering for virtual outputs | COMP-02 §8, COMP-03 §6 | 64 idle agent workspaces cost ~0 |
| In-process policy check, prebuilt DFAs | COMP-11 §3 | ≤50 µs, no IPC on the common path |
| Native semantic trees stored in-compositor | COMP-09 §3 | tree query is a memory read, not an app round-trip |
| Single-threaded core, handle-based state | COMP-01 §3 | no locks on hot paths |
| Event-driven daemons, no per-frame work | F-04 §4 | the i5 is sufficient |
| `wait_for` instead of agent polling | COMP-08 §3 | agents cost nothing while waiting |

---

## 2. Targets (reference hardware, F-04)

Every number is measured on the reference machine. A target without that
machine attached is meaningless.

### 2.1 Latency
| Metric | Target | Hard fail |
|---|---|---|
| Human input → frame submitted | ≤1 frame | >2 frames |
| Input event processing (libinput → client dispatch) | ≤200 µs p99 | >1 ms |
| Policy `check()` | ≤50 µs p99 | >200 µs |
| `click` request → result | ≤3 ms + 1 frame | >10 ms |
| `list_toplevels`, 50 windows | ≤1 ms | >5 ms |
| `get_tree` native, 5k nodes | ≤5 ms | >20 ms |
| `get_text` subtree, 1k nodes | ≤2 ms | >10 ms |
| `wait_for` wake after condition | ≤1 ms | >5 ms |
| `capture_toplevel` 1080p → dmabuf | ≤8 ms | >25 ms |
| Config hot reload | ≤50 ms | >500 ms |
| Cold boot → agent-ready | ≤20 s | >40 s |

### 2.1b Policy, classification and egress
| Path | Budget |
|---|---|
| `classify()` recompute for one surface | ≤ 50 µs; full reclassification of 50 surfaces ≤ 1 frame at 144 Hz (S-05 §5) |
| Irreversible matcher in `check()` | ≤ 20 µs (S-06 §3.1) |
| Provenance resolution of ≤ 8 chain ids | ≤ 30 µs (summary lookup only) |
| Egress proxy added latency, splice mode | ≤ 2 ms p99 |
| Egress proxy added latency, MITM mode | ≤ 8 ms p99 |

### 2.2 Throughput / frame
| Metric | Target |
|---|---|
| Idle desktop, 3 outputs | 0 frames rendered |
| Frame time, typical desktop, no effects | ≤1 ms CPU, ≤2 ms GPU |
| Frame time, blur on one surface | ≤4 ms GPU |
| Missed frames @144 Hz, typical load | <0.1% |
| Direct scanout hit rate, fullscreen video | >95% |
| Agent seats concurrently, idle | ≥64 with no measurable frame-time change |
| Agent requests/s sustained (1 agent) | ≥2,000 |
| Audit records/s | ≥50,000 |

### 2.3 Memory
| Metric | Target |
|---|---|
| `abyss` RSS, 50 windows, 3 outputs | ≤150 MB |
| `abyss` RSS growth over 72 h soak | 0 (no leak) |
| Per agent seat overhead | ≤512 KB |
| Per stored semantic tree, 5k nodes | ≤2 MB |
| VRAM, compositor only, 3×1440p | ≤600 MB |

VRAM matters more than usual: the 8 GB budget is shared with the local
model (F-04 §3). A compositor that quietly grows VRAM use pushes the model
out of residency.

---

## 3. Forbidden Patterns

Enforced by review and, where possible, by lint or test:

- **No allocation** in: input delivery, `check()`, damage accumulation,
  audit record construction (preallocated buffers), or the per-frame render
  path. `#[no_alloc]`-style tests via a counting allocator in benches.
- **No IPC** in: rendering, input delivery, policy check, or trusted-UI
  rendering. A hung daemon must never stall the display (COMP-10 §5).
- **No per-frame work in daemons.** `registryd` and `policyd` are woken by
  events, never by a frame clock.
- **No polling anywhere.** Agents use `wait_for`; daemons use event fds.
- **No unbounded queues.** Every queue has a bound and a documented
  behaviour on overflow (drop-oldest for events, stall-the-agent for
  audit).
- **No regex evaluation per request.** Policy matchers compile to DFAs at
  table build (COMP-11 §3).
- **No synchronous GPU readback** in capture unless the format demands it;
  prefer dmabuf export.

---

## 4. Measurement

### 4.1 Benchmarks (`bench/`)
- Microbenchmarks: `check()`, damage merge, tree serialize, scope match,
  audit encode. Every budget in §2 is a percentile, so the harness retains
  every sample and reports p50/p99/p99.9/max rather than a mean with a
  confidence interval; it is hand-rolled rather than Criterion for that
  reason and to keep §3's counting allocator meaningful
  (decisions/0043-hand-rolled-bench-harness.md).
- Headless frame benchmarks: synthetic scenes (1/10/50 windows, with and
  without effects) driven on the headless backend so they run without a
  GPU in cloud CI.
- GPU benchmarks: real frame times on the reference machine via the
  self-hosted runner.
- Protocol benchmarks: request/s per interface with a synthetic agent.

### 4.2 Continuous instrumentation
- Frame timing histogram per output, exported via `get_metrics`
  (COMP-13 §2.1).
- Policy decision latency histogram.
- Per-agent request counters and rate-limit hits.
- `eclipse-top`: live view of frame times, agent activity, and daemon
  latencies. Its own overhead is part of the budget and must be ≤0.1 ms/s.

### 4.3 Profiling workflow
`perf` + `hotspot` for CPU, `tracy` integration behind a feature flag for
frame-level tracing, `renderdoc` for GPU captures. The tracy feature must
compile out to zero cost.

---

## 5. CI Enforcement (F-07 §3)

- Microbenchmarks and headless frame benchmarks run on every push (cloud
  runner). **>10% regression against the rolling baseline fails the build.**
- GPU benchmarks run on the self-hosted runner **nightly**, not per push —
  the reference machine is also the dev machine and CI must not fight the
  VM for the GPU (F-07 §7.1).
- Memory soak (72 h) runs weekly; any RSS growth fails.
- Baselines are stored per commit; a deliberate regression requires an
  explicit baseline update in the same PR, with justification in the body.

---

## 6. Degradation Rules

When the budget cannot be met, degrade in this order — never drop
correctness or security:

1. Disable blur, then shadows, then animations. *(C-18)* Animations step
   down: add-on transition styles fall back to built-in, then motion
   becomes a fade, then off.
2. Reduce agent capture stream FPS to its floor.
3. Stop rendering unfocused virtual outputs entirely (they are already
   on-demand).
4. Reduce repaint rate on unfocused physical outputs.
5. Rate-limit agent requests more aggressively.

Never degraded: policy checks, audit emission, trusted-UI rendering,
redaction. If those cannot be afforded, the system pauses agents rather
than skipping enforcement.

On battery, steps 1, 2, and 4 apply proactively (COMP-01 §4.1).

---

## 7. Test Plan
- Assert 0 frames rendered over 60 s on an idle 3-output desktop.
- Assert 64 idle agent seats change frame time by <1%.
- Assert `check()` p99 under a 500-rule table.
- Assert allocation counts are zero on the forbidden paths.
- Assert a hung `policyd` does not affect frame time or input latency.
- 72 h soak with synthetic agents at rate limits: no RSS growth, no
  frame-time drift.

## 8. Open Decisions
1. Rolling baseline window for regression detection (proposed: median of
   last 10 green builds).
2. Whether tracy ships enabled in debug builds (proposed: yes, feature
   flag, off in release).
3. Whether to gate on p99 or p99.9 for input latency (proposed: p99 for CI,
   track p99.9).


---

<!-- ===== FILE: COMP-15_16_TESTING_MILESTONES.md ===== -->

# COMP-15 — Testing, Fuzzing & Compatibility (Draft v0.1)

Depends on: all COMP-*. Consumed by: F-07, S-10, X-06.

---

## 1. Test Tiers

| Tier | Runs | Where | Gate |
|---|---|---|---|
| Unit | every push | cloud | blocking |
| Protocol / integration (headless) | every push | cloud | blocking |
| `wlcs` conformance | every push | cloud (headless) | blocking |
| Fuzz smoke (60 s/target) | every push | cloud | blocking |
| Microbenchmarks | every push | cloud | blocking on >10% regression |
| Security suite (redaction, isolation, escape) | every push | cloud | blocking |
| GPU frame benchmarks | nightly | self-hosted | report + alert |
| Client compat matrix | nightly | self-hosted | report |
| Fuzz deep (hours) | nightly | cloud | report |
| Soak 72 h | weekly | self-hosted | blocking on leak |
| Red team (S-10) | weekly | self-hosted | blocking |

The headless backend (COMP-01 §10) is what makes most of this runnable
without a GPU, so the majority of the suite is fast and cheap.

---

## 2. Security Suite (never optional)

These encode the threat model's guarantees as executable assertions. A
failure here blocks merge regardless of what else is green.

**Redaction** (COMP-02 §7): for every capture path — `capture_toplevel`,
`capture_output`, `capture_region`, `stream`, portal screencopy — assert a
`secret` surface contributes no pixel without `capture.secret`. Includes
the occlusion case (secret window partially behind another) and the popup
case (secret window's menu). Asserted on both the pass list and the pixels.

**Seat isolation** (COMP-04 §9): human events never appear on an agent seat
and vice versa, property-tested under load. Stuck agent modifiers never
affect the human. Agent seats have no compositor bindings.

**Trusted UI** (COMP-10 §7): a client cannot render above it, cannot show
the phrase, cannot take the grab; agent seats cannot focus, answer, or
dismiss a prompt, including via a synthesized Enter timed to the prompt
opening.

**Enforcement** (COMP-11 §8): no state mutation on any denied path (fault
injection at each step of COMP-08 §10); defer can never widen (property
test over arbitrary `policyd` responses); parked prompts re-validate;
unsigned and rolled-back tables rejected.

**Scope leakage**: a window outside an agent's `scene.list` scope never
appears in `list_toplevels`, `hit_test`, events, captures, or `wait_for`
results. `no-agent` windows are absent from all of the above for every
agent.

**Audit completeness** (COMP-12 §6): every acting request produces
request+decision+result; `trace --req-id` reconstructs the chain; no human
keystroke content appears anywhere; capture records contain no pixels.

**X11 posture** (COMP-07 §6): `secret` class refused and logged (capture redaction by rule is separate, COMP-07 §2);
`seat_compat=lock` forced and not overridable.

**Classification races** (S-05 §9): the raise/downgrade race harness and the
redaction proofs, including the flicker attack (a client oscillating its
title to catch a read in a low-class instant) and the in-flight read that
spans a raise.

**Irreversible matching** (S-06 §10): the matcher corpus and the
audit-replay harness.

**Provenance** (S-07 §10): the algebra tests and the two-hop relay case.

**Secrets** (S-08 §8): the broker tests — `secret.use` never materializes a
value in the sandbox, `secret_fill` preconditions, and no secret value or
hash of one in any audit record.

**Egress** (S-09 §8): the leak matrix.

All of the above are **blocking in CI on every push**, per F-07 §3
("security suite, every push, blocking"). They are not a nightly job: a
security suite that runs after merge documents regressions rather than
preventing them.

---

## 3. Fuzzing

`cargo-fuzz` targets on every parser and every request handler — all of
these consume untrusted input:

- Public Wayland protocol request handlers (per interface).
- Privileged agent protocol handlers (per interface).
- `eclipse_semantic_v1` handlers: cycles, id reuse, huge trees, negative
  and out-of-bounds rects, sensitivity lowering.
- KDL config parser; JSON-RPC parser; CBOR decoders (grants, tables,
  audit).
- Policy expression compiler and its regex inputs.
- EDID parsing.

Corpus seeded from real traffic captured during compat-matrix runs.
Structure-aware fuzzing for the protocols via `arbitrary`.

---

## 4. Client Compatibility Matrix

Run nightly on the self-hosted runner. Each client is tested for: launch,
render, resize, fullscreen, clipboard, DnD, IME where applicable, **and
behaviour with a second (agent) seat present** — which determines its
`seat-compat` flag (COMP-04 §8). Results ship as default `windowrule`s.

| Category | Clients |
|---|---|
| Browsers | Firefox, Chromium |
| Electron | VS Code, Discord |
| GTK | 3 and 4 apps, Nautilus, GNOME Text Editor |
| Qt | 5 and 6 apps, Dolphin, KeePassXC |
| Terminals | foot, alacritty, kitty |
| Media | mpv, OBS (capture path) |
| Games | Steam, one Proton title, one native Vulkan title |
| Office | LibreOffice |
| X11-only | a Java/Swing app, an old GTK2 app |
| Bars/launchers | waybar, fuzzel, mako |
| Portals | xdg-desktop-portal screen share, file chooser |

Each entry records: works / works-with-flag / broken, plus the semantic
source available (native / atspi / none) which feeds P-02 and P-09.

---

## 5. Agent Protocol Conformance

A reference agent exercising every request, event, and error status in
COMP-08. Doubles as the compatibility suite for future protocol versions
and as the example in the SDK docs. Asserts:
- every error status is reachable and correctly produced,
- `result` always follows an acting request exactly once,
- dedupe replays without re-executing,
- `stale_generation` fires on a changed tree,
- atomic batches abort cleanly.

---

## 6. Manual Test Plan (things automation cannot catch)

Before each milestone exit: multi-monitor hotplug by hand, VT switching,
suspend/resume, a real work session of at least a day, a game, a video
call (camera + screen share), and an agent performing a real multi-step
task while the human works in parallel.

## 7. Open Decisions
1. Whether to run `wlcs` against the DRM backend as well as headless
   (proposed: headless in CI, DRM nightly).
2. Recording and replaying real client traffic as regression fixtures
   (proposed: yes, from compat runs).

---

# COMP-16 — Milestones & Sequencing (Draft v0.2)

> Current progress against these milestones lives in `docs/STATUS.md`. The
> tables below stay status-free: they are the contract, not the tracker.
> The gate wording here is authoritative; C-00 §16 carries no gates.

Sequential within a phase except where a row is marked ∥ (parallelizable:
a separable crate with no compositor dependency). Each milestone names one
owner document and one exit gate; do not start the next until it is met.
Estimates deliberately omitted — they would be invented.

**Gate classes.** **CI** = mechanized, blocking on every push. **CI-N** =
mechanized, nightly on the self-hosted runner (COMP-14 §5). **M** =
manual, from the COMP-15 §6 plan. Phase 1's hardware gates cannot be
mechanized and must not be reworded to look as though they can; a gate
that cannot be checked is how the v0.1 table rotted, and so is a gate
reworded until it can be.

## Phase 1 — Daily-driver compositor

| # | Milestone | Owner | Exit gate | Class |
|---|---|---|---|---|
| 1 | winit backend; one xdg toplevel; keyboard + pointer; quit binding | COMP-01 | `foot` opens, accepts typing, closes cleanly | M |
| 2 | Config (KDL), dwindle + master layouts, workspaces, floating, bindings, layer-shell | COMP-13, COMP-05 | waybar + fuzzel + mako run; layout usable by hand | M |
| 3 | DRM backend, multi-output, hotplug, fractional scale, output persistence | COMP-01, COMP-03 | 3 physical monitors on a real TTY; dock/undock restores saved layouts. A VM/virtio-gpu boot does not satisfy this row | M |
| 4 | dmabuf + explicit sync + direct scanout + VRR; damage tracking complete | COMP-02 | Firefox and mpv on real KMS; direct scanout observed taken; explicit sync exercised on a driver reporting syncobj eventfd; COMP-14 §2 budgets collected by the 9f harness and met | M + CI-N |
| 5 | Clipboard, primary selection, data-control, DnD, IME | COMP-06 | copy/paste across apps including primary; an IME works | M |
| 6 | Session lock, idle, DPMS, power, lid | COMP-01, COMP-03 | lock/unlock, suspend/resume across a real logind cycle, laptop lid open/close | M |
| 7 | XWayland | COMP-07 | Steam + a Proton game + a Java app | M |
| 8 | Screen sharing via xdg-desktop-portal | COMP-02 §8 | a video call with screen share | M |
| 9 | Human IPC, `ec-ctl`, metrics | COMP-13 | a third-party bar is driven by our IPC and lists windows it does not own | M |
| **9a** | COMP-06 §1 protocol completeness: `xdg_decoration`, `xdg_activation`, `wp_single_pixel_buffer`, `zwp_pointer_constraints`, `zwp_relative_pointer`, `zwp_pointer_gestures`, `ext_foreign_toplevel_list`, `wp_security_context`, `zwp_tablet_v2`, `wlr_output_management`, `xdg_foreign`, `wlr_gamma_control`, `content_type`, `wp_alpha_modifier`, `cursor_shape` | COMP-06 | every protocol in COMP-06 §1 appears in `wayland-info`; mouse-look works in a Proton game; toolkits set their own cursors | M |
| **9b** | *(stretch)* animations, rounding, shadows, dim, blur | COMP-02 §9 | visuals at Hyprland parity; frame budget still met per 9f | M + CI-N |

### Phase 1 remediation (9c–9f)

These are Phase 1 requirements sitting in Phase 1 documents; none is new
scope. 9c is specified by COMP-01 §10 and has never had a milestone. 9d
and 9e are the two amendment gaps (COMP-02 §7 / A-10 and COMP-05 §1 /
A-12). 9f has never had a milestone in either phase, and milestone 4's
gate has silently depended on it since v0.1.

9c precedes the other three and every security suite in Phase 2. COMP-15
§1 makes the headless backend the reason the suite is GPU-free, COMP-14
§5 puts headless frame benchmarks on every push, and day-one CI is
cloud-only with no GPU (ADR 0035). Until 9c exists, "blocking on every
push" is not physically available to any suite asserting on pixels or on
a live socket.

| # | Milestone | Owner | Exit gate | Class |
|---|---|---|---|---|
| **9c** | `headless` backend behind the `Backend` trait | COMP-01 §10 | `wlcs` headless conformance runs as a blocking job; the existing protocol tests run on `headless` with no GPU and no host display server | CI |
| **9d** | Node-level redaction, fail-closed on a stale or absent semantic tree | COMP-02 §7 (A-10) | **redaction suite** (COMP-15 §2) green on the fail-closed arm: absent tree ⇒ whole surface redacted; stale tree ⇒ whole surface redacted; occlusion and popup cases asserted on both the pass list and the pixels. The live-tree arm is re-run at milestone 22 | CI |
| **9e** | Window-rules engine; `Toplevel.class_source` and `irreversible_capable` | COMP-05 §1 (A-12), COMP-13 §1.2 | the `windowrule` config block changes behaviour; rule-derived `irreversible_capable` and origin-derived `class_source` asserted by unit tests; a rule that matches no known property is a config error, not a warning | CI |
| **9f** | Benchmark harness: COMP-14 §2 targets and the five A-14 budgets | COMP-14 §4, §5 | every §2 target and every A-14 budget produces a number; microbenchmarks and headless frame benchmarks block on >10% regression against a stored per-commit baseline; GPU benchmarks report nightly | CI + CI-N |
| — | **PHASE 1 EXIT** | COMP-16 | **Owner has used it as the only compositor for 14 consecutive days on real hardware**, with the gates of 3, 4 and 6 run | M |

**On 9d's ordering.** Node-level redaction is implementable before the
semantic protocol exists precisely because COMP-02 §7 defines the
absent-tree case. The fail-closed arm is the whole of 9d; nothing in it
waits on COMP-09.

**On 9e's shape.** `irreversible_capable` is rule-derived, so the rules
engine is the milestone and the two fields fall out of it. Splitting the
fields from the engine would leave a specified field with no producer,
which is the state it is in today.

## Phase 2 — Agent protocol

Renumbered at v0.2. No Phase 2 milestone has code, so nothing outside
this table cites these numbers; the Phase 1 numbers were preserved for
the opposite reason.

The twelve COMP-15 §2 suites are attached to the milestone that builds
what they assert on. None is deferred to a testing milestone at the end:
all twelve block every push by spec, so they cannot all land last.

| # | Milestone | Owner | Exit gate | Class |
|---|---|---|---|---|
| 10 | `policyd` skeleton; task store; grant compilation, issue, revocation, expiry | A-04, S-01 §4 | closing a task revokes every grant naming it in one operation; a second `active`/`paused`/`draining` task per principal is rejected; counters survive a `policyd` restart; a grant whose `expires` exceeds its task's `deadline` is rejected at issue | CI |
| 11 | Privileged socket; `agentd` skeleton; grant verification; `list_toplevels`, `get_toplevel`, `hit_test` | ~~COMP-08 §4~~ COMP-08 §1, §3 *(amended C-08, 2026-09-23)*, A-01 | **scope leakage suite** green: a window outside `scene.list` scope never appears in listings, hit tests, events, captures or `wait_for` results; `no-agent` windows absent for every agent; a normal client on `wayland-N` cannot bind agent globals; socket mode is 0600 | CI |
| 12 | Audit spine: append-only journal, req-id chaining, `trace` | COMP-12 | chain reconstruction over synthetic records; no human keystroke content anywhere; capture records contain no pixels | CI |
| 13 | Agent seats; key/pointer/text injection; focus arbitration; `agent-override` chord | ~~COMP-04 §8, §9~~ COMP-04 §1, §3, §6, §7, §8, COMP-08 §4 *(amended C-08, 2026-09-23)*, COMP-13 §1.1 | **seat isolation** and **X11 posture** suites green: human events never appear on an agent seat under property-tested load; stuck agent modifiers never reach the human; agent seats hold no compositor bindings; X11 `secret` classification refused and logged; `seat_compat=lock` forced and not overridable | CI |
| 14 | Atomic batches; `click`; `wait_for`; dedupe; generations | ~~COMP-08 §7~~ COMP-04 §4, COMP-08 §2.2, §3, §4 *(amended C-08, 2026-09-23)* | batches abort cleanly on focus loss with no partial application; dedupe replays without re-executing; `stale_generation` fires on a changed tree | CI |
| 15 | Trusted UI: prompt, emergency panel, phrase (the indicator landed early in milestone 8) | COMP-10 | **trusted UI suite** green: no client renders above it, shows the phrase, or takes the grab; agent seats cannot focus, answer or dismiss a prompt, including via an Enter synthesized to the prompt opening | CI |
| 16 | Policy table enforcement; prompt and defer paths | COMP-11 | **enforcement suite** and the F-07 §3 golden decision suite green: no state mutation on any denied path under fault injection at each step of COMP-08 §10; defer never widens; parked prompts re-validate; unsigned and rolled-back tables rejected; ≤50 µs p99 measured by the 9f harness | CI |
| 17 | Policy-driven sensitivity classes; classification races | S-05, COMP-11 | **classification races suite** green (S-05 §9): the raise/downgrade harness, the title-flicker attack, and an in-flight read spanning a raise. Retires the manual sensitivity flag | CI |
| 18 | Provenance chain; irreversible matcher | S-06, S-07 | **provenance suite** (algebra tests, two-hop relay) and **irreversible matching suite** (matcher corpus, audit-replay harness) green. **Blocked on F-03:** the S-07 §5 `stamper` enum is a protocol-visible string literal and cannot be frozen while the `abyss`/`helios` resolution rests only on an Appendix A editorial note | CI |
| 19 ∥ | `brokerd`: TPM-sealed store, injection modes, unlock via trusted UI | S-08 | **secrets suite** green (S-08 §8): `secret.use` never materializes a value in the sandbox; `field_fill` preconditions all fail closed; no secret value or hash of one in any audit record; core-dump and `/proc/<pid>/mem` attempts from inside the sandbox recover nothing | CI |
| 20 ∥ | Per-agent egress proxy; netns + pasta; stub resolver; SNI filter and optional MITM | S-09 | **egress leak matrix** green (S-09 §8): every row fails except the granted host on the granted port; direct DNS, DoH, DoT and 1 s-TTL rebinding all denied; absent SNI or ECH denied; a slow-drip upload breaches the hourly window | CI |
| 21 ∥ | `cataclysm-pub`: node model, line diffing, publish-rate policy, C ABI and header | ADR 0034, P-04 §7 | the P-04 §8 throughput and echo-off fixtures run **through the C ABI**, not a Rust-only harness; documented lifetime and ownership rules for every exported type | CI |
| 22 | `eclipse_semantic_v1` server in `abyss` + reference client, consuming `cataclysm-pub` | COMP-09 | round-trip tree and semantic actions; COMP-15 §3 fuzz targets green (cycles, id reuse, huge trees, out-of-bounds rects, sensitivity lowering); **redaction suite** re-run on the live-tree arm | CI |
| 23 | `cataclysm`: foot fork, publisher linked over FFI | P-04, ADR 0034 | the full P-04 §8 fixture set — OSC 133 across bash/zsh/fish, echo-off (`sudo`, `ssh`, `read -s`) raising the class before the first echo, the untrusted-line trust fixture, throughput under `yes` for 10 s, TUI synthesis for vim/htop/tmux | CI |
| 24 | Launcher with cgroup attribution; agent workspaces; virtual outputs | COMP-03, S-01 §2.5 | an agent launches an app into its own workspace on a virtual output within quota. **Requires C-00 §17 open item 1 decided first** — the gate cannot be written against an undecided layout model | CI |
| 25 | MCP surface in `agentd`; SDK; reference agent | A-02 | reference agent passes the COMP-15 §5 conformance suite: every error status reachable, `result` follows each acting request exactly once, dedupe replays without re-executing, batches abort cleanly | CI |
| — | **PHASE 2 EXIT** | COMP-16 | **An agent completes open → type → click → read via the protocol alone, with full audit and enforcement** | M |

## Dependencies outside the compositor

Milestones 10, 16 and 25 need `policyd` (S-01..S-04) and `agentd` (A-01,
A-02). The rows marked ∥ — 19 (`brokerd`), 20 (egress proxy) and 21
(`cataclysm-pub`) — are separable, testable, GPU-free, and have no
compositor dependency; they are the right candidates for delegated work
running alongside 10–18. Milestone 23 (`cataclysm`) is a C fork outside
the Cargo workspace; F-07 §1 still owes it a location.

## Open Decisions
1. Whether 9b happens before or after Phase 1 exit (proposed: after; visuals
   should not delay daily-driver status).
2. ~~Whether milestone 7 (XWayland) can be deferred past Phase 1 exit.~~
   Moot: milestone 7 is complete.
3. Whether 9c also runs `wlcs` against the DRM backend nightly (COMP-15 §7
   item 1 proposes headless in CI, DRM nightly). 9c's gate assumes
   headless only; adopting DRM nightly adds a row to 9c, not a milestone.


---

<!-- ===== FILE: S-01_CAPABILITIES.md ===== -->

# S-01 — Capability Model & Grant Format (Draft v0.1)

Depends on: THREAT_MODEL.md. Consumed by: COMP-08, COMP-11, S-02, A-01.

---

## 1. Definitions

- **Principal**: an identity that can hold capabilities. Kinds: `human`,
  `agent:<id>`, `group:<id>` (deferred), `system:<daemon>`.
- **Capability**: a named permission to perform a class of operation,
  optionally scoped to targets. Capabilities are the *only* way any
  operation crosses the compositor or `agentd` boundary.
- **Grant**: a signed statement by `policyd` that a principal holds a set
  of capabilities under stated constraints for a stated time.
- **Scope**: a constraint on which targets a capability applies to.
- **Enforcement point**: compositor (`abyss`) for scene/seat/capture/
  clipboard/launch/workspace/output; `agentd` for channel and MCP-level
  operations; sandbox for filesystem/network/D-Bus.

Principle: **no ambient authority.** A principal with no grant can do
nothing, including list windows.

---

## 2. Capability Namespace

Dotted names. A capability may be scoped with `:<scope>`.

### 2.1 Scene (perception)
| Capability | Grants | Default for general agents |
|---|---|---|
| `scene.list` | `list_outputs`, `list_toplevels` (metadata only, filtered by class and scope) | yes, scoped to agent's own workspaces + `public` |
| `scene.read` | `get_toplevel`, `hit_test` on `public`+`normal` | yes, task-scoped |
| `scene.read.secret` | above, on `secret` | **never** without per-request prompt |
| `scene.tree` | `get_tree` on `public`+`normal` | yes, task-scoped |
| `scene.tree.secret` | `get_tree` on `secret` | prompt |
| `scene.text` | `get_text` on `public`+`normal` | yes, task-scoped |
| `scene.text.secret` | `get_text` on `secret` | prompt |
| `scene.wait` | `wait_for` | yes |
| `scene.events` | `subscribe` | yes, filtered to visible set |

### 2.2 Seat (action)
| Capability | Grants | Default |
|---|---|---|
| `seat.key` | key events on own seat | yes |
| `seat.text` | text commit on own seat | yes |
| `seat.pointer` | pointer motion/button/axis on own seat | yes |
| `seat.touch` | touch on own seat | no |
| `seat.focus` | set own seat's focus to a toplevel within scope | yes |
| `seat.focus.human` | move the human seat's focus | prompt |
| `seat.atomic` | atomic batches | yes |
| `seat.compat_lock` | focus-steal lock on compat-flagged apps | yes, scoped |
| `seat.action` | invoke semantic actions on nodes within scope | yes |

### 2.3 Capture
| Capability | Grants | Default |
|---|---|---|
| `capture.toplevel` | single-surface capture, `public`+`normal` | yes, task-scoped |
| `capture.output` | whole-output capture (redaction applied) | no |
| `capture.stream` | continuous capture | no |
| `capture.secret` | include `secret` surfaces | **never** without per-request prompt; not grantable persistently |
| `capture.cursor` | include cursor | no |

### 2.4 Clipboard
| Capability | Grants | Default |
|---|---|---|
| `clipboard.read` | read selection when source is `public`/`normal` | no |
| `clipboard.read.secret` | read when source is `secret` | prompt |
| `clipboard.write` | set selection | no |

### 2.5 Launch, workspace, output
| Capability | Grants | Default |
|---|---|---|
| `launch` | launch executables within scope (allowlist of argv[0]) | scoped |
| `launch.shell` | launch a shell or arbitrary argv | no |
| `launch.outside_sandbox` | launch outside agent sandbox (e.g., human's browser) | prompt |
| `workspace.manage` | create/destroy own workspaces, move own toplevels | yes |
| `workspace.human` | operate on human-owned workspaces | prompt |
| `output.virtual` | create virtual outputs (quota'd) | yes, quota 2 |
| `window.control` | move/resize/minimize/close toplevels in scope | yes, scoped |
| `window.kill` | terminate client process | no (goes via `policyd`) |
| `idle.inhibit` | hold idle inhibitor | no |

### 2.6 Channels (`agentd`)
| Capability | Grants |
|---|---|
| `channel.create` | create channels; the quota is **per task** (A-03 §7), not per principal and not per grant |
| `channel.post:<creator>/<name>` | post to channel |
| `channel.read:<creator>/<name>` | subscribe/read channel |

Channel names in grants are **fully qualified** as `<creator>/<name>`. An
unqualified name in a grant is a compile error, not a wildcard: two agents
may legitimately create a channel called `results`, and a grant that does
not say whose is a grant that widens by accident.

### 2.7 Sandbox-enforced (compiled into profile, not runtime-checked)
| Capability | Effect |
|---|---|
| `fs.read:<path>` / `fs.write:<path>` | bind mount + Landlock rule |
| `net.egress:<host[:port]>` | egress allowlist entry; SNI-filtered, no decryption (S-09 §2c) |
| `net.egress.mitm:<host>` | as above, plus TLS termination with a per-agent ephemeral CA; required for `proxy_header` secret injection |
| `net.local:<service>` | named local service over a bind-mounted unix socket (S-09 §3) |
| `net.bulk:<host>` | raises per-request and per-window egress volume quotas (S-09 §4c) |
| `dbus:<busname>[.<iface>]` | xdg-dbus-proxy allow rule |
| `secret.use:<n>` | broker may inject named secret at a boundary the agent cannot observe (S-08 §3.1, §3.2); agent never sees the value |
| `secret.expose:<n>` | **prompt-class.** Secret is materialized into the sandbox as env var or file; the agent *can* read it (S-08 §3.3) |

### 2.8 Meta
| Capability | Effect |
|---|---|
| `grant.request` | agent may ask `policyd` for additional capabilities (triggers prompt) |
| `policy.edit` | never granted to agents |

---

## 3. Scopes

A scope restricts targets. Types, combinable with AND:

```
workspace:<id|own|human>      output:<id|virtual|physical>
app_id:<glob>                 title:<regex>
handle:<u64>                  principal:<launched_by_self|any>
class:<public|normal|secret> url:<glob>   (browsers; from tree)
path:<glob>                   host:<glob>
node_role:<role>              (for seat.action)
```

Unscoped capability = all targets of that kind the agent can otherwise
see. **`scene.list` scope defines visibility; nothing outside it exists for
the agent**, including in events and `hit_test`.

Scope evaluation is deterministic and total: every request resolves to
exactly one target set; if any target falls outside scope, the request
fails and nothing is applied (no partial batches). A target outside
`scene.list` fails as an unknown handle (`invalid_argument`); a visible
target outside the acting capability's scope fails with `out_of_scope`
*(amended F-07, 2026-10-01)*.

---

## 4. Grant Format

Grants are Cap'n Proto or CBOR structures (decision: CBOR + COSE_Sign1 for
signatures; widely available, small). Human-readable form for policy files
and audit is KDL.

```kdl
grant {
  id "01J7Q…"                       // ULID
  principal "agent:research-7"
  issued 2026-09-05T10:00:00Z
  expires 2026-09-05T12:00:00Z      // hard expiry; renewable via prompt
  issuer "policyd"
  task_id "01J7QK…"                 // ULID of the owning task (A-04); the
                                    // task's `statement` is what prompts show
  capability "scene.list" scope="workspace:own" scope="class:public"
  capability "scene.tree" scope="app_id:firefox" scope="url:*.acme-invoices.com/*"
  capability "seat.action" scope="app_id:firefox"
  capability "capture.toplevel" scope="app_id:firefox" quota="fps:2"
  capability "channel.post:invoice-results"
  capability "launch" scope="argv0:/usr/bin/firefox"
  capability "net.egress:api.anthropic.com:443"
  constraints {
    rate "requests" 200 per="10s"
    rate "input_events" 500 per="1s"
    prompt_budget 3                 // >3 prompts in this grant → policyd flags grant as mis-sized
  }
  signature "…COSE_Sign1…"
}
```

Rules:
- Grants are **additive within a principal** and **never widened by
  merging**: the effective set is the union of live grants, each with its
  own scopes. A scope on one grant does not loosen another.
- Grants are immutable. Changes = new grant + revocation of old.
- **Revocation** is immediate: `policyd` pushes a revocation; the compositor
  drops the capability from the agent object; in-flight atomic batches
  abort with `revoked`.
- Expiry is checked at request time in the compositor; no grace.
- `capture.secret`, `scene.*.secret`, `clipboard.read.secret`,
  `seat.focus.human`, `launch.shell`, `launch.outside_sandbox`,
  `workspace.human`, `secret.expose:*`, `net.egress.mitm:*` are
  **prompt-class**: a grant may *name* them, but every
  use triggers trusted UI unless the grant carries an explicit
  `unattended=true` that was itself approved via prompt with the exact
  scope shown. Unattended prompt-class grants max expiry: 1 h (F-02 §10.2
  proposed; adopted here).
- **Grants are bound to a task.** `task_id` names an A-04 task. A grant's
  `expires` must be ≤ that task's `deadline`, and a grant naming a `closed`
  task is rejected at issue. A task is the unit whose authority can be
  reasoned about; a grant outliving its task is authority with no owner.
- **The run-time set is an intersection, not a union of requests.**
  Effective capabilities are `manifest ∩ install policy ∩ owner policy`
  (A-07 §3). Install policy is a named input to grant compilation: what the
  human struck out at install time cannot be re-acquired by a rule match,
  and a manifest cannot confer anything policy does not already allow.

**Validation at issue time.** `policyd` rejects or flags grant sets whose
capability combination defeats a control elsewhere. These are static
checks on the union of a principal's live grants, re-run on every
addition:

| Combination | Result |
|---|---|
| Read capability (`scene.tree`, `scene.text`, `capture.*`, `fs.read`) over targets that can be above `public` **+** `net.egress` to any host not in the policy's `trusted_endpoint` list | **Reject** |
| `secret.expose:*` **+** any `net.egress` | **Reject** unless the prompt that minted the grant displayed the exposure and the destination |
| `channel.read:*` **+** egress outside `trusted_endpoint` | Warn |
| `secret.use:<n>` **+** egress hosts outside that secret's `bound_to` | Warn (binding still enforced at injection) |
| `net.egress:*` for a non-`system:` principal | **Reject** |
| Unattended `irreversible` allow rule with no narrowing scope | **Reject** (S-06 §7) |

A rejected grant is audited (`grant{outcome:rejected, reason}`) and shown
in the trusted-UI panel. Rejection is not a prompt: there is no answer
the human can give that makes the combination safe, only a different
grant.

---

## 5. Grant Lifecycle

```
agent manifest (declared needs, A-07)
        │
        ▼
policyd: rule match ──► auto-grant (rules say yes)
        │                  │
        │                  ▼
        │            sign, push to abyss + agentd + sandbox builder
        │
        ├──► prompt (rules say ask) ──► trusted UI ──► human approves/edits/denies
        │                                                   │
        └──► deny (rules say no) ◄──────────────────────────┘
```

- `grant.request` at runtime follows the same path; the request carries the
  agent's stated reason, which is shown verbatim in the prompt **marked as
  untrusted agent text**.
- On agent exit or task completion, all its grants are revoked and its
  seats/workspaces destroyed unless a durable grant says otherwise.
- `policyd` keeps every grant, revocation, and prompt answer in audit (S-04).

---

## 6. Binding in the Compositor

- `agentd` calls `create_agent(id, grant_blob)`; the compositor verifies
  the COSE signature against `policyd`'s public key (provisioned at
  startup over the trusted IPC), checks expiry, and materializes the
  capability set on the `eclipse_agent_v1` object. **`agentd` cannot
  fabricate or extend a grant.**
- Additional grants and revocations arrive from `policyd` directly over
  its IPC, keyed by principal, not via `agentd`.
- Every request handler begins with `check(cap, targets) -> Allow | Deny |
  Prompt | Defer`; the enforcement table (COMP-11/S-02) refines Allow into
  the final outcome. No state mutation precedes `check`.

---

## 7. Default Profiles (rule templates, S-02 will formalize)

| Profile | Intended for | Notable |
|---|---|---|
| `observer` | read-only assistants | scene.*, capture.toplevel; no seat |
| `operator` | general task agents | observer + seat.*, window.control, workspace.manage, launch (allowlist), channels |
| `builder` | coding agents | operator + fs.write on a project path, launch of dev tools, net.egress to registries |
| `messenger` | agents that send on your behalf | operator + irreversible-send with per-target unattended grant, time-boxed |
| `trusted-ops` | owner-authored automation | operator + launch.shell within sandbox, longer expiries; still no policy.edit |

No profile includes any `.secret` capability persistently.

---

## 8. Open Decisions

1. CBOR+COSE vs. a simpler Ed25519-over-canonical-JSON. Proposed: CBOR+COSE.
2. Whether `scene.list` should ever be unscoped for general agents.
   Proposed: no; unscoped listing leaks window titles across the machine.
3. Quota semantics for `output.virtual` (count vs. pixel area).
4. Whether task text in grants is mandatory (proposed: yes; it is what the
   human sees in prompts).


---

<!-- ===== FILE: S-02_POLICY_LANGUAGE.md ===== -->

# S-02 — Policy Language & Compiler (Draft v0.1)

Depends on: S-01, THREAT_MODEL.md. Consumed by: COMP-11, I-03, S-06.

`policyd` reads human-authored policy (KDL), compiles it to an
**enforcement table** the compositor evaluates in-process with no IPC, and
handles the `prompt` and `defer` slow paths.

---

## 1. Goals

- Deterministic: same inputs → same decision, no model in the compositor.
- Total: every (principal, capability, target) resolves to exactly one of
  `allow | deny | prompt | defer`.
- Auditable: every decision cites the rule id that produced it.
- Small hot path: table lookup + scope match, ≤ 50 µs typical.
- Ratchet: `defer` resolves to `deny`/`prompt` or falls through to the
  static outcome; never to a broader outcome (F-02 §6).

---

## 2. Policy Sources (precedence, highest first)

1. **Hard rules** (compiled into `policyd`, not editable): `policy.edit`
   never granted to agents; `password` values never delivered;
   app-declared sensitivity never lowers class; prompt-class capabilities
   always prompt unless an approved unattended grant exists. Also:
   - Taxonomies `system.policy` and `system.firmware` (S-06 §2) resolve to
     `deny` for every non-`system:` principal. No grant, no rule, and no
     prompt answer can produce an allow. The prompt path is never entered;
     the request fails immediately with `policy_denied` and is audited with
     the taxonomy id.
   - No secret value is ever an input to a policy predicate.
2. **Owner policy**: `/etc/eclipse/policy/*.kdl` (system) and
   `~/.config/eclipse/policy/*.kdl` (user). Editing requires the human's
   identity; not mounted in any sandbox.
3. **Grants** (S-01): per-principal, signed, time-boxed.
4. **Agent manifest** (A-07): declared needs; can only *request*, never
   confer.

A rule at a higher level cannot be relaxed by a lower one; it can be
tightened.

---

## 3. Language

KDL. Top-level node types: `classify`, `trust`, `rule`, `irreversible`,
`profile`, `defaults`.

```kdl
defaults {
  sensitivity "normal"          // F-02 §6
  app_trust "standard"
  prompt_timeout 120s
  defer_timeout 500ms            // fail-closed after
  dedupe_window 60s
  downgrade_grace 500ms          // S-05 §5.2
  provenance_max_links 32        // S-07 §3.1
  irreversible_per_hour 20       // S-06 §8
  communication_per_hour 10
  financial_per_hour 3
  denied_irreversible_streak 3
  egress_upload_per_request 4MiB // S-09 §4c
  egress_upload_per_hour 64MiB
}

dedupe_exclude {
  irreversible "financial.*" "identity.credential" "identity.session"
               "destructive.overwrite"
  provenance_contains trust:"untrusted"
}

trusted_endpoint {
  host "api.anthropic.com"
}

// Sensitivity classification (S-05)
classify "secret" {
  app_id "org.keepassxc.KeePassXC" "1password" "bitwarden"
  title ~"(?i)authenticat|password|2fa|one-time"
  node_role "password"
  url "https://*.bank.example/*"
}
classify "public" {
  app_id "org.mozilla.firefox" when=url:"https://*.wikipedia.org/*"
}

// App trust (S-05)
trust "untrusted" { app_id "steam" "*.flatpak.*" ; url "http://*" }
trust "trusted"   { app_id "foot" "eclipse-*" }

// Irreversible action taxonomy (S-06)
irreversible "communication.send" {
  node { role "button" name ~"(?i)^(send|post|publish|reply|tweet)$" }
  url ~"mail.google.com|outlook.live.com|slack.com"
}
irreversible "financial.pay" {
  node { role "button" name ~"(?i)pay|checkout|confirm order|transfer" }
}
irreversible "shell.destructive" {
  terminal_cmd ~"^\s*(rm\s+-rf|git\s+push\s+.*--force|dd\s+|mkfs)"
}

// Rules: first match wins within a phase; phases evaluated deny → prompt → defer → allow
rule "no-secret-capture" deny {
  capability "capture.*" target_class "secret"
  unless grant_has "capture.secret" unattended=true
}
rule "irreversible-prompts" prompt {
  capability "seat.action" "seat.key" "seat.pointer" "click"
  irreversible "*"
  principal_profile "operator" "builder"
}
rule "messenger-unattended" allow {
  capability "seat.action" irreversible "communication.send"
  principal_profile "messenger"
  grant_scope url:"https://mail.google.com/*"
}
rule "vision-in-irreversible-apps" prompt {
  capability "click" node_source "vision"
  app_irreversible_capable true
}
rule "untrusted-origin-into-shell" defer {
  capability "seat.text" "seat.key" target_app_id "foot" "alacritty" "kitty" "org.eclipseos.Apotheosis*"
  provenance_contains trust:"untrusted"
}
rule "channel-laundering" defer {
  capability "seat.action" irreversible "*"
  provenance_contains source:"channel"
}
rule "blind-irreversible" prompt {
  capability "seat.action" "seat.pointer" "seat.key" "seat.text"
  irreversible "*"
  provenance_absent                // A-06 §10.2: acted with no asserted input
}
rule "human-workspace" prompt { capability "workspace.human" "seat.focus.human" }
rule "default-allow" allow { capability "*" }   // reached only if the grant permits

profile "operator" { /* S-01 §7 template, expanded here */ }
```

Semantics:
- **Predicates**: `capability` (glob), `target_class`, `target_app_id`,
  `target_handle`, `node_role`, `node_name` (regex), `node_source`,
  `node_confidence_lt`, `irreversible` (taxonomy id glob), `url`,
  `principal`, `principal_profile`, `grant_has`, `grant_scope`,
  `provenance_contains`, `app_trust`, `time` (window), `rate_gt`, plus:

  ```
  provenance_min_trust <untrusted|standard|trusted|human>
  provenance_head source:"<kind>"
  provenance_age_gt <duration>
  provenance_mismatch
  provenance_absent                     // empty provenance_ids on an act
  app_irreversible_capable <bool>       // used in the §3 example; defined here
  egress_bytes_gt <bytes> window=<duration>
  secret_bound_host_mismatch
  node_credential <bool>                // ext.credential, S-08 §3.2
  ```

  `provenance_*` predicates read the `ProvenanceRef` summary (S-07 §5) on
  the fast path. Any predicate needing the *full* chain (e.g. matching a
  specific `Url` link) is `defer`-only and the compiler enforces that, as
  it already does for other context-hungry predicates.
- **Phases**: all `deny` rules are checked first; any match → deny. Then
  `prompt`, then `defer`, then `allow`. This ordering makes the language
  monotone: adding a rule can only tighten unless it is an `allow`, and
  `allow` rules cannot override a `deny`/`prompt`/`defer` match. `unless`
  clauses are the only relaxation and are limited to grant facts.
- Everything a predicate needs must be **available in the compositor at
  request time** (class, app_id, node role/name/source, provenance tag on
  the request, grant facts). Predicates needing context the compositor lacks
  (e.g., "does this message body contain a credential?") are only legal in
  `defer` rules; the compiler rejects them elsewhere.

---

## 4. Compilation

Input: policy files + live grants. Output: **enforcement table**, pushed to
the compositor on every change (atomic swap).

```
Table {
  version: u64,
  classify: [ (matcher, class) ],           // for sensitivity assignment
  trust:    [ (matcher, trust) ],
  irreversible: [ (matcher, taxonomy_id) ],
  rules: {
    deny:   [ CompiledRule ],
    prompt: [ CompiledRule ],
    defer:  [ CompiledRule ],
    allow:  [ CompiledRule ],
  },
  per_principal: { principal → { caps, scopes, quotas, expiry } },
}
CompiledRule { id, predicates: [Pred], outcome, prompt_text_template?, defer_hint? }
```

- Regexes compiled once (Rust `regex`, DFA, bounded memory). Globs → DFA.
- Compiler errors: unknown predicate, `defer`-only predicate in a fast
  rule, unreachable rule (shadowed), rule referencing undefined taxonomy or
  profile. Errors keep the previous table live and surface in trusted UI.
- Table is signed by `policyd`; compositor verifies before swap.

---

## 5. Prompt Path

Compositor suspends the request, renders trusted UI (COMP-10) with:
principal, task text (from grant), the concrete action ("Click *Send* in
Gmail — Firefox, window 'Inbox'"), taxonomy id, provenance summary, and the
owner's anti-spoof secret. Options: **Allow once · Allow for this task ·
Allow unattended for 1 h (scope shown) · Deny · Deny & pause agent**.
Answers are audited and, for "for this task"/"unattended", turned into new
grants by `policyd`. Prompt frequency is counted against `prompt_budget`
as a **task** counter (A-04 §6), not a per-grant one: exceeding it flags
every grant on that task, because the mis-sizing is of the task's authority
as a whole rather than of whichever grant happened to be in play
(F-02 §10.5).

## 6. Defer Path

Compositor sends `{request, target facts, provenance chain, recent audit
window}` to `policyd`. `policyd` runs deterministic checks first (S-06
extended matchers, provenance analysis), then optionally the classifier
(I-03). Outcome ∈ {deny, prompt, fallthrough}. **Fallthrough** means "no
objection", and the compositor then applies the static `allow` (if the
grant permits) — never anything broader. Timeout → `deferred_timeout`
(fail-closed). Target latency ≤ 200 ms without classifier, ≤ 500 ms with.

## 7. Testing

- Property test: for all rule sets, `deny` phase result is invariant under
  addition of `allow` rules (monotonicity).
- Golden decision suite: 500 (request, expected outcome, rule id) cases,
  run on both `policyd` and the compositor's evaluator to prove they agree
  (the evaluator is one shared crate; the test guards against drift).
- Fuzz the KDL parser and regex inputs.

## 8. Open Decisions

1. Shared evaluator crate linked into both processes (proposed) vs. spec
   conformance only.
2. Whether `allow` rules exist at all, or the grant alone is the allow
   (proposed: keep `allow` for explicit exceptions like `messenger-unattended`;
   grant still required).
3. Time-window predicates (`time`) in v1. Proposed: yes, simple ranges.


---

<!-- ===== FILE: S-03_SANDBOX_PROFILES.md ===== -->

# S-03 — Sandbox Profiles (Draft v0.1)

Depends on: THREAT_MODEL.md §7, S-01 §2.7. Consumed by: A-01, S-08, S-09.

Every agent process, and every process an agent launches, runs inside a
sandbox compiled from the agent's grants. The sandbox is the enforcement
point for filesystem, network, D-Bus, and syscall capabilities; the
compositor and `agentd` enforce the rest.

---

## 1. Layers

| Layer | Mechanism | Enforces |
|---|---|---|
| L1 Identity | systemd transient scope in `agents.slice/agent-<id>.slice` | cgroup = principal identity; resource limits |
| L2 Namespaces | bubblewrap: user, pid, ipc, uts, net, mount | isolation from host processes, IPC, network |
| L3 Filesystem | read-only root + tmpfs home + explicit binds; **Landlock** ruleset matching grants | `fs.read/write` |
| L4 Syscalls | seccomp-bpf allowlist per profile | attack surface |
| L5 Network | `pasta` user-mode net with egress allowlist; no ingress | `net.egress` |
| L6 D-Bus | `xdg-dbus-proxy` with allow rules | `dbus:*` |
| L7 Wayland | no `$WAYLAND_DISPLAY`; only `$ECLIPSE_MCP_SOCKET` | agents cannot bypass `agentd` |

Defense in depth: L3 has both mount-level (bubblewrap) and kernel-level
(Landlock) enforcement so a mount-namespace escape still hits Landlock.

---

## 2. Base Profile (all agents)

```
bwrap
  --unshare-user --unshare-pid --unshare-ipc --unshare-uts --unshare-net
  --new-session --die-with-parent --clearenv
  --ro-bind /usr /usr --ro-bind /etc/ssl /etc/ssl --ro-bind /etc/resolv.conf /etc/resolv.conf
  --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin
  --proc /proc --dev /dev                       # minimal /dev, no /dev/input, no /dev/dri (see §4)
  # /proc mounted with hidepid=2: an agent sees only its own processes.
  # /sys is masked except the subset the GPU userspace needs when a
  # sandboxed app renders (see §4); nothing else under /sys is visible.
  --tmpfs /tmp --tmpfs /home/agent --tmpfs /run
  --ro-bind $RUNTIME/eclipse/agents/<id>/mcp.sock /run/eclipse/mcp.sock
  --bind $STATE/agents/<id>/scratch /home/agent/scratch
  --setenv HOME /home/agent --setenv ECLIPSE_MCP_SOCKET /run/eclipse/mcp.sock
  --setenv ECLIPSE_AGENT_ID <id>
  [grant-derived binds]
  --seccomp <profile.bpf>
  -- <argv>
```
Never present: `$WAYLAND_DISPLAY`, `$DISPLAY`, `$DBUS_SESSION_BUS_ADDRESS`
(replaced by proxy socket if `dbus:*` granted), `~/.ssh`, `~/.gnupg`,
browser profiles, password-manager data, `/etc/eclipse/policy`,
`~/.config/eclipse`, `/dev/input`, the privileged compositor socket.

Also never present: the **accessibility bus**. `org.a11y.Bus` is denied in
the D-Bus proxy and the AT-SPI socket is not bind-mounted, for every agent
profile without exception. Direct AT-SPI access from an agent bypasses
classification, scoping and sanitization in one step — it reads the same
trees `registryd` reads, but with none of the S-05 join applied. Only
`registryd` talks to the accessibility bus.

Landlock: `LANDLOCK_ACCESS_FS_READ_FILE|READ_DIR` on `/usr`, `/etc/ssl`;
`READ|WRITE|MAKE_*|REMOVE_*` on scratch; per-grant paths added; everything
else denied. Restricted-network Landlock (ABI ≥4) blocks `bind`/`connect`
on TCP entirely inside the namespace, since `pasta` handles egress.

seccomp base: deny `ptrace`, `process_vm_readv`, `process_vm_writev`,
`mount`, `umount2`, `pivot_root`, `kexec_*`, `add_key`, `request_key`,
`keyctl`, `bpf`, `perf_event_open`, `userfaultfd`, `open_by_handle_at`,
`pidfd_getfd`, `socket` with `AF_PACKET|AF_NETLINK` (except
`NETLINK_ROUTE` read), `bind` on any family other than `AF_UNIX`
(S-09 §1), `personality`, `unshare`/`setns`/`clone3` with namespace flags.

`io_uring_setup`, `io_uring_enter` and `io_uring_register` are denied
**permanently**, not pending revisit. An io_uring instance performs
filesystem and network operations submitted through a shared ring, which is
exactly the shape that bypasses per-syscall filtering: a seccomp policy that
allows io_uring is a seccomp policy with a hole the size of the ring. Rust
async runtimes that want io_uring must fall back to epoll inside agent
sandboxes.

Resource limits (cgroup): memory default 4 GiB, CPU weight 50, pids 512,
tasks-per-agent adjustable via grant `constraints`.

---

## 3. Grant → Sandbox Compilation

| Grant | Sandbox effect |
|---|---|
| `fs.read:<path>` | `--ro-bind <path> <path>` + Landlock READ |
| `fs.write:<path>` | `--bind` + Landlock READ/WRITE/MAKE/REMOVE |
| `net.egress:<host:port>` | `pasta` egress allowlist entry; DNS pinned to resolved IPs at grant time, re-resolved on TTL; wildcard hosts → SNI-based filtering via local proxy (S-09) |
| `dbus:<name>[.<iface>]` | `xdg-dbus-proxy --filter --talk=<name>` (+ `--call=`) with proxy socket bound in |
| `secret.use:<name>` | nothing in sandbox; credential broker (S-08) is reachable only via `agentd` |
| `launch` targets | launched binaries must exist under `/usr` inside the sandbox; scripts under scratch allowed only with `launch.shell` |
| `launch.outside_sandbox` | the *launched app* runs in the human's session with its window bound to the agent's grants; the agent process itself stays sandboxed |

Compilation is deterministic; the resulting `bwrap` argv, Landlock ruleset,
and seccomp program hash are recorded in audit with the grant id.

---

## 4. GPU & Display Access

Agents have **no** `/dev/dri` by default: they perceive through the
protocol, not by rendering. Agents that legitimately need GPU (local
inference runners under `system:` principals, not agents) run outside this
profile. An agent-launched GUI app (via `launch`) gets a *nested* profile
(§5) that includes `/dev/dri` and a Wayland socket to the compositor's
**public** socket with a `wp_security_context_v1` tag carrying the agent id,
so the compositor knows which principal launched it.

---

## 5. Nested Profile (apps launched by agents)

Same as base, plus: `/dev/dri` (render nodes only), `$WAYLAND_DISPLAY` to
the public socket via security-context, fonts, icons, locale, `/dev/shm`,
optional PipeWire socket if `dbus:org.freedesktop.portal.*` granted.
Inherits the agent's `fs.*` and `net.egress` grants; no MCP socket.

The compositor tags all toplevels from this cgroup with
`launched_by=agent:<id>`; the launching agent's scope
`principal:launched_by_self` matches them.

---

## 6. `agentd` and `registryd` Profiles

- `agentd`: no network (unless remote MCP, v2), no home, privileged
  compositor socket bound in, per-agent MCP sockets it creates, IPC to
  `policyd`. seccomp base.
- `registryd`: AT-SPI bus access (`dbus:org.a11y.*`), compositor
  perception IPC, no network, no input devices, no home. It receives
  capture buffers for non-`secret` surfaces only (F-02 §10.4 proposed
  stance adopted).

---

## 7. Escape Testing (into S-10)

- Verify each denied path from inside a running agent sandbox:
  `/dev/input`, `$WAYLAND_DISPLAY`, policy dirs, other agents' scratch,
  raw sockets, `ptrace` of sibling, network to non-allowlisted host, D-Bus
  call outside allow rules.
- Verify Landlock holds when bubblewrap is bypassed (simulate by running
  the Landlock ruleset alone).
- Verify launched-app toplevels carry the correct `launched_by` tag and
  cannot be claimed by another agent's scope.

## 8. Open Decisions

1. `io_uring` deny in v1 (proposed: deny; re-enable per profile later).
2. `pasta` vs `slirp4netns` (proposed: `pasta`, faster and maintained).
3. Whether agents may ever get `/dev/dri` directly (proposed: no; local
   inference is a `system:` service).
4. Default memory/pids limits per profile tier.


---

<!-- ===== FILE: S-04_AUDIT.md ===== -->

# S-04 — Audit Schema, Storage & Query (Draft v0.1)

Depends on: THREAT_MODEL.md (T11, A5), S-01, COMP-12. Consumed by: I-04
(training data), S-11 (incident response), X-02.

The audit log is the system's memory of what agents did, why it was
allowed, and what they saw. It must be complete, tamper-evident,
queryable, and useful as classifier training data — while never becoming
a keylogger.

---

## 1. Record

Canonical CBOR; JSON projection for tooling.

```
Record {
  seq:        u64                // strictly increasing, per store
  ts:         u64 ns (CLOCK_REALTIME) + mono: u64 (CLOCK_MONOTONIC)
  kind:       Kind
  principal:  string             // agent:<id> | human | system:<daemon>
  grant_id:   string?            // ULID of governing grant
  task_id:    string?            // ULID of the owning task (A-04)
  chain_id:   u128?              // provenance chain evaluated against (S-07 §5)
  req_id:     u64?
  serial:     u64?               // compositor event serial
  body:       <per-kind struct>
  prev_hash:  [u8;32]
  hash:       [u8;32]            // BLAKE3(prev_hash || canonical(record sans hash))
}
```

`chain_id` is present on `request`, `perception`, `input`, `channel` and
`decision` records. `task_id` is present on `request`, `decision`, `prompt`,
`input` and `channel` records. Both are absent, not zeroed, where they do
not apply: a nullable field that is always populated stops being evidence.

### 1.1 Kinds and bodies

| Kind | Body |
|---|---|
| `request` | interface, request name, args (secrets elided per §3), target handles, target class, node ids, expected_generation |
| `decision` | outcome (allow/deny/prompt/defer), rule_id, phase, latency_us, defer_detail? (classifier score, features hash) |
| `prompt` | prompt text shown, options, answer, human latency, resulting grant_id? |
| `result` | status, detail, focus_handle, generation, latency_us |
| `input` | seat, event type, keycode/keysym/button/axis (agent seats only), req_id |
| `focus` | seat, from_handle, to_handle, cause (human/agent/req_id/client) |
| `capture` | kind, target, region, scale, format, content_hash, redacted_regions |
| `perception` | tree/text read: handle, generation, node count, node id list hash, source_mix, bytes |
| `channel` | channel, msg id, from, size, provenance chain hash |
| `grant` | the signed grant (COSE_Sign1), issuer, reason (rule/prompt/manifest) *(amended F-11)* |
| `revoke` | grants (every grant revoked by one operation), reason *(amended F-11)* |
| `launch` | argv, cgroup, sandbox program hashes, resulting handle |
| `sandbox` | compiled bwrap argv hash, landlock hash, seccomp hash |
| `policy` | table version, source file hashes, compiler warnings |
| `lifecycle` | agent start/stop/pause/resume, override on/off, `audit_gap` (dropped count; COMP-12 §1) *(amended F-13)* |
| `task` | task_id, principal, origin, origin_ref, parent_task_id, state, statement_hash, counters_snapshot, reason (A-04); emitted on every state transition |
| `net` | principal, grant_id, host, sni, ip, port, mode (`splice`\|`mitm`), bytes_up, bytes_down, duration_ms, outcome, rule_id? (S-09 §7) |
| `secret` | secret_id, rotation_counter, mode, destination, principal, grant_id, outcome, length? (S-08 §7) |
| `anchor` | periodic external anchor (§4) |

---

## 2. What Is Never Logged

- Human keystroke content or pointer coordinates. Human input produces
  only `focus` records.
- `password`-role values (never delivered anyway).
- Raw capture pixels; only `content_hash` + redaction map. Optional
  retention of capture buffers for N minutes is a separate, off-by-default,
  encrypted ring (S-11) and never leaves the machine.
- Full text of `secret`-class reads (logged as `[secret:<len>]`).
- Secret values **and hashes of secret values**. Secrets are identified in
  audit by their random `secret_id` plus `rotation_counter`. A hash of a
  low-entropy credential is offline-brute-forceable and is therefore a
  leak, not a redaction.

---

## 3. Elision Rules

`request.args` and `input` for agent seats are logged in full **except**:
`seat.text` payloads targeting `password`/`secret` nodes → length only;
`clipboard.write` payloads > 4 KiB → hash + length; `launch.env` values
matching `(?i)key|token|secret|passw` → elided.

Agent-typed text into non-secret fields **is** logged. This is agent
behavior, not human behavior, and it is the primary evidence in an
injection investigation.

---

## 4. Storage & Integrity

- Writer: `policyd` only. Sources push over `SOCK_SEQPACKET` with
  backpressure; the compositor stalls the *agent* whose records cannot be
  accepted (never the human path).
- Format: append-only segments (`audit-<date>-<n>.cbor.zst`), 64 MiB
  rotation, `fsync` per segment close and every 250 ms.
- Hash chain per store; each segment header carries the previous segment's
  final hash.
- **Anchors**: every 5 min and at rotation, `policyd` writes
  `{seq, hash, ts}` to a location outside every sandbox and outside
  `policyd`'s own writable tree (proposed: `/var/lib/eclipse/anchors/`
  owned by root, written via a tiny setuid-less helper socket; optionally
  mirrored to a hardware token or remote endpoint, off by default).
- Verification tool: `ec-audit verify` recomputes the chain and
  checks anchors.
- Retention: default 90 days full, then `request/decision/prompt/grant`
  kept 1 year, others dropped. Owner-configurable.

## 5. Query

- Local index (SQLite, rebuildable from segments) over `seq, ts, kind,
  principal, grant_id, req_id, handle, rule_id, outcome`.
- CLI: `ec-audit query --principal agent:x --kind decision --outcome deny
  --since 1h`; `ec-audit trace --req-id N` shows request → decision
  → prompt → input → result chain; `ec-audit replay --agent x --since`
  reconstructs a timeline.
- Trusted-UI panel (COMP-10) shows the live tail per agent.
- Agents have **no** access (B2). The owner may grant a *read-only
  projection* to a `system:` reviewer principal, never to agents.

## 6. Training Export (I-04)

`ec-audit export --for-classifier` emits joined tuples
`(request facts, provenance, decision, prompt answer)` with all free text
replaced by hashes unless the owner opts in per field. Prompt answers are
the labels. Export is itself an audited action.

## 7. Performance

- ≥ 50k records/s sustained on reference hardware; p99 write latency
  ≤ 1 ms into the socket.
- A `click` produces ~5 records (request, decision, input×2, result); a
  busy agent at 20 actions/s ≈ 100 records/s ≈ trivial.

## 8. Open Decisions

1. Anchor destination beyond local root-owned dir (hardware token? remote?).
   Proposed: local only in v1, hooks for both.
2. Whether agent-typed text into `normal` fields should be logged in full
   or hashed. Proposed: full (see §3 rationale), owner-configurable.
3. SQLite index vs. a purpose-built columnar index. Proposed: SQLite.


---

<!-- ===== FILE: P-01_SEMANTIC_TREE_SCHEMA.md ===== -->

# P-01 — Unified Semantic Tree Schema (Draft v0.1)

Depends on: THREAT_MODEL.md, S-01. Consumed by: COMP-09, P-02..P-08,
A-02, I-03.

One schema for every perception source (native protocol, AT-SPI2, terminal
grid, vision synthesis) so agents and `policyd` never care where a node
came from — only what it is and how much to trust it.

---

## 1. Node

```
Node {
  id:          u64          // stable within a tree generation; see §4
  role:        Role
  name:        string?      // accessible name (label)
  description: string?
  value:       Value?       // text content, numeric value, selection…
  states:      set<State>
  rect:        Rect         // surface-local logical px; compositor joins to global
  actions:     list<Action>
  sensitivity: Class        // public | normal | secret (floor from rules)
  source:      Source       // native | atspi | terminal | vision | synthesized
  confidence:  f32          // 1.0 for native/atspi; <1.0 for vision
  children:    list<u64>
  parent:      u64?
  ext:         map<string, any>   // source-specific extras (aria attrs, X11 class…)
}
```

### 1.1 Role (closed enum; mirrors AT-SPI2/ARIA; extension via `ext.role_raw`)
```
window dialog alert popup menu menubar menuitem toolbar statusbar
panel group section list listitem tree treeitem table row cell columnheader
button togglebutton checkbox radio switch link tab tablist
textfield textarea password searchbox combobox spinbutton slider progressbar
label heading paragraph text image icon canvas video
scrollbar scrollarea separator tooltip
terminal terminal_line terminal_cell
document article region navigation form landmark
unknown
```

### 1.2 State (set)
```
focused focusable selected selectable checked mixed expanded collapsed
disabled readonly required invalid busy modal hidden offscreen
editable multiline multiselectable pressed default_button
scrollable_x scrollable_y
```

### 1.3 Value
```
Text{ text, cursor?, selection?[start,end] }
Number{ value, min?, max?, step? }
Selection{ selected: list<u64> }
Url{ href }
Empty
```
Text for `password` role is always `Empty` at every source; the compositor
enforces this regardless of what the app publishes.

### 1.4 Action
```
Action { verb: Verb, label?: string, args?: schema }
Verb: activate | set_value | focus | scroll_to | expand | collapse |
      select | toggle | increment | decrement | dismiss | context_menu |
      custom:<name>
```
Actions are *offers*. Invoking one is a `seat.action` request; it may be
denied, prompted, or deferred like any action (S-01).

### 1.5 Source & confidence
| Source | Confidence | Notes |
|---|---|---|
| `native` | 1.0 | `eclipse_semantic_v1` |
| `atspi` | 1.0 | semantic confidence only; see `ext.rect_*` below |
| `terminal` | 1.0 | grid → lines/cells; TUI structure heuristic gets `synthesized` |
| `vision` | model-reported | OCR/detector output; rect from detector |
| `synthesized` | ≤0.9 | `registryd` inferred structure (TUI panes, table from text) |

**Geometric confidence is separate from semantic confidence.** Two
extensions carry it:

```
ext.rect_source     = local | global | derived | none
ext.rect_confidence = f32
```

`atspi` keeps semantic confidence 1.0 — when it says a node is a button
named "Send", it is — but its *rectangles* frequently do not deserve 1.0
(P-02 §8): stale after scroll, in the wrong coordinate space, or absent.
Collapsing both into one number means either distrusting correct semantics
or trusting wrong geometry. A click is a geometric operation; a policy
decision is a semantic one; they must be able to disagree.

Agents and `policyd` may condition on `source`/`confidence`: e.g., an
irreversible action targeting a `vision` node of confidence <0.8 is
`prompt` (S-06). Coordinate-targeted acts additionally condition on
`ext.rect_confidence`.

---

## 2. Tree

```
Tree {
  handle:      u64          // compositor surface handle (COMP §5.2)
  generation:  u64          // monotonically increasing per handle
  root:        u64
  nodes:       map<u64, Node>
  source_mix:  set<Source>
  app_trust:   trusted | standard | untrusted     // from S-05 rules
  timestamp:   monotonic ns
  complete:    bool         // false if truncated by budget
  truncated_ids: list<u64>? // subtrees elided (pruning, P-05)
}
```

One tree per toplevel; popups/menus are subtrees with role `popup`/`menu`
attached under the owning node, not separate trees, because agents think in
windows.

---

## 3. Global Coordinates & the Join

Node rects are **surface-local logical pixels**. `registryd` (or the
compositor for native trees) attaches to every delivered tree:

```
Placement { output, global_origin: (x, y), scale, transform, visible_region }
```
so `global_rect = transform(rect) + global_origin`. Agents receive both; the
compositor's `click(handle, node)` takes node ids and performs the join
itself, so agents never compute coordinates in the common path.

Clamping: the compositor clips node rects to the surface bounds. A node
that claims to extend outside its window is clipped and flagged
`ext.clamped=true` (T2).

---

## 4. Identity & Generations

- **Node ids** are stable for the life of the underlying widget within a
  tree generation. For `native`, the app assigns and must not reuse until
  the node is removed. For `atspi`, `registryd` maps AT-SPI object paths
  to ids and holds the mapping while the object lives. For `vision`,
  ids are stable across frames only if the detector matches the same
  region (IoU>0.7 and same text); otherwise new ids.
- **Generation** increments on any structural change (add/remove/reorder)
  or on a change to `rect`, `role`, `states.hidden/offscreen/disabled`, or
  `actions`. It does **not** increment on `value` text changes alone (a
  terminal scrolling would otherwise invalidate every action), but the
  `value` carries its own `value_rev`.
- Actions carry `expected_generation`; the compositor compares to the
  current generation for that handle and fails with `stale_generation` on
  mismatch (COMP §0.5).

---

## 5. Delivery Formats

- **Full**: entire tree, budget-limited (default 4,000 nodes; P-05 prunes).
- **Pruned**: relevance-ranked subset with `truncated_ids` (P-05).
- **Diff**: `{generation_from, generation_to, added[], removed[], changed[]}`
  for subscribers.
- **Flat text**: `get_text` returns `Text` for a node or a concatenated
  reading order for a subtree — the token-cheap path for reading a page.
- Serialization: CBOR over the wire; JSON in the MCP surface (A-02).
  Field names above are canonical in both.

Token guidance for `agentd`/SDK: a pruned tree of 300 nodes serializes to
~6–10k tokens of JSON; the SDK offers a compact table encoding
(`id|role|name|states|rect`) at ~2–3k for the same content.

---

## 6. Provenance

Every string an agent receives from a tree is tagged at the SDK level with
`{handle, node, source, app_trust, sensitivity}` and this tag is the first
link in any channel message's provenance chain (F-02 §7.5, S-07).

---

## 7. Sensitivity Rules at the Schema Level

- `role=password` → `secret`, always, at every source.
- Nodes inside a toplevel classified `secret` inherit `secret`.
- Class is computed by the join in S-05 §3 over: owner `classify` rules,
  role-derived (`password` → `secret`), app-declared raise, ancestor node
  class, and owning toplevel class. **The join is a maximum**, so ordering
  is irrelevant and no source can lower a class another source raised. Only
  owner policy sets a `public` base.
- Delivery: nodes above the agent's granted class are replaced by a stub
  `{id, role, sensitivity, states:{hidden}}` with no name/value/rect; the
  agent knows something is there and that it cannot see it (so it can ask
  via `grant.request`).

---

## 8. Terminal Extension

For `role=terminal` trees (P-04): `terminal_line` nodes in reading order
with `value.Text`, `ext.row`, `ext.is_prompt` (heuristic), `ext.scrollback`
(bool). Cursor exposed as `ext.cursor={row,col}` on the terminal node.
A TUI detector may `synthesize` panes/tables/menus over the grid.

---

## 9. Web Extension (P-08)

`ext.url`, `ext.frame` (iframe id), `ext.shadow_host`, `ext.aria` (raw
attributes), `ext.tag`. `role=document` per frame; cross-origin frames
carry `app_trust=untrusted` regardless of the browser's class.

---

## 10. Open Decisions

1. Default node budget (4,000 proposed) and whether it is per-agent
   configurable (proposed: yes, via grant constraint).
2. ~~Whether `value` text changes should ever bump generation for specific
   roles.~~ **Closed** — superseded by P-07 §2, which resolves it by
   *field* rather than by role. Role was the wrong axis: what matters is
   which field changed, not which kind of widget holds it.
3. Compact table encoding as default in MCP vs. JSON. Proposed: table
   default, JSON on request.

---

<!-- ===== FILE: COMP-17_DESKTOP_PROFILES.md ===== -->

# COMP-17 — Desktop Profiles (Draft v0.2)

*Added by Appendix B, B-03, 2026-09-10. v0.2: setup profiles and component
slots added by Appendix D, DA-01/DA-02, 2026-09-24.*

Depends on: C-00, COMP-13. Consumed by: D-05, D-07.

---

## 1. Model

Abyss supports three **interaction modes** *(amended ADR 0062, 2026-09-25)*, selected by configuration and
switchable at runtime without a restart:

- **WM mode** — tiling, keyboard-driven. What abyss is today.
- **Hybrid mode** — tiling plus a taskbar with window chips, tray and clock.
  What the shipped session is today.
- **DE mode** — desktop metaphor: taskbar, desktop icons, pointer-first
  navigation. *(amended C-24, 2026-11-05)* A stacking desktop in the KDE manner:
  titlebars, maximize, Quick Tile and no tiling layout (COMP-05 §3.1, §7.1).

**These are interaction styles, not capability tiers.** Neither is the "real"
mode and neither is degraded. Both are fully configurable through the GUI, both
are supported equally, and every feature outside the shell layer behaves
identically in both. A user choosing WM mode is choosing tiling; they are not
choosing to give up the settings application.

This is a presentation-layer decision inside one compositor. It is **not**
compositor swappability, and it changes nothing in COMP-02, COMP-04, COMP-08,
COMP-09 or COMP-11 — the agent architecture and the trust boundary are
identical in both modes.

## 2. The `mode` key

```kdl
mode "hybrid"     // wm | hybrid | de
```

`mode` selects **defaults that explicit configuration overrides**. It does not
force values. A user who sets `rounding 8` and then switches modes keeps their
rounding. A toggle that discards explicit configuration is one nobody touches
twice, and it would violate CHARTER §4's promise that configuration files
remain the source of truth.

What the mode selects: default keybinds, whether the desktop layer launches,
and decoration defaults. *(amended DA-02, 2026-09-24)* The autostart set, which
this sentence also listed, moved to `components` (§2.2): which bar, launcher
and notifier run is a per-slot choice, not a consequence of the mode. `mode`
still decides whether a configured panel is *shown*.
*(amended C-24, 2026-11-05)* The window-management behaviour itself follows
`mode` and is not a default: under `de`, windows stack and have the chrome of
COMP-05 §7.1, and under `wm` and `hybrid` they do not. The keys it defaults
stay overridable: binds, `focus-follows-mouse`, decoration values. §1's "changes
nothing in COMP-02" means the render and capture rules; COMP-02 §7 and §8 say
how this chrome goes through them.

Mode changes apply on hot reload (COMP-13 §1.2); the session changes shape
without a restart.

### 2.1 Setup profiles *(added DA-01, 2026-09-24)*

A **setup profile** is a named bundle of defaults, one for every choice D-07's
graphical installer asks (first boot is booting the ISO): `mode`, every component slot (§2.2), the application set,
and the agent stack. Four exist:

- **Minimal**: nothing optional chosen. For the user who configures everything.
- **Standard**: the native EclipseOS desktop. Applications are asked, not
  assumed.
- **Full**: Standard plus a working application set (browser, office, image
  editor, file manager, media player).
- **Agentic**: Standard plus the agent stack and agent workspaces.

**Like the modes, these are defaults, not tiers.** Every value a profile picks
is shown preselected and can be changed individually, in setup and at any
time after. Picking Minimal does not lock anyone out of the native bar, and
picking Agentic grants no agent anything (below).

**A profile is a one-time seed, not a runtime layer.** It is chosen *inside*
the live-medium session, in the same graphical setup that partitions the disk and
installs the system (D-07 §4), so the choices are seen live before they are
committed. It writes ordinary values into `abyss.kdl` through COMP-13 §1.4, and
that file is copied to the installed system. After setup, nothing
reads the profile. `setup.profile` records which one was chosen, for reference
only. Choosing a different profile later means re-running setup
(`ec-setup --reconfigure`), which starts from the current files. A live profile layer under explicit config would give
every value three possible sources and make "why is this set" unanswerable
from the file, against CHARTER §4.

| Choice | Minimal | Standard | Full | Agentic |
|---|---|---|---|---|
| `mode` | `wm` | `hybrid` | `hybrid` | `hybrid` |
| `components.bar` | `none` | `hyperion` | `hyperion` | `hyperion` |
| `components.launcher` | `ec-launcher` | `ec-launcher` | `ec-launcher` | `ec-launcher` |
| `components.notifications` | `none` | `ec-toasts` | `ec-toasts` | `ec-toasts` |
| terminal | `foot` | `foot` | `foot` | `foot` (`cataclysm` once P-04 exists) |
| browser, office, image editor, file manager, media player | none | asked, none preselected | `firefox`, `libreoffice-fresh`, `gimp`, `nautilus`, `mpv` | asked, none preselected |
| agent stack | off | off | off | on (`agentd`, `brokerd`, egress proxy) |
| policy starting point | locked down | locked down | locked down | locked down (default) or curated preset (opt-in) |

Minimal keeps a launcher and a terminal because a session with neither cannot
start anything. It is the smallest *usable* set, not the empty one.

**The Agentic profile confers no authority.** It installs and enables
software. The policy starting point is **locked down**, the shipped fail-closed
`policy.kdl`, for every profile including Agentic. A **curated preset** is
offered to Agentic users as an opt-in. It is applied only through the COMP-10
§3.9 policy editor, on the installed system at first login, summoned by chord,
where each rule is shown as a pending change and accepted or struck by the
human. The setup program cannot write `policy.kdl` (COMP-13 §1.3), does not try,
and does not carry it from the live medium to the target.

Until COMP-16 milestones 11–25 deliver the agent stack, Agentic is offered
marked *preview* and installs only what exists.

### 2.2 Component slots *(added DA-01, 2026-09-24)*

```kdl
components {
    bar "hyperion"              // hyperion | waybar | quickshell | none
    launcher "ec-launcher"
    notifications "ec-toasts"
}
```

A slot is a replaceable piece of the desktop. Its candidates come from a
root-owned catalog (D-07 §4.1), which maps each candidate id to its packages
and to what starts it. `abyss-session` starts what `components` names. An id
the catalog does not know is refused at parse time, naming the key (COMP-13
§1.2). The slots are `abyss.kdl` keys like any other, so the settings GUI and
`ec-ctl` reach them (COMP-13 §1.5), and a slot change applies on hot
reload by stopping the old candidate and starting the new one.

ADR 0038's "no Quickshell" is about the *default* userland and stands. Offering
Quickshell or waybar as a non-default candidate is the modularity ADR 0052's
"one crate per swappable component" was for.

## 3. Settings GUI

Required by CHARTER §4. A client over the COMP-13 §1.4 write API, scoped to
**`abyss.kdl` only**: appearance, input, outputs, layouts, keybinds, and the
COMP-03 §1.1 screen-edges selector.
*(G-05)* An add-on whose settings belong in Settings keeps them in its own
`abyss.kdl` block, served to it by `get_config`, so Settings still writes
nothing else; Oracle Eyes' `oracle-eyes` block is the first (ADR 0072).

Because it can only write `abyss.kdl`, it is an ordinary Wayland client — it is
**not** in the TCB, needs no anti-spoofing story, and can be sandboxed freely.
Agent configuration and policy are edited by a separate trusted surface,
COMP-10 §3.9.

Where a user navigates to a policy-owned setting, the correct behaviour is to
show its current value read-only — if COMP-13 §1.3 permits the read at all —
and offer to summon the policy editor. Not to fail silently, and not to hide
that the setting exists.

**Its controls are generated from the configuration schema** (COMP-13 §1.5),
not hand-built per key. Bespoke controls are permitted where a generated widget
would be poor — the COMP-03 §1.1 screen-edges selector is the motivating case —
but a key with no control at all is a tracked exception on a list that may only
shrink, never a quiet omission.

**The settings GUI keeps no persistent state of its own.** Anything it
remembers between sessions lives in `abyss.kdl` and is therefore equally
reachable from a shell. A graphical front end that keeps its own store breaks
CHARTER §4's source-of-truth rule and creates exactly the GUI-only lock-in
COMP-13 §1.5 exists to prevent.

## 4. Relationship to Z-01

Z-01 ("Native desktop environment / shell") remains deferred to post-v1 ship.
DE mode is a configuration profile over D-05 default userland, not a native
shell. **If DE mode later grows native components, that is Z-01 arriving early
and must be re-decided explicitly rather than allowed to drift.**

*(amended C-06, 2026-09-23)* Re-decided explicitly: ADR 0038 makes the D-05
userland native Rust and says so — it pulls part of Z-01 forward. What remains
deferred under Z-01 is the rest of a native shell beyond the D-05 components.

## 5. Test Plan (into COMP-15)

- Flip `mode`, hot-reload, confirm the session changes shape without a restart
  and without dropping any explicitly-set value.
- Confirm every setting reachable in one mode is reachable in the other.
- Confirm the settings GUI cannot write any `policy.kdl` key by any path.
- *(DA-01)* For each profile, accepting every default produces exactly the
  §2.1 row in `abyss.kdl`, and nothing reads `setup.profile` afterwards.
- *(DA-01)* Change `components.bar` and hot-reload: the old bar exits and the new
  one starts, with no restart. An unknown candidate id is refused.
- *(DA-01)* Choosing Agentic leaves `policy.kdl` byte-identical until the
  human commits a change in the policy editor.

## 6. Open Decisions

1. ~~Whether DE mode's default userland is Quickshell configuration or native
   crates. Proposed: Quickshell first, revisit once the shape settles.~~
   **Resolved by ADR 0038** *(amended C-06, 2026-09-23)*: native Rust (iced),
   no Quickshell.
2. Whether desktop icons are in v1 scope. They are the largest single piece of
   DE mode and the least security-relevant.
3. *(DA-01)* Full's application list beyond the five §2.1 slot defaults, and
   which alternative candidates the catalog admits (D-07 §11).
4. *(DA-01)* The curated Agentic preset's contents. It cannot be written before
   S-01's grant set exists, so until then the opt-in is shown disabled.

---

<!-- ===== FILE: COMP-18_ANNOTATION_OVERLAYS.md ===== -->

# COMP-18 — Annotation Overlays (Draft v0.2)

*Added 2026-09-15 for the Oracle-Eyes addon. See ADR 0040 and ADR 0041.
Amended 2026-09-22: titles and the pick marker (§3.1, ADR 0054).*

Depends on: C-00, COMP-10, COMP-13. Consumed by: Oracle-Eyes (`oracle-eyes/spec.md`).

---

## 1. Model

An **annotation overlay** is a short run of compositor-drawn text pinned to a
screen rectangle, requested over the control socket by an allowlisted local
process. It is how an addon puts a label on the screen without becoming a
client surface and without borrowing the authority of Trusted UI.

The motivating consumer is Oracle-Eyes, which OCRs a region of the screen, asks
a model about it, and shows the answer in place. Its input is therefore fully
attacker-controlled, and every rule below follows from that.

### 1.1 The annotation pass

Annotations render in their own compositor pass, prepended by each backend
alongside the capture indicator. The stacking order is fixed:

```
background / bottom layers
windows
top / overlay layers
borders
cursor
→ annotation pass            (COMP-18, untrusted)
→ trusted UI                 (COMP-10, trusted — always last)
```

**The annotation pass is not Trusted UI and must never be confused with it.**
It carries no secret phrase, renders no prompt, and grants nothing. COMP-10's
anti-spoof guarantee depends on Trusted UI remaining the final pass; a test
asserts that it still is with annotations present.

### 1.2 Capture invisibility

Annotation elements are absent from every capture target, by construction
rather than by policy: `capture_elements()` builds its own pass list from
layers and windows and never sees backend-prepended elements (ADR 0030). This
is load-bearing twice over — other clients' screenshots must not contain
answers derived from a region the capturing client may not be allowed to read,
and Oracle-Eyes must not OCR its own output and loop.

### 1.3 The compositor owns presentation

A caller supplies a rectangle and a string — optionally split into a title and
a body, and optionally with one *pick* inside the rectangle (§3.1). Everything
else — placement within or beside that rectangle, the panel's width,
collision avoidance between overlays, eviction when too many are live,
styling, and text sanitisation — is decided by the compositor, which is the
only party that knows output geometry and the only party the caller cannot
influence. **A caller must not be able to affect anything but the glyphs**,
with two bounded exceptions: the pick (which of the rectangles *inside* its
own region gets marked) and the `kind` (§3.2), which chooses between two
compositor-defined looks and nothing finer. *(G-01)* The overlay's colours are
the owner's, set in `abyss.kdl`'s `annotations` block; a caller cannot name
one.

## 2. Text handling

Rendering is the compositor's own minimal monospace glyph path (ADR 0009: no
toolkit). *(G-02)* The face is JetBrains Mono, drawn from an 8-bit alpha atlas
pre-rasterised offline and checked in (ADR 0071); trusted UI keeps its own
fixed face (COMP-10 §2), so the two never share a typeface. *(G-06)* The
atlas carries printable ASCII plus a fixed extended repertoire (Latin-1,
Latin Extended-A, Greek, selected math, punctuation and super/subscripts;
ADR 0083); a character outside it draws as `?`, one glyph per character. Before
any string is rasterised:

- C0/C1 control characters and bidi overrides are stripped, not escaped.
- Length is clamped to a configured maximum, truncated hard.
- No markup, no escape sequence and no format specifier is interpreted; the
  string is glyphs and nothing else.

These mirror COMP-10 §3.2's rule for agent-supplied text and are tested the
same way.

## 3. Control-socket methods

Four methods on the COMP-13 socket, all `Kind::Command`, owner-uid only, and
present in the static fail-closed `TABLE` (`ipc/gate.rs`) — a name absent from
that table does not exist:

| Method | Effect |
|---|---|
| `annotation_create` | text (+ optional rectangle, `title`, `pick`, `kind`) → overlay handle. *(G-03)* With no rectangle the overlay is unanchored: the compositor places it top-centre of the focused output with no region mark, and a `pick` is rejected |
| `annotation_update` | replace the title and text on an existing handle |
| `annotation_destroy` | remove one overlay |
| `annotation_clear` | remove every overlay owned by the caller |

Overlay state is handle-keyed on `AbyssState`; there is no shared interior
mutability (C-00 single-threaded core).

Two event kinds are added to the existing `subscribe` stream:

- `keybind` — a bound annotation action fired, carrying any selected rectangle.
  Lets an addon own a hotkey without owning the seat.
- `damage` — coalesced per-output damage rectangles. Deferred: DRM's damage
  lives inside smithay's `DrmCompositor` rather than an `OutputDamageTracker`,
  so this arrives after a poll-based consumer works.

### 3.1 Titles and the pick marker

`title` is an optional string, reduced as in §2 and additionally to one line
and a hard character cap. The compositor draws it as the panel's header; the
caller chooses no styling. It exists because §2 strips newlines, so "first
line is the header" cannot be a convention in the text.

`pick` is an optional `{x, y, w, h, label}` on `annotation_create` only.
`label` is one or two ASCII letters or digits, or the call is rejected. The
rectangle is clamped like the anchor and must lie **wholly inside it**, or the
pick is silently dropped and the overlay is drawn without it. The compositor
marks the pick — *(G-04)* a rimmed wash over it and a pill carrying the label,
the label repeated in the panel's header — so a multiple-choice answer can
point at the option it names. A pick only ever marks geometry inside a region
the caller was already allowed to bracket, plus the marker's fixed furniture
(a 2 px wash overhang, and the bar and chip at most 35 px to the pick's left,
ADR 0054); it is the caller's claim, drawn in
the untrusted pass, and is capture-invisible like the rest of it (§1.2).
Moving a pick is a new overlay: `annotation_update` cannot change it.

### 3.2 Kind

*(G-01)* `kind` is an optional `"answer"` (the default) or `"error"` on
`annotation_create` only; any other value rejects the call. An `error` overlay
is drawn with a danger dot before its title and no accent, so a failure never
reads as an answer. The caller picks which of the two; the compositor owns what
each looks like.

Capture is deliberately **not** a socket capability (COMP-13 §1, non-goals).
Pixels travel the Wayland path, gated separately by
`capture { allow "<comm>" }` in `policy.kdl`. An addon therefore holds two
independently revocable capabilities, and "may draw but may no longer read" is
a reachable state.

*(E-01, 2026-09-26)* These methods, the annotation binds and the
`region-select` action are **hooks** (ADR 0066): refused, and forwarding
nothing, unless an installed add-on manifest in `/usr/share/eclipse/addons/`
names `annotations` (respectively `region-select`). Oracle-Eyes ships that
manifest. A manifest never grants capture; it may only request it.

## 4. Naming

"Oracle" is a load-bearing security term in Volume 2 — S-02's **no policy
oracle** rule, with a conformance test of its own. The Oracle-Eyes product name
is unrelated and grants it nothing. Do not conflate the two in code, config
keys or test names.

## 5. Test Plan (into COMP-15)

- Annotation elements are absent from `capture_elements()` output.
- Trusted UI remains the last pass with a non-empty annotation set.
- Sanitisation: control characters stripped, length clamped, markup inert.
- A pick outside its anchor is dropped; a malformed pick label is rejected.
- Placement never covers the anchor, never leaves the output, and keeps
  overlays clear of each other when there is room.
- Each `annotation_*` method is denied for a non-owner uid; an unlisted
  `annotation_*` name returns method-not-found.
- An annotation is not visible to an allowlisted screencopy client.

## 6. Open Decisions

1. Per-caller overlay quotas. One consumer today; the limit is global.
2. Whether the `damage` event is worth its cost in the DRM backend, or whether
   a poll is permanently good enough.

---

<!-- ===== FILE: APPENDIX_B.md ===== -->

# Appendix B — amendment record, 2026-09-10

**Applied inline to this volume on 2026-09-10.** Recorded here so the
provenance of each change is auditable, per the convention Appendix A
established. Source: owner assertions made while planning work after the first
real-KMS boot.

| ID | Target | Change | Applied |
|---|---|---|---|
| B-01 | F-01 §3 | Beginner-friendliness and theming withdrawn as v1 non-goals; DE *breadth* retained as a non-goal | yes |
| B-02 | F-01 §4 | New principle: "Configurable without a text editor" | yes |
| B-03 | Planning index, new COMP-17 | Desktop profiles: WM and DE interaction modes | yes |
| B-04 | COMP-13 §1, §1.3 | Configuration splits into `abyss.kdl` and `policy.kdl` | yes |
| B-05 | COMP-13 §1.4 | Configuration write API | yes |
| B-06 | COMP-03 §1, §1.1 | Per-output visible region (overscan) | yes |
| B-07 | COMP-10 §3.9 | Policy editor is a trusted-UI surface, summoned by chord | yes |
| B-08 | Planning index D-05 | Settings GUI added to scope; bar pulled forward into Phase 1 | yes |
| B-09 | F-01 §4, COMP-13 §1.5, COMP-17 §3 | Terminal/GUI parity: one schema, two front ends, a shrink-only exception list | yes |

**B-06 was amended on 2026-09-11** to match the implementation, which chose
scale-and-pad over the letterbox this appendix originally specified. The spec
was wrong and the code was right; the direct-scanout cost of not cropping is
now recorded in COMP-03 §1.1 rather than left to be rediscovered.

## Open decisions this appendix leaves standing

1. **Who is v1 for?** F-01 §3 still says v1 is single-user, the owner, while
   §4 now commits to configurability that implies users beyond the owner.
   These pull apart. Settle before COMP-17 leaves draft — it determines how
   much of D-05 and D-07 is v1 scope.
2. **Does "GUI installer polish" stay a non-goal?** B-01 retains it, but a
   system committed to GUI configurability with a text-only installer is
   incoherent at the seam. Affects D-03 and D-07.
3. **Does §7 gain a configurability gate?** Proposed in B-02: *a user can reach
   a working configuration without editing a file.* Not written.
4. ~~**Does Z-01 move?** Retained as post-v1 on the reading that Quickshell
   userland is not a native shell. COMP-17 §4 says when to revisit.~~
   **Resolved by ADR 0038** (C-06): the userland is native Rust, so part of
   Z-01 moved forward. The rest of Z-01 stays post-v1.

## Blocking verification

~~**COMP-13 §1.4 rests on an unverified assumption.** If the `kdl` v2 document
model cannot round-trip comments and formatting, the write API as specified
cannot be built and CHARTER §4 needs a different mechanism. The section carries
a VERIFY marker. Run the spike before building against it.~~
**Resolved by ADR 0036** (C-08): writes byte-splice the file and never
re-serialize the document, so round-trip fidelity does not depend on the
document model. The VERIFY marker is struck.

## A numbering discrepancy noticed while applying this appendix

The COMP-16 milestone table in this volume lists **14** as trusted UI and
**15** as policy-table enforcement. `STATUS.md` tracks COMP-16 **v0.2**, whose
renumbering maps old 14 → new 15 and old 15 → new 16. This volume therefore
carries pre-v0.2 milestone numbers while STATUS carries post-v0.2 ones.

**Not resolved here**, because it is not this appendix's change to make and
silently renumbering a spec is exactly the failure the root `CLAUDE.md`
forbids. B-07 is written against COMP-10 section numbers rather than milestone
numbers so that it is correct either way. Someone should reconcile the two.

**Resolved** (C-08, 2026-09-23): the COMP-16 table inline in this volume is
now v0.2 — it lists **15** as trusted UI and **16** as policy-table
enforcement, and Phase 2 carries the "Renumbered at v0.2" note. Volume and
STATUS agree; nothing was renumbered by this appendix.

---

# Appendix C — amendment record, 2026-09-23

**Applied inline to this volume (and, for C-07, Volume 2) on 2026-09-23.**
Source: an owner ruling of 2026-09-23, scoped to this resync only (not a
standing rule; F-07 §7 is unchanged) — the behaviour
built since Appendix B was deliberate, so where this volume and the code
disagreed, the text was changed to match the code. Every change was checked
against source before it was written. Nothing was renumbered.

| ID | Target | Change | Applied |
|---|---|---|---|
| C-01 | COMP-02 §9 | Effects ratified as built: blur on and rounding 13 by default; shadow, dim, animations off. Blur only behind translucent surfaces; layer-shell surfaces get blur and rounding (edge-to-edge layers square, the bar uses `bar.rounding`). COMP-14 §6 shedding order unchanged | yes |
| C-02 | COMP-02 §4 | Layer order as built: per-window blur/shadow/border/dim, IME popup, annotation pass (COMP-18 §1.1), region selector, TrustedUI last. Drag icon recorded as not yet drawn | yes |
| C-03 | COMP-04 §2 | Bindable gestures are 3/4-finger swipe only; a bound finger count is the compositor's; pinch and hold pass through. Touch and tablet as built. Device settings global with per-device `device` blocks; calibration per device only | yes |
| C-04 | COMP-05 §3.1, §4 | `blur` rule action; policy-owned actions in `policy.kdl`; `launching-principal` refused until COMP-08. Dialogs and fixed-size toplevels float by default (ADR 0053). Maximize semantics as built | yes |
| C-05 | COMP-13 §1.1, §2.1, §2.2 | Example split into `abyss.kdl` and `policy.kdl` (ADR 0037); `agents {}` marked Phase 2; reserved SUPER+space added; `xwayland` is a node. Method table gains `annotation_*`, `set_idle_inhibit`, `set_minimized`, `calibrate_output`, config methods, `unsubscribe`; `config`/`keybind` events and the `window` title change; move-to-output recorded as a bind action (ADR 0049). `scripted-input` is policy-owned | yes |
| C-06 | Planning index D-05, Z-01; C-00 §5.5, §17; COMP-17 §4, §6; Appendix B open decision 4 | Native Rust userland (ADR 0038), one crate per component (ADR 0052/0053): `hyperion` and the `eclipse-*` panes. COMP-17 open decision 1 and Appendix B open decision 4 resolved | yes |
| C-07 | Vol 2 S-05 §6 | The `trusted` row names `hyperion` and the `eclipse-*` binaries | yes |
| C-08 | COMP-01 §12; COMP-13 §1.4; F-01 §3; planning index; COMP-16 M11, M13, M14; F-07 §6; Appendix B | Struck what ADRs resolved: render-device refusal (ADR 0033), the §1.4 VERIFY (ADR 0036). F-01 §3 deadline moved to "before COMP-17 leaves draft". Index: COMP-17 Draft v0.1, COMP-18 Draft v0.2, D-01..03 written. COMP-16 citations corrected to the sections that specify each milestone. F-07 §6 invariants synced with root `CLAUDE.md`. Appendix B numbering note resolved (COMP-16 is v0.2 inline) | yes |
| C-09 | C-00 §1.4; COMP-13 §1.1; F-04 §1 | Snapshot path uses the `eclipse/` runtime namespace (matches COMP-01 §7 and the code). Agent-attention is SUPER+space, reserved, as the parser enforces. F-04 clarified as the performance reference, distinct from the D-03 install target. Conflicts with no code to decide them are listed below | yes |
| C-10 | COMP-05 §3.1 | *(2026-09-24, owner ruling)* **radiant** added as the default layout: weighted n-ary tree, per-window priority, drag-to-tile drop zones with guides (ADR 0058, supersedes the binary tree of ADR 0021, amends ADR 0057). `dwindle` kept as Dwindle Classic, `master` unchanged; drop zones and priority are radiant-only | yes |
| C-11 | COMP-02 §4, §9; COMP-13 §1.1 | *(2026-09-25)* Border glow added: `decoration.glow { enabled; active; inactive; strength }`, the shadow shader in the border colour, outside-only, between shadow and border. Shadow row corrected from "nine-slice texture" to the SDF shader it is | yes |
| C-12 | COMP-04 §2 | *(2026-09-24, owner ruling)* Bindable gestures gain `gesture "drag"`: modifier + 2/3/4-finger touchpad drag moves the window under the pointer, default Super + two fingers; two fingers claimed from finger scroll at its first event, without the modifiers scrolling is untouched; a finger count is swiped or dragged, not both (ADR 0059) | yes |
| C-13 | COMP-02 §9; COMP-05 §4; COMP-13 §1.1 | *(2026-09-27, owner ruling)* Blur gains `decoration.blur.mode` `off\|blur\|frost\|glass` (default `blur`): frost and Liquid Glass are alternative final-draw shaders over the unchanged dual-Kawase backdrop; `enabled` kept as a legacy alias; the `blur` rule takes a mode; glass widens damage expansion by its refraction offset | yes |
| C-14 | COMP-02 §9 | *(2026-09-29, owner ruling)* One macOS-like material: a toplevel blurs where its opaque region leaves gaps, not only at alpha < 1 (default `active-opacity` 1.0, content never faded); glass bends the blurred backdrop only (no level-0 copy) and adds vibrancy, a neutral two-lobe hairline rim and dither; glass defaults refraction 4, bevel 16, dispersion 0, rim 0.5; blur default 4 passes; shadow becomes two offset gaussian layers, deeper on focus | yes |
| C-15 | COMP-02 §9 | *(2026-09-29, owner ruling)* In glass mode the window border is a glass bezel: `border-size` is its width and the border colours tint its rim light (gold on focus). The bar's own margins follow `gaps-out`, so screen→bar matches windows→screen; the tiling area is unchanged (a window still shrinks by exactly the exclusive zone, as wlcs asserts) | yes |
| C-16 | COMP-02 §9 | *(2026-09-29, owner ruling)* Glass is the shipped look: `decoration.blur.mode` defaults to `glass`, the shadow ships on (`range` 16), `rounding` 9, `border-size` 1, the active border a translucent gold `#f2c33c73` and the inactive one a faint white hairline `#ffffff1a` (the bezel's rim, C-15). Gaps ship as `gaps-in` 5, `gaps-out` 3, `gaps-in-vertical` 3, `gaps-out-vertical` 7; the vertical keys are set rather than mirroring, and still mirror when unset | yes |
| C-17 | COMP-02 §9 | *(2026-09-30, owner ruling)* A layer surface anchored to all four edges and spanning its output gets no backdrop: it is a scrim or a selection overlay (slurp), not a sheet, and glass behind it smears the whole output it asks the human to read | yes |
| C-18 | COMP-02 §9, §11; COMP-13 §1.1; COMP-14 §6 | *(2026-10-04, owner ruling)* Animations ship on: `animations { preset "smooth" }`, with per-event styles and presets `off`/`subtle`/`smooth`/`lively` (ADR 0073). Animations are render-only rather than geometry-only (offset, scale, alpha, add-on transition shaders); closing and leaving windows are drawn as ghosts that are never listed, hit-tested or captured. Amends C-01's "animations off" | yes |
| C-19 | COMP-05 §4 | *(2026-10-13, owner ruling)* A fullscreen window owns its workspace: it tops the stack under only its own dialogs, and focus that restacks to another window on that workspace ends it. A new window that may not take focus maps behind it and is marked urgent | yes |
| C-20 | COMP-05 §4; COMP-07 §1 | *(2026-10-13, owner ruling)* Three window states: minimized, in the layout, fullscreen. Maximize is removed. xdg `set_maximized` is answered without `Maximized`; X11 maximize requests are declined and `_NET_WM_STATE` is cleared. The `maximized` state bit in the scene and agent protocol is always false, and `set_state(maximized)` is refused. Supersedes C-04's maximize semantics | yes |
| C-21 | COMP-02 §9; COMP-05 §4 | *(2026-10-30, owner ruling)* Content is never faded to obtain glass, with one opt-in exception: a user `translucent-region top=<px> opacity=<0..1>` window rule fades and blurs behind only that top strip, for clients that submit opaque buffers (Firefox on Wayland, ADR 0079) | yes |
| C-22 | COMP-05 §4 | *(2026-10-30, owner ruling)* The spec follows the code on rule timing: placement actions once at map, property actions on every commit and on a float toggle. New `floating` matcher. Supersedes "re-evaluated on title change" | yes |
| C-23 | COMP-02 §9; COMP-13 §2 | *(2026-10-31, owner ruling)* Keyed translucency: a strip with keys makes only pixels exactly equal to a declared key colour translucent (that key's alpha, blur behind) and fades nothing else. Keys apply only in declared regions: the strip, the whole window while the client reports a browser-owned page (`body`), the whole window for a key flagged `everywhere`, and the client's popups. `set_client_strips` takes up to four keys and is re-matched on resize; a resize commit no request matches keeps the window's stamp. A partly transparent texel matches on its un-premultiplied colour; popup blur follows the popup's own corner radius (ADR 0080) | yes |
| C-24 | COMP-02 §7, §8; COMP-05 §1, §2, §3.1, new §7.1; COMP-08; COMP-17 §1, §2; S-05 Corpus C | *(2026-11-05, owner ruling)* `mode "de"` is a stacking desktop. C-20 is scoped to `wm` and `hybrid`: under `de`, xdg and X11 maximize are honoured and windows do not tile; entering floats tiled windows in place, leaving re-tiles them. Quick Tile, titlebars, window menu, switcher, overview, previews and hot corners are compositor-drawn, are not trusted UI, and exist only under `de`. Toplevel geometry stays the content rect. Agent `set_state(maximized)` stays refused in every mode. Thumbnails are redacted like capture targets; chrome overlays are never in a capture pass list, and a redacted window's titlebar is redacted with it. Records the as-built fixed ten workspaces per output. ADR 0090 | yes |
| C-25 | COMP-02 §9 | *(2026-11-08, owner ruling)* Adaptive glass: each glass surface's tint follows the mean luminance of its blurred backdrop so the scheme's text keeps contrast (dark scheme darkens over bright, light lightens over dark), on by default with `decoration.blur.adaptive { enabled; strength }`; measured and applied on the GPU only, no readback, nothing sent to clients (ADR 0092) | yes |
| — | ADR 0049 | Citation "COMP-05 §5.1" corrected to C-00 §5.3 / COMP-05 §7 | yes |

## Open decisions this appendix leaves standing

1. ~~**Agent socket name.**~~ *Resolved by F-06 (2026-10-01): `$XDG_RUNTIME_DIR/eclipse/ec-agent.sock`.* C-00 §1.3 and §8.1 and the COMP-08 preamble said `abyss-agent-N`;
   COMP-01 §5 and COMP-13 §3 say `$XDG_RUNTIME_DIR/eclipse/abyss-agent.sock`. No
   agent socket exists in code yet.
2. **`unsupported` status.** COMP-04 §3 and COMP-08 §12 open decision 1 use
   it; the COMP-08 §2.1 status table (0–25) has no such code. Nothing in code
   decides it.
3. **Where the personal phrase is stored.** COMP-10 §2 says the compositor's
   config; COMP-13 §1.2 says a separate `$XDG_CONFIG_HOME/eclipse/phrase`,
   mode 0600. No phrase code exists.
4. **Snapshot directory.** C-00 §1.4 now agrees with COMP-01 §7 on the path,
   but runtime dir vs state dir (COMP-01 §12 item 2) is still open. No
   snapshot is written today; output layout already persists to
   `$XDG_STATE_HOME/eclipse/outputs.kdl`.
5. **What agent-attention opens.** COMP-10 §3.9 says the policy editor; code
   comments call it the pending-decision queue and cite a COMP-10 §3.10 that
   does not exist. The chord is reserved; neither target is built.
6. **Framework 13 as a performance reference.** F-04 and D-03 are
   reconciled as different roles (C-09), but whether COMP-14 gains an
   AMD/laptop measurement column is not decided.

---

# Appendix D — amendment record, 2026-09-24

**Applied inline to this volume on 2026-09-24.** Source: an owner ruling of
2026-09-24 (ADR 0060). Row IDs carry a `DA-` prefix so they cannot be read as
Tier 6's `D-0n` documents.

| ID | Target | Change | Applied |
|---|---|---|---|
| DA-01 | COMP-17 §2.1, §2.2, §5, §6; planning index | Four setup profiles (Minimal, Standard, Full, Agentic), as a one-time seed chosen in the ISO's graphical installer, never a runtime layer. `components {}` slots with a root-owned candidate catalog. Agentic confers no authority: locked-down policy by default, curated preset opt-in, applied only through the COMP-10 §3.9 policy editor. COMP-17 to Draft v0.2 | yes |
| DA-02 | COMP-17 §2 | The autostart set moved from `mode` to `components`. `mode` keeps keybinds, decoration defaults and whether a configured panel shows | yes |
| DA-03 | COMP-10 §2 | Phrase entry is compositor-drawn. While unset, `agent-attention` opens it. Set on the installed system at first login, not on the live medium. Setup learns only `phrase {set}` | yes |
| DA-04 | Planning index D-07 | D-07 written as `docs/design/D-07-first-run.md`: first boot is the ISO, whose live session runs a graphical installer covering language, network, disk, identity, profile, mode, components, apps, appearance, displays and agents, then installs. Also amends D-03 §4, §5 and D-05 §7, §8 | yes |
| DA-05 | COMP-10 §3.10; D-07 §6, §11.7 | Adds the compositor-drawn destructive-system-action confirmation and its request channel: a root-only socket in the session runtime directory, requester-side compositor authentication, human-seat-only answer with Deny as default. Extends the ADR 0053 closed list by this one surface. The compositor-drawn polkit authentication agent remains owed *(since built: §3.14, E-04)* | yes |

## Open decisions this appendix leaves standing

1. **Full's application list** and **catalog governance**: which alternative
   candidates ship, and from which repositories (COMP-17 §6.3, D-07 §11.4–5).
2. **The curated Agentic preset's contents**, which wait on S-01 (COMP-17 §6.4).
3. **The `phrase` event** is named here but not yet in COMP-13 §2's event table.
   It lands there with milestone 15, which is the first code that can emit it.
4. **Offline install and disk layouts.** Whether the floor installs without a
   network today, and layouts beyond whole-disk erase (D-07 §11.1, §11.3).
5. **Two trusted-UI surfaces owed to COMP-10** for D-07 §6: a compositor-drawn
   "destructive system action" confirmation (the disk wipe) and a
   compositor-drawn polkit authentication agent. Until they exist the TTY
   fallback installer is the only wipe path. *(Both since built: §3.10 and §3.14.)*
6. **Agent sandboxes and the system bus.** D-07 §6's helper assumes agents cannot
   reach it. S-03 must state that; until it does, it is an assumption.

---

# Appendix E — amendment record, 2026-09-26

**Applied inline to this volume on 2026-09-26**, from owner rulings of the
same day. Appendix D is reserved for the D-07 batch.

| ID | Target | Change | Applied |
|---|---|---|---|
| E-01 | COMP-18 §3 | Annotation methods, binds and region select are add-on hooks (ADR 0066), off unless an installed manifest names them. A manifest never grants capture | yes |
| E-02 | COMP-10 §3.11 | New surface: command approval for taskbar command widgets (ADR 0067). Compositor-initiated; no client may request it | yes |
| E-03 | COMP-10 §3.10 | On merging with D-07 (DA-05), the destructive-action prompt runs on §3.11's modal primitive: the granting Erase button needs Tab then Space (Enter never grants), input is ignored for the arming delay, and it is drawn front-most with the other prompts, above the §3.6 indicator. Owner review pending on the indicator ordering | yes |
| E-04 | COMP-10 §3.14; D-07 §6, §11.7 | New surface: the password prompt for polkit `auth_admin`, closing the agent DA-05 left owed (ADR 0088). The password goes only to polkit's root helper, and "delivered" in the password invariant means delivered to anything except the verifying authority (owner ruling, 2026-11-04) | yes |

---

# Appendix F — amendment record, 2026-09-30

**Applied inline to this volume on 2026-09-30**, from an owner ruling of the
same day (ADR 0069). F-06..F-14 added 2026-10-01.

| ID | Target | Change | Applied |
|---|---|---|---|
| F-01 | COMP-01 §6; ADR 0066 hook table | The agent stack is one add-on, `eclipseos-agents`: `policyd`, `agentd`, `brokerd`, the egress proxy, `registryd`, the inference router, the MCP surface and `cataclysm`. It enables a new `agents` hook. The compositor half (privileged socket, agent globals, grant verification, scope filtering, the COMP-11 table, the `eclipse_semantic_v1` server) stays compiled in and dormant. With the hook off there is no socket, no globals, no `policyd` link and no indicator, and that is the normal state, not degraded mode | yes |
| F-02 | D-07 §4.4 | `policyd` leaves the floor. The Agentic profile installs `eclipseos-agents`; no other profile does. Enabling it later is `pacman -S eclipseos-agents` until COMP-10's trusted admin prompt makes a Settings button possible | yes |
| F-03 | COMP-16 Phase 2; COMP-15 §2 | Phase 2 suites run in CI with the `agents` hook on. One added test: with the hook off, no agent global is reachable and no agent socket file exists | yes |
| F-04 | ADR 0066 add-ons | `fog-activity` depends on `eclipseos-agents` | yes |
| F-05 | COMP-01 §6 | abyss gets the `policyd` key by dialing `policyd` and authenticating the peer (session uid via `SO_PEERCRED`, `ec-policyd.service` cgroup, ADR 0070), then pins it for the session; a changed key on reconnect is refused. Replaces the root-owned `/etc/eclipse/policyd.pub`, which a per-user `policyd` (D-01 §3.4) cannot use | yes |

| F-06 | C-00 §1.3, §8.1; COMP-01 §5; COMP-08 preamble; COMP-13 §3; ADR 0066, 0069 | *(2026-10-01, owner ruling)* The agent socket is `$XDG_RUNTIME_DIR/eclipse/ec-agent.sock`, mode 0600, beside `policyd.sock`. A second compositor (the nested test session) overrides it by environment. Closes Appendix C open item 1 | yes |
| F-07 | COMP-08 §3; S-01 §3 | *(2026-10-01, owner ruling)* A handle the agent cannot see is indistinguishable from one that never existed: `invalid_argument`, detail `handle`, same code path. `out_of_scope` stays for a visible target excluded by a held capability's scope | yes |
| F-08 | S-01 §6 (policyd unavailable) | *(2026-10-01, owner ruling)* COMP-01 §6 governs: when `policyd` dies, every agent pauses until it reconnects with the pinned key. "Existing grants remain valid until expiry" is withdrawn, since revocation cannot reach abyss while `policyd` is down | yes |
| F-09 | COMP-08 §1 | `set_policy_key` is removed: the key arrives over the dialled `policyd` link (F-05), never over Wayland | yes |
| F-10 | C-00 §17 | `policyd`'s unit is `ec-policyd.service`, as shipped (renamed from `policyd.service` by ADR 0070) | yes |
| F-11 | S-04 §1.1 | *(2026-10-01, owner ruling)* A `grant` record carries the signed grant (COSE_Sign1) rather than its KDL, since only the signed form can be checked, plus readable `issuer` and `reason`. A `revoke` record lists every grant one operation revoked, so closing a task is one record, never a partial revocation | yes |
| F-12 | COMP-12 §1, §6 | *(2026-10-01, owner ruling)* An agent whose records cannot be accepted is answered `paused` and its request does nothing, rather than the request blocking. The agent retries; it already handles `paused` from the `policyd`-down path, and the compositor holds no waiting requests | yes |
| F-13 | COMP-12 §1; S-04 §1.1 | *(2026-10-01, owner ruling)* The gap marker is a `lifecycle` record from `system:abyss`, event `audit_gap`, with `dropped`: the number of human-side records the ring had no room for. No new kind | yes |
| F-14 | COMP-12 §7 open decision 1 | *(2026-10-01, owner ruling)* The human-side ring holds 4096 records | yes |

## Open decisions this appendix leaves standing

1. **The Settings enable button** waits on the trusted admin prompt (COMP-10).

---

# Appendix G — amendment record, 2026-10-02

**Applied inline to this volume on 2026-10-02**, from owner rulings of the
same day (ADR 0071, ADR 0072).

| ID | Target | Change | Applied |
|---|---|---|---|
| G-01 | COMP-18 §1.3, new §3.2 | `annotation_create` takes an optional `kind`, `"answer"` or `"error"`: a second bounded caller choice beside the pick. Overlay colours come from the owner's `annotations` block in `abyss.kdl`, never from a caller | yes |
| G-02 | COMP-18 §2 | The overlay face is JetBrains Mono from a checked-in pre-rasterised atlas, separate from trusted UI's face | yes |
| G-03 | COMP-18 §3 | The rectangle on `annotation_create` is optional; without one the overlay is unanchored, placed by the compositor, and cannot carry a pick | yes |
| G-04 | COMP-18 §3.1 | The pick marker is a rimmed wash and a label pill; the left bar is gone. The ≤35 px furniture bound of ADR 0054 still holds | yes |
| G-05 | COMP-17 §3 | Settings edits Oracle Eyes through an `oracle-eyes` block in `abyss.kdl`, keeping Settings a client of the COMP-13 §1.4 write API and nothing else. A changed model command is withheld until approved in the COMP-10 §3.11 prompt (ADR 0072) | yes |
| G-06 | COMP-18 §2 | The overlay atlas carries an extended repertoire (Latin-1, Latin Extended-A, Greek, selected math/punctuation) beside ASCII. C0/C1 controls, bidi, zero-width and combining characters are stripped, not shown as `?`. Trusted UI is unchanged (ADR 0083) | yes |
| G-07 | COMP-18 §3.1 | `annotation_create` takes a bounded `picks` array (max 16) as well as the single `pick`; the two together are refused (ADR 0082) | yes |

---

*End of Volume 1. Continues in Volume 2 with S-05 Sensitivity Classification.*
