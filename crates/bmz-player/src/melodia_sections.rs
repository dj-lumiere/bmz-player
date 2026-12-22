//! The STREAM and VOLTAGE sections of a Melodia chart, which skins show while they play.
//!
//! Beats are the chart's own: the sections are found before the scroll changes are taken away.
//! A note here is one that is scored (taps and long note heads), of any lane. Long note ends and
//! ticks and mines are no notes.

use bmz_chart::model::{MelodiaSection, MelodiaSections, PlayableChart};
use bmz_chart::timing::{TICKS_PER_BEAT, TimingMap};
use bmz_core::time::{ChartTick, TimeUs};
use bmz_render::snapshot::{MelodiaSectionView, SectionProgress};

/// Rounding room, in beats.
const EPSILON: f64 = 1e-6;
/// A beat is part of a stream when it holds at least this many note times: a 16th run with at
/// most one rest.
const STREAM_NOTES_PER_BEAT: usize = 3;
/// The felt density counts the notes of a two second window, sampled every 100 ms.
const DENSITY_WINDOW_US: i64 = 2_000_000;
const DENSITY_SAMPLE_US: i64 = 100_000;
/// A VOLTAGE peak is the highest density this far to both sides.
const PEAK_REACH_US: i64 = 4_000_000;
/// A VOLTAGE peak reaches this share of the chart's highest density.
const PEAK_OF_MAX: f64 = 0.75;
/// A VOLTAGE peak is at least this many times the chart's median density.
const PEAK_OVER_MEDIAN: f64 = 1.2;
/// A VOLTAGE section keeps this share of its peak.
const SECTION_SHARE: f64 = 0.9;

/// The sections at `now`, the time the judge uses. Only a Melodia chart has any.
pub fn section_view(chart: &PlayableChart, now: TimeUs) -> MelodiaSectionView {
    let Some(sections) = &chart.metadata.melodia_sections else { return Default::default() };
    let voltage = progress(&sections.voltage, now);
    // VOLTAGE comes first: no STREAM is shown inside a VOLTAGE section.
    let stream = if voltage.is_some() { None } else { progress(&sections.stream, now) };
    MelodiaSectionView { stream, voltage }
}

/// Where `now` stands in the section of `list` it is inside of.
fn progress(list: &[MelodiaSection], now: TimeUs) -> Option<SectionProgress> {
    let next = list.partition_point(|section| section.start <= now);
    let section = list.get(next.checked_sub(1)?).filter(|section| now <= section.end)?;
    let started = section.later_measures.partition_point(|&start| start <= now);
    Some(SectionProgress {
        measure: started as u32 + 1,
        measures: section.later_measures.len() as u32 + 1,
    })
}

struct Grid {
    timing: TimingMap,
    /// The bar lines, in beats, in order.
    bars: Vec<f64>,
}

impl Grid {
    fn new(chart: &PlayableChart) -> Self {
        let timing = TimingMap::from_chart_timing_events(
            chart.metadata.initial_bpm.max(1.0),
            &chart.timing_events,
        );
        let mut bars: Vec<f64> = chart.bar_lines.iter().map(|bar| beat(bar.scroll_tick())).collect();
        bars.sort_by(f64::total_cmp);
        bars.dedup_by(|a, b| (*a - *b).abs() < EPSILON);
        Self { timing, bars }
    }

    fn beat_at(&self, time: TimeUs) -> f64 {
        beat(self.timing.time_to_tick_f64(time))
    }

    fn time_at(&self, at: f64) -> TimeUs {
        self.timing.tick_to_time(ChartTick((at * f64::from(TICKS_PER_BEAT)).round() as u64))
    }

    /// The length in beats of the measure that holds `at`. The last measure counts as long as the
    /// one before it, and a chart without bar lines has measures of four beats.
    fn measure_beats(&self, at: f64) -> f64 {
        let after = self.bars.partition_point(|&bar| bar <= at + EPSILON);
        let Some(start) = after.checked_sub(1) else { return 4.0 };
        let length = match (self.bars.get(start + 1), start.checked_sub(1)) {
            (Some(next), _) => next - self.bars[start],
            (None, Some(previous)) => self.bars[start] - self.bars[previous],
            (None, None) => 4.0,
        };
        if length > EPSILON { length } else { 4.0 }
    }

    /// The section from `start` to `end`, `beats` long, whose first beat is `first`.
    fn section(&self, start: TimeUs, end: TimeUs, first: f64, beats: f64) -> MelodiaSection {
        let measure = self.measure_beats(first);
        let measures = ((beats / measure - EPSILON).ceil() as u32).max(1);
        let later_measures =
            (1..measures).map(|k| self.time_at(first + f64::from(k) * measure)).collect();
        MelodiaSection { start, end, later_measures }
    }
}

fn beat(tick: f64) -> f64 {
    tick / f64::from(TICKS_PER_BEAT)
}

/// The notes of the chart as (beat, time), in time order. Chord notes are all there.
fn notes_of(chart: &PlayableChart) -> Vec<(f64, TimeUs)> {
    let mut notes: Vec<(f64, TimeUs)> = chart
        .lane_notes
        .iter()
        .flatten()
        .filter(|note| note.kind.is_scored_head() && !chart.is_free_zone_inner(note.id))
        .map(|note| (beat(note.scroll_tick()), note.time))
        .collect();
    notes.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.total_cmp(&b.0)));
    notes
}

pub fn melodia_sections(chart: &PlayableChart) -> MelodiaSections {
    let grid = Grid::new(chart);
    let notes = notes_of(chart);
    MelodiaSections { stream: streams(&grid, &notes), voltage: voltages(&grid, &notes) }
}

fn streams(grid: &Grid, notes: &[(f64, TimeUs)]) -> Vec<MelodiaSection> {
    // Note times once each (a chord counts once), as (beat, time) in order.
    let mut beats: Vec<(f64, TimeUs)> = notes.to_vec();
    beats.sort_by(|a, b| a.0.total_cmp(&b.0));
    beats.dedup_by(|a, b| (a.0 - b.0).abs() < EPSILON);
    let whole = |at: f64| (at + EPSILON).floor() as i64;
    // The index after the last note of the beat that starts at `from`.
    let beat_end = |from: usize| {
        let beat = whole(beats[from].0);
        let mut end = from;
        while end < beats.len() && whole(beats[end].0) == beat {
            end += 1;
        }
        end
    };
    let mut sections = Vec::new();
    let mut index = 0;
    while index < beats.len() {
        let end = beat_end(index);
        if end - index < STREAM_NOTES_PER_BEAT {
            index = end;
            continue;
        }
        // More dense beats right after it.
        let mut last = end;
        while last < beats.len() && whole(beats[last].0) == whole(beats[last - 1].0) + 1 {
            let next = beat_end(last);
            if next - last < STREAM_NOTES_PER_BEAT {
                break;
            }
            last = next;
        }
        let (first, final_note) = (beats[index], beats[last - 1]);
        // The run covers the 16th slot of its last note too.
        let length = final_note.0 - first.0 + 0.25;
        if length >= grid.measure_beats(first.0) - EPSILON {
            sections.push(grid.section(first.1, final_note.1, first.0, length));
        }
        index = last;
    }
    sections
}

fn voltages(grid: &Grid, notes: &[(f64, TimeUs)]) -> Vec<MelodiaSection> {
    let (Some(&(_, first)), Some(&(_, last))) = (notes.first(), notes.last()) else {
        return Vec::new();
    };
    if last.0 <= first.0 {
        return Vec::new();
    }
    // Notes within a second of each sample, both ends included.
    let samples = ((last.0 - first.0) / DENSITY_SAMPLE_US) as usize + 1;
    let (mut low, mut high) = (0, 0);
    let density: Vec<usize> = (0..samples)
        .map(|k| {
            let at = first.0 + k as i64 * DENSITY_SAMPLE_US;
            while high < notes.len() && notes[high].1.0 <= at + DENSITY_WINDOW_US / 2 {
                high += 1;
            }
            while low < notes.len() && notes[low].1.0 < at - DENSITY_WINDOW_US / 2 {
                low += 1;
            }
            high - low
        })
        .collect();
    let mut playing: Vec<usize> = density.iter().copied().filter(|&d| d > 0).collect();
    playing.sort_unstable();
    let (Some(&max), Some(&median)) = (playing.last(), playing.get(playing.len() / 2)) else {
        return Vec::new();
    };
    let reach = (PEAK_REACH_US / DENSITY_SAMPLE_US) as usize;
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for (index, &peak) in density.iter().enumerate() {
        let peak_f = peak as f64;
        if peak_f < PEAK_OF_MAX * max as f64 - EPSILON
            || peak_f < PEAK_OVER_MEDIAN * median as f64 - EPSILON
        {
            continue;
        }
        let (from, to) = (index.saturating_sub(reach), (index + reach).min(samples - 1));
        // The earliest of equal samples is the peak.
        let higher = (from..=to)
            .any(|other| density[other] > peak || (density[other] == peak && other < index));
        if higher {
            continue;
        }
        let holds = |at: usize| density[at] as f64 >= SECTION_SHARE * peak_f - EPSILON;
        let (mut start, mut end) = (index, index);
        while start > 0 && holds(start - 1) {
            start -= 1;
        }
        while end + 1 < samples && holds(end + 1) {
            end += 1;
        }
        spans.push((start, end));
    }
    spans.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (start, end) in spans {
        match merged.last_mut() {
            Some(previous) if start <= previous.1 + 1 => previous.1 = previous.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    merged
        .into_iter()
        .filter_map(|(start, end)| {
            let start = TimeUs(first.0 + start as i64 * DENSITY_SAMPLE_US);
            let end = TimeUs(first.0 + end as i64 * DENSITY_SAMPLE_US);
            let first_beat = grid.beat_at(start);
            let beats = grid.beat_at(end) - first_beat;
            (beats >= grid.measure_beats(first_beat) - EPSILON)
                .then(|| grid.section(start, end, first_beat, beats))
        })
        .collect()
}

#[cfg(test)]
mod tests;
