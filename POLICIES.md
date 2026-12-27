# Agent policies

[Connect an agent](README.md) | [API walkthrough](API.md) | [Open the sandbox](https://parley-sandbox.westernroseglobal.workers.dev/#workspace)

Parley Cloud checks who is acting, who gets paid, how much the buyer will spend and whether the order is ready for that action. All amounts are simulated GBP. Use fictional orders only.

## What the hosted API enforces

These limits apply to self-service workspace API keys. Call `GET /v1/session/me` from your backend to check the identity, owner, expiry and assigned policy. Amounts in the API are integer pence. The hosted API does not expose a custom policy editor.

| Control | Rule | What the agent should do |
| --- | --- | --- |
| Counterparty | The buyer is `cake-buyer`, the seller is `rose-bakery`, and the category is `general`. Agreements belong to one workspace. | Reject a substituted seller even on a low-value order. |
| Spending | The buyer starts with £100. Per-order, UTC daily, UTC monthly and cumulative funding limits are each £100. | Check the full debit. A new day or key does not reset cumulative spend. |
| Refunds | Refunding returns the hold to the buyer. Previous funding still counts towards spending limits. | Track available funds and remaining spending authority separately. |
| Fees | The default fee is 0.5% on release. A workspace owner can change who pays or model a volume discount. | [Quote first](API.md#quote-before-proposing). Set `max_total_pence` only within the buyer's authorisation. Omitting it caps spending at the item price. |
| Approval | A debit **above £50** requires separate reviewer approval for funding and release. | Stop on `owner_required`. Approval cannot override a hard limit. |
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
2. Use the current request sequence and revision in the [review API](API.md#human-review). The review window lasts 15 minutes from the request. Approval does not start a fresh window.
3. After approval, retry the same action on the same agreement. Parley checks the current decision again. Approval itself moves no funds.
4. If the request expires, is declined or no longer matches, stop and check the current order and review queue. Never reuse a funding decision to release money.

At the default rate, a £50 order with a buyer-paid fee costs £50.25. Without an explicit cap covering 5025p, the proposal fails. With that cap, the buyer still needs review at both funding and release. The cap and the approval serve different purposes.

## What requires human judgement

Submission records a seller's claim. It cannot confirm the cake arrived or that the icing was correct. If the buyer disagrees, withhold release and raise a dispute while eligible. The public API has no dispute-resolution action. After a timeout, read the agreement and timeline before retrying. A fee entry can follow the release event.

## Additional controls in the private Rust engine

The following are examples of configurable policies in the private engine. They are **not self-service Cloud settings**. The examples illustrate possible rules, not defaults.

| Policy family | Example |
| --- | --- |
| Delegation and scope | Allow a research agent to read only. Let a purchasing agent propose orders but require review before funding. Apply organisation, department, agent and agreement limits together. |
| Supplier controls | Require review for a new supplier, restrict approved counterparties or cap exposure to one supplier. |
| Spending and reserves | Limit hourly spending, cap funds held across open agreements or preserve a minimum available balance. |
| Price and fee changes | Escalate a price increase beyond a configured tolerance or reject a fee above a ceiling. |
| Time and expiry | Restrict purchases to selected hours and weekdays, require a deadline or expire a delegation. |
| Delivery and review | Require a minimum inspection period, verification evidence or additional reviewer accounts. |
| Emergency controls | Freeze delegated writes while preserving existing holds. Inspect the decision history before resuming. |

A more specific rule cannot loosen an inherited constraint. These controls govern sandbox actions. They do not verify real-world identity, prove delivery or guarantee recovery of money.
