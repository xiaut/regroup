Private signing keys are loaded into memory without systematic zeroization (audit.md "Critical 3"). `zeroize` is already a dependency and partially used in src/signing.rs; extend it:

- Wrap private key material in `Zeroizing<...>` at every load site (src/signing.rs, src/cli/key_management.rs, src/cli/receive_install_key.rs)
- Implement `Drop` where a buffer outlives the load function so the memory is cleared on scope exit
- Add a test that a dropped key wrapper no longer holds the secret (best-effort, e.g. via a canary type in tests)

AGENTS.md §3–§4.
