use bmz_chart::model::{LongNoteMode, LongNotePair, LongNoteStyle, NoteEvent};
use bmz_core::ids::SoundId;

use super::*;

/// 120 BPM, one 4/4 measure: 960 ticks and 500 ms a beat.
fn chart_of(taps: &[(Lane, u64)], longs: &[(Lane, u64, u64)]) -> PlayableChart {
    let mut chart = super::super::tests::chart();
    chart.lane_notes = std::array::from_fn(|_| Vec::new());
    chart.long_notes.clear();
    chart.timing_events.clear();
    chart.scroll_events.clear();
    let time = |tick: u64| TimeUs((tick * 500_000 / 960) as i64);
    let mut next = 1;
    let mut note = |chart: &mut PlayableChart, lane: Lane, kind, tick| {
        let id = NoteId(next);
        next += 1;
        chart.lane_notes[lane.index()].push(NoteEvent {
            id,
            lane,
            kind,
            tick: ChartTick(tick),
            sub_tick: 0,
            time: time(tick),
            sound: Some(SoundId(1)),
            layered_sounds: Vec::new(),
            damage: None,
        });
        id
    };
    for &(lane, tick) in taps {
        note(&mut chart, lane, NoteKind::Tap, tick);
    }
    for &(lane, start, end) in longs {
        let start_note_id = note(&mut chart, lane, NoteKind::LongStart, start);
        let end_note_id = note(&mut chart, lane, NoteKind::LongEnd, end);
        chart.long_notes.push(LongNotePair {
            lane,
            style: LongNoteStyle::ChannelPair,
            mode: Some(LongNoteMode::Ln),
            start_note_id,
            end_note_id,
            start_tick: ChartTick(start),
            start_sub_tick: 0,
            end_tick: ChartTick(end),
            end_sub_tick: 0,
            start_time: time(start),
            end_time: time(end),
            sound: None,
        });
    }
    for notes in &mut chart.lane_notes {
        notes.sort_by_key(|note| note.time);
    }
    chart.total_notes = scored_head_count(&chart) as u32;
    chart
}

fn ticks(chart: &PlayableChart, lane: Lane) -> Vec<u64> {
    // The constant tempo rebuilds the ticks from the times, so round to the nearest tick.
    chart.lane_notes[lane.index()]
        .iter()
        .map(|note| fractional_tick(note.tick, note.sub_tick).round() as u64)
        .collect()
}

fn run(chart: &mut PlayableChart, config: AssistOptionConfig) -> AssistRuntime {
    let mut runtime = apply_chart_assists_for_rule(chart, config, 1, true);
    let scratch: &[Lane] = if config.auto_scratch { &[Lane::Scratch] } else { &[] };
    apply_melodia_play_assists(chart, config, &mut runtime, scratch);
    runtime
}

fn assert_no_assist(runtime: AssistRuntime) {
    assert_eq!(runtime.level, AssistLevel::None);
    assert_eq!(crate::assist::recorded_mask(runtime), 0);
    assert!(runtime.score_update_enabled());
}

fn assert_assist(runtime: AssistRuntime, mask: u32) {
    assert_eq!(runtime.level, AssistLevel::Assist);
    assert_eq!(crate::assist::recorded_mask(runtime), mask);
    assert!(!runtime.score_update_enabled());
}

#[test]
fn quantize_moves_an_off_grid_note_to_the_nearest_point_and_leaves_the_others() {
    // A 64th after beat 1 (60 ticks), an 8th, a 24th and a note 10 ticks before beat 3.
    let mut chart = chart_of(
        &[(Lane::Key1, 1_020), (Lane::Key1, 1_440), (Lane::Key1, 2_080), (Lane::Key1, 2_870)],
        &[],
    );
    let config = AssistOptionConfig { note_quantize: NoteQuantize::Light, ..Default::default() };
    let runtime = run(&mut chart, config);

    assert_eq!(ticks(&chart, Lane::Key1), [960, 1_440, 2_080, 2_880]);
    let times: Vec<_> = chart.lane_notes[Lane::Key1.index()].iter().map(|n| n.time.0).collect();
    for (time, expected) in times.iter().zip([500_000, 750_000, 1_083_333, 1_500_000]) {
        assert!((time - expected).abs() <= 1, "{times:?}");
    }
    assert_assist(runtime, NOTE_QUANTIZE_MASK);
}

#[test]
fn quantize_of_a_chart_on_the_grid_is_no_assist() {
    let mut chart = chart_of(&[(Lane::Key1, 960), (Lane::Key2, 1_080), (Lane::Key3, 1_280)], &[]);
    let config = AssistOptionConfig { note_quantize: NoteQuantize::Light, ..Default::default() };
    assert_no_assist(run(&mut chart, config));
    // HEAVY has no 32nds, so the same chart moves there.
    let config = AssistOptionConfig { note_quantize: NoteQuantize::Heavy, ..Default::default() };
    assert_assist(run(&mut chart, config), NOTE_QUANTIZE_MASK);
}

#[test]
fn quantize_never_puts_two_notes_of_a_lane_together_and_keeps_long_notes_long() {
    let mut chart =
        chart_of(&[(Lane::Key1, 990), (Lane::Key1, 1_020)], &[(Lane::Key2, 1_930, 1_950)]);
    let config = AssistOptionConfig { note_quantize: NoteQuantize::Light, ..Default::default() };
    run(&mut chart, config);

    let taps = ticks(&chart, Lane::Key1);
    assert!(taps[0] < taps[1], "{taps:?}");
    // Both ends are nearest to beat 2, the length stays as it was.
    assert_eq!(ticks(&chart, Lane::Key2), [1_920, 1_940]);
    let pair = &chart.long_notes[0];
    assert_eq!((pair.start_tick.0, pair.end_tick.0), (1_920, 1_940));
    assert_eq!(pair.end_time, chart.lane_notes[Lane::Key2.index()][1].time);
}

#[test]
fn long_notes_become_normal_notes_at_their_heads() {
    let config = AssistOptionConfig {
        long_note_mode: AssistLongNoteMode::Remove,
        long_note_rate: 0.0,
        ..Default::default()
    };
    let mut chart = chart_of(&[(Lane::Key2, 960)], &[(Lane::Key1, 1_920, 3_840)]);
    let runtime = run(&mut chart, config);

    assert!(chart.long_notes.is_empty());
    assert_eq!(ticks(&chart, Lane::Key1), [1_920]);
    assert_eq!(chart.lane_notes[Lane::Key1.index()][0].kind, NoteKind::Tap);
    assert_eq!(bmz_gameplay::score::melodia_note_count(&chart), 2);
    assert_eq!(bmz_gameplay::judge::engine::melodia_long_parts(&chart), (0, 0));
    assert_assist(runtime, LEGACY_NOTE_MASK);

    assert_no_assist(run(&mut chart_of(&[(Lane::Key2, 960)], &[]), config));
}

#[test]
fn mines_are_removed_only_where_there_are_mines() {
    let config = AssistOptionConfig { mine_mode: AssistMineMode::Remove, ..Default::default() };
    let mut chart = chart_of(&[(Lane::Key1, 960), (Lane::Key2, 1_920)], &[]);
    chart.lane_notes[Lane::Key2.index()][0].kind = NoteKind::Mine;
    let runtime = run(&mut chart, config);
    assert!(chart.lane_notes[Lane::Key2.index()].is_empty());
    assert_assist(runtime, NO_MINE_MASK);

    assert_no_assist(run(&mut chart, config));
}

#[test]
fn chord_thinning_keeps_the_outermost_two_lanes_of_a_side() {
    let config = AssistOptionConfig { chord_thinning: true, ..Default::default() };
    let mut chart = chart_of(
        &[(Lane::Scratch, 960), (Lane::Key2, 960), (Lane::Key5, 960), (Lane::Key1, 1_920)],
        &[(Lane::Key3, 1_920, 3_840), (Lane::Key6, 1_920, 3_840)],
    );
    chart.total_notes = 6;
    let runtime = run(&mut chart, config);

    assert_eq!(ticks(&chart, Lane::Scratch), [960]);
    assert!(ticks(&chart, Lane::Key2).is_empty());
    assert_eq!(ticks(&chart, Lane::Key5), [960]);
    assert_eq!(ticks(&chart, Lane::Key1), [1_920]);
    assert!(ticks(&chart, Lane::Key3).is_empty());
    assert_eq!(ticks(&chart, Lane::Key6), [1_920, 3_840]);
    assert_eq!(chart.long_notes.len(), 1);
    assert_eq!(chart.total_notes, 4);
    // The sounds of the notes taken away still play, the long note end's too.
    assert_eq!(chart.bgm_events.len(), 3);
    assert_assist(runtime, CHORD_THINNING_MASK);

    // Two notes a side are no chord to thin, also across the two sides of a DP chart.
    let mut dp = chart_of(
        &[(Lane::Key1, 960), (Lane::Key2, 960), (Lane::Key8, 960), (Lane::Key9, 960)],
        &[],
    );
    dp.metadata.key_mode = KeyMode::K14;
    assert_no_assist(run(&mut dp, config));
}

#[test]
fn lane_auto_takes_the_masked_lanes_out_of_the_score() {
    let mask = 1 << Lane::Key2.index();
    let config = AssistOptionConfig { lane_auto: mask, ..Default::default() };
    let mut chart = chart_of(&[(Lane::Key1, 960), (Lane::Key2, 960), (Lane::Key2, 1_920)], &[]);
    let runtime = run(&mut chart, config);

    assert_eq!(chart.total_notes, 1);
    assert!(chart.lane_notes[Lane::Key2.index()].iter().all(|n| n.kind == NoteKind::DummyTap));
    assert_eq!(chart.bgm_events.len(), 2);
    assert_eq!(chart.lane_notes[Lane::Key1.index()][0].kind, NoteKind::Tap);
    assert_assist(runtime, LANE_AUTO_MASK);

    assert_no_assist(run(&mut chart_of(&[(Lane::Key1, 960)], &[]), config));
}

#[test]
fn auto_scratch_and_auto_ln_end_count_only_with_something_to_do() {
    let config = AssistOptionConfig { auto_scratch: true, auto_ln_end: true, ..Default::default() };
    assert_no_assist(run(&mut chart_of(&[(Lane::Key1, 960)], &[]), config));

    let mut chart = chart_of(&[(Lane::Scratch, 960)], &[]);
    assert_assist(run(&mut chart, config), AUTO_SCRATCH_MASK);
    assert_eq!(chart.total_notes, 0);

    let mut chart = chart_of(&[], &[(Lane::Key1, 960, 3_840)]);
    assert_assist(run(&mut chart, config), AUTO_LN_END_MASK);
}

#[test]
fn the_wider_judge_is_an_assist_on_any_chart_with_notes() {
    let config = AssistOptionConfig { expand_judge: true, ..Default::default() };
    assert_assist(run(&mut chart_of(&[(Lane::Key1, 960)], &[]), config), EXPAND_JUDGE_MASK);
    assert_no_assist(run(&mut chart_of(&[], &[]), config));
    let rates = judge_window_rates(config, RuleMode::Melodia, CourseJudgeConstraint::Normal);
    assert!(rates.melodia_wide);
    assert_eq!(rates.keys, [100; 3]);
}

#[test]
fn a_replay_gets_back_the_assists_that_acted() {
    let config = AssistOptionConfig {
        note_quantize: NoteQuantize::Light,
        chord_thinning: true,
        expand_judge: true,
        lane_auto: 1 << Lane::Key7.index(),
        ..Default::default()
    };
    // Nothing to thin, move or play automatically: only the wider judge acted.
    let runtime = run(&mut chart_of(&[(Lane::Key1, 960)], &[]), config);
    let record = MelodiaAssistRecord::of(runtime).unwrap();
    assert_eq!(record, MelodiaAssistRecord { wide_judge: true, ..Default::default() });
    let mut replayed = AssistOptionConfig::default();
    record.apply(&mut replayed);
    assert!(replayed.expand_judge && !replayed.chord_thinning && replayed.lane_auto == 0);
}
