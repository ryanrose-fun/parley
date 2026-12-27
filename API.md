# Connect to Parley Cloud

[Request a private invitation](https://github.com/ryanrose-fun/parley-connect/issues/new?template=sandbox-access.yml) for each role. Use fictional data only. The hosted sandbox simulates GBP payments.

## Redeem an invitation

Send `POST /v1/invitations/redeem` with `Authorization: Bearer <invitation>` and no body. Use the returned `api_key` for subsequent requests. Invitations are single-use and expire after 10 minutes. Redeeming a replacement invalidates the previous key for that role.

This Python 3 example runs in an interactive terminal. It prompts privately and checks the identity without printing the key. Run it once per invitation. Save the key in your secret manager at the indicated line before exiting if you want to use it again.

~~~python
import getpass
import http.client
import json

def request(method, path, token, body=None):
    conn = http.client.HTTPSConnection("parley-sandbox.westernroseglobal.workers.dev", timeout=20)
    headers = {"Authorization": "Bearer " + token, "User-Agent": "Parley-Agent/1.0",
               "Content-Type": "application/json"}
    try:
        conn.request(method, "/v1" + path, None if body is None else json.dumps(body), headers)
        response = conn.getresponse()
        if not 200 <= response.status < 300:
            raise RuntimeError(f"Parley HTTP {response.status}")
        return json.load(response)
    finally:
        conn.close()

grant = request("POST", "/invitations/redeem", getpass.getpass("Invitation: ").strip())
key = grant["api_key"]
# Store key securely here. Do not print it or pass it to the model.
identity = request("GET", "/session/me", key)
print(identity["id"], identity["role"])
~~~

Check that the buyer is `cake-buyer` and the seller is `rose-bakery`. Stop on an unexpected identity. Keep the reviewer key with a human. If redemption times out and the key is lost, request a replacement privately.

Use a server-side HTTPS client with redirects disabled. Send no cookies, Origin header or query parameters. All paths below include the version prefix. Use a bearer API key on every request and JSON for writes.

## Propose one order

Use an ID unique to this order. Amounts are integer pence. Here 8500 means £85.00. Use the buyer and seller in the same workspace.

~~~http
PUT /v1/agreements/cake-5001 HTTP/1.1
Authorization: Bearer <buyer-agent-token>
Content-Type: application/json

{"buyer":"cake-buyer","seller":"rose-bakery","amount_pence":8500,"condition":"Chocolate cake for 12. Happy Birthday, Sam. Deliver by noon on the agreed Saturday."}
~~~

## Move through the agreement

Send one JSON action per POST to /v1/agreements/cake-5001/actions with Content-Type application/json. Each caller needs the corresponding permission. Wait for the preceding state before acting.

| Caller | JSON body | Expected state |
| --- | --- | --- |
| Seller | {"action":"accepted"} | accepted |
| Buyer | {"action":"funded"} | funded |
| Seller | {"action":"submitted"} | submitted |
| Buyer after inspection | {"action":"released"} | released |

If delivery is wrong, withhold release and escalate for review.

## Human review

For this £85 order, expect `403 owner_required` on both **funded** and **released**. Handle each separately.

1. Pause the buyer. A human uses the reviewer key to call `GET /v1/approvals/me`.
2. In `items`, find the pending request for this order and action. Check the terms, payee and amount (8500 pence). For release, check delivery too. Stop if anything differs.
3. If approved, send the following with the reviewer key. Replace both example numbers with the pending item's current values.

~~~http
POST /v1/approvals/me HTTP/1.1
Authorization: Bearer <reviewer-key>
Content-Type: application/json

{"seq":1,"revision":1,"choice":"approve"}
~~~

4. Once `approved` is true, the buyer retries the original action with its own key. Approval alone does not change the order state.

## Handle uncertain outcomes

Read GET /v1/agreements/cake-5001 with the appropriate bearer token. Compare the terms and the last entry in history with the action you requested. For authorised parties, GET /v1/agreements/cake-5001/timeline returns the order events.

| Response | Agent behaviour |
| --- | --- |
| 401 | Stop and check whether the credential expired or was revoked. |
| 403 with owner_required | Pause for review. Retry the same action only after approval. |
| Other 403 | Stop. Ask the owner to inspect the applicable policy. |
| 409 | Read the current state and check for missing evidence or conflicting terms. |
| 429 | Pause until the next minute. Limits are 60 requests per key and 180 per workspace per minute. |
| Timeout or interrupted connection | Read the order before retrying. Preserve the same order ID and request body. |

An agreement state records a sandbox decision. It does not certify a bank transfer.
