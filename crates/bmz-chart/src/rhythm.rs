//! Note colours by rhythm (quantization colours): the class of a note from its place inside the
//! beat, and the colour quantize setting. Colours only, judging and positions do not use this.

use serde::{Deserialize, Serialize};

use crate::model::{NoteEvent, PlayableChart};
use crate::timing::{TICKS_PER_BEAT, fractional_tick};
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
pub const TOLERANCE_BEATS: f64 = 0.002;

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

/// Note values 4th to 32nd (LIGHT) and 4th to 16th (HEAVY) in notes per beat, coarse to fine.
const LIGHT_GRIDS: [f64; 6] = [1.0, 2.0, 3.0, 4.0, 6.0, 8.0];
const HEAVY_GRIDS: [f64; 4] = [1.0, 2.0, 3.0, 4.0];

/// The grids a note's colour is rounded to.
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

/// Class of a position for a colour quantize level: the class of the nearest point of the level's
/// grids, the simpler rhythm when two are equally near.
pub fn classify_quantized(beat: f64, level: ColorQuantize) -> u8 {
    match level {
        ColorQuantize::Off => classify(beat),
        ColorQuantize::Light => nearest_point(beat, &LIGHT_GRIDS).1,
        ColorQuantize::Heavy => nearest_point(beat, &HEAVY_GRIDS).1,
    }
}

/// The place in beats a note quantize level moves `beat` to: the point [`classify_quantized`]
/// takes its class from. `Off` leaves it.
pub fn quantized_beat(beat: f64, level: ColorQuantize) -> f64 {
    match level {
        ColorQuantize::Off => beat,
        ColorQuantize::Light => nearest_point(beat, &LIGHT_GRIDS).0,
        ColorQuantize::Heavy => nearest_point(beat, &HEAVY_GRIDS).0,
    }
}

/// The finest step in beats of a quantize level's grids.
pub fn quantize_step_beats(level: ColorQuantize) -> f64 {
    match level {
        ColorQuantize::Off => 0.0,
        ColorQuantize::Light => 1.0 / LIGHT_GRIDS[LIGHT_GRIDS.len() - 1],
        ColorQuantize::Heavy => 1.0 / HEAVY_GRIDS[HEAVY_GRIDS.len() - 1],
    }
}

/// The nearest point of `grids` to `beat` and its class, the simpler rhythm on a tie.
fn nearest_point(beat: f64, grids: &[f64]) -> (f64, u8) {
    let mut best = f64::MAX;
    let mut class = OTHER;
    let mut nearest = beat;
    for &grid in grids {
        let below = (beat * grid).floor() / grid;
        for point in [below, below + 1.0 / grid] {
            let error = (beat - point).abs();
            if error < best - TOLERANCE_BEATS {
                (best, class, nearest) = (error, classify(point), point);
            } else if error <= best + TOLERANCE_BEATS {
                best = best.min(error);
                if classify(point) < class {
                    (class, nearest) = (classify(point), point);
                }
            }
        }
    }
    (nearest, class)
}

/// Class of a chart position: the beat is counted from the last bar line at or before it.
pub fn chart_class(
    chart: &PlayableChart,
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
    classify_quantized(beat, level)
}

/// [`chart_class`] of a note.
pub fn note_class(chart: &PlayableChart, note: &NoteEvent, level: ColorQuantize) -> u8 {
    chart_class(chart, note.tick, note.sub_tick, level)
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
    fn quantize_takes_the_nearest_point_of_the_level() {
        let cases = [
            (1.0 / 4.0, SIXTEENTH, SIXTEENTH),
            (1.0 / 6.0, TRIPLET, SIXTEENTH),
            // 32nd: HEAVY is halfway between the beat and the 16th, the simpler wins
            (1.0 / 8.0, THIRTY_SECOND, FOURTH),
            (3.0 / 8.0, THIRTY_SECOND, TWELFTH),
            (1.0 / 48.0, FOURTH, FOURTH),
            (47.0 / 48.0, FOURTH, FOURTH),
            (1.0 / 16.0, FOURTH, FOURTH),
        ];
        for (beat, light, heavy) in cases {
            let beat = 5.0 + beat;
            assert_eq!(classify_quantized(beat, ColorQuantize::Light), light, "{beat}");
            assert_eq!(classify_quantized(beat, ColorQuantize::Heavy), heavy, "{beat}");
            assert_eq!(classify_quantized(beat, ColorQuantize::Off), classify(beat), "{beat}");
        }
    }

    #[test]
    fn light_never_moves_a_note_on_a_4th_to_32nd() {
        for grid in LIGHT_GRIDS {
            for index in 0..grid as u32 {
                let beat = f64::from(index) / grid;
                assert_eq!(classify_quantized(beat, ColorQuantize::Light), classify(beat));
            }
        }
    }

    #[test]
    fn the_level_steps_around() {
        assert_eq!(ColorQuantize::Off.step(1), ColorQuantize::Light);
        assert_eq!(ColorQuantize::Off.step(-1), ColorQuantize::Heavy);
        assert_eq!(ColorQuantize::Heavy.step(1), ColorQuantize::Off);
    }
}
