//! Note colours by rhythm (quantization colours): the class of a note from its place inside the
//! beat, and the colour quantize setting. Colours only, judging and positions do not use this.

use serde::{Deserialize, Serialize};

use crate::model::{NoteEvent, PlayableChart};
use crate::timing::{TICKS_PER_BEAT, TimingMap, fractional_tick};
use bmz_core::time::ChartTick;

/// The order of the skin's quant image lists.
pub const FOURTH: u8 = 0;
pub const EIGHTH: u8 = 1;
pub const TWELFTH: u8 = 2;
pub const SIXTEENTH: u8 = 3;
/// 24th, 48th and 96th notes.
pub const TRIPLET: u8 = 4;
/// 32nd and 64th notes.
pub const THIRTY_SECOND: u8 = 5;
pub const OTHER: u8 = 6;
pub const CLASS_COUNT: usize = 7;

/// Rounding slack in beats, well under the finest step (1/24 beat for 96th notes).
const TOLERANCE_BEATS: f64 = 0.002;

/// Notes per beat from coarse to fine, with the class of each.
const CLASS_GRID: [(f64, u8); 9] = [
    (1.0, FOURTH),
    (2.0, EIGHTH),
    (3.0, TWELFTH),
    (4.0, SIXTEENTH),
    (6.0, TRIPLET),
    (8.0, THIRTY_SECOND),
    (12.0, TRIPLET),
    (16.0, THIRTY_SECOND),
    (24.0, TRIPLET),
];

/// Note values 4th, 8th, 12th, 16th, 24th and 32nd in notes per beat. A note exactly on one keeps
/// its place.
const KEPT_GRIDS: [f64; 6] = [1.0, 2.0, 3.0, 4.0, 6.0, 8.0];

/// Note values 4th to 192nd in notes per beat, coarse to fine: where colour quantize may move
/// other notes.
const SNAP_GRIDS: [f64; 11] = [1.0, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0, 16.0, 24.0, 32.0, 48.0];

/// The timing error colour quantize allows: a note that close to a simpler position takes its
/// colour.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColorQuantize {
    Off,
    #[default]
    Light,
    Heavy,
}

impl ColorQuantize {
    pub const ALL: [Self; 3] = [Self::Off, Self::Light, Self::Heavy];

    pub const fn tolerance_ms(self) -> f64 {
        match self {
            Self::Off => 0.0,
            Self::Light => 10.0,
            Self::Heavy => 20.0,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "OFF",
            Self::Light => "LIGHT",
            Self::Heavy => "HEAVY",
        }
    }

    /// The next or previous level, wrapping around.
    pub fn step(self, delta: i32) -> Self {
        let index = Self::ALL.iter().position(|&level| level == self).unwrap_or(0) as i32;
        Self::ALL[(index + delta.signum()).rem_euclid(Self::ALL.len() as i32) as usize]
    }
}

/// Class of a position in beats. Whole beats count from the start of the measure.
pub fn classify(beat: f64) -> u8 {
    let frac = beat - beat.floor();
    CLASS_GRID
        .iter()
        .find(|(per_beat, _)| {
            let steps = frac * per_beat;
            (steps - steps.round()).abs() <= TOLERANCE_BEATS * per_beat
        })
        .map_or(OTHER, |&(_, class)| class)
}

fn is_on(beat: f64, per_beat: f64) -> bool {
    let steps = beat * per_beat;
    (steps - steps.round()).abs() <= TOLERANCE_BEATS * per_beat
}

/// Class of a position for a colour quantize level. A note exactly on a 4th to 32nd keeps its
/// class. Any other moves to the nearest point of the coarsest grid that has one within the
/// tolerance, and keeps its class when none has.
pub fn classify_quantized(beat: f64, ms_per_beat: f64, level: ColorQuantize) -> u8 {
    let tolerance_ms = level.tolerance_ms();
    if tolerance_ms <= 0.0 || KEPT_GRIDS.into_iter().any(|grid| is_on(beat, grid)) {
        return classify(beat);
    }
    for grid in SNAP_GRIDS {
        let steps = beat * grid;
        let below = steps.floor();
        let distance = (steps - below).min(below + 1.0 - steps) / grid;
        if distance * ms_per_beat > tolerance_ms + 1e-9 {
            continue;
        }
        // halfway between two points the simpler rhythm wins, so early and late notes read the same
        if (steps - below - 0.5).abs() <= TOLERANCE_BEATS * grid {
            return classify(below / grid).min(classify((below + 1.0) / grid));
        }
        return classify((steps + 0.5).floor() / grid);
    }
    classify(beat)
}

/// Class of a chart position: the beat is counted from the last bar line at or before it, and the
/// BPM in effect there sets the quantize grid.
pub fn chart_class(
    chart: &PlayableChart,
    timing: &TimingMap,
    tick: ChartTick,
    sub_tick: u32,
    level: ColorQuantize,
) -> u8 {
    let position = fractional_tick(tick, sub_tick);
    let after =
        chart.bar_lines.partition_point(|bar| fractional_tick(bar.tick, bar.sub_tick) <= position);
    let measure_start = after.checked_sub(1).map_or(0.0, |index| {
        let bar = &chart.bar_lines[index];
        fractional_tick(bar.tick, bar.sub_tick)
    });
    let beat = (position - measure_start) / f64::from(TICKS_PER_BEAT);
    let bpm = timing.bpm_at_tick(tick).abs();
    let ms_per_beat = if bpm > 0.0 { 60_000.0 / bpm } else { 0.0 };
    classify_quantized(beat, ms_per_beat, level)
}

/// [`chart_class`] of a note.
pub fn note_class(
    chart: &PlayableChart,
    timing: &TimingMap,
    note: &NoteEvent,
    level: ColorQuantize,
) -> u8 {
    chart_class(chart, timing, note.tick, note.sub_tick, level)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beat_fractions_get_their_class() {
        let cases = [
            (0.0, FOURTH),
            (1.0 / 2.0, EIGHTH),
            (1.0 / 3.0, TWELFTH),
            (2.0 / 3.0, TWELFTH),
            (3.0 / 4.0, SIXTEENTH),
            (1.0 / 6.0, TRIPLET),
            (5.0 / 12.0, TRIPLET),
            (7.0 / 24.0, TRIPLET),
            (3.0 / 8.0, THIRTY_SECOND),
            (5.0 / 16.0, THIRTY_SECOND),
            (1.0 / 48.0, OTHER),
            (1.0 / 5.0, OTHER),
        ];
        for (beat, class) in cases {
            assert_eq!(classify(beat), class, "{beat}");
            assert_eq!(classify(17.0 + beat), class, "{beat}");
        }
    }

    #[test]
    fn rounding_does_not_change_the_class() {
        assert_eq!(classify(0.333), TWELFTH);
        assert_eq!(classify(2.999_999_9), FOURTH);
        // 320 of 960 ticks a beat, one tick off
        assert_eq!(classify(319.0 / 960.0), TWELFTH);
    }

    #[test]
    fn notes_exactly_on_a_4th_to_32nd_never_move() {
        // a very fast beat, so every coarse point is within the tolerance
        for beat in [0.0, 0.5, 1.0 / 3.0, 0.25, 1.0 / 6.0, 0.125, 0.875, 2.0 / 3.0] {
            for level in ColorQuantize::ALL {
                assert_eq!(classify_quantized(beat, 40.0, level), classify(beat), "{beat}");
            }
        }
    }

    #[test]
    fn a_late_note_moves_to_the_coarsest_point_within_the_error() {
        // 150 BPM: 1/48 beat is 8.3 ms
        let late = 1.0 + 1.0 / 48.0;
        assert_eq!(classify_quantized(late, 400.0, ColorQuantize::Off), OTHER);
        assert_eq!(classify_quantized(late, 400.0, ColorQuantize::Light), FOURTH);
        // 1/24 beat is 16.7 ms: beyond LIGHT from the beat, the 64th point is the coarsest within
        // 10 ms
        assert_eq!(
            classify_quantized(1.0 + 1.0 / 24.0, 400.0, ColorQuantize::Light),
            THIRTY_SECOND
        );
        assert_eq!(classify_quantized(1.0 + 1.0 / 24.0, 400.0, ColorQuantize::Heavy), FOURTH);
    }

    #[test]
    fn without_a_point_within_the_error_the_class_stays() {
        let beat = 0.0625 + 1.0 / 96.0;
        assert_eq!(classify_quantized(beat, 4000.0, ColorQuantize::Light), OTHER);
    }

    #[test]
    fn early_and_late_read_the_same() {
        // 135 BPM, HEAVY: 1/48 beat on either side of the beat
        for beat in [1.0 / 48.0, 1.0 - 1.0 / 48.0] {
            assert_eq!(classify_quantized(beat, 444.4, ColorQuantize::Heavy), FOURTH, "{beat}");
        }
    }

    #[test]
    fn the_level_steps_around() {
        assert_eq!(ColorQuantize::Off.step(1), ColorQuantize::Light);
        assert_eq!(ColorQuantize::Off.step(-1), ColorQuantize::Heavy);
        assert_eq!(ColorQuantize::Heavy.step(1), ColorQuantize::Off);
    }
}
