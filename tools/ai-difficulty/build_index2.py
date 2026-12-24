"""Dataset index from the BMZ library DB: md5 -> path, mode, TOTAL facts and every table label."""
import json
import sqlite3

TABLES = {1: "nginsane", 2: "ngnormal", 3: "overjoy", 4: "satellite", 5: "stella", 6: "normal1", 7: "insane1",
          8: "supernova", 9: "solar", 10: "sara3", 11: "solomon", 12: "luminous", 13: "delta", 14: "dpinsane",
          15: "dpstella", 16: "dpsatellite", 17: "pmsdb", 18: "pmsdb_insane", 19: "scramble", 20: "dystopia",
          21: "pastoral_insane", 22: "pastoral", 23: "ue4", 24: "ue6", 25: "ue8", 26: "aery5", 27: "lnmocha",
          28: "stardust", 29: "starlight", 30: "dpshokan", 31: "dpwhite", 32: "dpblack", 33: "dpyaminabe",
          37: "dpoverjoy", 39: "newstarlight"}

c = sqlite3.connect("file:lib2/library.db?mode=ro", uri=True)
labels = {}
for tid, md5, level in c.execute("select table_id, md5, level from difficulty_table_entries"):
    if tid in TABLES and md5:
        labels.setdefault(md5.lower(), []).append([TABLES[tid], level])
index = {}
q = """select ch.md5, ch.mode, ch.bms_total, ch.gauge_total, ch.judge_rank, ch.total_notes, f.path
       from charts ch join chart_file_links l on l.chart_id = ch.id join chart_files f on f.id = l.chart_file_id"""
for md5, mode, bms_total, gauge_total, rank, notes, path in c.execute(q):
    md5 = (md5 or "").lower()
    if md5 not in labels or md5 in index and "!" not in index[md5]["path"]:
        continue
    index[md5] = {"path": path, "mode": mode, "bms_total": bms_total, "gauge_total": gauge_total,
                  "rank": rank, "notes": notes, "labels": labels[md5]}
json.dump(index, open("dataset_index2.json", "w", encoding="utf-8"), ensure_ascii=False)
old = json.load(open("dataset_index.json", encoding="utf-8"))
import collections
cnt = collections.Counter()
for md5, v in index.items():
    archived = "!" in v["path"]
    for t, _ in v["labels"]:
        cnt[(t, v["mode"], "archive" if archived else ("have" if md5 in old else "new"))] += 1
for k in sorted(cnt):
    print(k, cnt[k])
print("charts", len(index), "old", len(old), "old kept", sum(m in index for m in old))
