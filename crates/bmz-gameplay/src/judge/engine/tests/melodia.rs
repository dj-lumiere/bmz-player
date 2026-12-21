use super::*;
use crate::judge::model::MelodiaHold;
use crate::judge::window::judge_windows_for_keymode_and_rule_mode;
use bmz_core::time::ChartTick;

fn melodia() -> JudgeEngine {
    JudgeEngine::new_with_window_set(
        judge_windows_for_keymode_and_rule_mode(KeyMode::K7, RuleMode::Melodia),
        RuleMode::Melodia,
    )
}

fn judge_of(outcome: &JudgeOutcome) -> Judge {
    outcome.events.last().expect("an event").judge
}

#[test]
fn window_edges_are_inclusive() {
    let cases = [
        (30_000, Judge::PGreat),
        (30_001, Judge::Great),
        (80_000, Judge::Great),
        (80_001, Judge::Good),
        (130_000, Judge::Good),
        (130_001, Judge::Bad),
        (180_000, Judge::Bad),
        (-30_000, Judge::PGreat),
        (-80_000, Judge::Great),
        (-130_000, Judge::Good),
        (-180_000, Judge::Bad),
    ];
    for (offset, expected) in cases {
        let chart = chart_with_tap(TimeUs(1_000_000));
        let outcome = melodia().process_input(&chart, press_at(TimeUs(1_000_000 + offset)));
        assert_eq!(judge_of(&outcome), expected, "offset {offset}");
    }
}

#[test]
fn press_outside_180ms_is_empty_and_the_note_stays_until_it_is_missed() {
    let chart = chart_with_tap(TimeUs(1_000_000));
    let mut engine = melodia();
    for offset in [-180_001, 180_001] {
        let outcome = engine.process_input(&chart, press_at(TimeUs(1_000_000 + offset)));
        assert_eq!(outcome.events.len(), 1);
        assert_eq!(judge_of(&outcome), Judge::EmptyPoor);
        assert_eq!(outcome.events[0].note_id, None);
        assert!(!engine.core.judged_notes.contains_key(&NoteId(1)));
    }
    // The EMPTY at +180.001 ms did not consume the note, and it is missed once it has passed.
    assert!(engine.process_misses(&chart, TimeUs(1_180_000)).events.is_empty());
    let missed = engine.process_misses(&chart, TimeUs(1_180_001));
    assert_eq!(judge_of(&missed), Judge::Poor);
}

#[test]
fn press_with_no_notes_at_all_is_empty() {
    let chart = chart_with_tap(TimeUs(1_000_000));
    let outcome = melodia().process_input(&chart, press_lane_at(Lane::Key3, TimeUs(1_000_000)));
    assert_eq!(judge_of(&outcome), Judge::EmptyPoor);
}

#[test]
fn a_press_takes_the_earliest_unjudged_note_in_range() {
    // The first note is 150 ms away (BAD) and the second is exact. Melodia still takes the first.
    let chart = chart_with_two_taps(TimeUs(1_000_000), TimeUs(1_150_000));
    let mut engine = melodia();
    let outcome = engine.process_input(&chart, press_at(TimeUs(1_150_000)));
    assert_eq!(outcome.events[0].note_id, Some(NoteId(1)));
    assert_eq!(judge_of(&outcome), Judge::Bad);
    let second = engine.process_input(&chart, press_at(TimeUs(1_150_000)));
    assert_eq!(second.events[0].note_id, Some(NoteId(2)));
    assert_eq!(judge_of(&second), Judge::PGreat);
}

#[test]
fn the_same_windows_apply_to_the_scratch() {
    let chart = chart_with_lane_tap(Lane::Scratch, TimeUs(1_000_000));
    let outcome = melodia().process_input(&chart, press_lane_at(Lane::Scratch, TimeUs(1_025_000)));
    assert_eq!(judge_of(&outcome), Judge::PGreat);
}

#[test]
fn ln_released_early_becomes_bad_and_the_last_100ms_count_as_held() {
    let chart = chart_with_long_start(TimeUs(1_000_000), TimeUs(2_000_000));
    let mut engine = melodia();
    let start = engine.process_input(&chart, press_at(TimeUs(1_000_000)));
    // A LN has one judgement, given when it ends.
    assert!(start.events.iter().all(|event| !event.affects_score));
    let end = engine.process_input(&chart, release_at(TimeUs(1_899_999)));
    assert_eq!(end.events.len(), 1);
    assert_eq!(judge_of(&end), Judge::Bad);

    let mut engine = melodia();
    engine.process_input(&chart, press_at(TimeUs(1_040_000)));
    let end = engine.process_input(&chart, release_at(TimeUs(1_900_000)));
    assert_eq!(judge_of(&end), Judge::Great);
}

#[test]
fn ln_held_to_the_end_keeps_the_start_judgement() {
    let chart = chart_with_long_start(TimeUs(1_000_000), TimeUs(2_000_000));
    let mut engine = melodia();
    engine.process_input(&chart, press_at(TimeUs(1_020_000)));
    let end = engine.process_misses(&chart, TimeUs(2_000_001));
    assert_eq!(judge_of(&end), Judge::PGreat);
}

fn cn_chart() -> PlayableChart {
    let mut chart = chart_with_long_start(TimeUs(1_000_000), TimeUs(2_000_000));
    chart.metadata.long_note_mode = LongNoteMode::Cn;
    chart
}

#[test]
fn cn_end_is_cool_when_held_to_the_last_100ms_and_bad_when_released_earlier() {
    let chart = cn_chart();
    let mut engine = melodia();
    let start = engine.process_input(&chart, press_at(TimeUs(1_000_000)));
    assert_eq!(judge_of(&start), Judge::PGreat);
    let end = engine.process_input(&chart, release_at(TimeUs(1_900_000)));
    assert_eq!(judge_of(&end), Judge::PGreat);

    let mut engine = melodia();
    engine.process_input(&chart, press_at(TimeUs(1_000_000)));
    let end = engine.process_input(&chart, release_at(TimeUs(1_899_999)));
    assert_eq!(judge_of(&end), Judge::Bad);
}

#[test]
fn cn_held_past_its_end_gets_a_cool_end_at_the_end_time() {
    let chart = cn_chart();
    let mut engine = melodia();
    engine.process_input(&chart, press_at(TimeUs(1_000_000)));
    assert!(engine.process_misses(&chart, TimeUs(1_999_999)).events.is_empty());
    let end = engine.process_misses(&chart, TimeUs(2_000_000));
    assert_eq!(judge_of(&end), Judge::PGreat);
    assert_eq!(end.events[0].note_id, Some(NoteId(2)));
}

#[test]
fn cn_with_a_missed_start_misses_both_judgements() {
    let chart = cn_chart();
    let mut engine = melodia();
    let outcome = engine.process_misses(&chart, TimeUs(1_180_001));
    assert_eq!(outcome.events.len(), 2);
    assert!(outcome.events.iter().all(|event| event.judge == Judge::Poor));
}

#[test]
fn mine_hit_reports_for_a_held_lane() {
    let chart = chart_with_mine(TimeUs(1_000_000), 8.0);
    let mut engine = melodia();
    let mut held = [None; LANE_COUNT];
    held[Lane::Key1.index()] = Some(TimeUs(1_000_000));
    let outcome = engine.process_mine_passes(&chart, TimeUs(1_000_000), &held);
    assert_eq!(outcome.mine_hits.len(), 1);
    assert!(outcome.events.is_empty());
}

fn hcn_chart() -> PlayableChart {
    let mut chart = chart_with_long_start(TimeUs(1_000_000), TimeUs(2_000_000));
    chart.metadata.long_note_mode = LongNoteMode::Hcn;
    chart.metadata.initial_bpm = 120.0;
    // 120 BPM: 960 ticks are 500 ms, so the 1/4 beat grid is every 125 ms.
    chart.long_notes[0].start_tick = ChartTick(1920);
    chart.long_notes[0].end_tick = ChartTick(3840);
    chart
}

fn melodia_holds(outcome: &JudgeOutcome) -> Vec<(i64, MelodiaHold)> {
    outcome
        .hold_ticks
        .iter()
        .filter_map(|event| event.melodia.map(|hold| (event.time.0, hold)))
        .collect()
}

fn ticks(outcome: &JudgeOutcome) -> Vec<(i64, bool)> {
    melodia_holds(outcome)
        .into_iter()
        .filter_map(|(time, hold)| match hold {
            MelodiaHold::Tick { held } => Some((time, held)),
            _ => None,
        })
        .collect()
}

fn body_us(outcome: &JudgeOutcome, held: bool) -> i64 {
    outcome
        .hold_ticks
        .iter()
        .filter(|event| event.increase == held)
        .filter_map(|event| match event.melodia {
            Some(MelodiaHold::Body { duration_us }) => Some(duration_us),
            _ => None,
        })
        .sum()
}

#[test]
fn hcn_ticks_every_quarter_beat_are_cool_while_held_to_the_end() {
    let chart = hcn_chart();
    let mut engine = melodia();
    let mut outcome = engine.process_input(&chart, press_at(TimeUs(1_000_000)));
    append_outcome(&mut outcome, engine.process_misses(&chart, TimeUs(2_000_001)));
    let expected: Vec<_> = (1..=8).map(|k| (1_000_000 + k * 125_000, true)).collect();
    assert_eq!(ticks(&outcome), expected);
    assert_eq!(body_us(&outcome, true), 1_000_000);
    assert_eq!(body_us(&outcome, false), 0);
    // The end is a COOL and the ticks are no judge events.
    let scored: Vec<_> = outcome.events.iter().filter(|e| e.affects_score).collect();
    assert_eq!(scored.len(), 2);
    assert!(scored.iter().all(|event| event.judge == Judge::PGreat));
    assert!(engine.is_exhausted(&chart));
}

#[test]
fn hcn_release_and_regrab_judge_ticks_by_the_key_state() {
    let chart = hcn_chart();
    let mut engine = melodia();
    let mut outcome = engine.process_input(&chart, press_at(TimeUs(1_000_000)));
    append_outcome(&mut outcome, engine.process_input(&chart, release_at(TimeUs(1_400_000))));
    let regrab = engine.process_input(&chart, press_at(TimeUs(1_600_000)));
    // The regrab takes no note and gives no EMPTY.
    assert!(regrab.events.is_empty());
    append_outcome(&mut outcome, regrab);
    append_outcome(&mut outcome, engine.process_misses(&chart, TimeUs(2_000_001)));
    let by_time = |time: i64| ticks(&outcome).into_iter().find(|t| t.0 == time).unwrap().1;
    assert!(by_time(1_375_000));
    assert!(!by_time(1_500_000));
    assert!(by_time(1_625_000));
    assert!(by_time(2_000_000));
    assert_eq!(
        melodia_holds(&outcome).iter().filter(|(_, h)| *h == MelodiaHold::EarlyRelease).count(),
        1
    );
    assert_eq!(body_us(&outcome, false), 200_000);
    assert_eq!(body_us(&outcome, true), 800_000);
}

#[test]
fn hcn_ticks_before_the_start_is_judged_wait_for_it() {
    let chart = hcn_chart();
    // The start is hit late (BAD) after the first tick came due: that tick is a COOL.
    let mut engine = melodia();
    let hit = engine.process_input(&chart, press_at(TimeUs(1_140_000)));
    assert_eq!(ticks(&hit), vec![(1_125_000, true)]);
    // The start is missed: the waiting tick is a BAD.
    let mut engine = melodia();
    let missed = engine.process_misses(&chart, TimeUs(1_180_001));
    assert_eq!(ticks(&missed), vec![(1_125_000, false)]);
}

#[test]
fn hcn_release_in_the_last_100ms_counts_as_held() {
    let chart = hcn_chart();
    let mut engine = melodia();
    let mut outcome = engine.process_input(&chart, press_at(TimeUs(1_000_000)));
    append_outcome(&mut outcome, engine.process_input(&chart, release_at(TimeUs(1_950_000))));
    append_outcome(&mut outcome, engine.process_misses(&chart, TimeUs(2_000_001)));
    assert!(ticks(&outcome).iter().all(|(_, held)| *held));
    assert!(
        melodia_holds(&outcome).iter().all(|(_, h)| *h != MelodiaHold::EarlyRelease),
        "a release in the last 100 ms is not early"
    );
    assert_eq!(body_us(&outcome, false), 0);
}

#[test]
fn hcn_early_release_ends_with_a_bad_and_a_missed_start_misses_both() {
    let chart = hcn_chart();
    let mut engine = melodia();
    engine.process_input(&chart, press_at(TimeUs(1_000_000)));
    let released = engine.process_input(&chart, release_at(TimeUs(1_500_000)));
    assert_eq!(judge_of(&released), Judge::Bad);
    let mut engine = melodia();
    let missed = engine.process_misses(&chart, TimeUs(1_180_001));
    assert_eq!(missed.events.iter().filter(|e| e.judge == Judge::Poor).count(), 2);
}

#[test]
fn ranked_and_playback_rate_windows_keep_the_melodia_widths() {
    let base = judge_windows_for_keymode_and_rule_mode(KeyMode::K7, RuleMode::Melodia);
    // Practice rank 100 and playback at 150%: the widths are wall time, so the chart time ones are 1.5 times.
    let mut engine = melodia();
    engine.set_ranked_window_set(base, 100, RuleMode::Melodia, KeyMode::K7, 150);
    let window = engine.core.window_set.note;
    assert_eq!(
        (window.pgreat_us, window.great_us, window.good_us, window.bad_slow_us),
        (45_000, 120_000, 195_000, 270_000)
    );
    // Every rank gives the same single judge, COOL up to 30 ms and GREAT just after.
    for percent in [0, 33, 67, 100, 133, 167, 300] {
        for (offset, expected) in [
            (30_000, Judge::PGreat),
            (30_001, Judge::Great),
            (-30_000, Judge::PGreat),
            (-30_001, Judge::Great),
        ] {
            let mut engine = melodia();
            engine.set_ranked_window_set(base, percent, RuleMode::Melodia, KeyMode::K7, 100);
            let chart = chart_with_tap(TimeUs(1_000_000));
            let outcome = engine.process_input(&chart, press_at(TimeUs(1_000_000 + offset)));
            assert_eq!(judge_of(&outcome), expected, "rank {percent} offset {offset}");
        }
    }
}

#[test]
fn hcn_grace_follows_the_playback_rate() {
    let base = judge_windows_for_keymode_and_rule_mode(KeyMode::K7, RuleMode::Melodia);
    let chart = hcn_chart();
    let early = |at: i64| {
        let mut engine = melodia();
        engine.set_ranked_window_set(base, 100, RuleMode::Melodia, KeyMode::K7, 150);
        engine.process_input(&chart, press_at(TimeUs(1_000_000)));
        let released = engine.process_input(&chart, release_at(TimeUs(at)));
        melodia_holds(&released).iter().any(|(_, hold)| *hold == MelodiaHold::EarlyRelease)
    };
    // At 150% the last 100 ms of wall time are 150 ms of chart time.
    assert!(!early(1_860_000));
    assert!(early(1_840_000));
}

#[test]
fn melodia_judges_9k_like_7k_a_bad_consumes_the_note() {
    let windows = judge_windows_for_keymode_and_rule_mode(KeyMode::K9, RuleMode::Melodia);
    assert_eq!(windows, judge_windows_for_keymode_and_rule_mode(KeyMode::K7, RuleMode::Melodia));
    let chart = chart_with_tap(TimeUs(1_000_000));
    let mut engine = JudgeEngine::new_with_window_set_algorithm_and_keymode(
        windows,
        RuleMode::Melodia,
        JudgeAlgorithm::Combo,
        KeyMode::K9,
    );
    let bad = engine.process_input(&chart, press_at(TimeUs(1_150_000)));
    assert_eq!(judge_of(&bad), Judge::Bad);
    // The BAD took the note, so the next press has none to hit and is an EMPTY.
    let again = engine.process_input(&chart, press_at(TimeUs(1_160_000)));
    assert_eq!(judge_of(&again), Judge::EmptyPoor);
    assert!(!crate::score::empty_poor_breaks_combo_for_rule_mode(KeyMode::K9, RuleMode::Melodia));
}
