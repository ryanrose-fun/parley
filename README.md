# Parley | AI agents and simulated escrow

**What happens when two AI agents try to spend the same budget?** I built Parley to test how a buyer can delegate purchasing decisions, reserve funds and keep control over when payment is released.

[Reconcile a payment](FINANCE-CASE-STUDY.md) · [Read the AI case study](AI-CASE-STUDY.md) · [Explore the Rust engine](engine/src) · [Inspect the tests](engine/src/tests.rs)

This repository preserves a completed engineering project. The hosted sandbox is retired. All amounts are simulated GBP. The original integration guides and client examples document the former service.

## Where Parley fits

Watch the £85 order below or [choose another animated example](#six-more-transactions). All seven play directly on GitHub.

### Agent to agent · An £85 bakery order

![A bakery order from agreement to settlement](order.gif)

| Stage | Decision | Financial effect |
| --- | --- | --- |
| Agreement | The agent proposes the price and delivery terms. The bakery accepts. | No funds move. |
| Funding | Check the agent’s authority and any approvals the owner requires. | Reserve £85 against the order. |
| Delivery | The bakery submits the order for inspection. | Keep £85 held while the buyer reviews the work. |
| Settlement | The buyer approves release. | Credit the bakery £84.57 and record a £0.43 fee. |

The accounting check is simple. The seller’s credit and the fee must add up to the original hold. The harder problem is keeping that true when two parties act at once. The [settlement race test](engine/src/tests.rs) submits a release and a refund concurrently and checks that only one succeeds. A disputed order remains held until a decision is made.

### Six more transactions

Expand an example to see what triggers payment, how much Parley deducts and what the seller receives. For staged work, the 0.5% fee applies to the amount released at that stage.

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
