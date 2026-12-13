# Settings

On 2026-12-12 fenzbd dropped `sabnzbd.ini`. Settings now live in fenzbd's own format. Every
setting can also be set from the environment, so a container deployment (Kubernetes, Compose)
needs nothing else.

## One schema

The Rust types in `fenzbd-config::settings` are the only definition of a setting. They derive
`serde` and `utoipa::ToSchema`, and from them come:

| Surface | What it gets |
|---|---|
| `fenzbd.toml` | the file format |
| `FENZBD_*` environment variables | one variable per field, named from its path |
| `GET/PATCH /api/v1/settings` | values, plus which ones the environment sets |
| `GET /api/v1/settings/fields` | label, note, kind, unit, limits, choices and env name per field, for the UI |
| `web/src/api/generated` | TypeScript types |
| `docs/configuration.md` | the reference, generated; a test fails when it is stale |

A field's **label** is its schema `title`. Its **note** is its doc comment. Only settings
that aren't self-explanatory carry a note, and it says what the setting does in a few words:
"Used only when other servers lack an article", not "This option lets you configure…".

## Layers

Effective settings = defaults, overlaid by the file, overlaid by the environment.

- **Defaults** are the `Default` impls.
- **The file** is `fenzbd.toml`. It is optional. Its location comes from `--config`, then
  `FENZBD_CONFIG`, then `$XDG_CONFIG_HOME/fenzbd/fenzbd.toml` (`/config/fenzbd.toml` in the
  container image). Changes made in the UI are written here; when it can't be written, they
  fail with an error.
- **The environment** sets anything. A value set by the environment is **locked**. The UI
  shows it as set by the environment, and the API refuses to change it (`409
  set_by_environment`). The file is never written with environment values.

Relative paths resolve against the file's directory (or the working directory without a file).

## Environment variables

`FENZBD_` plus the field's path in upper case, with `__` between levels:

```sh
FENZBD_WEB__PORT=8080
FENZBD_DOWNLOADS__LINE_SPEED=100M
FENZBD_SERVERS__EWEKA__HOST=news.eweka.nl
FENZBD_SERVERS__EWEKA__CONNECTIONS=50
FENZBD_CATEGORIES__TV__DIR=tv
```

- **Named collections** (servers, categories, feeds, schedules, sorters, indexers) are tables
  keyed by name, so each item's fields are separate variables. A variable names its item in
  lower case: `FENZBD_SERVERS__EWEKA__…` and `[servers.eweka]` are the same server. Only names
  of letters, digits and single `_` can be reached from the environment; items with other
  names (imported `news.example.com`, `tv-4k`) live in the file.
- **Secrets from files:** any variable also works with a `_FILE` suffix, which reads the value
  from that file, trailing newline removed: `FENZBD_WEB__API_KEY_FILE=/run/secrets/api-key`.
  This fits Kubernetes Secrets and Docker secrets.
- **Lists** are comma-separated: `FENZBD_WEB__LOCAL_RANGES=10.0.0.0/8,192.168.0.0/16`.
- **Sizes** take units: `100M`, `1.5G` (binary, like everywhere in fenzbd).
- **Booleans** are `true`/`false` (also `1`/`0`, `yes`/`no`).
- Every setting variable has a `__`. An unknown one stops startup with an error naming it, so
  a typo can't go unnoticed. `FENZBD_` variables without `__` (`FENZBD_CONFIG`, `FENZBD_LOG`)
  aren't settings.

## Migration

On start, when there is no `fenzbd.toml` but a `sabnzbd.ini` sits where the file would be
(or `-f` points at one), its settings are imported into a new `fenzbd.toml`. The ini is left
untouched. Names are kept as they are, because Sonarr and Radarr send category names and
schedules refer to servers. SABnzbd options fenzbd doesn't use are not carried over.

## Structure

```toml
[web]            # listener, credentials, who may connect
[paths]          # folders
[downloads]      # speed, duplicates, unwanted files, retries
[quota]
[post_processing]
[history]
[rss]
[logging]
[email]
[notifications.prowl] / .pushover / .pushbullet / .webhook / .script
[servers.<name>]
[categories.<name>]
[feeds.<name>]   # with [[feeds.<name>.filters]]
[schedules.<name>]
[sorters.<name>]
[indexers.<name>]
```

The field-by-field reference is `docs/configuration.md`, generated from the schema.
