-- A single journal row represents an inseparable debit/credit pair in GBP pence.
CREATE TABLE IF NOT EXISTS journal(
 seq INTEGER PRIMARY KEY REFERENCES log(seq),
 debit TEXT NOT NULL, credit TEXT NOT NULL,
 pence INTEGER NOT NULL CHECK(typeof(pence)='integer' AND pence>0),
 CHECK(debit<>credit)
);
CREATE INDEX IF NOT EXISTS debits ON journal(debit,seq);
CREATE INDEX IF NOT EXISTS credits ON journal(credit,seq);
CREATE TRIGGER IF NOT EXISTS journal_no_change BEFORE UPDATE ON journal
 BEGIN SELECT RAISE(ABORT,'immutable journal'); END;
CREATE TRIGGER IF NOT EXISTS journal_no_delete BEFORE DELETE ON journal
 BEGIN SELECT RAISE(ABORT,'immutable journal'); END;

CREATE VIEW IF NOT EXISTS expected_postings AS
 SELECT seq,'asset:sandbox' AS debit,'owner:'||target AS credit,
 json_extract(details,'$.initial_pence') AS pence FROM log
 WHERE action='created' AND json_extract(details,'$.role')='owner'
 AND json_extract(details,'$.initial_pence')>0
 UNION ALL
 SELECT l.seq,
 CASE WHEN l.action='funded' THEN 'owner:'||json_extract(a.record,'$.buyer_owner')
 ELSE 'escrow:'||a.id END,
 CASE WHEN l.action='funded' THEN 'escrow:'||a.id
 WHEN l.action='platform_fee' THEN 'owner:platform'
 WHEN l.action IN ('released','resolve_release') THEN 'owner:'||json_extract(a.record,'$.seller_owner')
 ELSE 'owner:'||json_extract(a.record,'$.buyer_owner') END,
 CASE WHEN l.action='platform_fee' THEN coalesce(json_extract(a.record,'$.terms.fee_pence'),0)
 WHEN l.action IN ('released','resolve_release') THEN json_extract(a.record,'$.terms.amount_pence')-coalesce(json_extract(a.record,'$.terms.fee_pence'),0)
 ELSE json_extract(a.record,'$.terms.amount_pence') END
 FROM log l JOIN agreements a ON a.id=l.target
 WHERE l.action IN ('platform_fee','funded','released','refunded','resolve_release','resolve_refund')
 OR (l.action='expired' AND EXISTS(SELECT 1 FROM log f WHERE f.target=l.target AND f.action='funded' AND f.seq<l.seq));

CREATE TRIGGER IF NOT EXISTS book_event AFTER INSERT ON log
 BEGIN
 INSERT INTO journal SELECT * FROM expected_postings WHERE seq=NEW.seq;
 END;
CREATE VIEW IF NOT EXISTS legs AS
 SELECT seq,debit AS account,-pence AS movement FROM journal
 UNION ALL SELECT seq,credit,pence FROM journal;
CREATE VIEW IF NOT EXISTS expected_balances AS
 SELECT 'owner:'||id AS account,balance AS amount FROM principals WHERE role='owner'
 UNION ALL SELECT 'escrow:'||id,
 CASE WHEN json_extract(record,'$.events[#-1].action') IN ('funded','submitted','disputed')
 THEN json_extract(record,'$.terms.amount_pence') ELSE 0 END FROM agreements
 UNION ALL SELECT 'asset:sandbox',-coalesce(sum(json_extract(details,'$.initial_pence')),0)
 FROM log WHERE action='created' AND json_extract(details,'$.role')='owner';
