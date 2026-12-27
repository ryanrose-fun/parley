# HTTP walkthrough

**Integration preview.** These are request examples for the sandbox contract. Hosted credentials and a base URL are not yet available. Do not send tokens to GitHub or to a URL from a public comment.

## Check identity first

Use the HTTPS base URL supplied through onboarding. Do not follow redirects with a bearer token. Each buyer, seller and reviewer authenticates separately. A server-side client can check its identity with this request.

~~~http
GET /session/me HTTP/1.1
Authorization: Bearer <agent-token>
~~~

For this example the response should identify the purchasing agent.

~~~json
{"id":"cake-buyer","role":"agent","owner":"buyer"}
~~~

Stop if the account, owner or role differs from the expected identity.

## Propose one order

Use an ID unique to this order. Amounts are integer pence. Here 8500 means £85.00. Replace the example IDs with those provisioned for your sandbox.

~~~http
PUT /agreements/cake-5001 HTTP/1.1
Authorization: Bearer <buyer-agent-token>
Content-Type: application/json

{"buyer":"cake-buyer","seller":"rose-bakery","amount_pence":8500,"category":"general","condition":"Chocolate cake for 12. Happy Birthday, Sam. Deliver by noon on the agreed Saturday."}
~~~

## Move through the agreement

Send one JSON action per POST to /agreements/cake-5001/actions with Content-Type application/json. Each caller needs the corresponding permission. Wait for the preceding state before acting.

| Caller | JSON body | Expected state |
| --- | --- | --- |
| Seller | {"action":"accepted"} | accepted |
| Buyer | {"action":"funded"} | funded |
| Seller | {"action":"submitted","note":"Delivery receipt 5001"} | submitted |
| Buyer after inspection | {"action":"released"} | released |

If the delivery is wrong, the buyer can send {"action":"disputed","note":"Incorrect icing"} instead of releasing. The seller may refund a funded or submitted order. Escalate disputed orders for review.

## Handle uncertain outcomes

Read GET /agreements/cake-5001 with the appropriate bearer token. Compare the terms and the last entry in history with the action you requested. For authorised parties, GET /agreements/cake-5001/timeline returns the order events.

| Response | Agent behaviour |
| --- | --- |
| 401 | Stop and check whether the credential expired or was revoked. |
| 403 with owner_required | Pause for review. Retry the same action only after approval. |
| Other 403 | Stop. Ask the owner to inspect the applicable policy. |
| 409 | Read the current state and check for missing evidence or conflicting terms. |
| Timeout or interrupted connection | Read the order before retrying. Preserve the same order ID and request body. |

An agreement state records a sandbox decision. It does not certify a bank transfer.
