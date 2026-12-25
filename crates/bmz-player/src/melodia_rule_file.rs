//! Loads the Melodia rule values from `melodia_rule.toml` in the data folder, once at startup.

use std::path::Path;

use bmz_gameplay::rule::{MelodiaRule, set_melodia_rule};

use crate::paths::AppPaths;

pub const FILE_NAME: &str = "melodia_rule.toml";

/// The file written when there is none. Its values are the defaults.
const DEFAULT_FILE: &str = r#"# Melodia rule values, read when the player starts.
# Changing a value changes the rule version: earlier Melodia records are hidden until their
# replays are rescored. Putting the defaults back brings the default version back.
# A missing value keeps its default. A file with an error is ignored as a whole.

# Judge windows, plus or minus milliseconds around a note.
cool_ms = 30
great_ms = 80
good_ms = 130
bad_ms = 180
# Letting go of a long note this close to its end still counts as held.
long_note_end_grace_ms = 180
# Size of the windows with the wider judge assist, in percent.
wide_judge_percent = 150

# Score per judgement. A held long note tick is worth a COOL.
cool_score = 300
great_score = 150
good_score = 41

# Long note ticks per beat.
ticks_per_beat = 4
# A tick closer than this to the head or the tick before it is dropped.
min_tick_spacing_ms = 100

# Gauge values in percent points. A full gauge is 100.
[gauge]
# Recovery per judgement.
cool_recovery = 0.16
great_recovery = 0.16
good_recovery = 0.04
# Below this value, gauges with half_damage = true take scaled damage.
half_damage_below = 30.0
half_damage_scale = 0.5
# A mine does this part of the gauge's BAD damage.
mine_damage_scale = 0.5

# Per gauge: BAD and MISS damage, whether damage is scaled when low, whether it recovers.
# normal is also the class gauge, hard the EX class, ex_hard the EX-HARD class.
[gauge.assist_easy]
bad = 0.75
miss = 1.25
half_damage = true
recovers = true

[gauge.easy]
bad = 1.5
miss = 2.5
half_damage = true
recovers = true

[gauge.normal]
bad = 3.0
miss = 5.0
half_damage = true
recovers = true

[gauge.hard]
bad = 5.0
miss = 9.0
half_damage = true
recovers = true

[gauge.ex_hard]
bad = 10.0
miss = 18.0
half_damage = false
recovers = true

[gauge.hazard]
bad = 10.0
miss = 18.0
half_damage = false
recovers = false
"#;

/// Reads the file and sets the rule of this process. A missing file is written with the
/// defaults, a bad one is logged and the defaults are used.
pub fn load(paths: &AppPaths) {
    let path = paths.data_dir.join(FILE_NAME);
    let rule = read_or_create(&path).unwrap_or_else(|error| {
        tracing::warn!(
            path = %path.display(),
            error = %format!("{error:#}"),
            "could not load the Melodia rule; using the defaults"
        );
        MelodiaRule::default()
    });
    if set_melodia_rule(rule).is_err() {
        tracing::warn!("the Melodia rule was already in use; the file is ignored");
    }
}

fn read_or_create(path: &Path) -> anyhow::Result<MelodiaRule> {
    if !path.try_exists()? {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, DEFAULT_FILE)?;
    }
    parse(&std::fs::read_to_string(path)?)
}

fn parse(text: &str) -> anyhow::Result<MelodiaRule> {
    let rule: MelodiaRule = toml::from_str(text)?;
    rule.validate().map_err(anyhow::Error::msg)?;
    Ok(rule)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_melodia_rule_file_round_trips() {
        assert_eq!(parse(DEFAULT_FILE).unwrap(), MelodiaRule::default());
        let mut rule = MelodiaRule { long_note_end_grace_ms: 150, ..Default::default() };
        rule.gauge.easy.bad = 2.0;
        assert_eq!(parse(&toml::to_string(&rule).unwrap()).unwrap(), rule);
        // A missing value keeps its default.
        assert_eq!(parse("bad_ms = 200").unwrap().great_ms, 80);
    }

    #[test]
    fn a_bad_melodia_rule_file_is_refused() {
        assert!(parse("cool_ms = 90").is_err());
        assert!(parse("cool_scor = 300").is_err());
        assert!(parse("cool_ms = ").is_err());
    }
}
