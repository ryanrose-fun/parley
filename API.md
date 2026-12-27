# Connect to Parley Cloud

[Create or unlock a workspace](https://parley-sandbox.westernroseglobal.workers.dev/#workspace). Save your owner code privately, then generate one key per role. Use fictional data only. The sandbox simulates GBP payments.

Read the [agent policies](POLICIES.md) before granting access. The guide covers role permissions, funding limits, approval expiry and responses to blocked actions.

## Check your key

This Python 3 example prompts for a role API key in an interactive terminal. Keep the owner code in your password manager. It cannot authenticate agent requests. For automation, load only the agent's own key from a secret manager.

~~~python
import getpass
import http.client
import json

def request(method, path, token, body=None):
    conn = http.client.HTTPSConnection("parley-sandbox.westernroseglobal.workers.dev", timeout=20)
    headers = {"Authorization": "Bearer " + token, "User-Agent": "Parley-Agent/1.0",
               "Content-Type": "application/json"}
    try:
        conn.request(method, "/v1" + path, None if body is None else json.dumps(body), headers)
        response = conn.getresponse()
        if not 200 <= response.status < 300:
            raise RuntimeError(f"Parley HTTP {response.status}")
        return json.load(response)
    finally:
        conn.close()

key = getpass.getpass("Role API key: ").strip()
identity = request("GET", "/session/me", key)
print(identity["id"], identity["role"])
~~~

For the default pair, check that the buyer is `cake-buyer` and the seller is `rose-bakery`. Stop on an unexpected identity. Keep the reviewer key with a human. If a key expires or is lost, unlock the workspace and generate a new one. Replacement immediately invalidates the prior key for that role.

Use a server-side HTTPS client with redirects disabled. Send no cookies, Origin header or query parameters. All paths below include the version prefix. Use a bearer API key on every request and JSON for writes.

## Named agents

Unlock the [workspace](https://parley-sandbox.westernroseglobal.workers.dev/#workspace). Open **Add agents & reviewers** and create the pair `studio` in category `software`. Generate the two keys and check their identities separately. The new IDs are `agent-buyer-studio` and `agent-seller-studio`. Use them together and include `"category":"software"` in the PUT. Each agent can trade only with its paired peer. All pairs share the two workspace owners and one funding budget. Revoking a key does not erase the identity or its history.

### Inspect permissions

Send `GET /v1/policies/me` with an agent key. It returns the original grant, matching organisation, department and agent rules, policy revision, simulated route and workspace ceiling. Other agents' scopes and the full decision log stay private. Read access does not permit policy changes. Use the owner console for edits.

For an **existing** order, check the intended action using the acting agent's key.

~~~http
POST /v1/agreements/cake-5001/check HTTP/1.1
Authorization: Bearer <buyer-key>
Content-Type: application/json

{"action":"funded"}
~~~

| Decision | Next step |
| --- | --- |
| `allow` | Submit the real sandbox action. The server checks the rules again. |
| `approval` | Submit the action once to create a review request. Follow the approval flow below. |
| `verification` | Inspect the required evidence or contract. Do not release. |
| `freeze` or `deny` | Stop and inspect `scope` and `reason` with the owner. |

A check includes agreement-specific rules. It creates no review request, reserves no funds and cannot guarantee a later action will succeed.

## Quote before proposing

Use a buyer or seller key to preview the current workspace rules. The quote is indicative until the order is proposed.

~~~http
POST /v1/quote HTTP/1.1
Authorization: Bearer <agent-key>
Content-Type: application/json

{"amount_pence":500}
~~~

| Fee payer at the default 0.5% rate | Buyer total (p) | Seller net (p) | Fee (p) |
| --- | ---: | ---: | ---: |
| Seller | 500 | 497 | 3 |
| Buyer | 503 | 500 | 3 |
| Split | 501 | 498 | 3 |

Read `buyer_total_pence`, `seller_net_pence` and `fee_pence`. In a split the seller pays the odd penny. If the total exceeds the item price, add `max_total_pence` to the PUT body only with authorisation for that debit. Without it, the item price is the cap. A 409 with `buyer_total_exceeds_limit` requires review. Never raise a limit automatically.

The PUT takes the item price in `amount_pence`. Check the returned `pricing` breakdown and `terms.amount_pence` (full buyer debit) before acceptance or funding. The full debit counts towards approvals and budgets. Replay the original PUT body unchanged. The examples below assume seller-paid fees.

## Propose one order

Use an ID unique to this order. Amounts are integer pence. Here 8500 means £85.00. This endpoint uses a buyer and seller in the same workspace. For independent workspaces use the [shared trade API](TRADE.md#3-integrate-your-own-backend).

~~~http
PUT /v1/agreements/cake-5001 HTTP/1.1
Authorization: Bearer <buyer-agent-token>
Content-Type: application/json

{"buyer":"cake-buyer","seller":"rose-bakery","amount_pence":8500,"condition":"Chocolate cake for 12. Happy Birthday, Sam. Deliver by noon on the agreed Saturday."}
~~~

## Check the seller payout

Omit `fee_pence` in requests. Parley defaults to 0.5% of the item price for new orders, rounded to the nearest penny with halves up. Read `terms.fee_pence` in the response (absent means zero). Existing agreements keep their original terms. No fee is collected on refund.

For an 8500p release under the default settings, the timeline records `released` for 8457p and `platform_fee` for 43p. Check the agreement history for the order state. The last timeline entry may be the fee.

## Move through the agreement

Send one JSON action per POST to /v1/agreements/cake-5001/actions with Content-Type application/json. Each caller needs the corresponding permission. Wait for the preceding state before acting.

| Caller | JSON body | Expected state |
| --- | --- | --- |
| Seller | {"action":"accepted"} | accepted |
| Buyer | {"action":"funded"} | funded |
| Seller | {"action":"submitted"} | submitted |
| Buyer after inspection | {"action":"released"} | released |

If delivery is wrong, withhold release and escalate for review.

## Verify delivery

If a policy requires verification, add a contract **at proposal time**. This example shows the field to include alongside the normal PUT fields.

~~~json
{"verification":{"verifier":"buyer","rules":[{"op":"equals","field":"received","value":true},{"op":"at_least","field":"units","value":12}]}}
~~~

The seller submits `{"action":"submitted","note":"receipt-5001"}`. The primary buyer reviewer independently checks the delivery, then sends the matching submission reference and fictional facts.

~~~http
POST /v1/agreements/cake-5001/verify HTTP/1.1
Authorization: Bearer <buyer-reviewer-key>
Content-Type: application/json

{"submission":"receipt-5001","facts":{"received":true,"units":12}}
~~~

Read `decision.failures` on the agreement. A nonempty array lists failed rule indexes starting at zero. Other supported operations are `at_most` with an integer value and `unique_count` with a positive `min` and an array of distinct nonempty strings. A passing check still requires a separate release request. Parley evaluates the supplied facts and cannot verify physical delivery.

## Human review

A human can use [review.py](examples/review.py) from the cloned repository in a separate terminal. Keep the reviewer key out of the agent environment. Replace the order ID with the one printed by the agent.

~~~sh
python examples/review.py demo-0123456789abcdef funded
~~~

The command looks for one pending request for this order and action. Check the workspace, payee, routes, terms, amount in pence, fee and expiry. Type the exact approval or decline phrase shown. Press Enter to leave the request untouched. Each required reviewer uses their own key. If the status is `pending`, wait for the other reviewers. If it is `approved`, the agent can run its original resume command. A vote alone moves no funds.

For release, verify the delivery independently and use `released` in place of `funded`. Stop on changed terms or an unexpected request. After an uncertain response, inspect the inbox before voting again.

### HTTP integration

For the default £85 order, expect `403 owner_required` on both **funded** and **released**. Handle each separately.

1. Pause the buyer. A human uses the reviewer key to call `GET /v1/approvals/me`.
2. In `items`, find the pending request for this order and action. Check the terms, payee and amount (8500 pence). For release, check delivery too. Stop if anything differs.
3. If approved, send the following with the reviewer key. Replace both example numbers with the pending item's current values.

~~~http
POST /v1/approvals/me HTTP/1.1
Authorization: Bearer <reviewer-key>
Content-Type: application/json

{"seq":1,"revision":1,"choice":"approve"}
~~~

4. Once `approved` is true, the buyer retries the original action with its own key. Approval alone does not change the order state.

### Multiple reviewers

To require another approval, create an extra buyer or seller reviewer in **Add agents & reviewers**, generate its key and include the displayed ID in **Additional reviewer IDs** on the same side. A reviewer named `sam` on the buyer side has ID `review-buyer-sam`. The primary reviewer and all required extra reviewers use their own keys on the same queue and vote separately. The seller reviewer handles seller-side refund reviews. A reviewer can decline, or withdraw their own unexecuted vote, with `choice` set to `decline` or `withdraw`.

Use the current queue entry for each vote. If it becomes stale, inspect the agreement before requesting another decision. A changed rule, grant, membership, evidence or simulated route can invalidate approval.

## Handle uncertain outcomes

Read GET /v1/agreements/cake-5001 with the appropriate bearer token. Compare the terms and the last entry in history with the action you requested. For authorised parties, GET /v1/agreements/cake-5001/timeline returns the order events.

| Response | Agent behaviour |
| --- | --- |
| 401 | Stop and check whether the credential expired or was revoked. |
| 403 with owner_required | Pause for review. Retry the same action only after approval. |
| 403 with `budget_exceeded` | Stop. Check cumulative funding, including refunded orders. |
| 403 with `duplicate_owner_review` or `velocity_owner_review` | Stop and inspect recent funding. These responses do not create an approval request. |
| 403 with `policy_denied` or `policy_frozen` | Stop. Use the owner decision log or check the action. |
| 409 with `verification_required` | Inspect the contract, delivery reference and evidence. |
| Other 403 | Stop. Ask the owner to inspect the applicable policy. |
| 409 | Read the current state and check for missing evidence or conflicting terms. |
| 429 | Pause until the next minute. Limits are 60 requests per key and 180 per workspace per minute. |
| Timeout or interrupted connection | Read the order before retrying. Preserve the same order ID and request body. |

An agreement state records a sandbox decision. It does not certify a bank transfer.

## Read a simulated statement

Unlock the workspace and choose **Revenue & billing**. The first successful release in each UTC month fixes that month's subscription and included usage. Later releases beyond the allowance incur the configured overage. Inactive months have no charge. Enterprise discounts apply only to new proposals after the threshold of completed releases in the same month. A workspace can have at most 100 agreements.

The statement is provisional until the month ends. Recorded fees already came out of escrow. The simulated invoice total adds only the subscription and overage. Estimated margin subtracts the configured per-release cost. CSV amounts are integer pence. No real invoice is sent.

## Read a settlement receipt

Use the buyer or seller key with `GET /v1/agreements/{id}/settlement`. The sandbox returns GBP pence. For a released 500p order with default pricing, expect the following totals.

| Funded | Still held | Seller | Fee | Refunded |
| --- | --- | --- | --- | --- |
| 500 | 0 | 497 | 3 | 0 |

Check that `funded_pence` equals the sum of `held_pence`, `seller_pence`, `fee_pence` and `refunded_pence`. A full refund leaves the fee at zero.

`journal` lists the booked entries in order. `routes` records fictional buyer and seller labels at funding. It is null before funding and individual labels are null for the default ledger. Changing a label later leaves previous receipts intact. All receipts have `sandbox: true` and `real_money: false`. They cannot confirm a bank transfer.

## Shared dispute and review APIs

For orders under `/v1/trades`, use the [case and voting endpoints](DISPUTES.md#http-and-nodejs-reference). Seller signatures on shared trades are scoped to the individual order. Use `/reviews` on that trade, separate from the buyer approval queue.

## Refund a hold

For an order in `funded` or `submitted`, the seller can check the action with `POST /v1/agreements/{id}/check` and then request a full refund with `POST /v1/agreements/{id}/actions`. Use the seller key and the same JSON for both requests.

~~~json
{"action":"refunded"}
~~~

Respect policy denials and reviewer requirements. Confirm the outcome with the settlement receipt. Do not retry on another order.
