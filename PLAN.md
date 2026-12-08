# fenzbd — plan

A Rust drop-in replacement for sabnzbd. The **external contract** (`/api` responses in
JSON/XML/text, `sabnzbd.ini` read/write, script env vars, CLI flags people put in service
files) is exact. **Internals are redesigned** — see `docs/DECISIONS.md`.

Specs extracted from sabnzbd live in `docs/spec/*.md` (api, config, engine, postproc,
ancillary). They describe sabnzbd's behaviour; where we diverge, DECISIONS.md wins.

## Architecture

```
                   ┌───────────── fenzbd (bin: CLI, startup, signals) ─────────────┐
                   │                                                                │
  HTTP ──► fenzbd-api (axum: /api compat, auth, minimal UI) ──► Engine handle (cmds)  │
                   │                                                │               │
  fenzbd-services: rss · scheduler · urlgrabber · dirscanner · notify ──► Engine     │
                   │                                                                │
  fenzbd-core: Engine actor ── Queue ── Downloader (per-server conn tasks) ── Assembler
               └── PostProcessor (verify/repair/unpack/sort/script) ── History       │
                   │                                                                │
  leaf crates: yenc · nntp · nzb · par2 · archive · config · sorting · store         │
  fenzbd-testkit: fixture builders + mock NNTP harness (dev-dependency only)        │
```

### Concurrency model (diverges from sabnzbd's threads + global locks)
- One **Engine** task owns queue state; everything else talks to it via a typed
  `EngineHandle` (mpsc commands + oneshot replies, `watch` channel for status snapshots).
- **Downloader**: one tokio task per NNTP connection. Connections pull `ArticleRequest`s
  from a per-server work dispatcher; results flow back as `ArticleOutcome`.
- **Decoding** (yEnc + CRC) happens on the connection task (cheap, SIMD-friendly) or
  `spawn_blocking` for big bodies; **assembly** writes decoded parts at offsets with
  positional writes (`pwrite`) — no reassembly cache needed except bounded write-behind.
- **Post-processing**: one job at a time on a dedicated task (configurable concurrency later),
  CPU-heavy par2 on `spawn_blocking`/rayon.
- **Persistence**: SQLite (`fenzbd-store`) for queue, job/file/article state, history,
  RSS dedupe, bpsmeter stats. Writes batched in transactions. No pickles.
- **Config**: one typed `Config` struct loaded from `sabnzbd.ini`, shared as
  `Arc<ArcSwap<Config>>`; writes go through a single `ConfigStore` that round-trips unknown keys.

## Crates and ownership

| crate | responsibility | key deps |
|---|---|---|
| fenzbd-yenc | yEnc decode (incl. NNTP dot-unstuffing), encode (for fixtures), CRC32 | crc32fast |
| fenzbd-nntp | async NNTP client (TLS, auth, BODY/STAT, pipelining), **mock server** (feature `mock`) | tokio, tokio-rustls |
| fenzbd-nzb | NZB parse (plain/gz/bz2/zip) + write; meta; filename/password helpers | quick-xml, flate2, bzip2, zip |
| fenzbd-par2 | par2 packet parse, quick-check, verify, rename detection, **repair** (GF(2^16) RS), **create** (fixtures) | md-5, crc32fast, rayon |
| fenzbd-archive | detect sets; extract zip/7z natively; rar via `unrar` subprocess with typed outcome parsing; minimal RAR writer (stored) for fixtures | zip, sevenz-rust2 |
| fenzbd-config | sabnzbd.ini (configobj dialect) lossless parse/write + typed `Config` | — |
| fenzbd-sorting | release name parsing (TV/movie/date), sort-string expansion, deobfuscation heuristics | regex |
| fenzbd-store | SQLite schema + repositories: queue, history, rss, stats | rusqlite (bundled) |
| fenzbd-core | Engine, queue, downloader, assembler, bpsmeter, postproc pipeline, scripts | all leaves |
| fenzbd-services | RSS, scheduler, URL grabber, watched folder, notifications (email/apprise/webhook/script) | reqwest, lettre |
| fenzbd-api | axum router: `/api` (json/xml/text), auth, sessions, static UI | axum |
| fenzbd-testkit | build test releases (files→rar/7z/zip→par2→yEnc articles→NZB), spin up mock servers, run engine | all |
| fenzbd | CLI (clap), daemon/pid, logging, wiring | clap, tracing-subscriber |

## Waves

1. **Specs** (5 parallel agents) → `docs/spec/*.md`.
2. **Leaf crates** (parallel, disjoint crates): yenc, nntp(+mock), nzb, par2, archive, config, sorting, store.
3. **Core + services** (core split into downloader / queue+engine / postproc sub-tasks with
   interfaces fixed first by the lead), services.
4. **API + UI + bin**, contract tests from `docs/spec/api.md`.
5. **testkit + E2E**, hardening, clippy/fmt clean, DECISIONS.md completion.

Each wave ends with lead review: `cargo clippy --all-targets -- -D warnings`, `cargo test`,
spot-read of public APIs for idiom + fit.

## Definition of done
See the session goal (mirrors `README` checklist): build/clippy/fmt/test green; every API
mode implemented with JSON+XML contract tests; lossless ini round-trip test covering every
option; E2E via mock NNTP (missing articles → par2 repair → rar/7z/zip → sort → script →
history) plus Sonarr-style flow; RSS/scheduler/watch/urlgrab/notify/auth tested; minimal UI;
DECISIONS.md complete.
