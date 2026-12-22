//! Melodia long notes. There is one kind. The head is judged like a normal note by the standard
//! engine. The ticks, on the 1/4 beat grid at least 100 ms apart, and the end are judged here
//! from the key state: held is a COOL worth 100, not held is a MISS worth 0. They come out as
//! `HoldGaugeEvent`s.

use bmz_chart::timing::{TICKS_PER_BEAT, TimingMap};
use bmz_core::time::ChartTick;

use super::*;
use crate::judge::model::{HoldGaugeEvent, MelodiaHold};

/// A release this close to the end counts as held to the end (100 ms of wall time).
const GRACE_US: i64 = 100_000;
/// Ticks fall on every 1/4 beat of the absolute chart grid.
const TICK_GRID: u64 = TICKS_PER_BEAT as u64 / 4;
/// A tick closer than this to the head or to the tick before it is dropped.
pub const MIN_TICK_SPACING_US: i64 = 100_000;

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
    let mut k = start_tick.0 / TICK_GRID + 1;
    while k * TICK_GRID <= end_tick.0 {
        let at = timing.tick_to_time(ChartTick(k * TICK_GRID));
        let time = start_time.0 + (at.0 - start_at.0);
        if time - last >= MIN_TICK_SPACING_US {
            ticks.push(TimeUs(time));
            last = time;
        }
        k += 1;
    }
    ticks
}

/// The long notes of a chart as (ends, ticks), for the note counts and the most a play can score.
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
        ticks +=
            melodia_tick_times(&timing, pair.start_tick, pair.end_tick, pair.start_time).len() as u32;
    }
    (ends, ticks)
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
    /// The key was let go in the last 100 ms, so it counts as held to the end.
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
}

impl Default for MelodiaHcn {
    fn default() -> Self {
        Self { ready: false, held: [[false; 3]; LANE_COUNT], pairs: Vec::new() }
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
                ticks: melodia_tick_times(&timing, pair.start_tick, pair.end_tick, pair.start_time),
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

    /// The last 100 ms of a long note in chart time: the playback rate widens it like the other windows.
    fn melodia_grace_us(&self) -> i64 {
        self.core.window_set.long_note_end.fast_bands.map_or(GRACE_US, |bands| bands[0])
    }

    /// Whether a press on `lane` at `time` only grabs a running long note again.
    pub(super) fn melodia_hcn_blocks_press(&mut self, chart: &PlayableChart, lane: Lane, time: TimeUs) -> bool {
        self.melodia_hcn.init(chart);
        self.melodia_hcn.pairs.iter().any(|pair| {
            pair.lane == lane && pair.running() && time < pair.end_time
        })
    }

    /// Ticks and ends due before `now`, with the key states before `now`.
    pub(super) fn melodia_hcn_advance(
        &mut self,
        chart: &PlayableChart,
        now: TimeUs,
        outcome: &mut JudgeOutcome,
    ) {
        let bad = self.core.window_set.note.bad_slow_us;
        let grace = self.melodia_grace_us();
        self.melodia_hcn.init(chart);
        let mut ended = Vec::new();
        for index in 0..self.melodia_hcn.pairs.len() {
            let held_now = self.melodia_hcn.lane_held(self.melodia_hcn.pairs[index].lane);
            let pair = &mut self.melodia_hcn.pairs[index];
            if pair.done {
                continue;
            }
            let scratch = self.core.scratch_lane_mask[pair.lane.index()];
            while let Some(&time) = pair.ticks.get(pair.next_tick)
                && time < now
            {
                pair.next_tick += 1;
                if pair.head == Head::Waiting {
                    pair.pending.push(time);
                    continue;
                }
                let in_grace = pair.released_in_grace && time.0 >= pair.end_time.0 - grace;
                let held = held_now || in_grace;
                outcome.hold_ticks.push(hold_event(
                    pair.lane,
                    time,
                    held,
                    MelodiaHold::Tick { held },
                ));
            }
            // A very short long note ends only after its head can no longer be hit.
            let last = pair.end_time.0.max(pair.start_time.0 + bad);
            if pair.head != Head::Waiting && now.0 > last && pair.next_tick >= pair.ticks.len() {
                // A turntable end is always held. A missed head does not miss the end.
                let held = scratch || held_now || pair.released_in_grace;
                outcome.hold_ticks.push(hold_event(
                    pair.lane,
                    pair.end_time,
                    held,
                    MelodiaHold::End { held },
                ));
                pair.done = true;
                ended.push((pair.lane, pair.end_note, held));
            }
        }
        for (lane, end_note, held) in ended {
            self.core
                .judged_notes
                .insert(end_note, if held { Judge::PGreat } else { Judge::Poor });
            let state = &mut self.core.lanes[lane.index()];
            if state.active_long.is_some_and(|active| active.end.end_note_id == end_note) {
                state.active_long = None;
            }
        }
    }

    /// The key state after an input. A release in the last 100 ms still counts as held to the end.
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
