-- This database is distinct from the fixed June demo and the Paradox import.
PRAGMA application_id = 0x454c4553;
PRAGMA user_version = 1;

CREATE TABLE config(
    id INTEGER PRIMARY KEY CHECK(id=1),
    mode TEXT NOT NULL CHECK(mode IN ('demo','passive','poll'))
) STRICT;
CREATE TABLE runs(
    id INTEGER PRIMARY KEY,
    profile TEXT NOT NULL CHECK(profile IN ('A','B')),
    port TEXT,
    pid INTEGER NOT NULL,
    started_ms INTEGER NOT NULL,
    heartbeat_ms INTEGER NOT NULL,
    stopped_ms INTEGER,
    stop_requested INTEGER NOT NULL DEFAULT 0,
    state TEXT NOT NULL CHECK(state IN ('running','stopped','interrupted','error')),
    calibration TEXT NOT NULL,
    interval_ms INTEGER NOT NULL,
    timeout_ms INTEGER NOT NULL,
    foreign_frames INTEGER NOT NULL DEFAULT 0,
    dropped_samples INTEGER NOT NULL DEFAULT 0,
    UNIQUE(id,profile)
) STRICT;

CREATE TABLE samples(
    id INTEGER PRIMARY KEY,
    run_id INTEGER NOT NULL,
    profile TEXT NOT NULL,
    at_ms INTEGER NOT NULL,
    seq INTEGER NOT NULL CHECK(seq BETWEEN 0 AND 255),
    raw BLOB NOT NULL CHECK(length(raw)=CASE profile WHEN 'A' THEN 31 ELSE 29 END),
    r1 REAL NOT NULL, r2 REAL NOT NULL, r3 REAL NOT NULL, r4 REAL NOT NULL,
    d1 REAL, d2 REAL, d3 REAL, d4 REAL, d5 REAL, d6 REAL, d7 REAL, d8 REAL, d9 REAL,
    washing INTEGER NOT NULL CHECK(washing BETWEEN 0 AND 4095),
    overflow INTEGER NOT NULL CHECK(overflow BETWEEN 0 AND 3),
    FOREIGN KEY(run_id,profile) REFERENCES runs(id,profile)
) STRICT;
CREATE INDEX samples_time ON samples(profile, at_ms);
CREATE INDEX samples_run ON samples(run_id,id);

CREATE TABLE counters(
    id INTEGER PRIMARY KEY,
    run_id INTEGER NOT NULL,
    profile TEXT NOT NULL,
    at_ms INTEGER NOT NULL,
    seq INTEGER NOT NULL CHECK(seq BETWEEN 0 AND 255),
    raw BLOB NOT NULL CHECK(length(raw) IN (19,25)),
    c1 INTEGER NOT NULL, c2 INTEGER NOT NULL, c3 INTEGER NOT NULL, c4 INTEGER NOT NULL,
    v1 REAL NOT NULL, v2 REAL NOT NULL, v3 REAL NOT NULL, v4 REAL NOT NULL,
    FOREIGN KEY(run_id,profile) REFERENCES runs(id,profile)
) STRICT;
CREATE INDEX counters_time ON counters(profile,at_ms);
CREATE INDEX counters_run ON counters(run_id,id);

CREATE TABLE events(
    id INTEGER PRIMARY KEY,
    run_id INTEGER NOT NULL,
    profile TEXT NOT NULL,
    at_ms INTEGER NOT NULL,
    kind TEXT NOT NULL,
    detail TEXT NOT NULL,
    seq INTEGER,
    raw BLOB,
    FOREIGN KEY(run_id,profile) REFERENCES runs(id,profile)
) STRICT;
CREATE INDEX events_run ON events(run_id,id);
CREATE INDEX events_run_kind ON events(run_id,kind,id);

CREATE VIEW readings AS
SELECT s.*, strftime('%Y-%m-%dT%H:%M:%fZ',s.at_ms/1000.,'unixepoch') AS utc,
       r.calibration, cfg.mode, r.port
FROM samples s JOIN runs r ON r.id=s.run_id CROSS JOIN config cfg;
