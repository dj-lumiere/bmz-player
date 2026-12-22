//! The live preview beside the skin settings: the edited skin screen rendered by
//! the real skin renderer on a worker thread, shown as an image.

use std::time::{Duration, Instant};

use crate::skin_loader::{SkinKind, play_skin_selection_for, play_skin_selection_for_session};
use crate::skin_preview::{
    PreviewScheduler, PreviewStep, SkinPreviewEvent, SkinPreviewRequest, SkinPreviewWorker,
};

use super::*;

/// The worker and its GPU device go away after the preview was hidden this long.
const IDLE_SHUTDOWN: Duration = Duration::from_secs(20);

#[derive(Default)]
pub(crate) struct SkinPreviewPane {
    worker: Option<SkinPreviewWorker>,
    scheduler: PreviewScheduler,
    texture: Option<egui::TextureHandle>,
    error: Option<String>,
    /// `None` follows the screen being edited.
    target: Option<SkinSlot>,
    /// Bumped when skin files change on disk.
    files_generation: u64,
    last_shown: Option<Instant>,
}

impl SkinPreviewPane {
    pub(crate) fn skin_files_changed(&mut self) {
        self.files_generation = self.files_generation.wrapping_add(1);
    }

    /// A recreated renderer has none of the old egui textures.
    pub(crate) fn forget_texture(&mut self) {
        self.texture = None;
    }

    /// Ends the worker when the menu closed or the preview was hidden for a while.
    pub(crate) fn shut_down_if_idle(&mut self, menu_open: bool, now: Instant) {
        if self.worker.is_none() {
            return;
        }
        let idle =
            self.last_shown.is_none_or(|at| now.saturating_duration_since(at) >= IDLE_SHUTDOWN);
        if !menu_open || idle {
            self.worker = None;
            self.scheduler.reset();
            tracing::debug!("skin preview worker stopped");
        }
    }

    /// The screen picker and the panel toggle, at the top of the skin page.
    fn controls(&mut self, ui: &mut egui::Ui, text: Localizer) {
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(tr!(text, "skin-preview-title")).strong());
            let selected = match self.target {
                None => tr!(text, "skin-preview-follow"),
                Some(slot) => skin_scene_label(slot, text),
            };
            egui::ComboBox::from_id_salt("skin_preview_target").selected_text(selected).show_ui(
                ui,
                |ui| {
                    ui.selectable_value(&mut self.target, None, tr!(text, "skin-preview-follow"));
                    ui.separator();
                    for slot in PREVIEW_SLOTS {
                        ui.selectable_value(
                            &mut self.target,
                            Some(slot),
                            skin_scene_label(slot, text),
                        );
                    }
                },
            );
            if ui.button(tr!(text, "skin-preview-hide")).clicked() {
                set_skin_panel_hidden(ui.ctx(), true);
            }
        });
        if let Some(error) = &self.error {
            let first = error.lines().next().unwrap_or_default();
            ui.add(
                egui::Label::new(
                    egui::RichText::new(tr!(text, "skin-preview-failed", "error" => first))
                        .color(ui.visuals().error_fg_color)
                        .small(),
                )
                .wrap(),
            )
            .on_hover_text(error.as_str());
        } else {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(tr!(text, "skin-preview-note")).small().weak(),
                )
                .wrap(),
            );
        }
    }

    /// Draws the previewed skin screen over the whole window, behind the menu.
    pub(in crate::ui) fn paint_fullscreen(
        &mut self,
        ctx: &egui::Context,
        skin: &SkinConfig,
        app_paths: &AppPaths,
        context: &SkinPreviewContext<'_>,
        text: Localizer,
    ) {
        let now = Instant::now();
        self.last_shown = Some(now);
        let screen = ctx.content_rect();
        let slot = self.target.unwrap_or_else(|| SkinEditorState::load(ctx).slot);
        let size = preview_render_size(screen.size() * ctx.pixels_per_point());
        let request = preview_request(skin, slot, context.player_name);
        let key =
            request.key(self.files_generation) ^ (u64::from(size[0]) << 32 | u64::from(size[1]));
        self.poll_events(ctx);
        if self.worker.is_none() {
            let repaint = ctx.clone();
            self.worker =
                SkinPreviewWorker::spawn(app_paths.clone(), context.font_coverage, move || {
                    repaint.request_repaint();
                });
            self.scheduler.reset();
        }
        self.scheduler.want(key, now);
        let wait = match self.scheduler.next(now) {
            PreviewStep::Load(key) => {
                self.error = None;
                if let Some(worker) = &self.worker {
                    worker.load(key, request, size);
                }
                crate::skin_preview::FRAME_INTERVAL
            }
            PreviewStep::Frame => {
                if let Some(worker) = &self.worker {
                    worker.frame();
                }
                crate::skin_preview::FRAME_INTERVAL
            }
            PreviewStep::Wait(wait) => wait,
        };
        ctx.request_repaint_after(wait);

        let painter = ctx.layer_painter(egui::LayerId::background());
        if let Some(texture) = &self.texture {
            painter.image(
                texture.id(),
                screen,
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        }
        if self.scheduler.is_loading() && self.error.is_none() {
            painter.text(
                screen.left_bottom() + egui::vec2(16.0, -16.0),
                egui::Align2::LEFT_BOTTOM,
                tr!(text, "skin-preview-loading"),
                egui::TextStyle::Body.resolve(&ctx.global_style()),
                egui::Color32::from_white_alpha(200),
            );
        }
    }

    fn poll_events(&mut self, ctx: &egui::Context) {
        while let Some(event) = self.worker.as_ref().and_then(SkinPreviewWorker::try_event) {
            match event {
                SkinPreviewEvent::Frame { size, rgba } => {
                    self.scheduler.frame_arrived();
                    if rgba.len() != size[0] * size[1] * 4 {
                        continue;
                    }
                    let image = egui::ColorImage::from_rgba_unmultiplied(size, &rgba);
                    match &mut self.texture {
                        Some(texture) => texture.set(image, egui::TextureOptions::LINEAR),
                        None => {
                            self.texture = Some(ctx.load_texture(
                                "bmz_skin_preview",
                                image,
                                egui::TextureOptions::LINEAR,
                            ));
                        }
                    }
                }
                SkinPreviewEvent::Failed { key, message } => {
                    self.scheduler.load_failed(key);
                    self.error = Some(message);
                }
            }
        }
    }
}

/// What the preview needs from the rest of the menu.
pub(in crate::ui) struct SkinPreviewContext<'a> {
    pub(in crate::ui) player_name: &'a str,
    pub(in crate::ui) font_coverage: bmz_render::FontCoverage,
}

const PREVIEW_SLOTS: [SkinSlot; 17] = [
    SkinSlot::Select,
    SkinSlot::Decide,
    SkinSlot::Play4,
    SkinSlot::Play5,
    SkinSlot::Play6,
    SkinSlot::Play7,
    SkinSlot::Play8,
    SkinSlot::Play9,
    SkinSlot::Play10,
    SkinSlot::Play14,
    SkinSlot::Play24,
    SkinSlot::Play48,
    SkinSlot::Battle5,
    SkinSlot::Battle7,
    SkinSlot::Battle24,
    SkinSlot::Result,
    SkinSlot::CourseResult,
];

/// The decode request of one skin slot with its current, possibly unsaved, values.
pub(in crate::ui) fn preview_request(
    skin: &SkinConfig,
    slot: SkinSlot,
    player_name: &str,
) -> SkinPreviewRequest {
    let play_mode = match slot {
        SkinSlot::Play4 => Some(KeyMode::K4),
        SkinSlot::Play5 | SkinSlot::Battle5 => Some(KeyMode::K5),
        SkinSlot::Play6 => Some(KeyMode::K6),
        SkinSlot::Play7 | SkinSlot::Battle7 => Some(KeyMode::K7),
        SkinSlot::Play8 => Some(KeyMode::K8),
        SkinSlot::Play9 => Some(KeyMode::K9),
        SkinSlot::Play10 => Some(KeyMode::K10),
        SkinSlot::Play14 => Some(KeyMode::K14),
        SkinSlot::Play24 | SkinSlot::Battle24 => Some(KeyMode::K24),
        SkinSlot::Play48 => Some(KeyMode::K48),
        _ => None,
    };
    let battle = matches!(slot, SkinSlot::Battle5 | SkinSlot::Battle7 | SkinSlot::Battle24);
    let request = |kind, key_mode, course, path: &str, options: &_, files: &_, offsets: &[_]| {
        SkinPreviewRequest {
            kind,
            key_mode,
            battle,
            course,
            path: path.to_owned(),
            options: std::collections::BTreeMap::clone(options),
            files: std::collections::BTreeMap::clone(files),
            offsets: offsets.to_vec(),
            access: skin.external_access.clone(),
            player_name: player_name.to_owned(),
        }
    };
    if let Some(key_mode) = play_mode {
        let selection = if battle {
            play_skin_selection_for_session(skin, key_mode, SessionMode::GBattle)
        } else {
            play_skin_selection_for(skin, key_mode)
        };
        return request(
            SkinKind::Play,
            key_mode,
            false,
            selection.path,
            selection.options,
            selection.files,
            selection.offsets,
        );
    }
    match slot {
        SkinSlot::Select => request(
            SkinKind::Select,
            KeyMode::K7,
            false,
            &skin.select,
            &skin.select_options,
            &skin.select_files,
            &skin.select_offsets,
        ),
        SkinSlot::Decide => request(
            SkinKind::Decide,
            KeyMode::K7,
            false,
            &skin.decide,
            &skin.decide_options,
            &skin.decide_files,
            &skin.decide_offsets,
        ),
        SkinSlot::CourseResult => request(
            SkinKind::Result,
            KeyMode::K7,
            true,
            &skin.course_result,
            &skin.course_result_options,
            &skin.course_result_files,
            &skin.course_result_offsets,
        ),
        _ => request(
            SkinKind::Result,
            KeyMode::K7,
            false,
            &skin.result,
            &skin.result_options,
            &skin.result_files,
            &skin.result_offsets,
        ),
    }
}

/// The skin page: the preview controls above the settings. The preview itself
/// fills the window behind the menu, see [`SkinPreviewPane::paint_fullscreen`].
#[allow(clippy::too_many_arguments)]
pub(in crate::ui) fn build_skin_page(
    ui: &mut egui::Ui,
    skin: &mut SkinConfig,
    skin_meta: &SkinConfigMeta,
    skin_catalog: &SkinCatalog,
    app_paths: &AppPaths,
    path_cache: &mut SkinUiPathCache,
    preview: &mut SkinPreviewPane,
    text: Localizer,
) -> SkinPanelActions {
    if SettingsNavigation::load(ui.ctx()).page == SettingsPage::Skin {
        preview.controls(ui, text);
        ui.separator();
    }
    build_skin_panel(ui, skin, skin_meta, skin_catalog, app_paths, path_cache, text)
}

/// Whether the menu panel is put away so the previewed screen shows unobstructed.
pub(in crate::ui) fn skin_panel_hidden(ctx: &egui::Context) -> bool {
    ctx.data(|data| data.get_temp(egui::Id::new("skin_panel_hidden"))).unwrap_or(false)
}

pub(in crate::ui) fn set_skin_panel_hidden(ctx: &egui::Context, hidden: bool) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::new("skin_panel_hidden"), hidden));
}

/// The size the preview renders at: the window's pixels, at most 1920x1080.
pub(in crate::ui) fn preview_render_size(window: egui::Vec2) -> [u32; 2] {
    let (width, height) = (window.x.max(16.0), window.y.max(16.0));
    let scale = (1920.0 / width).min(1080.0 / height).min(1.0);
    [((width * scale).round() as u32).max(16), ((height * scale).round() as u32).max(16)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preview_renders_at_the_window_size_up_to_full_hd() {
        assert_eq!(preview_render_size(egui::vec2(1280.0, 720.0)), [1280, 720]);
        assert_eq!(preview_render_size(egui::vec2(3840.0, 2160.0)), [1920, 1080]);
        assert_eq!(preview_render_size(egui::vec2(2560.0, 1080.0)), [1920, 810]);
    }

    #[test]
    fn the_panel_toggle_is_remembered() {
        let ctx = egui::Context::default();
        assert!(!skin_panel_hidden(&ctx));
        set_skin_panel_hidden(&ctx, true);
        assert!(skin_panel_hidden(&ctx));
    }

    #[test]
    fn the_preview_request_follows_the_slot_and_its_unsaved_values() {
        let mut skin = SkinConfig {
            select: "data:skins/a/select.luaskin".into(),
            play7: "data:skins/a/play7.luaskin".into(),
            battle7: "data:skins/b/battle.luaskin".into(),
            ..Default::default()
        };
        skin.play7_options.insert("Gear".into(), "Left".into());
        let select = preview_request(&skin, SkinSlot::Select, "P");
        assert_eq!(select.kind, SkinKind::Select);
        assert_eq!(select.path, skin.select);
        let play = preview_request(&skin, SkinSlot::Play7, "P");
        assert_eq!((play.kind, play.key_mode, play.battle), (SkinKind::Play, KeyMode::K7, false));
        assert_eq!(play.options["Gear"], "Left");
        let before = play.key(0);
        skin.play7_options.insert("Gear".into(), "Right".into());
        assert_ne!(preview_request(&skin, SkinSlot::Play7, "P").key(0), before);
        let battle = preview_request(&skin, SkinSlot::Battle7, "P");
        assert!(battle.battle);
        assert_eq!(battle.path, skin.battle7);
        let course = preview_request(&skin, SkinSlot::CourseResult, "P");
        assert!(course.course && course.kind == SkinKind::Result);
    }
}

/// Renders the BMZ menu with the live skin preview to PNG files, through the
/// game's own renderer. Needs a GPU adapter and a skin folder to show.
#[cfg(test)]
mod screenshot_tests {
    use super::*;
    use bmz_render::renderer::{Renderer, SurfaceSize};

    fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap().flatten() {
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_dir(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }

    #[test]
    #[ignore = "requires a GPU adapter and BMZ_PREVIEW_SKIN; writes menu screenshots"]
    fn bmz_menu_screenshots() {
        let Some(source) = std::env::var_os("BMZ_PREVIEW_SKIN").map(std::path::PathBuf::from)
        else {
            return;
        };
        let output = std::env::var_os("BMZ_MENU_SHOT_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        std::fs::create_dir_all(&output).unwrap();
        let root = tempfile::tempdir().unwrap();
        let name = source.file_name().unwrap().to_string_lossy().into_owned();
        copy_dir(&source, &root.path().join("data/skins").join(&name));
        let resources = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data");
        let paths = AppPaths::from_dirs(
            std::fs::canonicalize(resources).unwrap(),
            root.path().join("data"),
            root.path().join("cache"),
            root.path().join("logs"),
        );
        let (width, height) = (1600u32, 900u32);
        let text = Localizer::new(AppLocale::Ko);
        let ctx = egui::Context::default();
        super::super::runtime::install_cjk_fonts(
            &ctx,
            bmz_render::FontCoverage::Korean,
            &[paths.bundled_noto_cjk_font_root()],
        );
        super::super::theme::apply_social_theme(&ctx);
        let mut renderer = Renderer::default();
        renderer.set_default_font_search_paths(vec![paths.bundled_noto_cjk_font_root()]);
        renderer.attach_offscreen(SurfaceSize { width, height }).unwrap();
        crate::skin_loader::load_default_skin_into_renderer_from_paths(&mut renderer, &paths)
            .unwrap();

        let skin_ref = |file: &str| format!("data:skins/{name}/lua/{file}");
        let mut skin = SkinConfig {
            select: skin_ref("select.luaskin"),
            decide: skin_ref("decide.luaskin"),
            result: skin_ref("result.luaskin"),
            play7: skin_ref("play_7.luaskin"),
            ..Default::default()
        };
        let mut preview = SkinPreviewPane::default();
        let mut path_cache = SkinUiPathCache::default();
        let catalog = SkinCatalog::default();
        let meta = SkinConfigMeta::default();
        let mut trainer = RandomTrainerState::default();
        let presets = vec![crate::config::profile_config::ArrangePreset {
            name: "Daily".into(),
            arrange: RandomOptionConfig::Random,
            arrange_2p: RandomOptionConfig::Off,
            double_option: DoubleOptionConfig::Off,
        }];
        let history = PlayHistory::default();

        let mut shot = |page: SettingsPage, slot: SkinSlot, file: &str, hidden: bool| {
            let wait_preview = page == SettingsPage::Skin;
            set_skin_panel_hidden(&ctx, hidden);
            SettingsNavigation::select(&ctx, page);
            SkinEditorState { slot, ..Default::default() }.store(&ctx);
            let started = std::time::Instant::now();
            let mut settled = 0;
            loop {
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width as f32, height as f32),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        build_menu_window(ui.ctx(), &mut true, "Lumi", text, false, |ui, page| {
                            match page {
                                SettingsPage::Skin => {
                                    build_skin_page(
                                        ui,
                                        &mut skin,
                                        &meta,
                                        &catalog,
                                        &paths,
                                        &mut path_cache,
                                        &mut preview,
                                        text,
                                    );
                                }
                                SettingsPage::RandomTrainer => {
                                    build_random_trainer_page(ui, &mut trainer, text)
                                }
                                _ => {
                                    let mut scene = EguiSceneActions::default();
                                    build_arrange_preset_section(ui, &presets, &mut scene, text);
                                    build_play_history_section(ui, &history, true, text);
                                }
                            }
                        });
                        if page == SettingsPage::Skin {
                            preview.paint_fullscreen(
                                ui.ctx(),
                                &skin,
                                &paths,
                                &SkinPreviewContext {
                                    player_name: "Lumi",
                                    font_coverage: bmz_render::FontCoverage::Korean,
                                },
                                text,
                            );
                        }
                    },
                );
                let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
                renderer.set_egui_frame(bmz_render::ui::EguiFrame {
                    primitives,
                    textures_delta: output.textures_delta,
                    pixels_per_point: output.pixels_per_point,
                });
                renderer.render_scene(bmz_render::sample::sample_select_scene()).unwrap();
                let ready = !wait_preview
                    || (preview.texture.is_some() && !preview.scheduler.is_loading())
                    || preview.error.is_some();
                if ready {
                    settled += 1;
                }
                if settled >= 6 || started.elapsed() > std::time::Duration::from_secs(90) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(60));
            }
            if let Some(error) = &preview.error {
                println!("preview error: {error}");
            }
            let rgba = renderer.read_offscreen_rgba().unwrap();
            let image = image::RgbaImage::from_raw(width, height, rgba).unwrap();
            image.save(output.join(file)).unwrap();
        };
        shot(SettingsPage::Skin, SkinSlot::Select, "menu-skin-select.png", false);
        shot(SettingsPage::Skin, SkinSlot::Select, "menu-skin-select-hidden.png", true);
        shot(SettingsPage::Skin, SkinSlot::Play7, "menu-skin-play7.png", false);
        shot(SettingsPage::Skin, SkinSlot::Play7, "menu-skin-play7-hidden.png", true);
        shot(SettingsPage::Skin, SkinSlot::Result, "menu-skin-result.png", false);
        shot(SettingsPage::Select, SkinSlot::Select, "menu-select-page.png", false);
        shot(SettingsPage::RandomTrainer, SkinSlot::Select, "menu-random-trainer.png", false);
        println!("BMZ menu screenshots: {}", output.display());
    }
}
