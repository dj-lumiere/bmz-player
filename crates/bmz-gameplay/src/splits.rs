//! Melodia score splits by measure, as a speedrun splits a run into segments.
//!
//! PERSONAL BEST is the best score. SUM OF BEST adds up the best score ever made in each measure
//! (bar line to bar line). BEST POSSIBLE is the score now plus what each measure can still give,
//! capped at its best. MAX POSSIBLE is the score now plus a COOL for every note and tick not judged.
//! A stored best array holds one score per measure and -1 for a measure no play has finished.

use bmz_chart::model::PlayableChart;
use bmz_core::judge::Judge;
use bmz_core::lane::LANE_COUNT;
use bmz_core::time::TimeUs;

use crate::grade::{cool_score, good_score, great_score};

/// Marks a measure that no play has finished.
pub const UNPLAYED: i32 = -1;

/// The score a Melodia judgement gives a measure.
pub fn points(judge: Judge) -> u32 {
    match judge {
        Judge::PGreat => cool_score(),
        Judge::Great => great_score(),
        Judge::Good => good_score(),
        _ => 0,
    }
}

/// The score of a play split by measure, with the stored bests of the chart.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MeasureSplits {
    /// The time each measure after the first starts at (the bar lines from the second on).
    starts: Vec<i64>,
    /// Per measure: the most it gives, the score made in it, the most its judgements so far could give.
    pub max: Vec<u32>,
    pub score: Vec<u32>,
    pub judged: Vec<u32>,
    /// The best score of each measure over the earlier plays, `None` without records.
    pub bests: Option<Vec<i32>>,
    /// The measure scores of the PERSONAL BEST play, `None` without them.
    pub pb: Option<Vec<i32>>,
}

impl MeasureSplits {
    /// The measures of a chart and what each gives: a COOL for every scored note, long note head and
    /// tick in it. A tick counts for the measure of its time. Lanes in `excluded` are left out, and so
    /// are lanes the chart's key mode does not play (a 4K chart may carry notes on a 7K lane that are
    /// never judged, and counting them would leave their measures unfinished in every play).
    pub fn for_chart(chart: &PlayableChart, excluded: &[bool; LANE_COUNT]) -> Self {
        let mut excluded = *excluded;
        let active = chart.metadata.key_mode.active_lanes();
        for (lane, skip) in excluded.iter_mut().enumerate() {
            if !active.iter().any(|a| a.index() == lane) {
                *skip = true;
            }
        }
        let mut bars: Vec<i64> = chart.bar_lines.iter().map(|bar| bar.time.0).collect();
        bars.sort_unstable();
        bars.dedup();
        // the first bar line starts measure 0, everything before it belongs there too
        let starts = if bars.is_empty() { Vec::new() } else { bars[1..].to_vec() };
        let count = starts.len() + 1;
        let mut splits = Self {
            starts,
            max: vec![0; count],
            score: vec![0; count],
            judged: vec![0; count],
            bests: None,
            pb: None,
        };
        for (lane, notes) in chart.lane_notes.iter().enumerate() {
            if excluded[lane] {
                continue;
            }
            for note in notes {
                if note.kind.is_scored_head() && !chart.is_free_zone_inner(note.id) {
                    let m = splits.measure_of(note.time);
                    splits.max[m] += cool_score();
                }
            }
        }
        for (lane, time) in crate::judge::engine::melodia_long_tick_times(chart) {
            if !excluded[lane.index()] {
                let m = splits.measure_of(time);
                splits.max[m] += cool_score();
            }
        }
        splits
    }

    /// The measure a time falls in. A time on a bar line is in the measure that starts there.
    pub fn measure_of(&self, time: TimeUs) -> usize {
        self.starts.partition_point(|&start| start <= time.0)
    }

    /// Adds a judgement of a note or tick at `time` (the note's own time) worth `points`.
    pub fn record(&mut self, time: TimeUs, points: u32) {
        let m = self.measure_of(time);
        self.score[m] += points;
        self.judged[m] += cool_score();
    }

    /// The score of each measure this play finished (every note and tick in it judged), -1 for the rest.
    pub fn played(&self) -> Vec<i32> {
        (0..self.max.len())
            .map(|m| if self.judged[m] >= self.max[m] { self.score[m] as i32 } else { UNPLAYED })
            .collect()
    }

    /// MAX POSSIBLE: the score now plus a COOL for every note and tick not judged yet.
    /// `closed` (the play failed or stopped counting) leaves the score.
    pub fn max_possible(&self, closed: bool) -> u32 {
        let made: u32 = self.score.iter().sum();
        if closed {
            return made;
        }
        made + self.max.iter().zip(&self.judged).map(|(max, judged)| max.saturating_sub(*judged)).sum::<u32>()
    }

    /// BEST POSSIBLE: per measure, the score made in it plus what is still open in it, capped at
    /// its best but never below what was made. A measure never finished counts as its maximum,
    /// so without records this equals MAX POSSIBLE. `closed` leaves the score.
    pub fn best_possible(&self, closed: bool) -> u32 {
        let made: u32 = self.score.iter().sum();
        if closed {
            return made;
        }
        let mut sum = 0u32;
        for m in 0..self.max.len() {
            let made = self.score[m];
            let open = self.max[m].saturating_sub(self.judged[m]);
            let best = self.bests.as_ref().and_then(|bests| bests.get(m).copied()).unwrap_or(UNPLAYED);
            sum += if best < 0 { made + open } else { (best as u32).clamp(made, made + open) };
        }
        sum
    }

    /// The pace of a stored run at the point the play has reached: per measure its stored score
    /// times the share of the measure's notes and ticks judged so far (a finished measure counts
    /// whole, one not reached counts nothing). A measure with no stored score counts as its
    /// maximum when `unplayed_as_max` (SUM OF BEST), else as 0.
    pub fn pace(&self, stored: &[i32], unplayed_as_max: bool) -> u32 {
        let mut sum = 0.0;
        for m in 0..self.max.len() {
            let max = self.max[m];
            if max == 0 {
                continue;
            }
            let s = stored.get(m).copied().unwrap_or(UNPLAYED);
            let s = if s < 0 { if unplayed_as_max { max } else { 0 } } else { s as u32 };
            sum += f64::from(s) * f64::from(self.judged[m].min(max)) / f64::from(max);
        }
        sum.round() as u32
    }

    /// The share of the chart's notes and ticks judged so far, 0 to 1.
    pub fn judged_share(&self) -> f64 {
        let max: u32 = self.max.iter().sum();
        if max == 0 {
            return 0.0;
        }
        let judged: u32 = self.judged.iter().zip(&self.max).map(|(j, m)| (*j).min(*m)).sum();
        f64::from(judged) / f64::from(max)
    }

    /// PERSONAL BEST pace: the PB play's measures, or without them the best score prorated by the
    /// share judged so far. `None` without a best score.
    pub fn pb_pace(&self, best_score: Option<u32>) -> Option<u32> {
        match (&self.pb, best_score) {
            (Some(pb), _) => Some(self.pace(pb, false)),
            (None, Some(best)) => Some((f64::from(best) * self.judged_share()).round() as u32),
            (None, None) => None,
        }
    }

    /// SUM OF BEST pace, `None` without records.
    pub fn sob_pace(&self) -> Option<u32> {
        self.bests.as_deref().map(|bests| self.pace(bests, true))
    }

    /// SUM OF BEST of the stored bests, `None` without records.
    pub fn sum_of_best(&self) -> Option<u32> {
        self.bests.as_deref().map(sum_of_best)
    }
}

/// SUM OF BEST: the best scores of the measures added up. Unplayed measures add nothing.
pub fn sum_of_best(bests: &[i32]) -> u32 {
    bests.iter().filter(|best| **best > 0).map(|best| *best as u32).sum()
}

/// The best of the stored array and a play, measure by measure, and whether any measure went up
/// (a measure played for the first time counts when it gives more than 0).
pub fn merge(stored: Option<&[i32]>, played: &[i32]) -> (Vec<i32>, bool) {
    let stored = stored.unwrap_or(&[]);
    let mut raised = false;
    let merged = (0..stored.len().max(played.len()))
        .map(|m| {
            let old = stored.get(m).copied().unwrap_or(UNPLAYED);
            let now = played.get(m).copied().unwrap_or(UNPLAYED);
            if now > old.max(0) {
                raised = true;
            }
            old.max(now)
        })
        .collect();
    (merged, raised)
}

/// A best array as 4 bytes per measure, little endian.
pub fn encode(bests: &[i32]) -> Vec<u8> {
    bests.iter().flat_map(|best| best.to_le_bytes()).collect()
}

pub fn decode(data: &[u8]) -> Vec<i32> {
    data.chunks_exact(4).map(|bytes| i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn splits(starts: &[i64], max: &[u32]) -> MeasureSplits {
        MeasureSplits {
            starts: starts.to_vec(),
            max: max.to_vec(),
            score: vec![0; max.len()],
            judged: vec![0; max.len()],
            bests: None,
            pb: None,
        }
    }

    #[test]
    fn the_pace_follows_the_stored_run_measure_by_measure() {
        let mut s = splits(&[2_000_000, 4_000_000], &[600, 600, 600]);
        s.bests = Some(vec![600, 300, -1]);
        s.pb = Some(vec![450, 300, 150]);
        assert_eq!((s.pb_pace(Some(900)), s.sob_pace()), (Some(0), Some(0)));
        // half of measure 0 judged
        s.record(TimeUs(500_000), 300);
        assert_eq!((s.pb_pace(Some(900)), s.sob_pace()), (Some(225), Some(300)));
        s.record(TimeUs(600_000), 300);
        s.record(TimeUs(2_500_000), 300);
        s.record(TimeUs(2_600_000), 300);
        // measure 2 never finished counts as its max for SoB, as 0 for a missing PB measure
        s.record(TimeUs(4_500_000), 0);
        assert_eq!((s.pb_pace(Some(900)), s.sob_pace()), (Some(825), Some(1_200)));
        // without the PB play's measures the best score is prorated by the share judged
        s.pb = None;
        assert_eq!(s.pb_pace(Some(900)), Some(750));
        assert_eq!(s.pb_pace(None), None);
    }

    #[test]
    fn a_time_on_a_bar_line_is_in_the_measure_that_starts_there() {
        let s = splits(&[2_000_000, 4_000_000], &[0, 0, 0]);
        assert_eq!(s.measure_of(TimeUs(0)), 0);
        assert_eq!(s.measure_of(TimeUs(1_999_999)), 0);
        assert_eq!(s.measure_of(TimeUs(2_000_000)), 1);
        assert_eq!(s.measure_of(TimeUs(9_000_000)), 2);
    }

    #[test]
    fn ticks_crossing_a_bar_line_split_into_both_measures() {
        // a held long note from 1.0 s: head and 7 ticks in measure 0, 5 ticks in measure 1
        let mut s = splits(&[2_000_000, 4_000_000], &[2_400, 1_800, 300]);
        s.record(TimeUs(1_000_000), 300);
        for k in 1..=12 {
            s.record(TimeUs(1_000_000 + k * 125_000), 300);
        }
        assert_eq!(s.score, vec![2_400, 1_500, 0]);
        assert_eq!(s.judged, vec![2_400, 1_500, 0]);
        assert_eq!(s.played(), vec![2_400, -1, -1]);
        s.record(TimeUs(3_000_000), points(Judge::Great));
        assert_eq!(s.played(), vec![2_400, 1_650, -1]);
    }

    #[test]
    fn merge_keeps_the_best_of_each_measure() {
        let (a, raised) = merge(None, &[300, 0, -1]);
        assert!(raised);
        let (b, raised) = merge(Some(&a), &[150, 300, -1]);
        assert!(raised);
        assert_eq!(b, vec![300, 300, -1]);
        let (_, raised) = merge(Some(&b), &[0, 150, -1]);
        assert!(!raised);
        assert_eq!(sum_of_best(&b), 600);
        assert_eq!(decode(&encode(&b)), b);
    }

    #[test]
    fn best_and_max_possible_at_the_start_the_middle_and_the_end() {
        let mut s = splits(&[2_000_000, 4_000_000], &[300, 300, 300]);
        assert_eq!(s.max_possible(false), 900);
        assert_eq!(s.best_possible(false), 900);
        s.bests = Some(vec![300, 150, 150]);
        assert_eq!(s.sum_of_best(), Some(600));
        assert_eq!(s.best_possible(false), 600);
        s.record(TimeUs(500_000), 300);
        s.record(TimeUs(2_500_000), 0);
        assert_eq!(s.max_possible(false), 600);
        assert_eq!(s.best_possible(false), 450);
        // a failed play stops at its score
        assert_eq!(s.best_possible(true), 300);
        s.record(TimeUs(4_500_000), 300);
        assert_eq!(s.max_possible(false), 600);
        assert_eq!(s.best_possible(false), 600);
    }
}
