-- Run from the repository root with
-- sqlite3 -readonly -header -column data/import.sqlite < tools/archive/archive_queries.sql

SELECT profile, path, kind, blocks, declared_rows, rows_read
FROM archive_inventory ORDER BY profile, path;

SELECT f.profile, m.logged_at, m.message, f.path
FROM messages m JOIN files f ON f.id=m.file_id ORDER BY m.logged_at LIMIT 20;

-- A textual marker only indicates a candidate. It does not validate any bytes.
SELECT f.profile, f.path, m.line_no, m.logged_at, substr(m.message, 1, 120) AS preview
FROM messages m JOIN files f ON f.id=m.file_id
WHERE m.message LIKE '! %AA %' OR m.message LIKE 'CRC1?(%' OR m.message LIKE 'CRC2(%'
   OR m.message LIKE '%ОТЛАДКА РАСХОДА!%' OR m.message LIKE '%ОТЛАДКА!%'
ORDER BY f.profile, f.path, m.line_no LIMIT 25;

SELECT profile, state_time, channel, label, ROUND(raw_value, 4) AS saved_level, confidence
FROM cached_values WHERE channel='D3' ORDER BY profile;

SELECT f.profile, COUNT(*) AS cached_starts, MIN(p.started_at) AS earliest,
       MAX(p.started_at) AS latest
FROM pri_filters p JOIN files f ON f.id=p.file_id GROUP BY f.profile ORDER BY f.profile;

-- The next result is empty until a populated monthly table is imported.
SELECT profile, object_no, r.kind, archive_date, COUNT(*) AS n
FROM records r JOIN files f ON f.id=r.file_id
GROUP BY profile, object_no, r.kind, archive_date ORDER BY archive_date, profile, object_no, r.kind;

SELECT f.profile, a.configured_path, f.path FROM archive_paths a JOIN files f ON f.id=a.file_id
WHERE a.configured_path IS NOT NULL ORDER BY f.profile, f.path;
