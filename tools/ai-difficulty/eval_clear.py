"""Out-of-fold predictions (cv_<group>.csv) against the clear-data estimates, after a monotone map."""
import json
import sys

import numpy as np
import pandas as pd

from train import clear_estimates, monotone_map

idx = json.load(open("dataset_index2.json", encoding="utf-8"))
clear = clear_estimates()
for group in ("7", "14"):
    cv = pd.read_csv(f"cv_{group}.csv")
    cv = cv[cv.md5.map(lambda m: m in clear and clear[m][0] == group)]
    tpn = cv.md5.map(lambda m: (idx.get(m, {}).get("gauge_total") or 0) / max(idx.get(m, {}).get("notes") or 1, 1))
    cv = cv[(tpn >= 0.15) & (tpn <= 0.40)]
    cx = np.array([clear[m][1] for m in cv.md5])
    f = monotone_map(cv.pred.values, cx)
    r = cx - np.array([f(p) for p in cv.pred.values])
    print(sys.argv[1] if len(sys.argv) > 1 else "", group, "n", len(r), "MAE vs clear %.2f" % np.abs(r).mean(),
          "within1 %.0f%%" % (100 * np.mean(np.abs(r) <= 1)))
