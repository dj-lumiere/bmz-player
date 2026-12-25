//! The Melodia AI difficulty model: chart features and LightGBM tree evaluation in Rust, so a new chart
//! is predicted without the Python tools.
//!
//! The features follow `features.py` of the training tools exactly (same names and formulas), and the
//! models are LightGBM text files (`model_7.txt`, `model_14.txt`, `model_9.txt`) in `ai_models` under
//! the data folder. The value is on the key mode's continuous scale, the label in its table system.

use std::collections::HashMap;
use std::path::Path;

use bmz_chart::model::{NoteKind, PlayableChart};
use bmz_core::lane::KeyMode;
use bmz_render::ai_difficulty::AiDifficulty;

type Features = HashMap<String, f64>;

/// numpy's default (linear) percentile of sorted values.
fn percentile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = q / 100.0 * (sorted.len() - 1) as f64;
    let lo = idx.floor() as usize;
    let hi = idx.ceil() as usize;
    sorted[lo] + (sorted[hi] - sorted[lo]) * (idx - lo as f64)
}

fn sorted(mut values: Vec<f64>) -> Vec<f64> {
    values.sort_by(f64::total_cmp);
    values
}

fn mean_of(values: &[f64], pred: impl Fn(f64) -> bool) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    values.iter().filter(|v| pred(**v)).count() as f64 / values.len() as f64
}

/// Notes inside a window of `width` seconds starting at every note.
fn window_density(t: &[f64], width: f64) -> Vec<f64> {
    let mut out = Vec::with_capacity(t.len());
    let mut j = 0;
    for (i, &x) in t.iter().enumerate() {
        j = j.max(i);
        while j < t.len() && t[j] < x + width {
            j += 1;
        }
        out.push((j - i) as f64 / width);
    }
    out
}

/// Exponentially decayed note count at every note.
fn strain(t: &[f64], half_life: f64) -> Vec<f64> {
    let k = std::f64::consts::LN_2 / half_life;
    let mut s = 0.0;
    let mut prev = t.first().copied().unwrap_or(0.0);
    t.iter()
        .map(|&x| {
            s = s * (-k * (x - prev)).exp() + 1.0;
            prev = x;
            s
        })
        .collect()
}

fn fmt_width(w: f64) -> String {
    format!("{w:.1}")
}

/// Density, strain, chord, gap, jack and movement features of one set of notes (times in seconds).
fn group_features(prefix: &str, t: &[f64], lanes: &[i64], f: &mut Features) {
    let n = t.len();
    f.insert(format!("{prefix}n"), n as f64);
    if n < 2 {
        return;
    }
    let length = (t[n - 1] - t[0]).max(1.0);
    f.insert(format!("{prefix}avg_density"), n as f64 / length);
    for w in [0.5, 1.0, 2.0, 4.0, 8.0] {
        let d = sorted(window_density(t, w));
        let w = fmt_width(w);
        for (name, q) in [("p50", 50.0), ("p90", 90.0), ("p95", 95.0), ("p99", 99.0), ("max", 100.0)] {
            f.insert(format!("{prefix}d{w}_{name}"), percentile(&d, q));
        }
    }
    for hl in [0.5, 2.0, 8.0] {
        let s = sorted(strain(t, hl));
        let hl = fmt_width(hl);
        for (name, q) in [("p90", 90.0), ("p99", 99.0), ("max", 100.0)] {
            f.insert(format!("{prefix}s{hl}_{name}"), percentile(&s, q));
        }
    }
    // chords: notes within 2 ms count as one press
    let mut sizes = Vec::new();
    let mut onset_times = Vec::new();
    for (i, &x) in t.iter().enumerate() {
        if i == 0 || x - t[i - 1] > 0.002 {
            sizes.push(1.0);
            onset_times.push(x);
        } else if let Some(last) = sizes.last_mut() {
            *last += 1.0;
        }
    }
    f.insert(format!("{prefix}onsets"), sizes.len() as f64);
    f.insert(format!("{prefix}chord2"), mean_of(&sizes, |s| s == 2.0));
    f.insert(format!("{prefix}chord3"), mean_of(&sizes, |s| s == 3.0));
    f.insert(format!("{prefix}chord4p"), mean_of(&sizes, |s| s >= 4.0));
    f.insert(format!("{prefix}chord_max"), sizes.iter().copied().fold(0.0, f64::max));
    let gaps: Vec<f64> = onset_times.windows(2).map(|w| w[1] - w[0]).filter(|g| *g > 0.0).collect();
    if !gaps.is_empty() {
        let g = sorted(gaps.clone());
        f.insert(format!("{prefix}gap_p10"), percentile(&g, 10.0));
        f.insert(format!("{prefix}gap_p50"), percentile(&g, 50.0));
        f.insert(format!("{prefix}gap_lt80"), mean_of(&gaps, |x| x < 0.08));
        f.insert(format!("{prefix}gap_lt120"), mean_of(&gaps, |x| x < 0.12));
    }
    // jacks: the same lane again soon
    let mut last_on_lane: HashMap<i64, f64> = HashMap::new();
    let mut jacks = Vec::new();
    for (&x, &lane) in t.iter().zip(lanes) {
        if let Some(prev) = last_on_lane.insert(lane, x) {
            if x - prev > 0.0 {
                jacks.push(x - prev);
            }
        }
    }
    if !jacks.is_empty() {
        let j = sorted(jacks.clone());
        f.insert(format!("{prefix}jack_p5"), percentile(&j, 5.0));
        f.insert(format!("{prefix}jack_p25"), percentile(&j, 25.0));
        f.insert(format!("{prefix}jack_lt150"), mean_of(&jacks, |x| x < 0.15));
        f.insert(format!("{prefix}jack_lt250"), mean_of(&jacks, |x| x < 0.25));
    }
    if lanes.len() > 2 {
        let moves: f64 = lanes.windows(2).map(|w| (w[1] - w[0]).abs() as f64).sum();
        f.insert(format!("{prefix}move_mean"), moves / (lanes.len() - 1) as f64);
        // fast and far: the next note within 150 ms and 4 or more lanes away
        let fast_far = (1..t.len())
            .filter(|&i| {
                let dt = t[i] - t[i - 1];
                dt < 0.15 && dt > 0.002 && (lanes[i] - lanes[i - 1]).abs() >= 4
            })
            .count();
        f.insert(format!("{prefix}fast_far"), fast_far as f64 / (t.len() - 1) as f64);
    }
    // chord span: the distance between the outer lanes of a press with two or more notes
    let mut spans = Vec::new();
    let mut start = 0;
    for i in 1..=t.len() {
        if i == t.len() || t[i] - t[i - 1] > 0.002 {
            if i - start >= 2 {
                let chord = &lanes[start..i];
                let max = chord.iter().max().copied().unwrap_or(0);
                let min = chord.iter().min().copied().unwrap_or(0);
                spans.push((max - min) as f64);
            }
            start = i;
        }
    }
    if !spans.is_empty() {
        f.insert(format!("{prefix}span_mean"), spans.iter().sum::<f64>() / spans.len() as f64);
        f.insert(format!("{prefix}span_p90"), percentile(&sorted(spans.clone()), 90.0));
        f.insert(format!("{prefix}span_wide"), mean_of(&spans, |s| s >= 4.0));
    }
}

/// Fraction of the times in `a` with a time of `b` within `within` seconds (both sorted).
fn near_any(a: &[f64], b: &[f64], within: f64) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let hits = a
        .iter()
        .filter(|&&x| {
            let j = b.partition_point(|&y| y < x);
            let lo = (b[j.saturating_sub(1).min(b.len() - 1)] - x).abs();
            let hi = (b[j.min(b.len() - 1)] - x).abs();
            lo.min(hi) <= within
        })
        .count();
    hits as f64 / a.len() as f64
}

fn times_on(t: &[f64], lanes: &[i64], keep: impl Fn(i64) -> bool) -> Vec<f64> {
    subset(t, lanes, keep).0
}

/// Chord shapes of one hand set: `keys` are local key numbers (1-7 or 1-9), `top` the keys of the upper
/// row. Awkward: three or more keys, both rows, a free key inside (2356, 1245). Pairs: two adjacent
/// pairs with a gap between them (2356, 1245, 3467).
fn shape_features(prefix: &str, t: &[f64], keys: &[i64], top: &[i64], f: &mut Features) {
    let mut chords: Vec<(f64, Vec<i64>)> = Vec::new();
    let mut start = 0;
    for i in 1..=t.len() {
        if i == t.len() || t[i] - t[i - 1] > 0.002 {
            if i - start >= 2 {
                let mut ks = keys[start..i].to_vec();
                ks.sort_unstable();
                ks.dedup();
                chords.push((t[start], ks));
            }
            start = i;
        }
    }
    if chords.is_empty() {
        return;
    }
    let (mut awk, mut pairs, mut gaps) = (0usize, 0usize, 0.0);
    let mut awk_t = Vec::new();
    for (x, ks) in &chords {
        let size = ks.len() as i64;
        let span = ks[ks.len() - 1] - ks[0] + 1;
        let gap = span - size;
        let mixed = ks.iter().any(|k| top.contains(k)) && ks.iter().any(|k| !top.contains(k));
        gaps += gap as f64;
        if size >= 3 && mixed && gap >= 1 {
            awk += 1;
            awk_t.push(*x);
        }
        let starts: Vec<i64> = ks.iter().copied().filter(|k| ks.contains(&(k + 1))).collect();
        if starts.iter().any(|a| starts.iter().any(|b| *b >= a + 3)) {
            pairs += 1;
        }
    }
    let n = chords.len() as f64;
    // ergonomic score of a chord: adjacent pressed pairs (fingers of both rows squeezed together) times
    // free keys inside it (fingers held up between them). 2356 scores 2 x 1, 1357 and 1234567 score 0.
    let mut scores = Vec::with_capacity(chords.len());
    let (mut changes, mut transitions) = (0usize, 0usize);
    let mut prev: Option<(f64, &Vec<i64>)> = None;
    for (x, ks) in &chords {
        let adj = ks.iter().filter(|k| ks.contains(&(**k + 1))).count() as f64;
        let holes = ((ks[ks.len() - 1] - ks[0] + 1) as usize - ks.len()) as f64;
        scores.push(adj * holes);
        if ks.len() >= 3 {
            if let Some((px, pks)) = prev {
                if x - px < 0.2 {
                    transitions += 1;
                    if ks != pks {
                        changes += 1;
                    }
                }
            }
            prev = Some((*x, ks));
        }
    }
    f.insert(format!("{prefix}ergo_mean"), scores.iter().sum::<f64>() / n);
    f.insert(format!("{prefix}ergo_p90"), percentile(&sorted(scores.clone()), 90.0));
    // the scores of the chords inside a 2 second window starting at every chord
    let times: Vec<f64> = chords.iter().map(|(x, _)| *x).collect();
    let mut windows = Vec::with_capacity(times.len());
    let mut j = 0;
    let mut sum = 0.0;
    for i in 0..times.len() {
        while j < times.len() && times[j] < times[i] + 2.0 {
            sum += scores[j];
            j += 1;
        }
        windows.push(sum);
        sum -= scores[i];
    }
    let windows = sorted(windows);
    f.insert(format!("{prefix}ergo_d2_p90"), percentile(&windows, 90.0));
    f.insert(format!("{prefix}ergo_d2_max"), percentile(&windows, 100.0));
    f.insert(
        format!("{prefix}shape_change_fast"),
        if transitions > 0 { changes as f64 / transitions as f64 } else { 0.0 },
    );
    f.insert(format!("{prefix}awk_frac"), awk as f64 / n);
    f.insert(format!("{prefix}pairs_frac"), pairs as f64 / n);
    f.insert(format!("{prefix}gap_mean_chord"), gaps / n);
    if !awk_t.is_empty() {
        let d = sorted(window_density(&awk_t, 2.0));
        f.insert(format!("{prefix}awk_d2_p90"), percentile(&d, 90.0));
        f.insert(format!("{prefix}awk_d2_max"), percentile(&d, 100.0));
    }
}

/// Single play: scratch with the far keys of the scratch hand (5-7).
fn sp_awkward(t: &[f64], lanes: &[i64], f: &mut Features) {
    let st = times_on(t, lanes, |l| l == 0);
    let far = times_on(t, lanes, |l| (5..=7).contains(&l));
    f.insert("scr_far_keys".into(), near_any(&st, &far, 0.06));
}

/// Double play: both scratches together, a scratch with the far keys of its hand, fast side switches.
fn dp_awkward(t: &[f64], lanes: &[i64], f: &mut Features) {
    let s1 = times_on(t, lanes, |l| l == 0);
    let s2 = times_on(t, lanes, |l| l == 15);
    f.insert("dual_scratch".into(), near_any(&s1, &s2, 0.03));
    f.insert("scr1_far_keys".into(), near_any(&s1, &times_on(t, lanes, |l| (5..=7).contains(&l)), 0.06));
    f.insert("scr2_far_keys".into(), near_any(&s2, &times_on(t, lanes, |l| (8..=10).contains(&l)), 0.06));
    if t.len() > 2 {
        let switches = (1..t.len())
            .filter(|&i| {
                let dt = t[i] - t[i - 1];
                (lanes[i] >= 8) != (lanes[i - 1] >= 8) && dt < 0.12 && dt > 0.002
            })
            .count();
        f.insert("side_switch_fast".into(), switches as f64 / (t.len() - 1) as f64);
    }
    let inner1 = times_on(t, lanes, |l| l == 6 || l == 7);
    let inner2 = times_on(t, lanes, |l| l == 8 || l == 9);
    f.insert("dp_inner_both".into(), near_any(&inner1, &inner2, 0.03));
}

/// Pop'n: both hands busy, the centre key between them, hand crossings.
fn pms_awkward(t: &[f64], lanes: &[i64], f: &mut Features) {
    let lt = times_on(t, lanes, |l| (1..=4).contains(&l));
    let rt = times_on(t, lanes, |l| (6..=9).contains(&l));
    let mt = times_on(t, lanes, |l| l == 5);
    f.insert("pms_both_hands".into(), near_any(&lt, &rt, 0.03));
    if !mt.is_empty() {
        let sandwiched: f64 =
            mt.iter().map(|&x| near_any(&[x], &lt, 0.12) * near_any(&[x], &rt, 0.12)).sum();
        f.insert("pms_mid_sandwich".into(), sandwiched / mt.len() as f64);
    }
    if t.len() > 2 {
        let far_right = |l: i64| (7..=9).contains(&l);
        let far_left = |l: i64| (1..=3).contains(&l);
        let crossings = (1..t.len())
            .filter(|&i| {
                let dt = t[i] - t[i - 1];
                let (a, b) = (lanes[i - 1], lanes[i]);
                ((far_right(a) && far_left(b)) || (far_left(a) && far_right(b))) && dt < 0.15 && dt > 0.002
            })
            .count();
        f.insert("pms_cross_fast".into(), crossings as f64 / (t.len() - 1) as f64);
    }
}

fn subset(t: &[f64], lanes: &[i64], keep: impl Fn(i64) -> bool) -> (Vec<f64>, Vec<i64>) {
    t.iter().zip(lanes).filter(|(_, l)| keep(**l)).map(|(x, l)| (*x, *l)).unzip()
}

/// The features of one chart, named as in `features.py`.
pub fn chart_features(chart: &PlayableChart) -> Features {
    let mut notes: Vec<(i64, i64, i64)> = Vec::new();
    for lane_notes in &chart.lane_notes {
        for note in lane_notes {
            let kind = match note.kind {
                NoteKind::Tap => 0,
                NoteKind::LongStart => 1,
                NoteKind::LongEnd => 2,
                NoteKind::Mine => 3,
                _ => continue,
            };
            notes.push((note.time.0, note.lane.index() as i64, kind));
        }
    }
    notes.sort_unstable();
    let mut f = Features::new();
    if notes.is_empty() {
        return f;
    }
    // the training notes were written in milliseconds with three decimals
    let secs = |us: i64| ((us as f64 / 1000.0 * 1000.0).round() / 1000.0) / 1000.0;
    let mut t = Vec::new();
    let mut lanes = Vec::new();
    let mut mines = 0;
    let mut starts = 0;
    let mut open: HashMap<i64, f64> = HashMap::new();
    let mut ln_len = Vec::new();
    for &(time, lane, kind) in &notes {
        let x = secs(time);
        match kind {
            0 | 1 => {
                t.push(x);
                lanes.push(lane);
                if kind == 1 {
                    starts += 1;
                    open.insert(lane, x);
                }
            }
            2 => {
                if let Some(start) = open.remove(&lane) {
                    ln_len.push(x - start);
                }
            }
            _ => mines += 1,
        }
    }
    let length = if t.is_empty() { 0.0 } else { t[t.len() - 1] - t[0] };
    f.insert("length".into(), length);
    f.insert("mines".into(), mines as f64);
    f.insert("ln_frac".into(), starts as f64 / t.len().max(1) as f64);
    if !ln_len.is_empty() {
        let total: f64 = ln_len.iter().sum();
        f.insert("ln_len_mean".into(), total / ln_len.len() as f64);
        f.insert("ln_len_p90".into(), percentile(&sorted(ln_len.clone()), 90.0));
        f.insert("ln_total_frac".into(), total / length.max(1.0));
    }
    group_features("all_", &t, &lanes, &mut f);
    match chart.metadata.key_mode {
        KeyMode::K7 | KeyMode::K14 | KeyMode::K5 | KeyMode::K10 => {
            let double = matches!(chart.metadata.key_mode, KeyMode::K14 | KeyMode::K10);
            let is_scratch = |l: i64| l == 0 || l == 15;
            let scratch_count = lanes.iter().filter(|l| is_scratch(**l)).count();
            f.insert("scratch_frac".into(), scratch_count as f64 / lanes.len().max(1) as f64);
            let (st, sl) = subset(&t, &lanes, is_scratch);
            group_features("scr_", &st, &sl, &mut f);
            if scratch_count > 0 && scratch_count < lanes.len() {
                let (kt, _) = subset(&t, &lanes, |l| !is_scratch(l));
                let near: Vec<f64> = st
                    .iter()
                    .map(|&s| {
                        let j = kt.partition_point(|&k| k < s);
                        let a = (kt[j.min(kt.len() - 1)] - s).abs();
                        let b = (kt[j.saturating_sub(1).min(kt.len() - 1)] - s).abs();
                        a.min(b)
                    })
                    .collect();
                f.insert("scr_with_keys".into(), mean_of(&near, |x| x < 0.06));
            }
            let sides: &[i64] = if double { &[1, 2] } else { &[1] };
            for &side in sides {
                let base = if side == 1 { 0 } else { 7 };
                let (a, b) = subset(&t, &lanes, |l| (base + 1..=base + 7).contains(&l));
                let local: Vec<i64> = b.iter().map(|l| l - base).collect();
                shape_features(&format!("p{side}_"), &a, &local, &[2, 4, 6], &mut f);
            }
            for &side in sides {
                let (range, left, right): (std::ops::Range<i64>, &[i64], &[i64]) = if side == 1 {
                    (0..8, &[0, 1, 2, 3], &[5, 6, 7])
                } else {
                    (8..16, &[8, 9, 10, 11], &[12, 13, 14, 15])
                };
                let (a, b) = subset(&t, &lanes, |l| range.contains(&l));
                group_features(&format!("p{side}_"), &a, &b, &mut f);
                let (a, b) = subset(&t, &lanes, |l| left.contains(&l));
                group_features(&format!("p{side}L_"), &a, &b, &mut f);
                let (a, b) = subset(&t, &lanes, |l| right.contains(&l));
                group_features(&format!("p{side}R_"), &a, &b, &mut f);
            }
            if double {
                let p1 = lanes.iter().filter(|l| (0..8).contains(*l)).count();
                let p2 = lanes.iter().filter(|l| (8..16).contains(*l)).count();
                f.insert("side_balance".into(), p1.min(p2) as f64 / (p1 + p2).max(1) as f64);
                dp_awkward(&t, &lanes, &mut f);
            } else {
                sp_awkward(&t, &lanes, &mut f);
            }
        }
        KeyMode::K9 => {
            let (a, b) = subset(&t, &lanes, |l| (1..=4).contains(&l));
            group_features("L_", &a, &b, &mut f);
            let (a, b) = subset(&t, &lanes, |l| (6..=9).contains(&l));
            group_features("R_", &a, &b, &mut f);
            let (a, b) = subset(&t, &lanes, |l| l == 5);
            group_features("mid_", &a, &b, &mut f);
            pms_awkward(&t, &lanes, &mut f);
            let (a, b) = subset(&t, &lanes, |l| (1..=9).contains(&l));
            shape_features("pms_", &a, &b, &[2, 4, 6, 8], &mut f);
        }
        _ => {}
    }
    // every chart is rated as if its gauge TOTAL were the default one for its note count, so the TOTAL ratio
    // the models were trained with is fixed at 1
    f.insert("total_ratio".into(), 1.0);
    if let Some(rank) = chart.metadata.judge_rank {
        f.insert("judge_rank".into(), rank as f64);
    }
    // the ergonomic scores over both sides: the larger one and the mean (sides without chords count 0)
    let sides: Vec<&str> =
        ["p1_", "p2_", "pms_"].into_iter().filter(|k| f.contains_key(&format!("{k}ergo_mean"))).collect();
    if !sides.is_empty() {
        for name in ["ergo_mean", "ergo_d2_p90", "awk_frac"] {
            let vals: Vec<f64> =
                sides.iter().map(|k| f.get(&format!("{k}{name}")).copied().unwrap_or(0.0)).collect();
            let max = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            f.insert(format!("{name}_max"), max);
            f.insert(format!("{name}_avg"), vals.iter().sum::<f64>() / vals.len() as f64);
        }
    }
    f
}

#[derive(Debug, Clone)]
struct Tree {
    split_feature: Vec<usize>,
    threshold: Vec<f64>,
    decision_type: Vec<u8>,
    left_child: Vec<i32>,
    right_child: Vec<i32>,
    leaf_value: Vec<f64>,
}

impl Tree {
    fn predict(&self, x: &[f64]) -> f64 {
        if self.split_feature.is_empty() {
            return self.leaf_value.first().copied().unwrap_or(0.0);
        }
        let mut node = 0i32;
        loop {
            let i = node as usize;
            let mut value = x[self.split_feature[i]];
            let dt = self.decision_type[i];
            let default_left = dt & 2 != 0;
            let missing_type = (dt >> 2) & 3;
            let go_left = if missing_type == 2 && value.is_nan() {
                default_left
            } else {
                if value.is_nan() {
                    value = 0.0;
                }
                if missing_type == 1 && value.abs() <= 1e-35 { default_left } else { value <= self.threshold[i] }
            };
            node = if go_left { self.left_child[i] } else { self.right_child[i] };
            if node < 0 {
                return self.leaf_value[(!node) as usize];
            }
        }
    }
}

/// A LightGBM regression model read from its text format.
#[derive(Debug, Clone)]
pub struct GbdtModel {
    feature_names: Vec<String>,
    trees: Vec<Tree>,
}

impl GbdtModel {
    pub fn parse(text: &str) -> Option<Self> {
        fn nums<T: std::str::FromStr>(value: &str) -> Vec<T> {
            value.split_whitespace().filter_map(|v| v.parse().ok()).collect()
        }
        let mut feature_names = Vec::new();
        let mut trees = Vec::new();
        let mut current: Option<Tree> = None;
        for line in text.lines() {
            if line.starts_with("Tree=") {
                trees.extend(current.take());
                current = Some(Tree {
                    split_feature: Vec::new(),
                    threshold: Vec::new(),
                    decision_type: Vec::new(),
                    left_child: Vec::new(),
                    right_child: Vec::new(),
                    leaf_value: Vec::new(),
                });
                continue;
            }
            if line.starts_with("end of trees") {
                break;
            }
            let Some((key, value)) = line.split_once('=') else { continue };
            match (key, current.as_mut()) {
                ("feature_names", None) => {
                    feature_names = value.split_whitespace().map(str::to_string).collect();
                }
                ("split_feature", Some(tree)) => tree.split_feature = nums(value),
                ("threshold", Some(tree)) => tree.threshold = nums(value),
                ("decision_type", Some(tree)) => tree.decision_type = nums(value),
                ("left_child", Some(tree)) => tree.left_child = nums(value),
                ("right_child", Some(tree)) => tree.right_child = nums(value),
                ("leaf_value", Some(tree)) => tree.leaf_value = nums(value),
                _ => {}
            }
        }
        trees.extend(current.take());
        (!feature_names.is_empty() && !trees.is_empty()).then_some(Self { feature_names, trees })
    }

    pub fn predict(&self, features: &Features) -> f64 {
        let x: Vec<f64> = self
            .feature_names
            .iter()
            .map(|name| features.get(name).copied().unwrap_or(f64::NAN))
            .collect();
        self.trees.iter().map(|tree| tree.predict(&x)).sum()
    }
}

/// Rounds to 0.5 steps, a whole level without ".0".
fn half(x: f64) -> String {
    let r = (x * 2.0 + 0.5).floor() / 2.0;
    if r.fract() == 0.0 { format!("{}", r as i64) } else { format!("{r:.1}") }
}

/// The label of a value in the key mode's table system, as `predict.py` writes it.
pub fn level_label(mode: KeyMode, v: f64) -> Option<String> {
    Some(match mode {
        // the Stellaverse scale: New Starlight sr1-12 = 1-12, Satellite sl0-12 = 13-25, Stella st n = 26 + n
        KeyMode::K7 => {
            if v < 12.75 {
                format!("sr{}", half(v.max(1.0)))
            } else if v < 25.75 {
                format!("sl{}", half(v - 13.0))
            } else {
                format!("st{}", half((v - 26.0).max(0.0)))
            }
        }
        // δ1-11.5, ★1-10.5, then ★★ from 1 with no upper end (11, 12, 21 and 22 on the scale are δ11, ★1,
        // ★10 and ★★1)
        KeyMode::K14 => {
            if v < 11.75 {
                format!("δ{}", half(v.max(1.0)))
            } else if v < 21.75 {
                format!("★{}", half(v - 11.0))
            } else {
                format!("★★{}", half(v - 21.0))
            }
        }
        // one table each, on its own scale: 4UE, 5KEYS AERY (symbol ⑤), 6UE, 8UE
        KeyMode::K4 => format!("4UE {}", half(v.max(1.0))),
        KeyMode::K5 => format!("⑤{}", half(v.max(1.0))),
        KeyMode::K6 => format!("6UE {}", half(v.max(1.0))),
        KeyMode::K8 => format!("8UE {}", half(v.max(1.0))),
        // PMS database Lv1-45.5 (45+), then the insane database from ●0 (46 on the scale)
        KeyMode::K9 => {
            if v < 45.75 { format!("Lv{}", half(v.max(1.0))) } else { format!("●{}", half((v - 46.0).max(0.0))) }
        }
        _ => return None,
    })
}

/// The three key mode models.
#[derive(Debug, Clone, Default)]
pub struct AiPredictor {
    models: HashMap<KeyMode, (GbdtModel, Option<LinearCorrection>)>,
}

/// A line added to the tree prediction (`correction_7.json` and so on): trees stop at the most awkward
/// chart they saw, the line keeps rising past it. Missing features count 0.
#[derive(Debug, Clone, serde::Deserialize)]
struct LinearCorrection {
    features: Vec<String>,
    coef: Vec<f64>,
    intercept: f64,
}

impl LinearCorrection {
    fn value(&self, features: &Features) -> f64 {
        let sum: f64 = self
            .features
            .iter()
            .zip(&self.coef)
            .map(|(name, coef)| coef * features.get(name).copied().filter(|v| !v.is_nan()).unwrap_or(0.0))
            .sum();
        self.intercept + sum
    }
}

impl AiPredictor {
    /// Reads `model_7.txt`, `model_14.txt`, `model_9.txt`, `model_4.txt`, `model_5.txt`, `model_6.txt` and
    /// `model_8.txt` (and their `correction_*.json`) from `dir`.
    /// A missing model leaves that mode out.
    pub fn load(dir: &Path) -> Self {
        let mut models = HashMap::new();
        for (mode, name) in [
            (KeyMode::K7, "7"),
            (KeyMode::K14, "14"),
            (KeyMode::K9, "9"),
            (KeyMode::K4, "4"),
            (KeyMode::K5, "5"),
            (KeyMode::K6, "6"),
            (KeyMode::K8, "8"),
        ] {
            let Some(model) = std::fs::read_to_string(dir.join(format!("model_{name}.txt")))
                .ok()
                .and_then(|text| GbdtModel::parse(&text))
            else {
                continue;
            };
            let correction = std::fs::read_to_string(dir.join(format!("correction_{name}.json")))
                .ok()
                .and_then(|text| serde_json::from_str(&text).ok());
            models.insert(mode, (model, correction));
        }
        Self { models }
    }

    pub fn is_empty(&self) -> bool {
        self.models.is_empty()
    }

    pub fn predict(&self, chart: &PlayableChart) -> Option<AiDifficulty> {
        let mode = chart.metadata.key_mode;
        let (model, correction) = self.models.get(&mode)?;
        let features = chart_features(chart);
        let value = model.predict(&features) + correction.as_ref().map_or(0.0, |c| c.value(&features));
        Some(AiDifficulty { value: value as f32, level: level_label(mode, value)? })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes the Rust features of the charts listed in AI_FEATURE_CHARTS (one path a line) as JSON
    /// lines to AI_FEATURE_OUT, to compare with the Python features.
    #[test]
    #[ignore = "comparison with the training tools"]
    fn dump_features_for_comparison() {
        use bmz_chart::import::{AssetLookup, BmsRandomSource, import_chart_with_assets};
        let (Ok(list), Ok(out)) = (std::env::var("AI_FEATURE_CHARTS"), std::env::var("AI_FEATURE_OUT")) else {
            return;
        };
        let predictor = std::env::var("AI_MODEL_DIR").ok().map(|dir| AiPredictor::load(Path::new(&dir)));
        let mut lines = String::new();
        for path in std::fs::read_to_string(list).unwrap().lines() {
            let chart = import_chart_with_assets(Path::new(path), BmsRandomSource::Seed(Some(0)), AssetLookup::Declared)
                .unwrap()
                .chart;
            let features: std::collections::BTreeMap<_, _> = chart_features(&chart).into_iter().collect();
            let prediction = predictor.as_ref().and_then(|p| p.predict(&chart)).map(|ai| (ai.value, ai.level));
            lines.push_str(&serde_json::json!({"file": path, "features": features, "prediction": prediction}).to_string());
            lines.push('\n');
        }
        std::fs::write(out, lines).unwrap();
    }

    #[test]
    fn percentile_matches_numpy_linear() {
        let a = [1.0, 2.0, 3.0, 4.0];
        assert_eq!(percentile(&a, 50.0), 2.5);
        assert_eq!(percentile(&a, 100.0), 4.0);
        assert!((percentile(&a, 90.0) - 3.7).abs() < 1e-12);
    }

    #[test]
    fn labels_use_half_steps() {
        assert_eq!(level_label(KeyMode::K7, 3.2).as_deref(), Some("sr3"));
        assert_eq!(level_label(KeyMode::K7, 13.0).as_deref(), Some("sl0"));
        assert_eq!(level_label(KeyMode::K7, 20.3).as_deref(), Some("sl7.5"));
        assert_eq!(level_label(KeyMode::K7, 25.5).as_deref(), Some("sl12.5"));
        assert_eq!(level_label(KeyMode::K7, 26.0).as_deref(), Some("st0"));
        assert_eq!(level_label(KeyMode::K7, 26.6).as_deref(), Some("st0.5"));
        assert_eq!(level_label(KeyMode::K14, 16.26).as_deref(), Some("★5.5"));
        assert_eq!(level_label(KeyMode::K14, 11.5).as_deref(), Some("δ11.5"));
        assert_eq!(level_label(KeyMode::K14, 11.9).as_deref(), Some("★1"));
        assert_eq!(level_label(KeyMode::K14, 24.0).as_deref(), Some("★★3"));
        assert_eq!(level_label(KeyMode::K9, 50.0).as_deref(), Some("●4"));
        assert_eq!(level_label(KeyMode::K9, 46.0).as_deref(), Some("●0"));
        assert_eq!(level_label(KeyMode::K14, 21.5).as_deref(), Some("★10.5"));
        assert_eq!(level_label(KeyMode::K5, 3.0).as_deref(), Some("⑤3"));
        assert_eq!(level_label(KeyMode::K4, 19.6).as_deref(), Some("4UE 19.5"));
        assert_eq!(level_label(KeyMode::K10, 3.0), None);
    }

    #[test]
    fn a_two_leaf_model_splits_and_sends_missing_values_by_default() {
        let text = "feature_names=a b\n\nTree=0\nnum_leaves=2\nsplit_feature=1\nthreshold=0.5\n\
                    decision_type=10\nleft_child=-1\nright_child=-2\nleaf_value=1 3\n\nend of trees\n";
        let model = GbdtModel::parse(text).unwrap();
        let mut f = Features::new();
        f.insert("b".into(), 0.2);
        assert_eq!(model.predict(&f), 1.0);
        f.insert("b".into(), 0.9);
        assert_eq!(model.predict(&f), 3.0);
        f.remove("b");
        assert_eq!(model.predict(&f), 1.0);
    }
}
