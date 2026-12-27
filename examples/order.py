"""One simulated GBP 5 sale. Python 3.10+ with no external packages."""
import argparse
import getpass
import http.client
import json
import re
import secrets
import sys
import warnings

HOST = "parley-sandbox.westernroseglobal.workers.dev"


class ReviewRequired(SystemExit):
    """The agent must wait for a separate reviewer."""


def request(key, method, path, body=None):
    conn = http.client.HTTPSConnection(HOST, timeout=20)
    try:
        conn.request(method, "/v1" + path, None if body is None else json.dumps(body),
                     {"Authorization": "Bearer " + key, "Content-Type": "application/json",
                      "User-Agent": "Parley-Quickstart/1.0"})
        response = conn.getresponse()
        data = json.load(response)
        if response.status == 403 and data.get("error") == "owner_required":
            raise ReviewRequired("Paused for human review.")
        if response.status != 200:
            raise SystemExit(f"Stopped. HTTP {response.status} / {data.get('error', 'unexpected response')}")
        return data
    finally:
        conn.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--resume", help="Existing demo order ID printed by this script")
    parser.add_argument("--pair", help="Registered agent pair name")
    parser.add_argument("--category", help="Category registered with the pair")
    parser.add_argument("--check-review-rule", action="store_true",
                        help="Check the buyer agent's 400p tutorial threshold")
    args = parser.parse_args()
    if (args.pair is None) != (args.category is None):
        parser.error("Supply --pair and --category together.")
    buyer_id, seller_id, category = "cake-buyer", "rose-bakery", "general"
    options = ""
    if args.pair is not None:
        if not re.fullmatch(r"[a-z0-9_-]{1,24}", args.pair) or not re.fullmatch(r"[a-z0-9_-]{1,64}", args.category):
            parser.error("Use the registered pair and category identifiers.")
        buyer_id, seller_id = "agent-buyer-" + args.pair, "agent-seller-" + args.pair
        category = args.category
        options = f" --pair={args.pair} --category={category}"
    order = args.resume or "demo-" + secrets.token_hex(8)
    if not re.fullmatch(r"demo-[a-f0-9]{16}", order):
        parser.error("Use the exact demo ID from a previous run.")
    warnings.simplefilter("error", getpass.GetPassWarning)
    buyer = getpass.getpass(f"{buyer_id} API key: ").strip()
    seller = getpass.getpass(f"{seller_id} API key: ").strip()
    for key, expected in [(buyer, buyer_id), (seller, seller_id)]:
        if not re.fullmatch(r"pc_test\.[0-9a-f]{32}\.[0-9a-f]{64}\.[0-9a-f]{64}", key):
            raise SystemExit("Use sandbox role keys only.")
        identity = request(key, "GET", "/session/me")
        if not identity["sandbox"] or identity["id"] != expected:
            raise SystemExit(f"Expected the {expected} sandbox key.")
    if buyer.split(".")[1] != seller.split(".")[1]:
        raise SystemExit("Use two keys from the same workspace.")
    if args.check_review_rule:
        options += " --check-review-rule"
        scopes = request(buyer, "GET", "/policies/me")["scopes"]
        if scopes.get("agent:" + buyer_id, {}).get("approval") != 400:
            raise SystemExit(f"Set Review above (p) to 400 for {buyer_id} and save before continuing.")
    path = "/agreements/" + order
    print("Order", order, "| Resume with python examples/order.py" + options + " --resume", order)
    terms = {"buyer": buyer_id, "seller": seller_id, "amount_pence": 500,
             "category": category, "condition": "Provide the fictional receipt DEMO-5"}
    if not args.resume:
        quote = request(buyer, "POST", "/quote", {"amount_pence": 500})
        if quote["buyer_total_pence"] != 500 or quote["seller_net_pence"] != 497:
            raise SystemExit("Use the default seller-paid 0.5% pricing for this example.")
        if input("Run one simulated GBP 5.00 order? [y/N] ").lower() != "y":
            return
        request(buyer, "PUT", path, terms)
    agreement = request(buyer, "GET", path)
    if (any(agreement["terms"].get(k) != v for k, v in terms.items())
            or agreement["terms"].get("fee_pence") != 3
            or agreement["terms"].get("verification") or agreement["terms"].get("deadline")):
        raise SystemExit("Unexpected terms. Inspect the agreement before continuing.")
    for state, key, action in [("proposed", seller, "accepted"), ("accepted", buyer, "funded"),
                               ("funded", seller, "submitted"), ("submitted", buyer, "released")]:
        if agreement["history"][-1] != state:
            continue
        if action == "released":
            if agreement["events"][-1].get("note") != "DEMO-5":
                raise SystemExit("Unexpected delivery. Release withheld.")
            if input("Received fictional receipt DEMO-5. Release the hold? [y/N] ").lower() != "y":
                return
        decision = request(key, "POST", path + "/check", {"action": action})
        if decision["decision"] not in ("allow", "approval"):
            raise SystemExit(f"Stopped by {decision['scope']} / {decision['reason']}")
        payload = {"action": action}
        if action == "submitted":
            payload["note"] = "DEMO-5"
        if decision["decision"] == "approval":
            print("Requesting reviewer approval. After review, resume this same order.")
        try:
            agreement = request(key, "POST", path + "/actions", payload)
        except ReviewRequired:
            print(f"Human reviewer command  python examples/review.py {order} {action}")
            print("After approval, run the resume command above.")
            raise
        print(agreement["history"][-1])
    if agreement["history"][-1] != "released":
        raise SystemExit("Order stopped at " + agreement["history"][-1])
    timeline = request(buyer, "GET", path + "/timeline")
    legs = [(e["action"], e["pence"]) for e in timeline if e["action"] in ("released", "platform_fee")]
    if legs != [("released", 497), ("platform_fee", 3)]:
        raise SystemExit("Check the timeline. Unexpected settlement entries.")
    receipt = request(buyer, "GET", path + "/settlement")
    totals = ("funded_pence", "held_pence", "seller_pence", "fee_pence", "refunded_pence")
    if (receipt["sandbox"] is not True or receipt["real_money"] is not False
            or receipt["currency"] != "GBP" or receipt["state"] != "released"
            or [receipt[k] for k in totals] != [500, 0, 497, 3, 0]):
        raise SystemExit("Unexpected settlement receipt. Inspect the same order.")
    print("Sandbox settled. Seller GBP 4.97 / fee GBP 0.03")


if __name__ == "__main__":
    try:
        main()
    except (OSError, http.client.HTTPException, ValueError, KeyError):
        sys.exit("Could not confirm the outcome. Inspect the same order before retrying.")
