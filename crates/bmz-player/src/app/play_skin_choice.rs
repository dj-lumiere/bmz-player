//! The play skin chooser of the select screen. It changes the same `skin.play*` slot as the skin
//! settings, so the choice is kept per key mode and the next play loads it.

use bmz_render::scene::PlaySkinChoiceSnapshot;

use super::*;
use crate::ui::{SkinSlot, skin_history_path, skin_slot_path, slot_candidates, switch_skin_slot};

#[derive(Default)]
pub(super) struct PlaySkinChoiceCache {
    /// What the snapshot was read for: the slot, its path and whether the catalog was ready.
    source: Option<(SkinSlot, String, bool)>,
    snapshot: Arc<PlaySkinChoiceSnapshot>,
}

impl PlaySkinChoiceCache {
    pub(super) fn snapshot(&self) -> Arc<PlaySkinChoiceSnapshot> {
        Arc::clone(&self.snapshot)
    }
}

/// The slot the next play of `key_mode` reads, as `play_skin_selection_for_session` picks it.
fn play_skin_slot(skin: &SkinConfig, key_mode: KeyMode, session_mode: SessionMode) -> SkinSlot {
    let battle = session_mode.uses_battle_skin();
    match key_mode {
        KeyMode::K4 => SkinSlot::Play4,
        KeyMode::K5 if battle && !skin.battle5.trim().is_empty() => SkinSlot::Battle5,
        KeyMode::K5 => SkinSlot::Play5,
        KeyMode::K6 => SkinSlot::Play6,
        KeyMode::K7 if battle && !skin.battle7.trim().is_empty() => SkinSlot::Battle7,
        KeyMode::K7 => SkinSlot::Play7,
        KeyMode::K8 => SkinSlot::Play8,
        KeyMode::K9 => SkinSlot::Play9,
        KeyMode::K10 => SkinSlot::Play10,
        KeyMode::K14 => SkinSlot::Play14,
        KeyMode::K24 if battle => SkinSlot::Battle24,
        KeyMode::K24 => SkinSlot::Play24,
        KeyMode::K48 => SkinSlot::Play48,
    }
}

/// The path the slot loads: the configured one, or the bundled default when it is empty.
fn current_play_skin_path(
    app_paths: &crate::paths::AppPaths,
    skin: &SkinConfig,
    slot: SkinSlot,
    key_mode: KeyMode,
    session_mode: SessionMode,
) -> String {
    let path = skin_slot_path(skin, slot).trim();
    if path.is_empty() {
        crate::skin_loader::default_session_skin_path(app_paths, key_mode, session_mode)
            .to_string_lossy()
            .into_owned()
    } else {
        path.to_string()
    }
}

fn play_skin_position(
    app_paths: &crate::paths::AppPaths,
    skin: &SkinConfig,
    candidates: &[SkinCandidate],
    current: &str,
) -> Option<usize> {
    let current = skin_history_path(app_paths, skin, current);
    candidates
        .iter()
        .position(|candidate| skin_history_path(app_paths, skin, &candidate.path) == current)
}

/// Moves the slot to the next or previous listed skin, wrapping around. The options of each skin
/// are kept as the skin settings keep them. False when there is nothing to change.
fn cycle_play_skin(
    app_paths: &crate::paths::AppPaths,
    skin: &mut SkinConfig,
    catalog: &SkinCatalog,
    key_mode: KeyMode,
    session_mode: SessionMode,
    forward: bool,
) -> bool {
    let slot = play_skin_slot(skin, key_mode, session_mode);
    let candidates = slot_candidates(catalog, slot);
    let count = candidates.len();
    if count == 0 {
        return false;
    }
    let current = current_play_skin_path(app_paths, skin, slot, key_mode, session_mode);
    let next = match play_skin_position(app_paths, skin, candidates, &current) {
        Some(_) if count == 1 => return false,
        Some(index) if forward => (index + 1) % count,
        Some(index) => (index + count - 1) % count,
        None if forward => 0,
        None => count - 1,
    };
    switch_skin_slot(skin, slot, app_paths, candidates[next].path.clone())
}

/// Name, author and preview image of one skin file. A skin that cannot be read keeps its file name.
fn play_skin_header(
    app_paths: &crate::paths::AppPaths,
    skin: &SkinConfig,
    path: &str,
) -> (String, String, String) {
    let file_name = Path::new(path).file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let Ok(context) =
        app_paths.resolve_path_ref(path).and_then(|path| app_paths.skin_path_context(skin, &path))
    else {
        return (file_name, String::new(), String::new());
    };
    let header = if is_lr2_skin_path(context.entry_file()) {
        bmz_skin::load_lr2_csv_skin_info_with_context(&context)
            .map(|info| (info.name, info.author, info.thumbnail))
    } else {
        read_skin_header_document_with_context(&context)
            .map(|document| (document.name, document.author, document.preview))
    };
    let (name, author, declared) = header.unwrap_or_default();
    let name = if name.trim().is_empty() { file_name } else { name };
    (name, author, play_skin_preview_file(&context, &declared))
}

/// The declared preview image, else `preview.png` or `thumbnail.png` beside the skin file.
fn play_skin_preview_file(context: &bmz_skin::SkinPathContext, declared: &str) -> String {
    let Some(folder) = context.entry_file().parent() else {
        return String::new();
    };
    let declared = declared.trim().replace('\\', "/");
    // LR2 writes paths from its own folder, so the file name is also looked up beside the skin.
    let declared_name = declared.rsplit('/').next().unwrap_or_default();
    [declared.as_str(), declared_name, "preview.png", "thumbnail.png"]
        .into_iter()
        .filter(|name| !name.is_empty())
        .find_map(|name| {
            let requested = folder.join(name);
            context.resolve_optional_asset(&requested.to_string_lossy()).ok().flatten()
        })
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl WinitApp {
    fn selected_play_skin_session(&self) -> SessionMode {
        if self.select.ir_battle.active { SessionMode::GBattle } else { self.select.session_mode }
    }

    /// Reads the skin again only when the slot or its path changed.
    pub(super) fn sync_play_skin_choice(&mut self) {
        let session_mode = self.selected_play_skin_session();
        let target = self.selected_play_config_key_mode().map(|key_mode| {
            (key_mode, play_skin_slot(&self.boot.profile_config.skin, key_mode, session_mode))
        });
        let Some((key_mode, slot)) = target else {
            self.skin.play_skin_choice = PlaySkinChoiceCache::default();
            self.sync_select_meta_image_texture(SelectMetaImageSlot::PlaySkin);
            return;
        };
        let skin = &self.boot.profile_config.skin;
        let catalog = self.skin.skin_catalog.try_get();
        let path = skin_slot_path(skin, slot);
        let cached = self.skin.play_skin_choice.source.as_ref().is_some_and(|source| {
            source.0 == slot && source.1 == path && source.2 == catalog.is_some()
        });
        if !cached {
            let app_paths = &self.boot.app_paths;
            let current = current_play_skin_path(app_paths, skin, slot, key_mode, session_mode);
            let candidates = catalog.map_or(&[][..], |catalog| slot_candidates(catalog, slot));
            let (name, author, preview_path) = play_skin_header(app_paths, skin, &current);
            let snapshot = PlaySkinChoiceSnapshot {
                name,
                author,
                preview_path,
                index: play_skin_position(app_paths, skin, candidates, &current)
                    .map_or(0, |index| index as u32 + 1),
                count: candidates.len() as u32,
            };
            self.skin.play_skin_choice = PlaySkinChoiceCache {
                source: Some((slot, path.to_string(), catalog.is_some())),
                snapshot: Arc::new(snapshot),
            };
        }
        self.sync_select_meta_image_texture(SelectMetaImageSlot::PlaySkin);
    }

    pub(super) fn play_skin_preview_cache_key(&self) -> Option<String> {
        let path = Path::new(&self.skin.play_skin_choice.snapshot.preview_path);
        let folder = path.parent()?.to_str()?;
        let file = path.file_name()?.to_str()?;
        Some(crate::chart_asset::asset_cache_key_with_stamp(folder, file, None))
    }

    /// Skin event 40600: the next or previous play skin for the selected chart's key mode.
    pub(super) fn change_play_skin(&mut self, forward: bool) {
        let session_mode = self.selected_play_skin_session();
        let Some(key_mode) = self.selected_play_config_key_mode() else {
            return;
        };
        let catalog = self.skin.skin_catalog.get();
        if !cycle_play_skin(
            &self.boot.app_paths,
            &mut self.boot.profile_config.skin,
            catalog,
            key_mode,
            session_mode,
            forward,
        ) {
            return;
        }
        self.boot.profile_config.updated_at = now_unix_seconds();
        self.invalidate_play_preload();
        if !self.viewer_mode || self.viewer_resident {
            self.queue_profile_config_save("play skin changed");
        }
        self.play_system_sound(crate::system_sound::SoundType::OptionChange);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::AppPaths;

    fn setup() -> (tempfile::TempDir, AppPaths, SkinCatalog) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("app");
        let paths = AppPaths::from_dirs(
            root.join("resources"),
            root.join("data"),
            root.join("cache"),
            root.join("logs"),
        );
        let skins = paths.data_dir.join("skins");
        for (folder, name, skin_type) in
            [("a", "Alpha", 0), ("b", "Beta", 0), ("c", "Gamma", 0), ("d", "Delta", 2)]
        {
            std::fs::create_dir_all(skins.join(folder)).unwrap();
            std::fs::write(
                skins.join(folder).join("play.json"),
                format!(r#"{{"type":{skin_type},"name":"{name}","author":"me"}}"#),
            )
            .unwrap();
        }
        let catalog = scan_skin_catalog(&paths);
        (temp, paths, catalog)
    }

    #[test]
    fn each_key_mode_lists_its_own_play_skins() {
        let (_temp, _paths, catalog) = setup();
        let skin = SkinConfig::default();
        let names = |key_mode| {
            let slot = play_skin_slot(&skin, key_mode, SessionMode::Normal);
            slot_candidates(&catalog, slot)
                .iter()
                .map(|candidate| candidate.name.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(KeyMode::K7), ["Alpha", "Beta", "Gamma"]);
        assert_eq!(names(KeyMode::K14), ["Delta"]);
        assert!(names(KeyMode::K9).is_empty());
    }

    #[test]
    fn cycling_wraps_and_saves_into_the_slot_of_the_key_mode() {
        let (_temp, paths, catalog) = setup();
        let mut skin = SkinConfig::default();
        let cycle = |skin: &mut SkinConfig, key_mode, forward| {
            cycle_play_skin(&paths, skin, &catalog, key_mode, SessionMode::Normal, forward)
        };

        assert!(cycle(&mut skin, KeyMode::K7, false));
        assert_eq!(skin.play7, "data:skins/c/play.json");
        assert!(cycle(&mut skin, KeyMode::K7, true));
        assert_eq!(skin.play7, "data:skins/a/play.json");
        assert!(cycle(&mut skin, KeyMode::K7, true));
        assert_eq!(skin.play7, "data:skins/b/play.json");
        assert!(skin.play14.is_empty());

        assert!(cycle(&mut skin, KeyMode::K14, true));
        assert_eq!(skin.play14, "data:skins/d/play.json");
        assert!(!cycle(&mut skin, KeyMode::K14, true));
        assert!(!cycle(&mut skin, KeyMode::K9, true));
        assert_eq!(skin.play7, "data:skins/b/play.json");

        let saved: SkinConfig = toml::from_str(&toml::to_string(&skin).unwrap()).unwrap();
        assert_eq!((saved.play7, saved.play14), (skin.play7, skin.play14));
    }

    #[test]
    fn header_shows_name_author_and_preview_beside_the_skin() {
        let (_temp, paths, _catalog) = setup();
        let skin = SkinConfig::default();
        let folder = paths.data_dir.join("skins/a");
        let header = || play_skin_header(&paths, &skin, "data:skins/a/play.json");
        assert_eq!(header(), ("Alpha".into(), "me".into(), String::new()));

        std::fs::write(folder.join("thumbnail.png"), b"x").unwrap();
        assert!(header().2.ends_with("thumbnail.png"));
        std::fs::write(folder.join("preview.png"), b"x").unwrap();
        assert!(header().2.ends_with("preview.png"));
    }
}
