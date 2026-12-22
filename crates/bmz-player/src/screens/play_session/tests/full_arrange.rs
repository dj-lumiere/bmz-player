use super::*;

const FULL_OPTIONS: [DoubleOption; 4] = [
    DoubleOption::FullRandom,
    DoubleOption::FullSRandom,
    DoubleOption::FullRandomPlus,
    DoubleOption::FullSRandomPlus,
];

/// The BMS channels of both sides, scratches included, in lane order.
const CHANNELS: [&str; 16] = [
    "16", "11", "12", "13", "14", "15", "18", "19", "26", "21", "22", "23", "24", "25", "28", "29",
];

/// One note per lane of a 14K chart, each at its own time, so the time names the source lane.
fn one_note_per_lane() -> String {
    let mut text = "#PLAYER 3\n#BPM 120\n#WAV01 a.wav\n".to_string();
    for (index, channel) in CHANNELS.iter().enumerate() {
        let mut slots = vec!["00"; 16];
        slots[index] = "01";
        text.push_str(&format!("#001{channel}:{}\n", slots.concat()));
    }
    text
}

/// Long notes on some lanes with dense taps on the others.
fn long_notes_and_taps() -> String {
    let mut text = "#PLAYER 3\n#BPM 150\n#WAV01 a.wav\n#LNTYPE 1\n".to_string();
    for measure in 1..=12 {
        for channel in ["51", "53", "62", "64"] {
            text.push_str(&format!("#{measure:03}{channel}:0100000000000001\n"));
        }
        for channel in ["12", "14", "15", "18", "22", "24", "25", "28"] {
            text.push_str(&format!("#{measure:03}{channel}:{}\n", "01".repeat(16)));
        }
    }
    text
}

fn transform(text: &str, options: &PlaySessionOptions) -> TransformedPlayChart {
    let import = bmz_chart::import::import_chart_bytes_with_random_source(
        std::path::Path::new("full.bms"),
        text.as_bytes(),
        bms_random_source_for_chart(options),
        false,
    )
    .unwrap();
    transform_chart_import_with_source(import, LegacySource::NotLegacy, options).unwrap()
}

fn options(double_option: DoubleOption, seed: Option<i64>) -> PlaySessionOptions {
    PlaySessionOptions {
        double_option,
        arrange_seed: seed,
        // The per-side options are replaced while a FULL option is chosen.
        arrange: ArrangeOption::Mirror,
        arrange_2p: ArrangeOption::Mirror,
        ..Default::default()
    }
}

/// Every note as (time, lane, kind), in a stable order.
fn layout(chart: &PlayableChart) -> Vec<(i64, usize, String)> {
    let mut notes: Vec<_> = chart
        .lane_notes
        .iter()
        .flatten()
        .map(|note| (note.time.0, note.lane.index(), format!("{:?}", note.kind)))
        .collect();
    notes.sort();
    notes
}

/// (source lane, destination lane) of the one-note-per-lane chart.
fn moves(option: DoubleOption, seed: i64) -> Vec<(usize, usize)> {
    let text = one_note_per_lane();
    let plain = layout(&transform(&text, &PlaySessionOptions::default()).chart);
    let shuffled = layout(&transform(&text, &options(option, Some(seed))).chart);
    assert_eq!(plain.len(), 16);
    plain.iter().zip(&shuffled).map(|(before, after)| (before.1, after.1)).collect()
}

fn scratch(lane: usize) -> bool {
    Lane::ALL[lane].is_scratch_or_wheel()
}

#[test]
fn full_random_covers_every_lane_once_and_only_the_plus_variants_move_the_scratches() {
    for option in FULL_OPTIONS {
        let mut crossed_sides = false;
        let mut scratch_moved = false;
        for seed in 0..20 {
            let moves = moves(option, seed);
            // Per note, each time draws its own mapping, so only the lane layouts cover
            // every lane exactly once.
            if !option.is_full_per_note() {
                let mut destinations: Vec<usize> = moves.iter().map(|&(_, to)| to).collect();
                destinations.sort();
                destinations.dedup();
                assert_eq!(destinations.len(), 16, "{option:?}");
            }
            for (from, to) in moves {
                crossed_sides |= KeyMode::K14.is_second_player(Lane::ALL[from])
                    != KeyMode::K14.is_second_player(Lane::ALL[to]);
                scratch_moved |= scratch(from) && from != to;
                if !option.full_includes_scratch() {
                    assert_eq!(scratch(from), scratch(to), "{option:?}");
                    assert!(!scratch(from) || from == to, "{option:?}");
                }
            }
        }
        assert!(crossed_sides, "{option:?} mixes the two sides");
        assert_eq!(scratch_moved, option.full_includes_scratch(), "{option:?}");
    }
}

#[test]
fn per_note_full_options_never_put_a_note_on_a_held_long_note() {
    let text = long_notes_and_taps();
    for option in [DoubleOption::FullSRandom, DoubleOption::FullSRandomPlus] {
        for seed in 0..20 {
            let chart = transform(&text, &options(option, Some(seed))).chart;
            assert!(!chart.long_notes.is_empty());
            for long in &chart.long_notes {
                let lane = &chart.lane_notes[long.lane.index()];
                let time_of = |id| lane.iter().find(|note| note.id == id).unwrap().time;
                let (start, end) = (time_of(long.start_note_id), time_of(long.end_note_id));
                let inside = lane.iter().filter(|note| {
                    note.id != long.start_note_id
                        && note.id != long.end_note_id
                        && note.time >= start
                        && note.time <= end
                });
                assert_eq!(inside.count(), 0, "{option:?} seed {seed}");
            }
        }
    }
}

#[test]
fn a_full_play_is_reproduced_from_its_stored_seed() {
    let text = long_notes_and_taps();
    for option in FULL_OPTIONS {
        let played = transform(&text, &options(option, None));
        let applied = &played.applied_arrange;
        assert_eq!(applied.double_option, option);
        assert_eq!((applied.arrange, applied.arrange_2p), Default::default());
        assert_eq!(applied.pattern.is_some(), !option.is_full_per_note());
        assert!(applied.packed_beatoraja_seed(KeyMode::K14).is_some());
        assert_eq!(played.score_key.double_option, DoubleOption::Off.score_bucket());

        let stored = DoubleOption::from_persistent_str(applied.double_option.to_persistent_str());
        for pattern in [None, applied.pattern.clone()] {
            let replayed = transform(
                &text,
                &PlaySessionOptions {
                    arrange_pattern: pattern,
                    ..options(stored, applied.seed)
                },
            );
            assert_eq!(layout(&replayed.chart), layout(&played.chart), "{option:?}");
        }
    }
}

#[test]
fn a_seven_key_chart_rejects_full_options() {
    let text = "#PLAYER 1\n#BPM 120\n#WAV01 a.wav\n#00111:01\n#00112:0001\n#00116:000001\n";
    let plain = transform(text, &PlaySessionOptions::default());
    for option in FULL_OPTIONS {
        let chart = transform(
            text,
            &PlaySessionOptions { double_option: option, ..Default::default() },
        );
        assert_eq!(chart.applied_arrange.double_option, DoubleOption::Off);
        assert_eq!(layout(&chart.chart), layout(&plain.chart));
        assert_eq!(option.normalize_for_key_mode(KeyMode::K10), option);
        assert_eq!(option.normalize_for_key_mode(KeyMode::K5), DoubleOption::Off);
    }
}
