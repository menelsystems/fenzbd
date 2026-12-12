<div align="center">

# fenzbd

**A fast, memory-safe Usenet downloader. Drop-in compatible with SABnzbd.**

[![CI](https://github.com/menelsystems/fenzbd/actions/workflows/ci.yml/badge.svg)](https://github.com/menelsystems/fenzbd/actions/workflows/ci.yml)
![Rust](https://img.shields.io/badge/rust-2024_edition-orange?logo=rust)
![License](https://img.shields.io/badge/license-MIT_OR_Apache--2.0-blue)

</div>

---

fenzbd is a Rust reimplementation of [SABnzbd](https://sabnzbd.org). Point Sonarr, Radarr, Lidarr, Prowlarr, nzb360 or LunaSea at it the same way you would point them at SABnzbd. It reads your existing `sabnzbd.ini` and serves the same `/api`.

Internally it is a ground-up redesign:

| | SABnzbd | fenzbd |
|---|---|---|
| Runtime | CPython + threads + global locks | single static binary, tokio actors |
| Queue state | pickled files | SQLite (WAL, transactional) |
| yEnc / CRC | C extension | native Rust, zero-copy |
| par2 verify & repair | external `par2` / C++ extension | native Rust (GF(2¹⁶) Reed-Solomon, multithreaded) |
| 7z / zip | external `7za` | native Rust |
| RAR | external `unrar` | external `unrar` (typed output parsing); the only external tool |
| Assembly | in-memory article cache, in-order writes | positional writes straight to disk |

Every deliberate behavioural difference is listed in [`docs/DECISIONS.md`](docs/DECISIONS.md).

## Status

Feature-complete drop-in. Every `/api` mode, the `sabnzbd.ini` read/write path, RSS, the scheduler, the URL grabber, the watched folder, notifications, the login/session layer and the embedded web UI are implemented.

What the test suite verifies:

- **API contract**: JSON and XML output for every mode, auth, CSRF and request-size hardening, golden responses.
- **Config**: byte-identical `sabnzbd.ini` load/save round-trip, covering every option.
- **End-to-end pipeline** (mock NNTP servers, in-process app): two servers with missing articles (failover), par2 repair, unpack of RAR, 7z and zip, TV sorting, user script, history. Also a Sonarr-style add/poll/fetch flow, restart mid-download, failed-download handling, HTTPS with a generated certificate, and daemon mode with a pid file.

Known gaps are listed in [`docs/DECISIONS.md`](docs/DECISIONS.md): for example no direct unpack, no per-connection `fullstatus` details, split zip (`.z01`) is not extracted, and `bind_ip` is ignored.

## Install

Runs on Linux, macOS and Windows.

### Prebuilt binaries

Each [GitHub Release](https://github.com/menelsystems/fenzbd/releases) has archives for:

| platform | archive |
|---|---|
| Linux x86_64 / aarch64 (static, musl) | `fenzbd-<tag>-linux-{x86_64,aarch64}-musl.tar.gz` |
| macOS Apple silicon / Intel (11+) | `fenzbd-<tag>-macos-{aarch64,x86_64}.tar.gz` |
| Windows x86_64 | `fenzbd-<tag>-windows-x86_64.zip` |

Each contains `fenzbd`, `unrar` (built from RARLAB's freeware source) and the licences. Keep `unrar` next to `fenzbd`; it is found there automatically. `SHA256SUMS` and build attestations come with every release (`gh attestation verify <archive> --repo menelsystems/fenzbd`).

The binaries are not code-signed. On macOS, a browser download is quarantined; clear it with `xattr -d com.apple.quarantine fenzbd unrar`. On Windows, SmartScreen may ask for confirmation on first run.

### From source

Requires a recent stable Rust toolchain (see `rust-toolchain.toml`).

```sh
cargo install --path crates/fenzbd      # installs `fenzbd`
# or: cargo build --release -p fenzbd   # binary in target/release/fenzbd
```

Runtime requirement: `unrar` for RAR archives, found through `FENZBD_UNRAR`, next to the `fenzbd` executable, or on `PATH`. Everything else (par2, 7z, zip) is built in.

## Run

```sh
fenzbd                          # default config location, same as SABnzbd's
fenzbd -f /path/to/sabnzbd.ini  # use an existing config (a folder also works)
fenzbd -s 0.0.0.0:8080 -p       # listen address override, start paused
```

Then open <http://localhost:8080>. Common flags (full list: `fenzbd --help`):

| flag | meaning |
|---|---|
| `-f, --config-file <INI>` | `sabnzbd.ini` file or folder |
| `-s, --server <HOST:PORT>` | listen address; overrides the ini |
| `-d, --daemon` | fork into the background (Unix) |
| `--pid <DIR>`, `--pidfile <FILE>` | write a pid file |
| `-p, --pause` | start with downloading paused |
| `--https <PORT>` | enable HTTPS (a self-signed certificate is generated if missing) |
| `-l, --logging <-1..2>` | log level |
| `-c, --clean` | remove log files before starting |
| `--console` / `--disable-file-log` | log to console / don't write a log file |
| `--no-login` | clear the web UI username and password |
| `--repair`, `--repair-all` | re-add orphaned job folders (starts paused) |
| `--inet_exposure <0..5>`, `--ipv6_hosting <0\|1>` | stored in the ini |
| `NZB...` | NZB files to add after start |

`-b`, `-n`, `-t`, `-2`, `-w` and `--new` are accepted and ignored so existing service files keep working.

### systemd

`Type=simple` without `-d` is recommended:

```ini
[Unit]
Description=fenzbd
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=fenzbd
ExecStart=/usr/local/bin/fenzbd -f /var/lib/fenzbd/sabnzbd.ini
Restart=on-failure

[Install]
WantedBy=multi-user.target
```

`Type=forking` with `-d` also works. The launcher exits only once the port is bound and the pid file is written:

```ini
Type=forking
PIDFile=/run/fenzbd.pid
ExecStart=/usr/local/bin/fenzbd -d -f /var/lib/fenzbd/sabnzbd.ini --pidfile /run/fenzbd.pid
```

## Docker

Multi-arch (`linux/amd64`, `linux/arm64`) images are published to `ghcr.io/menelsystems/fenzbd` from each GitHub Release. The image is `FROM scratch`: one static `fenzbd`, a static `unrar`, zoneinfo, and nothing else (no shell, no package manager).

```sh
docker run -d --name fenzbd \
  --user 1000:1000 \
  -p 8080:8080 \
  -e TZ=Europe/Berlin \
  -v ./config:/config \
  -v ./downloads:/downloads \
  ghcr.io/menelsystems/fenzbd:latest
```

```yaml
services:
  fenzbd:
    image: ghcr.io/menelsystems/fenzbd:latest   # or pin a version / digest
    user: "1000:1000"
    ports: ["8080:8080"]
    environment:
      TZ: Europe/Berlin
    volumes:
      - ./config:/config
      - ./downloads:/downloads
    restart: unless-stopped
```

- **Volumes**: `/config` holds `sabnzbd.ini`, the queue database and logs; `/downloads` is the working area. Point your existing `sabnzbd.ini` folders at paths under `/downloads` (for example `/downloads/incomplete` and `/downloads/complete`), and use the same mount paths in Sonarr/Radarr.
- **Port**: 8080 (`-s 0.0.0.0:8080` is part of the entrypoint). Extra flags can be appended to `docker run`, for example `... fenzbd:latest -p` to start paused.
- **User**: there is no `PUID`/`PGID` handling (no shell or init to apply it). The image runs as uid/gid 65532. To use your own ids, pass `--user UID:GID` (or `user:` in compose) and make sure the mounted directories are writable by that user. The numeric id does not need an `/etc/passwd` entry.
- **Time zone**: set `TZ` (for example `Europe/Berlin`); the scheduler uses local time. All zones are included (compact TZif format).
- **RAR**: the bundled `unrar` is built from RARLAB's freeware source and found through `FENZBD_UNRAR=/usr/bin/unrar`. RARLAB's licence allows free redistribution of the `unrar` binary.
- **Health check**: the image runs `fenzbd healthcheck` (an HTTP GET of `/api?mode=version` on port 8080). If you change the listen port with `-s`, set `FENZBD_HEALTHCHECK_ADDR=127.0.0.1:<port>` or override the healthcheck.

### Verify the image

Release images are signed and attested by this repository's release workflow. Check before you run them (see [`docs/RELEASING.md`](docs/RELEASING.md) for why this matters and for Kubernetes admission policies):

```sh
gh attestation verify oci://ghcr.io/menelsystems/fenzbd:<tag> \
  --repo menelsystems/fenzbd \
  --signer-workflow menelsystems/fenzbd/.github/workflows/release.yml

cosign verify \
  --certificate-identity-regexp '^https://github.com/menelsystems/fenzbd/.github/workflows/release.yml@refs/tags/v' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  ghcr.io/menelsystems/fenzbd:<tag>
```

Build locally with `docker build -t fenzbd .` (BuildKit; both architectures are cross-compiled without emulation).

## Migrating from SABnzbd

1. Stop SABnzbd.
2. Start fenzbd with `-f` pointing at SABnzbd's existing `sabnzbd.ini`. Servers, categories, sorters, RSS feeds, schedules, scripts, API keys and credentials carry over, and unknown keys and comments are preserved when fenzbd saves the file. Back the file up first if you want to go back.
3. Point Sonarr, Radarr and the rest at the same host, port and API key.

**The queue and history are not migrated.** fenzbd keeps its state in SQLite (`admin/fenzbd.db`) and does not read SABnzbd's `queue10.sab`, `history1.db` or other admin files. Let the SABnzbd queue finish first, or re-add the NZBs. `--repair` can re-add job folders left in the incomplete folder.

## Workspace layout

| crate | what it does |
|---|---|
| `fenzbd` | the binary: CLI, startup, signals, logging |
| `fenzbd-api` | SABnzbd-compatible `/api`, auth, web UI |
| `fenzbd-engine` | queue actor, article dispatch, ingest, persistence |
| `fenzbd-downloader` | NNTP connection pool, decoding, assembly |
| `fenzbd-postproc` | verify, repair, unpack, deobfuscate, sort, scripts |
| `fenzbd-services` | RSS, scheduler, URL grabber, watched folder, notifications |
| `fenzbd-core` | shared ids, domain types and inter-component contracts (no IO) |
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

Run the API and the UI together with [Tilt](https://tilt.dev) (`brew install tilt`):

```sh
tilt up
```

- UI with hot reload: http://127.0.0.1:5173
- API: http://127.0.0.1:8090 (rebuilt and restarted when `crates/` changes; set `FENZBD_DEV_PORT` for another port)
- Config and data live in `.dev/`; delete it to start fresh. The dev proxy adds the API key from `.dev/sabnzbd.ini`.

`pnpm -C web dev` on its own runs the UI against mock data.

Checks:

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

Read [`CONVENTIONS.md`](CONVENTIONS.md) before contributing.

## Credits

fenzbd reimplements the behaviour and the HTTP API of [SABnzbd](https://sabnzbd.org), so that tools built for SABnzbd work with it unchanged. It is an independent implementation: no SABnzbd code is included. See [`docs/LICENSE-AUDIT.md`](docs/LICENSE-AUDIT.md) for how that was checked.

`unrar` is run as an external program; it is not linked. The release archives and the image bundle RARLAB's freeware `unrar`, whose licence allows free redistribution.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or <https://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or <https://opensource.org/licenses/MIT>)

at your option.

### Contribution

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
