# Finance case study · Reconcile a payment

A buyer starts with £100 in simulated credit. An agent reserves £5 for a supplier. What should each party see if the delivery passes inspection? What changes if the buyer gets a refund instead?

| Outcome | Buyer available | Held | Seller | Fee | Total |
| --- | ---: | ---: | ---: | ---: | ---: |
| Before funding | £100.00 | £0 | £0 | £0 | £100.00 |
| Funded | £95.00 | £5.00 | £0 | £0 | £100.00 |
| Released | £95.00 | £0 | £4.97 | £0.03 | £100.00 |
| Refunded instead | £100.00 | £0 | £0 | £0 | £100.00 |

The last two rows are alternative outcomes. The 0.5% fee on 500 pence comes to 2.5 pence, which the demo rounds up to 3 pence. Deducting the recorded fee from the hold gives the seller 497 pence. Rounding the two shares independently could create an extra penny.

## Reproduce the receipts

Run each scenario separately from the repository root.

~~~sh
cd engine
cargo run --locked --bin parley -- demo release 500
cargo run --locked --bin parley -- demo refund 500
cargo test --locked --bin parley settlement_race
~~~

A balanced total alone cannot prove that the right party was paid. Check the order outcome, the beneficiary and the remaining hold. The race test checks that competing release and refund requests cannot both succeed.

## Apply the controls at different scales

| Scenario | Decision before release |
| --- | --- |
| [Procurement](enterprise.gif) | Only 480 of 500 terminals arrive. Keep £750,000 on hold while finance resolves the shortfall. |
| [Construction](construction.gif) | On a £2.4m build, distinguish the £600,000 already paid from the £480,000 awaiting steelwork certification. |
| [Design](design.gif) | Check both layouts and the editable files. |
| [Custom order](custom.gif) | Separate approval of materials from inspection of the finished table. |
| [Software](software.gif) | Check staging tests before the handover payment. |
| [Freelance](freelance.gif) | Approve each article against its brief. |

These illustrations describe business decisions. The ledger records a simulated settlement. It cannot establish physical delivery or confirm a bank transfer.

[Back to Parley](README.md) · [Agent authority](AI-CASE-STUDY.md) · [Ledger source](engine/src/ledger.rs)
