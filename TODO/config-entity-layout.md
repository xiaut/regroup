# Extensible recursive configuration layout — Git-minimal draft specification

## Status — final review; implementation not authorized

This entry records an item-by-item design review and a subsequent simplification
decision. The decisions below are submitted for explicit approval as the **base
specification**. They are not yet authorization to implement.

Phase-specific details listed near the end must also be approved before the
corresponding implementation phase starts (AGENTS.md §3).

The project default remains **no backward compatibility**
(docs/contributing.md): no migration, compatibility shim, or dual read path is
proposed.

With the developer's explicit authorization, `TODO/user-repositories.md` is
updated in the same PR to align its declaration layout and enrollment model
with this entry. Its repository-synchronization policies remain a separate
draft.

## Goal and simplification decision

Make the on-disk configuration recursively extensible, reduce shared JSON
files that independent components might edit concurrently, and avoid
duplicating information already represented by paths.

The reviewed convention is:

- an **entity** is a directory named after its identifier;
- its cohesive metadata lives in `_.json` inside that directory;
- each **collection** is a subdirectory;
- every collection item is an entity directory with its own `_.json`, including
  leaves that may later gain subcollections;
- independently mutable items do not share a JSON file;
- device and user names are derived from paths, not duplicated in `name`
  fields;
- connection endpoints and direction are derived from paths, not duplicated in
  connection JSON.

The model is deliberately **Git-minimal**:

- no `operations/` journal, `suppressions/` collection, tombstone collection,
  distributed acknowledgment protocol, or global cleanup protocol is proposed;
- Git history is the audit trail and the source for manual restoration;
- collection scans may propose items read-only, but every declaration or
  re-enrollment write requires an explicit, confirmed user operation;
- remote mutations are best-effort. Offline targets, refusals, and partial
  cascades require visible manual reconciliation rather than a distributed
  transaction.

This trades automatic discovery writes and global offline guarantees for a
smaller and easier-to-audit design.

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

The temporary overlay mirrors ordinary device configuration under
`~/.regroup-config/tmp/`. It contains no authoritative operation journal or
suppression state.

### Changes from the current layout

| Concern | Current path | Reviewed direction |
|---|---|---|
| Device metadata | `devices/<device>/device.json` | `devices/<device>/_.json`, without `name` |
| User metadata | `devices/<device>/users/<user>.json` | `devices/<device>/users/<user>/_.json`, without `name` |
| Connections | `devices/<device>/connections/<id>.json` | `devices/<device>/users/<local-user>/connections/<direction>/<remote-user>@<remote-device>/_.json` |
| Future user collections | Separate files or lists still to be defined | One entity directory per independently mutable item |

## Metadata rules

### Device and user entities

- A device `_.json` retains its technical device data, including the SSH host
  public key, signing public key, port information, and optional
  `default_user`. It has **no `name` field**. The SSH host public key remains
  the stable device identity; the path supplies the mutable display name.
- A user `_.json` retains data such as `first_seen`. It has **no `name`
  field**. The path supplies the user name, and user names are immutable as
  described below.
- Future entity schemas must not reintroduce information already supplied by
  their path without an explicit reason.

### Connection entities

A connection retains **one authoritative copy on each involved device**. On
the source device it is beneath the source user's `connections/to/`; on the
target device it is beneath the target user's `connections/from/`.

| Copy | Path-derived information | Technical JSON fields |
|---|---|---|
| Outgoing, on source device | Local source user/device, `to` direction, remote target user/device | `public_key`, `created_at`, `private_key_path` |
| Incoming, on target device | Local target user/device, `from` direction, remote source user/device | `public_key`, `created_at` |

The ancestor device/user directories identify the local endpoint, `to/` or
`from/` identifies direction, and the remote directory identifies the other
endpoint. **No endpoint or direction is repeated in either JSON copy.**

`public_key` and `created_at` are intentionally present in both copies.
`private_key_path` is source-local and is not copied to the target device.
Exact required/optional serialization and key-rotation adaptation are
connection-phase details.

## Identifier rules

The reviewed syntax for device, user, repository, and other collection-item
identifiers is:

- length **1 to 63 characters**;
- first and last character: an ASCII lowercase letter (`a`–`z`) or digit;
- middle characters: ASCII lowercase letters, digits, `-`, or `_`;
- no uppercase, dots, accents, whitespace, slashes, `@`, or other Unicode
  characters.

Consequences:

- there is no case folding or Unicode normalization to define: such input is
  rejected rather than silently changed;
- `.` and `..` are impossible, as is a literal `_.json` identifier;
- a connection remote directory contains **exactly one `@`**, separating two
  valid identifiers in `<user>@<host>` form;
- `to` and `from` are reserved only as direction collection names, not
  globally forbidden identifiers;
- old names that do not satisfy these rules are not accepted through a
  compatibility path.

## Ownership, authorization, and concurrency

### Normal writes versus lifecycle exceptions

| Operation | Reviewed authorization |
|---|---|
| Modify device settings such as `port` and `default_user` | Any user **local to that device** |
| Rename or delete a device and its local cascade | Any user **local to that device**, after explicit confirmation |
| Normal writes to a user's metadata and collections | Only that user on that device |
| Delete an individual user and its local cascade | Any user **local to that device**, after explicit confirmation |
| Write a connection copy | Only the local member on the device holding that copy |
| Request remote deletion | The owner of either copy may ask; the remote owner must explicitly confirm when reachable |
| Write another device's tree directly | Never; a remote operation must run as the authorized local owner |

**Security consequence accepted during review:** any local user can delete all
local data, either through an individual user cascade or through the whole
machine cascade. This model is not a security boundary between local users for
these destructive administrative operations. Interactive confirmation is
mandatory.

The initiator's confirmation authorizes only local steps. A remote owner must
separately confirm a remote destructive step when that owner is reachable.
There is no global approval matrix or persistent approval collection.

### Locking and atomicity

- File replacement must be atomic so readers never see a half-written JSON
  file.
- If a file lock or Git lock is already held, the operation **fails
  immediately with an explicit error**. It does not wait, retry silently, or
  overwrite the current writer.
- The same rule applies to a stale lock left by a crash. Automatic timeout-based
  lock breaking is forbidden. A documented manual inspection and cleanup
  procedure is required.
- Independent files reduce shared-file conflicts, but do not eliminate Git
  conflicts, semantic conflicts, or the need for manual reconciliation.

## Git-minimal lifecycle rules

### Rename

- **Device:** renaming preserves the same device identity because the SSH host
  key is unchanged. Commit the local directory move and make a best-effort
  request to migrate every affected remote connection path and remaining
  reference. Connection `public_key` and `created_at` are preserved. Offline or
  refused remote migrations require forward-only manual reconciliation using
  actual trees and Git history.
- **User:** names are immutable. A different name means a new user and new
  connections; `first_seen` and old connections are not migrated.
- **Connection:** endpoints and direction are immutable. Changing them means
  deleting the old connection and creating a new one. The automatic path
  migration caused by an approved device rename is the explicit exception.

### Delete

- Ordinary local data is deleted from **both `git/` and `tmp/`** and the local
  deletion is committed, preventing a stale temporary copy from resurrecting it.
- **Connection:** the owner of either copy may request global deletion. The
  initiator deletes the local copy after confirmation. Each remote owner must
  explicitly confirm before their copy is deleted. Offline or refused remote
  deletion leaves a visible partial state for manual reconciliation.
- **Device:** deletion cascades through the local device tree, its users and
  collections, related SSH state, and remaining local references. Remote
  connection copies and references are handled by best-effort requests with
  the same remote-confirmation rule.
- **User:** deletion cascades through the local user tree and collections. Any
  `default_user` reference to the deleted user is removed; existing
  implicit-default display rules remain unchanged. Remote copies are handled
  by best-effort requests.
- **Declarations:** deleting a declaration does not delete underlying user data
  and creates no suppression marker. A later explicit, confirmed enrollment or
  re-enrollment may recreate it; Git history shows the earlier declaration.
- Every local destructive operation requires explicit confirmation. Every
  remote destructive step requires the remote owner's explicit confirmation
  when reachable. No global completion or cleanup guarantee is provided.

### Partial failure and refusal

- A failed or refused remote step leaves the actual partial state visible and
  requires manual reconciliation. Local logs and Git history record changes
  that were committed; no separate operation history is added. An unattempted
  or refused request may leave no commit or durable request record, so after a
  restart the manual runbook compares actual trees and Git history without
  guaranteeing that the requested target or outcome survives.
- Automatic distributed rollback, automatic retry journals, and timeout-based
  cleanup are not proposed.
- If the partial state violates tree invariants, the invalid-tree policy below
  applies.

### Forward-only Git recovery

- The newest commit on the synchronized branch selects the candidate current
  Git state, subject to validation. An invalid newest commit is quarantined,
  not accepted as valid merely because it is newest. Temporary-overlay rules
  remain separate.
- Recovery always moves **forward with a new commit**: use `git revert`, or
  read historical content and write it through the current path helpers before
  committing it. Never reset history or check out an older commit as the
  current state.
- Every restoration is an explicit, confirmed operation. Declarations are
  restored only through confirmed re-enrollment and its new commit, never by
  bypassing that flow with a direct checkout.
- Non-declaration content must be written in the reviewed layout and validated.
  Pre-layout history is audit-only unless its content is explicitly transformed
  into the current layout; verbatim restoration of unsupported legacy paths is
  forbidden.
- Git history is not an active coordination service: it does not guarantee
  that an offline pair has seen a deletion or will not make a new explicit
  write.

## Proxy, validation, synchronization, and quarantine

- For ordinary configuration, preserve per-file `git/ ∪ (tmp/ − git/)` reads
  with `git/` winning. Group the selected files by **entity directory** and
  validate each entity together with all its descendants; then validate
  references between entities at configuration-root level.
- This entity boundary detects directory-level hybrids that independent JSON
  validation would miss. A hybrid that violates invariants follows the
  quarantine policy below.
- Ordinary deletion on the initiating machine removes the selected data from
  both layers and commits the deletion.
- After every pull on every replica, diff the pre/post Git trees. For paths
  deleted by the pull, remove matching `tmp/` entity directories only when the
  entity identity also matches, then validate again. If identity or intent is
  ambiguous, fail and require manual reconciliation rather than deleting
  blindly. This also applies to revert and restoration commits.
- For an invalid tree, continue reading valid entities and report precise
  errors, but block local writes, cascades, enrollment, and push.
- Allow `fetch`/`pull` so a corrective change can arrive; block `push` so the
  invalid state is not propagated. Validate again after every pull.
- If a pull produces or receives an invalid tree, keep it in **logical
  quarantine** for diagnosis and allow a later pull to deliver a fix. Do not
  automatically roll back, repair, or delete it. Quarantine is a state, not a
  requirement to move files into another directory.
- A clean Git merge that violates entity or reference invariants is invalid in
  exactly the same way as malformed JSON or an orphan collection.
- Never follow symbolic links in `git/` or `tmp/`. Treat them as invalid and
  block affected writes with an explicit warning.
- Legacy device, user, and connection paths are not read as compatibility
  paths.

## Trade-offs acknowledged during review

- **Sibling file plus directory** (`devices/my-computer.json` and
  `devices/my-computer/`) was rejected because of file/directory collisions.
- **Aggregating a user's collections in one JSON file** was rejected because
  independent components could rewrite the same file concurrently.
- **Duplicating connection endpoints in JSON** was rejected because the path
  already supplies them and two sources could contradict each other.
- **Hybrid leaf files** were rejected in favor of one uniform entity convention.
- The Git-minimal decision intentionally gives up automatic declaration writes,
  durable automatic-discovery opt-outs, distributed acknowledgments, and global
  offline deletion guarantees. Explicit enrollment, Git history, and manual
  reconciliation replace them.
- Remaining costs include deeper paths, more files, recursive scans,
  mutable-path rename cascades, and best-effort distributed lifecycle
  operations. The model mitigates these costs; it does not eliminate them.

## Phased implementation order

No phase starts without approval of its detailed specification.

1. **Foundations:** centralized path helpers, strict identifiers, atomic file
   replacement, fail-fast file/Git locks, manual stale-lock procedure, entity
   validation, and cross-reference validation.
2. **Device and user format:** `_.json`, path-derived names, removal of `name`,
   proxy discovery, and tests.
3. **Connections:** `to/`/`from/` paths, path-derived endpoints and direction,
   reviewed technical-field distribution, ownership, and receive-side call
   sites.
4. **Proxy and synchronization:** entity-boundary validation, two-layer
   deletion, invalid-tree write/push blocking, corrective pulls, logical
   quarantine, and symlink refusal.
5. **Git-minimal lifecycle:** device-rename migration, immutable
   user/connection rules, local cascades, best-effort remote requests,
   explicit enrollment, Git-history recovery, and manual reconciliation.

Documentation and tests accompany every phase. The PR implementing this TODO
must delete this entry as required by `TODO/README.md`.

## Test plan

At minimum, cover:

- identifier boundaries: empty names, 1 and 63 characters, 64 characters,
  invalid first/last characters, uppercase, dots, accents, whitespace, slashes,
  `@`, and every allowed middle character;
- exactly-one-`@` parsing for connection remote directories and rejection of
  ambiguous or invalid endpoints;
- device/user round trips without `name`, with identity and display name derived
  from their respective stable key and path;
- outgoing/incoming connection round trips with endpoints and direction derived
  solely from paths, and proof that `private_key_path` is absent on the target;
- every ownership and lifecycle-authorization rule, including the accepted
  ability of any local user to perform destructive local cascades;
- atomic replacement, immediate failure on file/Git locks, and manual recovery
  from stale locks after a crash;
- device-rename migration, immutable user/connection behavior, and the explicit
  device-rename exception;
- local and best-effort remote deletion, offline targets, remote refusal, and
  visible manual reconciliation without automatic rollback; after restart, the
  runbook uses actual trees and Git history without guaranteed request records;
- deletion from both layers on the initiator and diff-guided `tmp/` purging
  after pull on a second replica, including identity-conflict fallback to
  manual reconciliation and proof that deleted data does not resurrect;
- entity-directory merge validation with descendants, cross-reference
  validation, and directory-level hybrids that independent JSON checks miss;
- explicit declaration enrollment and re-enrollment, with proof that scans and
  read-only startup never write declarations;
- forward-only recovery through revert or restored-content commits, newest-commit
  validation, no history rewrite, declaration restoration only through
  re-enrollment, and rejection of verbatim unsupported legacy paths;
- malformed JSON, missing parents, orphan collections, invalid directions,
  stray files, and semantically invalid but textually clean Git merges;
- corrective pull while invalid, push blocking, logical quarantine, and a later
  corrective pull;
- symbolic links to internal and external targets, with proof that none is
  followed;
- verification that legacy paths are not read;
- existing unit/integration workflows, formatting, and the full Rust test suite;
- real `receive-*` invocation with the branch binary installed on the target's
  default PATH, including non-interactive SSH shells (AGENTS.md §9).

## Phase details still requiring approval

These are phase gates, not permission to code with unresolved safety behavior:

1. **Foundations:** lock-file locations, manual stale-lock inspection/cleanup,
   atomic-write durability details, entity-boundary implementation, and
   validation-error reporting.
2. **Device/user format:** exact required and optional JSON fields and
   validation diagnostics.
3. **Connections:** creation/consent flow, key rotation, exact technical field
   serialization, and best-effort remote-request user experience.
4. **Proxy/synchronization:** quarantine user experience, recovery workflow,
   pull-diff `tmp/` reconciliation and identity matching, and interaction
   between validation and ordinary overlay purging.
5. **Lifecycle:** best-effort remote-request protocol, offline/refusal reporting,
   manual-reconciliation runbook without guaranteed request records,
   forward-only restore and re-enrollment procedures, distributed device-rename
   ordering, and SSH-state cleanup.
6. **Every future collection:** its schema, explicit enrollment flow, ownership,
   lifecycle, and tests. Repository rename policy remains a separate question in
   `TODO/user-repositories.md`.

Explicit approval of this reviewed base and of the phase-gate policy is required
before implementation. Each phase must then receive approval of its detailed
specification (AGENTS.md §3).

## References

- `TODO/README.md` — TODO handoff and implementation-PR deletion rule
- `TODO/user-repositories.md` — aligned declaration layout and explicit enrollment
- `docs/contributing.md` — English documentation and compatibility policy
- `docs/storage.md` — current ownership, proxy, and storage rules to update
- `src/config/mod.rs` — current device path helpers and constants
- `src/config/device.rs` — current device JSON schema and persistence
- `src/config/users.rs` — current user files and name handling
- `src/config/connection.rs` — current connection ownership and persistence
- `src/config/proxy.rs` — current `git/`/`tmp/` merge and delete behavior
- `src/config/loading.rs` — current discovery and placeholder loading
- `src/cli/` and `src/interactive/state.rs` — affected command and UI call sites
- AGENTS.md §3–§4 and §9 — specification approval, worktree/PR flow, and
  target-side testing
