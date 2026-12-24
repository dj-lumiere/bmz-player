"""Train difficulty models per key mode and report cross-validated error.

One continuous scale per mode joins the tables:
  7K:  Stardust 1-13 -> 1-13, Starlight 0-13 -> 12-25, Satellite 0-12 -> 24-36, Stella 0-12 -> 37-49
  14K: δ1-11 -> 1-11, ★1-10 -> 12-21, ★★1-12 -> 22-33. DP insane ★11, ★12, ★13 sit at ★★2, ★★5.5, ★★7.5
       (the charts both tables share)
  9K:  PMS DB 1-45 -> 1-45 (45+ = 45.5), PMS DB insane n -> 45 + n
Folds group charts by song folder, so one song never sits on both sides.
"""
import json
import os
import sys

import lightgbm as lgb
import numpy as np
import pandas as pd
from sklearn.model_selection import GroupKFold

SCALE = {
    "stardust": ("7", lambda v: v),
    "starlight": ("7", lambda v: 12 + v),
    "satellite": ("7", lambda v: 24 + v),
    "stella": ("7", lambda v: 37 + v),
    "delta": ("14", lambda v: v),
    "dpinsane": ("14", lambda v: 11 + v if v <= 10 else {11: 23.0, 12: 26.5, 13: 28.5}.get(v, 21 + v)),
    "dpoverjoy": ("14", lambda v: 21 + v),
    "pmsdb": ("9", lambda v: v),
    "pmsdb_insane": ("9", lambda v: 45 + v),
}
MODE_OF = {"7": "K7", "14": "K14", "9": "K9"}


def level_value(table, level):
    if table == "pmsdb" and level == "45+":
        return 45.5
    try:
        v = float(level)
    except ValueError:
        return None
    if table in ("delta", "dpoverjoy") and v >= 99:
        return None
    return v


def build_labels(index):
    rows = []
    for md5, v in index.items():
        vals = {}
        for table, level in v["labels"]:
            if table not in SCALE:
                continue
            lv = level_value(table, level)
            if lv is None:
                continue
            group, fn = SCALE[table]
            vals.setdefault(group, []).append(fn(lv))
        folder = os.path.dirname(v["path"])
        for group, xs in vals.items():
            rows.append({"md5": md5, "group": group, "y": float(np.mean(xs)), "folder": folder})
    return pd.DataFrame(rows)


def main():
    index = json.load(open("dataset_index.json", encoding="utf-8"))
    feats = pd.read_pickle("features.pkl")
    feats["md5"] = feats["file"].str.extract(r"([0-9a-f]{32})")
    labels = build_labels(index)
    data = labels.merge(feats, on="md5")
    report = {}
    for group in ("7", "14", "9"):
        d = data[(data.group == group) & (data["mode"] == MODE_OF[group])].reset_index(drop=True)
        X = d.drop(columns=["md5", "group", "y", "folder", "file", "mode"]).astype(float)
        X = X.loc[:, X.notna().mean() > 0.05]
        y = d["y"].values
        pred = np.zeros(len(d))
        params = dict(objective="regression_l1", learning_rate=0.03, num_leaves=31, min_data_in_leaf=20,
                      feature_fraction=0.5, bagging_fraction=0.8, bagging_freq=1, lambda_l2=1.0, verbose=-1)
        for tr, te in GroupKFold(n_splits=5).split(X, y, d["folder"]):
            m = lgb.train(params, lgb.Dataset(X.iloc[tr], y[tr]), num_boost_round=1500)
            pred[te] = m.predict(X.iloc[te])
        err = np.abs(pred - y)
        report[group] = dict(n=len(d), mae=float(err.mean()), within1=float(np.mean(err <= 1.0)),
                             within2=float(np.mean(err <= 2.0)))
        print(group, report[group], file=sys.stderr)
        d.assign(pred=pred)[["md5", "y", "pred", "folder"]].to_csv(f"cv_{group}.csv", index=False)
    json.dump(report, open("cv_report.json", "w"), indent=1)


if __name__ == "__main__":
    main()
