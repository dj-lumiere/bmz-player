//! The assists of the Melodia rule that change the chart. An option that acts on no note of the
//! chart marks nothing, so the play scores normally. Any mark makes it an ASSIST CLEAR play that
//! stays out of the bests.
//!
//! Note quantize, LN to normal and mine removal run before the arrangement, on the chart's own
//! beats. AUTO SCRATCH, lane auto, chord thinning and AUTO LN END run after it, on the lanes the
//! player sees.

use std::collections::{BTreeSet, HashMap};

use bmz_chart::model::{NoteKind, PlayableChart, SoundEvent};
use bmz_chart::rhythm::{self, ColorQuantize};
use bmz_chart::timing::{TICKS_PER_BEAT, TimingMap, fractional_tick};
use bmz_core::lane::{KeyMode, Lane};
use bmz_core::time::{ChartTick, TimeUs};
use bmz_gameplay::session::{AssistLevel, AssistRuntime};

use super::*;
use crate::config::profile_config::NoteQuantize;

/// Bits of `AssistRuntime::effective_mask` after the ones beatoraja's buttons use.
pub const NOTE_QUANTIZE_MASK: u32 = 1 << 8;
pub const CHORD_THINNING_MASK: u32 = 1 << 9;
pub const AUTO_SCRATCH_MASK: u32 = 1 << 10;
pub const AUTO_LN_END_MASK: u32 = 1 << 11;
pub const LANE_AUTO_MASK: u32 = 1 << 12;

/// What a replay keeps of the Melodia assists, so that playing it again builds the same chart.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MelodiaAssistRecord {
    #[serde(default)]
    pub note_quantize: NoteQuantize,
    #[serde(default)]
    pub ln_to_normal: bool,
    #[serde(default)]
    pub mine_remove: bool,
    #[serde(default)]
    pub chord_thinning: bool,
    #[serde(default)]
    pub auto_scratch: bool,
    #[serde(default)]
    pub auto_ln_end: bool,
    #[serde(default)]
    pub lane_auto: u16,
    #[serde(default)]
    pub wide_judge: bool,
}

impl MelodiaAssistRecord {
    /// The assists that acted on a play, `None` when none did.
    pub fn of(runtime: AssistRuntime) -> Option<Self> {
        let acted = |mask: u32| runtime.effective_mask & mask != 0;
        let record = Self {
            note_quantize: match runtime.note_quantize {
                1 if acted(NOTE_QUANTIZE_MASK) => NoteQuantize::Light,
                2 if acted(NOTE_QUANTIZE_MASK) => NoteQuantize::Heavy,
                _ => NoteQuantize::Off,
            },
            ln_to_normal: acted(LEGACY_NOTE_MASK)
                && runtime.long_note_mode == AssistLongNoteMode::Remove as i64,
            mine_remove: acted(NO_MINE_MASK) && runtime.mine_mode == AssistMineMode::Remove as i64,
            chord_thinning: acted(CHORD_THINNING_MASK),
            auto_scratch: acted(AUTO_SCRATCH_MASK),
            auto_ln_end: acted(AUTO_LN_END_MASK),
            lane_auto: if acted(LANE_AUTO_MASK) { runtime.lane_auto } else { 0 },
            wide_judge: acted(EXPAND_JUDGE_MASK),
        };
        (record != Self::default()).then_some(record)
    }

    /// Turns the recorded assists on for playing the replay.
    pub fn apply(self, config: &mut AssistOptionConfig) {
        config.note_quantize = self.note_quantize;
        if self.ln_to_normal {
            config.long_note_mode = AssistLongNoteMode::Remove;
        }
        if self.mine_remove {
            config.mine_mode = AssistMineMode::Remove;
        }
        config.chord_thinning = self.chord_thinning;
        config.auto_scratch = self.auto_scratch;
        config.auto_ln_end = self.auto_ln_end;
        config.lane_auto = self.lane_auto;
        config.expand_judge = self.wide_judge;
    }
}

/// The assists that are on, for skins: bit i is option 40260 + i (note quantize, LIGHT, HEAVY,
/// LN to normal, mine removal, chord thinning, AUTO SCRATCH, AUTO LN END, lane auto, wider judge).
pub fn melodia_option_bits(config: AssistOptionConfig) -> u16 {
    [
        config.note_quantize != NoteQuantize::Off,
        config.note_quantize == NoteQuantize::Light,
        config.note_quantize == NoteQuantize::Heavy,
        config.long_note_mode == AssistLongNoteMode::Remove,
        config.mine_mode == AssistMineMode::Remove,
        config.chord_thinning,
        config.auto_scratch,
        config.auto_ln_end,
        config.lane_auto != 0,
        config.expand_judge,
    ]
    .into_iter()
    .enumerate()
    .fold(0, |bits, (index, on)| bits | (u16::from(on) << index))
}

/// LN to normal, mine removal, note quantize and the wider judge.
pub(super) fn apply_note_assists(
    chart: &mut PlayableChart,
    config: AssistOptionConfig,
    runtime: &mut AssistRuntime,
    rng: &mut JavaRandom,
) {
    // Every long note, whatever rate the other rules use.
    if config.long_note_mode == AssistLongNoteMode::Remove && remove_long_notes(chart, 1.0, rng) {
        mark_effect(runtime, LEGACY_NOTE_MASK, AssistLevel::Assist);
    }
    if config.mine_mode == AssistMineMode::Remove && remove_mines(chart) {
        mark_effect(runtime, NO_MINE_MASK, AssistLevel::Assist);
    }
    if quantize_notes(chart, config.note_quantize.grids()) {
        mark_effect(runtime, NOTE_QUANTIZE_MASK, AssistLevel::Assist);
    }
    if config.expand_judge && scored_head_count(chart) > 0 {
        mark_effect(runtime, EXPAND_JUDGE_MASK, AssistLevel::Assist);
    }
}

/// AUTO SCRATCH, lane auto, chord thinning and AUTO LN END, on the arranged chart.
pub fn apply_melodia_play_assists(
    chart: &mut PlayableChart,
    config: AssistOptionConfig,
    runtime: &mut AssistRuntime,
    auto_scratch_lanes: &[Lane],
) {
    if has_scored_notes(chart, auto_scratch_lanes) {
        mark_effect(runtime, AUTO_SCRATCH_MASK, AssistLevel::Assist);
    }
    move_auto_scratch_notes_to_background(chart, auto_scratch_lanes);

    let lanes = masked_lanes(chart.metadata.key_mode, config.lane_auto);
    if has_scored_notes(chart, &lanes) {
        mark_effect(runtime, LANE_AUTO_MASK, AssistLevel::Assist);
        // The same way as AUTO SCRATCH: the notes are heard and shown, and not scored.
        move_auto_scratch_notes_to_background(chart, &lanes);
    }

    // AUTO SCRATCH and lane auto count their own change, so this counts from here.
    if config.chord_thinning {
        let before_thinning = scored_head_count(chart);
        if thin_chords(chart) {
            mark_effect(runtime, CHORD_THINNING_MASK, AssistLevel::Assist);
            apply_scored_note_delta(chart, before_thinning);
        }
    }
    // A long note without ticks has nothing a release could break.
    if config.auto_ln_end && bmz_gameplay::judge::engine::melodia_long_parts(chart).1 > 0 {
        mark_effect(runtime, AUTO_LN_END_MASK, AssistLevel::Assist);
    }
    // Only what acted is recorded with the play.
    runtime.configured_mask = runtime.effective_mask;
}

fn has_scored_notes(chart: &PlayableChart, lanes: &[Lane]) -> bool {
    lanes
        .iter()
        .any(|lane| chart.lane_notes[lane.index()].iter().any(|note| note.kind.is_scored_head()))
}

/// The lanes of the key mode that the lane auto mask names.
fn masked_lanes(key_mode: KeyMode, mask: u16) -> Vec<Lane> {
    key_mode
        .active_lanes()
        .iter()
        .copied()
        .filter(|lane| lane.index() < 16 && mask & (1 << lane.index()) != 0)
        .collect()
}

/// Where 3 or more notes (taps and long note heads) share one time on one side, keeps the two on
/// the outermost lanes: the lowest and the highest lane index. Scratch counts as a lane, so it is
/// kept on the 1P side (index 0) and on the 2P side (index 15). The sounds of the notes taken
/// away play as background. Returns whether a note was taken.
fn thin_chords(chart: &mut PlayableChart) -> bool {
    let two_sides = matches!(chart.metadata.key_mode, KeyMode::K10 | KeyMode::K14);
    let mut chords: HashMap<(bool, TimeUs), Vec<(usize, NoteId)>> = HashMap::new();
    for &lane in chart.metadata.key_mode.active_lanes() {
        let second = two_sides && lane.index() >= Lane::Key8.index();
        for note in &chart.lane_notes[lane.index()] {
            if note.kind.is_scored_head() && !chart.is_free_zone_inner(note.id) {
                chords.entry((second, note.time)).or_default().push((lane.index(), note.id));
            }
        }
    }
    let mut removed = BTreeSet::new();
    for notes in chords.values_mut() {
        if notes.len() < 3 {
            continue;
        }
        notes.sort_unstable();
        removed.extend(notes[1..notes.len() - 1].iter().map(|&(_, id)| id));
    }
    if removed.is_empty() {
        return false;
    }
    let ends: Vec<NoteId> = chart
        .long_notes
        .iter()
        .filter(|pair| removed.contains(&pair.start_note_id))
        .map(|pair| pair.end_note_id)
        .collect();
    chart.long_notes.retain(|pair| !removed.contains(&pair.start_note_id));
    removed.extend(ends);
    let mut sounds = Vec::new();
    for notes in &mut chart.lane_notes {
        notes.retain(|note| {
            if !removed.contains(&note.id) {
                return true;
            }
            if note.kind.is_scheduled_keysound() {
                sounds.extend(note.sounds().map(|sound| SoundEvent {
                    tick: note.tick,
                    sub_tick: note.sub_tick,
                    time: note.time,
                    sound,
                }));
            }
            false
        });
    }
    if !sounds.is_empty() {
        chart.bgm_events.extend(sounds);
        chart.bgm_events.sort_by_key(|event| (event.time, event.tick));
    }
    true
}

/// A tap or a long note of one lane, by the places in that lane's note list.
#[derive(Clone, Copy)]
struct Unit {
    head: usize,
    end: Option<usize>,
}

/// Moves each note to the nearest point of the level's grids, counted from the bar line. A note
/// keeps its place when the new one would not stay between its neighbours on the lane, so that no
/// two notes of a lane meet or swap. A long note moves both ends and stays at least one grid step
/// long (or its own length when that is shorter). Background sounds do not move. Returns whether
/// a note moved.
fn quantize_notes(chart: &mut PlayableChart, level: ColorQuantize) -> bool {
    if level == ColorQuantize::Off {
        return false;
    }
    let beat_ticks = f64::from(TICKS_PER_BEAT);
    let step = rhythm::quantize_step_beats(level) * beat_ticks;
    let timing = TimingMap::from_chart_timing_events(
        chart.metadata.initial_bpm.max(1.0),
        &chart.timing_events,
    );
    let bars: Vec<f64> =
        chart.bar_lines.iter().map(|bar| fractional_tick(bar.tick, bar.sub_tick)).collect();
    // The nearest grid point of a place, or the place itself when it is on it.
    let target = |position: f64| {
        let after = bars.partition_point(|&bar| bar <= position);
        let start = after.checked_sub(1).map_or(0.0, |index| bars[index]);
        let beat = rhythm::quantized_beat((position - start) / beat_ticks, level);
        let mut point = start + beat * beat_ticks;
        if let Some(&next) = bars.get(after) {
            point = point.min(next);
        }
        if (point - position).abs() <= rhythm::TOLERANCE_BEATS * beat_ticks {
            position
        } else {
            point.round()
        }
    };
    // Times already on the grid, so that notes moved onto them share their time exactly.
    let mut times: HashMap<u64, TimeUs> = HashMap::new();
    for note in chart.lane_notes.iter().flatten() {
        if note.sub_tick == 0 && note.kind.is_scored_head() {
            times.insert(note.tick.0, note.time);
        }
    }
    let time_at = |position: f64| {
        let tick = position.floor();
        let start = timing.tick_to_time(ChartTick(tick as u64)).0;
        let next = timing.tick_to_time(ChartTick(tick as u64 + 1)).0;
        start + ((next - start) as f64 * (position - tick)) as i64
    };

    let mut moved_any = false;
    let mut end_time = chart.end_time;
    for &lane in chart.metadata.key_mode.active_lanes() {
        let notes = &chart.lane_notes[lane.index()];
        let units: Vec<Unit> = notes
            .iter()
            .enumerate()
            .filter(|(_, note)| !chart.is_free_zone_inner(note.id))
            .filter_map(|(head, note)| match note.kind {
                NoteKind::Tap => Some(Unit { head, end: None }),
                NoteKind::LongStart => {
                    let pair = chart.long_notes.iter().find(|p| p.start_note_id == note.id)?;
                    let end = notes.iter().position(|n| n.id == pair.end_note_id)?;
                    Some(Unit { head, end: Some(end) })
                }
                _ => None,
            })
            .collect();
        let place = |index: usize| fractional_tick(notes[index].tick, notes[index].sub_tick);
        let mut moves: Vec<(usize, f64)> = Vec::new();
        let mut previous_end = -1.0;
        for (index, unit) in units.iter().enumerate() {
            let next_start = units.get(index + 1).map_or(f64::MAX, |next| place(next.head));
            let head = place(unit.head);
            let new_head = target(head);
            let (mut end, mut new_end) = (head, new_head);
            if let Some(end_index) = unit.end {
                end = place(end_index);
                new_end = target(end);
                if new_head != head || new_end != end {
                    new_end = new_end.max(new_head + step.min(end - head));
                }
            }
            let changed = new_head != head || new_end != end;
            if changed && new_head > previous_end && new_end < next_start {
                moves.push((unit.head, new_head));
                if let Some(end_index) = unit.end {
                    moves.push((end_index, new_end));
                }
                previous_end = new_end;
            } else {
                previous_end = end;
            }
        }
        if moves.is_empty() {
            continue;
        }
        let notes = &mut chart.lane_notes[lane.index()];
        for (index, position) in moves {
            let note = &mut notes[index];
            let old = fractional_tick(note.tick, note.sub_tick);
            if position == old {
                continue;
            }
            let time = if position.fract() == 0.0 {
                *times
                    .entry(position as u64)
                    .or_insert_with(|| TimeUs(note.time.0 + time_at(position) - time_at(old)))
            } else {
                TimeUs(note.time.0 + time_at(position) - time_at(old))
            };
            note.tick = ChartTick(position.floor() as u64);
            note.sub_tick = (position.fract() * bmz_chart::timing::IMPORT_TICK_SCALE as f64) as u32;
            note.time = time;
            end_time = end_time.max(time);
            moved_any = true;
        }
        for pair in chart.long_notes.iter_mut().filter(|pair| pair.lane == lane) {
            for note in notes.iter() {
                if note.id == pair.start_note_id {
                    (pair.start_tick, pair.start_sub_tick, pair.start_time) =
                        (note.tick, note.sub_tick, note.time);
                } else if note.id == pair.end_note_id {
                    (pair.end_tick, pair.end_sub_tick, pair.end_time) =
                        (note.tick, note.sub_tick, note.time);
                }
            }
        }
        notes.sort_by_key(|note| (note.time, note.tick, note.sub_tick));
    }
    chart.end_time = end_time;
    moved_any
}

#[cfg(test)]
mod tests;
