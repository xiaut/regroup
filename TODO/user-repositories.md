# User repository synchronization — draft specification

## Status — draft for review; implementation not authorized

This entry captures a design discussion as preparatory work for a future
session. It is **not** an approval to implement. A future session must re-read
the current code, resolve the open questions below with the developer, and
obtain explicit approval of the resulting specification before changing code
(AGENTS.md §3).

The project default is **no backward compatibility** (docs/contributing.md).
Any exception or migration requires explicit developer approval; none is
proposed here. When implementation is eventually approved and delivered, its
PR must delete this TODO entry in the same branch (TODO/README.md).

## Goal

Extend the existing device and SSH-user configuration so that it can also
manage Git remotes and synchronize the current user's own repositories located
in `~/git/`, instead of only the dedicated configuration repository in
`~/.regroup-config/git/`.

The desired end state is that repositories belonging to one user can be
synchronized across that user's accounts on the known devices. This is a
significant extension of the current synchronization model, not just a new
call to the existing `sync_git()` function.

## Decisions recorded during the discussion

- Discover repositories only in the **immediate subdirectories of `~/git`**;
  recursive discovery is not part of the proposal.
- Represent declarations per **device → user → repository**, so each machine
  and user maintains independent declarations instead of editing one global
  list.
- Keep the existing `users/<user>.json` files unchanged and add a separate
  `repositories/` collection. Migrating to `users/<user>/user.json` was
  considered but not selected.
- Use **additions only during automatic discovery**: do not automatically
  remove a declaration when a directory disappears. Explicit removal and
  rename lifecycle rules are separate open questions.
- Use the repository **directory name as its identity**. The developer
  accepted the resulting homonym risk; no origin URL or dedicated repository
  UUID will be used for matching in this proposal.
- Synchronize a repository only toward the **same user name** on other
  devices. Mapping different account names remains future work.
- Support **all branches**, not only `main`. The exact integration algorithm
  still needs to be specified safely; see the open questions.
- Use an automatic mirror with **`receive.denyCurrentBranch=updateInstead`**
  on repositories explicitly managed or created by regroup.
- Automatically provision missing remote repositories using the
  **source → target SSH direction**, with safeguards around path probing and
  overwriting. The detailed authorization and provisioning flow remains to be
  approved.

## Why the existing high-level sync cannot be reused unchanged

The low-level Git helpers are partly reusable, but the current orchestration
makes assumptions that are unsafe for arbitrary user repositories:

| Current code | Constraint for user repositories |
|---|---|
| `src/git/remote.rs` builds `user@device:~/.regroup-config/git` | Remote URLs must include the user repository's remote-relative path, such as `~/git/blog`. |
| `src/git/sync.rs` hardcodes `main` in pull, push, and `ls-remote` | All-branch support needs explicit refspecs and branch planning. |
| `sync_with_targets()` tries pushes after pull failures | User repositories need preflight and failure policies that prevent unwanted publication. |
| `src/git/repo.rs` applies `REQUIRED_CONFIG` through `git_init()` | Never run this on an existing user repository: it would overwrite personal Git settings. |
| `is_git_repo()` only checks whether `.git` exists | Do not treat it as repository validation: it misses bare repositories and does not validate normal repositories, worktrees, or submodules. |
| `sync_git_remotes()` reconciles remotes by device name and URL substring | It can update or remove a personal remote on name collision; user repositories need a reserved, verifiable ownership scheme. |
| `src/cli/mod.rs::sync_git()` confirms users and purges `tmp/`; its interactive caller reloads device state | These post-actions belong only to the configuration repository and must be separated from generic repository sync. |
| `remove_local_traces()` removes SSH state and only the configuration repository remote | Device removal/rename must also clean managed remotes in enrolled user repositories. |
| `src/interactive/state.rs` maps `Action::Sync` to `sync_git()` | The UI needs an orchestrator for configuration declarations and user repositories, with clear scope and logging. |

Useful reusable pieces include the path-based remote primitives, the logged
command runner, `SyncTarget`/`SyncOutcome`, device identity by SSH host key,
and the existing `SyncScope` concept. They must not be reused unchanged for
safety checks: remote lookup/list currently conflates some errors with
absence, adding a remote can update an existing URL, and the commit helper can
swallow commit failure.

## Proposed declaration layout

Relevant layout; unrelated files are omitted:

```text
~/.regroup-config/git/
└── devices/
    └── <device>/
        ├── device.json
        ├── users/
        │   └── <user>.json
        ├── connections/
        └── repositories/
            └── <user>/
                └── <repository>.json
```

A minimal declaration could be:

```json
{
  "name": "blog"
}
```

The local and remote repository path would be inferred as `~/git/blog`.
The exact schema, any additional metadata, filename encoding, and validation
rules remain open.

Ownership must follow `docs/storage.md`:

- a device writes only inside its own `devices/<device>/` directory;
- a user writes only that user's declaration directory;
- peers read declarations but never edit them;
- one file per repository avoids a shared JSON list and follows the project's
  “lists as directories” rule.

Because declarations are additions only during discovery, they are historical
evidence that a repository was detected, **not** a reliable current inventory.
Their absence does not prove remote absence, and their presence does not prove
that the repository still exists or that synchronization is authorized.

## Discovery and declaration flow

The proposed flow is:

1. Scan only immediate child directories of the current user's `$HOME/git`.
2. Identify actual Git repositories and define how worktrees, submodules,
   bare repositories, symlinks, unreadable directories, and invalid names are
   handled. Do not use `is_git_repo()` as the validator.
3. Add missing declarations under the local device/user directory and commit
   them to the configuration repository.
4. Never remove declarations automatically during discovery in this proposal.
5. Perform declaration writes only during an explicit, non-dry-run operation,
   not as an unexpected side effect of read-only startup or discovery.

Additions-only applies to automatic discovery, not necessarily to explicit
device/user removal or rename. Those operations need their own tombstone,
cleanup, and managed-remote rules so stale history cannot trigger unintended
recreation.

## Authorization and target selection

Detection, declaration, and authorization must be distinct states. A future
specification must define who may read, publish, provision, and change
`updateInstead` for each repository/target; a declaration alone must not
silently grant all of these permissions.

For a local declaration `(device A, user alice, repository blog)`, the
selected user rule limits candidates to **alice** on other devices. Different
user names are not mapped implicitly. Synchronizing bob's repositories or
creating repositories in bob's home must not happen as a side effect of
alice's sync.

A repository-specific scope matrix is still required. Current
`SyncScope::User` behavior must not be reused unchanged: it pins the selected
user only on the selected device while other devices retain their own user
sets. The same-username filter and automatic provisioning target set must be
applied explicitly.

Other open authorization cases include stale declarations after intentional
deletion, already-declared homonyms, and unenrollment. Automatic discovery
must not become automatic authorization to recreate or publish.

## Automatic provisioning — proposed safeguards

The discussion selected automatic, guarded provisioning over manual-only
creation. The following safeguards are proposals requiring approval:

- Use the source → target SSH direction; an incoming-only link cannot perform
  this provisioning and the target must be skipped or handled differently.
- Treat any source-side path probe as preliminary. The target-side command
  must atomically claim a previously nonexistent destination, reject existing
  paths and symlinks, and only then run `git init` in the newly owned
  directory, closing the probe/init race.
- If the path already exists but is undeclared, stop and report it. Do not
  adopt, reinitialize, or overwrite a possible homonym.
- Validate the repository name and ensure the destination remains directly
  beneath the target user's `~/git/`, with safe remote-shell quoting.
- Authorize the requesting device/user on the target and verify the resulting
  repository configuration.
- Execute creation through a new internal `receive-...` command on the target,
  so the target initializes and declares its own repository instead of the
  source writing into the target's configuration ownership domain.
- Define recovery when directory creation, declaration commit, and initial
  push only partially succeed.
- Create a non-bare repository and define its initial HEAD/current branch;
  bare repositories need a separate policy or must be excluded.
- Set `receive.denyCurrentBranch=updateInstead` only on repositories created
  or explicitly enrolled for management by regroup.
- Use non-force pushes and isolate failures per repository and target.

Tests involving the new `receive-...` command must follow AGENTS.md §9:
the branch under test must be installed on the target's default PATH,
including non-interactive SSH shells.

## Git policy rationale

The discussion compared several models:

| Model | Effect | Decision |
|---|---|---|
| `git fetch` only | Downloads objects and updates `FETCH_HEAD` plus refspec-selected refs, without integration or publication. It cannot by itself provide the selected retrieve/integrate/publish mirror or propagate source commits over a source→target-only link. | Useful as a safe intermediate phase, not the selected final mirror. |
| `receive.denyCurrentBranch=ignore` | Silently allows an otherwise valid current-branch push on the receiving non-bare repository without updating index/files; can leave status and working tree inconsistent. | Rejected for automatic mirroring. |
| `receive.denyCurrentBranch=warn` | Like `ignore`, but prints a warning; it still does not update index/files. | Rejected for automatic mirroring. |
| Dedicated incoming branch | Pushes to a non-checked-out branch and preserves the target working tree, but requires manual integration and more branch/refspec design. | Not selected. |
| `receive.denyCurrentBranch=updateInstead` | On the receiving non-bare target, updates the current branch ref, index, and working tree when clean; refuses when local changes would be disturbed. | Selected for managed automatic mirrors. |

Local experiments during the discussion confirmed that `ignore` can move
`main` while leaving old files in place and staged reverse changes in status,
whereas `updateInstead` updates files cleanly and rejects a push when the
target has unstaged changes. The exact meaning of “clean” still needs to cover
staged, unstaged, untracked/ignored files, submodules, and hooks.

`updateInstead` is not a force mechanism and does not itself set
`receive.denyNonFastForwards`. Non-fast-forward behavior comes from the chosen
refspecs and receiver policy; the proposal is to reject it through non-force
updates.

## All-branch synchronization — behavior to finalize

The selected goal is to fetch and publish all branches. The following safe
semantics are proposals, not yet approved details:

- use explicit refspecs rather than the current hardcoded `main`;
- fetch remote heads with tag following disabled into a regroup-owned
  remote-tracking namespace;
- take a per-run snapshot so commits fetched from target A are not
  unintentionally published to target B during the same run;
- check ancestry explicitly and distinguish fast-forwarding an existing ref,
  creating a missing ref, and integrating a checked-out branch in its owning
  worktree;
- update local branches only by fast-forward and only with an approved
  mechanism for checked-out versus non-checked-out branches;
- enumerate source **and target** worktrees; skip affected branches/targets
  unless an owning-worktree integration policy is approved;
- update a checked-out local branch only when its working tree is clean;
- push local heads without force; branches not checked out in any target
  worktree update refs only, while linked-worktree branches may be rejected
  and must not be stranded;
- let `updateInstead` update only the target's checked-out branch and its
  working tree;
- do not propagate branch deletions and do not synchronize tags in the first
  version;
- stop before publication when preflight finds divergence, dirt, unsupported
  worktree state, or missing required remote configuration.

If one-sided branch creation is approved, local-only heads would create remote
branches and remote-only heads would create local branches. This creation
policy, the fast-forward mechanisms, and whether any branch error skips the
whole target all require explicit approval.

Preflight is race-prone. Atomic push/ref updating must therefore be required
and unsupported targets skipped, or partial mirrors and their recovery must be
explicitly approved. Atomic push covers only one remote's ref transaction; it
does not make local worktrees, multiple targets, or provisioning atomic.

For pre-existing repositories, the proposal is **not** to change
`receive.denyCurrentBranch` silently. If the value is absent or different from
the required setting, skip the affected operation with an actionable log
message. Automatically created repositories can receive the setting as part of
their approved provisioning.

## Remote management

Proposed rules requiring confirmation:

- Build URLs as `<user>@<device>:~/git/<repository>` using the SSH alias and
  the remote user's home, never a source-specific absolute home path.
- Use reserved remote names containing at least the device and user, with
  conservative injective validation/encoding; do not reuse the lossy
  `sanitize_user()` filename encoding, which can collapse distinct names.
- Bind managed-remote markers to the stable SSH host key plus user/repository,
  not only to a mutable device alias or URL, and compare exact expected URLs.
- Never update or remove `origin` or another personal remote on a name
  collision.
- Reconcile managed remotes on device rename/removal in every enrolled user
  repository, following the approved declaration lifecycle.
- Keep direct per-`user@device` URLs where needed for independent
  authentication prompts, as the current configuration sync does.

## UI, logging, and dry-run

- Publish and implement a repository-specific global/device/user scope matrix.
- Log the repository, target, branch operation, authorization decision, and
  provisioning decision; one failure must not hide unrelated outcomes.
- Make it visible when `s` can create a remote repository, not merely fetch or
  push an existing one.
- Dry-run must not create declarations, remotes, refs, or repositories, and
  must not run fetch/push/provisioning commands for the new feature.
- Current startup calls `load_config()` before dry-run handling and can already
  create directories, initialize Git, and write settings/user state. The
  implementation must either add a read-only startup path or narrow the
  dry-run guarantee explicitly to the new user-repository operations.
- Configuration-specific confirmation, `tmp/` purging, and device reload must
  remain attached only to the configuration repository sync.

## Suggested implementation shape

A future approved implementation will likely need:

1. a configuration module for repository declarations and validation;
2. a read-only scanner for immediate children of `~/git`;
3. generic remote URL, naming, and ownership helpers;
4. a branch/refspec planner separated from configuration-repository sync;
5. an orchestrator for declarations, authorization, user repositories, scopes,
   snapshots, and logging;
6. a read-only startup path if dry-run is intended to cover all startup state;
7. a target-side `receive-...` provisioning command with atomic destination
   claiming and recovery;
8. managed-remote cleanup on device removal/rename;
9. updates to `docs/storage.md`, `README.md`, and module documentation for the
   approved layout and ownership rules;
10. documentation and tests for each behavior rule.

A low-risk implementation order is declarations first, remote management and
fetch-only second, fast-forward mirroring third, and automatic provisioning
last. This order is a recommendation, not authorization to start.

## Test plan

At minimum, cover:

- immediate-child discovery, non-repositories, nested repositories, symlinks,
  worktrees, submodules, bare repositories, invalid names, and unreadable
  paths;
- declaration ownership, additions-only discovery, explicit removal/rename,
  parsing, validation, injective filename encoding, and deterministic ordering;
- same-user target selection, the repository scope matrix, and prevention of
  cross-user creation;
- preservation of `origin` and personal remotes, name collisions, stable
  host-key markers, stale managed remotes, rename, and removal;
- explicit `ignore`/`warn`/`updateInstead` cases on the receiving target;
- clean/dirty local and remote worktrees, staged/unstaged/untracked/ignored
  files, submodules, hooks, detached HEAD, and source/target linked worktrees;
- missing branches, ahead/behind/diverged branches, ancestry checks, and
  non-fast-forward rejection;
- verification that no push follows a failed required preflight and that a
  run does not republish commits fetched from another target;
- atomic-capability refusal or the explicitly approved partial-mirror recovery;
- empty repositories, initial provisioning, concurrent destination creation,
  existing-but-undeclared paths, declared homonyms, and proof that
  provisioning never overwrites an existing directory;
- intentional deletion versus stale declarations and unenrollment;
- partial failure isolation, idempotence, authentication failures, both SSH
  directions, and dry-run comparisons of working trees, indexes, refs, and
  `.git/config`;
- real `receive-...` invocation with the branch binary installed on the
  target PATH as required by AGENTS.md §9.

## Open questions before implementation

1. What distinct detected/declared/read-authorized/publish-authorized/
   provisioning-authorized/`updateInstead`-authorized states are required,
   and how are they granted and revoked?
2. What exact safety envelope is approved: no force, no branch deletion, no
   tags, fast-forward only, and whole-target skip on any branch error?
3. How are all branches integrated locally and remotely, including one-sided
   branch creation and branches checked out in source or target linked
   worktrees?
4. Is atomic push/ref updating required, or are partial mirrors and their
   recovery explicitly accepted? What is the multi-target snapshot/order?
5. How are bare repositories, submodules, hooks, and every category of clean/
   dirty state handled?
6. How does a user explicitly enroll a pre-existing repository for
   `updateInstead`, and what happens without enrollment?
7. What is the precise provisioning target set, requesting-device/user
   authorization, confirmation UX, atomic claiming, and partial recovery?
8. What exact declaration schema, injective filename encoding, name validation,
   and manual stale-declaration removal are required?
9. How do explicit device/user removal and rename interact with additions-only
   discovery, tombstones, targets, and managed-remote markers?
10. What remote naming and stable host-key managed-marker scheme prevents every
    collision?
11. Does the developer want any exception to the default no-backward-
    compatibility policy, and should dry-run cover existing startup effects?
12. Final explicit approval of the completed specification is still required
    by AGENTS.md §3 before any implementation.

## References

- `TODO/README.md` — TODO handoff and implementation-PR deletion rule
- `docs/storage.md` — write ownership, conflict avoidance, lists as directories
- `docs/contributing.md` — English documentation and compatibility policy
- `src/config/loading.rs` — configuration repository initialization/loading
- `src/config/users.rs` — current user-file naming and lossy sanitization
- `src/git/remote.rs` — remote primitives, URL construction, reconciliation
- `src/git/repo.rs` — repository checks and required Git configuration
- `src/git/sync.rs` — current hardcoded-`main` pull/push implementation
- `src/cli/mod.rs` — current sync orchestration, scopes, and remote cleanup
- `src/interactive/state.rs` — interactive `Action::Sync` entry point/reload
- `src/main.rs` — startup and current dry-run ordering
- AGENTS.md §3–§4 and §9 — specification approval, worktree/PR flow, and
  testing target-side `receive-*` commands
