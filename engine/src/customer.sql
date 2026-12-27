CREATE TABLE IF NOT EXISTS customers (
 id TEXT PRIMARY KEY REFERENCES principals(id), name TEXT NOT NULL,
 kind TEXT NOT NULL CHECK(kind IN ('personal','business'))
);
CREATE TABLE IF NOT EXISTS teammates (
 org TEXT NOT NULL REFERENCES customers(id), member TEXT NOT NULL REFERENCES customers(id),
 access TEXT NOT NULL CHECK(access IN ('viewer','trader')), PRIMARY KEY(org,member)
);
CREATE TABLE IF NOT EXISTS inbox_reads (
 org TEXT NOT NULL, member TEXT NOT NULL, through_seq BIGINT NOT NULL, PRIMARY KEY(org,member)
);
