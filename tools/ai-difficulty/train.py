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
# Tables placed on a mode's scale through the charts they share with the main tables: each level takes the
# median scale value of those charts, made non-decreasing, and levels without shared charts are interpolated
SECONDARY = {
    "7": ["stardust", "starlight", "insane1", "nginsane", "overjoy", "ngnormal", "normal1", "supernova", "solar",
          "solomon", "dystopia", "scramble", "lnmocha", "luminous"],
    "14": ["dpwhite", "dpblack", "dpyaminabe", "dpshokan"],
    "9": ["pastoral_insane", "pastoral"],
}
# Experiments: DIFFEST_DROP lists tables to leave out, DIFFEST_CLEAR sets CLEAR_WEIGHT
_DROP = set(filter(None, os.environ.get("DIFFEST_DROP", "").split(",")))
SECONDARY = {g: [t for t in ts if t not in _DROP] for g, ts in SECONDARY.items()}
SECONDARY_GROUP = {t: g for g, ts in SECONDARY.items() for t in ts}
# Gauge TOTAL against the default TOTAL for the note count (beatoraja's formula). Charts with any TOTAL are
# trained on, with this ratio as a feature, and every chart is predicted with the ratio set to 1: the level a
# chart would have with a normal TOTAL (Lumi). TOTAL_RATIO is the normal range, used only to score against
# clear data, which does depend on the real TOTAL.
TOTAL_RATIO = (0.55, 1.45)


def default_total(notes):
    return max(260.0, 7.605 * notes / (0.01 * notes + 6.5))
# Clear-data estimates (walkure 7K EASY, ereter DP EC) mapped onto the scale and mixed into the label
CLEAR_WEIGHT = float(os.environ.get("DIFFEST_CLEAR", "0.7"))
MODE_OF = {"7": "K7", "14": "K14", "9": "K9"}

# The top level of these tables holds everything above it (DPBMSと諸感 12 is ★1 and up alike), so it says
# too little to be a label
OPEN_TOP = {"dpshokan": "12"}


def level_value(table, level):
    if table == "pmsdb" and level == "45+":
        return 45.5
    level = str(level).strip()
    if OPEN_TOP.get(table) == level:
        return None
    # 14key闇鍋 writes ★1-10 as 1-10 and ★★1 and up as ★1 and up (the charts it shares with the other DP
    # tables place them so): ★★n is put after 10, and the shared charts map it onto the scale
    if table == "dpyaminabe" and level.startswith("★") and level[1:].isdigit():
        return 10 + float(level[1:])
    if level.upper().startswith("LEVEL "):
        level = level[6:]
    for suffix, step in (("弱", -1 / 3), ("中", 0.0), ("強", 1 / 3), ("+", 1 / 3), ("-", -1 / 3)):
        if level.endswith(suffix) and level[:-1].lstrip("-").replace(".", "", 1).isdigit():
            return float(level[:-1]) + step
    try:
        v = float(level)
    except ValueError:
        return None
    if table in ("delta", "dpoverjoy", "overjoy") and v >= 99:
        return None
    return v


def fit_secondary(index):
    """Level -> scale value for each secondary table (see SECONDARY), from the charts it shares with the main tables."""
    shared = {t: {} for t in SECONDARY_GROUP}
    for v in index.values():
        primary = {}
        for t, l in v["labels"]:
            if t in SCALE and (lv := level_value(t, l)) is not None:
                group, fn = SCALE[t]
                primary.setdefault(group, []).append(fn(lv))
        for t, l in v["labels"]:
            group = SECONDARY_GROUP.get(t)
            if group in primary and (lv := level_value(t, l)) is not None:
                shared[t].setdefault(lv, []).append(float(np.mean(primary[group])))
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
    return float(np.interp(lv, levels, values)) if levels[0] <= lv <= levels[-1] else None


def total_ok(v):
    total, notes = v.get("gauge_total"), v.get("notes")
    if not total or not notes:
        return True
    return TOTAL_RATIO[0] <= total / default_total(notes) <= TOTAL_RATIO[1]


def clear_estimates():
    """md5 -> (group, clear difficulty) from walkure (7K EASY) and ereter (DP EC), on their own scales."""
    out = {}
    if os.path.exists("web/walkure_bms.json"):
        for v in json.load(open("web/walkure_bms.json", encoding="utf-8")).values():
            if v.get("type") == "bms" and v["hoshi"].get("easy") is not None:
                out[v["md5hash"]] = ("7", v["hoshi"]["easy"])
    if os.path.exists("web/ereter_dp.json"):
        for r in json.load(open("web/ereter_dp.json", encoding="utf-8")):
            if r.get("md5") and r.get("ec") is not None:
                out[r["md5"]] = ("14", r["ec"])
    return out


def monotone_map(x, y, bins=25):
    o = np.argsort(x)
    xs, ys = np.asarray(x)[o], np.asarray(y)[o]
    parts = np.array_split(np.arange(len(xs)), min(bins, max(len(xs) // 10, 2)))
    bx = [xs[p].mean() for p in parts]
    by = np.maximum.accumulate([np.median(ys[p]) for p in parts])
    return lambda v: float(np.interp(v, bx, by))


def build_labels(index):
    maps = fit_secondary(index)
    json.dump({t: {"levels": l, "values": v} for t, (l, v) in maps.items()},
              open("secondary.json", "w"), indent=1)
    rows = []
    for md5, v in index.items():
        vals = {}
        for table, level in v["labels"]:
            lv = level_value(table, level)
            if lv is None:
                continue
            if table in SCALE:
                group, fn = SCALE[table]
                vals.setdefault(group, []).append(fn(lv))
        for table, level in v["labels"]:
            group = SECONDARY_GROUP.get(table)
            if group and group not in vals and table in maps and (lv := level_value(table, level)) is not None:
                if (x := secondary_value(maps, table, lv)) is not None:
                    vals.setdefault("s" + group, []).append(x)
        for key in list(vals):
            if key.startswith("s"):
                vals[key[1:]] = vals.pop(key)
        folder = os.path.dirname(v["path"].split("!")[0] if "!" in v["path"] else v["path"])
        for group, xs in vals.items():
            rows.append({"md5": md5, "group": group, "y": float(np.mean(xs)), "folder": folder})
    df = pd.DataFrame(rows)
    clear = clear_estimates()
    for group in ("7", "14"):
        sel = df.index[(df.group == group) & df.md5.map(lambda m: m in clear and clear[m][0] == group)]
        if len(sel) < 50:
            continue
        cx = np.array([clear[m][1] for m in df.loc[sel, "md5"]])
        f = monotone_map(cx, df.loc[sel, "y"].values)
        mapped = np.array([f(x) for x in cx])
        df.loc[sel, "y"] = (1 - CLEAR_WEIGHT) * df.loc[sel, "y"].values + CLEAR_WEIGHT * mapped
        print(group, "clear-data labels", len(sel), file=sys.stderr)
    return df


# Charts with much scratch are few, so the trees barely learn them: they weigh more (DIFFEST_SCRW, 0 = off)
SCRATCH_WEIGHT = float(os.environ.get("DIFFEST_SCRW", "0"))


def sample_weights(d):
    if SCRATCH_WEIGHT <= 0 or "scratch_frac" not in d:
        return np.ones(len(d))
    s = d["scratch_frac"].astype(float).fillna(0).values
    return 1.0 + SCRATCH_WEIGHT * np.clip(s - 0.1, 0, None)


def load_features():
    """Note features of every chart (features.py), with gauge TOTAL ratio and judge rank from the library
    (gauge.pkl: TOTAL over the default TOTAL for the note count)."""
    feats = pd.concat([pd.read_pickle(f) for f in ("features.pkl", "pfeatures.pkl", "features4.pkl") if os.path.exists(f)],
                      ignore_index=True)
    feats["md5"] = feats["file"].str.extract(r"([0-9a-f]{32})")
    feats = feats.drop_duplicates("md5")
    # reading features from timing.py (BPM, stops, scroll), when DIFFEST_TIMING is set
    if os.environ.get("DIFFEST_TIMING"):
        tf = pd.concat([pd.read_pickle(f) for f in ("tf_notes.pkl", "tf_pnotes.pkl", "tf_notes4.pkl") if os.path.exists(f)],
                       ignore_index=True)
        tf["md5"] = tf["file"].str.extract(r"([0-9a-f]{32})")
        feats = feats.merge(tf.drop(columns=["file"]).drop_duplicates("md5"), on="md5", how="left")
    if os.path.exists("gauge.pkl"):
        feats = feats.merge(pd.read_pickle("gauge.pkl"), on="md5", how="left")
    return feats


def main():
    index = json.load(open("dataset_index2.json", encoding="utf-8"))
    feats = load_features()
    # hand features from hands.py (the placement solver), when DIFFEST_HANDS is set
    if os.environ.get("DIFFEST_HANDS"):
        hf = pd.concat([pd.read_pickle(f) for f in ("h_notes.pkl", "h_pnotes.pkl", "h_notes4.pkl") if os.path.exists(f)],
                       ignore_index=True)
        hf["md5"] = hf["file"].str.extract(r"([0-9a-f]{32})")
        hf = hf.drop(columns=["file"]).drop_duplicates("md5")
        feats = feats.merge(hf, on="md5", how="left")
    labels = build_labels(index)
    data = labels.merge(feats, on="md5")
    report = {}
    for group in os.environ.get("DIFFEST_GROUPS", "7,14,9").split(","):
        d = data[(data.group == group) & (data["mode"] == MODE_OF[group])].reset_index(drop=True)
        X = d.drop(columns=["md5", "group", "y", "folder", "file", "mode"]).apply(pd.to_numeric, errors="coerce").astype(float)
        X = X.loc[:, X.notna().mean() > 0.05]
        y = d["y"].values
        pred = np.zeros(len(d))
        w = sample_weights(d)
        params = dict(objective="regression_l1", learning_rate=0.03, num_leaves=31, min_data_in_leaf=20,
                      feature_fraction=0.5, bagging_fraction=0.8, bagging_freq=1, lambda_l2=1.0, verbose=-1, num_threads=int(os.environ.get("DIFFEST_THREADS", "4")))
        for tr, te in GroupKFold(n_splits=5).split(X, y, d["folder"]):
            m = lgb.train(params, lgb.Dataset(X.iloc[tr], y[tr], weight=w[tr]), num_boost_round=1500)
            pred[te] = m.predict(X.iloc[te])
        err = np.abs(pred - y)
        report[group] = dict(n=len(d), mae=float(err.mean()), within1=float(np.mean(err <= 1.0)),
                             within2=float(np.mean(err <= 2.0)))
        print(group, report[group], file=sys.stderr)
        d.assign(pred=pred)[["md5", "y", "pred", "folder"]].to_csv(f"cv_{group}.csv", index=False)
    json.dump(report, open("cv_report.json", "w"), indent=1)


if __name__ == "__main__":
    main()
