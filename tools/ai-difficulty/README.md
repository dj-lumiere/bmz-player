# Melodia AI difficulty tools

Training of the models in `data/ai_models` (LightGBM, one per key mode). BMZ computes the same features in
`crates/bmz-player/src/ai_difficulty_model.rs` and predicts charts that have no value yet at startup.

1. Write the notes of the labelled charts: `cargo run --release -p bmz-chart --example dump_notes -- <charts> > notes.jsonl`
2. `python runfeat.py notes.jsonl features.pkl`
3. `python train.py` reports the cross-validated error by key mode (folds by song folder)
4. `python predict.py` trains on every labelled chart and writes `out/` (models, `ai_difficulty.json`, AI tables)

`dataset_index.json` maps chart MD5 to path, key mode and table labels: Stardust, Starlight, Satellite, Stella
(7K), delta, DP insane, DP Overjoy (14K) and the PMS databases (9K). Any change of `features.py` must be made in
the Rust features too, and the `dump_features_for_comparison` test checks that both give the same values.
