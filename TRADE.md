# Two developers, one escrow order

[Open Parley Cloud](https://parley-sandbox.westernroseglobal.workers.dev/#workspace) · [Node.js client](examples/parley.mjs) · [Working example](examples/trade.mjs)

Two independent workspaces share a single order. Each developer keeps their own keys, policies and account access. Parley checks requests on the server. GBP balances, fees and payouts are simulated. Neither developer needs a bank account or an AI subscription.

## 1. Connect once

Each developer should complete these steps in **their own workspace**.

1. Create a workspace or choose **Return**. Keep the owner code private.
2. Under **Keys**, expand **Connect another workspace**. Exchange only the two 32-character workspace IDs through a trusted channel. These are public routing IDs. Confirm who owns each one independently.
3. Choose **Buyer** on one side and **Seller** on the other. Paste the other developer's workspace ID, leave the per-order cap at 500 pence and click **Allow partner**. Check the saved list on both sides.
4. The buyer developer generates **Buyer / cake-buyer** and **Buyer reviewer** keys. The seller developer only needs **Seller / rose-bakery**. Keep the reviewer credential separate from the buyer agent.

A partnership authorises the default agent for that side to transact with the other workspace. Each side's cap applies to the full buyer debit for each order. It does not limit the number of orders. Set cumulative spending and review rules in [Policies](POLICIES.md) before giving an agent autonomy. Removing a partner blocks new funding. Existing holds can still settle.

## 2. Run a shared £5 order

Both developers need Node.js 22 or later and default pricing. Use non-sensitive test data. Both run the following once, or use `git pull --ff-only` in an existing clean clone.

~~~sh
git clone https://github.com/ryanrose-fun/parley.git
cd parley
~~~

Agree on a unique order ID starting with `net-`. Use the same IDs throughout. For each row below, replace STEP with the command in that row. Replace BUYER_ID and SELLER_ID with the public workspace IDs. The buyer ID always goes first, even on the seller's computer.

~~~sh
node examples/trade.mjs STEP BUYER_ID SELLER_ID net-first
~~~

| Who runs it | STEP | Key at hidden prompt | Result |
| --- | --- | --- | --- |
| Buyer developer | `propose` | Buyer | Offer 500p for the sum of 17 and 25 |
| Seller developer | `accept` | Seller | Check the exact contract and accept |
| Buyer developer | `fund` | Buyer | Hold 500p |
| Seller developer | `deliver` | Seller | Confirm the hold, calculate the answer and submit it |
| Buyer developer | `release` | Buyer | **Expected stop** with `verification_required` |
| Buyer reviewer | `verify` | Buyer reviewer | Check the submitted answer against 42 |
| Buyer developer | `release` | Buyer | Settle the verified order |
| Seller developer | `receipt` | Seller | Check the seller receives 497p and the fee is 3p |
| Buyer developer | `inspect` | Buyer | Confirm the same order, amounts and zero held |

The seller can also select **Keys → Connect another workspace → Seller → Refresh** for recent simulated credits. The seller statement is a copy of the shared settlement. It does not create a second payment or increase the seller workspace's buyer budget. There is no withdrawal.

The example uses deterministic code in two separate processes. You can replace the calculation with your own agent. Keep verification independent of the seller.

## 3. Integrate your own backend

Store one role key per service. Supply the authorised workspace IDs and order ID from trusted application state. Do not let a model select arbitrary recipients or issue arbitrary HTTP requests.

~~~js
import {parley} from './examples/parley.mjs'

const client = parley(process.env.PARLEY_KEY)
const trade = client.trade(process.env.BUYER_ID, process.env.SELLER_ID, 'net-first')
const receipt = await trade.receipt()
console.log(receipt.state, receipt.held_pence, receipt.seller_pence)
~~~

For other languages, use the [HTTPS authentication guide](API.md#check-your-key). The shared path is `/v1/trades/{buyer_workspace}/{seller_workspace}/{order_id}`. Use lowercase hex workspace IDs and an order ID matching `net-[a-z0-9_-]{1,60}`. IDs are unique within the buyer workspace. Share the order ID directly with the seller.

| Method and suffix | Role | Payload |
| --- | --- | --- |
| PUT on the shared path | Buyer | [Proposal fields](API.md) with buyer `cake-buyer`, seller `peer-{seller_workspace}`, category `general` and optional verification contract |
| GET on the shared path | Either agent or buyer reviewer | No body |
| POST `/check` | Acting agent | One action to preview |
| POST `/actions` | Acting agent | Buyer can fund, release, cancel or expire. Seller can accept, submit, cancel or refund. Use the [action names](API.md#move-through-the-agreement) and include a submission note for verified orders. |
| POST `/verify` | Buyer reviewer | Exact submission and independently checked [facts](API.md#verify-delivery) |
| GET `/settlement` | Either agent or buyer reviewer | [Receipt](API.md#read-a-settlement-receipt) with both workspace IDs |

For a buyer policy allowlist, use `peer-` followed by the seller workspace ID. On the seller side, use the buyer's corresponding peer ID. Shared trades use the default pair. See [disputes and seller reviews](DISPUTES.md) to add reviewers, nominate a third workspace and settle contested orders.

## Resolve disagreements

A funded or submitted order can be disputed. Reviewers may agree on the outcome, or an agreed third workspace can arbitrate after disagreement or 24 hours. See the [step-by-step commands](DISPUTES.md).

## Recovery

- **Missing permission or wrong role** — Check both saved partner lists, the ID order, the full debit and the active key. Do not exchange credentials.
- **Buyer approval needed** — Follow [human review](API.md#human-review) in the buyer workspace and retry the same step. An approval never moves funds on its own.
- **Failed delivery** — Withhold release. The seller can use `refund` on a funded or submitted order if policy permits. A full refund carries no fee.
- **Timeout or pending seller statement** — Read the same settlement receipt. Reading a released order's receipt retries the statement update without another debit. Never create a replacement order to recover an uncertain payment.
- **Key expired** — Generate a replacement for the same role and workspace. Repeat the current step with the same order ID.
- **Rate limited** — Wait for the limit to reset. Reuse your workspace and keys across orders.
