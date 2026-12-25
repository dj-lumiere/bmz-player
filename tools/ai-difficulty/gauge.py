"""Gauge TOTAL ratio and judge rank of every chart, from a copy of the BMZ library database.

Usage: gauge.py library.db  (writes gauge.pkl)
The ratio is gauge TOTAL over beatoraja's default TOTAL for the note count. Training uses the real ratio,
prediction sets it to 1 (the level with a normal TOTAL).
"""
import sqlite3
import sys

import numpy as np
import pandas as pd

db = sqlite3.connect(f"file:{sys.argv[1]}?mode=ro", uri=True)
d = pd.read_sql("select lower(md5) md5, gauge_total, total_notes, judge_rank from charts", db).drop_duplicates("md5")
n = d.total_notes.astype(float)
default = np.maximum(260.0, 7.605 * n / (0.01 * n + 6.5))
d["total_ratio"] = (d.gauge_total / default).clip(0.2, 5.0)
d[["md5", "total_ratio", "judge_rank"]].to_pickle("gauge.pkl")
print(len(d))
