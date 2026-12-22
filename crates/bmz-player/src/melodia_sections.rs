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
/// The longest gap inside a stream, in beats: a 16th note.
const STREAM_GAP: f64 = 0.25;
/// Half the window the density counts notes in.
const DENSITY_HALF_WINDOW_US: i64 = 500_000;
/// A local peak is the highest density this far to both sides.
const PEAK_REACH_US: i64 = 1_000_000;
/// A VOLTAGE section keeps this share of its peak.
const SECTION_SHARE: f64 = 0.9;
/// A VOLTAGE peak is at least this many times the average density of the chart.
const PEAK_OVER_AVERAGE: f64 = 1.2;

/// The sections at `now`, the time the judge uses. Only a Melodia chart has any.
pub fn section_view(chart: &PlayableChart, now: TimeUs) -> MelodiaSectionView {
    let Some(sections) = &chart.metadata.melodia_sections else { return Default::default() };
    MelodiaSectionView {
        stream: progress(&sections.stream, now),
        voltage: progress(&sections.voltage, now),
    }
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
    let mut sections = Vec::new();
    let mut run_start = 0;
    for index in 0..notes.len() {
        let ends = notes
            .get(index + 1)
            .is_none_or(|next| next.0 - notes[index].0 > STREAM_GAP + EPSILON);
        if !ends {
            continue;
        }
        let (first, last) = (notes[run_start], notes[index]);
        run_start = index + 1;
        // The run covers the 16th slot of its last note too.
        let beats = last.0 - first.0 + STREAM_GAP;
        if beats >= grid.measure_beats(first.0) - EPSILON {
            sections.push(grid.section(first.1, last.1, first.0, beats));
        }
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
    // The density is sampled at every note time: the notes within half a second of it, both
    // ends included.
    let mut times: Vec<i64> = notes.iter().map(|note| note.1.0).collect();
    times.dedup();
    let (mut low, mut high) = (0, 0);
    let density: Vec<usize> = times
        .iter()
        .map(|&at| {
            while high < notes.len() && notes[high].1.0 <= at + DENSITY_HALF_WINDOW_US {
                high += 1;
            }
            while notes[low].1.0 < at - DENSITY_HALF_WINDOW_US {
                low += 1;
            }
            high - low
        })
        .collect();
    // Two samples further apart than the window have a time without any note between them.
    let joined = |before: usize| times[before + 1] - times[before] <= 2 * DENSITY_HALF_WINDOW_US;

    // (first sample, last sample, peak density)
    let mut found: Vec<(usize, usize, usize)> = Vec::new();
    let (mut from, mut to) = (0, 0);
    for (index, &peak) in density.iter().enumerate() {
        while times[from] < times[index] - PEAK_REACH_US {
            from += 1;
        }
        while to < times.len() && times[to] <= times[index] + PEAK_REACH_US {
            to += 1;
        }
        if density[from..to].iter().any(|&other| other > peak) {
            continue;
        }
        // A sample of the same plateau would give the same section again.
        if found.last().is_some_and(|&(_, end, last_peak)| index <= end && peak == last_peak) {
            continue;
        }
        let holds = |at: usize| density[at] as f64 >= SECTION_SHARE * peak as f64 - EPSILON;
        let (mut start, mut end) = (index, index);
        while start > 0 && joined(start - 1) && holds(start - 1) {
            start -= 1;
        }
        while end + 1 < times.len() && joined(end) && holds(end + 1) {
            end += 1;
        }
        found.push((start, end, peak));
    }
    found.sort_unstable();
    let mut merged: Vec<(usize, usize, usize)> = Vec::new();
    for (start, end, peak) in found {
        match merged.last_mut() {
            Some(previous)
                if start <= previous.1 || (start == previous.1 + 1 && joined(previous.1)) =>
            {
                previous.1 = previous.1.max(end);
                previous.2 = previous.2.max(peak);
            }
            _ => merged.push((start, end, peak)),
        }
    }

    // Notes per second over the whole chart. The window is one second, so a density is one too.
    let average = notes.len() as f64 * 1_000_000.0 / (last.0 - first.0) as f64;
    merged
        .into_iter()
        .filter(|&(_, _, peak)| peak as f64 >= PEAK_OVER_AVERAGE * average - EPSILON)
        .filter_map(|(start, end, _)| {
            let (start, end) = (TimeUs(times[start]), TimeUs(times[end]));
            let first_beat = grid.beat_at(start);
            let beats = grid.beat_at(end) - first_beat;
            (beats >= grid.measure_beats(first_beat) - EPSILON)
                .then(|| grid.section(start, end, first_beat, beats))
        })
        .collect()
}

#[cfg(test)]
mod tests;
