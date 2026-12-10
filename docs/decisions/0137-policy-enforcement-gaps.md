# 0137 — Closing the policy table's unenforced promises
Status: accepted
Date: 2026-12-08
Deciders: chase (owner), Claude (advisory)

## Context
KNOWNBUGS SEC-06 lists what `policy.kdl` accepts and nothing enforces. A
spec sweep on 2026-12-08 found the picture is narrower than the entry said:
rate counting (COMP-08 §10 step 5) and revocation push on task close, human
Revoke and Terminate are done. What is left is either unspecified or has no
named enforcer, which is why no code has been written:

- `quota="name:n"` on a capability is parsed and never counted. The spec's one
  example is `fps:2`; it states no unit and no reset rule.
- Every `defaults` key except `sensitivity` is reported `not_enforced`. The
  spec lists them (V1 6438-6451) and cites a section for each, but names no
  component that enforces them.
- `trusted_endpoint`, `profile`, `dedupe_exclude` and `irreversible` nodes are
  parsed and ignored. `RequestCtx.profile` is `""`, so a `principal_profile`
  rule cannot match. The irreversible matcher is blocked on F-03 defect 13.
- Owner policy bounds issuance only by the intersection manifest ∩ install
  policy ∩ owner policy. `dispatch.rs` mentions "S-02 grant ceilings"; no
  syntax for them exists.

Policy is fail-closed. Today the unenforced keys are logged, never silently
accepted, so none of this is a hole, only a promise not kept.

## Options
1. Leave the nodes parsed-and-reported until each spec section is amended.
   Nothing breaks, and the table keeps promising what it does not do.
2. Fix the semantics in one ADR, then enforce in the component that already
   owns each decision. Pro: each key gets one owner and a test. Con: the
   choices below are ours, not spec text, so the specs must be amended in the
   same PRs.
3. Reject any key the enforcer lacks (the table fails to compile). Honest, but
   it would make today's shipped `policy.kdl` fail.

## Decision (proposed; each numbered item is owner-reviewable)
Option 2, in this order of work.

### 1. `trusted_endpoint` issue-time check (spec text exists)
`policyd` compiles `trusted_endpoint { host … }` into the table and rejects at
issue a grant that combines a read capability over targets that can be above
`public` with `net.egress` to a host not on the list (V1 ~6305). Rejected
grants are audited `grant{outcome:rejected, reason:untrusted_endpoint}`. The
model-provider hosts are always in the list. No new syntax.

### 2. `quota="name:n"`
`n` is uses of the capability per second, counted in the same sliding window
type as `rate` (so a refusal frees up within about 1.1 s, not at a fixed
refill), in `policy::Agent`, per grant line. A quota that is not `name:n`
refuses the grant (`Unenforceable`), as an uncountable `rate` does. A capability handler spends
one unit per call unless it documents otherwise. Breach: `quota_exceeded` with
`name` as detail, class `exhausted`, retryable after the refill. A breach is
not audited per event (as with `rate_limited`); a breach count feeds the
S-11 I1 signal once that exists.

### 3. `defaults` keys: who enforces what
| Key | Enforcer | Behaviour |
|---|---|---|
| `prompt_timeout`, `defer_timeout`, `dedupe_window`, `downgrade_grace` | compositor, `policy/enforce.rs` and `protocols/agent/dedupe.rs` | Read from the table instead of constants; the dedupe retention floor stays `max(dedupe_window, prompt_timeout+30 s)`. |
| `provenance_max_links` | compositor | Chains past it are truncated and marked `chain_truncated`. |
| `irreversible_per_hour`, `communication_per_hour`, `financial_per_hour`, `denied_irreversible_streak` | compositor, task journal | S-06 §8 breakers: breach pauses the agent, audited `lifecycle{reason:circuit_breaker}`. Blocked until the irreversible matcher exists; `irreversible_per_hour` counts nothing before then. |
| `egress_upload_per_request`, `egress_upload_per_hour` | egress proxy (S-09) | Out of scope here; the key stays `not_enforced` until the proxy exists. |
| `app_trust` | compositor | The class an app with no `trust` rule gets; may only lower trust (ratchet). |
`policyd` keeps compiling and validating the keys (a bad value is a table
error) and stops reporting those it hands to the compositor as not enforced.

### 4. Profiles
A `principal "<pkg>" profile "<name>"` node binds a principal to a profile.
The compositor fills `RequestCtx.profile` from the compiled table; an unbound
principal has the profile `""`. A profile body holds breaker overrides
(`irreversible_per_hour` etc.); the compiler warns when a profile raises
`financial_per_hour` above 3 (S-06 §8).

### 5. Grant ceilings
A `ceiling "<capability>" { expires "<dur>"; rate …; scope … }` node in owner
policy bounds what `policyd` will issue, applied after the intersection. A
request over it is rejected `ceiling_exceeded` and audited. Ceilings only
narrow; an absent ceiling means the intersection alone, as today.

### 6. Revocation recipients
Every revocation `policyd` emits goes to the compositor, agentd and
brokerd (`To::All`), including a human Revoke/Terminate relayed through it;
the asker-only reply stays as the acknowledgement. The sandbox builder and
the egress proxy learn of revocation through agentd.

## Consequences
- Items 1, 2, 4 and 5 add `policy.kdl` syntax; `docs/CONFIG.md` or the policy
  reference and the V1 grammar are amended in the same PRs.
- Item 3's breaker rows stay inert until F-03 defect 13 lands; the
  `not_enforced` report keeps saying so.
- Each item lands as its own PR with a test that the key is no longer reported
  `not_enforced` and that a breach returns the named status.
- Touches TCB paths (`policy/`, `ec-policyd`): owner line-by-line review.
- Owed: spec amendments for items 2, 4 and 5 (they are decisions, not spec text).

## Revisit when
F-03 defect 13 lands (the irreversible matcher), the egress proxy (S-09)
exists, or a shipped capability defines a `quota=` whose unit is not "calls".
