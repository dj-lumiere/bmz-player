//! Melodia long notes. There is one kind. The head is judged like a normal note by the standard
//! engine. The ticks, on a beat grid (by default 1/4 beat, at least 100 ms apart), are judged here
//! from the key state: held is a COOL, not held is a MISS worth 0. They come out as
//! `HoldGaugeEvent`s. The end has no judgement at all.

use bmz_chart::timing::{TICKS_PER_BEAT, TimingMap};
use bmz_core::time::ChartTick;

use super::*;
use crate::judge::model::{HoldGaugeEvent, MelodiaHold};
use crate::rule::melodia_rule;

/// The tick times of a long note from `start_tick` to `end_tick`, for the engine and for the
/// note counts. `start_time` is the head's time.
pub fn melodia_tick_times(
    timing: &TimingMap,
    start_tick: ChartTick,
    end_tick: ChartTick,
    start_time: TimeUs,
) -> Vec<TimeUs> {
    let start_at = timing.tick_to_time(start_tick);
    let mut ticks = Vec::new();
    let mut last = start_time.0;
    let rule = melodia_rule();
    // Ticks fall on the beat grid of the whole chart.
    let grid = (u64::from(TICKS_PER_BEAT) / u64::from(rule.ticks_per_beat)).max(1);
    let spacing_us = i64::from(rule.min_tick_spacing_ms) * 1_000;
    let mut k = start_tick.0 / grid + 1;
    while k * grid <= end_tick.0 {
        let at = timing.tick_to_time(ChartTick(k * grid));
        let time = start_time.0 + (at.0 - start_at.0);
        if time - last >= spacing_us {
            ticks.push(TimeUs(time));
            last = time;
        }
        k += 1;
    }
    ticks
}

/// The long notes of a chart as (ends, ticks). The ends are not notes and the ticks are counted
/// on their own.
pub fn melodia_long_parts(chart: &PlayableChart) -> (u32, u32) {
    let timing = TimingMap::from_chart_timing_events(
        chart.metadata.initial_bpm.max(1.0),
        &chart.timing_events,
    );
    let mut ends = 0;
    let mut ticks = 0;
    for pair in &chart.long_notes {
        if chart.is_dummy_long(pair) || chart.is_free_zone_inner(pair.start_note_id) {
            continue;
        }
        ends += 1;
        ticks += chart_tick_times(chart, &timing, pair).len() as u32;
    }
    (ends, ticks)
}

/// The lane and time of every long note tick of the chart, the ones `melodia_long_parts` counts.
pub fn melodia_long_tick_times(chart: &PlayableChart) -> Vec<(bmz_core::lane::Lane, TimeUs)> {
    let timing = TimingMap::from_chart_timing_events(
        chart.metadata.initial_bpm.max(1.0),
        &chart.timing_events,
    );
    let mut out = Vec::new();
    for pair in &chart.long_notes {
        if chart.is_dummy_long(pair) || chart.is_free_zone_inner(pair.start_note_id) {
            continue;
        }
        out.extend(
            chart_tick_times(chart, &timing, pair).into_iter().map(|time| (pair.lane, time)),
        );
    }
    out
}

/// The tick times of a long note: the ones fixed on the chart, else from its timing.
fn chart_tick_times(
    chart: &PlayableChart,
    timing: &TimingMap,
    pair: &bmz_chart::model::LongNotePair,
) -> Vec<TimeUs> {
    if let Some(ticks) =
        chart.metadata.melodia_long_ticks.as_ref().and_then(|map| map.get(&pair.start_note_id))
    {
        return ticks.clone();
    }
    melodia_tick_times(timing, pair.start_tick, pair.end_tick, pair.start_time)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Head {
    Waiting,
    Hit,
    Missed,
}

#[derive(Debug, Clone)]
struct Pair {
    lane: Lane,
    start_note: NoteId,
    end_note: NoteId,
    start_time: TimeUs,
    end_time: TimeUs,
    /// The tick times, in order.
    ticks: Vec<TimeUs>,
    next_tick: usize,
    /// Ticks that came due before the head was judged.
    pending: Vec<TimeUs>,
    head: Head,
    /// The key was let go in the grace before the end, so it counts as held to the end.
    released_in_grace: bool,
    done: bool,
}

impl Pair {
    fn running(&self) -> bool {
        self.head != Head::Waiting && !self.done
    }
}

#[derive(Debug, Clone)]
pub(super) struct MelodiaHcn {
    ready: bool,
    /// Per lane: no direction, up and down. A turntable counts as held while any is down.
    held: [[bool; 3]; LANE_COUNT],
    pairs: Vec<Pair>,
    /// AUTO LN END: a hit head holds the whole note.
    auto_end: bool,
}

impl Default for MelodiaHcn {
    fn default() -> Self {
        Self { ready: false, held: [[false; 3]; LANE_COUNT], pairs: Vec::new(), auto_end: false }
    }
}

fn direction_slot(direction: Option<bmz_core::input::ScratchDirection>) -> usize {
    use bmz_core::input::ScratchDirection::{Down, Up};
    match direction {
        None => 0,
        Some(Up) => 1,
        Some(Down) => 2,
    }
}

impl MelodiaHcn {
    pub(super) fn reset(&mut self) {
        self.ready = false;
        self.pairs.clear();
    }

    /// Whether every long note has judged its ticks and its end.
    pub(super) fn is_idle(&self) -> bool {
        !self.ready || self.pairs.iter().all(|pair| pair.done)
    }

    fn lane_held(&self, lane: Lane) -> bool {
        self.held[lane.index()].contains(&true)
    }

    fn init(&mut self, chart: &PlayableChart) {
        if self.ready {
            return;
        }
        self.ready = true;
        let timing = TimingMap::from_chart_timing_events(
            chart.metadata.initial_bpm.max(1.0),
            &chart.timing_events,
        );
        for pair in &chart.long_notes {
            if chart.is_dummy_long(pair) || chart.is_free_zone_inner(pair.start_note_id) {
                continue;
            }
            self.pairs.push(Pair {
                lane: pair.lane,
                start_note: pair.start_note_id,
                end_note: pair.end_note_id,
                start_time: pair.start_time,
                end_time: pair.end_time,
                ticks: chart_tick_times(chart, &timing, pair),
                next_tick: 0,
                pending: Vec::new(),
                head: Head::Waiting,
                released_in_grace: false,
                done: false,
            });
        }
    }
}

fn hold_event(lane: Lane, time: TimeUs, held: bool, melodia: MelodiaHold) -> HoldGaugeEvent {
    HoldGaugeEvent { lane, time, increase: held, melodia: Some(melodia) }
}

impl JudgeEngine {
    pub(super) fn is_melodia(&self) -> bool {
        self.rule_mode() == RuleMode::Melodia
    }

    /// AUTO LN END (a Melodia assist): once the head is hit every tick counts as held.
    pub fn set_melodia_auto_ln_end(&mut self, enabled: bool) {
        self.melodia_hcn.auto_end = enabled;
    }

    /// The grace before the end of a long note in chart time: the playback rate widens it like the
    /// other windows.
    fn melodia_grace_us(&self) -> i64 {
        self.core.window_set.long_note_end.fast_bands.map_or_else(
            || i64::from(melodia_rule().long_note_end_grace_ms) * 1_000,
            |bands| bands[0],
        )
    }

    /// Whether a press on `lane` at `time` only grabs a running long note again.
    pub(super) fn melodia_hcn_blocks_press(
        &mut self,
        chart: &PlayableChart,
        lane: Lane,
        time: TimeUs,
    ) -> bool {
        self.melodia_hcn.init(chart);
        self.melodia_hcn
            .pairs
            .iter()
            .any(|pair| pair.lane == lane && pair.running() && time < pair.end_time)
    }

    /// Ticks and ends due before `now`, with the key states before `now`.
    pub(super) fn melodia_hcn_advance(
        &mut self,
        chart: &PlayableChart,
        now: TimeUs,
        outcome: &mut JudgeOutcome,
    ) {
        let grace = self.melodia_grace_us();
        self.melodia_hcn.init(chart);
        let mut ended = Vec::new();
        let auto_end = self.melodia_hcn.auto_end;
        for index in 0..self.melodia_hcn.pairs.len() {
            let held_now = self.melodia_hcn.lane_held(self.melodia_hcn.pairs[index].lane);
            let pair = &mut self.melodia_hcn.pairs[index];
            if pair.done {
                continue;
            }
            while let Some(&time) = pair.ticks.get(pair.next_tick)
                && time < now
            {
                pair.next_tick += 1;
                if pair.head == Head::Waiting {
                    pair.pending.push(time);
                    continue;
                }
                let in_grace = pair.released_in_grace && time.0 >= pair.end_time.0 - grace;
                let held = held_now || in_grace || (auto_end && pair.head == Head::Hit);
                outcome.hold_ticks.push(hold_event(
                    pair.lane,
                    time,
                    held,
                    MelodiaHold::Tick { held },
                ));
            }
            // The end gives no judgement. Once the head is judged the pair is done at its end, so
            // that the chart is exhausted and the lane is free. Waiting for the head's BAD window
            // here kept a long note shorter than that window running past its end, and the press of
            // the next long note on the lane went to it (its head was then never judged).
            if pair.head != Head::Waiting && now.0 > pair.end_time.0 && pair.next_tick >= pair.ticks.len() {
                pair.done = true;
                ended.push((pair.lane, pair.end_note));
            }
        }
        for (lane, end_note) in ended {
            self.core.judged_notes.insert(end_note, Judge::PGreat);
            let state = &mut self.core.lanes[lane.index()];
            if state.active_long.is_some_and(|active| active.end.end_note_id == end_note) {
                state.active_long = None;
            }
        }
    }

    /// The key state after an input. A release in the grace still counts as held to the end.
    pub(super) fn melodia_hcn_input(&mut self, input: InputEvent, _outcome: &mut JudgeOutcome) {
        let grace = self.melodia_grace_us();
        let lane = input.lane;
        let slot = direction_slot(input.scratch_direction);
        let was_held = self.melodia_hcn.lane_held(lane);
        self.melodia_hcn.held[lane.index()][slot] = input.kind == InputKind::Press;
        if !was_held || self.melodia_hcn.lane_held(lane) {
            return;
        }
        for pair in &mut self.melodia_hcn.pairs {
            // A release at the end time or after it, before the end is judged, is held to the end too.
            if pair.done || !pair.running() || pair.lane != lane {
                continue;
            }
            if input.time.0 >= pair.end_time.0 - grace {
                pair.released_in_grace = true;
            }
        }
    }

    /// Reads the head judgements of this outcome: the ticks that waited for the head are judged
    /// (COOL for a hit head, MISS for a missed one).
    pub(super) fn melodia_hcn_observe(&mut self, outcome: &mut JudgeOutcome) {
        if self.melodia_hcn.is_idle() {
            return;
        }
        let mut flushed = Vec::new();
        for event in &outcome.events {
            let Some(note_id) = event.note_id else {
                continue;
            };
            for pair in &mut self.melodia_hcn.pairs {
                if pair.start_note != note_id || pair.head != Head::Waiting {
                    continue;
                }
                let missed = matches!(event.judge, Judge::Poor);
                pair.head = if missed { Head::Missed } else { Head::Hit };
                for time in pair.pending.drain(..) {
                    flushed.push(hold_event(
                        pair.lane,
                        time,
                        !missed,
                        MelodiaHold::Tick { held: !missed },
                    ));
                }
            }
        }
        outcome.hold_ticks.append(&mut flushed);
    }
}
