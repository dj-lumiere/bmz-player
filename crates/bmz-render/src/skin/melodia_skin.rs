//! What the Melodia rule tells a skin: the 12 grades, the accuracy fraction, the pacemaker values
//! and the Melodia extension ids (40000 range, none of them is a beatoraja or BMZ id).

use bmz_gameplay::grade::MelodiaGrade;

use super::*;

/// `SkinDrawState::score_per_note` of a Melodia play: the score of a COOL.
pub(in crate::skin) fn melodia_score_per_note() -> u32 {
    bmz_gameplay::grade::cool_score()
}

pub(in crate::skin) fn melodia_on(state: &SkinDrawState) -> bool {
    state.score_per_note == melodia_score_per_note() && !state.select_screen
}

fn max_score_of(notes: u32) -> u32 {
    notes.saturating_mul(melodia_score_per_note())
}

/// The most the whole chart scores: the exact maximum when the play knows it (long note ticks
/// count as notes), else a COOL a note.
fn max_total(state: &SkinDrawState) -> u32 {
    if state.melodia_max_score > 0 {
        state.melodia_max_score
    } else {
        max_score_of(state.total_notes)
    }
}

/// The most the judged notes and parts could have scored: the whole chart's in the result.
fn max_judged(state: &SkinDrawState) -> u32 {
    if state.result_failed.is_some() {
        max_total(state)
    } else if state.melodia_max_score > 0 {
        state.melodia_judged_max
    } else {
        max_score_of(state.past_notes)
    }
}

/// The grade of the play so far. Before the first judged note it is S, which shows as AAA.
pub(in crate::skin) fn melodia_grade(state: &SkinDrawState) -> MelodiaGrade {
    let max = max_judged(state);
    if max == 0 {
        return MelodiaGrade::S;
    }
    MelodiaGrade::from_score(state.ex_score, max)
}

/// The grade of the selected song's best Melodia score on the select screen, if it has one.
fn select_melodia_grade(state: &SkinDrawState) -> Option<MelodiaGrade> {
    if !melodia_on_or_select(state) || !super::select_state::select_rank_available(state) {
        return None;
    }
    let max = state.max_score_select();
    let score = state.select_ex_score?;
    (max > 0).then(|| MelodiaGrade::from_score(score, max))
}

/// The accuracy in millionths, from the notes judged so far.
fn accuracy_millionths(state: &SkinDrawState) -> u64 {
    let max = u64::from(max_judged(state));
    if max == 0 {
        return 1_000_000;
    }
    u64::from(state.ex_score) * 1_000_000 / max
}

/// The score the pacemaker aims at now. With a target chosen, that target's score over the notes
/// judged so far. Without one, the border of the grade above the current one.
fn target_score_now(state: &SkinDrawState) -> i64 {
    if let Some(target) = state.target_ex_score {
        let total = u64::from(max_total(state).max(1));
        let judged = u64::from(max_judged(state).min(max_total(state).max(1)));
        return (u64::from(target) * judged).div_ceil(total) as i64;
    }
    let border = u64::from(melodia_grade(state).next().border_percent());
    let max = u64::from(max_judged(state));
    (max * border).div_ceil(100) as i64
}

/// The grade the pacemaker aims at: the grade of the chosen target, else the one above the play.
fn target_grade(state: &SkinDrawState) -> MelodiaGrade {
    match state.target_ex_score {
        Some(target) => MelodiaGrade::from_score(target, max_total(state)),
        None => melodia_grade(state).next(),
    }
}

fn best_score_now(state: &SkinDrawState) -> Option<i64> {
    state.projected_best_ex_score.or(state.best_ex_score).map(i64::from)
}

/// Recent hit offsets in ms, the most recent first. Negative is early.
fn recent_offsets(state: &SkinDrawState) -> impl Iterator<Item = i64> + '_ {
    let capacity = state.hit_error_ring.len();
    (0..12.min(capacity)).filter_map(move |age| {
        let index = (state.hit_error_ring_index + capacity - age) % capacity;
        let ms = state.hit_error_ring[index];
        if ms == bmz_gameplay::hit_error::HIT_ERROR_EMPTY {
            return None;
        }
        let micros = ms * 1000 + i64::from(state.hit_details[index].remainder_us);
        Some((micros as f64 / 1000.0).round() as i64)
    })
}

/// The border the gauge bar picks its two images by (below and above the clear line).
/// Melodia has no clear line, so A-EZ, EZ and NM draw their base colour over the whole bar
/// (every part counts as below the border). HARD, EX-HARD and HAZARD keep their one colour, as
/// their border is 0 in every rule.
pub(in crate::skin) fn melodia_gauge_bar_border(
    rule_mode_index: usize,
    gauge_type: i32,
    border: f32,
    max: f32,
) -> f32 {
    if rule_mode_index == 4 && (0..=2).contains(&gauge_type) { max + 1.0 } else { border }
}

/// The skin timer that restarts at READY and at every scroll speed change under Melodia.
pub(in crate::skin) const SKIN_TIMER_MELODIA_SPEED_SHOWN: i32 = 40_500;

/// The lamp of this play (40350) and the previous best lamp (40351), as the 370 and 371 values
/// except that HAZARD CLEAR is 11 under the Melodia rule. Other rules get the plain values.
pub(in crate::skin) fn melodia_lamp_number(ref_id: i32, state: &SkinDrawState) -> Option<i64> {
    let (plain_id, hazard) = match ref_id {
        40350 => (370, state.hazard_clear),
        40351 => (371, state.previous_best_hazard_clear),
        _ => return None,
    };
    if let Some(lamp) = melodia_play_lamp(ref_id, state) {
        return Some(lamp);
    }
    let melodia = state.score_per_note == melodia_score_per_note();
    if melodia && hazard {
        return Some(HAZARD_CLEAR_LAMP_INDEX);
    }
    crate::skin::skin_state_number(plain_id, state)
}

/// Refs 40350 / 40351 on the play screen, where the snapshot carries them (Melodia only).
pub(in crate::skin) fn melodia_play_lamp(ref_id: i32, state: &SkinDrawState) -> Option<i64> {
    if !state.play_screen {
        return None;
    }
    match ref_id {
        40350 => state.melodia_now_lamp,
        40351 => state.melodia_best_lamp,
        _ => None,
    }
}

/// The splits of a select row: PERSONAL BEST and SUM OF BEST. Before a play BEST POSSIBLE is
/// SUM OF BEST (the chart's max without one) and MAX POSSIBLE the chart's max.
pub(in crate::skin) fn select_split_view(
    row: &crate::scene::SelectRowSnapshot,
) -> crate::snapshot::MelodiaSplitView {
    let max = (row.melodia_max_score > 0).then_some(row.melodia_max_score);
    crate::snapshot::MelodiaSplitView {
        personal_best: row.ex_score,
        sum_of_best: row.melodia_sum_of_best,
        best_possible: row.melodia_sum_of_best.or(max),
        max_possible: max,
        sum_of_best_raised: false,
        pb_pace: row.ex_score,
        sob_pace: row.melodia_sum_of_best,
    }
}

/// The splits ids: 40370-40373 the scores of PERSONAL BEST, SUM OF BEST, BEST POSSIBLE and MAX
/// POSSIBLE, 40374-40377 their whole percent of the chart's max, 40378-40381 the four decimals.
/// 40382-40387: the PERSONAL BEST pace and the SUM OF BEST pace as score, whole percent and decimals.
fn split_number(ref_id: i32, state: &SkinDrawState) -> Option<i64> {
    let splits = &state.melodia_splits;
    let max = if state.select_screen { state.max_score_select() } else { max_total(state) };
    let rate =
        |score: u32| if max == 0 { 0 } else { u64::from(score) * 1_000_000 / u64::from(max) };
    if ref_id >= 40_382 {
        let score = if ref_id % 2 == 0 { splits.pb_pace } else { splits.sob_pace }.unwrap_or(0);
        return Some(match ref_id {
            40_382 | 40_383 => i64::from(score),
            40_384 | 40_385 => (rate(score) / 10_000) as i64,
            _ => (rate(score) % 10_000) as i64,
        });
    }
    let index = (ref_id - 40_370) % 4;
    let score = match index {
        0 => splits.personal_best,
        1 => splits.sum_of_best,
        2 => splits.best_possible,
        _ => splits.max_possible,
    }
    .unwrap_or(0);
    if ref_id < 40_374 {
        return Some(i64::from(score));
    }
    Some(if ref_id < 40_378 {
        (rate(score) / 10_000) as i64
    } else {
        (rate(score) % 10_000) as i64
    })
}

/// 40420-40423: the plays, judged notes, score updates and lamp updates since local midnight.
fn today_number(ref_id: i32, state: &SkinDrawState) -> i64 {
    let today = &state.player_stats.today;
    let value = match ref_id {
        40420 => today.play_count,
        40421 => today.notes,
        40422 => today.score_updates,
        _ => today.lamp_updates,
    };
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// The SUM OF BEST grade of the selected chart, `None` without SUM OF BEST.
fn select_sum_of_best_grade(state: &SkinDrawState) -> Option<MelodiaGrade> {
    if !state.select_screen || !melodia_on_or_select(state) {
        return None;
    }
    let max = state.max_score_select();
    let sum_of_best = state.melodia_splits.sum_of_best.filter(|&score| score > 0)?;
    (max > 0).then(|| MelodiaGrade::from_score(sum_of_best, max))
}

/// The lamp slot of HAZARD CLEAR in a skin that has its own image for it.
pub(in crate::skin) const HAZARD_CLEAR_LAMP_INDEX: i64 = 11;

/// Text ids of the play skin chooser: its name, its author and its preview image path.
pub(in crate::skin) fn play_skin_text(ref_id: i32, state: &SkinDrawState) -> Option<&str> {
    let choice = &state.play_skin;
    match ref_id {
        40600 => Some(&choice.name),
        40601 => Some(&choice.author),
        40602 => Some(&choice.preview_path),
        _ => None,
    }
}

/// Melodia number ids: 40301, 40320-40326, 40340-40343, 40360-40363, 40370-40387 (score splits and
/// the live PERSONAL BEST / SUM OF BEST pace), 40400-40412, 40420-40423 (today) and 40426-40427
/// (the refresh of the selected chart) and on the select screen under any rule 40600-40601 (the
/// place of the play skin in its list and the length of the list).
pub(in crate::skin) fn melodia_number(ref_id: i32, state: &SkinDrawState) -> Option<i64> {
    // The pause of the play: the seconds the resume countdown shows, 0 while paused without one.
    if ref_id == 40_610 && state.play_screen {
        return Some(i64::from(state.play_pause.unwrap_or(0)));
    }
    if matches!(ref_id, 40_600 | 40_601) && state.select_screen {
        let choice = &state.play_skin;
        return Some(i64::from(if ref_id == 40_600 { choice.index } else { choice.count }));
    }
    // the splits answer on the select screen too
    if (40_370..=40_387).contains(&ref_id) && melodia_on_or_select(state) {
        return split_number(ref_id, state);
    }
    if (40_420..=40_423).contains(&ref_id) && melodia_on_or_select(state) {
        return Some(today_number(ref_id, state));
    }
    // The selected chart: SUM OF BEST minus the best score (0 without SUM OF BEST), and the
    // SUM OF BEST grade.
    if ref_id == 40_426 && state.select_screen && melodia_on_or_select(state) {
        let splits = &state.melodia_splits;
        return Some(splits.sum_of_best.map_or(0, |sum_of_best| {
            i64::from(sum_of_best.saturating_sub(splits.personal_best.unwrap_or(0)))
        }));
    }
    if ref_id == 40_427 {
        return select_sum_of_best_grade(state).map(|grade| grade.index() as i64);
    }
    if !(40_000..41_000).contains(&ref_id) || !melodia_on(state) {
        return None;
    }
    match ref_id {
        40301 => {
            let judge = state.last_judge?;
            Some(match judge {
                Judge::PGreat => 1,
                Judge::Great => 2,
                Judge::Good => 3,
                Judge::Bad => 4,
                Judge::Poor => 5,
                Judge::EmptyPoor => 6,
            })
        }
        40320 => Some(i64::from(state.ex_score) - target_score_now(state)),
        40321 => Some(best_score_now(state).map_or(0, |best| i64::from(state.ex_score) - best)),
        40322 => Some(target_grade(state).index() as i64),
        40323 => Some(target_score_now(state)),
        40324 => Some(best_score_now(state).unwrap_or(0)),
        40325 => Some(melodia_grade(state).index() as i64),
        40326 => Some((accuracy_millionths(state) % 10_000) as i64),
        40340 | 40341 => {
            let counts = state.fast_slow_counts?;
            Some(if ref_id == 40340 {
                i64::from(
                    counts.fast_pgreat + counts.fast_great + counts.fast_good + counts.fast_bad,
                )
            } else {
                i64::from(
                    counts.slow_pgreat + counts.slow_great + counts.slow_good + counts.slow_bad,
                )
            })
        }
        // The COOL+ count of the play (live in play, final in the result) and its threshold in ms.
        40342 => Some(i64::from(state.cool_plus.count)),
        40343 => Some(i64::from(state.cool_plus.threshold_ms)),
        // STREAM length and the measure played, then the same for VOLTAGE. 0 outside a section.
        // 40364 is left for VOLTAGE.
        40360..=40363 => {
            let section = if ref_id < 40362 {
                state.melodia_sections.stream
            } else {
                state.melodia_sections.voltage
            };
            Some(i64::from(section.map_or(0, |section| {
                if ref_id % 2 == 0 { section.measures } else { section.measure }
            })))
        }
        40400..=40411 => recent_offsets(state).nth((ref_id - 40400) as usize),
        40412 => Some(recent_offsets(state).count() as i64),
        _ => None,
    }
}

/// Melodia bar graph ids: 40330 target score and 40331 best score over the most the chart gives.
pub(in crate::skin) fn melodia_graph(graph_type: i32, state: &SkinDrawState) -> Option<f32> {
    if !matches!(graph_type, 40330 | 40331) || !melodia_on(state) {
        return None;
    }
    let max = f64::from(max_total(state));
    if max <= 0.0 {
        return Some(0.0);
    }
    let score = if graph_type == 40330 {
        target_score_now(state) as f64
    } else {
        best_score_now(state).unwrap_or(0) as f64
    };
    Some((score / max).clamp(0.0, 1.0) as f32)
}

/// The image index of the assist buttons (event ids 40260 and 40263-40269): 0 off, 1 on, and
/// for note quantize (40260) 0 off, 1 LIGHT, 2 HEAVY. 0 under other rules.
pub(in crate::skin) fn melodia_assist_index(event_id: i32, state: &SkinDrawState) -> i32 {
    let on = |bit: i32| melodia_on_or_select(state) && state.melodia_assists & (1 << bit) != 0;
    match event_id {
        40260 if on(2) => 2,
        40260 => i32::from(on(1)),
        _ => i32::from(on(event_id - 40260)),
    }
}

/// Melodia is on in play and result, and on the select screen the row score is a Melodia one only
/// when the select rule says so.
fn melodia_on_or_select(state: &SkinDrawState) -> bool {
    state.score_per_note == melodia_score_per_note()
}

/// Melodia option ids: the key modes 40004-40008, the gauges 40100-40105, the grades 40200-40203
/// and 40210 (the lamp is HAZARD CLEAR), 40240 (the play raised SUM OF BEST), 40220 / 40221 (the latest judgement on 1P / 2P was a
/// COOL+), 40230 / 40231 (the judge line is inside a STREAM / VOLTAGE section), and 40250-40253
/// (note colours by rhythm and their colour quantize), 40260-40269 (the assists that are on) and
/// 40600 (the chosen play skin has a preview image).
pub(in crate::skin) fn melodia_option(op: i32, state: &SkinDrawState) -> Option<bool> {
    match op {
        // Select: the chosen play skin has a preview image.
        40600 => Some(state.select_screen && state.play_skin_preview),
        // Play: the play is paused (also while the resume countdown runs).
        40610 => Some(state.play_screen && state.play_pause.is_some()),
        40004 => Some(state.key_mode == KeyMode::K4),
        40006 => Some(state.key_mode == KeyMode::K6),
        40008 => Some(state.key_mode == KeyMode::K8),
        // The gauge ids follow the gauge slots: A-EZ, EZ, NM, HD, EXH, HAZARD.
        40100..=40105 => Some(state.gauge_type == op - 40100),
        40210 => Some(melodia_on_or_select(state) && state.hazard_clear),
        // Select: the SUM OF BEST grade of the selected chart is above its best grade.
        40241 => Some(select_sum_of_best_grade(state).is_some_and(|grade| {
            select_melodia_grade(state).is_some_and(|best| grade < best)
        })),
        // Result: this play raised SUM OF BEST.
        40240 => Some(melodia_on(state) && state.melodia_splits.sum_of_best_raised),
        // Note colours by rhythm are on, and the colour quantize level (OFF, LIGHT, HEAVY).
        40250 => Some(state.rhythm_colors),
        40251..=40253 => Some(state.color_quantize as i32 == op - 40251),
        // The assists that are on under the Melodia rule.
        40260..=40269 => {
            Some(melodia_on_or_select(state) && state.melodia_assists & (1 << (op - 40260)) != 0)
        }
        // The latest judgement on 1P / 2P was a COOL+.
        40220 | 40221 => Some(melodia_on(state) && state.cool_plus.last[(op - 40220) as usize]),
        40230 => Some(melodia_on(state) && state.melodia_sections.stream.is_some()),
        40231 => Some(melodia_on(state) && state.melodia_sections.voltage.is_some()),
        40200..=40203 => {
            let grade = if state.select_screen {
                select_melodia_grade(state)
            } else {
                melodia_on(state).then(|| melodia_grade(state))
            };
            let wanted =
                [MelodiaGrade::S, MelodiaGrade::AaaPlus, MelodiaGrade::AaPlus, MelodiaGrade::APlus]
                    [(op - 40200) as usize];
            Some(grade == Some(wanted))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(score: u32, past: u32, total: u32) -> SkinDrawState {
        SkinDrawState {
            score_per_note: 300,
            ex_score: score,
            past_notes: past,
            total_notes: total,
            ..Default::default()
        }
    }

    #[test]
    fn pause_ids_answer_on_play() {
        let running = SkinDrawState { play_screen: true, ..Default::default() };
        assert_eq!(melodia_option(40610, &running), Some(false));
        let paused = SkinDrawState { play_screen: true, play_pause: Some(0), ..Default::default() };
        assert_eq!(melodia_option(40610, &paused), Some(true));
        assert_eq!(melodia_number(40610, &paused), Some(0));
        let counting = SkinDrawState { play_pause: Some(3), ..paused };
        assert_eq!(melodia_number(40610, &counting), Some(3));
        assert_eq!(melodia_number(40610, &SkinDrawState::default()), None);
    }

    #[test]
    fn play_skin_chooser_ids_answer_on_select() {
        let select = SkinDrawState {
            select_screen: true,
            play_skin_preview: true,
            play_skin: std::sync::Arc::new(crate::scene::PlaySkinChoiceSnapshot {
                name: "Dark".into(),
                index: 2,
                count: 3,
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(melodia_number(40600, &select), Some(2));
        assert_eq!(melodia_number(40601, &select), Some(3));
        assert_eq!(melodia_option(40600, &select), Some(true));
        assert_eq!(play_skin_text(40600, &select), Some("Dark"));
        assert_eq!(melodia_number(40600, &SkinDrawState::default()), None);
    }

    #[test]
    fn today_and_refresh_ids_answer_on_select() {
        let number = crate::skin::skin_state_number;
        let row = crate::scene::SelectRowSnapshot {
            ex_score: Some(2_100),
            melodia_sum_of_best: Some(2_550),
            melodia_max_score: 3_000,
            ..Default::default()
        };
        let mut select = SkinDrawState {
            score_per_note: 300,
            select_screen: true,
            select_melodia_max_score: 3_000,
            select_ex_score: Some(2_100),
            melodia_splits: select_split_view(&row),
            ..Default::default()
        };
        select.player_stats.today = crate::scene::TodayStatsSnapshot {
            play_count: 3,
            notes: 4_000,
            score_updates: 2,
            lamp_updates: 1,
            ends_at: 0,
        };
        assert_eq!(number(40420, &select), Some(3));
        assert_eq!(number(40421, &select), Some(4_000));
        assert_eq!(number(40422, &select), Some(2));
        assert_eq!(number(40423, &select), Some(1));
        assert_eq!(number(40426, &select), Some(450));
        assert_eq!(number(40427, &select), Some(MelodiaGrade::AaPlus.index() as i64));
        select.melodia_splits.sum_of_best = None;
        assert_eq!(number(40426, &select), Some(0));
        assert_eq!(number(40427, &select), None);
        assert_eq!(melodia_option(40241, &select), Some(false));
    }

    #[test]
    fn split_ids_answer_on_play_select_and_result() {
        use crate::snapshot::MelodiaSplitView;
        let number = crate::skin::skin_state_number;
        let play = SkinDrawState {
            score_per_note: 300,
            play_screen: true,
            melodia_max_score: 9_000,
            melodia_splits: MelodiaSplitView {
                personal_best: Some(6_000),
                sum_of_best: Some(7_500),
                best_possible: Some(8_123),
                max_possible: Some(8_700),
                sum_of_best_raised: false,
                pb_pace: None,
                sob_pace: None,
            },
            ..Default::default()
        };
        assert_eq!(number(40370, &play), Some(6_000));
        assert_eq!(number(40371, &play), Some(7_500));
        assert_eq!(number(40372, &play), Some(8_123));
        assert_eq!(number(40373, &play), Some(8_700));
        // 8123 / 9000 = 90.2555%, 8700 / 9000 = 96.6666%
        assert_eq!(number(40376, &play), Some(90));
        assert_eq!(number(40380, &play), Some(2_555));
        assert_eq!(number(40377, &play), Some(96));
        assert_eq!(number(40381, &play), Some(6_666));
        assert_eq!(number(40374, &play), Some(66));
        assert_eq!(number(40378, &play), Some(6_666));
        assert_eq!(melodia_option(40240, &play), Some(false));
        let paced = SkinDrawState {
            melodia_splits: MelodiaSplitView {
                pb_pace: Some(4_500),
                sob_pace: Some(4_567),
                ..play.melodia_splits
            },
            ..play.clone()
        };
        assert_eq!(number(40382, &paced), Some(4_500));
        assert_eq!(number(40383, &paced), Some(4_567));
        assert_eq!(number(40384, &paced), Some(50));
        assert_eq!(number(40387, &paced), Some(7_444));
        // the select row: PERSONAL BEST and SUM OF BEST over the row's max
        let row = crate::scene::SelectRowSnapshot {
            ex_score: Some(2_400),
            melodia_sum_of_best: Some(2_550),
            melodia_max_score: 2_700,
            ..Default::default()
        };
        let select = SkinDrawState {
            score_per_note: 300,
            select_screen: true,
            select_melodia_max_score: 2_700,
            melodia_splits: select_split_view(&row),
            ..Default::default()
        };
        assert_eq!(number(40370, &select), Some(2_400));
        assert_eq!(number(40371, &select), Some(2_550));
        assert_eq!(number(40375, &select), Some(94));
        assert_eq!(number(40379, &select), Some(4_444));
        assert_eq!(number(40373, &select), Some(2_700));
        // the result: the play raised SUM OF BEST
        let result = SkinDrawState {
            score_per_note: 300,
            result_failed: Some(false),
            melodia_splits: MelodiaSplitView { sum_of_best_raised: true, ..Default::default() },
            ..Default::default()
        };
        assert_eq!(melodia_option(40240, &result), Some(true));
        // other rules answer none of them
        let other = SkinDrawState { score_per_note: 2, ..play };
        assert_eq!(melodia_number(40370, &other), None);
    }

    #[test]
    fn grade_and_accuracy_use_the_judged_notes() {
        // 10 notes judged: 9 COOL and a GREAT is 2850 of 3000 = 95%.
        let state = state(2850, 10, 100);
        assert_eq!(melodia_grade(&state), MelodiaGrade::AaaPlus);
        assert_eq!(melodia_grade(&state).beatoraja_slot(), 0);
        assert_eq!(melodia_number(40325, &state), Some(1));
        assert_eq!(melodia_number(40326, &state), Some(0));
        assert_eq!(melodia_option(40201, &state), Some(true));
        assert_eq!(melodia_option(40200, &state), Some(false));
        // The accuracy fraction is the four digits after the percent point.
        let state = SkinDrawState { ex_score: 29_629, past_notes: 100, ..state };
        assert_eq!(melodia_number(40326, &state), Some(7633));
    }

    #[test]
    fn pacemaker_aims_at_the_border_of_the_next_grade() {
        // 85% over 10 notes (2550 of 3000) is AA+, the next grade is AAA at 90%.
        let state = state(2550, 10, 10);
        assert_eq!(melodia_grade(&state), MelodiaGrade::AaPlus);
        assert_eq!(melodia_number(40323, &state), Some(2700));
        assert_eq!(melodia_number(40320, &state), Some(-150));
        assert_eq!(melodia_number(40322, &state), Some(MelodiaGrade::Aaa.index() as i64));
        assert_eq!(melodia_number(40324, &state), Some(0));
        let state = SkinDrawState { best_ex_score: Some(2400), ..state };
        assert_eq!(melodia_number(40321, &state), Some(150));
    }

    #[test]
    fn one_note_count_drives_the_grade_the_rates_and_the_total_notes() {
        // 9 notes, heads and ticks in all, each worth 300.
        let play = SkinDrawState {
            score_per_note: 300,
            total_notes: 9,
            past_notes: 9,
            melodia_max_score: 2_700,
            melodia_judged_max: 2_700,
            ex_score: 2_430,
            ..Default::default()
        };
        assert_eq!(melodia_grade(&play), MelodiaGrade::Aaa);
        assert_eq!(play.max_score_play(), 2_700);
        // The total notes refs show that count.
        assert_eq!(crate::skin::skin_state_number(106, &play), Some(9));
        assert_eq!(crate::skin::skin_state_number(74, &play), Some(9));
        assert_eq!(crate::skin::skin_state_number(72, &play), Some(2_700));
        // The select screen row reads its own count the same way.
        let select = SkinDrawState {
            score_per_note: 300,
            select_screen: true,
            select_total_notes: 9,
            select_melodia_max_score: 2_700,
            select_ex_score: Some(2_429),
            ..Default::default()
        };
        assert_eq!(crate::skin::skin_state_number(106, &select), Some(9));
        assert_eq!(select.max_score_select(), 2_700);
        assert_eq!(current_rank_index(&select), Some(1));
        let select = SkinDrawState { select_ex_score: Some(2_430), ..select };
        assert_eq!(current_rank_index(&select), Some(0));
    }

    #[test]
    fn a_skin_with_a_12th_lamp_draws_hazard_clear_on_the_song_bars() {
        use crate::scene::SelectRowSnapshot;
        let hazard =
            SelectRowSnapshot { clear_type: "HazardClear".to_string(), ..Default::default() };
        let exhard = SelectRowSnapshot { clear_type: "ExHard".to_string(), ..Default::default() };
        // A list of 12 or more lamps has the HAZARD CLEAR slot. Shorter lists look as before.
        assert_eq!(select_row_lamp_slot(&hazard, 12), 11);
        assert_eq!(select_row_lamp_slot(&hazard, 20), 11);
        assert_eq!(select_row_lamp_slot(&hazard, 11), 7);
        assert_eq!(select_row_lamp_slot(&exhard, 12), 7);
        assert_eq!(select_row_clear_index(&hazard), 7);
    }

    #[test]
    fn refs_40350_and_40351_are_the_lamps_with_hazard_clear_as_11() {
        // Result: the lamp of this play and the previous best.
        let result = SkinDrawState {
            score_per_note: 300,
            select_clear_index: 7,
            hazard_clear: true,
            previous_best_clear_index: Some(7),
            previous_best_hazard_clear: true,
            result_failed: Some(false),
            ..Default::default()
        };
        let skin_number = crate::skin::skin_state_number;
        assert_eq!(skin_number(40350, &result), Some(11));
        assert_eq!(skin_number(40351, &result), Some(11));
        // 370 and 371 stay the EXHARD slot.
        assert_eq!(skin_number(370, &result), Some(7));
        assert_eq!(skin_number(371, &result), Some(7));
        // Another lamp keeps its plain value.
        let normal = SkinDrawState { select_clear_index: 5, hazard_clear: false, ..result.clone() };
        assert_eq!(skin_number(40350, &normal), Some(5));
        // Select: the selected row's lamp.
        let select = SkinDrawState {
            score_per_note: 300,
            select_screen: true,
            select_clear_index: 7,
            hazard_clear: true,
            ..Default::default()
        };
        assert_eq!(skin_number(40350, &select), Some(11));
        // Outside the Melodia rule the plain 370 value comes back.
        let other = SkinDrawState { score_per_note: 2, ..select };
        assert_eq!(skin_number(40350, &other), Some(7));
    }

    #[test]
    fn refs_40350_and_40351_pick_the_lamp_frames_of_an_image() {
        // A lamp image with a ref picks its frame through the image index table, not the numbers.
        let result = SkinDrawState {
            score_per_note: 300,
            select_clear_index: 7,
            hazard_clear: true,
            previous_best_clear_index: None,
            result_failed: Some(false),
            ..Default::default()
        };
        let frame = crate::skin::skin_image_index_number;
        assert_eq!(frame(40350, &result), Some(11));
        assert_eq!(frame(40351, &result), frame(371, &result));
        let normal = SkinDrawState { select_clear_index: 5, hazard_clear: false, ..result.clone() };
        assert_eq!(frame(40350, &normal), Some(5));
        let other = SkinDrawState { score_per_note: 2, ..result };
        assert_eq!(frame(40350, &other), Some(7));
    }

    #[test]
    fn refs_40350_and_40351_answer_on_the_play_screen() {
        let play = SkinDrawState {
            score_per_note: 300,
            play_screen: true,
            melodia_now_lamp: Some(11),
            melodia_best_lamp: Some(0),
            ..Default::default()
        };
        let number = crate::skin::skin_state_number;
        let frame = crate::skin::skin_image_index_number;
        for (ref_id, lamp) in [(40350, 11), (40351, 0)] {
            assert_eq!(number(ref_id, &play), Some(lamp));
            assert_eq!(frame(ref_id, &play), Some(lamp));
        }
        let best = SkinDrawState { melodia_best_lamp: Some(11), ..play.clone() };
        assert_eq!(number(40351, &best), Some(11));
        assert_eq!(frame(40351, &best), Some(11));
        // Outside the Melodia rule the snapshot carries neither.
        let other = SkinDrawState {
            score_per_note: 2,
            melodia_now_lamp: None,
            melodia_best_lamp: None,
            ..play
        };
        for (ref_id, plain) in [(40350, 370), (40351, 371)] {
            assert_eq!(number(ref_id, &other), number(plain, &other));
            assert_eq!(frame(ref_id, &other), frame(plain, &other));
        }
    }

    #[test]
    fn the_hs_refs_show_the_scroll_speed_and_the_popup_timer_follows_the_change() {
        let state = SkinDrawState {
            score_per_note: 300,
            hispeed_display: Some(2.05),
            scroll_speed_shown_ms: Some(120),
            ..Default::default()
        };
        // 310 is the whole part and 311 the hundredths.
        assert_eq!(crate::skin::skin_state_number(310, &state), Some(2));
        assert_eq!(crate::skin::skin_state_number(311, &state), Some(5));
        // The timer 40500 reads the time since the popup started, and is off when none is.
        let timer = |state: &SkinDrawState| {
            skin_timer_elapsed_ms(Some(SKIN_TIMER_MELODIA_SPEED_SHOWN), state)
        };
        assert_eq!(timer(&state), Some(120));
        let restarted = SkinDrawState { scroll_speed_shown_ms: Some(0), ..state.clone() };
        assert_eq!(timer(&restarted), Some(0));
        let off = SkinDrawState { scroll_speed_shown_ms: None, ..state };
        assert_eq!(timer(&off), None);
    }

    #[test]
    fn option_40210_is_the_hazard_clear_lamp() {
        let plain = SkinDrawState { score_per_note: 300, ..Default::default() };
        assert_eq!(melodia_option(40210, &plain), Some(false));
        let hazard = SkinDrawState { hazard_clear: true, ..plain.clone() };
        assert_eq!(melodia_option(40210, &hazard), Some(true));
        let other_rule = SkinDrawState { hazard_clear: true, ..Default::default() };
        assert_eq!(melodia_option(40210, &other_rule), Some(false));
        // The assist options: LIGHT quantize (bits 0 and 1) and the wider judge (bit 9).
        let assisted = SkinDrawState { melodia_assists: 0b10_0000_0011, ..plain.clone() };
        assert_eq!(melodia_option(40260, &assisted), Some(true));
        assert_eq!(melodia_option(40261, &assisted), Some(true));
        assert_eq!(melodia_option(40262, &assisted), Some(false));
        assert_eq!(melodia_option(40269, &assisted), Some(true));
        assert_eq!(melodia_assist_index(40260, &assisted), 1);
        assert_eq!(melodia_assist_index(40269, &assisted), 1);
        assert_eq!(melodia_assist_index(40265, &assisted), 0);
    }

    #[test]
    fn a_chosen_target_drives_the_pacemaker_ids() {
        // 10 notes, target 2250 (AA+ rounded up is 2550, AA is 2400, so pick AA at 2400).
        let base = state(1200, 5, 10);
        let state = SkinDrawState { target_ex_score: Some(2400), ..base };
        // Half the notes judged, so half the target.
        assert_eq!(melodia_number(40323, &state), Some(1200));
        assert_eq!(melodia_number(40320, &state), Some(0));
        assert_eq!(melodia_number(40322, &state), Some(MelodiaGrade::Aa.index() as i64));
        let graph = melodia_graph(40330, &state).unwrap();
        assert!((graph - 0.4).abs() < 1e-6, "{graph}");
    }

    #[test]
    fn the_ids_stay_silent_outside_the_melodia_rule_and_follow_gauge_and_key_mode() {
        let plain = SkinDrawState { ex_score: 10, past_notes: 5, ..Default::default() };
        assert_eq!(melodia_number(40325, &plain), None);
        assert_eq!(melodia_option(40200, &plain), Some(false));

        // The select screen reads the selected song's best score.
        let select = |score| SkinDrawState {
            select_screen: true,
            score_per_note: 300,
            select_row_kind: SelectRowKind::Song,
            select_in_library: true,
            select_ex_score: Some(score),
            select_total_notes: 100,
            ..Default::default()
        };
        assert_eq!(melodia_option(40201, &select(28_600)), Some(true));
        assert_eq!(melodia_option(40202, &select(25_800)), Some(true));
        assert_eq!(melodia_option(40203, &select(22_600)), Some(true));
        assert_eq!(melodia_option(40200, &select(30_000)), Some(true));
        assert_eq!(melodia_option(40201, &select(27_000)), Some(false));
        let state = SkinDrawState { gauge_type: 3, key_mode: KeyMode::K6, ..Default::default() };
        assert_eq!(melodia_option(40103, &state), Some(true));
        assert_eq!(melodia_option(40102, &state), Some(false));
        assert_eq!(melodia_option(40006, &state), Some(true));
    }

    #[test]
    fn select_rows_and_helpers_use_the_melodia_scale() {
        // 10 notes: a stored Melodia score of 2700 is exactly 90%, the start of AAA.
        let select = SkinDrawState {
            score_per_note: 300,
            select_screen: true,
            select_ex_score: Some(2700),
            select_total_notes: 10,
            ..Default::default()
        };
        assert_eq!(current_rank_index(&select), Some(0));
        let select = SkinDrawState { select_ex_score: Some(2699), ..select };
        assert_eq!(current_rank_index(&select), Some(1));
        let facts = ScoreGradeFacts::new_scaled(2699, 10, 300).unwrap();
        assert_eq!((facts.current_label(), facts.next_label()), ("AA", "AAA"));
        assert_eq!(facts.next_diff, -1);
        // The same score on the EX scale is far below.
        assert_eq!(ScoreGradeFacts::new_scaled(2699, 10, 2).unwrap().current_label(), "MAX");
        // The WMII helpers aim at the Melodia borders.
        let play = SkinDrawState {
            score_per_note: 300,
            ex_score: 2600,
            total_notes: 10,
            past_notes: 10,
            ..Default::default()
        };
        assert_eq!(wmii_next_rank_diff(&play), Some(100));
        assert_eq!(wmii_next_rank_stage(&play), Some(1));
        let result_rate = score_rate_parts_scaled(2850, 10, 300);
        assert_eq!(result_rate, (95, 0));
    }

    #[test]
    fn the_last_judge_answers_miss_and_empty() {
        let mut state = SkinDrawState { score_per_note: 300, ..Default::default() };
        assert_eq!(melodia_number(40301, &state), None);
        for (judge, id) in [
            (Judge::PGreat, 1),
            (Judge::Great, 2),
            (Judge::Good, 3),
            (Judge::Bad, 4),
            (Judge::Poor, 5),
            (Judge::EmptyPoor, 6),
        ] {
            state.last_judge = Some(judge);
            assert_eq!(melodia_number(40301, &state), Some(id));
        }
    }

    #[test]
    fn cool_plus_ids_follow_the_play_and_stay_off_under_other_rules() {
        let view =
            crate::snapshot::CoolPlusView { count: 7, threshold_ms: 15, last: [true, false] };
        let state = SkinDrawState { score_per_note: 300, cool_plus: view, ..Default::default() };
        assert_eq!(melodia_option(40220, &state), Some(true));
        assert_eq!(melodia_option(40221, &state), Some(false));
        assert_eq!(melodia_number(40342, &state), Some(7));
        assert_eq!(melodia_number(40343, &state), Some(15));
        // A GREAT after the COOL+ turns the option off.
        let after_great = SkinDrawState {
            cool_plus: crate::snapshot::CoolPlusView { last: [false, false], ..view },
            ..state.clone()
        };
        assert_eq!(melodia_option(40220, &after_great), Some(false));
        assert_eq!(melodia_number(40342, &after_great), Some(7));
        // Another rule: no option, no number.
        let other = SkinDrawState { score_per_note: 2, cool_plus: view, ..Default::default() };
        assert_eq!(melodia_option(40220, &other), Some(false));
        assert_eq!(melodia_number(40342, &other), None);
    }

    #[test]
    fn section_ids_follow_the_play_and_stay_off_under_other_rules() {
        use crate::snapshot::{MelodiaSectionView, SectionProgress};
        let view = MelodiaSectionView {
            stream: Some(SectionProgress { measure: 2, measures: 5 }),
            voltage: None,
        };
        let state =
            SkinDrawState { score_per_note: 300, melodia_sections: view, ..Default::default() };
        assert_eq!(melodia_option(40230, &state), Some(true));
        assert_eq!(melodia_option(40231, &state), Some(false));
        let numbers = [40360, 40361, 40362, 40363].map(|id| melodia_number(id, &state));
        assert_eq!(numbers, [Some(5), Some(2), Some(0), Some(0)]);
        let other =
            SkinDrawState { score_per_note: 2, melodia_sections: view, ..Default::default() };
        assert_eq!(melodia_option(40230, &other), Some(false));
        assert_eq!(melodia_number(40360, &other), None);
    }

    #[test]
    fn the_bpm_refs_show_the_charts_own_bpm_and_not_the_scroll_one() {
        use crate::snapshot::ChartBpm;
        let chart_bpm = ChartBpm { now: 180.0, min: 90.0, max: 200.0, has_stop: true };
        let state = SkinDrawState {
            now_bpm: 120.0,
            min_bpm: 120.0,
            max_bpm: 120.0,
            chart_bpm: Some(chart_bpm),
            ..Default::default()
        };
        let number = |id| crate::skin::skin_state_number(id, &state);
        assert_eq!((number(160), number(91), number(90)), (Some(180), Some(90), Some(200)));
    }

    #[test]
    fn melodia_draws_a_ez_ez_and_nm_in_their_base_colour_over_the_whole_bar() {
        // 12 nodes: the beatoraja layout of one gauge type is 6 logical slots, the odd one is the
        // image below the border and the even one the image above it.
        let node = |rule: usize, gauge_type: i32, part: i32| {
            let border = melodia_gauge_bar_border(rule, gauge_type, 0.0, 100.0);
            skin_gauge_sprite_node_index(
                skin_gauge_node_base(gauge_type),
                part,
                50,
                0,
                border,
                part as f32 * 100.0 / 50.0,
                36,
                0,
            ) % 2
        };
        for gauge_type in 0..=2 {
            for part in 1..=50 {
                assert_eq!(node(4, gauge_type, part), 1, "melodia type {gauge_type} part {part}");
                // The other rules keep the border 0 of this test: the image above it.
                assert_eq!(node(0, gauge_type, part), 0);
            }
        }
        // HARD, EX-HARD and HAZARD are not changed by the rule.
        for gauge_type in 3..=5 {
            assert_eq!(
                melodia_gauge_bar_border(4, gauge_type, 0.0, 100.0),
                melodia_gauge_bar_border(0, gauge_type, 0.0, 100.0)
            );
        }
        // A rule with a real clear line keeps it.
        assert_eq!(melodia_gauge_bar_border(0, 2, 80.0, 100.0), 80.0);
    }

    #[test]
    fn the_border_option_is_off_for_a_ez_ez_and_nm_under_melodia() {
        let state = |rule: usize, gauge_type: i32| SkinDrawState {
            rule_mode_index: rule,
            gauge_type,
            gauge: 50.0,
            gauge_max: 100.0,
            gauge_border: 0.0,
            play_screen: true,
            ..Default::default()
        };
        for gauge_type in 0..=2 {
            assert!(!test_skin_op(1240, &[], &state(4, gauge_type)), "melodia {gauge_type}");
            assert!(test_skin_op(1240, &[], &state(0, gauge_type)));
        }
        // HARD, EX-HARD and HAZARD keep it.
        for gauge_type in 3..=5 {
            assert!(test_skin_op(1240, &[], &state(4, gauge_type)));
        }
    }

    #[test]
    fn the_melodia_miss_count_leaves_the_empty_out() {
        let counts = crate::snapshot::DisplayJudgeCounts {
            bad: 16,
            poor: 19,
            empty_poor: 82,
            ..Default::default()
        };
        let melodia =
            SkinDrawState { score_per_note: 300, judge_counts: counts, ..Default::default() };
        assert_eq!(skin_state_number(427, &melodia), Some(35));
        assert_eq!(skin_state_number(426, &melodia), Some(19));
        assert_eq!(skin_state_number(76, &melodia), Some(35));
        let other = SkinDrawState { judge_counts: counts, ..Default::default() };
        assert_eq!(skin_state_number(427, &other), Some(117));
    }

    #[test]
    fn the_clock_numbers_21_to_26_carry_the_time_of_day_in_every_scene() {
        for (play_screen, select_screen) in [(false, false), (true, false), (false, true)] {
            let state = SkinDrawState { play_screen, select_screen, ..Default::default() };
            let value = |id| skin_state_number(id, &state).unwrap_or(-1);
            assert!(value(21) >= 2024, "year");
            assert!((1..=12).contains(&value(22)));
            assert!((1..=31).contains(&value(23)));
            assert!((0..24).contains(&value(24)));
            assert!((0..60).contains(&value(25)));
            assert!((0..60).contains(&value(26)));
        }
    }
}
