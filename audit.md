# Audit Report: Regroup

## Executive Summary

- **Project**: Automatic device discovery on local networks via signed UDP beacons, with decentralized Git synchronization.
- **Language**: Rust (edition 2024)
- **Version**: 0.2.0
- **Audit baseline**: `github/main` at `d409a1b`
- **Refresh date**: 2027-01-01
- **Status**: Build and automated tests pass locally; several hardening items remain.

This refresh synchronizes the original 13 findings with the reviewed baseline. It is a source inspection plus the local checks listed below, not a penetration test, a security certification, or a release-readiness decision.

### Validation performed

- `cargo test --locked`: passed — 161 unit tests, 3 integration tests, and 1 doctest. The lib test target emitted 3 `dead_code` warnings.
- `cargo clippy --locked -- -D warnings`: passed.
- `cargo build --release --locked`: passed.
- Local release artifact: `x86_64-unknown-linux-gnu`, Rust 1.101.0.
- CI workflow configuration was inspected. Hosted workflow results, including the hosted `cargo-audit` result, were not assessed in this refresh.
- Code coverage was not measured.

---

## Strengths

### 1. Architecture & Design

- Clear separation between CLI, configuration, discovery, Git, signing, SSH, and UI code.
- Device identity is based on the **SSH server public key**, not only a hostname or IP address.
- Decentralized synchronization has per-device ownership and per-target outcomes.
- Strong newtypes reduce confusion between values such as `SshPublicKey` and `SigningPublicKeyB64`.

### 2. Security Mechanisms

- Ed25519 beacon signing and verification, including age and clock-skew checks.
- SSH host-key/fingerprint checks run before device addition; mismatches block addition, while unreachable-host and `known_hosts` write-failure paths currently warn and continue (`src/cli/mod.rs`).
- Signing-key pinning and signing-key storage outside the Git repository.
- Device-name and SSH-key validation at the reviewed ingress points.
- Reviewed JSON configuration files and directories have explicit owner-only permission handling on Unix.

### 3. Code Quality and Maintenance

- 161 unit tests and 3 integration scenarios pass locally, plus 1 doctest.
- Integration scenarios cover the signed-beacon → add → Git round-trip, name conflicts, and permissions.
- Error handling changed at the originally reported critical locations; SSH-config read errors are now propagated except for `NotFound`.
- Linux build/test/Clippy, `cargo-audit`, and Termux AArch64 build jobs are configured in CI.
- The local release build and Clippy with `-D warnings` pass.

---

## Findings and Recommendations

**Status meanings**:

- **Resolved**: the original gap is addressed in the reviewed scope; this is not a broader guarantee.
- **Partial**: some recommendations are implemented, but concrete gaps remain.
- **Open**: the original gap remains.

### Critical

#### 1. Security — File Permissions

**Status: Resolved for the reviewed JSON configuration files and directories on Unix.**

**Current state**:

- `save_device_file` now writes through the private-file helper, which applies `0600` on Unix on creation and rewrite (`src/config/device.rs`, `src/config/mod.rs`).
- Reviewed JSON configuration directories, including the Git directory, use explicit `0700` handling on Unix, including when an existing directory is reused (`src/config/loading.rs`, `src/config/mod.rs`).
- Create-and-rewrite permission behavior is covered by the Unix-only `tests/permissions.rs`.

**Remaining recommendation**:

- Keep the Unix permission regression tests. The helpers do not enforce these modes off Unix, and other sensitive paths were not covered by this review.

#### 2. Security — Input Validation

**Status: Resolved for device-name and SSH-key format validation.**

**Current state**:

- Device names have a validated newtype and reject path separators and other unsafe characters (`src/config/name.rs`, `src/config/validation.rs`).
- SSH keys receive base64 and OpenSSH wire-format validation rather than presence-only checks (`src/config/validation.rs`, `src/ssh/public_key.rs`).
- Beacon ingress applies name and key validation (`src/signing.rs`), with negative tests for invalid inputs.

**Remaining recommendation**:

- Preserve validation at every new ingress point. Settings-file validation is tracked separately in finding 7.

#### 3. Security — Secrets in Memory

**Status: Partial.**

**Current state**:

- `ed25519-dalek` has its `zeroize` feature enabled.
- Key generation uses a `Zeroizing` seed, and `SigningKey` has zeroization on drop (`src/signing.rs`).
- Temporary raw private-key buffers in the save/load paths are not consistently wrapped in `Zeroizing`; systematic zeroization is therefore incomplete (`src/signing.rs`).

**Remaining recommendation**:

- Wrap temporary secret buffers in `Zeroizing`, minimize copies, and review every save/load/error path. Verify the implementation rather than relying only on security comments.

---

### Important

#### 4. Code Quality — Error Handling

**Status: Partial.**

**Current state**:

- The originally cited mutex, SSH-config read, and discovery-local call sites were changed. SSH-config read errors are now propagated except for the explicit `NotFound` case.
- The old count of 129 and its critical-location list are obsolete.
- A lexical scan outside test modules still finds 8 direct production `.unwrap()`/`.expect()` calls: 5 `unwrap` and 3 `expect`. Additional fallback-style `.unwrap_or*()` calls remain. Examples include validated-name construction, pending-queue removal, and key-hint lookup.

**Remaining recommendation**:

- Triage the remaining sites by reachability and impact instead of replacing them mechanically. Prefer `Result` propagation where a failure is recoverable; document and test invariant-backed panics where a panic is intentional.
- Review silent fallback paths separately, because they can hide configuration or I/O errors without panicking.

#### 5. Maintenance — Dependencies

**Status: Partial.**

**Current state**:

- A `cargo-audit` job is configured in `.github/workflows/ci.yml`.
- `ed25519-dalek 2.2.0` and `rand_core 0.6.4` remain in `Cargo.toml`; `rand_core` is a **direct**, not indirect, dependency.
- This refresh did not establish a hosted `cargo-audit` result, so workflow presence must not be read as vulnerability clearance.

**Remaining recommendation**:

- Review the hosted audit outcome, keep `Cargo.lock` updated, and track advisories for direct and transitive dependencies.

#### 6. Maintenance — Rust Edition and MSRV

**Status: Partial.**

**Current state**:

- Edition 2024 remains in use. The original blanket instability concern is obsolete: edition 2024 is stable, CI uses stable Rust, and a Termux AArch64 build is configured.
- Neither `Cargo.toml` nor the README declares a minimum supported Rust version (MSRV).

**Remaining recommendation**:

- Document and test the actual MSRV rather than reverting the edition solely for compatibility.

#### 7. Configuration — Default Files

**Status: Open.**

**Current state**:

- `settings.json` is still auto-created with defaults.
- Read and JSON-parse failures return defaults; invalid numeric fields also fall back through `unwrap_or` (`src/config/settings.rs`).
- Range checks exist, but their errors are discarded. No JSON schema or explicit unknown-field policy is present.

**Remaining recommendation**:

- Define strict validation and unknown-field behavior, surface malformed configuration clearly, and distinguish a missing file from a present but invalid file.

---

### Nice to Have

#### 8. Tests — Integration Coverage

**Status: Resolved for the requested scenarios.**

**Current state**:

- Signed beacon → device add → two-repository Git round-trip: `tests/workflow.rs`.
- Name conflicts between distinct device identities: `tests/name_conflicts.rs`.
- Unix permission enforcement on creation and rewrite: `tests/permissions.rs`.
- All 3 scenarios pass locally. This does not establish a code-coverage percentage.

**Remaining recommendation**:

- Measure coverage with a named tool before setting or claiming a coverage target.

#### 9. Documentation

**Status: Partial.**

**Current state**:

- README and developer documentation now cover building, prerequisites, examples, and integration tests.
- `docs/README.md` explicitly says parts of the documentation describe a target refactor and that the docs win where current code differs.
- No `cargo doc` generation or publishing job is configured in CI.

**Remaining recommendation**:

- Synchronize target-versus-current documentation and add at least a `cargo doc` CI check. Publish generated documentation only if it is an explicit project goal.

#### 10. CI/CD

**Status: Resolved for workflow configuration.**

**Current state**:

- `.github/workflows/ci.yml` configures Linux build/test/Clippy, `cargo-audit`, and a Termux AArch64 build.
- Local build, tests, and Clippy pass. Hosted workflow success was not assessed in this refresh.

**Remaining recommendation**:

- Monitor hosted results and require the relevant checks for changes merged into `main`.

#### 11. Performance and Availability — Beacon Listener

**Status: Open.**

**Current state**:

- `listen_beacons_on_socket` still uses a fixed `[0u8; 4096]` buffer (`src/discovery/beacon.rs`).
- The packet source address is discarded, and no per-source-IP rate limiting or explicit oversized-datagram policy is present.

**Remaining recommendation**:

- Define maximum datagram and truncation behavior, retain the source address where needed, and add rate limiting appropriate to the threat model.

#### 12. User Experience — Logging

**Status: Partial.**

**Current state**:

- Logging now has structured categories including `Info`, `Success`, `Warning`, and `Security`, with a detailed policy in `docs/logging.md`.
- Logs use an in-memory UI channel and stdout; the TUI retains at most 1,000 display lines. No persistent `--log-file` option or `tracing`/`log` dependency is present.

**Remaining recommendation**:

- Decide whether persistent logging is required. If added, define retention and redaction rules for sensitive data rather than only adding a file flag.

#### 13. Compatibility — External SSH Tools

**Status: Partial.**

**Current state**:

- Startup checks `ssh-keyscan` and `ssh-keygen` and provides Termux/Ubuntu installation guidance (`src/main.rs`).
- Prerequisites are documented, and local identity detection is file-first with a keyscan fallback.
- Remote verification still requires `ssh-keyscan`, and fingerprints require `ssh-keygen`; no general no-tool fallback exists.

**Remaining recommendation**:

- Keep the explicit checks and documentation. Either document these tools as hard requirements or design a specific alternative if a fallback is required.

### Review Caveat — SSH Verification Fail-Open Paths

This observation came from checking the audit's existing SSH claims; it is not a new numbered finding from a broader audit.

- Invalid keys and fingerprint mismatches block device addition.
- `HostUnreachable` and `WriteError` log warnings but return `true`, so they do not block addition (`src/cli/mod.rs:420-426`).

**Recommendation**: Confirm whether warn-and-continue is intentional. If host verification is meant to be a mandatory trust gate, make these paths fail closed and add regression tests.

---

## Security Checklist

Ratings such as “Good” or “Medium” from the original report are replaced by scoped facts; they were not re-derived by this refresh.

| Category | Current status | Evidence and limits |
|----------|----------------|---------------------|
| **Authentication** | Partial | Ed25519 beacon verification is implemented. SSH fingerprint mismatches block addition, but unreachable-host and `known_hosts` write-failure paths warn and continue. |
| **Confidentiality** | Partial | Reviewed Unix JSON configuration permissions improved; signing-key zeroization is improved but not systematic across temporary buffers. |
| **Integrity** | Mechanisms present; scope limited | Beacon signatures are verified. Automatic Git commits are explicitly unsigned (`commit.gpgsign=false`), so the old “optional signed git commits” statement was removed. |
| **Availability** | Hardening open | Decentralized sync and per-target outcomes exist; beacon rate/size controls remain absent. No fault-tolerance rating is implied. |
| **Input Validation** | Partial | Names and SSH keys are validated; settings fallback behavior and beacon rate/size handling remain open. |
| **Error Handling** | Partial | Original critical locations changed; direct production `.unwrap()`/`.expect()` call sites and silent fallback paths remain. |
| **Permissions** | Resolved for reviewed Unix JSON scope | `0600` files and `0700` directories are covered on Unix creation and rewrite; off-Unix behavior and other sensitive paths were not established. |
| **Updates / Dependencies** | Partial | No automatic updater was found. `cargo-audit` is configured, but its hosted result was not assessed. |

---

## Action Plan

### Highest-Value Next Work

1. Confirm the intended SSH host-verification policy and make warn-and-continue paths fail closed if verification is a mandatory trust gate (review caveat).
2. Complete zeroization of temporary signing-key material and review all secret-buffer paths (finding 3).
3. Triage remaining production `.unwrap()`/`.expect()` and silent fallback sites by impact (finding 4).
4. Define strict settings validation and malformed-file behavior (finding 7).
5. Specify and implement beacon datagram-size and source-rate controls (finding 11).

### Short Term

6. Review hosted `cargo-audit` results and document the actual Rust MSRV (findings 5–6).
7. Synchronize target/current documentation and add a `cargo doc` check (finding 9).
8. Decide whether persistent logging and alternatives to the external SSH tools are requirements or explicit non-goals (findings 12–13).

### Addressed in the Reviewed Scope

- Reviewed Unix JSON configuration-file and directory permissions (finding 1).
- Device-name and SSH-key format validation (finding 2).
- Requested integration-test scenarios (finding 8).
- CI workflow configuration (finding 10).

---

## Metrics

All values below refer to `d409a1b` and the local environment described above.

| Metric | Current value | Notes / target |
|--------|---------------|----------------|
| Physical Rust lines (`src/` + `tests/`) | 19,270 | Includes comments, blank lines, and test code; 18,465 under `src/`, 805 under `tests/`. |
| Tests passing locally | 165 | 161 unit + 3 integration + 1 doctest; keep all passing. |
| Test coverage | Not measured | Establish a tool-based baseline before setting a threshold. |
| Clippy | Passed with `-D warnings` | The separate lib test build emits 3 `dead_code` warnings. |
| Direct dependencies | 9 | Review direct and transitive advisories regularly. |
| Release build time | ~10.7 s | Fresh-worktree release build on the local host; host-dependent, not a universal benchmark. |
| Release binary size | 2,501,016 bytes (~2.4 MiB) | Local `x86_64-unknown-linux-gnu` artifact; varies by target and toolchain. |

---

## Conclusion

The reviewed baseline is substantially stronger than the one described by the original audit: reviewed Unix JSON configuration permissions, device-name and SSH-key format validation, integration tests, and CI configuration are now in place, and the local build/test/Clippy checks pass.

The main remaining technical gaps are incomplete zeroization of temporary signing-key material, residual `.unwrap()`/`.expect()` call sites and silent-fallback paths, strict settings handling, and beacon rate/size controls. The intended trust policy for SSH unreachable-host and `known_hosts` write-failure paths also needs explicit confirmation. Documentation synchronization, MSRV declaration, persistent logging, and external-tool fallbacks require explicit decisions.

This refresh does **not** certify the project as secure or declare version 0.3.0 or 1.0.0 ready for release. Release readiness should be reassessed against explicit criteria, the remaining findings, and current hosted CI results.
