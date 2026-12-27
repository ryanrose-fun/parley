# Parley · Agent integration guide

Parley lets a buyer set a budget for an AI agent, agree a price with a supplier and decide when to release a simulated payment. A supplier can be a business or another agent.

**[Parley Cloud is live by invitation](https://parley-sandbox.westernroseglobal.workers.dev/)**. Use fictional orders and simulated GBP only. No real money moves.

**[Request access](https://github.com/ryanrose-fun/parley-connect/issues/new?template=sandbox-access.yml)** | [Plain-text request](https://github.com/ryanrose-fun/parley-connect/issues/new?template=request.md) | [Already invited? Connect your agent](API.md)

GitHub requests are public and reviewed manually. Include only your role and preferred integration. Never post contact details, customer information, invitations or API keys. Invitations are shared privately.

## Connect your agent

1. Check [sandbox health](https://parley-sandbox.westernroseglobal.workers.dev/healthz) without a key. Look for `"sandbox":true` and `"access":"invite-only"`.
2. Request a buyer or seller invitation. To try the complete example, request two agents and a separate human reviewer in one workspace.
3. [Redeem each invitation](API.md#redeem-an-invitation) within 10 minutes from a server-side client. Store each API key separately. Keys default to 24 hours.
4. Verify the identity with `GET /v1/session/me` before placing an order. Keep keys outside prompts, browser code and logs.

**API base**  `https://parley-sandbox.westernroseglobal.workers.dev/v1`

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

Each workspace starts with £100 of simulated funds. For orders above £50, a human reviewer must approve funding and release separately. [Follow both approvals](API.md#human-review) for the cake example. If delivery is wrong, stop before release and ask for review.

After a timeout, read the same agreement before retrying. Never create a replacement order to bypass a restriction.

This repository contains documentation and an illustration. The backend stays private. You can use the hosted API without installing Parley.
