//! The saved combinations of lane options, on the select page of the BMZ menu.

use super::*;
use crate::config::profile_config::{ArrangePreset, MAX_ARRANGE_PRESETS};

/// What a button of the preset list asks the app to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArrangePresetAction {
    /// Saves the lane options in use now under this name.
    Save(String),
    Apply(usize),
    Rename(usize, String),
    Delete(usize),
}

pub(super) fn build_arrange_preset_section(
    ui: &mut egui::Ui,
    presets: &[ArrangePreset],
    scene: &mut EguiSceneActions,
    text: Localizer,
) {
    SettingsSection::new(SettingsPage::Select, tr!(text, "preset-title"))
        .scope(tr!(text, "settings-scope-profile"))
        .id_salt("select_arrange_presets")
        .show(ui, |ui| {
            ui.small(tr!(text, "preset-help"));
            for (index, preset) in presets.iter().enumerate() {
                // The name is edited in place and stored when the field loses focus.
                let id = ui.make_persistent_id(("arrange_preset_name", index, &preset.name));
                let mut name = ui
                    .data_mut(|data| data.get_temp::<String>(id))
                    .unwrap_or_else(|| preset.name.clone());
                ui.horizontal_wrapped(|ui| {
                    let edit =
                        ui.add(egui::TextEdit::singleline(&mut name).desired_width(140.0));
                    if edit.lost_focus() && name != preset.name {
                        scene.arrange_preset =
                            Some(ArrangePresetAction::Rename(index, name.clone()));
                    }
                    ui.label(preset_summary(preset));
                    if ui.button(tr!(text, "preset-apply")).clicked() {
                        scene.arrange_preset = Some(ArrangePresetAction::Apply(index));
                    }
                    if ui.small_button(tr!(text, "preset-delete")).clicked() {
                        scene.arrange_preset = Some(ArrangePresetAction::Delete(index));
                    }
                });
                ui.data_mut(|data| data.insert_temp(id, name));
            }
            let id = ui.make_persistent_id("arrange_preset_new_name");
            let mut name = ui.data_mut(|data| data.get_temp::<String>(id)).unwrap_or_default();
            let full = presets.len() >= MAX_ARRANGE_PRESETS;
            ui.add_enabled_ui(!full, |ui| {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut name)
                            .hint_text(text.text("preset-name-hint"))
                            .desired_width(140.0),
                    );
                    if ui.button(tr!(text, "preset-save")).clicked() {
                        scene.arrange_preset =
                            Some(ArrangePresetAction::Save(std::mem::take(&mut name)));
                    }
                });
            });
            ui.data_mut(|data| data.insert_temp(id, name));
            if full {
                ui.small(tr!(text, "preset-full"));
            }
        });
}

/// The options of a preset, in the words the game screens use.
fn preset_summary(preset: &ArrangePreset) -> String {
    use crate::config::profile_config::{DoubleOptionConfig, RandomOptionConfig};
    let arrange = |option: RandomOptionConfig| match option {
        RandomOptionConfig::Off => "OFF",
        RandomOptionConfig::Mirror => "MIRROR",
        RandomOptionConfig::Random => "RANDOM",
        RandomOptionConfig::RRandom => "R-RANDOM",
        RandomOptionConfig::SRandom => "S-RANDOM",
        RandomOptionConfig::Spiral => "SPIRAL",
        RandomOptionConfig::HRandom => "H-RANDOM",
        RandomOptionConfig::AllScratch => "ALL-SCR",
        RandomOptionConfig::RandomEx => "RANDOM+",
        RandomOptionConfig::SRandomEx => "S-RANDOM+",
        RandomOptionConfig::FRandom => "F-RANDOM",
        RandomOptionConfig::MFRandom => "MF-RANDOM",
    };
    let double = match preset.double_option {
        DoubleOptionConfig::Off => "OFF",
        DoubleOptionConfig::Flip => "FLIP",
        DoubleOptionConfig::Battle => "BATTLE",
        DoubleOptionConfig::BattleAutoScratch => "BATTLE AS",
        DoubleOptionConfig::FullRandom => "FULL RANDOM",
        DoubleOptionConfig::FullSRandom => "FULL S-RANDOM",
        DoubleOptionConfig::FullRandomPlus => "FULL RANDOM+",
        DoubleOptionConfig::FullSRandomPlus => "FULL S-RANDOM+",
    };
    format!("1P {} / 2P {} / DP {double}", arrange(preset.arrange), arrange(preset.arrange_2p))
}
