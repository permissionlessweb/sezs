"""Reader order for the filmed guides.

Email sign-in and the onramp block sit where SZ-15 proposed. Austin has not
confirmed those two placements. A child list is the sub-items of that guide.
"""

WALKTHROUGH_GROUPS: list[tuple[str, list[tuple[str, list[str]]]]] = [
    (
        "Guests",
        [
            ("onramp-zec", ["onramp-zec-coinbase", "onramp-zec-gemini", "onramp-zec-peer"]),
            ("registration-and-purchase", []),
            ("email-sign-in", []),
            ("ticket-transfer", []),
            ("cancel-and-refund", []),
        ],
    ),
    ("Artists and vendors", [("payout-wallet", [])]),
    ("Door staff", [("usher-check-in", []), ("usher-zirc-chat", [])]),
    ("Admins", [("admin-multisig-payments", [])]),
]


def walkthrough_order_ids() -> list[str]:
    ids: list[str] = []
    for _label, entries in WALKTHROUGH_GROUPS:
        for gid, children in entries:
            ids.append(gid)
            ids.extend(children)
    return ids
