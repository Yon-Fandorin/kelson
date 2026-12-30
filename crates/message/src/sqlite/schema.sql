CREATE TABLE journal (
    commits INTEGER NOT NULL,
    appended INTEGER NOT NULL,
    swept INTEGER NOT NULL
) STRICT;
INSERT INTO journal VALUES (0, 0, 0);

-- AUTOINCREMENT keeps issued sequence numbers unique even after pruning the entire journal.
CREATE TABLE messages (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    id BLOB NOT NULL UNIQUE,
    kind TEXT NOT NULL,
    source TEXT NOT NULL,
    topic TEXT NOT NULL,
    version INTEGER NOT NULL,
    key TEXT,
    correlation_id BLOB NOT NULL,
    causation_id BLOB,
    created INTEGER NOT NULL,
    appended INTEGER NOT NULL,
    visible INTEGER,
    expires INTEGER,
    crc INTEGER NOT NULL,
    body BLOB NOT NULL
) STRICT;

CREATE TABLE groups (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE
) STRICT;

CREATE TABLE subscriptions (
    grp INTEGER NOT NULL REFERENCES groups,
    topic TEXT NOT NULL,
    version INTEGER NOT NULL,
    kind TEXT NOT NULL,
    ordered INTEGER NOT NULL,
    seen INTEGER NOT NULL,
    PRIMARY KEY (topic, version, grp)
) STRICT, WITHOUT ROWID;

-- Only ordered deliveries copy the key. A blocked failure keeps its head until released.
CREATE TABLE deliveries (
    grp INTEGER NOT NULL REFERENCES groups,
    seq INTEGER NOT NULL REFERENCES messages ON DELETE CASCADE,
    topic TEXT NOT NULL,
    version INTEGER NOT NULL,
    key TEXT,
    head INTEGER NOT NULL DEFAULT 0,
    pinned INTEGER NOT NULL DEFAULT 0,
    ord INTEGER NOT NULL,
    ready INTEGER NOT NULL,
    expires INTEGER,
    run INTEGER NOT NULL DEFAULT 0,
    lease INTEGER NOT NULL DEFAULT 0,
    cancel INTEGER NOT NULL DEFAULT 0,
    attempt INTEGER NOT NULL DEFAULT 1,
    state TEXT NOT NULL DEFAULT 'pending',
    stops INTEGER NOT NULL DEFAULT 0,
    finished INTEGER,
    PRIMARY KEY (grp, seq)
) STRICT, WITHOUT ROWID;

CREATE INDEX unfinished ON deliveries(grp, topic, version) WHERE finished IS NULL;
CREATE INDEX recipients ON deliveries(seq);
CREATE UNIQUE INDEX heads ON deliveries(grp, key) WHERE head AND key IS NOT NULL;
CREATE INDEX successors ON deliveries(grp, key, ord, seq)
    WHERE finished IS NULL AND key IS NOT NULL;
CREATE INDEX available ON deliveries(grp, topic, version, ready, seq)
    WHERE head AND NOT lease AND finished IS NULL AND state != 'blocked';
CREATE INDEX deadlines ON deliveries(expires)
    WHERE expires IS NOT NULL AND NOT lease AND finished IS NULL AND state != 'blocked';
CREATE INDEX running ON deliveries(grp, seq) WHERE lease;

CREATE TABLE failures (
    grp INTEGER NOT NULL,
    seq INTEGER NOT NULL,
    attempt INTEGER NOT NULL,
    at INTEGER NOT NULL,
    retry INTEGER,
    error TEXT NOT NULL,
    PRIMARY KEY (grp, seq, attempt),
    FOREIGN KEY (grp, seq) REFERENCES deliveries ON DELETE CASCADE
) STRICT, WITHOUT ROWID;

CREATE TABLE submissions (
    seq INTEGER PRIMARY KEY REFERENCES messages ON DELETE CASCADE,
    scope TEXT NOT NULL,
    key TEXT NOT NULL,
    fingerprint BLOB,
    UNIQUE (scope, key)
) STRICT;
