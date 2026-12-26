"""Makes data/trade/stats.tsv: which filter of the trade site belongs to which modifier text.

Uses the list of Exiled Exchange 2 (MIT licence, see data/trade/LICENSE-exiled-exchange-2). It also
knows which of two filters with the same text is for which item type.
"""
import json
import os
import urllib.request

SOURCE = "https://raw.githubusercontent.com/Kvan7/Exiled-Exchange-2/master/renderer/public/data/en/stats.ndjson"
TARGET = os.path.join(os.path.dirname(os.path.abspath(__file__)), "trade", "stats.tsv")
HEADER = """\
# Modifier texts and the ids of their filters on the Path of Exile 2 trade site.
# Taken from Exiled Exchange 2 (https://github.com/Kvan7/Exiled-Exchange-2, stats.ndjson).
# Copyright (c) 2020 Alexander Drozdov, MIT licence: see LICENSE-exiled-exchange-2 in this folder.
# Made by data/load_trade_stats.py, do not edit.
# on = the item types that use this row; the others use the row with the same text and an empty "on".
# sign = -1: the site counts the value the other way round (a reduction is a negative increase).
# fractured = 1: the site also has a filter for the fractured modifier.
"""


def main():
    with urllib.request.urlopen(SOURCE) as reply:
        lines = reply.read().decode().splitlines()
    rows = set()
    for entry in map(json.loads, filter(None, lines)):
        resolve = entry.get("resolve", {})
        stats = entry.get("stats", [entry])
        # Keystones, which are only told apart by their names.
        if resolve.get("strat") == "filter":
            continue
        conditions = resolve.get("test") or [None] * len(stats)
        for stat, on in zip(stats, conditions):
            trade = stat.get("trade") or {}
            ids = trade.get("ids") or {}
            # A condition like {"rune": ...} is not about modifiers of the item.
            if isinstance(on, dict):
                continue
            for full in ids.get("explicit", []):
                name = full.removeprefix("explicit.")
                fractured = f"fractured.{name}" in ids.get("fractured", [])
                for m in stat["matchers"]:
                    sign = -1 if bool(m.get("negate")) != bool(trade.get("inverted")) else 1
                    text = m["string"].strip().replace("\n", ", ")
                    rows.add((text, on or "", sign, int(fractured), name))
    with open(TARGET, "w", encoding="utf-8", newline="\n") as f:
        f.write(HEADER + "text\ton\tsign\tfractured\tid\n")
        for row in sorted(rows):
            f.write("\t".join(map(str, row)) + "\n")
    print(len(rows), "rows")


main()
