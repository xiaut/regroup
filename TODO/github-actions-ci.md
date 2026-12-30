No `.github/workflows/` exists (audit.md "Important 5" + "Nice 10"). Add a GitHub Actions workflow that runs on push/PR to main:

- build + `cargo test` on Linux
- `cargo clippy -- -D warnings` (currently 2 warnings: consecutive string replaces)
- `cargo audit` (security advisories for ed25519-dalek, rand_core, ...)
- Termux cross-compile/build check (the project targets Termux per README)

AGENTS.md §3–§4.
