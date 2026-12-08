<div align="center">

# fenzbd

**A fast, memory-safe Usenet downloader. Drop-in compatible with SABnzbd.**

[![CI](https://github.com/menelsystems/fenzbd/actions/workflows/ci.yml/badge.svg)](https://github.com/menelsystems/fenzbd/actions/workflows/ci.yml)
![Rust](https://img.shields.io/badge/rust-2024_edition-orange?logo=rust)
![License](https://img.shields.io/badge/license-GPL--2.0--or--later-blue)

</div>

---

fenzbd is a Rust rewrite of [SABnzbd](https://sabnzbd.org). Point Sonarr, Radarr, Lidarr, Prowlarr, nzb360 or LunaSea at it the same way you would point them at SABnzbd. It reads your existing `sabnzbd.ini` and serves the same `/api`.

Internally it is a ground-up redesign:

| | SABnzbd | fenzbd |
|---|---|---|
| Runtime | CPython + threads + global locks | single static binary, tokio actors |
| Queue state | pickled files | SQLite (WAL, transactional) |
| yEnc / CRC | C extension | native Rust, zero-copy |
| par2 verify & repair | external `par2` / C++ extension | native Rust (GF(2¹⁶) Reed-Solomon, multithreaded) |
| 7z / zip | external `7za` | native Rust |
| RAR | external `unrar` | external `unrar` (typed output parsing) |
| Assembly | in-memory article cache, in-order writes | positional writes straight to disk |

Every deliberate behavioural difference is listed in [`docs/DECISIONS.md`](docs/DECISIONS.md).

## Status

🚧 Under active development. See [`PLAN.md`](PLAN.md) for the roadmap.

## Quick start

```sh
cargo install --path crates/fenzbd
fenzbd --config ~/.sabnzbd/sabnzbd.ini   # reuse an existing SABnzbd config
# or
fenzbd                                    # creates a fresh config in the default location
```

Then open <http://localhost:8080>.

Optional runtime dependency: `unrar`, for RAR archives.

## Workspace layout

| crate | what it does |
|---|---|
| `fenzbd` | the binary: CLI, startup, signals, logging |
| `fenzbd-api` | SABnzbd-compatible `/api`, auth, web UI |
| `fenzbd-engine` | queue actor, article dispatch, ingest, persistence |
| `fenzbd-downloader` | NNTP connection pool, decoding, assembly |
| `fenzbd-postproc` | verify, repair, unpack, deobfuscate, sort, scripts |
| `fenzbd-services` | RSS, scheduler, URL grabber, watched folder, notifications |
| `fenzbd-core` | shared ids, domain types and inter-component contracts |
| `fenzbd-store` | SQLite persistence |
| `fenzbd-config` | lossless `sabnzbd.ini` reader/writer |
| `fenzbd-nntp` | async NNTP client and mock server |
| `fenzbd-yenc` | yEnc/UU codec |
| `fenzbd-nzb` | NZB parser/writer |
| `fenzbd-par2` | PAR2 parse/verify/repair/create |
| `fenzbd-archive` | RAR/7z/zip detection and extraction |
| `fenzbd-sorting` | release-name parsing, sorting, deobfuscation |
| `fenzbd-testkit` | fixture builders and end-to-end harness |

## Development

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

Read [`CONVENTIONS.md`](CONVENTIONS.md) before contributing.

## License

GPL-2.0-or-later, the same license as SABnzbd, whose behaviour this project reimplements.
