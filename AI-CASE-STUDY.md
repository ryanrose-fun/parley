# Parley | How much authority should an AI agent have?

A purchasing agent places an order. Its connection drops before it sees the receipt. A second agent picks up the job and tries again under a different order ID. Both agents have valid credentials. Should the second order go through?

I built Parley to explore what happens when software can negotiate a purchase on someone else’s behalf. The hardest part was deciding when the system should stop and ask the owner.

**Scope.** This is an engineering case study using simulated GBP. The tests exercise the actions an agent can take through an API. They do not measure the accuracy of a language model or move real money.

## Follow an £85 order

![A simulated bakery order from quote through delivery and settlement](order.gif)

A buyer asks an agent to order a cake for £85. The agent can propose a delivery time and icing instructions. The bakery accepts the terms. Parley checks the agent’s spending permissions before reserving the funds.

When the bakery submits its work, the order is ready for inspection. Submission alone cannot release the money. The buyer can check the delivery against the agreement and request a release, subject to the required approvals. In this example the simulated fee is 43p and the bakery receives £84.57.

This separation matters when a model reads a supplier message such as “Delivered, please pay now.” The message is evidence for the buyer to consider. The API still checks who requested payment and whether the order can move to that state.

## Three decisions worth testing

| Scenario | Expected behaviour | Rust test |
| --- | --- | --- |
| Two agents attempt the same purchase | A second agent trying to fund matching terms while the first hold is active gets a 403 and an owner review request. After a refund, the retry succeeds. | `delegated_velocity_spans_multiple_agents` |
| A release and refund arrive together | One action succeeds and the other returns a conflict. The final balances reflect a single outcome. | `settlement_race` |
| A dispute reaches its deadline | Escalate once. Leave the funds held for a decision. | `timer_escalates_once_and_never_settles` |

The first test demonstrates a trade-off. Two identical purchases can be legitimate. Flagging a possible duplicate for review adds friction, but gives the owner a chance to distinguish a repeat order from an accidental retry.

## Reproduce the checks

With a Rust toolchain that supports the 2024 edition, run these commands from the repository root. The tests use local fixtures and require no hosted workspace or API keys.

```sh
cd engine
cargo test --locked --bin parley delegated_velocity_spans_multiple_agents
cargo test --locked --bin parley settlement_race
cargo test --locked --bin parley timer_escalates_once_and_never_settles
```

Read the [test fixtures and assertions](engine/src/tests.rs), [policy rules](engine/src/rules.rs) and [escrow transitions](engine/src/escrow.rs).

## What I’d carry forward

Give an agent room to interpret a brief. Keep the spending decision in code that can check the owner’s policy and the current balance on every request. A convincing explanation from a model cannot establish that a delivery happened or that two accounts belong to independent people. Those questions still need trusted evidence and human judgement.
