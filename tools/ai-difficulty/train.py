"""Train difficulty models per key mode and report cross-validated error.

One continuous scale per mode joins the tables:
  7K:  the normal and insane scale, ☆1-12 -> 1-12 and ★n -> 12 + n. Stardust ξ1-13 splits ☆1-6 (ξ1-13 -> 1-7),
       Starlight sr0-13 splits ☆7-12 (-> 7-12), as their pages say. Satellite sits at the median ☆/★ level of
       the charts it shares with the normal, insane and NEW GENERATION tables. Stella starts right after it,
       1.6 a level (the insane tables end at ★25, so they cannot place Stella)
  14K: δ1-11 -> 1-11, ★1-10 -> 12-21, ★★1-14 -> 22-35. DP insane ★11, ★12, ★13 sit at ★★2, ★★5.5, ★★7.5
       (the charts both tables share)
  9K:  PMS DB 1-45 -> 1-45 (45+ = 45.5), PMS DB insane n -> 46 + n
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
    # 7K is the Stellaverse scale: New Starlight sr1-12 -> 1-12, Satellite sl0-12 -> 13-25 (sl0 right after sr12,
    # stellabms.xyz/introduce), Stella st n -> 26 + n (st0 right after sl12, as Lumi wants it)
    "newstarlight": ("7", lambda v: v),
    "satellite": ("7", lambda v: 13 + v),
    "stella": ("7", lambda v: 26 + v),
    "delta": ("14", lambda v: v),
    "dpinsane": ("14", lambda v: 11 + v if v <= 10 else {11: 23.0, 12: 26.5, 13: 28.5}.get(v, 21 + v)),
    "dpoverjoy": ("14", lambda v: 21 + v),
    # DP Satellite and DP Stella as stellabms.xyz/introduce places them: DPsl0 = δ11, DPsl1-10 = ★1-10,
    # DPst0 = ★★1-2, DPst1 = ★★3-4, DPst2-5 = ★★5-8, DPst6 = ★★9 and up
    "dpsatellite": ("14", lambda v: 11 + v),
    "dpstella": ("14", lambda v: {0: 22.5, 1: 24.5}.get(v, 24 + v)),
    "pmsdb": ("9", lambda v: v),
    "pmsdb_insane": ("9", lambda v: 46 + v),  # ●0 right after Lv45+ (45.5)
}
# 7K tables placed on the Stellaverse scale through the charts they share with it: each level takes the
# median scale value of those charts, made non-decreasing, and levels without shared charts are interpolated
SECONDARY_7 = ["stardust", "starlight", "insane1", "nginsane", "overjoy"]
MODE_OF = {"7": "K7", "14": "K14", "9": "K9"}

def level_value(table, level):
    if table == "pmsdb" and level == "45+":
        return 45.5
    try:
        v = float(level)
    except ValueError:
        return None
    if table in ("delta", "dpoverjoy", "overjoy") and v >= 99:
        return None
    return v


def fit_secondary(index):
    """Level -> Stellaverse value for each secondary 7K table (see SECONDARY_7)."""
    shared = {t: {} for t in SECONDARY_7}
    for v in index.values():
        primary = [SCALE[t][1](lv) for t, l in v["labels"]
                   if t in SCALE and SCALE[t][0] == "7" and (lv := level_value(t, l)) is not None]
        if not primary:
            continue
        target = float(np.mean(primary))
        for t, l in v["labels"]:
            if t in shared and (lv := level_value(t, l)) is not None:
                shared[t].setdefault(lv, []).append(target)
    maps = {}
    for t, by_level in shared.items():
        levels = sorted(k for k, xs in by_level.items() if len(xs) >= 3)
        if len(levels) < 2:
            continue
        med = np.maximum.accumulate([float(np.median(by_level[k])) for k in levels])
        maps[t] = (levels, [float(x) for x in med])
    return maps


def secondary_value(maps, table, lv):
    levels, values = maps[table]
    return float(np.interp(lv, levels, values, left=None, right=None)) if levels[0] <= lv <= levels[-1] else None


def build_labels(index):
    maps = fit_secondary(index)
    json.dump({t: {"levels": l, "values": v} for t, (l, v) in maps.items()},
              open("secondary_7.json", "w"), indent=1)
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
        if "7" not in vals:
            mapped = [x for table, level in v["labels"] if table in maps
                      and (lv := level_value(table, level)) is not None
                      and (x := secondary_value(maps, table, lv)) is not None]
            if mapped:
                vals["7"] = mapped
        folder = os.path.dirname(v["path"])
        for group, xs in vals.items():
            rows.append({"md5": md5, "group": group, "y": float(np.mean(xs)), "folder": folder})
    return pd.DataFrame(rows)


def main():
    index = json.load(open("dataset_index.json", encoding="utf-8"))
    feats = pd.concat([pd.read_pickle("features.pkl"), pd.read_pickle("pfeatures.pkl")], ignore_index=True)
    feats["md5"] = feats["file"].str.extract(r"([0-9a-f]{32})")
    feats = feats.drop_duplicates("md5")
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
