# Commit-authoritative recursive configuration — minimal draft specification

## Status — final review; implementation not authorized

This entry records the reviewed base specification after successive
simplification decisions. It is submitted for explicit approval and is **not**
implementation authorization.

Phase-specific details listed near the end must also be approved before the
corresponding implementation phase starts (AGENTS.md §3).

The project default remains **no backward compatibility**
(docs/contributing.md): no migration, compatibility shim, or dual read path is
proposed.

With the developer's explicit authorization, `TODO/user-repositories.md` is
updated in the same PR to use the same commit-authoritative model. Its
repository-synchronization policies remain a separate, explicitly postponed
draft and are not approved by decisions in this entry.

## Authoritative state

The **newest integrated commit on the synchronized branch is the sole
authoritative configuration state**, for both additions and deletions.

- “Newest” means Git integration order, not a timestamp.
- A later integrated commit may recreate something deleted by an earlier
  commit. There are no tombstones or permanent deletion markers.
- Before the first successful synchronization, the program may read the local
  HEAD read-only but displays **synchronization required**. Discovery results
  are not configuration.
- After each successful targeted synchronization, the program reloads from the
  resulting HEAD. If a targeted push fails after integration, the operation
  returns a publication error; the validated local HEAD is retained and
  reloaded with an **integrated locally, not published** warning, and is never
  rolled back. During mass synchronization, the program loads the last valid
  cumulative HEAD, including every successfully integrated result, and emits
  warnings for failed or divergent targets. Partial success does not invalidate
  the loaded state and is never presented as global convergence. Additions are
  present and deletions are absent in the loaded trees.
- An invalid candidate is reported and never integrated. The last valid HEAD is
  retained only with an explicit warning identifying the excluded candidate; it
  is not silently presented as that candidate's state.

No `tmp/`, `pending/`, `operations/`, `suppressions/`, tombstone, distributed
journal, or global acknowledgment collection is proposed.

## Git authority and program write responsibility

Git is globally authoritative. Any local user may author a commit touching any
device, user, connection, or declaration tree. Synchronization applies the
newest valid integrated commit **without rechecking file responsibility,
ownership, origin, enrollment, or intent**. The tree must still pass structural
and identifier validation.

Program write-responsibility rules apply only when the program itself creates,
modifies, or deletes files. They constrain its editing workflows, not manual
Git edits or synchronization acceptance. These program rules include:

- immediate confirmation before a persistent write;
- immutable user names in the UI;
- immutable connection endpoints and direction in the UI;
- explicit enrollment and re-enrollment of declarations in the UI;
- confirmation before destructive UI operations.

**There is no Git-level proof of ownership, origin, enrollment, or intent.** A
manually created commit that produces a valid tree is accepted even when it
bypasses the program's write-responsibility rules. This permissiveness is
intentional and means the model is not a security boundary between users or
devices.

Actions outside Git, such as installing an SSH key or provisioning a
repository, remain separate operations requiring target-side authorization.
Their real-world state must not be inferred from configuration commits.

## Reviewed target layout

Illustrative layout under `~/.regroup-config/git/`:

```text
devices/
└── my-computer/
    ├── _.json                         # Device metadata, without name
    └── users/
        └── alice/
            ├── _.json                 # Alice's metadata, without name
            ├── connections/
            │   ├── to/
            │   │   └── bob@laptop/
            │   │       └── _.json     # Outgoing: alice@my-computer → bob@laptop
            │   └── from/
            │       └── carol@phone/
            │           └── _.json     # Incoming: carol@phone → alice@my-computer
            └── repositories/
                └── blog/
                    └── _.json         # Illustrative future collection
```

`repositories/` illustrates the convention only. Implementing user repository
synchronization is not part of this entry.

### Changes from the current layout

| Concern | Current path | Reviewed direction |
|---|---|---|
| Device metadata | `devices/<device>/device.json` | `devices/<device>/_.json`, without `name` |
| User metadata | `devices/<device>/users/<user>.json` | `devices/<device>/users/<user>/_.json`, without `name` |
| Connections | `devices/<device>/connections/<id>.json` | `devices/<device>/users/<local-user>/connections/<direction>/<remote-user>@<remote-device>/_.json` |
| Future user collections | Separate files or lists still to be defined | One entity directory per independently mutable item |

## Metadata rules

- A device `_.json` retains technical device data, including SSH host and
  signing public keys, port information, and optional `default_user`, but no
  `name`. The SSH host public key remains the stable device identity; the path
  supplies the display name.
- A user `_.json` retains data such as `first_seen`, but no `name`. The path
  supplies the user name.
- An outgoing connection on the source device stores `public_key`,
  `created_at`, and `private_key_path`.
- An incoming connection on the target device stores `public_key` and
  `created_at`, but not `private_key_path`.
- Connection endpoints and direction come only from ancestor directories,
  `to/` or `from/`, and the remote `<user>@<host>` directory. They are not
  repeated in JSON.
- Future schemas must not duplicate information already supplied by paths
  without an explicit reason.

## Identifier rules

Device, user, repository, and other collection-item identifiers use:

- length **1 to 63 characters**;
- first and last character: an ASCII lowercase letter (`a`–`z`) or digit;
- middle characters: ASCII lowercase letters, digits, `-`, or `_`;
- no uppercase, dots, accents, whitespace, slashes, `@`, or other Unicode
  characters.

A connection remote directory contains exactly one `@`, separating two valid
identifiers in `<user>@<host>` form. `to` and `from` are reserved only as
direction collection names. Invalid identifiers make the newest tree invalid;
they are not silently normalized.

## Immediate-confirmation workflows

### Add a user

1. Discovery proposes a candidate read-only and keeps it only in memory.
2. The UI asks for immediate confirmation before any persistent write.
3. **Confirm:** create the user commit directly. **Cancel, refuse, or crash
   during the prompt:** write nothing.
4. Optionally install an SSH key afterward as a separate out-of-Git operation
   with target-side authorization. Skipping or failing that operation does not
   remove the committed user.
5. Run manual synchronization for the current selection scope. A selected
   `user@device` uses targeted behavior: a fetch, divergence, or validation
   failure before integration returns an error and keeps the previous HEAD. A
   push failure after integration returns a publication error, retains and
   reloads the validated local HEAD with an **integrated locally, not
   published** warning, and never rolls it back. Main-menu and device scopes
   use mass behavior: load every validated successful integration from the last
   valid cumulative HEAD with warnings and never claim global convergence.

An unconfirmed candidate disappears on restart and must be rediscovered. No
pending directory or staging branch is needed. Configuration state and actual
SSH-key state are displayed as different kinds of information.

### Other program workflow rules

- User rename is not offered: a different name means a new user and new
  connections.
- Connection endpoint or direction changes are delete-plus-create operations.
- Device rename keeps the SSH host-key identity and commits the directory and
  reference migration.
- Declaration scans are read-only. Enrollment and re-enrollment require
  explicit UI confirmation.
- Manual commits may bypass these program workflow rules and are still accepted
  when the resulting tree is valid.

## Manual synchronization

After bootstrap, every modification workflow uses discovery matching the
current selection scope:

- no device selected in the main menu: all discovered devices and all their
  users;
- a device selected: all users of that device;
- a user selected on a device: only that `user@device`.

The main-menu and device scopes use mass synchronization with partial-warning
behavior, even when discovery yields only one target. The selected-user scope
uses targeted behavior and is valid alone. The order is read-only discovery, an
in-memory candidate, a confirmed direct commit, an optional target-authorized
out-of-Git action, then manual synchronization. Synchronization follows the
commit rather than preceding it. Initial repository creation is the bootstrap
exception.

Synchronization applies Git rather than making a new editing-authorization
decision: it does not recheck the program's write-responsibility rules. Those
rules govern only modifications made by the program itself.

1. Refuse synchronization with uncommitted working-tree or index changes.
   Configuration changes must already have been committed through an explicit
   operation.
2. Use the current selection scope defined above; do not implicitly broaden or
   narrow it. Main-menu and device scopes are mass synchronizations. The
   selected-user scope is targeted and valid alone.
3. Fetch targets independently. A targeted fetch failure returns an error and
   keeps the previous HEAD. A mass fetch failure records a warning and continues
   with the other targets.
4. For each fetched target in the chosen order, build a candidate cumulative
   tree from the last valid HEAD without advancing the authoritative HEAD, using
   a temporary ref, index, or worktree. Fast-forward the candidate when
   possible. For mass synchronization, isolate a divergent target with a
   warning, leave HEAD at the last valid commit, and do not integrate or push
   that target until a reviewed manual merge is made and the target is
   restarted. Continue other mass targets. A targeted divergence returns an
   error and keeps the previous HEAD. Do not automatically rebase and never
   force-push.
5. Validate the candidate **before advancing HEAD**: identifiers, each entity
   directory with all descendants, and references between entities at
   configuration-root level. A target counts as successfully integrated only
   after its candidate validates and HEAD advances to it. Each valid target
   advances the authoritative HEAD before the next target is processed;
   advances are not deferred to a single final update. If validation fails,
   leave HEAD at the last valid cumulative commit and do not push that target.
   Mass synchronization records a warning and continues other targets from that
   commit. A targeted validation failure returns an error and keeps the previous
   HEAD.
6. After all targets, push only the last valid cumulative HEAD without force to
   successfully integrated targets. A targeted push failure after integration
   returns a publication error, retains the validated local HEAD, and does not
   roll it back; a later synchronization may retry publication. A mass push
   failure records a warning and does not roll back validated results. Targets
   with failed fetches, divergence, or invalid candidates are not pushed.
7. After integration attempts, load only the last valid cumulative HEAD once,
   including every validated integration. A targeted success reloads normally.
   A targeted push failure after integration also reloads the retained local
   HEAD once with an **integrated locally, not published** warning. A targeted
   fetch, divergence, or validation failure before integration returns an error
   without loading the candidate and keeps the previous HEAD and loaded state.
   Mass synchronization reloads with warnings for fetch, divergence, validation,
   and push failures, and never claims global convergence.

Each valid target therefore advances HEAD independently. An interrupted mass
synchronization can leave a valid cumulative prefix; its restart presentation
and warning recovery still require explicit approval.

An invalid candidate never advances HEAD and is never loaded or pushed. The
last valid HEAD is retained only with an explicit warning identifying the
excluded target; it is not represented as that target's newest state. The
affected target may receive a corrective fetch/pull. The exact manual
corrective procedure still requires approval and must not introduce automatic
rebase or force-push. During mass synchronization, other valid candidates
continue from the last valid cumulative HEAD.

## Validation and recovery

- Validate each entity directory together with all descendants, then references
  between entities. Independent JSON parsing alone is insufficient.
- Never follow symbolic links in the configuration repository. Treat them as
  invalid and block affected writes.
- Require a clean working tree and index for authoritative reading and
  synchronization; uncommitted external edits are not merged into HEAD.
- Recovery is **forward-only**: create a revert commit, or read historical
  content through current path helpers and create a new commit. Never reset
  history or check out an older commit as current.
- Program restoration and re-enrollment confirmations are write-responsibility
  rules for the program's own edits, not Git acceptance conditions. Manually
  created valid forward-only commits are accepted for all content; newest-tree
  validation and the legacy-path prohibition remain mandatory. Declarations use
  the program's re-enrollment rule for its own edits, but manual valid commits
  are accepted too.
- Pre-layout history is audit-only unless explicitly transformed into the
  current layout. Never restore unsupported legacy paths verbatim.
- Offline or refused out-of-Git requests have no guaranteed durable request
  record. After restart, a manual runbook compares actual trees and Git history.

## Trade-offs accepted

- Later commits can recreate deleted data; deletion is not permanent.
- Any local user can alter any valid configuration tree; ownership and
  enrollment are not security boundaries.
- Program workflows require manual synchronization. Targeted synchronization is
  valid alone; mass synchronization loads partial results with warnings, and
  divergent targets are isolated for reviewed manual merges.
- Out-of-Git actions can diverge from configuration and need manual
  reconciliation.
- Recursive paths still introduce deep trees, many files, recursive scans, and
  rename cascades.

These costs are accepted in exchange for a small Git-native state model.

## Phased implementation order

No phase starts without approval of its detailed specification.

1. **Foundations:** HEAD-based loading, clean-tree checks, strict identifiers,
   atomic writes, fail-fast locks, manual stale-lock procedure, and validation.
2. **Device and user format:** `_.json`, path-derived names, removal of `name`
   and all temporary-overlay behavior.
3. **Connections:** `to/`/`from/` paths, path-derived endpoints, technical-field
   distribution, and optional out-of-Git key workflows.
4. **Manual synchronization:** scoped targets, independent fetch, fast-forward,
   divergence isolation, validation, non-force push, partial warnings, and HEAD
   reload.
5. **Program lifecycle and recovery:** immediate-confirmation workflows,
   write-responsibility rules, forward-only recovery, and manual runbooks.

Documentation and tests accompany every phase. The PR implementing this TODO
must delete this entry as required by `TODO/README.md`.

## Test plan

At minimum, cover:

- newest-commit authority for additions, deletions, and later re-creation;
- uniform scope-appropriate order for all three selection scopes: main menu
  with no device selected (all discovered devices and users), selected device
  (all its users), and selected user (only that `user@device`); discovery,
  in-memory candidate, confirmed direct commit, optional out-of-Git action,
  manual synchronization in the current scope, then reload of successful
  integrated results. Main-menu and device scopes use mass warnings, the
  selected-user scope uses targeted behavior, and no scope uses session-start
  sync;
- proof that discovery, cancelled prompts, and crashes before confirmation
  create no files, commits, `tmp/`, or `pending/` state;
- immediate-confirmation user commit followed by optional key success, skip, or
  failure without removing the user;
- acceptance of a valid commit authored by any local user, alongside rejection
  of invalid identifiers and structurally invalid trees;
- documentation and tests distinguishing the program's write-responsibility
  rules for its own edits from synchronization acceptance of manual valid
  commits without a responsibility recheck;
- clean-tree enforcement, targeted success and pre-integration errors with the
  previous HEAD, targeted post-integration push failure retaining and reloading
  the validated local HEAD with a publication warning, candidate construction
  without advancing authoritative HEAD before validation, validation before
  every per-target HEAD advance, proof that advances are not deferred to a
  single final update, fast-forward candidates, mass fetch/push warnings,
  divergence isolation for reviewed manual merge, and push/load only of the last
  valid cumulative HEAD without a global-convergence claim;
- proof that an invalid candidate never advances, loads, or pushes HEAD, that
  the last valid cumulative HEAD is retained only with an explicit exclusion
  warning, that targeted pre-integration failure returns an error and keeps the
  previous HEAD, that targeted post-integration push failure follows the
  publication-error policy, and that other valid mass candidates continue before
  the approved corrective procedure;
- entity-plus-descendant validation, cross-reference validation, and symlink
  refusal;
- forward-only revert/restored-content commits, no history rewrite, and no
  verbatim unsupported legacy restoration;
- post-restart manual runbooks over actual trees and Git history without
  guaranteed out-of-Git request records;
- existing unit/integration workflows, formatting, and the full Rust test suite;
- real `receive-*` invocation with the branch binary installed on the target's
  default PATH, including non-interactive SSH shells (AGENTS.md §9).

## Coherence decisions still requiring approval

- deterministic or explicit integration order for mass targets;
- restart presentation, reload, and warning recovery after an interrupted mass
  synchronization with per-target HEAD advances;
- the exact meaning of **synchronization required** after bootstrap and
  interruptions;
- bootstrap confirmation, permitted writes, and cancellation/crash behavior;
- the manual corrective fetch/pull procedure for divergent or invalid targets.

## Phase details still requiring approval

1. **Foundations:** HEAD reading implementation, clean-tree checks, lock-file
   locations, manual stale-lock cleanup, atomic-write durability, and validation
   diagnostics.
2. **Device/user format:** exact required and optional JSON fields.
3. **Connections:** creation flow, key rotation, technical-field serialization,
   and display of actual SSH state versus committed configuration.
4. **Synchronization:** fetch authentication, integration-order mechanics,
   candidate refs/worktrees, validation diagnostics before every per-target
   HEAD advance, manual merge UX, partial-warning aggregation, interrupted-sync
   restart handling, and bootstrap mechanics. Selection scopes, per-target HEAD
   advances, and targeted/mass push-failure policies are decided above.
5. **Lifecycle/recovery:** program write-responsibility and confirmation flows,
   forward-only restoration runbooks, and out-of-Git offline/refusal
   reconciliation.
6. **Every future collection:** schema, program enrollment rules, lifecycle,
   and tests. Repository rename policy remains in `TODO/user-repositories.md`.

Explicit approval of this base and of the phase-gate policy is required before
implementation. Each phase must then receive approval of its detailed
specification (AGENTS.md §3).

## References

- `TODO/README.md` — TODO handoff and implementation-PR deletion rule
- `TODO/user-repositories.md` — aligned declarations and target-first provisioning
- `docs/contributing.md` — English documentation and compatibility policy
- `docs/storage.md` — current storage rules to replace
- `src/config/mod.rs` — current device path helpers and constants
- `src/config/device.rs` — current device JSON schema and persistence
- `src/config/users.rs` — current user files and name handling
- `src/config/connection.rs` — current connection persistence
- `src/config/proxy.rs` — temporary-overlay behavior to remove
- `src/config/loading.rs` — current discovery and loading behavior
- `src/git/` — current fetch, pull, push, and repository helpers
- `src/cli/` and `src/interactive/state.rs` — affected command and UI call sites
- AGENTS.md §3–§4 and §9 — specification approval, worktree/PR flow, and
  target-side testing
