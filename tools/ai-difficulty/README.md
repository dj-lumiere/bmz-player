# Melodia AI difficulty tools

Training of the models in `data/ai_models` (LightGBM, one per key mode). BMZ computes the same features in
`crates/bmz-player/src/ai_difficulty_model.rs` and predicts charts that have no value yet at startup.

1. Write the notes of the labelled charts: `cargo run --release -p bmz-chart --example dump_notes -- <charts> > notes.jsonl`
2. `python runfeat.py notes.jsonl features.pkl`
3. `python build_index2.py` writes `dataset_index2.json` from a copy of the library database (`lib2/library.db`)
   and `python gauge.py lib2/library.db` writes `gauge.pkl` (gauge TOTAL per note, judge rank)
4. `python train.py` reports the cross-validated error by key mode (folds by song folder)
5. `python predict.py` trains on every labelled chart and writes `out/` (models, `ai_difficulty.json`, AI tables)

`dataset_index2.json` maps chart MD5 to path, key mode, gauge TOTAL, judge rank and table labels of every
difficulty table in the library (see `build_index2.py`). Charts with gauge TOTAL per note outside 0.15-0.40 are
left out of training. Clear-data estimates (walkure.net 7K EASY, ereter.net DP EC, in `web/`) are mixed into the
labels; that data is used only for training and never redistributed. `eval_clear.py` scores the out-of-fold
predictions against it. Any change of `features.py` must be made in
the Rust features too, and the `dump_features_for_comparison` test checks that both give the same values.
