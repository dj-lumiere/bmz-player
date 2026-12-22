//! The live preview beside the skin settings: the edited skin screen rendered by
//! the real skin renderer on a worker thread, shown as an image.

use std::time::{Duration, Instant};

use crate::skin_loader::{SkinKind, play_skin_selection_for, play_skin_selection_for_session};
use crate::skin_preview::{
    PREVIEW_SIZE, PreviewScheduler, PreviewStep, SkinPreviewEvent, SkinPreviewRequest,
    SkinPreviewWorker,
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

    fn show(
        &mut self,
        ui: &mut egui::Ui,
        skin: &SkinConfig,
        edited: SkinSlot,
        app_paths: &AppPaths,
        context: &SkinPreviewContext<'_>,
        text: Localizer,
    ) {
        let now = Instant::now();
        self.last_shown = Some(now);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(tr!(text, "skin-preview-title")).strong().size(15.0));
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
        });
        let slot = self.target.unwrap_or(edited);
        let request = preview_request(skin, slot, context.player_name);
        let key = request.key(self.files_generation);
        self.poll_events(ui.ctx());
        if self.worker.is_none() {
            let ctx = ui.ctx().clone();
            self.worker =
                SkinPreviewWorker::spawn(app_paths.clone(), context.font_coverage, move || {
                    ctx.request_repaint();
                });
            self.scheduler.reset();
        }
        self.scheduler.want(key, now);
        let wait = match self.scheduler.next(now) {
            PreviewStep::Load(key) => {
                self.error = None;
                if let Some(worker) = &self.worker {
                    worker.load(key, request);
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
        ui.ctx().request_repaint_after(wait);

        let width = ui.available_width().max(120.0);
        let size = egui::vec2(width, width * PREVIEW_SIZE[1] as f32 / PREVIEW_SIZE[0] as f32);
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let radius = 12.0;
        ui.painter().rect_filled(rect, radius, egui::Color32::from_rgb(8, 6, 18));
        if let Some(texture) = &self.texture {
            egui::Image::new(texture).corner_radius(radius).paint_at(ui, rect);
        }
        ui.painter().rect_stroke(
            rect,
            radius,
            egui::Stroke::new(1.0_f32, ui.visuals().widgets.noninteractive.bg_stroke.color),
            egui::StrokeKind::Inside,
        );
        if self.scheduler.is_loading() && self.error.is_none() {
            let spinner = egui::Rect::from_center_size(rect.center(), egui::vec2(28.0, 28.0));
            ui.put(spinner, egui::Spinner::new().size(28.0));
            if self.texture.is_none() {
                ui.painter().text(
                    rect.center() + egui::vec2(0.0, 30.0),
                    egui::Align2::CENTER_TOP,
                    tr!(text, "skin-preview-loading"),
                    egui::TextStyle::Small.resolve(ui.style()),
                    ui.visuals().weak_text_color(),
                );
            }
        }
        ui.add_space(4.0);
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

/// The skin page: settings on the left and the live preview on the right, or the
/// preview folded above the settings when the window is narrow.
#[allow(clippy::too_many_arguments)]
pub(in crate::ui) fn build_skin_page(
    ui: &mut egui::Ui,
    skin: &mut SkinConfig,
    skin_meta: &SkinConfigMeta,
    skin_catalog: &SkinCatalog,
    app_paths: &AppPaths,
    path_cache: &mut SkinUiPathCache,
    preview: &mut SkinPreviewPane,
    context: SkinPreviewContext<'_>,
    text: Localizer,
) -> SkinPanelActions {
    if SettingsNavigation::load(ui.ctx()).page != SettingsPage::Skin {
        return build_skin_panel(ui, skin, skin_meta, skin_catalog, app_paths, path_cache, text);
    }
    let height = ui.available_height();
    let wide = ui.available_width() >= 700.0 && height >= 380.0 && height.is_finite();
    if !wide {
        egui::CollapsingHeader::new(tr!(text, "skin-preview-show"))
            .id_salt("skin_preview_compact")
            .default_open(false)
            .show(ui, |ui| {
                let edited = SkinEditorState::load(ui.ctx()).slot;
                preview.show(ui, skin, edited, app_paths, &context, text);
            });
        return build_skin_panel(ui, skin, skin_meta, skin_catalog, app_paths, path_cache, text);
    }
    let gap = 14.0;
    let preview_width = (ui.available_width() * 0.42).clamp(300.0, 620.0);
    let settings_width = ui.available_width() - preview_width - gap;
    let mut actions = None;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        ui.allocate_ui_with_layout(
            egui::vec2(settings_width, height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_max_width(settings_width);
                actions = Some(build_skin_panel(
                    ui,
                    skin,
                    skin_meta,
                    skin_catalog,
                    app_paths,
                    path_cache,
                    text,
                ));
            },
        );
        ui.allocate_ui_with_layout(
            egui::vec2(preview_width, height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_max_width(preview_width);
                // The edited slot is read after the settings ran, so a new choice shows at once.
                let edited = SkinEditorState::load(ui.ctx()).slot;
                preview.show(ui, skin, edited, app_paths, &context, text);
            },
        );
    });
    actions.unwrap_or(SkinPanelActions { save: false, reset: false, reload: Default::default() })
}

#[cfg(test)]
mod tests {
    use super::*;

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

        let mut shot = |page: SettingsPage, slot: SkinSlot, file: &str, wait_preview: bool| {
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
                                        SkinPreviewContext {
                                            player_name: "Lumi",
                                            font_coverage: bmz_render::FontCoverage::Korean,
                                        },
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
        shot(SettingsPage::Skin, SkinSlot::Select, "menu-skin-select.png", true);
        shot(SettingsPage::Skin, SkinSlot::Play7, "menu-skin-play7.png", true);
        shot(SettingsPage::Skin, SkinSlot::Result, "menu-skin-result.png", true);
        shot(SettingsPage::Select, SkinSlot::Select, "menu-select-page.png", false);
        shot(SettingsPage::RandomTrainer, SkinSlot::Select, "menu-random-trainer.png", false);
        println!("BMZ menu screenshots: {}", output.display());
    }
}
