-- Provenance is per physical file. Paths are relative to the imported folder.
CREATE TABLE IF NOT EXISTS files (
    id INTEGER PRIMARY KEY,
    profile TEXT NOT NULL,
    path TEXT NOT NULL,
    kind TEXT NOT NULL,
    role TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    sha256 TEXT NOT NULL,
    header_bytes INTEGER,
    record_bytes INTEGER,
    blocks INTEGER,
    declared_rows INTEGER,
    rows_read INTEGER NOT NULL DEFAULT 0,
    UNIQUE (profile, path)
);

CREATE TABLE IF NOT EXISTS db_fields (
    file_id INTEGER NOT NULL REFERENCES files(id),
    ordinal INTEGER NOT NULL,
    name TEXT NOT NULL,
    type_code INTEGER NOT NULL,
    width INTEGER NOT NULL,
    PRIMARY KEY (file_id, ordinal)
) WITHOUT ROWID;

-- An INI setting identifies where to look for archives, not necessarily
-- where this copy came from. Never open these paths during discovery.
CREATE TABLE IF NOT EXISTS archive_paths (
    file_id INTEGER PRIMARY KEY REFERENCES files(id),
    enabled INTEGER,
    configured_path TEXT
);

CREATE TABLE IF NOT EXISTS messages (
    file_id INTEGER NOT NULL REFERENCES files(id),
    line_no INTEGER NOT NULL,
    logged_at TEXT,
    message TEXT NOT NULL,
    encoding TEXT NOT NULL,
    raw_line BLOB NOT NULL,
    PRIMARY KEY (file_id, line_no)
) WITHOUT ROWID;

-- Preserve report date and time separately: the old program can store
-- a previous date with a morning time. Do not invent a corrected timestamp.
CREATE TABLE IF NOT EXISTS records (
    id INTEGER PRIMARY KEY,
    file_id INTEGER NOT NULL REFERENCES files(id),
    row_no INTEGER NOT NULL,
    byte_offset INTEGER NOT NULL,
    object_no INTEGER,
    kind TEXT NOT NULL CHECK (kind IN ('poll', 'hour', 'unknown')),
    archive_date TEXT,
    archive_time TEXT,
    raw_record BLOB NOT NULL,
    UNIQUE (file_id, row_no)
);
CREATE INDEX IF NOT EXISTS records_by_date ON records(object_no,kind,archive_date,archive_time);

CREATE TABLE IF NOT EXISTS record_values (
    record_id INTEGER NOT NULL REFERENCES records(id),
    channel TEXT NOT NULL,
    value REAL,
    PRIMARY KEY (record_id, channel)
) WITHOUT ROWID;

-- Only the original DB contributes to this view. The stored values can
-- already include calibration performed by Delphi. Do not apply it twice.
CREATE VIEW IF NOT EXISTS readings AS
SELECT f.profile, f.path, r.row_no, r.object_no, r.kind, r.archive_date, r.archive_time,
       CASE WHEN r.kind='poll' THEN r.archive_date || 'T' || r.archive_time END AS poll_at,
       v.channel, v.value,
       CASE WHEN v.channel IN ('R1','R2','R3','R4')
            THEN CASE r.kind WHEN 'poll' THEN 'м³/ч' WHEN 'hour' THEN 'м³' END END AS unit,
       CASE WHEN v.value IS NULL THEN 'missing' ELSE 'unverified' END AS quality,
       'stored-v1' AS interpretation, r.id AS record_id
FROM records r JOIN files f ON f.id=r.file_id JOIN record_values v ON v.record_id=r.id;

CREATE TABLE IF NOT EXISTS filter_events (
    file_id INTEGER NOT NULL REFERENCES files(id),
    row_no INTEGER NOT NULL,
    byte_offset INTEGER NOT NULL,
    filter_no INTEGER,
    kind TEXT NOT NULL CHECK (kind IN ('start','end','unknown')),
    archive_date TEXT,
    started_at TEXT,
    event_at TEXT,
    start_counter REAL,
    end_counter REAL,
    vremp REAL,
    vrems REAL,
    tip REAL,
    raw_record BLOB NOT NULL,
    PRIMARY KEY (file_id, row_no)
) WITHOUT ROWID;

CREATE VIEW IF NOT EXISTS archive_inventory AS
SELECT f.profile, f.path, f.kind, f.role, f.size_bytes, f.header_bytes, f.record_bytes,
       f.blocks, f.declared_rows, f.rows_read, f.sha256
FROM files f WHERE f.kind IN ('measurements','filters','journal');

CREATE VIEW IF NOT EXISTS cached_values AS
SELECT f.profile, f.path, p.time_p AS state_time, p.confidence, v.channel, v.label,
       v.metric, v.configured, v.quality, v.raw_value, v.estimated_m3,
       v.formula, v.byte_offset, hex(v.raw_bytes) AS raw_hex
FROM pri_values v JOIN files f ON f.id=v.file_id JOIN pri_snapshots p ON p.file_id=v.file_id;
