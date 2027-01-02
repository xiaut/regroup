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

The declaration layout, identifiers, and commit-authoritative synchronization
below follow `TODO/config-entity-layout.md`. Any local commit producing a valid
tree is accepted, and synchronization applies it without rechecking file
responsibility or origin. Program write-responsibility rules apply only to the
program's own file modifications, not manual Git edits or synchronization
acceptance. No `tmp/`, `pending/`, `operations/`, or `suppressions/` state is
proposed. Out-of-Git provisioning retains target-side authorization.
Repository-synchronization policies remain independent drafts.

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

- Scan only the **immediate subdirectories of `~/git`** in read-only mode;
  recursive discovery is not part of the proposal.
- Represent declarations per **device → user → repository**, so each machine
  and user maintains independent declarations instead of editing one global
  list.
- Store declarations at
  `devices/<device>/users/<user>/repositories/<repository>/_.json`, following
  the recursive entity layout in `TODO/config-entity-layout.md`. The repository
  name comes from the path and is not duplicated in a `name` field.
- Use read-only scans to propose repositories. The program requires explicit,
  confirmed, non-dry-run enrollment or re-enrollment for its own edits, but this
  write-responsibility rule is not a Git invariant: manual valid declaration
  commits are accepted and synchronization does not recheck responsibility.
- Make the newest integrated commit authoritative for declaration additions and
  deletions. Deletion removes only the declaration, not the underlying
  repository, and creates no marker; a later valid commit may recreate it.
  Program re-enrollment rules govern only the program's own edits; manual valid
  commits are accepted. Repository rename policy remains open.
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
  **source → target SSH direction** only after the target owner has explicitly
  enrolled and committed the target declaration. `receive-...` initializes only
  `~/git/<repository>` and never writes a declaration. This target-first rule is
  an out-of-Git operational safeguard, not a configuration ownership invariant.
  Safeguards around probing, overwriting, authorization, and recovery remain to
  be approved.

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
        ├── _.json
        └── users/
            └── <user>/
                ├── _.json
                ├── connections/
                └── repositories/
                    └── <repository>/
                        └── _.json
```

The device, user, and repository names come from the path; no `name` field is
stored in the declaration. The local and remote repository path is inferred as
`~/git/<repository>`. Any additional declaration metadata remains open.
Identifiers must follow the strict syntax in `TODO/config-entity-layout.md`,
not the current lossy filename sanitization.

Any local user may author a valid declaration commit touching any tree, and
manual synchronization propagates it without remote configuration re-approval
or a responsibility recheck. The program's rule that a user enrolls their own
declarations guides only the program's own edits. Out-of-Git actions still
require separate target-side authorization.

Declarations in the newest integrated commit describe the desired managed
state, **not** proof of enrollment, a reliable current inventory, or
authorization to synchronize. Their absence does not prove remote absence,
and their presence does not prove that the repository still exists. A later
valid commit may delete or recreate them.

## Discovery and enrollment flow

The UI workflow is:

1. Scan only immediate child directories of the current user's `$HOME/git` in
   read-only mode.
2. Identify actual Git repositories and define how worktrees, submodules,
   bare repositories, symlinks, unreadable directories, and invalid names are
   handled. Do not use `is_git_repo()` as the validator.
3. Present candidates and relevant Git history without writing declarations.
   Scans, read-only startup, and dry-run never create or remove declarations.
4. Ask for explicit UI confirmation before enrollment or re-enrollment. This is
   a program write-responsibility rule for its own edits, not a Git acceptance
   condition; synchronization does not recheck it.
5. Write the selected declaration at
   `devices/<device>/users/<user>/repositories/<repository>/_.json` and commit
   it. A manually created valid declaration commit is also accepted.
6. Run manual synchronization for the chosen scope. Targeted synchronization
   reloads only after successful fetch, integration, validation, and push;
   failures return an error and keep the previous HEAD, while divergent or
   invalid targets are not integrated or pushed. Mass synchronization loads
   every validated successful integration with warnings, without remote
   configuration re-approval, a responsibility recheck, or a global-convergence
   claim.

For both scopes, each candidate cumulative tree is validated before HEAD
advances. A failed, divergent, or invalid candidate leaves HEAD at the last
valid cumulative commit and is not pushed. Mass synchronization continues other
candidates from that commit with warnings; only the last valid cumulative HEAD
is loaded and pushed.

The newest integrated commit is authoritative for declaration deletion as well
as addition. Deletion commits remove only the declaration, never the underlying
`~/git/<repository>` data, and create no marker. A later valid commit may
recreate the declaration; the UI offers explicit re-enrollment as a convention.

Recovery is forward-only through a revert or restored-content commit, followed
by validation of the newest integrated tree. Program re-enrollment rules guide
only the program's own edits; manually created valid commits are accepted and
synchronization does not recheck responsibility. Unsupported legacy paths are
not restored verbatim. Device rename follows the program workflow of committing
path migration; user names are immutable in that workflow. Repository rename,
out-of-Git managed-remote cleanup, and enrollment UX remain open.

## Authorization and target selection

Detection, declaration, program enrollment, and out-of-Git authorization are
distinct. A declaration in the newest commit describes desired configuration,
not proof of program enrollment or permission. A future specification must define
who may read, publish, provision, and change `updateInstead` for each
repository/target; a manually created valid configuration commit grants none
of these permissions.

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

Other open authorization cases include already-declared homonyms, UI
re-enrollment after deletion, and unenrollment. Read-only discovery and manual
configuration commits must not become out-of-Git authorization to enroll,
recreate, publish, or provision.

## Automatic provisioning — proposed safeguards

These are out-of-Git operational safeguards enforced by the target-side command,
not configuration ownership invariants. A valid configuration commit alone never
authorizes repository creation.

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
- The target owner must explicitly enroll and commit the target declaration
  before the source requests provisioning. After the target owner confirms
  creation, `receive-...` initializes only `~/git/<repository>` and never writes
  a declaration. Source enrollment alone is never sufficient. Re-enrollment
  after deletion is likewise explicit; scans never authorize recreation.
- Validate the repository name and ensure the destination remains directly
  beneath the target user's `~/git/`, with safe remote-shell quoting.
- Authorize the requesting device/user on the target and verify the resulting
  repository configuration.
- Execute creation through a new internal `receive-...` command on the target
  only after its declaration is already committed. The command initializes
  `~/git/<repository>` but never writes configuration declarations; the source
  never writes into the target's configuration ownership domain.
- If initialization fails after target enrollment, report the declaration that
  points to a missing repository and require manual reconciliation; do not
  automatically delete either the declaration or repository data.
- Define recovery when directory creation and initial push only partially
  succeed after the target declaration was already committed.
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
- Use reserved remote names containing at least the device and user. Declaration
  identifiers follow the strict syntax in `TODO/config-entity-layout.md`; do
  not reuse the lossy `sanitize_user()` encoding, which can collapse names.
- Bind managed-remote markers to the stable SSH host key plus user/repository,
  not only to a mutable device alias or URL, and compare exact expected URLs.
- Never update or remove `origin` or another personal remote on a name
  collision.
- Reconcile managed remotes on device rename/removal in every enrolled user
  repository. Declaration changes are commits propagated by manual
  synchronization without remote configuration re-approval. Out-of-Git remote
  cleanup requires the target owner's confirmation when reachable; offline or
  refused cleanup uses a forward-only manual runbook over actual trees and Git
  history. No suppression markers are created.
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
- Configuration reload follows each successful targeted synchronization. Mass
  synchronization reloads successful integrated results with warnings and never
  claims global convergence; no `tmp/` purging exists. Out-of-Git actions and
  their confirmations are logged separately.

## Suggested implementation shape

A future approved implementation will likely need:

1. a configuration module for repository declarations, program
   write-responsibility rules, forward-only Git recovery, and validation with
   synchronization applying Git without a responsibility recheck;
2. a read-only scanner for immediate children of `~/git`;
3. generic remote URL, naming, and out-of-Git authorization helpers;
4. a branch/refspec planner separated from configuration-repository sync;
5. an orchestrator for declarations, authorization, user repositories, scopes,
   snapshots, and logging;
6. a read-only startup path if dry-run is intended to cover all startup state;
7. a target-side `receive-...` provisioning command with atomic destination
   claiming and recovery, invoked only after the target declaration is
   committed and never writing declarations;
8. out-of-Git managed-remote cleanup on device removal/rename, with target
   confirmation, commit-propagated declaration migration, and manual
   reconciliation;
9. updates to `docs/storage.md`, `README.md`, and module documentation for the
   approved layout, synchronization, and program write-responsibility rules;
10. documentation and tests for each behavior rule.

A low-risk implementation order is foundations and manual configuration
synchronization first, declarations second, remote management and fetch-only
third, fast-forward mirroring fourth, and automatic provisioning last. This
order is a recommendation, not authorization to start.

## Test plan

At minimum, cover:

- immediate-child discovery, non-repositories, nested repositories, symlinks,
  worktrees, submodules, bare repositories, invalid names, and unreadable
  paths;
- read-only scans, strict identifier validation, path-derived names,
  deterministic ordering, and acceptance of a valid declaration commit from any
  local user;
- proof that scans, read-only startup, and dry-run never write declarations,
  while program enrollment rules guide its own edits and manual valid commits
  are accepted without a synchronization responsibility recheck;
- newest-integrated-commit authority for declaration addition, deletion, and
  later recreation, with no `tmp/`, pending state, or markers and no deletion of
  the underlying repository;
- valid single-`user@device` synchronization with targeted errors preserving the
  previous HEAD; candidate validation before every HEAD advance; mass
  fetch/push failures loading validated results with warnings; divergence and
  invalid candidates isolated without advancing HEAD while other targets load;
  non-force push and reload only of the last valid cumulative HEAD, without
  remote configuration re-approval, a responsibility recheck, or a global
  convergence claim;
- forward-only revert or restored-content commits with newest-commit validation,
  program re-enrollment rules for its own edits only, acceptance of manual valid
  commits without a synchronization responsibility recheck, and no verbatim
  unsupported legacy restoration;
- out-of-Git actions with target confirmation, plus offline/refused post-restart
  runbooks over actual trees and Git history without guaranteed request records
  or automatic rollback;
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
- empty repositories, target-first enrollment ordering, proof that
  `receive-...` refuses provisioning without a committed target declaration and
  never writes declarations, initialization-failure reconciliation, concurrent
  destination creation, existing-but-undeclared paths, declared homonyms, and
  proof that provisioning never overwrites an existing directory;
- newest-commit deletion versus stale declarations, later valid recreation, and
  program re-enrollment rules through forward-only recovery;
- partial failure isolation, idempotence, authentication failures, both SSH
  directions, and dry-run comparisons of working trees, indexes, refs, and
  `.git/config`;
- real `receive-...` invocation with the branch binary installed on the
  target PATH as required by AGENTS.md §9.

## Open questions before implementation

1. What distinct detected/declared/UI-enrolled/read-authorized/publish-authorized/
   provisioning-authorized/`updateInstead`-authorized states are required for
   out-of-Git actions, and how are they granted and revoked? Configuration
   commits themselves carry no ownership proof.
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
   authorization, confirmation UX, atomic claiming, and partial recovery? How
   are target-first enrollment, declaration-free `receive-...` behavior, and
   initialization-failure reconciliation enforced?
8. What additional declaration schema, manual stale-declaration removal policy,
   program write-responsibility and enrollment rules, manual-commit acceptance
   tests, and forward-only restoration and manual-reconciliation runbooks are
   required? Identifier syntax follows `TODO/config-entity-layout.md`.
9. How do commit-authoritative device cascades/rename and manual synchronization
   interact with read-only scans, program write-responsibility rules, manual
   valid commits, out-of-Git confirmations and refusals, targets, managed-remote
   markers, manual reconciliation, and repository rename?
10. What remote naming and stable host-key managed-marker scheme prevents every
    collision?
11. Should dry-run cover existing startup effects? No exception to the default
    no-backward-compatibility policy is proposed.
12. Final explicit approval of the completed specification is still required
    by AGENTS.md §3 before any implementation.

## References

- `TODO/README.md` — TODO handoff and implementation-PR deletion rule
- `TODO/config-entity-layout.md` — commit-authoritative state, entity layout,
  identifiers, manual synchronization, and program write-responsibility rules
- `docs/storage.md` — current storage rules to replace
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
