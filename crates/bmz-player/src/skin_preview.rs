//! Offscreen preview of one skin screen for the skin settings of the BMZ menu.
//!
//! A worker thread owns its own offscreen renderer. It decodes the skin with the
//! settings being edited, renders sample scenes and sends the pixels back, so the
//! game's own renderer and skins are never touched.

use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use bmz_core::judge::{Judge, TimingSide};
use bmz_core::lane::KeyMode;
use bmz_core::time::TimeUs;
use bmz_render::renderer::{Renderer, SurfaceSize};
use bmz_render::scene::AppSceneSnapshot;
use bmz_render::skin::SkinManifest;
use bmz_render::skin_offset::SkinOffsetValues;
use bmz_render::snapshot::{
    DisplayJudgement, LongBodyState, NoteVisualKind, RenderSnapshot, VisibleBarLine,
    VisibleLongNote, VisibleNote,
};

use crate::config::profile_config::{SkinAccessGrant, SkinOffsetConfig};
use crate::paths::AppPaths;
use crate::select_options::SessionMode;
use crate::skin_loader::{self, SkinKind};

/// Animation rate of the preview, about 15 frames a second.
pub(crate) const FRAME_INTERVAL: Duration = Duration::from_millis(66);
/// Edits closer together than this decode the skin once.
pub(crate) const SETTLE: Duration = Duration::from_millis(150);

/// Which skin screen to preview, and the settings to preview it with.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SkinPreviewRequest {
    pub(crate) kind: SkinKind,
    pub(crate) key_mode: KeyMode,
    pub(crate) battle: bool,
    pub(crate) course: bool,
    /// Configured skin path; empty means the bundled default.
    pub(crate) path: String,
    pub(crate) options: BTreeMap<String, String>,
    pub(crate) files: BTreeMap<String, String>,
    pub(crate) offsets: Vec<SkinOffsetConfig>,
    pub(crate) access: BTreeMap<String, SkinAccessGrant>,
    pub(crate) player_name: String,
}

impl SkinPreviewRequest {
    /// Identity of what the preview shows. `files_generation` changes when skin
    /// files change on disk.
    pub(crate) fn key(&self, files_generation: u64) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        format!("{:?}{:?}", self.kind, self.key_mode).hash(&mut hasher);
        (self.battle, self.course).hash(&mut hasher);
        self.path.trim().hash(&mut hasher);
        self.options.hash(&mut hasher);
        self.files.hash(&mut hasher);
        format!("{:?}{:?}", self.offsets, self.access).hash(&mut hasher);
        self.player_name.hash(&mut hasher);
        files_generation.hash(&mut hasher);
        hasher.finish()
    }
}

/// What the preview pane asks of the worker next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PreviewStep {
    /// Decode the skin for this key and render a first frame.
    Load(u64),
    /// Render the next animation frame of the loaded skin.
    Frame,
    /// Nothing to do yet. Ask again after this long.
    Wait(Duration),
}

/// Decides when the preview decodes the skin again and when it renders a frame:
/// a decode only after the settings stopped changing, frames at a modest rate,
/// and never more than one frame in flight.
#[derive(Debug, Default)]
pub(crate) struct PreviewScheduler {
    wanted: Option<u64>,
    wanted_since: Option<Instant>,
    sent: Option<u64>,
    failed: Option<u64>,
    in_flight: bool,
    /// A decode was sent and its first frame has not arrived yet.
    first_pending: bool,
    last_frame: Option<Instant>,
}

impl PreviewScheduler {
    pub(crate) fn want(&mut self, key: u64, now: Instant) {
        if self.wanted != Some(key) {
            self.wanted = Some(key);
            self.wanted_since = Some(now);
        }
    }

    pub(crate) fn next(&mut self, now: Instant) -> PreviewStep {
        let Some(wanted) = self.wanted else { return PreviewStep::Wait(FRAME_INTERVAL) };
        if self.sent != Some(wanted) {
            let since = self.wanted_since.map_or(SETTLE, |at| now.saturating_duration_since(at));
            if since < SETTLE {
                return PreviewStep::Wait(SETTLE - since);
            }
            self.sent = Some(wanted);
            self.failed = None;
            self.in_flight = true;
            self.first_pending = true;
            self.last_frame = Some(now);
            return PreviewStep::Load(wanted);
        }
        if self.in_flight || self.failed == Some(wanted) {
            return PreviewStep::Wait(FRAME_INTERVAL);
        }
        let since = self.last_frame.map_or(FRAME_INTERVAL, |at| now.saturating_duration_since(at));
        if since < FRAME_INTERVAL {
            return PreviewStep::Wait(FRAME_INTERVAL - since);
        }
        self.in_flight = true;
        self.last_frame = Some(now);
        PreviewStep::Frame
    }

    /// A frame arrived from the worker.
    pub(crate) fn frame_arrived(&mut self) {
        self.in_flight = false;
        self.first_pending = false;
    }

    /// The worker could not show `key`. Frames stop until the settings change.
    pub(crate) fn load_failed(&mut self, key: u64) {
        self.in_flight = false;
        self.first_pending = false;
        if self.sent == Some(key) {
            self.failed = Some(key);
        }
    }

    /// The worker went away: the next request decodes again.
    pub(crate) fn reset(&mut self) {
        *self = Self { wanted: self.wanted, wanted_since: self.wanted_since, ..Self::default() };
    }

    /// The shown picture is older than the settings.
    pub(crate) fn is_loading(&self) -> bool {
        self.wanted.is_some() && (self.sent != self.wanted || self.first_pending)
    }
}

enum Command {
    Load(u64, Box<SkinPreviewRequest>, [u32; 2]),
    Frame,
}

pub(crate) enum SkinPreviewEvent {
    Frame { size: [usize; 2], rgba: Vec<u8> },
    Failed { key: u64, message: String },
}

/// Handle of the preview worker. Dropping it ends the thread and frees its GPU device.
pub(crate) struct SkinPreviewWorker {
    commands: mpsc::Sender<Command>,
    events: mpsc::Receiver<SkinPreviewEvent>,
}

impl SkinPreviewWorker {
    /// `wake` runs on the worker thread after each event, to repaint the menu.
    pub(crate) fn spawn(
        paths: AppPaths,
        font_coverage: bmz_render::FontCoverage,
        wake: impl Fn() + Send + 'static,
    ) -> Option<Self> {
        let (commands, command_rx) = mpsc::channel();
        let (event_tx, events) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("bmz-skin-preview".to_string())
            .spawn(move || run_worker(&paths, font_coverage, &command_rx, &event_tx, &wake));
        match spawned {
            Ok(_) => Some(Self { commands, events }),
            Err(error) => {
                tracing::warn!(%error, "could not start the skin preview worker");
                None
            }
        }
    }

    /// Loads the skin and renders it at `size` pixels from now on.
    pub(crate) fn load(&self, key: u64, request: SkinPreviewRequest, size: [u32; 2]) {
        let _ = self.commands.send(Command::Load(key, Box::new(request), size));
    }

    pub(crate) fn frame(&self) {
        let _ = self.commands.send(Command::Frame);
    }

    pub(crate) fn try_event(&self) -> Option<SkinPreviewEvent> {
        self.events.try_recv().ok()
    }
}

struct PreviewRenderer {
    renderer: Renderer,
    size: [u32; 2],
    manifest: SkinManifest,
    source_cache: skin_loader::SharedSkinSourceAssetCache,
    font_cache: skin_loader::SharedSkinFontCache,
}

struct ShownSkin {
    key: u64,
    kind: SkinKind,
    key_mode: KeyMode,
    offsets: SkinOffsetValues,
    size: [u32; 2],
    started: Instant,
}

fn run_worker(
    paths: &AppPaths,
    font_coverage: bmz_render::FontCoverage,
    commands: &mpsc::Receiver<Command>,
    events: &mpsc::Sender<SkinPreviewEvent>,
    wake: &dyn Fn(),
) {
    let mut renderer: Option<PreviewRenderer> = None;
    let mut shown: Option<ShownSkin> = None;
    while let Ok(first) = commands.recv() {
        // Only the newest load counts. Queued frames collapse into one.
        let mut load = None;
        let mut frame = false;
        for command in std::iter::once(first).chain(commands.try_iter()) {
            match command {
                Command::Load(key, request, size) => load = Some((key, request, size)),
                Command::Frame => frame = true,
            }
        }
        let mut event = None;
        if let Some((key, request, size)) = load {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                // A new size needs a new render target, so the renderer starts over.
                if renderer.as_ref().is_none_or(|target| target.size != size) {
                    renderer = None;
                    shown = None;
                    renderer = Some(create_renderer(paths, font_coverage, size)?);
                }
                let target = renderer.as_mut().expect("renderer was just created");
                load_skin(target, paths, &request)
            }))
            .unwrap_or_else(|_| Err(anyhow::anyhow!("the skin stopped with an internal error")));
            match result {
                Ok(()) => {
                    shown = Some(ShownSkin {
                        key,
                        kind: request.kind,
                        key_mode: request.key_mode,
                        offsets: crate::app::preview_skin_offsets(&request.offsets),
                        size,
                        started: Instant::now(),
                    });
                    frame = true;
                }
                Err(error) => {
                    tracing::debug!(error = %format!("{error:#}"), "skin preview load failed");
                    event = Some(SkinPreviewEvent::Failed { key, message: format!("{error:#}") });
                    frame = false;
                }
            }
        }
        if frame && let (Some(target), Some(skin)) = (renderer.as_mut(), shown.as_ref()) {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                render_frame(&mut target.renderer, skin)
            }))
            .unwrap_or_else(|_| Err(anyhow::anyhow!("the skin stopped with an internal error")));
            event = Some(match result {
                Ok(rgba) => SkinPreviewEvent::Frame { size: skin.size.map(|n| n as usize), rgba },
                Err(error) => {
                    let message = format!("{error:#}");
                    // A panic or device error can leave the renderer unusable.
                    renderer = None;
                    let key = skin.key;
                    shown = None;
                    SkinPreviewEvent::Failed { key, message }
                }
            });
        }
        if let Some(event) = event {
            if events.send(event).is_err() {
                return;
            }
            wake();
        }
    }
}

fn create_renderer(
    paths: &AppPaths,
    font_coverage: bmz_render::FontCoverage,
    size: [u32; 2],
) -> anyhow::Result<PreviewRenderer> {
    let mut renderer = Renderer::default();
    renderer.set_default_font_search_paths(vec![paths.bundled_noto_cjk_font_root()]);
    renderer.set_default_font_coverage(font_coverage);
    renderer.attach_offscreen(SurfaceSize { width: size[0], height: size[1] })?;
    let manifest = skin_loader::load_default_skin_into_renderer_from_paths(&mut renderer, paths)?;
    Ok(PreviewRenderer {
        renderer,
        size,
        manifest,
        source_cache: Default::default(),
        font_cache: Default::default(),
    })
}

fn preview_skin_path(paths: &AppPaths, request: &SkinPreviewRequest) -> anyhow::Result<PathBuf> {
    let trimmed = request.path.trim();
    if !trimmed.is_empty() {
        return paths.resolve_path_ref(trimmed);
    }
    Ok(match request.kind {
        SkinKind::Play => {
            let session = if request.battle { SessionMode::GBattle } else { SessionMode::Normal };
            skin_loader::default_session_skin_path(paths, request.key_mode, session)
        }
        kind => skin_loader::default_skin_document_path_from_paths(paths, kind),
    })
}

fn load_skin(
    target: &mut PreviewRenderer,
    paths: &AppPaths,
    request: &SkinPreviewRequest,
) -> anyhow::Result<()> {
    let path = preview_skin_path(paths, request)?;
    let context = paths.skin_path_context_with_access(&request.access, &path)?;
    let mut state = crate::app::preview_skin_load_state(
        request.kind,
        request.key_mode,
        &request.player_name,
        &request.offsets,
    );
    state.screen_size = target.renderer.render_target_size();
    let options = crate::app::preview_skin_options(request.kind, &request.options);
    let library_roots = context.policy().root_paths();
    let decoded =
        skin_loader::decode_beatoraja_skin_request(skin_loader::BeatorajaSkinDecodeRequest {
            pinned_sources: None,
            skin_path: context.entry_file(),
            kind: request.kind,
            options: &options,
            files: &request.files,
            runtime_state: &state,
            library_roots: &library_roots,
            document_cache: None,
            source_cache: Some(target.source_cache.clone()),
            texture_cache: None,
            font_cache: Some(target.font_cache.clone()),
            installed_fonts: None,
        })?;
    skin_loader::install_decoded_skin(&mut target.renderer, decoded, target.manifest.clone())
}

fn render_frame(renderer: &mut Renderer, skin: &ShownSkin) -> anyhow::Result<Vec<u8>> {
    let scene =
        preview_scene(skin.kind, skin.key_mode, skin.started.elapsed(), &skin.offsets, skin.size);
    renderer.render_scene(scene)?;
    renderer.read_offscreen_rgba()
}

/// The sample scene the preview shows `elapsed` after the skin loaded.
pub(crate) fn preview_scene(
    kind: SkinKind,
    key_mode: KeyMode,
    elapsed: Duration,
    offsets: &SkinOffsetValues,
    screen_size: [u32; 2],
) -> AppSceneSnapshot {
    let shown_us = i64::try_from(elapsed.as_micros()).unwrap_or(i64::MAX / 4);
    // Screens other than Play start past their opening animation.
    let elapsed_us = if kind == SkinKind::Play { shown_us } else { SCENE_LEAD_US + shown_us };

    match kind {
        SkinKind::Select => {
            let AppSceneSnapshot::Select(mut select) = bmz_render::sample::sample_select_scene()
            else {
                unreachable!("the sample select scene is a select scene")
            };
            select.screen_size = screen_size;
            select.time = TimeUs(elapsed_us);
            select.operating_time_ms = (elapsed_us / 1000) as i32;
            select.selection_time = TimeUs(0);
            select.skin_offsets = offsets.clone();
            AppSceneSnapshot::Select(select)
        }
        SkinKind::Decide => AppSceneSnapshot::Decide(RenderSnapshot {
            screen_size,
            time: TimeUs(elapsed_us),
            play_elapsed_time: TimeUs(elapsed_us),
            operating_time_ms: (elapsed_us / 1000) as i32,
            title: "Sample Song".to_string(),
            subtitle: "[HYPER]".to_string(),
            artist: "BMZ".to_string(),
            genre: "PREVIEW".to_string(),
            difficulty_name: "HYPER".to_string(),
            play_level: "7".to_string(),
            judge_rank: Some(75),
            total_notes: 1200,
            min_bpm: 150.0,
            max_bpm: 150.0,
            now_bpm: 150.0,
            main_bpm: 150.0,
            player_name: "Sample Player".to_string(),
            key_mode,
            skin_offsets: offsets.clone(),
            ..Default::default()
        }),
        SkinKind::Play => {
            let mut play = preview_play_snapshot(key_mode, elapsed_us, offsets);
            play.screen_size = screen_size;
            AppSceneSnapshot::Play(play)
        }
        SkinKind::Result => {
            let AppSceneSnapshot::Result(mut result) = bmz_render::sample::sample_result_scene()
            else {
                unreachable!("the sample result scene is a result scene")
            };
            result.screen_size = screen_size;
            result.elapsed_time = TimeUs(elapsed_us);
            result.operating_time_ms = (elapsed_us / 1000) as i32;
            result.key_mode = key_mode;
            result.skin_offsets = offsets.clone();
            AppSceneSnapshot::Result(result)
        }
    }
}

/// The clock of the Select, Decide and Result previews starts here.
const SCENE_LEAD_US: i64 = 3_000_000;
/// How long a note takes from the top of the lane to the judge line.
const NOTE_TRAVEL_US: i64 = 1_600_000;
/// Time between two notes of one lane.
const NOTE_PERIOD_US: i64 = 560_000;
/// The play clock starts here so the skin is past its READY animation.
const PLAY_LEAD_US: i64 = 4_000_000;

/// A play frame with notes falling in every lane, a combo, a judge and a moving gauge.
pub(crate) fn preview_play_snapshot(
    key_mode: KeyMode,
    elapsed_us: i64,
    offsets: &SkinOffsetValues,
) -> RenderSnapshot {
    let AppSceneSnapshot::Play(mut snapshot) = bmz_render::sample::sample_play_scene() else {
        unreachable!("the sample play scene is a play scene")
    };
    let now = PLAY_LEAD_US + elapsed_us;
    snapshot.key_mode = key_mode;
    snapshot.time = TimeUs(now);
    snapshot.play_elapsed_time = TimeUs(now);
    snapshot.ready_elapsed_time = Some(TimeUs(now));
    snapshot.resources_loaded = true;
    snapshot.resource_load_progress = 1.0;
    snapshot.player_name = "Sample Player".to_string();
    snapshot.skin_offsets = offsets.clone();
    for notes in snapshot.visible_notes.iter_mut() {
        notes.clear();
    }
    snapshot.visible_long_notes.clear();
    snapshot.bar_lines.clear();
    snapshot.recent_judgements.clear();

    let lanes = key_mode.active_lanes();
    let lane_count = lanes.len().max(1) as i64;
    let mut hits = 0u32;
    let mut last_hit: Option<(i64, bmz_core::lane::Lane)> = None;
    for (index, lane) in lanes.iter().copied().enumerate() {
        // Spread the lanes over the period so the notes form a staircase.
        let phase = (index as i64 * NOTE_PERIOD_US * 3 / lane_count) % NOTE_PERIOD_US;
        let passed = (now - phase).div_euclid(NOTE_PERIOD_US);
        hits += u32::try_from(passed.max(0)).unwrap_or(0);
        let last = passed * NOTE_PERIOD_US + phase;
        if last_hit.is_none_or(|(time, _)| last > time) {
            last_hit = Some((last, lane));
        }
        let mut hit = last + NOTE_PERIOD_US;
        while hit <= now + NOTE_TRAVEL_US {
            snapshot.visible_notes[lane.index()].push(VisibleNote {
                lane,
                time: TimeUs(hit),
                y: ((hit - now) as f32 / NOTE_TRAVEL_US as f32).clamp(0.0, 1.0),
                alpha: 1.0,
                kind: NoteVisualKind::Tap,
                processed_judge: None,
                pms_miss_fall: None,
            });
            hit += NOTE_PERIOD_US;
        }
    }
    // One long note in the middle lane, held while it passes the judge line.
    if let Some(&lane) = lanes.get(lanes.len() / 2) {
        let cycle = 2 * NOTE_TRAVEL_US;
        let head = (now / cycle) * cycle + NOTE_TRAVEL_US / 2;
        let tail = head + NOTE_TRAVEL_US / 2;
        let head_y = ((head - now) as f32 / NOTE_TRAVEL_US as f32).clamp(0.0, 1.0);
        let tail_y = ((tail - now) as f32 / NOTE_TRAVEL_US as f32).clamp(0.0, 1.0);
        if tail_y > 0.0 {
            snapshot.visible_notes[lane.index()].clear();
            snapshot.visible_long_notes.push(VisibleLongNote {
                lane,
                mode: bmz_chart::model::LongNoteMode::Ln,
                head_y,
                tail_y,
                alpha: 1.0,
                body_state: if head_y <= 0.0 {
                    LongBodyState::Processing
                } else {
                    LongBodyState::Inactive
                },
                quant: None,
            });
        }
    }
    let mut bar = (now / 1_000_000 + 1) * 1_000_000;
    while bar <= now + NOTE_TRAVEL_US {
        snapshot.bar_lines.push(VisibleBarLine {
            time: TimeUs(bar),
            y: (bar - now) as f32 / NOTE_TRAVEL_US as f32,
            alpha: 1.0,
            label: String::new(),
        });
        bar += 1_000_000;
    }
    let combo = hits.max(1);
    if let Some((time, lane)) = last_hit {
        let great = combo % 7 == 0;
        snapshot.recent_judgements.push(DisplayJudgement {
            is_tick: false,
            lane,
            judge: if great { Judge::Great } else { Judge::PGreat },
            side: great.then_some(TimingSide::Fast),
            text: if great { "GREAT" } else { "PGREAT" }.to_string(),
            combo,
            delta_us: if great { -21_000 } else { -3_000 },
            time: TimeUs(time),
            is_miss: false,
            timing_ms_suppressed: !great,
        });
    }
    let greats = combo / 7;
    snapshot.combo = combo;
    snapshot.max_combo = combo;
    snapshot.past_notes = combo;
    snapshot.total_notes = combo.max(1500);
    snapshot.ex_score = (combo - greats) * 2 + greats;
    snapshot.judge_counts.pgreat = combo - greats;
    snapshot.judge_counts.great = greats;
    let wave = ((elapsed_us as f64) / 2_500_000.0 * std::f64::consts::TAU).sin() as f32;
    snapshot.gauge = (70.0 + 22.0 * wave).clamp(2.0, 100.0);
    snapshot
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    #[test]
    fn edits_decode_once_after_they_settle() {
        let start = Instant::now();
        let mut scheduler = PreviewScheduler::default();
        scheduler.want(1, start);
        assert!(matches!(scheduler.next(at(start, 50)), PreviewStep::Wait(_)));
        scheduler.want(2, at(start, 100));
        assert!(matches!(scheduler.next(at(start, 200)), PreviewStep::Wait(_)));
        assert_eq!(scheduler.next(at(start, 260)), PreviewStep::Load(2));
        assert!(scheduler.is_loading());
        // Asking again with the same settings never decodes again.
        scheduler.want(2, at(start, 300));
        assert!(matches!(scheduler.next(at(start, 300)), PreviewStep::Wait(_)));
    }

    #[test]
    fn frames_wait_for_the_previous_one_and_keep_a_modest_rate() {
        let start = Instant::now();
        let mut scheduler = PreviewScheduler::default();
        scheduler.want(7, start);
        assert_eq!(scheduler.next(at(start, 200)), PreviewStep::Load(7));
        // The first frame comes with the load. Nothing else is sent before it arrives.
        assert!(matches!(scheduler.next(at(start, 400)), PreviewStep::Wait(_)));
        scheduler.frame_arrived();
        assert!(!scheduler.is_loading());
        assert_eq!(scheduler.next(at(start, 400)), PreviewStep::Frame);
        scheduler.frame_arrived();
        assert!(matches!(scheduler.next(at(start, 420)), PreviewStep::Wait(_)));
        assert_eq!(scheduler.next(at(start, 470)), PreviewStep::Frame);
        assert!(matches!(scheduler.next(at(start, 600)), PreviewStep::Wait(_)));
    }

    #[test]
    fn a_failed_skin_stops_frames_until_the_settings_change() {
        let start = Instant::now();
        let mut scheduler = PreviewScheduler::default();
        scheduler.want(3, start);
        assert_eq!(scheduler.next(at(start, 200)), PreviewStep::Load(3));
        scheduler.load_failed(3);
        assert!(!scheduler.is_loading());
        assert!(matches!(scheduler.next(at(start, 1000)), PreviewStep::Wait(_)));
        scheduler.want(4, at(start, 1000));
        assert_eq!(scheduler.next(at(start, 1200)), PreviewStep::Load(4));
    }

    #[test]
    fn a_restarted_worker_decodes_the_same_settings_again() {
        let start = Instant::now();
        let mut scheduler = PreviewScheduler::default();
        scheduler.want(5, start);
        assert_eq!(scheduler.next(at(start, 200)), PreviewStep::Load(5));
        scheduler.frame_arrived();
        scheduler.reset();
        assert_eq!(scheduler.next(at(start, 300)), PreviewStep::Load(5));
    }

    #[test]
    fn the_request_key_follows_every_setting_and_file_changes() {
        let request = SkinPreviewRequest {
            kind: SkinKind::Select,
            key_mode: KeyMode::K7,
            battle: false,
            course: false,
            path: "data:skins/a/select.luaskin".into(),
            options: BTreeMap::from([("Language".into(), "Korean".into())]),
            files: BTreeMap::new(),
            offsets: Vec::new(),
            access: BTreeMap::new(),
            player_name: "P".into(),
        };
        let key = request.key(0);
        assert_eq!(key, request.clone().key(0));
        assert_ne!(key, request.key(1));
        let mut option = request.clone();
        option.options.insert("Language".into(), "English".into());
        assert_ne!(key, option.key(0));
        let mut offset = request.clone();
        offset.offsets.push(SkinOffsetConfig { id: 32, x: 4, ..Default::default() });
        assert_ne!(key, offset.key(0));
        let mut screen = request;
        screen.kind = SkinKind::Result;
        assert_ne!(key, screen.key(0));
    }

    #[test]
    fn the_play_frame_has_falling_notes_in_every_lane_and_a_judge() {
        for key_mode in [KeyMode::K5, KeyMode::K7, KeyMode::K14] {
            let first = preview_play_snapshot(key_mode, 0, &SkinOffsetValues::default());
            let later = preview_play_snapshot(key_mode, 100_000, &SkinOffsetValues::default());
            assert_eq!(first.key_mode, key_mode);
            let middle = key_mode.active_lanes()[key_mode.active_lanes().len() / 2];
            for lane in key_mode.active_lanes() {
                let notes = &first.visible_notes[lane.index()];
                if *lane != middle {
                    assert!(!notes.is_empty(), "{key_mode:?} {lane:?}");
                }
                assert!(notes.iter().all(|note| (0.0..=1.0).contains(&note.y)));
            }
            let y = |s: &RenderSnapshot| {
                s.visible_notes.iter().flatten().map(|n| (n.time, n.y)).collect::<Vec<_>>()
            };
            // The same note sits lower a moment later.
            let moved = y(&first).iter().any(|(time, before)| {
                y(&later).iter().any(|(t, after)| t == time && after < before)
            });
            assert!(moved, "{key_mode:?}");
            assert_eq!(first.recent_judgements.len(), 1);
            assert!(later.combo >= first.combo && first.combo > 0);
            assert!((0.0..=100.0).contains(&first.gauge));
        }
    }

    /// Times the per-frame plan of a real skin over its sample scene, without a GPU.
    /// BMZ_PLAN_BENCH_SKIN is the .luaskin path, BMZ_PLAN_BENCH_KIND select, decide, play or result.
    #[test]
    #[ignore = "bench: needs BMZ_PLAN_BENCH_SKIN"]
    fn bench_skin_plan() {
        let Ok(path) = std::env::var("BMZ_PLAN_BENCH_SKIN") else { return };
        let kind = match std::env::var("BMZ_PLAN_BENCH_KIND").as_deref() {
            Ok("play") => SkinKind::Play,
            Ok("decide") => SkinKind::Decide,
            Ok("result") => SkinKind::Result,
            _ => SkinKind::Select,
        };
        let frames: u32 =
            std::env::var("BMZ_PLAN_BENCH_FRAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(600);
        let path = PathBuf::from(path);
        let root = path.parent().and_then(|p| p.parent()).unwrap().to_path_buf();
        let mut renderer = Renderer::default();
        let state = crate::app::preview_skin_load_state(kind, KeyMode::K7, "Bench", &[]);
        let options = crate::app::preview_skin_options(kind, &BTreeMap::new());
        let decoded =
            skin_loader::decode_beatoraja_skin_request(skin_loader::BeatorajaSkinDecodeRequest {
                pinned_sources: None,
                skin_path: &path,
                kind,
                options: &options,
                files: &BTreeMap::new(),
                runtime_state: &state,
                library_roots: &[root],
                document_cache: None,
                source_cache: None,
                texture_cache: None,
                font_cache: None,
                installed_fonts: None,
            })
            .expect("decode");
        skin_loader::install_decoded_skin(&mut renderer, decoded, SkinManifest::default())
            .expect("install");
        let offsets = SkinOffsetValues::default();
        let mut total = Duration::ZERO;
        let mut worst = Duration::ZERO;
        for frame in 0..frames {
            let elapsed = Duration::from_micros(u64::from(frame) * 8_333);
            let scene = preview_scene(kind, KeyMode::K7, elapsed, &offsets, [3840, 2160]);
            let started = Instant::now();
            renderer.prepare_scene(scene);
            let took = started.elapsed();
            if frame >= 30 {
                total += took;
                worst = worst.max(took);
            }
        }
        let counted = frames.saturating_sub(30).max(1);
        eprintln!(
            "plan bench {kind:?}: mean {:.3} ms, worst {:.3} ms over {counted} frames",
            total.as_secs_f64() * 1000.0 / f64::from(counted),
            worst.as_secs_f64() * 1000.0
        );
    }

    #[test]
    fn every_screen_has_a_sample_scene() {
        let offsets = SkinOffsetValues::default();
        let elapsed = Duration::from_millis(500);
        assert!(matches!(
            preview_scene(SkinKind::Select, KeyMode::K7, elapsed, &offsets, [1280, 720]),
            AppSceneSnapshot::Select(_)
        ));
        assert!(matches!(
            preview_scene(SkinKind::Decide, KeyMode::K7, elapsed, &offsets, [1280, 720]),
            AppSceneSnapshot::Decide(_)
        ));
        assert!(matches!(
            preview_scene(SkinKind::Play, KeyMode::K10, elapsed, &offsets, [1280, 720]),
            AppSceneSnapshot::Play(_)
        ));
        assert!(matches!(
            preview_scene(SkinKind::Result, KeyMode::K7, elapsed, &offsets, [1280, 720]),
            AppSceneSnapshot::Result(_)
        ));
    }
}
