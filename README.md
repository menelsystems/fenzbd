<div align="center">

# fenzbd

**A fast, memory-safe Usenet downloader. Drop-in compatible with SABnzbd.**

[![CI](https://github.com/menelsystems/fenzbd/actions/workflows/ci.yml/badge.svg)](https://github.com/menelsystems/fenzbd/actions/workflows/ci.yml)
![Rust](https://img.shields.io/badge/rust-2024_edition-orange?logo=rust)
![License](https://img.shields.io/badge/license-MIT_OR_Apache--2.0-blue)

</div>

---

fenzbd is a Rust reimplementation of [SABnzbd](https://sabnzbd.org). Point Sonarr, Radarr, Lidarr, Prowlarr, nzb360 or LunaSea at it the same way you would point them at SABnzbd: pick "SABnzbd" as the download client. On first start it imports an existing `sabnzbd.ini`.

Internally it is a ground-up redesign:

| | SABnzbd | fenzbd |
|---|---|---|
| Runtime | CPython + threads + global locks | single static binary, tokio actors |
| Queue state | pickled files | SQLite (WAL, transactional) |
| yEnc / CRC | C extension | native Rust, zero-copy |
| par2 verify & repair | external `par2` / C++ extension | native Rust (GF(2¹⁶) Reed-Solomon, multithreaded) |
| 7z / zip | external `7za` | native Rust |
| RAR | external `unrar` | RARLAB's UnRAR library, vendored and compiled in; nothing to install |
| Assembly | in-memory article cache, in-order writes | positional writes straight to disk |

Every deliberate behavioural difference is listed in [`docs/DECISIONS.md`](docs/DECISIONS.md).

## Status

Feature-complete. The SABnzbd `/api`, RSS, the scheduler, the URL grabber, the watched folder, notifications, the login/session layer and the embedded web UI are implemented.

What the test suite verifies:

- **API contract**: JSON and XML output for every mode, auth, CSRF and request-size hardening, golden responses.
- **Settings**: `fenzbd.toml`, `FENZBD_*` environment variables and the `sabnzbd.ini` import.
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

Each contains the single `fenzbd` binary, the README and the licences. Nothing else needs to be installed. `SHA256SUMS` and build attestations come with every release (`gh attestation verify <archive> --repo menelsystems/fenzbd`).

The binaries are not code-signed. On macOS, a browser download is quarantined; clear it with `xattr -d com.apple.quarantine fenzbd`. On Windows, SmartScreen may ask for confirmation on first run.

### From source

Requires a recent stable Rust toolchain (see `rust-toolchain.toml`).

```sh
cargo install --path crates/fenzbd      # installs `fenzbd`
# or: cargo build --release -p fenzbd   # binary in target/release/fenzbd
```

No runtime dependencies: par2, RAR, 7z and zip are all built in. Building needs a C++ compiler for the vendored UnRAR source (Xcode command-line tools, `build-essential`, or Visual Studio's C++ workload).

## Run

```sh
fenzbd                          # settings in the default location
fenzbd -f /path/to/fenzbd.toml  # or a folder; a sabnzbd.ini there is imported once
fenzbd -s 0.0.0.0:8080 -p       # listen address override, start paused
```

### Settings

Settings live in `fenzbd.toml`, and every one can also be set with an environment variable,
so a container needs nothing else:

```sh
FENZBD_WEB__API_KEY_FILE=/run/secrets/fenzbd-api-key
FENZBD_SERVERS__EWEKA__HOST=news.eweka.nl
FENZBD_SERVERS__EWEKA__USERNAME=me
FENZBD_SERVERS__EWEKA__PASSWORD_FILE=/run/secrets/eweka
FENZBD_SERVERS__EWEKA__CONNECTIONS=50
FENZBD_CATEGORIES__TV__DIR=tv
```

Every setting and its variable: [`docs/configuration.md`](docs/configuration.md). How the
file and the environment combine: [`docs/design/settings.md`](docs/design/settings.md).

Then open <http://localhost:8080>. Common flags (full list: `fenzbd --help`):

| flag | meaning |
|---|---|
| `-f, --config-file <FILE>` | `fenzbd.toml` or its folder (also `FENZBD_CONFIG`) |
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
ExecStart=/usr/local/bin/fenzbd -f /var/lib/fenzbd/fenzbd.toml
Restart=on-failure

[Install]
WantedBy=multi-user.target
```

`Type=forking` with `-d` also works. The launcher exits only once the port is bound and the pid file is written:

```ini
Type=forking
PIDFile=/run/fenzbd.pid
ExecStart=/usr/local/bin/fenzbd -d -f /var/lib/fenzbd/fenzbd.toml --pidfile /run/fenzbd.pid
```

## Docker

Multi-arch (`linux/amd64`, `linux/arm64`) images are published to `ghcr.io/menelsystems/fenzbd` from each GitHub Release. The image is `FROM scratch`: one static `fenzbd`, zoneinfo, and nothing else (no shell, no package manager).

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

- **Volumes**: `/config` holds `fenzbd.toml` (an existing `sabnzbd.ini` there is imported once), the queue database and logs; `/downloads` is the working area. Point the download folders at paths under `/downloads` (for example `/downloads/incomplete` and `/downloads/complete`), and use the same mount paths in Sonarr/Radarr.
- **Settings**: any `FENZBD_*` variable ([reference](docs/configuration.md)); the image sets `FENZBD_WEB__HOST=0.0.0.0` and `FENZBD_WEB__PORT=8080`. Extra flags can be appended to `docker run`, for example `... fenzbd:latest -p` to start paused.
- **User**: there is no `PUID`/`PGID` handling (no shell or init to apply it). The image runs as uid/gid 65532. To use your own ids, pass `--user UID:GID` (or `user:` in compose) and make sure the mounted directories are writable by that user. The numeric id does not need an `/etc/passwd` entry.
- **Time zone**: set `TZ` (for example `Europe/Berlin`); the scheduler uses local time. All zones are included (compact TZif format).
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
2. Start fenzbd with `-f` pointing at SABnzbd's folder (or its `sabnzbd.ini`). Servers, categories, sorters, RSS feeds, schedules, scripts, API keys and credentials are imported into `fenzbd.toml` next to it; the ini isn't changed.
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
| `fenzbd-config` | settings: `fenzbd.toml`, `FENZBD_*` variables, `sabnzbd.ini` import |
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

RAR extraction uses RARLAB's UnRAR source (`crates/fenzbd-unrar/vendor/unrar`, version 7.3.2), compiled into the binary. It is under the UnRAR licence ([`license.txt`](crates/fenzbd-unrar/vendor/unrar/license.txt), shipped as `LICENSE-UNRAR.txt` in release archives): free to use for extracting RAR archives, not for re-creating the RAR compression algorithm.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or <https://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or <https://opensource.org/licenses/MIT>)

at your option.

### Contribution

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
