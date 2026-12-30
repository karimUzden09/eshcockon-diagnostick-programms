-- Fixed dates keep pagination deterministic even at midnight UTC.
INSERT INTO config(id, mode) VALUES (1, 'demo');
INSERT INTO runs(id, profile, pid, started_ms, heartbeat_ms, stopped_ms,
                 state, calibration, interval_ms, timeout_ms)
VALUES (1, 'A', 1, 1750000000000, 1750000144000, 1750000144000, 'stopped', 'test', 1000, 5000),
       (2, 'B', 1, 1750000200000, 1750000344000, 1750000344000, 'stopped', 'test', 1000, 5000),
       (3, 'A', 1, 1750000400000, 1750000412000, 1750000412000, 'stopped', 'test', 1000, 5000);

WITH RECURSIVE ticks(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM ticks WHERE n<144)
INSERT INTO counters(run_id, profile, at_ms, seq, raw, c1, c2, c3, c4, v1, v2, v3, v4)
SELECT id, profile, started_ms + n*interval_ms, n, zeroblob(19), n, n, 0, 0, n, n, 0, 0
FROM runs CROSS JOIN ticks WHERE id != 3 OR n <= 12 ORDER BY id, n;

INSERT INTO samples(run_id, profile, at_ms, seq, raw, r1, r2, r3, r4,
                    d1, d2, d3, d4, d5, d6, d7, d8, d9, washing, overflow)
SELECT run_id, profile, at_ms, seq, zeroblob(CASE profile WHEN 'A' THEN 31 ELSE 29 END),
       1200 + seq, 1500, 0, 0, 3.2, 3.1, 1150, 2.1, 2.9, 3, 2.7, 3.1, NULL, 0, 0
FROM counters WHERE run_id != 3 OR seq NOT IN (5, 10) ORDER BY id;

INSERT INTO events(run_id, profile, at_ms, kind, detail, seq)
SELECT run_id, profile, at_ms, 'crc', 'Ошибка контрольной суммы', seq
FROM counters WHERE run_id = 3 AND seq IN (5, 10);
