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

/// The grids (notes per beat) colour quantize snaps to, from fine to coarse.
const SNAP_GRIDS: [u32; 11] = [192, 128, 96, 64, 48, 32, 24, 16, 12, 8, 4];

/// How far a note may sit from a simpler position and still take its colour.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColorQuantize {
    #[default]
    Off,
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

/// The coarsest grid whose step is not longer than the tolerance, `None` when even the finest
/// step is.
pub fn snap_grid(ms_per_beat: f64, tolerance_ms: f64) -> Option<u32> {
    SNAP_GRIDS.into_iter().rfind(|&grid| ms_per_beat / f64::from(grid) <= tolerance_ms + 1e-9)
}

/// Class of a position for a colour quantize level: the position moves to the nearest point of
/// [`snap_grid`] first.
pub fn classify_quantized(beat: f64, ms_per_beat: f64, level: ColorQuantize) -> u8 {
    let grid = match snap_grid(ms_per_beat, level.tolerance_ms()) {
        Some(grid) if level != ColorQuantize::Off => f64::from(grid),
        _ => return classify(beat),
    };
    let steps = beat * grid;
    let below = steps.floor();
    // halfway between two points the simpler rhythm wins, so early and late notes read the same
    if (steps - below - 0.5).abs() <= TOLERANCE_BEATS * grid {
        return classify(below / grid).min(classify((below + 1.0) / grid));
    }
    classify((steps + 0.5).floor() / grid)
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
    fn snap_grid_is_the_coarsest_within_the_tolerance() {
        // 150 BPM: LIGHT takes 48 (8.33 ms), 32 would be 12.5 ms
        assert_eq!(snap_grid(400.0, 10.0), Some(48));
        assert_eq!(snap_grid(400.0, 20.0), Some(24));
        assert_eq!(snap_grid(2000.0, 10.0), None);
        assert_eq!(snap_grid(40.0, 10.0), Some(4));
    }

    #[test]
    fn quantize_moves_a_slightly_late_note_onto_the_beat() {
        let late = 1.0 + 1.0 / 192.0;
        assert_eq!(classify_quantized(late, 400.0, ColorQuantize::Off), OTHER);
        assert_eq!(classify_quantized(late, 400.0, ColorQuantize::Light), FOURTH);
        assert_eq!(classify_quantized(late, 400.0, ColorQuantize::Heavy), FOURTH);
    }

    #[test]
    fn halfway_positions_take_the_simpler_rhythm_on_both_sides() {
        // 135 BPM, HEAVY snaps to 24 per beat: 1/48 beat is halfway between two points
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
