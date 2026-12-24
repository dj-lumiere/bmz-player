import json, sys
from multiprocessing import Pool
import pandas as pd
sys.path.insert(0,'.')
import features
def work(line): return features.chart_features(json.loads(line))
src,dst=sys.argv[1],sys.argv[2]
with open(src,encoding='utf-8') as fh, Pool(6) as p:
    rows=p.map(work, fh, chunksize=50)
pd.DataFrame(rows).to_pickle(dst); print(dst,len(rows))
