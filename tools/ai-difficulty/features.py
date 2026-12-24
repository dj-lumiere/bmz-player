"""Chart features for difficulty estimation, from the dump_notes JSON lines.

Usage: features.py notes.jsonl features.parquet
Lanes follow bmz-core: 0 scratch, 1-7 keys, 8-14 2P keys (8, 9 are PMS keys 8, 9), 15 2P scratch.
"""
import json
import sys

import numpy as np
import pandas as pd

KEYS7 = [1, 2, 3, 4, 5, 6, 7]
LEFT7, RIGHT7 = [0, 1, 2, 3], [5, 6, 7]


def window_density(t, width):
    """Notes inside a window of `width` seconds starting at every note."""
    if len(t) == 0:
        return np.zeros(1)
    j = np.searchsorted(t, t + width, side="left")
    return (j - np.arange(len(t))) / width


def strain(t, half_life):
    """Exponentially decayed note count at every note (a running load)."""
    if len(t) == 0:
        return np.zeros(1)
    out = np.empty(len(t))
    s, prev = 0.0, t[0]
    k = np.log(2) / half_life
    for i, x in enumerate(t):
        s = s * np.exp(-k * (x - prev)) + 1.0
        prev = x
        out[i] = s
    return out


def pct(a, qs):
    return [float(np.percentile(a, q)) if len(a) else 0.0 for q in qs]


def group_features(prefix, t, lanes, f):
    """Density, strain, chord and jack features of one set of notes."""
    n = len(t)
    f[prefix + "n"] = n
    if n < 2:
        return
    length = max(t[-1] - t[0], 1.0)
    f[prefix + "avg_density"] = n / length
    for w in (0.5, 1.0, 2.0, 4.0, 8.0):
        d = window_density(t, w)
        p50, p90, p95, p99, mx = pct(d, (50, 90, 95, 99, 100))
        f[f"{prefix}d{w}_p50"], f[f"{prefix}d{w}_p90"] = p50, p90
        f[f"{prefix}d{w}_p95"], f[f"{prefix}d{w}_p99"], f[f"{prefix}d{w}_max"] = p95, p99, mx
    for hl in (0.5, 2.0, 8.0):
        s = strain(t, hl)
        p90, p99, mx = pct(s, (90, 99, 100))
        f[f"{prefix}s{hl}_p90"], f[f"{prefix}s{hl}_p99"], f[f"{prefix}s{hl}_max"] = p90, p99, mx
    # chords: notes within 2 ms count as one press
    onset_break = np.concatenate([[True], np.diff(t) > 0.002])
    ids = np.cumsum(onset_break)
    sizes = np.bincount(ids)[1:]
    f[prefix + "onsets"] = len(sizes)
    f[prefix + "chord2"] = float(np.mean(sizes == 2))
    f[prefix + "chord3"] = float(np.mean(sizes == 3))
    f[prefix + "chord4p"] = float(np.mean(sizes >= 4))
    f[prefix + "chord_max"] = int(sizes.max())
    gaps = np.diff(t[onset_break])
    gaps = gaps[gaps > 0]
    if len(gaps):
        g10, g50 = pct(gaps, (10, 50))
        f[prefix + "gap_p10"], f[prefix + "gap_p50"] = g10, g50
        f[prefix + "gap_lt80"] = float(np.mean(gaps < 0.08))
        f[prefix + "gap_lt120"] = float(np.mean(gaps < 0.12))
    # jacks: the same lane again soon
    jack = []
    for lane in np.unique(lanes):
        lt = t[lanes == lane]
        if len(lt) > 1:
            jack.append(np.diff(lt))
    if jack:
        j = np.concatenate(jack)
        j = j[j > 0]
        if len(j):
            f[prefix + "jack_p5"], f[prefix + "jack_p25"] = pct(j, (5, 25))
            f[prefix + "jack_lt150"] = float(np.mean(j < 0.15))
            f[prefix + "jack_lt250"] = float(np.mean(j < 0.25))
    # lane changes between consecutive onsets: distance in lanes
    if len(lanes) > 2:
        mv = np.abs(np.diff(lanes.astype(float)))
        f[prefix + "move_mean"] = float(mv.mean())
        # fast and far: the next note within 150 ms and 4 or more lanes away
        dt = np.diff(t)
        f[prefix + "fast_far"] = float(np.mean((dt < 0.15) & (dt > 0.002) & (mv >= 4)))
    # chord span: the distance between the outer lanes of a press with two or more notes
    spans = []
    start = 0
    for i in range(1, len(t) + 1):
        if i == len(t) or t[i] - t[i - 1] > 0.002:
            if i - start >= 2:
                spans.append(float(lanes[start:i].max() - lanes[start:i].min()))
            start = i
    if spans:
        f[prefix + "span_mean"] = float(np.mean(spans))
        f[prefix + "span_p90"] = float(np.percentile(spans, 90))
        f[prefix + "span_wide"] = float(np.mean(np.array(spans) >= 4))


def near_any(a, b, within):
    """Fraction of the times in a with a time of b within `within` seconds."""
    if len(a) == 0 or len(b) == 0:
        return 0.0
    j = np.searchsorted(b, a)
    lo = np.abs(b[np.clip(j - 1, 0, len(b) - 1)] - a)
    hi = np.abs(b[np.clip(j, 0, len(b) - 1)] - a)
    return float(np.mean(np.minimum(lo, hi) <= within))


def sp_awkward(t, lanes, f):
    """Single play: scratch with the far keys of the scratch hand (5-7)."""
    st = t[lanes == 0]
    f["scr_far_keys"] = near_any(st, t[np.isin(lanes, [5, 6, 7])], 0.06) if len(st) else 0.0


def dp_awkward(t, lanes, f):
    """Double play: both scratches together, a scratch with the far keys of its hand, fast side switches."""
    s1, s2 = t[lanes == 0], t[lanes == 15]
    f["dual_scratch"] = near_any(s1, s2, 0.03) if len(s1) else 0.0
    f["scr1_far_keys"] = near_any(s1, t[np.isin(lanes, [5, 6, 7])], 0.06) if len(s1) else 0.0
    f["scr2_far_keys"] = near_any(s2, t[np.isin(lanes, [8, 9, 10])], 0.06) if len(s2) else 0.0
    side = (lanes >= 8).astype(int)
    if len(t) > 2:
        dt = np.diff(t)
        f["side_switch_fast"] = float(np.mean((np.diff(side) != 0) & (dt < 0.12) & (dt > 0.002)))
    # inner keys of both sides (P1 6-7 with P2 1-2) pressed together, the hands meet in the middle
    f["dp_inner_both"] = near_any(t[np.isin(lanes, [6, 7])], t[np.isin(lanes, [8, 9])], 0.03)


def pms_awkward(t, lanes, f):
    """Pop'n: both hands busy, the centre key between them, hand crossings."""
    lt, rt, mt = t[np.isin(lanes, [1, 2, 3, 4])], t[np.isin(lanes, [6, 7, 8, 9])], t[lanes == 5]
    f["pms_both_hands"] = near_any(lt, rt, 0.03) if len(lt) else 0.0
    # the centre key with notes on both sides within 120 ms
    if len(mt):
        f["pms_mid_sandwich"] = float(np.mean([
            near_any(np.array([x]), lt, 0.12) * near_any(np.array([x]), rt, 0.12) for x in mt]))
    # crossing: a left key right after a far right key (or the other way) within 150 ms,
    # 1-2 after 8-9 and 8-9 after 1-2
    if len(t) > 2:
        dt = np.diff(t)
        a, b = lanes[:-1], lanes[1:]
        cross = ((np.isin(a, [7, 8, 9]) & np.isin(b, [1, 2, 3])) | (np.isin(a, [1, 2, 3]) & np.isin(b, [7, 8, 9])))
        f["pms_cross_fast"] = float(np.mean(cross & (dt < 0.15) & (dt > 0.002)))


def shape_features(prefix, t, keys, top):
    """Chord shapes of one hand set: keys are local key numbers (1-7 or 1-9), top the keys of the upper row.
    Awkward: three or more keys, both rows, a free key inside (2356, 1245). Pairs: two adjacent pairs with a
    gap between them (2356, 1245, 3467)."""
    chords = []
    start = 0
    for i in range(1, len(t) + 1):
        if i == len(t) or t[i] - t[i - 1] > 0.002:
            if i - start >= 2:
                chords.append((t[start], sorted(set(int(k) for k in keys[start:i]))))
            start = i
    if not chords:
        return
    awk, pairs, gaps, awk_t = 0, 0, 0.0, []
    for x, ks in chords:
        size = len(ks)
        span = ks[-1] - ks[0] + 1
        gap = span - size
        mixed = any(k in top for k in ks) and any(k not in top for k in ks)
        gaps += gap
        if size >= 3 and mixed and gap >= 1:
            awk += 1
            awk_t.append(x)
        starts = [k for k in ks if k + 1 in ks]
        if any(b >= a + 3 for a in starts for b in starts):
            pairs += 1
    n = len(chords)
    # ergonomic score of a chord: adjacent pressed pairs (fingers of both rows squeezed together) times
    # free keys inside it (fingers held up between them). 2356 scores 2 x 1, 1357 and 1234567 score 0.
    scores, score_t = [], []
    changes, transitions = 0, 0
    prev = None
    for x, ks in chords:
        adj = sum(1 for k in ks if k + 1 in ks)
        holes = (ks[-1] - ks[0] + 1) - len(ks)
        scores.append(adj * holes)
        score_t.append(x)
        if len(ks) >= 3:
            if prev is not None and x - prev[0] < 0.2:
                transitions += 1
                if ks != prev[1]:
                    changes += 1
            prev = (x, ks)
    sc = np.array(scores, dtype=float)
    st = np.array(score_t)
    f_ = {}
    f_[prefix + "ergo_mean"] = float(sc.mean())
    f_[prefix + "ergo_p90"] = float(np.percentile(sc, 90))
    j = np.searchsorted(st, st + 2.0, side="left")
    csum = np.concatenate([[0.0], np.cumsum(sc)])
    win = csum[j] - csum[np.arange(len(st))]
    f_[prefix + "ergo_d2_p90"] = float(np.percentile(win, 90))
    f_[prefix + "ergo_d2_max"] = float(win.max())
    f_[prefix + "shape_change_fast"] = changes / transitions if transitions else 0.0
    f_[prefix + "awk_frac"] = awk / n
    f_[prefix + "pairs_frac"] = pairs / n
    f_[prefix + "gap_mean_chord"] = gaps / n
    if awk_t:
        d = window_density(np.array(awk_t), 2.0)
        f_[prefix + "awk_d2_p90"] = float(np.percentile(d, 90))
        f_[prefix + "awk_d2_max"] = float(d.max())
    return f_


def chart_features(rec):
    notes = np.array(rec["notes"], dtype=float).reshape(-1, 3)
    f = {"file": rec["file"], "mode": rec["mode"]}
    if len(notes) == 0:
        return f
    t_all, lane_all, kind_all = notes[:, 0] / 1000.0, notes[:, 1].astype(int), notes[:, 2].astype(int)
    hit = (kind_all == 0) | (kind_all == 1)
    t, lanes = t_all[hit], lane_all[hit]
    f["length"] = float(t[-1] - t[0]) if len(t) else 0.0
    f["mines"] = int(np.sum(kind_all == 3))
    # long notes
    starts = np.sum(kind_all == 1)
    f["ln_frac"] = float(starts / max(len(t), 1))
    ln_len = []
    open_ = {}
    for x, lane, k in zip(t_all, lane_all, kind_all):
        if k == 1:
            open_[lane] = x
        elif k == 2 and lane in open_:
            ln_len.append(x - open_.pop(lane))
    if ln_len:
        f["ln_len_mean"] = float(np.mean(ln_len))
        f["ln_len_p90"] = float(np.percentile(ln_len, 90))
        f["ln_total_frac"] = float(np.sum(ln_len) / max(f["length"], 1.0))
    group_features("all_", t, lanes, f)
    mode = rec["mode"]
    if mode in ("K7", "K14", "K5", "K10"):
        scr = (lanes == 0) | (lanes == 15)
        f["scratch_frac"] = float(np.mean(scr))
        group_features("scr_", t[scr], lanes[scr], f)
        if scr.any() and (~scr).any():
            # scratch with keys within 60 ms
            kt = t[~scr]
            st = t[scr]
            j = np.searchsorted(kt, st)
            near = np.minimum(np.abs(kt[np.clip(j, 0, len(kt) - 1)] - st), np.abs(kt[np.clip(j - 1, 0, len(kt) - 1)] - st))
            f["scr_with_keys"] = float(np.mean(near < 0.06))
        sides = [(1, list(range(0, 8)))] + ([(2, list(range(8, 16)))] if mode in ("K14", "K10") else [])
        for side in [1, 2] if mode in ("K14", "K10") else [1]:
            base = 0 if side == 1 else 7
            m = np.isin(lanes, [base + k for k in range(1, 8)])
            sf = shape_features(f"p{side}_", t[m], lanes[m] - base, {2, 4, 6})
            if sf:
                f.update(sf)
        for side, lanes_of_side in sides:
            m = np.isin(lanes, lanes_of_side)
            group_features(f"p{side}_", t[m], lanes[m], f)
            base = 0 if side == 1 else 8
            left = np.isin(lanes, [base + x for x in (0, 1, 2, 3)] if side == 1 else [8, 9, 10, 11])
            right = np.isin(lanes, [5, 6, 7] if side == 1 else [12, 13, 14, 15])
            group_features(f"p{side}L_", t[left], lanes[left], f)
            group_features(f"p{side}R_", t[right], lanes[right], f)
        if mode in ("K14", "K10"):
            p1 = np.isin(lanes, range(0, 8)).sum()
            p2 = np.isin(lanes, range(8, 16)).sum()
            f["side_balance"] = float(min(p1, p2) / max(p1 + p2, 1))
            dp_awkward(t, lanes, f)
        else:
            sp_awkward(t, lanes, f)
    elif mode == "K9":
        left = np.isin(lanes, [1, 2, 3, 4])
        right = np.isin(lanes, [6, 7, 8, 9])
        group_features("L_", t[left], lanes[left], f)
        group_features("R_", t[right], lanes[right], f)
        group_features("mid_", t[lanes == 5], lanes[lanes == 5], f)
        pms_awkward(t, lanes, f)
        m = (lanes >= 1) & (lanes <= 9)
        sf = shape_features("pms_", t[m], lanes[m], {2, 4, 6, 8})
        if sf:
            f.update(sf)
    # the ergonomic scores over both sides: the larger one and the mean (sides without chords count 0)
    sides = [k for k in ("p1_", "p2_", "pms_") if k + "ergo_mean" in f] or []
    if sides:
        for name in ("ergo_mean", "ergo_d2_p90", "awk_frac"):
            vals = [f.get(k + name, 0.0) for k in sides]
            f[name + "_max"] = float(max(vals))
            f[name + "_avg"] = float(sum(vals) / len(vals))
    return f


def main():
    src, dst = sys.argv[1], sys.argv[2]
    rows = []
    with open(src, encoding="utf-8") as fh:
        for i, line in enumerate(fh):
            rows.append(chart_features(json.loads(line)))
            if i % 2000 == 0:
                print(i, file=sys.stderr)
    pd.DataFrame(rows).to_pickle(dst)


if __name__ == "__main__":
    main()
