"""Reading features: BPM changes, stops, scroll and speed changes, measured at the notes.

Usage: timing.py t_notes.jsonl out.pkl  (lines from dump_notes with bpm0 and timing)
The scroll speed of a note is BPM x scroll x speed, relative to the chart's main speed (the speed most notes
are played at). A player sets the green number for the main speed, so notes far from it are hard to read.
"""
import json
import sys
from multiprocessing import Pool

import numpy as np
import pandas as pd


def step_values(times, values, start, at):
    """Value of a step function (start, then values[i] from times[i]) at the times `at`."""
    if len(times) == 0:
        return np.full(len(at), start)
    v = np.concatenate([[start], values])
    return v[np.searchsorted(times, at, side="right")]


def timing_features(rec):
    f = {"file": rec["file"]}
    notes = np.array(rec["notes"], dtype=float).reshape(-1, 3)
    hit = (notes[:, 2] == 0) | (notes[:, 2] == 1)
    t = notes[hit, 0] / 1000.0
    if len(t) < 10:
        return f
    ev = np.array(rec.get("timing", []), dtype=float).reshape(-1, 3)
    et, kind, val = ev[:, 0] / 1000.0, ev[:, 1].astype(int), ev[:, 2]
    bpm0 = float(rec.get("bpm0") or 0.0) or 130.0
    length = max(t[-1] - t[0], 1.0)
    bm, sm, pm = kind == 0, kind == 3, kind == 4
    bpm = np.abs(step_values(et[bm], val[bm], bpm0, t))
    scroll = step_values(et[sm], val[sm], 1.0, t)
    speed = step_values(et[pm], val[pm], 1.0, t)
    v = bpm * scroll * speed
    av = np.abs(v)
    # main speed: the most common speed over the notes (rounded to 1 %)
    pos = av[av > 0]
    if len(pos) == 0:
        return f
    keys, counts = np.unique(np.round(np.log(pos) * 100), return_counts=True)
    main = float(np.exp(keys[np.argmax(counts)] / 100))
    rel = np.where(av > 0, av / main, 1e-3)
    lr = np.log(rel)
    f["sp_main_frac"] = float(np.mean(np.abs(lr) < 0.05))
    f["sp_off10"] = float(np.mean(np.abs(lr) > np.log(1.1)))
    f["sp_slow"] = float(np.mean(rel < 0.7))
    f["sp_fast"] = float(np.mean(rel > 1.4))
    f["sp_vslow"] = float(np.mean(rel < 0.4))
    f["sp_vfast"] = float(np.mean(rel > 2.5))
    f["sp_logstd"] = float(lr.std())
    f["sp_reverse"] = float(np.mean(v < 0))
    # speed changes the player meets: the jump in log speed between consecutive notes, and how many notes
    # follow a change within 1 second
    jumps = np.abs(np.diff(lr))
    big = np.flatnonzero(jumps > np.log(1.15))
    f["sp_changes_per_min"] = float(len(big) / length * 60)
    f["sp_jump_mean"] = float(jumps.mean())
    if len(big):
        ct = t[big + 1]
        j = np.searchsorted(ct, t, side="right") - 1
        since = np.where(j >= 0, t - ct[np.clip(j, 0, None)], 1e9)
        f["sp_after_change1"] = float(np.mean(since < 1.0))
    else:
        f["sp_after_change1"] = 0.0
    # stops
    st = kind == 1
    stop_t, stop_d = et[st], val[st] / 1000.0
    # stops of zero length change nothing on screen
    inside = (stop_t >= t[0] - 1) & (stop_t <= t[-1]) & (stop_d > 0.001)
    stop_t, stop_d = stop_t[inside], stop_d[inside]
    f["stop_per_min"] = float(len(stop_t) / length * 60)
    f["stop_time_frac"] = float(stop_d.sum() / length)
    if len(stop_t):
        j = np.searchsorted(stop_t, t, side="right") - 1
        since = np.where(j >= 0, t - stop_t[np.clip(j, 0, None)] - stop_d[np.clip(j, 0, None)], 1e9)
        f["stop_notes_after05"] = float(np.mean((since >= 0) & (since < 0.5)))
        f["stop_notes_after1"] = float(np.mean((since >= 0) & (since < 1.0)))
        # short stops (under 250 ms) break the rhythm of the scroll more than they give rest
        f["stop_short_per_min"] = float(np.sum(stop_d < 0.25) / length * 60)
    else:
        f["stop_notes_after05"] = f["stop_notes_after1"] = f["stop_short_per_min"] = 0.0
    f["neg_bpm"] = float(np.sum(kind == 2))
    return f


def work(line):
    try:
        return timing_features(json.loads(line))
    except Exception as e:  # one bad chart must not stop the run
        print("error", e, file=sys.stderr)
        return {}


def main():
    src, dst = sys.argv[1], sys.argv[2]
    with open(src, encoding="utf-8") as fh, Pool(7) as p:
        rows = p.map(work, fh, chunksize=50)
    pd.DataFrame(rows).to_pickle(dst)
    print(dst, len(rows), file=sys.stderr)


if __name__ == "__main__":
    main()
