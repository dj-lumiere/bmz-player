//! The values of the Melodia rule. They are set once at startup from `melodia_rule.toml` and
//! read everywhere through [`melodia_rule`]. `Default` is the built-in rule.

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MelodiaRule {
    /// Judge half windows around a note.
    pub cool_ms: u32,
    pub great_ms: u32,
    pub good_ms: u32,
    pub bad_ms: u32,
    /// A release in this last part of a long note counts as held to the end.
    pub long_note_end_grace_ms: u32,
    /// The wider judge assist, as a percent of the windows.
    pub wide_judge_percent: u32,
    /// Score of a judgement. A held long note tick is worth a COOL.
    pub cool_score: u32,
    pub great_score: u32,
    pub good_score: u32,
    /// Long note ticks per beat.
    pub ticks_per_beat: u32,
    /// A tick closer than this to the head or the tick before it is dropped.
    pub min_tick_spacing_ms: u32,
    pub gauge: MelodiaGaugeRule,
}

/// Gauge values in percent points. A full gauge is 100.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MelodiaGaugeRule {
    pub cool_recovery: f64,
    pub great_recovery: f64,
    pub good_recovery: f64,
    /// Below this gauge value the gauges with `half_damage` take scaled damage.
    pub half_damage_below: f64,
    pub half_damage_scale: f64,
    /// Damage of a mine as a part of the gauge's BAD damage.
    pub mine_damage_scale: f64,
    pub assist_easy: MelodiaGaugeDamage,
    pub easy: MelodiaGaugeDamage,
    /// Also the class gauge.
    pub normal: MelodiaGaugeDamage,
    /// Also the EX class gauge.
    pub hard: MelodiaGaugeDamage,
    /// Also the EX-HARD class gauge.
    pub ex_hard: MelodiaGaugeDamage,
    pub hazard: MelodiaGaugeDamage,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MelodiaGaugeDamage {
    pub bad: f64,
    pub miss: f64,
    pub half_damage: bool,
    pub recovers: bool,
}

const fn damage(bad: f64, miss: f64, half_damage: bool, recovers: bool) -> MelodiaGaugeDamage {
    MelodiaGaugeDamage { bad, miss, half_damage, recovers }
}

impl Default for MelodiaRule {
    fn default() -> Self {
        Self {
            cool_ms: 30,
            great_ms: 80,
            good_ms: 130,
            bad_ms: 180,
            long_note_end_grace_ms: 180,
            wide_judge_percent: 150,
            cool_score: 300,
            great_score: 150,
            good_score: 41,
            ticks_per_beat: 4,
            min_tick_spacing_ms: 100,
            gauge: MelodiaGaugeRule::default(),
        }
    }
}

impl Default for MelodiaGaugeRule {
    fn default() -> Self {
        Self {
            cool_recovery: 0.16,
            great_recovery: 0.16,
            good_recovery: 0.04,
            half_damage_below: 30.0,
            half_damage_scale: 0.5,
            mine_damage_scale: 0.5,
            assist_easy: damage(0.75, 1.25, true, true),
            easy: damage(1.5, 2.5, true, true),
            normal: damage(3.0, 5.0, true, true),
            hard: damage(5.0, 9.0, true, true),
            ex_hard: damage(10.0, 18.0, false, true),
            hazard: damage(10.0, 18.0, false, false),
        }
    }
}

impl MelodiaRule {
    /// Whether the values can be played. The error names the first bad one.
    pub fn validate(&self) -> Result<(), &'static str> {
        if !(1 <= self.cool_ms
            && self.cool_ms <= self.great_ms
            && self.great_ms <= self.good_ms
            && self.good_ms <= self.bad_ms
            && self.bad_ms <= 1_000)
        {
            return Err("the windows need 1 <= cool <= great <= good <= bad <= 1000");
        }
        if self.long_note_end_grace_ms > 10_000 {
            return Err("long_note_end_grace_ms is at most 10000");
        }
        if !(100..=1_000).contains(&self.wide_judge_percent) {
            return Err("wide_judge_percent is from 100 to 1000");
        }
        // The skins tell a Melodia score from an EX score by a COOL of 100 or more, and the rank
        // targets are counted in halves of a COOL.
        if !(100..=10_000).contains(&self.cool_score) || self.cool_score % 2 != 0 {
            return Err("cool_score is an even number from 100 to 10000");
        }
        if self.great_score > self.cool_score || self.good_score > self.great_score {
            return Err("the scores need good <= great <= cool");
        }
        if !(1..=960).contains(&self.ticks_per_beat) {
            return Err("ticks_per_beat is from 1 to 960");
        }
        if !(1..=60_000).contains(&self.min_tick_spacing_ms) {
            return Err("min_tick_spacing_ms is from 1 to 60000");
        }
        let gauge = &self.gauge;
        let percents = [
            gauge.cool_recovery,
            gauge.great_recovery,
            gauge.good_recovery,
            gauge.half_damage_below,
        ];
        let damages =
            [gauge.assist_easy, gauge.easy, gauge.normal, gauge.hard, gauge.ex_hard, gauge.hazard];
        let percent_ok = |value: f64| (0.0..=100.0).contains(&value);
        if !percents.into_iter().all(percent_ok)
            || !damages.iter().all(|d| percent_ok(d.bad) && percent_ok(d.miss))
        {
            return Err("gauge values are from 0 to 100");
        }
        if !(0.0..=1.0).contains(&gauge.half_damage_scale)
            || !(0.0..=1.0).contains(&gauge.mine_damage_scale)
        {
            return Err("gauge scales are from 0 to 1");
        }
        Ok(())
    }
}

static RULE: OnceLock<MelodiaRule> = OnceLock::new();

/// The rule of this process.
pub fn melodia_rule() -> &'static MelodiaRule {
    RULE.get_or_init(MelodiaRule::default)
}

/// Sets the rule of this process. Only the first call before any read takes effect.
pub fn set_melodia_rule(rule: MelodiaRule) -> Result<(), MelodiaRule> {
    RULE.set(rule)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_rule_is_valid_and_has_the_180ms_grace() {
        let rule = MelodiaRule::default();
        assert_eq!(rule.validate(), Ok(()));
        assert_eq!((rule.cool_ms, rule.great_ms, rule.good_ms, rule.bad_ms), (30, 80, 130, 180));
        assert_eq!((rule.cool_score, rule.great_score, rule.good_score), (300, 150, 41));
        assert_eq!(rule.long_note_end_grace_ms, 180);
    }
}
