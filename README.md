# Parley | AI agents and simulated escrow

**What happens when two AI agents try to spend the same budget?** I built Parley to test how a buyer can delegate purchasing decisions, reserve funds and keep control over when payment is released.

[Reconcile a payment](FINANCE-CASE-STUDY.md) · [Read the AI case study](AI-CASE-STUDY.md) · [Explore the Rust engine](engine/src) · [Inspect the tests](engine/src/tests.rs)

This repository preserves a completed engineering project. The hosted sandbox is retired. All amounts are simulated GBP. The original integration guides and client examples document the former service.

## Finance case study · An £85 bakery order

![A bakery order from agreement to settlement](order.gif)

| Stage | Decision | Financial effect |
| --- | --- | --- |
| Agreement | The agent proposes the price and delivery terms. The bakery accepts. | No funds move. |
| Funding | Check the agent’s authority and any approvals the owner requires. | Reserve £85 against the order. |
| Delivery | The bakery submits the order for inspection. | Keep £85 held while the buyer reviews the work. |
| Settlement | The buyer approves release. | Credit the bakery £84.57 and record a £0.43 fee. |

The accounting check is simple. The seller’s credit and the fee must add up to the original hold. The harder problem is keeping that true when two parties act at once. The [settlement race test](engine/src/tests.rs) submits a release and a refund concurrently and checks that only one succeeds. A disputed order remains held until a decision is made.

## Run locally

Use a Rust toolchain with 2024 edition support and a C compiler for bundled SQLite. Use fictional data only.

```sh
cd engine
cargo test --locked --bin parley
cargo run --locked --bin parley -- demo release 500
```

The demo uses 500 pence (£5). The [escrow logic](engine/src/escrow.rs), [ledger](engine/src/ledger.rs) and [policy checks](engine/src/rules.rs) show how Parley separates an agent’s request from the decision to move funds.

## Historical material

[API](API.md) · [Policies](POLICIES.md) · [Disputes](DISPUTES.md) · [Client examples](examples/)

The hosted URLs in the original examples are historical. The Rust engine is available under [AGPL-3.0-only](engine/LICENSE).
