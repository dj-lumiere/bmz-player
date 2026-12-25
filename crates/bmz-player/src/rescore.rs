//! Rescore stored replays under the Melodia rule.
//!
//! A replay keeps only the keys the player pressed. This reads each stored single-chart replay
//! and course stage replay, plays its input through the same gameplay session a live play uses (no audio, no window), and
//! stores the result as a Melodia score with the source kind `Rescored`. The Melodia best, clear
//! counts and replay slots then follow the usual merging of a finished play.
//!
//! A course stage is judged as a single-chart play of its chart, so every gauge starts at 100%.
//! A live Melodia course stage is recorded the same way as soon as it ends. Course records stay
//! as they are.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use anyhow::{Context, Result};
use bmz_audio::clock::AudioClock;
use bmz_audio::queue::ScheduledSoundQueue;
use bmz_chart::model::PlayableChart;
use bmz_core::lane::KeyMode;
use bmz_gameplay::input::backend::NullInputBackend;
use bmz_gameplay::rule::MelodiaRule;
use bmz_gameplay::rule::RuleMode;
use bmz_gameplay::session::{PlayState, advance_offline_session_frame};

use crate::config::profile_config::{ProfileConfig, ReplaySlotRule};
use crate::ln_policy::{LnPolicySetting, LnScorePolicy};
use crate::paths::ProfilePaths;
use crate::screens::play_session::{
    build_prepared_play_session_from_preloaded, preload_prepared_play_chart_silent,
    prepare_play_chart,
};
use crate::storage::library_db::LibraryDatabase;
use crate::storage::play_result::{
    StorePlayResultMode, StorePlayResultRequest, StoredPlayResult, store_play_result_as,
};
use crate::storage::replay::{
    ReplayFile, load_replay, load_replay_for_chart, load_replay_for_chart_policy_and_double_option,
};
use crate::storage::score_db::{
    CourseStageReplaySource, ReplaySlotRecord, ScoreDatabase, ScoreKey, ScoreSourceKind,
};

/// The countdown the headless clock starts with, before chart time 0.
const COUNTDOWN_US: i64 = 3_000_000;
/// One headless frame: 4 ms of output at 48 kHz.
const FRAME_STEP: u64 = 192;
/// A session that has not finished this long after its chart ended is given up.
const OVERRUN_US: i64 = 120_000_000;
/// How long before the last note a replay without a gauge stop time must end to count as stopped.
const LEGACY_STOP_MARGIN_US: i64 = 1_000_000;

/// Why a replay was left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SkipReason {
    MissingChart,
    UnsupportedMode,
    UnsupportedLnPolicy,
    Assist,
    Autoplay,
    ScoreSaveDisabled,
    ReplayUnreadable,
}

impl SkipReason {
    pub const fn label(self) -> &'static str {
        match self {
            Self::MissingChart => "chart is not in the library",
            Self::UnsupportedMode => "key mode is not played in Melodia",
            Self::UnsupportedLnPolicy => "LN policy is not supported",
            Self::Assist => "played with assist",
            Self::Autoplay => "autoplay",
            Self::ScoreSaveDisabled => "score saving was disabled",
            Self::ReplayUnreadable => "replay file is missing or unreadable",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RescoreOutcome {
    /// A Melodia score was stored.
    Rescored,
    /// The replay was rescored before, with the same result.
    Unchanged,
    /// A Melodia play of the current rule version had its measures merged into SUM OF BEST.
    SplitsFilled,
    Skipped(SkipReason),
}

#[derive(Debug, Clone, Default)]
pub struct RescoreSummary {
    pub total: u32,
    pub rescored: u32,
    pub unchanged: u32,
    /// Melodia plays whose measures went into SUM OF BEST without a new score.
    pub splits_filled: u32,
    pub skipped: BTreeMap<SkipReason, u32>,
    pub failed: Vec<(PathBuf, String)>,
    pub cancelled: bool,
}

impl RescoreSummary {
    pub fn skipped_total(&self) -> u32 {
        self.skipped.values().sum()
    }

    pub fn summary(&self) -> String {
        let mut text = format!(
            "{} replays: {} rescored, {} unchanged, {} into SUM OF BEST, {} skipped, {} failed{}",
            self.total,
            self.rescored,
            self.unchanged,
            self.splits_filled,
            self.skipped_total(),
            self.failed.len(),
            if self.cancelled { " (cancelled)" } else { "" },
        );
        for (reason, count) in &self.skipped {
            text.push_str(&format!("\n  skipped {count}: {}", reason.label()));
        }
        for (path, error) in self.failed.iter().take(5) {
            text.push_str(&format!("\n  failed {}: {error}", path.display()));
        }
        text
    }
}

/// Records the most each Melodia scored chart gives, for the charts that have none yet, so that
/// the select screen can rate their scores. A chart that cannot be loaded is left out. Returns
/// how many charts were recorded.
pub fn backfill_melodia_chart_max(ctx: &mut RescoreContext<'_>) -> Result<u32> {
    // The charts that were played, then the charts with long notes, whose ticks the note count needs.
    let mut todo = ctx.score_db.melodia_charts_without_max()?;
    for sha in ctx.library.long_note_chart_hashes()? {
        if !todo.contains(&sha) && ctx.score_db.melodia_chart_max(&sha)?.is_none() {
            todo.push(sha);
        }
    }
    record_chart_max(ctx, todo)
}

fn record_chart_max(ctx: &mut RescoreContext<'_>, todo: Vec<[u8; 32]>) -> Result<u32> {
    let mut done = 0;
    for sha in todo {
        let Some(chart) = ctx.library.preferred_chart_metadata(sha)?.into_iter().next() else {
            continue;
        };
        let mut profile = ctx.profile.clone();
        profile.play.rule_mode = RuleMode::Melodia;
        if let Some(key_mode) = KeyMode::from_str_opt(&chart.chart.mode) {
            profile.activate_play_mode(key_mode);
        }
        let mut options = crate::app::offline_play_options(&profile);
        options.rule_mode = RuleMode::Melodia;
        let Ok(prepared) = prepare_play_chart(ctx.library, chart.chart.chart_id, &options, false)
        else {
            continue;
        };
        let notes = bmz_gameplay::score::melodia_note_count(&prepared.chart);
        let max = bmz_gameplay::score::melodia_max_score(&prepared.chart, notes);
        let ticks = bmz_gameplay::judge::engine::melodia_long_parts(&prepared.chart).1;
        ctx.score_db.record_melodia_chart_max(&sha, max, ticks)?;
        done += 1;
    }
    Ok(done)
}

/// Starts the chart maximum backfill on its own thread, for a profile that plays Melodia.
pub fn spawn_melodia_max_backfill(
    library_db_path: PathBuf,
    profile_paths: ProfilePaths,
    profile: ProfileConfig,
) {
    if profile.play.rule_mode != RuleMode::Melodia {
        return;
    }
    let _ = std::thread::Builder::new().name("melodia-max".to_string()).spawn(move || {
        let result = (|| -> Result<u32> {
            let library = LibraryDatabase::open(&library_db_path)?;
            let mut score_db = ScoreDatabase::open(&profile_paths.score_db)?;
            let mut ctx = RescoreContext {
                library: &library,
                score_db: &mut score_db,
                paths: &profile_paths,
                profile: &profile,
            };
            backfill_melodia_chart_max(&mut ctx)
        })();
        match result {
            Ok(count) if count > 0 => tracing::info!(count, "recorded Melodia chart maxima"),
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(error = %format!("{error:#}"), "Melodia chart maxima backfill failed")
            }
        }
    });
}

/// The version of the built-in Melodia rule. Bump it when the rule changes, also a default value,
/// and the next rescore drops the rows of other versions and judges their replays again.
pub const MELODIA_BASE_RULE_VERSION: i32 = 6;

/// Versions of changed rule values start here, above every base version.
pub const MELODIA_CUSTOM_RULE_VERSIONS: i32 = 1_000_000;

/// The version records are stamped with under the rule of this process.
pub fn melodia_rule_version() -> i32 {
    static VERSION: std::sync::OnceLock<i32> = std::sync::OnceLock::new();
    *VERSION.get_or_init(|| rule_version_of(bmz_gameplay::rule::melodia_rule()))
}

/// The base version for the default values, else a hash of the values that is the same on every
/// run and platform (FNV-1a over the base version and the values as JSON).
pub fn rule_version_of(rule: &MelodiaRule) -> i32 {
    if *rule == MelodiaRule::default() {
        return MELODIA_BASE_RULE_VERSION;
    }
    let text = format!(
        "{MELODIA_BASE_RULE_VERSION}:{}",
        serde_json::to_string(rule).expect("the rule is plain data")
    );
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    let span = (i32::MAX - MELODIA_CUSTOM_RULE_VERSIONS) as u64;
    MELODIA_CUSTOM_RULE_VERSIONS + (hash % span) as i32
}

/// Removes the replay files that nothing references any more.
fn remove_unreferenced_files(ctx: &RescoreContext<'_>, relative: &[String]) {
    for path in relative {
        let _ = std::fs::remove_file(ctx.paths.root_dir.join(path));
    }
}

/// The key modes Melodia plays.
pub fn melodia_plays(key_mode: KeyMode) -> bool {
    matches!(
        key_mode,
        KeyMode::K4
            | KeyMode::K5
            | KeyMode::K6
            | KeyMode::K7
            | KeyMode::K8
            | KeyMode::K9
            | KeyMode::K10
            | KeyMode::K14
    )
}

fn ln_setting_for(policy: LnScorePolicy) -> Option<LnPolicySetting> {
    Some(match policy {
        LnScorePolicy::AutoLn => LnPolicySetting::AutoLn,
        LnScorePolicy::AutoCn => LnPolicySetting::AutoCn,
        LnScorePolicy::AutoHcn => LnPolicySetting::AutoHcn,
        LnScorePolicy::ForceLn => LnPolicySetting::ForceLn,
        LnScorePolicy::ForceCn => LnPolicySetting::ForceCn,
        LnScorePolicy::ForceHcn => LnPolicySetting::ForceHcn,
        LnScorePolicy::ForceHln => return None,
    })
}

/// Everything a rescore reads and writes.
pub struct RescoreContext<'a> {
    pub library: &'a LibraryDatabase,
    pub score_db: &'a mut ScoreDatabase,
    pub paths: &'a ProfilePaths,
    pub profile: &'a ProfileConfig,
}

/// Rescores every stored single-chart replay of another rule, Melodia plays of another
/// rule version, and every course stage replay. `progress` gets (done, total) and
/// `cancel` is read between replays.
pub fn rescore_all(
    ctx: &mut RescoreContext<'_>,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u32, u32),
) -> Result<RescoreSummary> {
    // Scores of earlier Melodia plays need the chart's maximum on the select screen.
    // Only the played charts are done here. The background thread records the rest of the library,
    // which can take an hour, and a rescore does not wait for it.
    let recorded =
        ctx.score_db.melodia_charts_without_max().and_then(|played| record_chart_max(ctx, played));
    if let Err(error) = recorded {
        tracing::warn!(error = %format!("{error:#}"), "could not record the Melodia chart maxima");
    }
    // Rows an earlier rescore wrote under other rules are dropped first. The bests are built
    // again from the plays that remain, and a rescore cancelled later leaves a consistent
    // database: every row that is there is whole, only fewer replays are judged yet.
    let stale = ctx.score_db.stale_rescored_row_ids(melodia_rule_version())?;
    let freed = ctx.score_db.drop_rescored_rows(&stale)?;
    remove_unreferenced_files(ctx, &freed);
    let mut slots =
        ctx.score_db.replay_slots_to_rescore(RuleMode::Melodia, LnScorePolicy::ForceHcn)?;
    // Melodia plays of another rule version are judged again too. Their own rows stay.
    let old_plays = ctx.score_db.old_version_melodia_replays(melodia_rule_version())?;
    slots.extend(
        old_plays.into_iter().filter(|play| ctx.paths.root_dir.join(&play.replay_path).is_file()),
    );
    // Course stages go first, so a file that is also in a chart slot is judged as a stage.
    let mut replays: Vec<StoredReplay> = ctx
        .score_db
        .course_stage_replays_to_rescore()?
        .into_iter()
        .map(StoredReplay::CourseStage)
        .collect();
    replays.extend(slots.into_iter().map(StoredReplay::Slot));
    // One replay file can sit in several slots and course records.
    let mut seen = std::collections::HashSet::new();
    replays.retain(|replay| seen.insert(replay.replay_path().to_string()));
    let mut summary = RescoreSummary { total: replays.len() as u32, ..Default::default() };
    progress(0, summary.total);
    for (index, replay) in replays.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            summary.cancelled = true;
            break;
        }
        run_one(ctx, replay, &mut summary);
        progress(index as u32 + 1, summary.total);
    }
    if summary.cancelled {
        return Ok(summary);
    }
    // Melodia plays of the current rule version stored before SUM OF BEST existed: their
    // replays are judged once for the measures, the plays keep their rows.
    let done = summary.total;
    let splits: Vec<StoredReplay> = ctx
        .score_db
        .melodia_replays_without_splits()?
        .into_iter()
        .filter(|slot| seen.insert(slot.replay_path.clone()))
        .filter(|slot| ctx.paths.root_dir.join(&slot.replay_path).is_file())
        .map(StoredReplay::Splits)
        .collect();
    summary.total += splits.len() as u32;
    for (index, replay) in splits.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            summary.cancelled = true;
            break;
        }
        run_one(ctx, replay, &mut summary);
        progress(done + index as u32 + 1, summary.total);
    }
    Ok(summary)
}

fn run_one(ctx: &mut RescoreContext<'_>, replay: &StoredReplay, summary: &mut RescoreSummary) {
    let outcome = match replay {
        StoredReplay::Slot(slot) => rescore_slot(ctx, slot),
        StoredReplay::CourseStage(stage) => rescore_course_stage(ctx, stage),
        StoredReplay::Splits(slot) => fill_splits(ctx, slot),
    };
    match outcome {
        Ok(RescoreOutcome::Rescored) => summary.rescored += 1,
        Ok(RescoreOutcome::Unchanged) => summary.unchanged += 1,
        Ok(RescoreOutcome::SplitsFilled) => summary.splits_filled += 1,
        Ok(RescoreOutcome::Skipped(reason)) => *summary.skipped.entry(reason).or_default() += 1,
        Err(error) => {
            let path = replay.replay_path();
            tracing::warn!(path, error = %format!("{error:#}"), "replay rescore failed");
            summary.failed.push((PathBuf::from(path), format!("{error:#}")));
        }
    }
}

/// Judges the replay of a current Melodia play again only for its measures, and merges them
/// into SUM OF BEST. The play's own row stays as it is.
pub fn fill_splits(
    ctx: &mut RescoreContext<'_>,
    slot: &ReplaySlotRecord,
) -> Result<RescoreOutcome> {
    let path = ctx.paths.root_dir.join(&slot.replay_path);
    let Ok(file) = load_replay_for_chart_policy_and_double_option(
        &path,
        slot.chart_sha256,
        slot.ln_policy,
        slot.double_option,
    ) else {
        return Ok(RescoreOutcome::Skipped(SkipReason::ReplayUnreadable));
    };
    let outcome = rescore_loaded_as(ctx, &file, slot, false, true)?;
    if matches!(outcome, RescoreOutcome::Skipped(_)) {
        // a replay that cannot be judged is not tried again
        ctx.score_db.mark_melodia_split_source(&slot.replay_path)?;
    }
    Ok(outcome)
}

/// One replay a rescore reads.
enum StoredReplay {
    Slot(ReplaySlotRecord),
    CourseStage(CourseStageReplaySource),
    /// A current Melodia play judged again only for SUM OF BEST.
    Splits(ReplaySlotRecord),
}

impl StoredReplay {
    fn replay_path(&self) -> &str {
        match self {
            Self::Slot(slot) | Self::Splits(slot) => &slot.replay_path,
            Self::CourseStage(stage) => &stage.replay_path,
        }
    }
}

/// Rescores the replay of one course stage as a single-chart play.
fn rescore_course_stage(
    ctx: &mut RescoreContext<'_>,
    stage: &CourseStageReplaySource,
) -> Result<RescoreOutcome> {
    let path = ctx.paths.root_dir.join(&stage.replay_path);
    let Ok(file) = load_replay_for_chart(&path, stage.chart_sha256) else {
        return Ok(RescoreOutcome::Skipped(SkipReason::ReplayUnreadable));
    };
    judge_course_stage(ctx, file, stage.chart_sha256, stage.ln_policy, &stage.replay_path)
}

/// Records the single-chart play of a course stage that just ended. `stored` is what the stage
/// saved. A later rescore of the same stage finds this row and adds no second one.
pub fn record_course_stage(
    ctx: &mut RescoreContext<'_>,
    chart_sha256: [u8; 32],
    stored: &StoredPlayResult,
) -> Result<RescoreOutcome> {
    let file = match &stored.pending_replay {
        Some(file) => file.as_ref().clone(),
        None => load_replay(&ctx.paths.root_dir.join(&stored.replay_path))?,
    };
    let ln_policy = LnScorePolicy::from_str_opt(&file.ln_policy).unwrap_or(LnScorePolicy::ForceHcn);
    judge_course_stage(ctx, file, chart_sha256, ln_policy, &stored.replay_path)
}

/// [`record_course_stage`] on its own thread with its own database connections, so that the
/// stage result does not wait for it.
pub fn spawn_course_stage_record(
    library_db_path: PathBuf,
    paths: ProfilePaths,
    profile: ProfileConfig,
    chart_sha256: [u8; 32],
    stored: StoredPlayResult,
) -> std::io::Result<std::thread::JoinHandle<Result<RescoreOutcome>>> {
    std::thread::Builder::new().name("melodia-course-stage".to_string()).spawn(move || {
        let library = LibraryDatabase::open(&library_db_path)?;
        let mut score_db = ScoreDatabase::open(&paths.score_db)?;
        let mut ctx = RescoreContext {
            library: &library,
            score_db: &mut score_db,
            paths: &paths,
            profile: &profile,
        };
        record_course_stage(&mut ctx, chart_sha256, &stored)
    })
}

fn judge_course_stage(
    ctx: &mut RescoreContext<'_>,
    mut file: ReplayFile,
    chart_sha256: [u8; 32],
    ln_policy: LnScorePolicy,
    replay_path: &str,
) -> Result<RescoreOutcome> {
    // A course can narrow the judge windows (no GOOD, no GREAT). A single-chart play does not.
    // The wider judge is an assist of the player, not of the course, and stays.
    let melodia_wide = file.judge_window_rates.is_some_and(|rates| rates.melodia_wide);
    file.judge_window_rates =
        Some(bmz_gameplay::judge::window::JudgeWindowRates { melodia_wide, ..Default::default() });
    let slot = ReplaySlotRecord {
        chart_sha256,
        ln_policy: LnScorePolicy::from_str_opt(&file.ln_policy).unwrap_or(ln_policy),
        double_option: file.double_option_bucket(),
        rule_mode: RuleMode::Melodia,
        slot: 0,
        rule: ReplaySlotRule::Always,
        replay_path: replay_path.to_string(),
        played_at: file.played_at,
        ex_score: None,
        bp: None,
        cb: None,
        max_combo: None,
        clear_rank: None,
        source_kind: ScoreSourceKind::Local,
        source_path: String::new(),
        source_fingerprint: String::new(),
    };
    rescore_loaded(ctx, &file, &slot, true)
}

/// A course ends a stage when its gauge empties. The input stops there, so the single-chart play
/// of it is a stopped play. A replay saved before that time was recorded only has the time it
/// ended, which counts when it is clearly before the last note.
fn stop_where_the_course_stopped(file: &mut ReplayFile, chart: &PlayableChart) {
    let Some(evidence) = file.kaleid.as_mut() else { return };
    if evidence.manually_stopped || evidence.finished_early {
        return;
    }
    let last_note = chart
        .lane_notes
        .iter()
        .flatten()
        .map(|note| note.time.0)
        .chain(chart.long_notes.iter().map(|pair| pair.end_time.0))
        .max()
        .unwrap_or(0);
    let ended_early = (evidence.ended_at.0 > 0
        && evidence.ended_at.0 + LEGACY_STOP_MARGIN_US < last_note)
        .then_some(evidence.ended_at);
    if let Some(at) = evidence.gauge_closed_at.or(ended_early) {
        evidence.ended_at = at;
        evidence.manually_stopped = true;
    }
}

/// Rescores the replay of one slot.
pub fn rescore_slot(
    ctx: &mut RescoreContext<'_>,
    slot: &ReplaySlotRecord,
) -> Result<RescoreOutcome> {
    let path = ctx.paths.root_dir.join(&slot.replay_path);
    let Ok(file) = load_replay_for_chart_policy_and_double_option(
        &path,
        slot.chart_sha256,
        slot.ln_policy,
        slot.double_option,
    ) else {
        return Ok(RescoreOutcome::Skipped(SkipReason::ReplayUnreadable));
    };
    rescore_loaded(ctx, &file, slot, false)
}

fn rescore_loaded(
    ctx: &mut RescoreContext<'_>,
    file: &ReplayFile,
    slot: &ReplaySlotRecord,
    course_stage: bool,
) -> Result<RescoreOutcome> {
    rescore_loaded_as(ctx, file, slot, course_stage, false)
}

fn rescore_loaded_as(
    ctx: &mut RescoreContext<'_>,
    file: &ReplayFile,
    slot: &ReplaySlotRecord,
    course_stage: bool,
    splits_only: bool,
) -> Result<RescoreOutcome> {
    if let Some(reason) = history_skip_reason(ctx.score_db, &slot.replay_path)? {
        return Ok(RescoreOutcome::Skipped(reason));
    }
    let Some(ln_setting) = ln_setting_for(slot.ln_policy) else {
        return Ok(RescoreOutcome::Skipped(SkipReason::UnsupportedLnPolicy));
    };
    let Some(chart) = ctx.library.preferred_chart_metadata(slot.chart_sha256)?.into_iter().next()
    else {
        return Ok(RescoreOutcome::Skipped(SkipReason::MissingChart));
    };
    let chart = chart.chart;
    let Some(key_mode) = KeyMode::from_str_opt(&chart.mode).filter(|mode| melodia_plays(*mode))
    else {
        return Ok(RescoreOutcome::Skipped(SkipReason::UnsupportedMode));
    };
    rescore_replay(ctx, file, chart.chart_id, key_mode, ln_setting, slot, course_stage, splits_only)
}

/// A replay that came from a play with assist or autoplay is not rescored. A replay with no
/// local history row (an imported one) has no such mark.
fn history_skip_reason(score_db: &ScoreDatabase, replay_path: &str) -> Result<Option<SkipReason>> {
    use rusqlite::OptionalExtension;
    // A stage played with replay saving off has no file to look up.
    if replay_path.is_empty() {
        return Ok(None);
    }
    let row: Option<(u32, bool)> = score_db
        .conn()
        .query_row(
            "SELECT assist_mask, autoplay FROM score_history WHERE replay_path = ?1 LIMIT 1",
            [replay_path],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(match row {
        Some((_, true)) => Some(SkipReason::Autoplay),
        Some((mask, false)) if mask != 0 => Some(SkipReason::Assist),
        _ => None,
    })
}

fn rescore_replay(
    ctx: &mut RescoreContext<'_>,
    file: &ReplayFile,
    chart_id: i64,
    key_mode: KeyMode,
    ln_setting: LnPolicySetting,
    slot: &ReplaySlotRecord,
    course_stage: bool,
    splits_only: bool,
) -> Result<RescoreOutcome> {
    let mut profile = ctx.profile.clone();
    profile.play.rule_mode = RuleMode::Melodia;
    profile.play.ln_mode_policy = ln_setting;
    profile.activate_play_mode(key_mode);

    let mut options = crate::app::offline_play_options(&profile);
    options.read_archive_assets = true;
    options.rule_mode = RuleMode::Melodia;
    options.bms_random_seed = Some(0);
    options.arrange_seed = Some(0);
    options.arrange_seed_2p = Some(0);
    // The chart is needed to know whether the replay can reproduce its BMS branches.
    let probe = prepare_play_chart(ctx.library, chart_id, &options, false)
        .context("could not load the chart")?;
    let mut file = file.clone();
    if course_stage {
        stop_where_the_course_stopped(&mut file, &probe.chart);
    }
    let file = &file;
    crate::video_export::apply_replay_play_options(&mut options, &profile, &probe.chart, file)?;
    options.rule_mode = RuleMode::Melodia;
    let prepared = prepare_play_chart(ctx.library, chart_id, &options, false)
        .context("could not load the chart")?;
    let preloaded = preload_prepared_play_chart_silent(prepared, &options)?;
    let mut play = build_prepared_play_session_from_preloaded(
        preloaded,
        &profile,
        options,
        Box::new(NullInputBackend),
    );
    play.session.offsets.input_offset_us = 0;
    play.session.input_offset_auto_adjust_enabled = false;
    play.session.input_offset_auto_adjust = None;
    let session = &mut play.session;
    if session.autoplay.as_ref().is_some_and(|autoplay| autoplay.is_full()) {
        return Ok(RescoreOutcome::Skipped(SkipReason::Autoplay));
    }

    run_headless(session)?;
    let result = crate::screens::play_finish::play_result_from_session(session);
    if result.autoplay {
        return Ok(RescoreOutcome::Skipped(SkipReason::Autoplay));
    }
    if session.assist.level != bmz_gameplay::session::AssistLevel::None {
        return Ok(RescoreOutcome::Skipped(SkipReason::Assist));
    }

    // Melodia has one kind of long note, so every rescored score goes into the ForceHcn bucket,
    // whatever the replay was recorded with.
    let score_key = ScoreKey::with_options(
        slot.chart_sha256,
        LnScorePolicy::ForceHcn,
        slot.double_option,
        RuleMode::Melodia,
    );
    let played_measures = result.score.splits.as_deref().map(|splits| splits.played());
    if splits_only {
        // the play's own key: its row is the one the bests were built from
        let key = ScoreKey::with_options(
            slot.chart_sha256,
            slot.ln_policy,
            slot.double_option,
            RuleMode::Melodia,
        );
        match &played_measures {
            Some(played) => {
                // the play whose score is the best is the PERSONAL BEST run
                let best = ctx.score_db.best_ex_score(key)?;
                let pb = best.is_none_or(|best| result.score.ex_score() >= best);
                ctx.score_db.merge_melodia_measure_bests(key, played, &slot.replay_path, pb)?;
            }
            None => ctx.score_db.mark_melodia_split_source(&slot.replay_path)?,
        }
        return Ok(RescoreOutcome::SplitsFilled);
    }
    let arrange = &play.applied_arrange;
    let random_seed = arrange.packed_beatoraja_seed(key_mode);
    let played_at = file.played_at;
    if let Some((id, ex_score, bp, clear)) =
        ctx.score_db.rescored_history_row(score_key, played_at, random_seed)?
    {
        if ex_score == result.score.ex_score()
            && bp == result.record_bp()
            && clear == result.clear_type.as_str()
        {
            // The row keeps its score, but its COOL+ is counted with the current threshold.
            ctx.score_db.set_cool_plus(
                id,
                result.score.cool_plus,
                (result.score.cool_plus_limit_us / 1_000) as u32,
            )?;
            // Its measures go into SUM OF BEST once, under both the source file and the row's own file.
            if let Some(played) = &played_measures {
                let best = ctx.score_db.best_ex_score(score_key)?;
                let pb = best.is_none_or(|best| result.score.ex_score() >= best);
                ctx.score_db.merge_melodia_measure_bests(
                    score_key,
                    played,
                    &slot.replay_path,
                    pb,
                )?;
                if let Some(own) = ctx.score_db.replay_path_for_history(id)? {
                    ctx.score_db.mark_melodia_split_source(&own)?;
                }
            }
            return Ok(RescoreOutcome::Unchanged);
        }
        // The same replay judged again with another result replaces its own row, and the best
        // is built again from the rows that remain, not kept at the old higher value.
        let freed = ctx.score_db.drop_rescored_rows(&[id])?;
        remove_unreferenced_files(ctx, &freed);
    }
    let playtime_seconds = (play.session.chart.end_time.0.max(0) / 1_000_000) as u32;
    let request = StorePlayResultRequest {
        ir_privacy: Default::default(),
        played_at,
        playtime_seconds,
        ln_policy: score_key.ln_policy,
        double_option: score_key.double_option,
        applied_double_option: arrange.double_option,
        random_seed,
        gauge_option: String::new(),
        rule_mode: RuleMode::Melodia.as_str().to_string(),
        assist_mask: 0,
        melodia_assist: None,
        paused: file.paused,
        replay_events: file.events.clone(),
        ready_holds: file.ready_holds.clone(),
        judge_algorithm: play.session.judge.core.algorithm,
        judge_window_rates: file.judge_window_rates,
        input_excludes_start_margin: file.input_excludes_start_margin,
        branch_decisions: file.branch_decisions.clone(),
        kaleid: file.kaleid.clone(),
        arrange: arrange.arrange,
        arrange_2p: arrange.arrange_2p,
        arrange_seed: arrange.seed,
        arrange_seed_2p: arrange.seed_2p,
        lr2_seed: arrange.lr2_seed,
        bms_random_choices: arrange.bms_random_choices.clone(),
        bms_switch_choices: arrange.bms_switch_choices.clone(),
        seed_scheme: if arrange.legacy_seed {
            crate::storage::replay::SEED_SCHEME_LEGACY_SHARED_V3.to_string()
        } else {
            crate::storage::replay::SEED_SCHEME_BEATORAJA_24BIT_V1.to_string()
        },
        s_random_scheme: arrange.s_random_scheme,
        s_random_scheme_2p: arrange.s_random_scheme_2p,
        h_random_threshold_ms: arrange.h_random_threshold_ms,
        freq_semitones: arrange.freq_semitones,
        freq_audio_mode: arrange.freq_audio_mode,
        arrange_pattern: arrange.pattern.clone(),
        update_score: true,
        mode: StorePlayResultMode::Normal,
    };
    store_play_result_as(
        ctx.score_db,
        ctx.paths,
        &profile.replay,
        &result,
        request,
        ScoreSourceKind::Rescored,
    )?;
    // the stored row merged its measures under its own file, the source file is done as well
    ctx.score_db.mark_melodia_split_source(&slot.replay_path)?;
    Ok(RescoreOutcome::Rescored)
}

/// Plays the session's replay to its end on a clock that no device drives.
fn run_headless(session: &mut bmz_gameplay::session::GameSession) -> Result<()> {
    let rate = session.audio_clock.playback_rate_percent();
    let frames = Arc::new(AtomicU64::new(0));
    session.audio_clock =
        AudioClock::with_position(48_000, 0, -COUNTDOWN_US, frames.clone(), false);
    session.audio_clock.set_playback_rate_percent(rate);
    session.audio_clock.running = true;
    let mut queue = ScheduledSoundQueue::new();
    let mut cursor = 0_u64;
    let limit = session.chart.end_time.0.max(0) + COUNTDOWN_US + OVERRUN_US;
    loop {
        cursor += FRAME_STEP;
        frames.store(cursor, Ordering::Relaxed);
        let frame = advance_offline_session_frame(session, &mut queue);
        queue.drain_in_request_order().for_each(drop);
        if matches!(frame.state, PlayState::Finished | PlayState::Failed) {
            return Ok(());
        }
        let now_us = (cursor as i128 * 1_000_000 / 48_000) as i64;
        anyhow::ensure!(
            now_us <= limit * 100 / i64::from(rate.max(1)),
            "the replay never finished"
        );
    }
}

#[cfg(test)]
mod tests;
