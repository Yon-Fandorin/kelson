CREATE SCHEMA kelson_message;

CREATE TABLE kelson_message.journal (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    format integer NOT NULL,
    min_reader integer NOT NULL CHECK (min_reader BETWEEN 1 AND format),
    swept bigint NOT NULL DEFAULT 0
);
CREATE UNIQUE INDEX singleton ON kelson_message.journal ((true));
INSERT INTO kelson_message.journal (format, min_reader) VALUES (1, 1);

CREATE TABLE kelson_message.groups (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name text COLLATE "C" NOT NULL UNIQUE CHECK (octet_length(name) <= 1024)
);

CREATE TABLE kelson_message.subscriptions (
    grp bigint NOT NULL REFERENCES kelson_message.groups,
    topic text COLLATE "C" NOT NULL CHECK (octet_length(topic) <= 1024),
    version bigint NOT NULL CHECK (version BETWEEN 0 AND 4294967295),
    kind text COLLATE "C" NOT NULL CHECK (kind IN ('command', 'event')),
    ordered boolean NOT NULL,
    seen bigint NOT NULL,
    PRIMARY KEY (topic, version, grp)
);

CREATE TABLE kelson_message.messages (
    seq bigint GENERATED ALWAYS AS IDENTITY (CACHE 1) PRIMARY KEY,
    id uuid NOT NULL UNIQUE,
    kind text COLLATE "C" NOT NULL CHECK (kind IN ('command', 'event')),
    source text COLLATE "C" NOT NULL,
    topic text COLLATE "C" NOT NULL CHECK (octet_length(topic) <= 1024),
    version bigint NOT NULL CHECK (version BETWEEN 0 AND 4294967295),
    key bytea CHECK (octet_length(key) <= 2048),
    correlation_id uuid NOT NULL,
    causation_id uuid,
    created bigint NOT NULL,
    appended bigint NOT NULL,
    visible bigint,
    expires bigint,
    crc bigint NOT NULL CHECK (crc BETWEEN 0 AND 4294967295),
    body bytea NOT NULL
);
CREATE INDEX original_order ON kelson_message.messages (key, appended DESC) WHERE key IS NOT NULL;
CREATE INDEX replay_events ON kelson_message.messages (topic, version, seq) WHERE kind = 'event';

-- Groups outlive their subscriptions and deliveries. Only pruning an original cascades.
CREATE TABLE kelson_message.deliveries (
    grp bigint NOT NULL,
    seq bigint NOT NULL REFERENCES kelson_message.messages ON DELETE CASCADE,
    kind text COLLATE "C" NOT NULL CHECK (kind IN ('command', 'event')),
    topic text COLLATE "C" NOT NULL CHECK (octet_length(topic) <= 1024),
    version bigint NOT NULL CHECK (version BETWEEN 0 AND 4294967295),
    key bytea CHECK (octet_length(key) <= 2048),
    head boolean NOT NULL DEFAULT false,
    pinned boolean NOT NULL DEFAULT false,
    ord bigint NOT NULL,
    ready bigint NOT NULL,
    expires bigint,
    run bigint NOT NULL DEFAULT 0 CHECK (run >= 0),
    lease_until timestamptz,
    cancel boolean NOT NULL DEFAULT false,
    attempt bigint NOT NULL DEFAULT 1 CHECK (attempt BETWEEN 1 AND 4294967295),
    state text COLLATE "C" NOT NULL DEFAULT 'pending' CHECK (state IN (
        'pending', 'done', 'failed', 'snoozed', 'expired', 'cancelled', 'dead', 'blocked', 'discarded'
    )),
    stops bigint NOT NULL DEFAULT 0 CHECK (stops BETWEEN 0 AND 4294967295),
    finished bigint,
    PRIMARY KEY (grp, seq)
);
CREATE UNIQUE INDEX one_head ON kelson_message.deliveries (grp, key) WHERE head AND key IS NOT NULL;
CREATE INDEX successors ON kelson_message.deliveries (grp, key, ord, seq)
    WHERE finished IS NULL AND key IS NOT NULL;
CREATE INDEX available ON kelson_message.deliveries (grp, kind, topic, version, ready, seq)
    WHERE head AND finished IS NULL AND lease_until IS NULL AND state <> 'blocked';
CREATE INDEX deadlines ON kelson_message.deliveries (expires)
    WHERE expires IS NOT NULL AND finished IS NULL AND lease_until IS NULL AND state <> 'blocked';
CREATE INDEX leases ON kelson_message.deliveries (lease_until) WHERE lease_until IS NOT NULL;
CREATE INDEX recipients ON kelson_message.deliveries (seq);
CREATE INDEX unfinished ON kelson_message.deliveries (grp, kind, topic, version) WHERE finished IS NULL;

CREATE TABLE kelson_message.failures (
    grp bigint NOT NULL,
    seq bigint NOT NULL,
    attempt bigint NOT NULL CHECK (attempt BETWEEN 1 AND 4294967295),
    at bigint NOT NULL,
    retry bigint,
    error text NOT NULL,
    PRIMARY KEY (grp, seq, attempt),
    FOREIGN KEY (grp, seq) REFERENCES kelson_message.deliveries ON DELETE CASCADE
);

CREATE TABLE kelson_message.submissions (
    seq bigint PRIMARY KEY REFERENCES kelson_message.messages ON DELETE CASCADE,
    scope text COLLATE "C" NOT NULL,
    key bytea NOT NULL,
    fingerprint bytea,
    UNIQUE (scope, key)
);
