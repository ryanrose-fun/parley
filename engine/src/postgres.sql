CREATE SCHEMA IF NOT EXISTS parley;
SET search_path TO parley,pg_catalog;
CREATE TABLE IF NOT EXISTS principals (
 id text PRIMARY KEY, owner text NOT NULL, role text NOT NULL CHECK(role IN ('operator','owner','agent')),
 digest bytea UNIQUE, policy text, balance bigint NOT NULL DEFAULT 0 CHECK(balance>=0)
);
CREATE TABLE IF NOT EXISTS agreements(id text PRIMARY KEY,record text NOT NULL);
CREATE TABLE IF NOT EXISTS log(seq bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,at bigint NOT NULL,actor text NOT NULL,target text NOT NULL,action text NOT NULL,details text NOT NULL);
CREATE TABLE IF NOT EXISTS spend(deal text PRIMARY KEY REFERENCES agreements(id),agent text NOT NULL REFERENCES principals(id),at bigint NOT NULL,amount bigint NOT NULL CHECK(amount>0));
CREATE INDEX IF NOT EXISTS spending ON spend(agent,at);
CREATE INDEX IF NOT EXISTS audit_target ON log(target,seq);
CREATE INDEX IF NOT EXISTS dispute_due ON log(at,seq) WHERE action='disputed';
CREATE TABLE IF NOT EXISTS journal(seq bigint PRIMARY KEY REFERENCES log(seq),debit text NOT NULL,credit text NOT NULL,pence bigint NOT NULL CHECK(pence>0), CHECK(debit<>credit));
CREATE INDEX IF NOT EXISTS debits ON journal(debit,seq);
CREATE INDEX IF NOT EXISTS credits ON journal(credit,seq);
CREATE OR REPLACE VIEW expected_postings AS
 SELECT seq,'asset:sandbox' AS debit,'owner:'||target AS credit,
 (details::jsonb->>'initial_pence')::bigint AS pence FROM log
 WHERE action='created' AND details::jsonb->>'role'='owner' AND (details::jsonb->>'initial_pence')::bigint>0
 UNION ALL
 SELECT l.seq,
 CASE WHEN l.action='funded' THEN 'owner:'||(a.record::jsonb->>'buyer_owner') ELSE 'escrow:'||a.id END,
 CASE WHEN l.action='funded' THEN 'escrow:'||a.id
 WHEN l.action='platform_fee' THEN 'owner:platform'
 WHEN l.action IN ('released','resolve_release') THEN 'owner:'||(a.record::jsonb->>'seller_owner')
 ELSE 'owner:'||(a.record::jsonb->>'buyer_owner') END,
 CASE WHEN l.action='platform_fee' THEN coalesce((a.record::jsonb#>>'{terms,fee_pence}')::bigint,0)
 WHEN l.action IN ('released','resolve_release') THEN (a.record::jsonb#>>'{terms,amount_pence}')::bigint-coalesce((a.record::jsonb#>>'{terms,fee_pence}')::bigint,0)
 ELSE (a.record::jsonb#>>'{terms,amount_pence}')::bigint END
 FROM log l JOIN agreements a ON a.id=l.target
 WHERE l.action IN ('platform_fee','funded','released','refunded','resolve_release','resolve_refund')
 OR (l.action='expired' AND EXISTS(SELECT 1 FROM log f WHERE f.target=l.target AND f.action='funded' AND f.seq<l.seq));
CREATE OR REPLACE VIEW legs AS
 SELECT seq,debit AS account,-pence AS movement FROM journal
 UNION ALL SELECT seq,credit,pence FROM journal;
CREATE OR REPLACE VIEW expected_balances AS
 SELECT 'owner:'||id AS account,balance AS amount FROM principals WHERE role='owner'
 UNION ALL SELECT 'escrow:'||id,
 CASE WHEN record::jsonb#>>'{events,-1,action}' IN ('funded','submitted','disputed')
 THEN (record::jsonb#>>'{terms,amount_pence}')::bigint ELSE 0 END FROM agreements
 UNION ALL SELECT 'asset:sandbox',-coalesce(sum((details::jsonb->>'initial_pence')::bigint),0)::bigint
 FROM log WHERE action='created' AND details::jsonb->>'role'='owner';
CREATE OR REPLACE FUNCTION book() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 INSERT INTO parley.journal SELECT * FROM parley.expected_postings WHERE seq=NEW.seq;
 RETURN NEW;
END $$;
CREATE OR REPLACE FUNCTION immutable() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN RAISE EXCEPTION 'immutable audit'; END $$;
CREATE OR REPLACE TRIGGER log_freeze BEFORE UPDATE OR DELETE OR TRUNCATE ON log FOR EACH STATEMENT EXECUTE FUNCTION immutable();
CREATE OR REPLACE TRIGGER journal_freeze BEFORE UPDATE OR DELETE OR TRUNCATE ON journal FOR EACH STATEMENT EXECUTE FUNCTION immutable();
CREATE OR REPLACE TRIGGER post AFTER INSERT ON log FOR EACH ROW EXECUTE FUNCTION book();
CREATE OR REPLACE VIEW party_records AS SELECT id,record,record::jsonb->>'buyer_owner' AS buyer,record::jsonb->>'seller_owner' AS seller FROM agreements;
