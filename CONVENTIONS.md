# Conventions (read before writing code)

These apply to every crate. Agents working in parallel own **only their crate directory**.
Do NOT edit the root `Cargo.toml` (parallel PRs would conflict): declare external deps
directly in your crate's `Cargo.toml` (`cargo add -p <crate> <dep>`); use `{ workspace = true }`
for deps already listed in the root. The lead consolidates later.

## Git workflow
- Work on a branch named `wave2/<crate>` (or as instructed). Commit early and often with
  descriptive messages ending with the two trailer lines given in your task prompt.
- When done: `git push -u origin <branch>` and `gh pr create --base main` with a body that
  summarises the public API, design choices, deviations, and test coverage.
  Do not merge — the lead reviews and merges.

## Rust style
- Edition 2024, stable toolchain. `cargo fmt` formatting. Code must pass
  `cargo clippy -p <crate> --all-targets -- -D warnings` (workspace lints in root Cargo.toml).
- Libraries: one `Error` enum per crate via `thiserror`; no `anyhow` outside the `fenzbd` bin
  and tests. No `unwrap`/`expect` outside tests unless the invariant is proven and commented
  (`#[allow(clippy::expect_used)]` + reason).
- No `unsafe` unless absolutely necessary for performance; then `#[allow(unsafe_code)]` on the
  smallest scope with a `// SAFETY:` comment and a safe fallback tested against it.
- Prefer newtypes over bare primitives at API boundaries (`ArticleId`, `NzoId`, `Bytes` sizes as `u64`).
  Prefer enums over stringly-typed state. `#[non_exhaustive]` on public error enums.
- Keep public API minimal: `pub(crate)` by default; re-export the public surface from `lib.rs`.
- Every public item has a doc comment. Module-level `//!` doc explaining the design.
- Sync vs async: pure algorithms (yenc, par2, nzb, sorting, config) are **sync** and runtime-free.
  IO crates (nntp, core, services, api) use tokio.
- Use `tracing` for logs, never `println!`.
- Paths: `std::path::Path`/`PathBuf`, never `String` for filesystem paths. Handle non-UTF-8 names.
- Avoid needless allocation in hot paths (yEnc decode, par2 GF math, article dispatch):
  take `&[u8]`/`&mut [u8]`, use `bytes::Bytes` for shared buffers.

## Tests
- Unit tests in-module (`#[cfg(test)] mod tests`), integration tests in `tests/`.
- No network access, no reliance on external binaries **except** `unrar` (archive crate),
  which tests may require — fail with a clear message if missing, do not `#[ignore]`.
- Port the relevant sabnzbd test cases (in the reference checkout) where they express behaviour
  we keep. Use `tempfile` for filesystem tests.
- Tests must be deterministic and fast (< a few seconds per crate).

## Reference
- sabnzbd source (read-only, never execute): `/private/tmp/claude-501/s/638612920262/scratchpad/ref/sabnzbd`
- Specs: `docs/spec/*.md`. Design: `PLAN.md`, `docs/design/`. Divergences: cross-cutting ones in
  `docs/DECISIONS.md`, crate-specific ones in `docs/decisions/<crate>.md`. If you deliberately
  deviate from sabnzbd behaviour, add an entry there (what, why).

## Done for a crate
fmt clean, clippy clean with `-D warnings`, tests pass, public API documented, a short
`README` section in the crate's `lib.rs` docs describing usage.
