# Extensible recursive configuration layout — draft specification

## Status — draft for review; implementation not authorized

This entry captures a design discussion as preparatory work for a future
session. It is **not** an approval to implement. A future session must re-read
the current code, resolve the open questions below with the developer, and
obtain explicit approval of the resulting specification before changing code
(AGENTS.md §3).

The architecture direction was selected during the discussion, but the exact
schemas, ownership matrix, identifier encoding, and lifecycle rules still
require review. The project default remains **no backward compatibility**
(docs/contributing.md): no migration, compatibility shim, or dual read path is
proposed.

This layout supersedes the conflicting layout decisions recorded in
`TODO/user-repositories.md`. Per `TODO/README.md`, this entry does not modify
that other entry; a future user-repositories session must re-read this entry
and reconcile its specification before implementation.

## Goal

Make the on-disk configuration recursively extensible, reduce shared JSON
files that independent program components might need to edit concurrently,
and avoid duplicating information already represented by paths.

The selected convention is:

- an **entity** is represented by a directory named after its identifier;
- the entity's own cohesive metadata lives in `_.json` inside that directory;
- each **collection** is a subdirectory;
- each collection item is itself an entity directory with its own `_.json`, so
  even a leaf can later gain metadata or subcollections without changing the
  convention;
- independently mutable items do not share a JSON file;
- connection endpoints and direction already represented by a path are not
  repeated in connection JSON.

The underscore denotes the entity implied by the parent directory. For
example, `devices/my-computer/_.json` describes `my-computer`; the device name
is already evident from the path.

## Selected target layout

Illustrative layout under `~/.regroup-config/git/`:

```text
devices/
└── my-computer/
    ├── _.json                         # Device metadata
    └── users/
        └── alice/
            ├── _.json                 # Alice's metadata on my-computer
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
synchronization is **not** part of this entry.

The temporary overlay mirrors exactly the same layout under
`~/.regroup-config/tmp/`, for example:

```text
tmp/devices/my-computer/_.json
tmp/devices/my-computer/users/alice/_.json
```

### Changes from the current layout

| Concern | Current path | Selected direction |
|---|---|---|
| Device metadata | `devices/<device>/device.json` | `devices/<device>/_.json` |
| User metadata | `devices/<device>/users/<user>.json` | `devices/<device>/users/<user>/_.json` |
| Connections | `devices/<device>/connections/<id>.json` | `devices/<device>/users/<local-user>/connections/<direction>/<remote-user>@<remote-device>/_.json` |
| Future user collections | Separate files or lists still to be defined | One entity directory per independently mutable item |

A connection remains represented on both involved devices, as selected during
the discussion. On each device it lives beneath the **local user's** directory:
the source user's directory on the source device and the target user's
directory on the target device.

For an outgoing copy, `<direction>` is `to` and the remote directory is
`<to-user>@<to-device>`. For an incoming copy, `<direction>` is `from` and the
remote directory is `<from-user>@<from-device>`. The ancestor device/user
directories identify the local endpoint, `to/` or `from/` identifies the
direction, and the remote directory identifies the other endpoint.

**None of these endpoints or the direction is repeated in the connection
JSON.** The path is their single source of truth. The exact technical schema
and rename/removal cascade remain open.

## Why this direction

### Recursive and extensible

Every entity follows the same rule. A leaf such as `repositories/blog/_.json`
can later gain a `settings/` or `history/` subcollection without moving its
metadata or introducing a second representation.

### No duplicated connection endpoints

The connection path is authoritative for its local endpoint, remote endpoint,
and direction. Keeping a second representation in JSON would serve no purpose
and could contradict the path. Removing it leaves only technical information
that cannot be deduced from the path.

This makes path parsing, identifier encoding, and rename cascades critical.
The technical schema must also distinguish common data from endpoint-local
data: for example, a source-side private-key path must not be copied blindly
into the target device's copy merely because the relation has two copies.

### No sibling file/directory collision

The earlier idea of combining `devices/foo.json` with `devices/foo/` cannot
support every currently valid device name: a device named `foo.json` would
need `devices/foo.json/` while the device named `foo` already needs the file
`devices/foo.json`.

The selected layout allows both without reserving a `.json` suffix:

```text
devices/foo/_.json
devices/foo.json/_.json
```

The earlier proposal to forbid device names ending in `.json` is therefore
withdrawn.

### Smaller independent write units

Different program components may edit different aspects of one user at the
same time. Aggregating all user collections in `users/alice.json` would force
read-modify-write cycles on a shared file and reintroduce avoidable conflicts.
One entity per directory and one `_.json` per independently mutable item
reduces that sharing.

This is a conflict-reduction rule, **not** a proof that all conflicts are
impossible. Multi-file operations can still be non-atomic, Git can still
serialize writers, and two components editing the same `_.json` can still
conflict. Metadata placed in `_.json` must therefore form one cohesive write
unit; an independently editable aspect must get its own file or collection.

## Alternatives considered and not selected

- **Sibling file and directory** (`devices/my-computer.json` plus
  `devices/my-computer/`): rejected because of the file/directory name
  collision described above.
- **Aggregate everything beneath a user in `users/alice.json`**: rejected
  because independent components could concurrently rewrite different parts
  of the same file.
- **Duplicate connection endpoints in JSON** (four user/device fields or two
  `from`/`to` fields): rejected because the selected path already provides
  both endpoints and the direction.
- **Hybrid leaves** (`users/alice/_.json` but
  `repositories/blog.json`): simpler-looking, but not selected because a leaf
  that later gains subcollections would need a different structural
  convention.
- **Forbid names ending in `.json`**: unnecessary with the selected recursive
  layout.

## Proposed ownership and concurrency rules

These rules are a starting point for review, not a finalized safety proof:

- `devices/<device>/_.json` is device-owned metadata.
- `devices/<device>/users/<user>/_.json` is writable only by that user on that
  device.
- A connection entity is writable only by its local member on the device where
  the copy resides; peers read it through Git but never edit it.
- Future user-owned collections follow the same per-user ownership rule.
- A device may read other devices' trees but may not write outside its own
  device directory.
- Adding a feature must include an explicit write-ownership and concurrency
  analysis. If two components can edit an aspect independently, that aspect
  must not be added as another field in a shared `_.json`.

The implementation must also specify whether filesystem operations and Git
commits are serialized, and how partial multi-file updates are recovered.

## Configuration proxy requirements

The existing `git/` + `tmp/` proxy semantics should be preserved:

- reads use `git/ ∪ (tmp/ − git/)`, with `git/` winning per file;
- stale overlapping `tmp/` files are purged lazily on read and eagerly after
  sync;
- non-overlapping temporary descendants remain visible when only an ancestor's
  `_.json` becomes authoritative;
- deletes apply to both layers so temporary state cannot resurrect removed
  data;
- device discovery looks for entity directories with an effective `_.json`,
  rather than assuming the old `device.json` filename;
- temporary device and user placeholders use the new `_.json` paths;
- rename and removal operate on complete entity directories in both layers,
  with the required Git commit and updates to any remaining references;
  path-derived connection endpoints move with their directories instead of
  being rewritten as duplicate JSON fields.

## Validation and identifier rules to define

The uniform layout removes the specific sibling-file collision, but it does
not automatically make identifier encoding safe. The final specification must
define:

- validation of path-derived device, user, connection, and future collection
  identifiers;
- an injective filename/directory encoding, or strict rejection of ambiguous
  names (the current lossy replacement of `@`, `/`, and spaces with `_` can
  collapse distinct users into one path);
- an unambiguous parser and encoder for `connections/to/<user>@<host>` and
  `connections/from/<user>@<host>`, including literal `@` characters in user
  or host names and validation of the direction component;
- reserved names, including any child that could collide with `_.json`;
- behavior on case-insensitive filesystems;
- handling of missing or invalid parent `_.json` files, orphan collections,
  stray files, unreadable directories, and malformed JSON;
- whether path identity replaces redundant `name` fields in JSON, or whether
  those fields remain and must match the path.

## Lifecycle rules to define

- Device rename: path-derived endpoints change when directories move; define
  the complete cascade for connection paths and any remaining references.
  Connection JSON no longer provides a second copy of the endpoints to rewrite.
- User rename/removal: define ownership checks, descendant cleanup, temporary
  overlay handling, and effects on connections.
- Connection rename/removal: define how the two device-local directory paths
  stay consistent and how failures are reported.
- Device removal: define recursive deletion in `git/` and `tmp/`, related SSH
  state, and cleanup of references held by other devices.
- Partial failure: define recovery when filesystem moves, JSON rewrites, and
  Git commits do not all succeed.

## Suggested implementation order

Only after a future explicit specification approval:

1. Finalize identifier, schema, ownership, and lifecycle rules.
2. Introduce centralized entity-path helpers and the device `_.json` layout.
3. Convert user metadata to `users/<user>/_.json` and update proxy discovery,
   placeholders, purge, and deletion tests.
4. Move connections beneath the local user, encode direction and the remote
   endpoint exclusively in `to/`/`from/` paths, remove duplicated endpoint
   fields from connection JSON, and update all CLI, receive-side, interactive,
   rename, and removal call sites.
5. Update README, help text, architecture/storage/module documentation, and
   integration tests.
6. Delete this TODO entry in the implementation PR, as required by
   `TODO/README.md`.

## Test plan

At minimum, cover:

- path construction and parsing for every entity level, including `to/` and
  `from/` direction and the path-derived remote endpoint;
- coexistence of `foo` and `foo.json`, plus invalid, reserved, ambiguous, and
  case-variant identifiers;
- proof that distinct user names cannot collapse onto one entity path and that
  `<user>@<host>` references have an unambiguous encoding;
- device/user metadata round trips and connection technical-metadata round
  trips with both endpoints and direction derived solely from the path;
- malformed-input warnings for invalid directions, missing remote endpoints,
  mismatched parent entities, and malformed JSON;
- `git/`/`tmp/` union, Git precedence, lazy and eager purge, and non-overlapping
  descendant retention;
- temporary device and user placeholders at their new paths;
- recursive rename/removal in both layers, connection path updates, and updates
  to any remaining references;
- outgoing source and incoming target copies of a connection, plus enforcement
  of local-member write ownership;
- independent writes to separate entity files and the documented policy for
  same-file or multi-file failures;
- verification that legacy device, user, and connection paths are not read as
  compatibility paths;
- existing unit and integration workflows, formatting, and the full Rust test
  suite;
- real `receive-*` invocation with the branch binary installed on the target's
  default PATH, including non-interactive SSH shells (AGENTS.md §9).

## Open questions before implementation

1. What exact metadata belongs in each device, user, and future entity
   `_.json`, and is path-derived identity intended to remove the existing
   `name` fields?
2. What injective identifier encoding and validation rules apply at every
   level, including `<user>@<host>` connection paths, case-insensitive
   filesystems, and reserved names?
3. What is the final write-ownership matrix for device metadata, user metadata,
   connections, and future collections?
4. Which operations may run concurrently, and how are filesystem and Git
   writers serialized?
5. Which technical connection data is common to both copies and which is
   endpoint-local? In particular, where does the source-side private-key path
   live so that it is not duplicated onto the target device?
6. What are the complete device/user/connection rename and removal cascades
   now that connection endpoints are path-derived?
7. How are orphan entities, invalid parents, semantically invalid clean merges,
   partial multi-file updates, and recovery detected and reported?
8. How should the future user-repositories specification be reconciled with
   this selected layout without editing another TODO entry contrary to
   `TODO/README.md`?
9. Final explicit approval of the completed specification is still required by
   AGENTS.md §3 before any implementation.

## References

- `TODO/README.md` — TODO handoff and implementation-PR deletion rule
- `TODO/user-repositories.md` — earlier, now conflicting layout decisions
- `docs/contributing.md` — English documentation and compatibility policy
- `docs/storage.md` — current ownership, proxy, and lists-as-directories rules
- `src/config/mod.rs` — current device path helpers and constants
- `src/config/device.rs` — current device JSON schema and persistence
- `src/config/users.rs` — current user files and lossy name sanitization
- `src/config/connection.rs` — current connection ownership and persistence
- `src/config/proxy.rs` — current `git/`/`tmp/` merge and delete behavior
- `src/config/loading.rs` — current discovery and placeholder loading
- `src/cli/` and `src/interactive/state.rs` — connection, rename, and removal
  call sites affected by a layout change
- AGENTS.md §3–§4 and §9 — specification approval, worktree/PR flow, and
  target-side testing
