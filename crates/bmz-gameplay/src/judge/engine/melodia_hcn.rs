//! Melodia HCN: a start and an end judged like a CN, plus ticks on the 1/4 beat grid and a
//! time based body gauge. The ticks and the body come out as `HoldGaugeEvent`s.

use bmz_chart::timing::{TICKS_PER_BEAT, TimingMap};
use bmz_core::time::ChartTick;

use super::*;
use crate::judge::model::{HoldGaugeEvent, MelodiaHold};

/// A release this close to the end counts as held to the end (100 ms of wall time).
const GRACE_US: i64 = 100_000;
/// Ticks fall on every 1/4 beat of the absolute chart grid.
const TICK_GRID: u64 = TICKS_PER_BEAT as u64 / 4;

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
    start_time: TimeUs,
    end_time: TimeUs,
    /// The tick times, in order.
    ticks: Vec<TimeUs>,
    next_tick: usize,
    /// Ticks that came due before the start was judged.
    pending: Vec<TimeUs>,
    head: Head,
    running: bool,
    body_last: TimeUs,
    /// The key was let go in the last 100 ms, so it counts as held to the end.
    released_in_grace: bool,
    done: bool,
}

#[derive(Debug, Clone)]
pub(super) struct MelodiaHcn {
    ready: bool,
    held: [bool; LANE_COUNT],
    pairs: Vec<Pair>,
}

impl Default for MelodiaHcn {
    fn default() -> Self {
        Self { ready: false, held: [false; LANE_COUNT], pairs: Vec::new() }
    }
}

impl MelodiaHcn {
    pub(super) fn reset(&mut self) {
        self.ready = false;
        self.pairs.clear();
    }

    /// Whether every HCN has finished its ticks and body.
    pub(super) fn is_idle(&self) -> bool {
        !self.ready || self.pairs.iter().all(|pair| pair.done)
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
            let mode = pair.mode.unwrap_or(chart.metadata.long_note_mode);
            if mode != LongNoteMode::Hcn
                || chart.is_dummy_long(pair)
                || chart.is_free_zone_inner(pair.start_note_id)
            {
                continue;
            }
            let start_at = timing.tick_to_time(pair.start_tick);
            let mut ticks = Vec::new();
            let mut k = pair.start_tick.0 / TICK_GRID + 1;
            while k * TICK_GRID <= pair.end_tick.0 {
                let at = timing.tick_to_time(ChartTick(k * TICK_GRID));
                ticks.push(TimeUs(pair.start_time.0 + (at.0 - start_at.0)));
                k += 1;
            }
            self.pairs.push(Pair {
                lane: pair.lane,
                start_note: pair.start_note_id,
                start_time: pair.start_time,
                end_time: pair.end_time,
                ticks,
                next_tick: 0,
                pending: Vec::new(),
                head: Head::Waiting,
                running: false,
                body_last: pair.start_time,
                released_in_grace: false,
                done: false,
            });
        }
    }
}

fn hold_event(
    lane: Lane,
    time: TimeUs,
    increase: bool,
    melodia: MelodiaHold,
) -> HoldGaugeEvent {
    HoldGaugeEvent { lane, time, increase, melodia: Some(melodia) }
}

impl JudgeEngine {
    pub(super) fn is_melodia(&self) -> bool {
        self.rule_mode() == RuleMode::Melodia
    }

    /// The last 100 ms of an HCN in chart time: the playback rate widens it like the other windows.
    fn melodia_grace_us(&self) -> i64 {
        self.core.window_set.long_note_end.fast_bands.map_or(GRACE_US, |bands| bands[0])
    }

    /// Whether a press on `lane` at `time` only grabs a running HCN again.
    pub(super) fn melodia_hcn_blocks_press(&mut self, chart: &PlayableChart, lane: Lane, time: TimeUs) -> bool {
        self.melodia_hcn.init(chart);
        self.melodia_hcn.pairs.iter().any(|pair| {
            !pair.done && pair.lane == lane && pair.running && time < pair.end_time
        })
    }

    /// Ticks due before `now` and the body up to `now`, with the key states before `now`.
    pub(super) fn melodia_hcn_advance(
        &mut self,
        chart: &PlayableChart,
        now: TimeUs,
        outcome: &mut JudgeOutcome,
    ) {
        let bad = self.core.window_set.note.bad_slow_us;
        let grace = self.melodia_grace_us();
        let state = &mut self.melodia_hcn;
        state.init(chart);
        let held = state.held;
        for pair in &mut state.pairs {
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
                let is_held = held[pair.lane.index()] || in_grace;
                outcome.hold_ticks.push(hold_event(
                    pair.lane,
                    time,
                    is_held,
                    MelodiaHold::Tick { held: is_held },
                ));
            }
            if pair.running {
                let to = now.min(pair.end_time);
                if to > pair.body_last {
                    let is_held = held[pair.lane.index()] || pair.released_in_grace;
                    outcome.hold_ticks.push(hold_event(
                        pair.lane,
                        to,
                        is_held,
                        MelodiaHold::Body { duration_us: to.0 - pair.body_last.0 },
                    ));
                    pair.body_last = to;
                }
            }
            let last = pair.end_time.0.max(pair.start_time.0 + bad);
            if pair.head != Head::Waiting && now.0 > last && pair.next_tick >= pair.ticks.len() {
                pair.running = false;
                pair.done = true;
            }
        }
    }

    /// The key state after an input. A release before the last 100 ms fails HAZARD.
    pub(super) fn melodia_hcn_input(&mut self, input: InputEvent, outcome: &mut JudgeOutcome) {
        let grace = self.melodia_grace_us();
        let lane = input.lane;
        let pressed = input.kind == InputKind::Press;
        let was_held = self.melodia_hcn.held[lane.index()];
        self.melodia_hcn.held[lane.index()] = pressed;
        if pressed || !was_held {
            return;
        }
        for pair in &mut self.melodia_hcn.pairs {
            if pair.done || !pair.running || pair.lane != lane || input.time >= pair.end_time {
                continue;
            }
            if input.time.0 >= pair.end_time.0 - grace {
                pair.released_in_grace = true;
            } else {
                outcome.hold_ticks.push(hold_event(
                    lane,
                    input.time,
                    false,
                    MelodiaHold::EarlyRelease,
                ));
            }
        }
    }

    /// Reads the head judgements of this outcome: the body starts, and the ticks that waited
    /// for the head are judged (COOL for a hit head, BAD for a missed one).
    pub(super) fn melodia_hcn_observe(&mut self, outcome: &mut JudgeOutcome) {
        if self.melodia_hcn.is_idle() {
            return;
        }
        let bad = self.core.window_set.note.bad_slow_us;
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
                pair.running = true;
                pair.body_last = if missed {
                    TimeUs(pair.start_time.0 + bad)
                } else {
                    event.time.max(pair.start_time)
                };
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
