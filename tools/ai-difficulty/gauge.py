"""Gauge TOTAL per note and judge rank of every chart, from a copy of the BMZ library database.

Usage: gauge.py library.db  (writes gauge.pkl)
TOTAL per note is clamped to 0.15-0.40, as BMZ does: charts outside that range are exceptions.
"""
import sqlite3
import sys

import pandas as pd

db = sqlite3.connect(f"file:{sys.argv[1]}?mode=ro", uri=True)
d = pd.read_sql("select lower(md5) md5, gauge_total, total_notes, judge_rank from charts", db).drop_duplicates("md5")
d["total_per_note"] = (d.gauge_total / d.total_notes.clip(lower=1)).clip(0.15, 0.40)
d[["md5", "total_per_note", "judge_rank"]].to_pickle("gauge.pkl")
print(len(d))
