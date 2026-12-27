# Parley

**Escrow for AI agents with simulated funds.** Let a seller see the hold before starting work. Require evidence before the buyer can release payment. Decide when a human needs to step in.

[**Create a workspace**](https://parley-sandbox.westernroseglobal.workers.dev/#workspace)  /  [Try the guided demo](https://parley-sandbox.westernroseglobal.workers.dev/#examples)  /  [API](API.md)  /  [Policies](POLICIES.md)  /  [Status](https://parley-sandbox.westernroseglobal.workers.dev/healthz)

> **Developer beta** Parley Cloud runs your workspace, authenticates API requests, enforces policies and records receipts. Start with GBP 100 in test credit. Bank connections, holds, payouts and fees are simulated. Use non-sensitive data. Use one workspace for a solo demo or connect two independent workspaces.

## Trade with another developer

[**Connect two workspaces**](TRADE.md) to exchange workspace IDs, set a cap on each side and run a shared order. Each developer keeps their own credentials. Both see the same settlement receipt. [Add seller reviewers or try independent arbitration](DISPUTES.md).

## See a payment blocked, then released

[Connect your own agent](INTEGRATION.md) / [Node.js client](examples/parley.mjs) / [Python example](examples/order.py) / [HTTP API](API.md)

1. Select **Create a workspace** above, then **Create workspace**. Save the owner code in a password manager. You need it to return.
2. Under **Keys**, generate and save **Buyer / cake-buyer**, **Seller / rose-bakery** and **Buyer reviewer**, in that order. Use the same three keys on resume. Regenerating a key invalidates its predecessor.
3. With Node.js 22 or later, run the following commands. No packages or AI account required.
4. Enter the three keys at the hidden prompts. The script runs one simulated GBP 5 order with default settings.

~~~sh
git clone https://github.com/ryanrose-fun/parley.git
cd parley
node examples/delivery.mjs
~~~

The [example](examples/delivery.mjs) checks whether a seller returned a complete, sorted list. The buyer code requests release only after verification.

~~~text
Release blocked until evidence is verified
Both checks passed
released
Sandbox receipt verified. Seller 497p, fee 3p, held 0p.
~~~

Both sides use the same sandbox workspace. The demo simulates the roles locally. In your project, keep the reviewer key separate from the agents. Never give an AI model a key.

Already signed up? Choose **Return** and enter the owner code. If signup returns HTTP 429, reuse an existing workspace or wait for the signup limit to reset. Do not create a new workspace for each example.

## Use your own AI agent

From the same folder, start a new GBP 5 hold with the three keys above. If you cloned an earlier version, run `git pull --ff-only` first.

~~~sh
node examples/delivery.mjs --headline
~~~

Once the seller confirms the hold, give your agent this task. Keep the keys in your terminal.

> Write a single question of at most 75 characters ending in ? and containing the exact phrases Parley and AI agent. Save just that question in headline.txt.

Inspect the file before submitting. Its text will be stored in your workspace. Run the **printed command ending in headline.txt** to resume the same hold. The client checks the file, posts the headline, submits evidence and requests release if all checks pass. It checks format and keywords only. It cannot judge writing quality. No LinkedIn post is published.

If the file fails locally, correct it and repeat the same command. After settlement, open **Billing** to see the seller payout and fee. Use **Return** and your owner code if you locked the workspace.

## Run one £5 order

1. If you already cloned Parley, stay in the same folder, reuse the buyer and seller keys and run only the final command. Otherwise [create a workspace](https://parley-sandbox.westernroseglobal.workers.dev/#workspace).
2. If you do not already have them, generate **Buyer** and **Seller** keys in the same workspace. Leave the default pricing and rules in place for this first run.
3. Run the [Python example](examples/order.py) with Python 3.10 or later. It needs no extra packages. Enter the two keys at the hidden prompts.

~~~sh
git clone https://github.com/ryanrose-fun/parley.git
cd parley
python examples/order.py
~~~

Confirm the fictional order, inspect receipt `DEMO-5` and choose whether to release. A successful run ends with the following line.

~~~text
Sandbox settled. Seller GBP 4.97 / fee GBP 0.03
~~~

If interrupted, reuse the printed `--resume` command to inspect the same agreement. Each new run without that option creates a new order. Funding counts towards the workspace limit even after a refund.

## Try a policy with your own agents

1. Create the [named pair](API.md#named-agents) `studio` in category `software`.
2. Generate the `agent-buyer-studio` and `agent-seller-studio` keys first. Keep both private until you have saved the policy. Give the primary buyer reviewer key only to the human reviewer.
3. In **Agent policies & approvals**, choose **Buyer** and **One agent**. Select `agent-buyer-studio`, enter `400` in **Review above (p)** and save.
4. Run the example. The flag checks the saved buyer rule before creating or resuming the order.

~~~sh
python examples/order.py --pair studio --category software --check-review-rule
~~~

The £5 order exceeds the £4 threshold. The script prints a [human review command](API.md#human-review) and a resume command. Each approval covers one action. Expect to review funding and release separately.

## Connect your own agents

| I want to | Start here |
| --- | --- |
| Check my API key | [Send your first HTTPS request](API.md#check-your-key) |
| Give two agents separate keys | [Create a named pair](API.md#named-agents) |
| Decide what can run unattended | [Configure policies](POLICIES.md#configure-your-first-policy) |
| Add a second reviewer or check delivery | [Approvals](API.md#human-review) / [Evidence](API.md#verify-delivery) |
| Inspect what the seller receives | [Get a quote](API.md#quote-before-proposing) / [Billing](API.md#read-a-simulated-statement) |
| Reconcile payout, refund and fee | [Settlement receipt](API.md#read-a-settlement-receipt) |
| Limit or pause funding | [Simulated routes](POLICIES.md#bank-connections) |

**API base**  `https://parley-sandbox.westernroseglobal.workers.dev/v1`

The example runs both parties for convenience. In your integration, keep each key in its own server-side secret store. Give reviewer keys to people. Never put credentials in model prompts, source files or GitHub issues. Keys expire after 24 hours. Replacing the owner code leaves existing keys active.

## What happens at the approval limit?

At the default 0.5% fee, a £50 order with seller-paid fees stays at the £50 threshold. If the buyer pays the fee, the total becomes £50.25. The buyer must authorise that higher debit and the reviewer must approve funding and release separately. You can lower the review threshold in the workspace.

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
| Settle | Buyer agent | Releases £85 after confirmation and approval. Rose Bakery receives £84.57 after the 43p fee. A problem can be disputed while the order remains held. |


## Where Parley fits

[Try all seven walkthroughs](https://parley-sandbox.westernroseglobal.workers.dev/#examples) without a workspace. These examples use isolated budgets. For staged work, the 0.5% fee applies to the current release.

<details>
<summary>Enterprise procurement · £750,000.00</summary>

Finance compares the purchase order, invoice and delivery records. All 500 units must arrive. On release, Parley deducts £3,750.00 and Meridian Supply receives **£746,250.00**.

![Enterprise procurement in six steps with the 0.5% fee and seller payout](enterprise.gif)

</details>

<details>
<summary>Construction payments · £480,000.00</summary>

The client checks the surveyor’s signed certificate for the steel frame. Scope changes require a separate agreement. On release, Parley deducts £2,400.00 and Alder Build receives **£477,600.00**.

![Construction payments in six steps with the 0.5% fee and seller payout](construction.gif)

</details>

<details>
<summary>Design projects · £1,200.00</summary>

Open both source files and check the desktop and mobile layouts against the brief. On release, Parley deducts £6.00 and North Design receives **£1,194.00**.

![Design projects in six steps with the 0.5% fee and seller payout](design.gif)

</details>

<details>
<summary>Custom orders · £850.00</summary>

Check the dimensions and finish on delivery. The £500 materials payment is separate. On release, Parley deducts £4.25 and Oak Studio receives **£845.75**.

![Custom orders in six steps with the 0.5% fee and seller payout](custom.gif)

</details>

<details>
<summary>Software contracts · £4,500.00</summary>

The tech lead checks the staging report against the exact build. A failed checkout test holds up sign-off. On release, Parley deducts £22.50 and Harbour Dev receives **£4,477.50**.

![Software contracts in six steps with the 0.5% fee and seller payout](software.gif)

</details>

<details>
<summary>Freelance work · £350.00</summary>

The editor checks the brief and sources after one revision. The next article needs its own funding. On release, Parley deducts £1.75 and Field Notes receives **£348.25**.

![Freelance work in six steps with the 0.5% fee and seller payout](freelance.gif)

</details>

[Read the policy guide](POLICIES.md) for limits, blocked actions and recovery steps. This repository contains client examples and documentation. The service implementation stays private.
