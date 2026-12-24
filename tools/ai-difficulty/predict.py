"""Train on every labelled chart and predict every local chart, then write the prediction files.

Outputs in out/:
  ai_difficulty.json        md5 -> {mode, value (continuous scale of train.py), level (table label)}
  ai7k/, ai14k/, ai9k/      bmstable folders (header.json, data.json) of the AI prediction tables
"""
import json
import math
import os

import lightgbm as lgb
import numpy as np
import pandas as pd

from sklearn.linear_model import HuberRegressor
from sklearn.model_selection import GroupKFold

from train import MODE_OF, build_labels

LINEAR = ["ergo_mean_max", "ergo_mean_avg", "ergo_d2_p90_max", "awk_frac_max"]

PARAMS = dict(objective="regression_l1", learning_rate=0.03, num_leaves=31, min_data_in_leaf=20,
              feature_fraction=0.5, bagging_fraction=0.8, bagging_freq=1, lambda_l2=1.0, verbose=-1)


def half(x):
    """Rounds to 0.5 steps, written without a trailing .0 for whole levels (7, 7.5)."""
    r = math.floor(x * 2 + 0.5) / 2
    return f"{r:.1f}" if r != int(r) else f"{int(r)}"


def label_7(v):
    """Stardust 1-13, Starlight 0-13, Satellite 0-12, Stella 0- (continuous scale of train.py), 0.5 steps."""
    if v < 12.75:
        return f"ξ{half(max(1.0, v))}"
    if v < 24.75:
        return f"sr{half(v - 12)}"
    if v < 36.75:
        return f"sl{half(v - 24)}"
    return f"st{half(max(0.0, v - 37))}"


def label_14(v):
    """δ1-11, ★1-10, ★★1-12 (11, 21 and 33 on the scale are δ11, ★10 and ★★12), 0.5 steps."""
    if v < 11.75:
        return f"δ{half(max(1.0, min(v, 11.0)))}"
    if v < 21.75:
        return f"★{half(max(1.0, min(v - 11, 10.0)))}"
    return f"★★{half(max(1.0, v - 21))}"


def label_9(v):
    """PMS database Lv1-45, then the insane database from 0, 0.5 steps."""
    if v < 45.75:
        return f"Lv{half(max(1.0, v))}"
    return f"●{half(max(0.0, v - 45))}"


LABEL = {"7": label_7, "14": label_14, "9": label_9}
TABLE = {"7": ("AI 7K (Melodia)", "ai7"), "14": ("AI 14K (Melodia)", "ai14"), "9": ("AI 9K (Melodia)", "ai9")}


def level_order(group, values):
    seen = {}
    for v in sorted(values):
        seen.setdefault(LABEL[group](v), None)
    return list(seen)


def main():
    index = json.load(open("dataset_index.json", encoding="utf-8"))
    pindex = json.load(open("predict_index.json", encoding="utf-8"))
    feats = pd.concat([pd.read_pickle("features.pkl"), pd.read_pickle("pfeatures.pkl")], ignore_index=True)
    feats["md5"] = feats["file"].str.extract(r"([0-9a-f]{32})")
    feats = feats.drop_duplicates("md5")
    labels = build_labels(index)
    import sqlite3
    db = sqlite3.connect("file:library.db?mode=ro", uri=True)
    meta = {m: (t, a) for m, t, a in db.execute("select lower(md5), title || case when subtitle='' then '' else ' ' || subtitle end, artist from charts")}
    os.makedirs("out", exist_ok=True)
    result = {}
    for group in ("7", "14", "9"):
        mode = MODE_OF[group]
        lab = labels[labels.group == group].merge(feats, on="md5")
        lab = lab[lab["mode"] == mode]
        cols = lab.drop(columns=["md5", "group", "y", "folder", "file", "mode"]).astype(float)
        cols = cols.loc[:, cols.notna().mean() > 0.05].columns
        X = lab[cols].astype(float).reset_index(drop=True)
        y = lab["y"].values
        model = lgb.train(PARAMS, lgb.Dataset(X, y), num_boost_round=1500)
        model.save_model(f"out/model_{group}.txt")
        # linear correction on the ergonomic scores, fitted on the out-of-fold residual: trees stop at the
        # most awkward chart they saw, a line keeps rising past it
        oof = np.zeros(len(X))
        for tr, te in GroupKFold(n_splits=5).split(X, y, lab["folder"].values):
            m = lgb.train(PARAMS, lgb.Dataset(X.iloc[tr], y[tr]), num_boost_round=1500)
            oof[te] = m.predict(X.iloc[te])
        E = lab.reindex(columns=LINEAR).astype(float).fillna(0).values
        h = HuberRegressor(max_iter=1000).fit(E, y - oof)
        correction = {"features": LINEAR, "coef": [float(c) for c in h.coef_], "intercept": float(h.intercept_)}
        json.dump(correction, open(f"out/correction_{group}.json", "w"), indent=1)
        allf = feats[feats["mode"] == mode]
        pred = model.predict(allf[cols].astype(float))
        pred = pred + h.predict(allf.reindex(columns=LINEAR).astype(float).fillna(0).values)
        entries = []
        for md5, v in zip(allf["md5"], pred):
            level = LABEL[group](v)
            result[md5] = {"mode": mode, "value": round(float(v), 3), "level": level}
            title, artist = meta.get(md5, ("", ""))
            entries.append({"md5": md5, "level": level, "title": title, "artist": artist, "value": round(float(v), 2)})
        entries.sort(key=lambda e: e["value"])
        name, symbol = TABLE[group]
        folder = f"out/{symbol}"
        os.makedirs(folder, exist_ok=True)
        header = {"name": name, "symbol": symbol, "data_url": "data.json",
                  "level_order": level_order(group, pred)}
        json.dump(header, open(f"{folder}/header.json", "w", encoding="utf-8"), ensure_ascii=False, indent=1)
        json.dump(entries, open(f"{folder}/data.json", "w", encoding="utf-8"), ensure_ascii=False)
        with open(f"{folder}/index.html", "w", encoding="utf-8") as fh:
            fh.write(f'<!DOCTYPE html><html><head><meta charset="utf-8"><meta name="bmstable" content="header.json">'
                     f'<title>{name}</title></head><body>{name}: {len(entries)} charts</body></html>\n')
        print(group, len(entries), header["level_order"][:5], "...", header["level_order"][-5:])
    json.dump(result, open("out/ai_difficulty.json", "w", encoding="utf-8"), ensure_ascii=False)


if __name__ == "__main__":
    main()
