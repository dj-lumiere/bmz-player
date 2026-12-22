use super::*;
use crate::skin_hot_reload::{
    HotReloadScene, SkinFolderWatcher, WatchedSkin, reload_request_for_changes, skin_root_for,
    split_hot_reload,
};

/// Every configured skin slot with the reload flag it needs.
fn skin_slot_paths(skin: &SkinConfig) -> [(&str, SkinReloadRequest); 17] {
    let flag = |set: fn(&mut SkinReloadRequest)| {
        let mut request = SkinReloadRequest::default();
        set(&mut request);
        request
    };
    [
        (skin.select.as_str(), flag(|r| r.select = true)),
        (skin.decide.as_str(), flag(|r| r.decide = true)),
        (skin.result.as_str(), flag(|r| r.result = true)),
        (skin.course_result.as_str(), flag(|r| r.course_result = true)),
        (skin.play4.as_str(), flag(|r| r.play4 = true)),
        (skin.play5.as_str(), flag(|r| r.play5 = true)),
        (skin.play6.as_str(), flag(|r| r.play6 = true)),
        (skin.play7.as_str(), flag(|r| r.play7 = true)),
        (skin.play8.as_str(), flag(|r| r.play8 = true)),
        (skin.play9.as_str(), flag(|r| r.play9 = true)),
        (skin.play10.as_str(), flag(|r| r.play10 = true)),
        (skin.play14.as_str(), flag(|r| r.play14 = true)),
        (skin.play24.as_str(), flag(|r| r.play24 = true)),
        (skin.play48.as_str(), flag(|r| r.play48 = true)),
        (skin.battle5.as_str(), flag(|r| r.play5 = true)),
        (skin.battle7.as_str(), flag(|r| r.play7 = true)),
        (skin.battle24.as_str(), flag(|r| r.play24 = true)),
    ]
}

impl WinitApp {
    /// Keeps the watched folders in step with the skin settings, and reloads the
    /// skins whose files changed. A running play keeps its skin until it ends.
    pub(super) fn poll_skin_hot_reload(&mut self) {
        if self.viewer_mode {
            return;
        }
        self.update_watched_skin_folders();
        let changes =
            self.skin.hot_reload.watcher.as_ref().and_then(SkinFolderWatcher::take_changes);
        if let Some(changed) = changes {
            let request = reload_request_for_changes(&self.skin.hot_reload.skins, &changed);
            tracing::info!(?changed, ?request, "skin files changed on disk");
            // The menu shows the definitions of the edited files and its preview reloads.
            self.skin.skin_defs_cache.clear();
            self.skin.skin_header_checks.clear();
            if let Some(egui) = self.ui.egui.as_mut() {
                egui.skin_files_changed();
            }
            self.skin.hot_reload.deferred.union(request);
        }
        if !self.skin.hot_reload.deferred.any_reload() || self.renderer_recovery.pending() {
            return;
        }
        let scene = match self.current_scene_kind() {
            AppSceneKind::Play => HotReloadScene::Play,
            AppSceneKind::Decide => HotReloadScene::Decide,
            AppSceneKind::Select | AppSceneKind::Result => HotReloadScene::Idle,
        };
        let (now, later) = split_hot_reload(scene, self.skin.hot_reload.deferred);
        self.skin.hot_reload.deferred = later;
        if !now.any_reload() {
            return;
        }
        // Lua documents are evaluated again so edited modules are read anew.
        // Images and fonts are cached by file time and size, so changed ones reload.
        self.skin.skin_pipeline.document_cache = Default::default();
        let kinds = &mut self.skin.hot_reload.awaiting_result;
        kinds.clear();
        if now.select {
            kinds.push(SkinKind::Select);
        }
        if now.decide {
            kinds.push(SkinKind::Decide);
        }
        if now.result || now.course_result {
            kinds.push(SkinKind::Result);
        }
        let play = SkinReloadRequest {
            select: false,
            decide: false,
            result: false,
            course_result: false,
            ..now
        };
        if play.any_reload() && self.skin.last_play_skin_signature.is_some() {
            kinds.push(SkinKind::Play);
        }
        tracing::info!(request = ?now, "reloading skins after a file change");
        self.reload_skins(now);
        self.request_redraw();
    }

    fn update_watched_skin_folders(&mut self) {
        let skin = &self.boot.profile_config.skin;
        let slots = skin_slot_paths(skin);
        let hot = &mut self.skin.hot_reload;
        let unchanged = hot.watched_paths.len() == slots.len()
            && hot.watched_paths.iter().zip(&slots).all(|(old, (path, _))| old == path);
        if unchanged && hot.watcher.is_some() {
            return;
        }
        if hot.watcher.is_none() {
            let proxy = self.event_proxy.clone();
            hot.watcher = SkinFolderWatcher::spawn(move || {
                let _ = proxy.send_event(AppUserEvent::SkinFilesChanged);
            });
        }
        let libraries = self.boot.app_paths.skin_library_roots();
        let default_root = crate::skin_loader::default_skin_root_from_paths(&self.boot.app_paths);
        hot.skins = slots
            .iter()
            .map(|(path, reload)| {
                let path = path.trim();
                let root = if path.is_empty() {
                    default_root.clone()
                } else {
                    match self.boot.app_paths.resolve_path_ref(path) {
                        Ok(resolved) => skin_root_for(&resolved, &libraries),
                        Err(_) => default_root.clone(),
                    }
                };
                WatchedSkin { root, reload: *reload }
            })
            .collect();
        hot.watched_paths = slots.iter().map(|(path, _)| (*path).to_owned()).collect();
        let roots = hot.skins.iter().map(|skin| skin.root.clone()).collect();
        if let Some(watcher) = hot.watcher.as_mut() {
            watcher.set_roots(roots);
        }
    }

    /// Tells the player how a reload caused by a file change went.
    pub(super) fn report_skin_hot_reload(&mut self, kind: SkinKind, error: Option<&str>) {
        let kinds = &mut self.skin.hot_reload.awaiting_result;
        let Some(index) = kinds.iter().position(|awaiting| *awaiting == kind) else { return };
        kinds.swap_remove(index);
        let text = Localizer::new(self.boot.profile_config.ui.locale());
        let message = match error {
            Some(error) => {
                let first = error.lines().next().unwrap_or_default();
                let first: String = first.chars().take(160).collect();
                let mut args = FluentArgs::new();
                args.set("error", first);
                text.format("toast-skin-reload-failed", &args)
            }
            None => text.text("toast-skin-reloaded"),
        };
        self.show_left_overlay_toast(message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battle_slots_reload_the_play_skin_of_their_key_mode() {
        let skin = SkinConfig::default();
        let slots = skin_slot_paths(&skin);
        assert_eq!(slots[14].1, SkinReloadRequest { play5: true, ..Default::default() });
        assert_eq!(slots[15].1, SkinReloadRequest { play7: true, ..Default::default() });
        assert_eq!(slots[16].1, SkinReloadRequest { play24: true, ..Default::default() });
        let mut all = SkinReloadRequest::default();
        for (_, request) in slots {
            all.union(request);
        }
        assert!(all.select && all.decide && all.result && all.course_result && all.play48);
    }
}
