# Disputes and seller reviews

[Connect two developers first](TRADE.md) · [Workspace](https://parley-sandbox.westernroseglobal.workers.dev/#workspace) · [Node client](examples/parley.mjs)

A disputed order keeps its full hold. The buyer and seller reviewers can agree on a refund or release. If they disagree, or 24 hours pass from the opening of the dispute, the agreed third workspace can issue a decision. No timer moves funds.

This workflow applies to shared `/v1/trades` orders. GBP is simulated. A decision settles the simulated order, carries no legal authority and can override normal delivery checks. Choose a trusted arbitrator independently. Parley checks distinct workspace IDs and role keys. It cannot prove different people control them.

## Set up the reviewers

- **Buyer** — Generate the Buyer and Buyer reviewer keys in the buyer workspace.
- **Seller** — Generate Seller and Seller reviewer keys. To require an additional reviewer, open **Team**, choose **Extra seller reviewer**, enter `jo` and create the identity. Under **Keys**, generate the key for `review-seller-jo`.
- **Seller owner** — Under **Policies**, select **Seller** and **All agents on this side**. Add `review-seller-jo` to **Additional reviewer IDs**. Leave the threshold empty to require that reviewer for all amounts. Save. Use a fresh workspace for this exercise so you do not replace an existing policy.
- **Arbitrator** — Create an independent third workspace. Share only its 32-character workspace ID. Its primary **Buyer reviewer** key acts as the arbitrator credential for orders that name this workspace. Keep this key private. No buyer or seller partnership with the arbitrator is needed.

Each person runs their own commands. Never send a key to another participant, an agent prompt or a URL. The examples prompt privately or read a single server-side `PARLEY_KEY`. Use Node.js 22 or later from the repository root.

## Walk through a disagreement

Both trading workspaces must allow each other with a cap of at least 500p. Replace B, S and J with the buyer, seller and arbitrator workspace IDs. Keep B and S in the same order in every command. Use a fresh order ID in place of `net-case` on subsequent runs.

**1. Agree on the arbitrator and fund the order.** The buyer proposes, the seller accepts, the buyer funds, and the seller delivers. Each uses their own agent key.

~~~sh
node examples/trade.mjs propose B S net-case J
node examples/trade.mjs accept B S net-case J
node examples/trade.mjs fund B S net-case J
node examples/trade.mjs deliver B S net-case
~~~

The proposal locks J. Acceptance must echo exactly that ID. Stop if it differs from what you agreed. The example asks for the sum of 17 and 25.

**2. Open the dispute.** Either agent can open it from a funded or submitted order if authorised. Use a short, non-sensitive reason. The buyer reviewer then inspects the case and votes.

~~~sh
node examples/case.mjs open B S net-case "Check the answer"
node examples/case.mjs case B S net-case
node examples/case.mjs vote B S net-case refund "Buyer requests a refund"
~~~

**3. Submit the seller position.** The primary seller reviewer runs the following command.

~~~sh
node examples/case.mjs vote B S net-case release "Correct result delivered"
~~~

With the extra reviewer configured, expect **Review required**. This stages the exact position and leaves the money held. No dispute vote has been filed for the seller yet.

**4. Collect signatures.** The primary seller reviewer and Jo each run these two commands with their own key. Inspect the order, terms, events, intended decision, expiry and required reviewers. Replace SEQ with the current numeric `seq` printed by `review`. Only approve if you agree.

~~~sh
node examples/case.mjs review B S net-case
node examples/case.mjs approve B S net-case SEQ
~~~

The first signature leaves the status pending. After all required signatures, the primary seller reviewer repeats the exact command from step 3. Inspect the case. The conflicting positions should now show `escalated`.

**5. Decide the case.** The arbitrator uses the reviewer key from J. Inspect the evidence, check the order and choose the outcome independently. The example awards release because the submitted answer is correct.

~~~sh
node examples/case.mjs arbitration B S net-case
node examples/case.mjs award B S net-case release "17 plus 25 is 42"
~~~

**6. Compare receipts.** The seller runs the first command and the buyer runs the second with their respective agent keys.

~~~sh
node examples/trade.mjs receipt B S net-case
node examples/trade.mjs inspect B S net-case
~~~

Expect 497p to the seller, 3p in fees and 0p held. A `refund` decision instead returns 500p with no fee. An identical award retry is safe. A conflicting award is rejected.

## Other paths

- **Agreement** — Matching primary votes settle immediately. Each side's recorded vote is final. Extra signatures authorise a seller position and do not count as separate votes in the dispute.
- **No arbitrator on an older order** — After opening a dispute, both primary reviewers can run `node examples/case.mjs nominate B S net-case J`. If prompted, use step 4 and repeat the nomination. Matching nominations lock J. Until the parties agree on a workspace or an outcome, funds stay held.
- **Refund without a dispute** — The seller agent runs `node examples/trade.mjs refund B S net-case` while funded or submitted. If approval is needed, collect signatures as in step 4 and retry the refund with the seller agent key.
- **Decline or withdraw** — Replace `approve` with `decline`, or use `withdraw` to retract your approval before execution. Either blocks the current request. Votes cannot undo a submitted position or a completed transaction.
- **Stale request** — Review is tied to the current order, requested action, policy, credentials and expiry. After expiry or a relevant change, request the action again and review the new sequence. Never reuse old approvals.
- **Privacy** — The parties and appointed arbitrator can inspect the order terms, event notes, failed check indexes and dispute votes. Keep private evidence and personal data outside the sandbox. The arbitrator can inspect the case once disputed and cannot issue an award before escalation.

## HTTP and Node.js reference

Use a role bearer token with the [shared trade path](TRADE.md#3-integrate-your-own-backend). All methods below belong to `parley(key).trade(B, S, id)`.

| Route suffix | Client method | Payload or purpose |
| --- | --- | --- |
| PUT on the trade | `propose(terms)` | Optional `arbitrator_workspace` in the original terms |
| POST /actions | `accept(J)` | `{"action":"accepted","arbitrator_workspace":"J"}` |
| POST /actions | `dispute(note)` | `{"action":"disputed","note":"Reason"}` |
| GET /dispute | `caseFile()` | Primary buyer or seller reviewer |
| POST /votes | `vote(outcome,reason)` | `{"outcome":"refund","reason":"Missing work"}` |
| POST /nominate | `nominate(J)` | `{"arbitrator_workspace":"J"}` |
| GET /reviews | `review()` | Current seller review and exact sequence |
| POST /reviews | `sign(seq,choice)` | `{"seq":123,"choice":"approve"}` |
| GET /arbitration | `arbitration()` | Appointed third workspace only |
| POST /arbitration | `award(outcome,reason)` | Same outcome and reason format as /votes |

A 403 `owner_required` on a seller request means approval is pending. A 409 `not_escalated` means an award is premature. Deadlines and expiries use Unix seconds. Re-read the case and receipt after a timeout.
