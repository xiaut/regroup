337 `unwrap()`/`expect()` and 21 `unwrap_or_default()` calls in src/ (audit.md "Important 4"). Fix the critical ones first, replace the rest progressively:

- `tracker.lock().unwrap()` in src/config/loading.rs:37 — deadlock/poisoning risk; use `.expect("mutex poisoned")` or propagate
- `out_acc.lock().unwrap()` / `err_acc.lock().unwrap()` in src/ui/subprocess.rs:65,66,87
- `fs::read_to_string(path).unwrap_or_default()` in src/ssh/config.rs — hides read errors
- `unwrap_or_default()` on system command output in src/discovery/local.rs

Rule: production code uses `?` with context; tests may keep `unwrap()`.

AGENTS.md §3–§4.
