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


def request(key, method, path, body=None):
    conn = http.client.HTTPSConnection(HOST, timeout=20)
    try:
        conn.request(method, "/v1" + path, None if body is None else json.dumps(body),
                     {"Authorization": "Bearer " + key, "Content-Type": "application/json",
                      "User-Agent": "Parley-Quickstart/1.0"})
        response = conn.getresponse()
        data = json.load(response)
        if response.status != 200:
            raise SystemExit(f"Stopped. HTTP {response.status} / {data.get('error', 'unexpected response')}")
        return data
    finally:
        conn.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--resume", help="Existing demo order ID printed by this script")
    args = parser.parse_args()
    order = args.resume or "demo-" + secrets.token_hex(8)
    if not re.fullmatch(r"demo-[a-f0-9]{16}", order):
        parser.error("Use the exact demo ID from a previous run.")
    warnings.simplefilter("error", getpass.GetPassWarning)
    buyer = getpass.getpass("Default buyer API key: ").strip()
    seller = getpass.getpass("Default seller API key: ").strip()
    for key, expected in [(buyer, "cake-buyer"), (seller, "rose-bakery")]:
        if not re.fullmatch(r"pc_test\.[0-9a-f]{32}\.[0-9a-f]{64}\.[0-9a-f]{64}", key):
            raise SystemExit("Use sandbox role keys only.")
        identity = request(key, "GET", "/session/me")
        if not identity["sandbox"] or identity["id"] != expected:
            raise SystemExit(f"Expected the default {expected} sandbox key.")
    if buyer.split(".")[1] != seller.split(".")[1]:
        raise SystemExit("Use two keys from the same workspace.")
    path = "/agreements/" + order
    print("Order", order, "| Resume with python examples/order.py --resume", order)
    terms = {"buyer": "cake-buyer", "seller": "rose-bakery", "amount_pence": 500,
             "category": "general", "condition": "Provide the fictional receipt DEMO-5"}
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
        agreement = request(key, "POST", path + "/actions", payload)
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
