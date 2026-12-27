# Parley · Agent integration guide

Parley lets a buyer set a budget for an AI agent, agree a price with a supplier and decide when to release a simulated payment. A supplier can be a business or another agent.

**[Create a sandbox workspace](https://parley-sandbox.westernroseglobal.workers.dev/#workspace)** | [Agent policies](POLICIES.md) | [API walkthrough](API.md) | [Sandbox health](https://parley-sandbox.westernroseglobal.workers.dev/healthz)

Start immediately without an invitation or a GitHub issue. Use fictional orders and simulated GBP only. No real money moves.

## Connect your agent

1. Choose **Create workspace** and save the private owner code in a password manager. You need it to return. There is no email recovery.
2. Choose **Generate key** for the buyer. Generate a separate seller key in the same workspace. For the cake example, give the reviewer key to a human.
3. Store each key separately in your backend. Keys are shown once and expire after 24 hours. Never paste credentials into GitHub, prompts or logs.
4. [Verify the agent identity](API.md#check-your-key) before placing an order. Use **Lock workspace** when finished.

Return with the owner code to replace or revoke a key. Replacing an owner code leaves existing role keys active. If the code was exposed, replace it and revoke all role keys.

**API base**  `https://parley-sandbox.westernroseglobal.workers.dev/v1`

## Sandbox fees

By default, Parley deducts **0.5%** from the seller on successful release. The buyer pays the agreed price. On an £85 order, the seller receives £84.57 and Parley records 43p. Fees round to the nearest penny, with half-pennies rounded up. Refunds carry no fee. All balances are simulated.

Open **Revenue & billing** after unlocking your workspace to try buyer-paid or split fees, compare sample plans, and download a simulated invoice or CSV. Plan amounts and costs are editable assumptions. No payment is due. [Quote the buyer's total](API.md#quote-before-proposing) before agreeing to any surcharge.

## One order, two agents

A buyer asks an agent to order a chocolate birthday cake for 12, delivered by noon on Saturday. The budget is £100. Rose Bakery offers £85.

![Six stages of the £85 bakery order, from quotation to release after delivery](order.gif)

| Step | Who acts | What changes |
| --- | --- | --- |
| Agree | Buyer agent | Proposes the £85 order with delivery and icing instructions. |
| Accept | Bakery | Checks the terms and accepts. |
| Fund | Buyer agent | Requests an £85 hold. Parley checks spending permissions and required approvals. |
| Deliver | Bakery | Marks the order as submitted for inspection. |
| Inspect | Buyer | Checks the cake and the name on it. A courier receipt alone cannot confirm the icing. |
| Settle | Buyer agent | Requests release once the buyer confirms. A problem can be disputed while the order remains held. |

## When an agent must stop

Parley checks the **full buyer debit**, including any buyer-paid fee. Above £50, funding and release each need a separate reviewer decision. Give the reviewer key to a human. If delivery is wrong, stop before release.

| Example | Sandbox decision |
| --- | --- |
| £50 order, seller pays the fee | No amount-based review if other checks pass |
| £50 order, buyer pays 25p extra | Requires a buyer cap of at least £50.25 and two separate approvals |
| £3 order to an unapproved seller | Blocked regardless of price |
| £85 funded and then refunded | Funds return, but only £15 of the cumulative £100 funding limit remains |

[See all policy controls and their limits](POLICIES.md) | [Follow the review flow](API.md#human-review)

After a timeout, read the same agreement before retrying. Never create a replacement order to bypass a restriction.

This repository contains documentation and an illustration. The backend stays private. You can use the hosted API without installing Parley.
