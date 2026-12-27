# Connect an existing AI agent

[Open a workspace](https://parley-sandbox.westernroseglobal.workers.dev/#workspace) · [HTTP reference](API.md) · [Policy controls](POLICIES.md)

Use the sandbox to test a payment decision with fictional GBP. The example below uses one workspace. To work with an independent developer, use [shared trades](TRADE.md). Bank transfers and payouts remain simulated.

## Choose the part your project plays

| Role | What your backend does | Credential |
| --- | --- | --- |
| Buyer | Propose terms, fund, inspect delivery, request release | Buyer agent |
| Seller | Accept, confirm the hold, submit the work or refund | Seller agent |
| Reviewer | Check the work independently, submit facts and handle any approval request | Human-controlled reviewer |

Let the model suggest a task. Your application chooses the approved counterparty, price ceiling, permitted actions and evidence rules. Keep credentials on the server. Give the model a narrow tool such as `checkOrder`, never arbitrary authenticated HTTP access. Only show it the result it needs.

## Add a read-only agent tool

Copy [parley.mjs](examples/parley.mjs) beside your server module. Use Node.js 22 or later and inject `PARLEY_BUYER` from a secret store. This example binds the tool to a single order ID supplied by your application.

~~~js
import {parley} from './parley.mjs'

const buyer = parley(process.env.PARLEY_BUYER)
const me = await buyer.identity()
if (!me.sandbox || me.id !== 'cake-buyer') throw Error('Unexpected identity')

export function forOrder(authorizedOrderId) {
  const order = buyer.order(authorizedOrderId)
  return async function checkOrder() {
    const receipt = await order.receipt()
    return {state: receipt.state, heldPence: receipt.held_pence}
  }
}
~~~

Register the returned function in your agent framework. For Python or any other server language, use the [same HTTPS routes](API.md). Browser requests are intentionally restricted.

## Require proof before payment

[Run the complete example](examples/delivery.mjs) from the repository root with `node examples/delivery.mjs`. Use a fresh workspace with default pricing. The example acts as all three roles for one fictional order. It needs no AI subscription or dependencies. It prompts for hidden keys or reads all three secrets from `PARLEY_BUYER`, `PARLEY_SELLER` and `PARLEY_REVIEWER`.

1. The buyer proposes 500p for sorting and deduplicating a list. The proposal includes machine-readable rules for sorted order and completeness. A text description alone cannot enforce these checks.
2. The seller accepts. The buyer funds the order. The seller checks that 500p is held before starting.
3. The seller submits the result. A release check returns `verification_required`.
4. A separate verifier compares the actual result with the expected input and submits boolean facts against the exact submission. In your integration, keep this step under reviewer control. Never accept the seller's own success flag as proof.
5. The buyer checks all applicable policies again and explicitly asks Parley to release. Parley enforces the rules on that request. A successful verification by itself never sends money.
6. The receipt should show 497p to the seller, 3p in fees and 0p held.

For a real project, replace the tag comparison with a trusted check such as a CI result tied to an exact build ID. Do not execute untrusted submissions in the agent process. Use fictional references and keep private artifacts outside the sandbox.

## Handle interruptions

| Outcome | Next step |
| --- | --- |
| Missing or failed evidence | Keep funds held. Inspect `decision.failures` and the submission. Resolve the problem or [request a refund](API.md#refund-a-hold). |
| `owner_required` | Follow [human review](API.md#human-review). Never raise a limit to make a retry pass. |
| Timeout or unknown outcome | Read the same order and receipt before retrying. If the order exists, use the printed resume command with the original ID. |
| Expired or revoked key | Generate a replacement for the same role in the workspace. Keep the original order ID. |

The order ID is the retry boundary. Starting the demo again without an ID creates another order. Sandbox funding counts against the workspace budget even after refunds.
