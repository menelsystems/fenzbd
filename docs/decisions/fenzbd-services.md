# fenzbd-services: deliberate divergences from sabnzbd

Format: **Area: what we do differently.** Why.

## Structure

- **Decoupling: services depend on the small `QueueControl` trait, never on the engine.** The scheduler, URL grabber, directory scanner and RSS reader are tested with a recording fake; the daemon implements the trait over `EngineHandle`. `fulfil_url_job`/`add_nzb` return a typed `ControlError` (`Retry`, `Rejected`, `NoFiles`, `Failed`) that mirrors sabnzbd's `AddNzbFileResult`, so each service keeps sabnzbd's reaction to each result.
- **Timed pause lives in the scheduler (`Scheduler::pause_for`, `pause_int`), not in `QueueControl`.** The one-shot resume must be cancelled by a later pause or replaced by a newer timer; owning the generation counter next to the timer is simpler than asking the engine to do it. The trait only has `pause()`/`resume()`.
- **Configuration is read live through `ConfigSource` on every tick.** Matches sabnzbd's "change callbacks" behaviour (rss_rate, schedlines, dirscan_dir) without a restart protocol. The scheduler additionally accepts `reload()` for instant effect.

## RSS

- **Feed parser: own quick-xml based RSS/Atom reader instead of feedparser.** Covers titles, enclosures, atom links, `newznab`/`nZEDb`/`nntmux` `attr` elements (any prefix), `cattext`, size fallbacks and date formats. Items without a title are dropped (feedparser would make the whole feed "Incompatible"). newznab `size` attribute is used as a fallback before the description scrape.
- **Filter regexes are Rust `regex`, not Python `re`.** Look-around and back-references fail to compile and then behave like sabnzbd's uncompilable pattern (the rule never matches). Like sabnzbd, patterns are lower-cased first, so `re:\D` means `\d`.
- **`F`/`S` rules derive season/episode from the title with a small `SxxEyy` / `1x02` matcher** instead of sabnzbd's sorting analyser, to keep this crate independent of fenzbd-sorting.
- **Kept on purpose, although odd:** an already known *good* item that is fetched again counts as starred (so it is never auto-downloaded), and with no rule category and no indexer category the category's pp/script replace the feed's own defaults (sabnzbd's `evaluate`). Once any rule decided, the category priority is not applied.
- **A `rss_scan` schedule line only suppresses the interval scan while it is enabled.** sabnzbd suppresses it even for disabled lines.
- **The first scan of a feed is not tied to `ignore_first` alone:** `ProcessOptions::{SCHEDULED, PREVIEW, FORCE_DOWNLOAD, REEVALUATE}` name the four ways sabnzbd calls `process_feed`.
- **Store work runs in `spawn_blocking`.** The store has synchronous fsync-per-commit writes; scans can touch hundreds of rows.

## Scheduler

- **Schedules fire in local naive time; no DST handling.** The next fire time is computed on the local wall clock (`NaiveDateTime`) so "07:30" always means 07:30 on the clock, and a clock jump simply makes missed occurrences run in order.
- **Missed events are all executed in order** (a suspended machine, a test advancing time in one step), instead of being dropped.
- **Built-in tasks:** midnight history purge, bandwidth-meter rollover and server expiration check, and the 10 minute server quota check are emitted as `Housekeeping` calls. The quota-reset time (owned by the bandwidth meter) and the daily version check are not scheduled here; the engine/daemon owns them.
- **`resume` while a timed pause runs does nothing** (sabnzbd's `scheduled_resume`); the timed pause resumes itself.
- Startup analysis ignores `days` fields that are neither digits nor `*`, while the running scheduler treats them as every day, exactly as in sabnzbd. Hours/minutes out of range make a line bad (sabnzbd accepts and never fires them).

## URL grabber

- **The body is handed to the engine in memory** (`FetchedNzb`) instead of via a `future/` temp file, and the engine removes nothing.
- **Bodies are capped at 256 MiB; an HTML page (login/error page) with no usable extension fails at once with "Unusable NZB file"** instead of retrying ten times.
- **`X-DNZB-Password` sets the job password when none was given** (sabnzbd stores it in `nzo_info`).
- **`401`/`404` are decided from the HTTP status** (urllib raised them as exceptions); a `Retry-After` on any other failing status is honoured.
- DNS/certificate errors are recognised from the error text of the TLS/DNS stack (reqwest/rustls), not Python's.

## Directory scanner

- **State (ignored/suspected files) is in memory only**, not persisted to `admin/watched_data2.sab`. After a restart a bad file is attempted once more.
- **The scanner reads the file and sends bytes to `add_nzb`, then deletes it** (sabnzbd's `add_nzbfile(keep=False)` deletes inside the engine). Files the engine rejected or could not parse stay in the folder, as in sabnzbd. If a deletion fails the file is ignored, so a job is never added twice.
- The category comes from the first-level folder (name matched case-insensitively, passed as the configured category name); the `{{category}}` file name prefix is left for the engine.

## Notifications

- **Apprise: no Python Apprise library.** `apprise_urls` entries are interpreted as `apprise(s)://host[:port]/[path/]token` (Apprise API server, POST `/notify/<token>`), `json(s)://` (Apprise's JSON webhook format), or plain `http(s)://` (treated as an Apprise API URL). Other Apprise schemes (`pbul://`, `discord://`, `xml://`, ...) are reported as unsupported. The per-type enable flags and target overrides behave as in sabnzbd.
- **Generic webhook is available through `json(s)://` URLs in `apprise_urls`.** The config schema belongs to fenzbd-config and has no webhook section; no new ini keys were added.
- **Email: SMTP via lettre.** Implicit TLS only on port 465 and STARTTLS whenever the server advertises it (sabnzbd tries SMTP_SSL on every port first). Like smtplib's `starttls()` without a context, certificates are not verified. AUTH is used when both account and password are set.
- **Email templates:** a small renderer implements the Cheetah subset the shipped templates use (`$var`, `##` comments, `if/else/end if`, inline `if .. then .. else`, `for`, `slurp`). Only the English templates are embedded; `email_dir` custom templates (`<prefix>-*.tmpl`) work as in sabnzbd, one mail per template and recipient. Non-ASCII subjects use RFC 2047 base64 and non-ASCII bodies base64 transfer encoding.
- **Job-detail mails (`endjob`, `rss`, `badfetch`) have dedicated methods** because `Event` carries no stage log or script output. `endjob_mail` applies `email_endjob` (0/1/2) and `email_cats` itself.
- **Pushbullet reports non-200 responses as errors** (sabnzbd only logs them), so the test button is meaningful.
- **Desktop notifiers (ncenter, acenter, ntfosd) are accepted and logged, nothing is shown.**
- **Warning/error notifications are de-duplicated by text for 60 s** (sabnzbd keys on the log call site, which does not exist here).
- `nscript` runs with the environment variables `SAB_NOTIFICATION_TYPE/TITLE/MESSAGE/PARAMETERS`, `SAB_API_KEY`, `SAB_API_URL`, `SAB_VERSION` and refuses script names containing path separators.
