//! What the Melodia rule tells a skin: the 12 grades, the accuracy fraction, the pacemaker values
//! and the Melodia extension ids (40000 range, none of them is a beatoraja or BMZ id).

use bmz_gameplay::grade::MelodiaGrade;

use super::*;

/// `SkinDrawState::score_per_note` of a Melodia play.
const MELODIA_SCORE_PER_NOTE: u32 = 300;

pub(in crate::skin) fn melodia_on(state: &SkinDrawState) -> bool {
    state.score_per_note == MELODIA_SCORE_PER_NOTE && !state.select_screen
}

fn max_score_of(notes: u32) -> u32 {
    notes.saturating_mul(MELODIA_SCORE_PER_NOTE)
}

/// The most the whole chart scores: the exact maximum when the play knows it (long note ends and
/// ticks are worth 100), else 300 a note.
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

/// Melodia number ids: 40301, 40320-40326, 40340, 40341, 40400-40412.
pub(in crate::skin) fn melodia_number(ref_id: i32, state: &SkinDrawState) -> Option<i64> {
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

/// Melodia is on in play and result, and on the select screen the row score is a Melodia one only
/// when the select rule says so.
fn melodia_on_or_select(state: &SkinDrawState) -> bool {
    state.score_per_note == MELODIA_SCORE_PER_NOTE
}

/// Melodia option ids: the key modes 40004-40008, the gauges 40100-40105, the grades 40200-40203
/// and 40210 (the lamp is HAZARD CLEAR).
pub(in crate::skin) fn melodia_option(op: i32, state: &SkinDrawState) -> Option<bool> {
    match op {
        40004 => Some(state.key_mode == KeyMode::K4),
        40006 => Some(state.key_mode == KeyMode::K6),
        40008 => Some(state.key_mode == KeyMode::K8),
        // The gauge ids follow the gauge slots: A-EZ, EZ, NM, HD, EXH, HAZARD.
        40100..=40105 => Some(state.gauge_type == op - 40100),
        40210 => Some(melodia_on_or_select(state) && state.hazard_clear),
        40200..=40203 => {
            let grade = melodia_on(state).then(|| melodia_grade(state));
            let wanted = [
                MelodiaGrade::S,
                MelodiaGrade::AaaPlus,
                MelodiaGrade::AaPlus,
                MelodiaGrade::APlus,
            ][(op - 40200) as usize];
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
    fn the_exact_maximum_drives_the_grade_the_rates_and_the_total_notes() {
        // A chart of 1000 notes whose long notes make the maximum 2500, not 3000.
        let play = SkinDrawState {
            score_per_note: 300,
            total_notes: 10,
            melodia_ticks: 4,
            melodia_max_score: 2_500,
            melodia_judged_max: 2_500,
            past_notes: 14,
            ex_score: 2_250,
            ..Default::default()
        };
        // 2250 / 2500 is 90%, which is AAA. Over 3000 it would be 75%.
        assert_eq!(melodia_grade(&play), MelodiaGrade::Aaa);
        assert_eq!(melodia_number(40326, &play), Some(0));
        assert_eq!(play.max_score_play(), 2_500);
        assert_eq!(play.basis_play(), (25, 100));
        assert_eq!(crate::skin::skin_state_number(106, &play), Some(14));
        assert_eq!(crate::skin::skin_state_number(72, &play), Some(2_500));
        let facts = ScoreGradeFacts::new_scaled(2_250, 25, 100).unwrap();
        assert_eq!(facts.current_label(), "AAA");
        // The select screen row has its own maximum.
        let select = SkinDrawState {
            score_per_note: 300,
            select_screen: true,
            select_total_notes: 10,
            select_melodia_ticks: 4,
            select_melodia_max_score: 2_500,
            select_ex_score: Some(2_249),
            ..Default::default()
        };
        assert_eq!(select.max_score_select(), 2_500);
        assert_eq!(current_rank_index(&select), Some(1));
        let select = SkinDrawState { select_ex_score: Some(2_250), ..select };
        assert_eq!(current_rank_index(&select), Some(0));
    }

    #[test]
    fn option_40210_is_the_hazard_clear_lamp() {
        let plain = SkinDrawState { score_per_note: 300, ..Default::default() };
        assert_eq!(melodia_option(40210, &plain), Some(false));
        let hazard = SkinDrawState { hazard_clear: true, ..plain };
        assert_eq!(melodia_option(40210, &hazard), Some(true));
        let other_rule = SkinDrawState { hazard_clear: true, ..Default::default() };
        assert_eq!(melodia_option(40210, &other_rule), Some(false));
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
        let melodia = SkinDrawState { score_per_note: 300, judge_counts: counts, ..Default::default() };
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
