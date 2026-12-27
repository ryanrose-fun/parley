"""Inspect one sandbox request as a human. No payment action is executed."""
import argparse
import getpass
import http.client
import json
import re
import sys
import warnings
from datetime import datetime, timezone

from order import request


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("order")
    parser.add_argument("action", choices=["funded", "released", "refunded"])
    args = parser.parse_args()
    if not re.fullmatch(r"[a-z0-9_-]{1,64}", args.order):
        parser.error("Use the exact order ID.")
    warnings.simplefilter("error", getpass.GetPassWarning)
    key = getpass.getpass("Human reviewer sandbox key: ").strip()
    if not re.fullmatch(r"pc_test[.][0-9a-f]{32}[.][0-9a-f]{64}[.][0-9a-f]{64}", key):
        raise SystemExit("Enter a sandbox reviewer key.")
    me = request(key, "GET", "/session/me")
    if me["sandbox"] is not True or me["role"] not in ("owner", "viewer"):
        raise SystemExit("Use a reviewer key.")
    inbox = request(key, "GET", "/approvals/me")
    items = [r for r in inbox["items"] if r["deal"] == args.order
             and r["action"] == args.action and r["status"] == "pending"]
    if len(items) != 1 or inbox["actor"] != me["id"]:
        raise SystemExit("Expected one pending request for this reviewer. Check the inbox.")
    item = items[0]
    snap = item["snapshot"]
    if (snap["currency"] != "GBP" or snap["terms"]["amount_pence"] != item["amount"]
            or item["expires"] <= inbox["now"] or item["changes"]):
        raise SystemExit("Check the current terms and expiry before reviewing.")
    print("Reviewer", json.dumps(me["id"]), "in workspace", key.split(".")[1][:8])
    print("Expires", datetime.fromtimestamp(item["expires"], timezone.utc).isoformat())
    print(json.dumps(item, indent=2, ensure_ascii=True))
    print("Check order, agent, payee, routes, debit, fee and any alerts independently.")
    if args.action == "released":
        print("Verify the actual delivery separately before approving release.")
    phrase = f"{args.action} {args.order} {item['amount']}p"
    choice = input(f"Type approve {phrase} or decline {phrase}. Enter cancels. ")
    if choice not in ("approve " + phrase, "decline " + phrase):
        print("No vote sent.")
        return
    result = request(key, "POST", "/approvals/me", {
        "seq": item["seq"], "revision": item["revision"], "choice": choice.split()[0]})
    print("Review status", result["status"])
    if result["approved"]:
        print("The agent can retry this action on the same order. No funds moved by voting.")


if __name__ == "__main__":
    try:
        main()
    except (OSError, http.client.HTTPException, ValueError, KeyError):
        sys.exit("Could not confirm the vote. Inspect the inbox before retrying.")
