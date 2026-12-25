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
    lane_hcn_chart(Lane::Key1)
}

fn lane_hcn_chart(lane: Lane) -> PlayableChart {
    let mut chart = chart_with_lane_long_start(lane, TimeUs(1_000_000), TimeUs(2_000_000));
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

fn scratch_press(time: i64, direction: bmz_core::input::ScratchDirection) -> InputEvent {
    InputEvent { scratch_direction: Some(direction), ..press_lane_at(Lane::Scratch, TimeUs(time)) }
}

fn scratch_release(time: i64, direction: bmz_core::input::ScratchDirection) -> InputEvent {
    InputEvent {
        scratch_direction: Some(direction),
        ..release_lane_at(Lane::Scratch, TimeUs(time))
    }
}

#[test]
fn a_held_long_note_is_a_head_eight_cool_ticks_and_a_cool_end() {
    let chart = hcn_chart();
    let mut engine = melodia();
    let mut outcome = engine.process_input(&chart, press_at(TimeUs(1_000_000)));
    assert_eq!(judge_of(&outcome), Judge::PGreat);
    append_outcome(&mut outcome, engine.process_misses(&chart, TimeUs(2_000_001)));
    let expected: Vec<_> = (1..=8).map(|k| (1_000_000 + k * 125_000, true)).collect();
    assert_eq!(ticks(&outcome), expected);
    // The head is the only judge event, and the end note is judged.
    assert_eq!(outcome.events.iter().filter(|e| e.affects_score).count(), 1);
    assert!(engine.core.judged_notes.contains_key(&NoteId(2)));
    assert!(engine.is_exhausted(&chart));
}

#[test]
fn release_and_regrab_miss_the_ticks_in_between_and_the_end_stays_cool() {
    let chart = hcn_chart();
    let mut engine = melodia();
    let mut outcome = engine.process_input(&chart, press_at(TimeUs(1_000_000)));
    // A release gives no judgement of its own.
    let release = engine.process_input(&chart, release_at(TimeUs(1_400_000)));
    assert!(release.events.is_empty());
    append_outcome(&mut outcome, release);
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
}

#[test]
fn an_end_not_held_is_a_miss_and_the_grace_counts_as_held() {
    let chart = hcn_chart();
    let mut engine = melodia();
    let mut outcome = engine.process_input(&chart, press_at(TimeUs(1_000_000)));
    append_outcome(&mut outcome, engine.process_input(&chart, release_at(TimeUs(1_819_999))));
    append_outcome(&mut outcome, engine.process_misses(&chart, TimeUs(2_000_001)));
    assert!(engine.is_exhausted(&chart));
    assert!(ticks(&outcome).contains(&(1_875_000, false)));

    let mut engine = melodia();
    let mut outcome = engine.process_input(&chart, press_at(TimeUs(1_000_000)));
    append_outcome(&mut outcome, engine.process_input(&chart, release_at(TimeUs(1_820_000))));
    append_outcome(&mut outcome, engine.process_misses(&chart, TimeUs(2_000_001)));
    // The last tick is in the grace span too.
    assert!(ticks(&outcome).iter().all(|&(_, held)| held));
}

#[test]
fn a_release_at_the_end_time_or_just_after_it_is_held_like_autoplay() {
    let chart = hcn_chart();
    for release in [2_000_000, 2_050_000] {
        let mut engine = melodia();
        let mut outcome = engine.process_input(&chart, press_at(TimeUs(1_000_000)));
        append_outcome(&mut outcome, engine.process_input(&chart, release_at(TimeUs(release))));
        append_outcome(&mut outcome, engine.process_misses(&chart, TimeUs(2_100_001)));
        assert_eq!(ticks(&outcome).len(), 8);
        assert!(ticks(&outcome).iter().all(|&(_, held)| held));
    }
}

#[test]
fn a_missed_head_does_not_miss_the_ticks_or_the_end_they_follow_the_key() {
    let chart = hcn_chart();
    let mut engine = melodia();
    let missed = engine.process_misses(&chart, TimeUs(1_180_001));
    assert_eq!(judge_of(&missed), Judge::Poor);
    // The tick that waited for the head is a MISS.
    assert_eq!(ticks(&missed), vec![(1_125_000, false)]);
    // Nobody grabs it: the rest are MISSes and the end too.
    let mut outcome = missed;
    append_outcome(&mut outcome, engine.process_misses(&chart, TimeUs(2_000_001)));
    assert!(ticks(&outcome).iter().all(|&(_, held)| !held));
    // Grabbing the missed note later (no EMPTY) makes the later ticks and the end COOL.
    let mut engine = melodia();
    let mut outcome = engine.process_misses(&chart, TimeUs(1_180_001));
    let grab = engine.process_input(&chart, press_at(TimeUs(1_400_000)));
    assert!(grab.events.is_empty());
    append_outcome(&mut outcome, grab);
    append_outcome(&mut outcome, engine.process_misses(&chart, TimeUs(2_000_001)));
    let by_time = |time: i64| ticks(&outcome).into_iter().find(|t| t.0 == time).unwrap().1;
    assert!(!by_time(1_375_000));
    assert!(by_time(1_500_000));
}

#[test]
fn a_turntable_end_is_always_cool_and_a_direction_change_is_no_release() {
    use bmz_core::input::ScratchDirection::{Down, Up};
    let chart = lane_hcn_chart(Lane::Scratch);
    let mut engine = melodia();
    let mut outcome = engine.process_input(&chart, scratch_press(1_000_000, Down));
    // The turntable reverses at 1.5 s: the new direction is pressed before the old one lets go.
    append_outcome(&mut outcome, engine.process_input(&chart, scratch_press(1_500_000, Up)));
    append_outcome(&mut outcome, engine.process_input(&chart, scratch_release(1_500_000, Down)));
    append_outcome(&mut outcome, engine.process_misses(&chart, TimeUs(2_000_001)));
    assert!(ticks(&outcome).iter().all(|&(_, held)| held), "{:?}", ticks(&outcome));

    // Even a turntable that stopped spinning early gets a COOL end, but its ticks are MISSes.
    let mut engine = melodia();
    let mut outcome = engine.process_input(&chart, scratch_press(1_000_000, Down));
    append_outcome(&mut outcome, engine.process_input(&chart, scratch_release(1_300_000, Down)));
    append_outcome(&mut outcome, engine.process_misses(&chart, TimeUs(2_000_001)));
    let by_time = |time: i64| ticks(&outcome).into_iter().find(|t| t.0 == time).unwrap().1;
    assert!(by_time(1_250_000));
    assert!(!by_time(1_500_000));
}

#[test]
fn ticks_are_at_least_100ms_apart_at_a_high_bpm() {
    use bmz_chart::timing::TimingMap;
    // 480 BPM: the 1/4 beat grid is 31.25 ms, so every fourth point (125 ms) is kept.
    let timing = TimingMap::from_chart_timing_events(480.0, &[]);
    let ticks = melodia_tick_times(&timing, ChartTick(0), ChartTick(960 * 4), TimeUs(1_000_000));
    let times: Vec<i64> = ticks.iter().map(|t| t.0 - 1_000_000).collect();
    assert_eq!(times, vec![125_000, 250_000, 375_000, 500_000]);
    // 300 BPM: a 50 ms grid keeps every second point.
    let timing = TimingMap::from_chart_timing_events(300.0, &[]);
    let ticks = melodia_tick_times(&timing, ChartTick(0), ChartTick(960 * 5), TimeUs(0));
    assert!(ticks.windows(2).all(|pair| pair[1].0 - pair[0].0 >= 100_000));
    assert_eq!(ticks.first().map(|t| t.0), Some(100_000));
    // A normal tempo keeps every point.
    let timing = TimingMap::from_chart_timing_events(120.0, &[]);
    let ticks = melodia_tick_times(&timing, ChartTick(0), ChartTick(960 * 2), TimeUs(0));
    assert_eq!(ticks.len(), 8);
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

#[test]
fn a_chart_counts_notes_heads_and_ticks_as_300_each_and_leaves_the_end_out() {
    let chart = hcn_chart();
    assert_eq!(crate::judge::engine::melodia_long_parts(&chart), (1, 8));
    // The head and the end make two scored notes, the end is dropped and 8 ticks are added.
    assert_eq!(crate::score::melodia_note_count(&chart), 1 + 8);
    assert_eq!(crate::score::melodia_max_score(&chart, 9), 300 * 9);
}

#[test]
fn auto_ln_end_holds_a_hit_long_note_to_the_end() {
    let chart = hcn_chart();
    let mut engine = melodia();
    engine.set_melodia_auto_ln_end(true);
    let mut outcome = engine.process_input(&chart, press_at(TimeUs(1_000_000)));
    append_outcome(&mut outcome, engine.process_input(&chart, release_at(TimeUs(1_100_000))));
    append_outcome(&mut outcome, engine.process_misses(&chart, TimeUs(2_000_001)));
    assert_eq!(ticks(&outcome).len(), 8);
    assert!(ticks(&outcome).iter().all(|&(_, held)| held));

    // A missed head holds nothing.
    let mut engine = melodia();
    engine.set_melodia_auto_ln_end(true);
    let mut outcome = engine.process_misses(&chart, TimeUs(1_180_001));
    append_outcome(&mut outcome, engine.process_misses(&chart, TimeUs(2_000_001)));
    assert!(ticks(&outcome).iter().all(|&(_, held)| !held));
}

#[test]
fn the_wider_judge_is_one_and_a_half_times_as_wide() {
    let base = judge_windows_for_keymode_and_rule_mode(KeyMode::K7, RuleMode::Melodia);
    let rates = crate::judge::window::JudgeWindowRates { melodia_wide: true, ..Default::default() };
    for window in [
        rates.for_rank(base, 100, RuleMode::Melodia, KeyMode::K7).note,
        rates.for_rank(base, 33, RuleMode::Melodia, KeyMode::K7).scratch,
    ] {
        assert_eq!(
            (window.pgreat_us, window.great_us, window.good_us, window.bad_slow_us),
            (45_000, 120_000, 195_000, 270_000)
        );
        assert_eq!(window.bad_fast_us, 270_000);
    }
}

/// Two long notes on one lane, each shorter than the BAD window, 80 ms apart (a 1/16 at 185 BPM).
/// The first is done at its end, so the press of the second is its head and nothing is missed.
#[test]
fn a_long_note_shorter_than_the_bad_window_leaves_the_lane_at_its_end() {
    let mut chart = chart_with_lane_long_start(Lane::Key1, TimeUs(1_000_000), TimeUs(1_080_000));
    chart.metadata.long_note_mode = LongNoteMode::Hcn;
    let mut second = chart.lane_notes[Lane::Key1.index()].clone();
    for (note, (id, time)) in second.iter_mut().zip([(3, 1_160_000), (4, 1_240_000)]) {
        note.id = NoteId(id);
        note.time = TimeUs(time);
    }
    chart.lane_notes[Lane::Key1.index()].extend(second);
    let mut pair = chart.long_notes[0].clone();
    pair.start_note_id = NoteId(3);
    pair.end_note_id = NoteId(4);
    pair.start_time = TimeUs(1_160_000);
    pair.end_time = TimeUs(1_240_000);
    chart.long_notes.push(pair);
    let mut engine = melodia();
    let mut all = Vec::new();
    for (time, press) in
        [(1_000_000, true), (1_080_000, false), (1_160_000, true), (1_240_000, false)]
    {
        for now in (time - 60_000..=time).step_by(16_000) {
            all.extend(engine.process_misses(&chart, TimeUs(now)).events);
        }
        let input =
            if press { press_at(TimeUs(time)) } else { release_lane_at(Lane::Key1, TimeUs(time)) };
        all.extend(engine.process_input(&chart, input).events);
    }
    all.extend(engine.process_misses(&chart, TimeUs(2_000_000)).events);
    let heads: Vec<_> =
        all.iter().filter(|e| e.affects_score).map(|e| (e.note_id, e.judge)).collect();
    assert_eq!(heads, vec![(Some(NoteId(1)), Judge::PGreat), (Some(NoteId(3)), Judge::PGreat)]);
}

#[test]
fn the_grace_comes_from_the_rule_and_a_release_150ms_before_the_end_is_held() {
    let grace = i64::from(crate::rule::melodia_rule().long_note_end_grace_ms) * 1_000;
    assert_eq!(grace, 180_000);
    let windows = judge_windows_for_keymode_and_rule_mode(KeyMode::K7, RuleMode::Melodia);
    assert_eq!(windows.long_note_end.fast_bands, Some([grace; 3]));
    let chart = hcn_chart();
    let mut engine = melodia();
    let mut outcome = engine.process_input(&chart, press_at(TimeUs(1_000_000)));
    append_outcome(&mut outcome, engine.process_input(&chart, release_at(TimeUs(1_850_000))));
    append_outcome(&mut outcome, engine.process_misses(&chart, TimeUs(2_000_001)));
    assert!(ticks(&outcome).contains(&(1_875_000, true)));
    assert!(ticks(&outcome).iter().all(|&(_, held)| held));
}
