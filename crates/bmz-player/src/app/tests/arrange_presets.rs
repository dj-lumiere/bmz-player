use super::*;
use crate::config::profile_config::{MAX_ARRANGE_PRESETS};
use crate::select_options::{ArrangeOption, DoubleOption};

#[test]
fn a_preset_round_trips_through_the_profile_file() {
    let mut profile = ProfileConfig::new_default("p", "P", 1);
    let mut options = select_play_options_from_profile(&profile.play);
    options.arrange = ArrangeOption::Random;
    options.arrange_2p = ArrangeOption::Mirror;
    options.double_option = DoubleOption::Flip;
    let preset = arrange_preset_from_options("  ".to_string(), options);
    assert!(add_arrange_preset(&mut profile.arrange_presets, preset));
    rename_arrange_preset(&mut profile.arrange_presets, 0, "DP flip");
    rename_arrange_preset(&mut profile.arrange_presets, 0, " ");

    let text = toml::to_string(&profile).unwrap();
    let loaded: ProfileConfig = toml::from_str(&text).unwrap();
    assert_eq!(loaded.arrange_presets, profile.arrange_presets);
    assert_eq!(loaded.arrange_presets[0].name, "DP flip");
}

#[test]
fn a_profile_without_presets_loads_with_none() {
    let profile = ProfileConfig::new_default("p", "P", 1);
    let text = toml::to_string(&profile).unwrap();
    assert!(!text.contains("arrange_presets"));
    let loaded: ProfileConfig = toml::from_str(&text).unwrap();
    assert!(loaded.arrange_presets.is_empty());
}

#[test]
fn applying_a_preset_sets_the_lane_options_and_the_list_holds_eight() {
    let mut profile = ProfileConfig::new_default("p", "P", 1);
    let start = select_play_options_from_profile(&profile.play);
    let mut saved = start;
    saved.arrange = ArrangeOption::SRandom;
    saved.arrange_2p = ArrangeOption::RRandom;
    saved.double_option = DoubleOption::Battle;
    let preset = arrange_preset_from_options("a".to_string(), saved);
    profile.play.assist.auto_scratch = true;

    let applied = apply_arrange_preset(&mut profile, start, &preset);
    assert_eq!(applied.arrange, ArrangeOption::SRandom);
    assert_eq!(applied.arrange_2p, ArrangeOption::RRandom);
    // BATTLE follows the auto scratch setting, as the normal controls do.
    assert_eq!(applied.double_option, DoubleOption::BattleAutoScratch);
    let from_profile = select_play_options_from_profile(&profile.play);
    assert_eq!(from_profile.arrange, applied.arrange);
    assert_eq!(from_profile.arrange_2p, applied.arrange_2p);
    assert_eq!(from_profile.double_option, applied.double_option);

    let mut presets = Vec::new();
    for _ in 0..MAX_ARRANGE_PRESETS {
        assert!(add_arrange_preset(&mut presets, preset.clone()));
    }
    assert!(!add_arrange_preset(&mut presets, preset));
}
