-- fenzbd store schema, version 1.

CREATE TABLE kv (
    key   TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
) WITHOUT ROWID;

-- Queue ---------------------------------------------------------------

CREATE TABLE jobs (
    nzo_id          TEXT PRIMARY KEY NOT NULL,
    position        INTEGER NOT NULL,
    name            TEXT NOT NULL,          -- final job name
    filename        TEXT NOT NULL,          -- original nzb file name
    password        TEXT,
    category        TEXT,
    script          TEXT,
    priority        INTEGER NOT NULL DEFAULT 0,
    pp              INTEGER NOT NULL DEFAULT 3,
    status          TEXT NOT NULL DEFAULT 'Queued',
    time_added      INTEGER NOT NULL,
    bytes           INTEGER NOT NULL DEFAULT 0,
    bytes_downloaded INTEGER NOT NULL DEFAULT 0,
    bytes_tried     INTEGER NOT NULL DEFAULT 0,
    bytes_missing   INTEGER NOT NULL DEFAULT 0,
    bytes_par2      INTEGER NOT NULL DEFAULT 0,
    avg_age         INTEGER NOT NULL DEFAULT 0,  -- unix seconds, mean article date
    url             TEXT,
    duplicate_key   TEXT,
    md5sum          TEXT,
    fail_message    TEXT NOT NULL DEFAULT '',
    download_path   TEXT,
    meta            TEXT NOT NULL DEFAULT '{}',   -- JSON object of nzb <meta> data
    extra           TEXT NOT NULL DEFAULT '{}',   -- JSON, engine-private state
    nzb             BLOB                          -- original nzb (optional)
);
CREATE INDEX idx_jobs_position ON jobs(position);

CREATE TABLE job_files (
    id          INTEGER PRIMARY KEY,
    job         TEXT NOT NULL REFERENCES jobs(nzo_id) ON DELETE CASCADE,
    position    INTEGER NOT NULL,
    filename    TEXT NOT NULL,
    subject     TEXT NOT NULL DEFAULT '',
    date        INTEGER NOT NULL DEFAULT 0,
    bytes       INTEGER NOT NULL DEFAULT 0,
    bytes_left  INTEGER NOT NULL DEFAULT 0,
    is_par2     INTEGER NOT NULL DEFAULT 0,
    par2_set    TEXT,
    par2_vol    INTEGER,
    par2_blocks INTEGER,
    state       INTEGER NOT NULL DEFAULT 0,
    crc32       INTEGER,
    md5_16k     BLOB,
    obfuscated_name TEXT,
    filename_checked INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX idx_job_files_job ON job_files(job, position);

CREATE TABLE articles (
    file       INTEGER NOT NULL REFERENCES job_files(id) ON DELETE CASCADE,
    number     INTEGER NOT NULL,
    message_id TEXT NOT NULL,
    bytes      INTEGER NOT NULL,
    state      INTEGER NOT NULL DEFAULT 0,
    tried_lo   INTEGER NOT NULL DEFAULT 0,   -- server index bitset, bits 0..63
    tried_hi   INTEGER NOT NULL DEFAULT 0,   -- server index bitset, bits 64..127
    PRIMARY KEY (file, number)
) WITHOUT ROWID;
-- Outstanding work (pending or failed): keeps restart loads off the (large) done set.
CREATE INDEX idx_articles_outstanding ON articles(file) WHERE state != 1;

-- History -------------------------------------------------------------

CREATE TABLE history (
    id             INTEGER PRIMARY KEY,
    completed      INTEGER NOT NULL,
    name           TEXT NOT NULL,
    nzb_name       TEXT NOT NULL,
    category       TEXT,
    pp             INTEGER NOT NULL DEFAULT 0,
    script         TEXT,
    report         TEXT NOT NULL DEFAULT '',
    url            TEXT,
    status         TEXT NOT NULL,
    nzo_id         TEXT NOT NULL,
    storage        TEXT NOT NULL DEFAULT '',
    path           TEXT NOT NULL DEFAULT '',
    script_log     BLOB,
    script_line    TEXT NOT NULL DEFAULT '',
    download_time  INTEGER NOT NULL DEFAULT 0,
    postproc_time  INTEGER NOT NULL DEFAULT 0,
    stage_log      TEXT NOT NULL DEFAULT '[]',
    downloaded     INTEGER NOT NULL DEFAULT 0,
    completeness   INTEGER,
    fail_message   TEXT NOT NULL DEFAULT '',
    url_info       TEXT NOT NULL DEFAULT '',
    bytes          INTEGER NOT NULL DEFAULT 0,
    meta           TEXT,
    series         TEXT,
    md5sum         TEXT,
    password       TEXT,
    duplicate_key  TEXT,
    archive        INTEGER,                 -- NULL = visible, 1 = archived
    time_added     INTEGER NOT NULL DEFAULT 0
);
CREATE UNIQUE INDEX idx_history_nzo_id ON history(nzo_id);
CREATE INDEX idx_history_archive_completed ON history(archive, completed DESC);
CREATE INDEX idx_history_duplicate_key ON history(duplicate_key);
CREATE INDEX idx_history_name ON history(name COLLATE NOCASE);
CREATE INDEX idx_history_md5sum ON history(md5sum);

-- RSS dedupe store ----------------------------------------------------

CREATE TABLE rss (
    id            INTEGER PRIMARY KEY,
    feed          TEXT NOT NULL,
    state         TEXT NOT NULL,
    title         TEXT NOT NULL,
    url           TEXT NOT NULL,
    infourl       TEXT,
    category      TEXT,
    cat           TEXT,
    pp            INTEGER,
    script        TEXT,
    priority      INTEGER,
    season        INTEGER NOT NULL DEFAULT 0,
    episode       INTEGER NOT NULL DEFAULT 0,
    size          INTEGER NOT NULL DEFAULT 0,
    rule          INTEGER,
    age           INTEGER NOT NULL,
    initial_scan  INTEGER NOT NULL DEFAULT 0,
    seen_at       INTEGER NOT NULL,
    downloaded_at INTEGER,
    archived_at   INTEGER,
    UNIQUE (feed, url)
);
CREATE INDEX idx_rss_feed_state ON rss(feed, state);
CREATE INDEX idx_rss_title ON rss(title);
CREATE INDEX idx_rss_listing ON rss(feed, state, downloaded_at DESC, age DESC);

-- Statistics (bpsmeter replacement) -----------------------------------

CREATE TABLE server_daily (
    server TEXT NOT NULL,
    day    TEXT NOT NULL,                -- local date, YYYY-MM-DD
    bytes  INTEGER NOT NULL DEFAULT 0,
    tried  INTEGER NOT NULL DEFAULT 0,
    failed INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (server, day)
) WITHOUT ROWID;
CREATE INDEX idx_server_daily_day ON server_daily(day);
