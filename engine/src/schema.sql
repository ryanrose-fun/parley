PRAGMA journal_mode=WAL;
CREATE TABLE IF NOT EXISTS principals(
 id TEXT PRIMARY KEY, owner TEXT NOT NULL, role TEXT NOT NULL,
 digest BLOB UNIQUE, policy TEXT, balance INTEGER NOT NULL DEFAULT 0 CHECK(balance>=0 AND typeof(balance)='integer')
);
CREATE TABLE IF NOT EXISTS agreements(
 id TEXT PRIMARY KEY, record TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS log(
 seq INTEGER PRIMARY KEY, at INTEGER NOT NULL, actor TEXT NOT NULL, target TEXT NOT NULL,
 action TEXT NOT NULL, details TEXT NOT NULL
);
CREATE TRIGGER IF NOT EXISTS immutable_updates BEFORE UPDATE ON log BEGIN SELECT RAISE(ABORT,'append only'); END;
CREATE TRIGGER IF NOT EXISTS immutable_deletes BEFORE DELETE ON log BEGIN SELECT RAISE(ABORT,'append only'); END;
CREATE TABLE IF NOT EXISTS spend(
 deal TEXT PRIMARY KEY, agent TEXT NOT NULL, at INTEGER NOT NULL, amount INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS spending ON spend(agent,at);
CREATE INDEX IF NOT EXISTS audit_target ON log(target,seq);
CREATE INDEX IF NOT EXISTS dispute_due ON log(at,seq) WHERE action='disputed';
CREATE VIEW IF NOT EXISTS party_records AS SELECT id,record,json_extract(record,'$.buyer_owner') AS buyer,json_extract(record,'$.seller_owner') AS seller FROM agreements;
