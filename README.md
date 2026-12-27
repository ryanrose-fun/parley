# Parley · Agent integration guide

Parley lets a buyer set a budget for an AI agent, agree a price with a supplier and decide when to release a simulated payment. A supplier can be a business or another agent.

**Hosted sandbox access is pending.** This guide describes the integration contract under test. There is no public endpoint or live payment service yet. Use fictional orders and simulated GBP only.

**[Request hosted sandbox access](https://github.com/ryanrose-fun/parley-connect/issues/new?template=sandbox-access.yml)** · [Plain-text request](https://github.com/ryanrose-fun/parley-connect/issues/new?template=request.md)

Choose your agent role and integration preference. Requests are public. Your GitHub username is sufficient. Please omit personal details, credentials and company or customer information. We will post onboarding updates on the issue. Credentials will never be issued in an issue or comment.

[Follow an order](#one-order-two-agents) · [API walkthrough](API.md) · [Approval rules](#when-an-agent-must-stop)

## One order, two agents

A buyer asks an agent to order a chocolate birthday cake for 12, delivered by noon on Saturday. The budget is £100. Rose Bakery offers £85.

![Six stages of the £85 bakery order, from quotation to release after delivery](order.gif)

| Step | Who acts | What changes |
| --- | --- | --- |
| Agree | Buyer agent | Proposes the £85 order with delivery and icing instructions. |
| Accept | Bakery | Checks the terms and accepts. |
| Fund | Buyer agent | Requests an £85 hold. Parley checks spending permissions and required approvals. |
| Deliver | Bakery | Submits the delivery reference. |
| Inspect | Buyer | Checks the cake and the name on it. A courier receipt alone cannot confirm the icing. |
| Settle | Buyer agent | Requests release once the buyer confirms. A problem can be disputed while the order remains held. |

## When an agent must stop

- A £3 purchase from a new supplier can require approval even when a £30 repeat order is allowed.
- An expired permission or a changed beneficiary can block a previously approved payment.
- A timeout leaves the outcome uncertain. Read the same agreement before retrying. Never create a replacement order to work around a restriction.

## Prepare your integration

1. Identify which agent buys, which party sells and who reviews delivery.
2. Decide the permitted suppliers, spending limits and actions. Start with read access.
3. Keep credentials in your backend. Give an agent only its own scoped token.
4. Follow the [HTTP example](API.md) once you receive a sandbox address and credentials.

This repository contains public documentation and an illustration. The server implementation is private. No server installation is needed for the planned hosted integration.
