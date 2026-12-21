use super::*;
use crate::judge::window::judge_windows_for_keymode_and_rule_mode;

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
    let outcome = melodia().process_input(&chart, press_lane_at(Lane::Scratch, TimeUs(1_030_000)));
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
