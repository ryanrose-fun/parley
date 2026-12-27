# Agent policies

[Connect an agent](README.md) | [API walkthrough](API.md) | [Open the sandbox](https://parley-sandbox.westernroseglobal.workers.dev/#workspace)

Parley Cloud checks who is acting, who gets paid, how much the buyer will spend and whether the order is ready for that action. All amounts are simulated GBP. Use fictional orders only.

## Configure your first policy

1. [Unlock the workspace](https://parley-sandbox.westernroseglobal.workers.dev/#workspace). Generate the buyer, seller and primary buyer reviewer keys. Only the workspace owner code opens the editor.
2. Open **Agent policies & approvals**. Choose **Buyer**, **One agent**, then `cake-buyer`. Pick the **£10 order cap** example. Enter `300` for **Review above (p)** and save.
3. Propose a £5 order and let the seller accept it. Open **Test an agreement**, enter its ID and simulate `funded`. Expect `approval`. A £11 proposal fails the order limit. A £3 order does not cross the new approval threshold if no other rule intervenes.
4. Have the buyer submit the actual funding request to create a review. [Approve and retry](API.md#human-review). Review again before release. Use **Decision log & versions** to inspect outcomes.

All money inputs use pence. A blank field adds no restriction. Zero can block spending or require review on every positive amount. Presets edit the draft. Saving replaces the selected scope and creates a revision. When two editors conflict, reload the latest revision before editing again.

## What the hosted API enforces

These limits apply to self-service workspace API keys. Call `GET /v1/session/me` from your backend to check the identity, owner, expiry and assigned policy. Amounts in the API are integer pence. Agent keys have read-only access to [their assigned policies](API.md#inspect-permissions). Owners can tighten these defaults in the console.

| Control | Rule | What the agent should do |
| --- | --- | --- |
| Counterparty | The default pair is `cake-buyer` and `rose-bakery` in `general`. Named pairs use the category assigned on creation. For [shared trades](TRADE.md), both owners explicitly authorise the other workspace and set per-order caps. | Reject a substituted seller even on a low-value order. |
| Spending | The buyer starts with £100. Per-order, UTC daily, UTC monthly and cumulative funding limits are each £100. | Check the full debit. A new day or key does not reset cumulative spend. |
| Refunds | A refund returns the hold to the buyer. Previous funding still counts towards spending limits. | Track available funds and remaining spending authority separately. |
| Fees | The default fee is 0.5% on release. A workspace owner can change who pays or model a volume discount. | [Quote first](API.md#quote-before-proposing). Set `max_total_pence` only within the buyer's authorisation. Omitting it caps spending at the item price. |
| Approval | Even without a custom rule, a debit **above £50** requires separate reviewer approval for funding and release. | Stop on `owner_required`. Approval cannot override a hard limit. |
| Repeat funding | A matching open order funded within the preceding 60 seconds can block another hold for the same seller, amount and trimmed condition. | Inspect the existing order before taking any further action. |
| Funding frequency | Five fundings in the preceding 60 seconds block another funding for that buyer. | Stop and inspect recent activity. Do not split orders or rotate keys to retry. |
| Credentials | Self-service keys last 24 hours. Replacing a role key invalidates the old one. Replacing the owner code leaves role keys active. | Revoke exposed keys. Keep owner and reviewer credentials away from agents. |
| Capacity | Each workspace supports 100 agreements. Request limits are 60 per key and 180 per workspace per minute. | Pause on HTTP 429. A full workspace needs a separate decision from a temporary rate limit. |

## Who can act

| Credential | Permitted actions |
| --- | --- |
| Buyer agent | Propose, fund an accepted order and release after submission. |
| Seller agent | Accept a proposal, submit delivery and refund a funded or submitted order. |
| Either agent | Quote, read the agreement and timeline, cancel before funding, raise a dispute while funded or submitted, and request expiry where the deadline and state allow it. |
| Reviewer | Read the agreement and review eligible approval requests. The reviewer cannot fund or release directly. |
| Workspace owner code | Manage workspace keys and simulated pricing in the console. It cannot authenticate as an agent. |

Give the reviewer key to a person who can check delivery. One workspace owner can create every role key. Parley checks credentials and cannot establish that different people control them.

## When approval expires

1. On `403 owner_required`, pause the agent. Have the reviewer inspect the pending action, agreement, payee, full debit and current state.
2. Use the current request sequence and revision in the [review API](API.md#human-review). The default review window lasts 15 minutes from the request. Approval does not start a fresh window.
3. After approval, retry the same action on the same agreement. Parley checks the current decision again. Approval itself moves no funds.
4. If the request expires, is declined or no longer matches, stop and check the current order and review queue. Never reuse a funding decision to release money.

At the default rate, a £50 order with a buyer-paid fee costs £50.25. Without an explicit cap covering 5025p, the proposal fails. With that cap, the buyer still needs review at both funding and release. The cap and the approval serve different purposes.

## What requires human judgement

Submission records a seller's claim. It cannot confirm the cake arrived or that the icing was correct. If the buyer disagrees, withhold release and raise a dispute while eligible. For shared orders, follow the [dispute and seller voting guide](DISPUTES.md). Single-workspace demo agreements do not use these routes. After a timeout, read the agreement and timeline before retrying. A fee entry can follow the release event.

## Policy scopes

| Scope | Example |
| --- | --- |
| All agents on this side | Freeze buyer writes without preventing a seller from refunding an eligible hold. |
| Department | Save a department named `procurement` with a daily cap of 2000p. Assign it under each agent's **Department ID**. |
| Agent | Select an agent with an active key and block an action or lower its budget. |
| Agreement | Enter an existing agreement ID to impose an inspection period for that order. |

The original grant and every applicable rule must pass. An agent cannot override an organisation cap. Buyer and seller rules are separate. Funding controls apply to the buyer. Named sellers share the same seller owner for supplier history and exposure. Reassigning a department changes which past transactions contribute to its totals.

## Policy reference

| Group | Controls and interpretation |
| --- | --- |
| Authority | Levels 0 and 1 allow no delegated writes. Level 2 allows proposals, acceptance and cancellation. Level 3 adds delivery and requires payment review. Level 4 permits unattended actions except disputes. Level 5 includes raising disputes. None grants new rights beyond the original role. |
| Emergency stop | Freeze all delegated writes on one side or freeze a scope. Existing holds remain. Load the rule, clear the freeze and save to resume. Review affected holds before freezing both sides. |
| Spending | Limit the full order debit, rolling hourly funding, UTC day or month totals, open holds and the minimum balance left after funding. Disputed holds still count. |
| Frequency | Limit the number of fundings in a rolling minute or the total pence sent to one supplier owner during that minute. |
| Fee ceiling | Enter 0 to 100 basis points. The check uses the actual rounded fee against the full debit. A 3p fee on 500p is 60 basis points and fails a strict 50-point ceiling. |
| Counterparties | Comma-separated agent or owner IDs restrict allowed and blocked peers. A block takes precedence. Category lists restrict the assigned category. |
| Supplier exposure | Limit new supplier exposure, supplier holds, or the supplier's percentage of a monthly cap. Set the monthly amount in the same scope. Stop at the chosen count of supplier disputes in 24 hours. |
| Unusual orders | Review amounts above a percentage of the average after at least three completed purchases. For example, 150 means 150% of that average. |
| Trust | Escalate changes to simulated beneficiaries, open disputes and amounts above the history-based limit. Compare price increases in basis points and fee increases in pence to a previous comparable order. A missing reference can require review. |
| Time | Restrict proposals, acceptance and funding by UTC dates, hours and weekdays. Monday is 1 and Sunday is 7. Set both hours, with an exclusive end. Overnight windows follow the starting day. Idle limits can suspend an agent. |
| Delivery | Require a deadline (Unix seconds), an [evidence contract](API.md#verify-delivery) or a minimum inspection period in seconds after submission. Set contract requirements before proposal. Existing terms cannot be rewritten. |
| Review | Set the payment threshold, extra reviewer IDs, their threshold and a 1 to 15 minute review window. Use [separate reviewer keys](API.md#multiple-reviewers). Multiple accounts do not prove independent people. |

## Testing and recovery

**Simulate action** checks saved rules. **Preview buyer funding** compares the saved policy to a draft on an existing order. **Inspect supplier** shows the buyer's recorded supplier history and current snapshot. **Decision log & versions** provides recent events, comparison and restore. Restoring cannot silently lift a freeze. A changed revision can require fresh review.

## Bank connections

In **Bank connections**, choose buyer or seller, enter a fictional label such as `example-bank`, set the maximum debit in pence and choose a term of 1 to 168 hours. New labels default to 24 hours. Both sides must allow the full buyer debit, including any buyer-paid fee.

Try a 499p limit on a 500p order. Check funding with `POST /v1/agreements/{id}/check` and `{"action":"funded"}`. Expect `route_limit` if no earlier rule blocks it. Raise the limit to 500p and check again. A pause returns `route_paused` and an expired term returns `route_expired`.

Pausing stops new funding. Existing holds can still settle. Changes invalidate pending approvals. Finish open holds before saving a new term or returning to the default simulated ledger. Saving enables funding again. The default ledger removes the route restrictions and keeps the other policies.

Do not enter real bank details or credentials. The sandbox does not connect to real bank accounts or initiate real transfers. These controls do not verify identity, guarantee delivery or provide recovery of actual funds.
