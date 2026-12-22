use super::*;
use crate::config::profile_config::AssistOptionConfig;
use bmz_chart::import::{BmsRandomSource, import_chart_bytes_with_random_source};

/// A 120 BPM chart (2 s a measure) from measure lines of (measure, channel, objects).
fn chart(body: &str, lines: &[(u32, &str, String)]) -> PlayableChart {
    let mut text = format!("#BPM 120\n#WAV01 a.wav\n#LNTYPE 1\n{body}");
    for (measure, channel, objects) in lines {
        text.push_str(&format!("#{measure:03}{channel}:{objects}\n"));
    }
    import_chart_bytes_with_random_source(
        std::path::Path::new("sections.bms"),
        text.as_bytes(),
        BmsRandomSource::Seed(Some(0)),
        false,
    )
    .unwrap()
    .chart
}

/// The sections as a Melodia play gets them: found before the scroll changes are taken away.
fn prepared(mut chart: PlayableChart) -> MelodiaSections {
    crate::assist::apply_chart_assists_for_rule(&mut chart, AssistOptionConfig::default(), 1, true);
    (*chart.metadata.melodia_sections.unwrap()).clone()
}

/// `count` objects spread evenly over a measure.
fn every(count: usize) -> String {
    "01".repeat(count)
}

/// Where a section stands at `time`: (measure played, measures in all).
fn measures_at(section: &MelodiaSection, time: TimeUs) -> (u32, u32) {
    let at = progress(std::slice::from_ref(section), time).unwrap();
    (at.measure, at.measures)
}

const SECOND: i64 = 1_000_000;

#[test]
fn sixteenths_over_two_measures_are_one_stream_of_two_measures() {
    let sections = prepared(chart("", &[(1, "11", every(16)), (2, "12", every(16))]));
    let [stream] = sections.stream.as_slice() else { panic!("{sections:?}") };
    assert_eq!((stream.start, stream.end), (TimeUs(2 * SECOND), TimeUs(6 * SECOND - 125_000)));
    assert_eq!(measures_at(stream, stream.start), (1, 2));
    assert_eq!(measures_at(stream, TimeUs(4 * SECOND - 1)), (1, 2));
    assert_eq!(measures_at(stream, TimeUs(4 * SECOND)), (2, 2));
    assert_eq!(measures_at(stream, stream.end), (2, 2));
    // Outside the section there is nothing.
    let list = std::slice::from_ref(stream);
    assert_eq!(progress(list, TimeUs(stream.start.0 - 1)), None);
    assert_eq!(progress(list, TimeUs(stream.end.0 + 1)), None);
}

#[test]
fn one_rest_in_a_beat_joins_two_split_and_a_run_under_a_measure_is_none() {
    // Measure 2 misses one 16th: the beat still holds three notes, so the stream goes on.
    let one_rest = format!("{}00{}", every(8), every(7));
    let sections = prepared(chart("", &[(1, "11", every(16)), (2, "11", one_rest)]));
    let [stream] = sections.stream.as_slice() else { panic!("{sections:?}") };
    assert_eq!(stream.end, TimeUs(6 * SECOND - 125_000));
    assert_eq!(measures_at(stream, stream.end), (2, 2));

    // Two 16ths missing in one beat end the run. What follows is too short.
    let two_rests = format!("{}0000{}", every(8), every(6));
    let sections = prepared(chart("", &[(1, "11", every(16)), (2, "11", two_rests)]));
    let [stream] = sections.stream.as_slice() else { panic!("{sections:?}") };
    assert_eq!(stream.end, TimeUs(5 * SECOND - 125_000));
    assert_eq!(measures_at(stream, stream.end), (2, 2));

    let short = format!("{}{}", every(15), "00");
    assert!(prepared(chart("", &[(1, "11", short)])).stream.is_empty());
}

#[test]
fn chords_count_once_in_a_stream_and_long_note_ends_are_no_notes() {
    let chords = prepared(chart("", &[(1, "11", every(16)), (1, "13", every(16))]));
    let [stream] = chords.stream.as_slice() else { panic!("{chords:?}") };
    assert_eq!(stream.later_measures.len(), 0);

    // 8th taps, with long note ends on the 16ths between them: no stream.
    let taps = "0100".repeat(8);
    let longs = "01010000".repeat(4);
    let sections = prepared(chart("", &[(1, "11", taps), (1, "52", longs)]));
    assert!(sections.stream.is_empty(), "{sections:?}");
}

#[test]
fn a_bpm_change_inside_a_stream_does_not_split_it() {
    // BPM 240 from the middle of measure 1.
    let sections =
        prepared(chart("", &[(1, "11", every(16)), (1, "03", "00F0".into()), (2, "11", every(16))]));
    let [stream] = sections.stream.as_slice() else { panic!("{sections:?}") };
    // Measure 1 takes 1 s + 0.5 s and measure 2 takes 1 s.
    assert_eq!(stream.later_measures, [TimeUs(3_500_000)]);
    assert_eq!(stream.end, TimeUs(4_500_000 - 62_500));
}

/// Quarter notes in every measure of `1..=last` but the dense ones, which hold 16ths.
fn sparse_with_blocks(last: u32, dense: &[u32]) -> Vec<(u32, &'static str, String)> {
    (1..=last)
        .map(|measure| {
            (measure, "11", if dense.contains(&measure) { every(16) } else { every(1) })
        })
        .collect()
}

#[test]
fn a_dense_block_is_one_voltage_section_and_two_far_blocks_are_two() {
    let one = prepared(chart("", &sparse_with_blocks(12, &[5, 6])));
    let [section] = one.voltage.as_slice() else { panic!("{one:?}") };
    // The block plays from 10 s to 14 s.
    assert!(section.start.0 > 10 * SECOND && section.start.0 < 11 * SECOND, "{section:?}");
    assert!(section.end.0 > 13 * SECOND && section.end.0 < 14 * SECOND, "{section:?}");
    assert_eq!(measures_at(section, section.start), (1, 2));
    assert_eq!(measures_at(section, section.end), (2, 2));

    let two = prepared(chart("", &sparse_with_blocks(24, &[5, 6, 17, 18])));
    assert_eq!(two.voltage.len(), 2, "{two:?}");
}

#[test]
fn an_evenly_dense_chart_and_a_block_under_a_measure_have_no_voltage() {
    let even: Vec<_> = (1..=8).map(|measure| (measure, "11", every(16))).collect();
    assert!(prepared(chart("", &even)).voltage.is_empty());

    // A quarter of a measure of 32nds in a sparse chart: its peak is high and its section short.
    let mut lines = sparse_with_blocks(12, &[]);
    lines.push((5, "12", format!("{}{}", every(8), "00".repeat(24))));
    let sections = prepared(chart("", &lines));
    assert!(sections.voltage.is_empty(), "{sections:?}");
}
