use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use bmz_core::time::TimeUs;

use crate::config::app_config::{AppConfig, PathEntry};
use crate::config::load::{load_app_config, load_profile_config_with_skin_paths};
use crate::config::profile_config::ProfileConfig;
#[cfg(test)]
use crate::config::save::save_profile_config;
use crate::config::save::{create_default_app_config, create_profile_config, save_app_config};
use crate::paths::{
    AppPaths, ProfilePaths, normalize_library_path, resolve_app_paths, resolve_profile_paths,
};
use crate::screens::play_start::{
    PlayStartOptions, StartedInputPlaySession, start_running_play_session_for_chart,
    start_running_play_session_for_chart_with_input_backend,
    start_running_play_session_for_chart_with_winit_input,
};
use crate::storage::collection_db::CollectionDatabase;
use crate::storage::library_db::LibraryDatabase;
use crate::storage::network_db::NetworkDatabase;
use crate::storage::scan::{ScanReport, scan_song_roots};
use crate::storage::score_db::ScoreDatabase;
use bmz_gameplay::input::backend::InputBackend;

pub struct BootstrappedApp {
    pub app_config: AppConfig,
    pub profile_config: ProfileConfig,
    pub app_paths: AppPaths,
    pub profile_paths: ProfilePaths,
    pub library_db: LibraryDatabase,
    /// Normal library path when a dedicated Viewer uses a temporary library.
    pub(crate) viewer_source_library: Option<PathBuf>,
    pub collection_db: CollectionDatabase,
    pub score_db: ScoreDatabase,
    pub network_db: NetworkDatabase,
    pub startup_scan: Option<ScanReport>,
    pub(crate) deferred_startup_scan: bool,
}

/// 切り替え先を現在のprofileに触れずに準備する。library DBや曲スキャンは共有する。
pub(crate) struct PreparedProfile {
    pub config: ProfileConfig,
    pub paths: ProfilePaths,
    pub collection_db: CollectionDatabase,
    pub score_db: ScoreDatabase,
    pub network_db: NetworkDatabase,
}

#[cfg(test)]
pub(crate) mod profile_tests;

impl PreparedProfile {
    pub(crate) fn load(app_paths: &AppPaths, id: &str) -> Result<Self> {
        let paths = resolve_profile_paths(app_paths, id)?;
        let config = load_profile_config_with_skin_paths(&paths.profile_toml, app_paths)
            .with_context(|| format!("failed to load profile {id}"))?;
        if config.id != id {
            bail!("profile id mismatch: expected {id}, found {}", config.id);
        }
        Self::open(config, paths)
    }

    fn open(config: ProfileConfig, paths: ProfilePaths) -> Result<Self> {
        paths.ensure_dirs()?;
        crate::storage::migration::migrate_collection_db(&paths.collection_db)?;
        crate::storage::migration::migrate_score_db(&paths.score_db)?;
        crate::storage::migration::migrate_network_db(&paths.network_db)?;
        let collection_db = CollectionDatabase::open(&paths.collection_db)?;
        let score_db = ScoreDatabase::open(&paths.score_db)?;
        let network_db = NetworkDatabase::open(&paths.network_db)?;
        Ok(Self { config, paths, collection_db, score_db, network_db })
    }
}

pub struct ViewerBootstrap {
    pub app: BootstrappedApp,
    pub chart_path: PathBuf,
    pub chart_id: i64,
    pub start_time: TimeUs,
    pub cleanup: ViewerLibraryCleanup,
}

pub struct ViewerLibraryCleanup {
    pub(crate) path: PathBuf,
}

impl ViewerLibraryCleanup {
    pub(crate) fn new() -> Self {
        Self { path: viewer_library_path() }
    }
}

impl Drop for ViewerLibraryCleanup {
    fn drop(&mut self) {
        for path in sqlite_files(&self.path) {
            if let Err(error) = std::fs::remove_file(&path)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!(path = %path.display(), %error, "failed to remove viewer library database");
            }
        }
    }
}

impl BootstrappedApp {
    /// Read local metadata without importing a Viewer chart into the main library.
    pub(crate) fn with_primary_library<T>(
        &self,
        read: impl FnOnce(&LibraryDatabase) -> Result<T>,
    ) -> Result<T> {
        if let Some(path) = &self.viewer_source_library
            && path.try_exists()?
        {
            return read(&LibraryDatabase::open_read_only(path)?);
        }
        read(&self.library_db)
    }

    /// 永続化に失敗した場合は実行中のprofile/DBを一切入れ替えない。
    pub(crate) fn activate_prepared_profile(&mut self, profile: PreparedProfile) -> Result<()> {
        let mut app_config = self.app_config.clone();
        app_config.active_profile = profile.config.id.clone();
        save_app_config(&self.app_paths.config_toml, &app_config)?;
        crate::ir::secret_store::set_store_mode(
            &profile.paths.root_dir,
            profile.config.ir.credential_store,
        );
        self.app_config = app_config;
        self.profile_config = profile.config;
        self.profile_paths = profile.paths;
        self.collection_db = profile.collection_db;
        self.score_db = profile.score_db;
        self.network_db = profile.network_db;
        Ok(())
    }

    pub fn start_play_for_chart(
        &self,
        chart_id: i64,
        mut options: PlayStartOptions,
    ) -> Result<crate::audio::RunningPlaySession> {
        options.read_archive_assets = true;
        start_running_play_session_for_chart(
            &self.library_db,
            &self.score_db,
            &self.app_config,
            &self.profile_config,
            chart_id,
            options,
        )
    }

    pub fn start_play_for_chart_with_input_backend(
        &self,
        chart_id: i64,
        mut options: PlayStartOptions,
        input_backend: Box<dyn InputBackend>,
    ) -> Result<crate::audio::RunningPlaySession> {
        options.read_archive_assets = true;
        start_running_play_session_for_chart_with_input_backend(
            &self.library_db,
            &self.score_db,
            &self.app_config,
            &self.profile_config,
            chart_id,
            options,
            input_backend,
        )
    }

    pub fn start_play_for_chart_with_winit_input(
        &self,
        chart_id: i64,
        mut options: PlayStartOptions,
    ) -> Result<StartedInputPlaySession> {
        options.read_archive_assets = true;
        start_running_play_session_for_chart_with_winit_input(
            &self.library_db,
            &self.score_db,
            &self.app_config,
            &self.profile_config,
            chart_id,
            options,
        )
    }
}

pub fn bootstrap() -> Result<BootstrappedApp> {
    let app_paths = resolve_app_paths()?;
    bootstrap_with_paths(app_paths)
}

/// 起動前loggerと同じ解決済みpathを使って通常bootstrapを行う。
pub fn bootstrap_with_paths(app_paths: AppPaths) -> Result<BootstrappedApp> {
    bootstrap_with_paths_mode(app_paths, StartupScan::Synchronous, None)
}

/// `active_profile`を書き換えず、指定profileで通常起動する。
pub fn bootstrap_with_paths_profile(
    app_paths: AppPaths,
    profile_id: Option<&str>,
) -> Result<BootstrappedApp> {
    bootstrap_with_paths_mode(app_paths, StartupScan::Synchronous, profile_id)
}

pub fn bootstrap_viewer_with_paths(
    mut app_paths: AppPaths,
    chart_path: &Path,
    start_measure: u32,
    bms_random_seed: u64,
    profile_id: Option<&str>,
) -> Result<ViewerBootstrap> {
    let chart_path = crate::chart_asset::canonical_chart_path(chart_path)?;
    let cleanup = ViewerLibraryCleanup::new();
    let source_library = std::mem::replace(&mut app_paths.library_db, cleanup.path.clone());
    let mut app = bootstrap_with_paths_mode(app_paths, StartupScan::Disabled, profile_id)?;
    app.viewer_source_library = Some(source_library);
    let (chart_id, start_time) = import_viewer_chart(
        &mut app.library_db,
        &chart_path,
        start_measure,
        bms_random_seed,
        app.viewer_source_library.as_deref(),
    )?;
    Ok(ViewerBootstrap { app, chart_path, chart_id, start_time, cleanup })
}

pub(crate) fn import_viewer_chart(
    library: &mut LibraryDatabase,
    path: &Path,
    measure: u32,
    seed: u64,
    encoding_source: Option<&Path>,
) -> Result<(i64, TimeUs)> {
    let imported = crate::storage::import::import_chart_file_with_encoding_source(
        library,
        path,
        None,
        Some(seed),
        now_unix_seconds(),
        encoding_source,
    )?;
    Ok((imported.chart_id, viewer_measure_start_time(&imported.chart, measure)?))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StartupScan {
    Disabled,
    Synchronous,
    /// Show an existing library before running the configured automatic rescan.
    Select,
}

pub(crate) fn bootstrap_with_paths_mode(
    app_paths: AppPaths,
    scan_mode: StartupScan,
    profile_id_override: Option<&str>,
) -> Result<BootstrappedApp> {
    let bootstrap_started_at = Instant::now();
    app_paths.ensure_required_dirs()?;

    let config_started_at = Instant::now();
    let had_saved_config = app_paths.config_toml.is_file();
    let mut app_config = load_or_create_app_config(&app_paths)?;
    if scan_mode != StartupScan::Disabled
        && let Some(sample_root) = bundled_sample_song_root(&app_paths)
    {
        let sample_root_str = normalize_library_path(&sample_root.to_string_lossy());
        if !app_config.songs.roots.iter().any(|r| r.path == sample_root_str) {
            app_config.songs.roots.push(PathEntry {
                path: sample_root_str,
                enabled: true,
                recursive: true,
                disable_ir: false,
            });
        }
    }
    let profile_id = profile_id_override.unwrap_or(&app_config.active_profile).to_string();
    let profile_paths = resolve_profile_paths(&app_paths, &profile_id)?;
    if profile_id_override.is_some() && !profile_paths.profile_toml.is_file() {
        bail!("profile not found: {profile_id}");
    }
    profile_paths.ensure_dirs()?;
    let profile_config = if profile_id_override.is_some() {
        load_profile_config_with_skin_paths(&profile_paths.profile_toml, &app_paths)
            .with_context(|| format!("failed to load profile {profile_id}"))?
    } else {
        load_or_create_profile_config(&profile_paths, &app_paths, &profile_id)?
    };
    tracing::info!(
        profile_id,
        profile_override = profile_id_override.is_some(),
        config_ms = config_started_at.elapsed().as_millis(),
        "startup configuration loaded"
    );
    // IR 秘密情報の保存先 (File / OS credential store) をprofile rootに紐付ける。
    crate::ir::secret_store::set_store_mode(
        &profile_paths.root_dir,
        profile_config.ir.credential_store,
    );

    let migration_started_at = Instant::now();
    if scan_mode == StartupScan::Select {
        crate::storage::migration::migrate_library_db_for_select(&app_paths.library_db)?;
    } else {
        crate::storage::migration::migrate_library_db(&app_paths.library_db)?;
    }
    let library_migration_ms = migration_started_at.elapsed().as_millis();
    let profile_started_at = Instant::now();
    let profile = PreparedProfile::open(profile_config, profile_paths)?;
    tracing::info!(
        library_migration_ms,
        profile_migration_ms = profile_started_at.elapsed().as_millis(),
        "startup database migrations complete"
    );

    let mut library_db = LibraryDatabase::open(&app_paths.library_db)?;
    let library_roots = crate::songs_cmd::configured_library_roots(&app_config, &app_paths);
    library_db.set_configured_song_roots(&library_roots)?;
    let bundled_sample_root = bundled_sample_song_root(&app_paths);
    let scan_started_at = Instant::now();
    let deferred_startup_scan = scan_mode == StartupScan::Select
        && had_saved_config
        && app_config.scan.auto_rescan_on_startup
        && library_db.conn().query_row(
            "SELECT EXISTS(SELECT 1 FROM chart_file_links)",
            [],
            |row| row.get::<_, bool>(0),
        )?;
    let synchronous_scan = scan_mode != StartupScan::Disabled && !deferred_startup_scan;
    let scan_roots = if synchronous_scan {
        startup_scan_roots(&app_config, bundled_sample_root.as_deref())
    } else {
        Vec::new()
    };
    let mut startup_scan = if scan_roots.is_empty() {
        None
    } else {
        Some(scan_song_roots(
            &mut library_db,
            &scan_roots,
            &app_config.scan,
            now_unix_seconds(),
            false,
        )?)
    };
    if synchronous_scan && app_config.scan.auto_rescan_on_startup && had_saved_config {
        let removed = library_db.reconcile_configured_song_roots(&library_roots)?;
        startup_scan.get_or_insert_with(Default::default).summary.removed_files += removed;
    }
    tracing::info!(
        scan_root_count = scan_roots.len(),
        deferred_startup_scan,
        scan_ms = scan_started_at.elapsed().as_millis(),
        "startup song scan complete"
    );
    load_ai_difficulty(&app_paths.data_dir);
    spawn_ai_difficulty_fill(&app_paths);
    let boot = BootstrappedApp {
        app_config,
        profile_config: profile.config,
        app_paths,
        profile_paths: profile.paths,
        library_db,
        viewer_source_library: None,
        collection_db: profile.collection_db,
        score_db: profile.score_db,
        network_db: profile.network_db,
        startup_scan,
        deferred_startup_scan,
    };
    tracing::info!(
        bootstrap_total_ms = bootstrap_started_at.elapsed().as_millis(),
        "startup bootstrap timings"
    );
    Ok(boot)
}

pub(crate) fn viewer_measure_start_time(
    chart: &bmz_chart::model::PlayableChart,
    measure: u32,
) -> Result<TimeUs> {
    let bar_time = chart
        .bar_lines
        .iter()
        .find(|bar| bar.measure == measure)
        .map(|bar| bar.time)
        .or_else(|| (measure == 0).then_some(TimeUs(0)))
        .with_context(|| format!("start measure {measure} is not present in the chart"))?;
    let mut shifted = chart.clone();
    let margin = bmz_chart::start_margin::apply_start_note_margin(&mut shifted);
    Ok(TimeUs(bar_time.0.saturating_add(margin.0)))
}

fn viewer_library_path() -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("bmz-player-viewer-{}-{nonce}.db", std::process::id()))
}

fn sqlite_files(path: &Path) -> [PathBuf; 3] {
    let append = |suffix: &str| {
        let mut value = OsString::from(path.as_os_str());
        value.push(suffix);
        PathBuf::from(value)
    };
    [path.to_path_buf(), append("-wal"), append("-shm")]
}

fn load_or_create_app_config(paths: &AppPaths) -> Result<AppConfig> {
    if !paths.config_toml.try_exists()? {
        create_default_app_config(&paths.config_toml)?;
    }
    load_app_config(&paths.config_toml)
}

fn startup_scan_roots(app_config: &AppConfig, sample_root: Option<&Path>) -> Vec<PathEntry> {
    let mut roots = if app_config.scan.auto_rescan_on_startup {
        app_config.songs.roots.clone()
    } else {
        Vec::new()
    };

    if let Some(sample_root) = sample_root {
        let sample_root = normalize_library_path(&sample_root.to_string_lossy());
        if !roots.iter().any(|root| root.path == sample_root) {
            roots.push(PathEntry {
                path: sample_root,
                enabled: true,
                recursive: true,
                disable_ir: false,
            });
        }
    }

    roots
}

fn bundled_sample_song_root(app_paths: &AppPaths) -> Option<PathBuf> {
    let root = app_paths.resource_dir.join("songs/sample-playable").canonicalize().ok()?;
    root.is_dir().then_some(root)
}

fn load_or_create_profile_config(
    paths: &ProfilePaths,
    app_paths: &AppPaths,
    profile_id: &str,
) -> Result<ProfileConfig> {
    if !paths.profile_toml.try_exists()? {
        let now = now_unix_seconds();
        let mut config = ProfileConfig::new_default(profile_id, "Default", now);
        config.normalize_play_mode_configs();
        create_profile_config(&paths.profile_toml, &config)?;
    }
    load_profile_config_with_skin_paths(&paths.profile_toml, app_paths)
}

fn now_unix_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use bmz_chart::import::import_bms_chart;
    use rusqlite::Connection;

    use super::*;
    use crate::storage::common::configure_connection;
    use crate::storage::migration::{LIBRARY_MIGRATIONS, run_migrations};

    fn test_app_paths() -> AppPaths {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
        AppPaths::from_dirs(data.clone(), data.clone(), data.join("cache"), data.join("logs"))
    }

    #[test]
    fn only_a_saved_config_without_launch_records_reads_as_an_older_version() {
        let data = profile_tests::ProfileTestDir::new();
        let path = &data.paths.config_toml;
        let current = crate::update::current_version();

        // A new config is a first launch, also once it was saved and loaded again.
        assert_eq!(
            load_or_create_app_config(&data.paths).unwrap().updates.last_run_version,
            current
        );
        let saved = load_or_create_app_config(&data.paths).unwrap();
        assert_eq!(saved.updates.last_run_version, current);

        // Versions before the launch records may have saved no [updates] section at all.
        let mut legacy = toml::Value::try_from(&saved).unwrap();
        assert!(legacy.as_table_mut().unwrap().remove("updates").is_some());
        std::fs::write(path, toml::to_string_pretty(&legacy).unwrap()).unwrap();
        let updates = load_or_create_app_config(&data.paths).unwrap().updates;
        assert!(updates.last_run_version.is_empty());
        assert!(crate::update::updated_since(&updates.last_run_version, current));
        assert!(updates.enabled);
        assert_eq!(updates.check_on_startup, AppConfig::default().updates.check_on_startup);
    }

    #[test]
    fn startup_keeps_deleted_and_disabled_difficulty_tables_saved() {
        let data = profile_tests::ProfileTestDir::new();
        let path = &data.paths.config_toml;
        let mut config = load_or_create_app_config(&data.paths).unwrap();
        let removed_url = "https://stellabms.xyz/dp/table.html";
        assert!(config.tables.sources.iter().any(|source| source.url == removed_url));
        config.tables.sources.retain(|source| source.url != removed_url);
        config.tables.sources[0].enabled = false;

        // The previous release saved the sources without a revision field.
        let mut legacy = toml::Value::try_from(&config).unwrap();
        legacy["tables"].as_table_mut().unwrap().remove("defaults_revision");
        std::fs::write(path, toml::to_string_pretty(&legacy).unwrap()).unwrap();

        let mut reloaded = load_or_create_app_config(&data.paths).unwrap();
        assert_eq!(reloaded.tables.sources, config.tables.sources);
        reloaded.tables.sources.clear();
        save_app_config(path, &reloaded).unwrap();

        assert!(load_or_create_app_config(&data.paths).unwrap().tables.sources.is_empty());
    }

    #[test]
    fn normal_config_save_persists_difficulty_table_default_migration() {
        let data = profile_tests::ProfileTestDir::new();
        let path = &data.paths.config_toml;
        let mut config = AppConfig::default();
        let default_sources = std::mem::take(&mut config.tables.sources);
        let current_revision = config.tables.defaults_revision;
        config.tables.defaults_revision = 0;
        save_app_config(path, &config).unwrap();
        let original = std::fs::read_to_string(path).unwrap();

        let loaded = load_or_create_app_config(&data.paths).unwrap();
        assert_eq!(loaded.tables.sources, default_sources);
        assert_eq!(loaded.tables.defaults_revision, current_revision);
        assert_eq!(std::fs::read_to_string(path).unwrap(), original);

        save_app_config(path, &loaded).unwrap();
        let saved: AppConfig = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(saved.tables.sources, default_sources);
        assert_eq!(saved.tables.defaults_revision, current_revision);
    }

    #[test]
    fn startup_scan_roots_includes_sample_root_when_auto_scan_is_disabled() {
        let config = AppConfig::default();

        let roots = startup_scan_roots(&config, Some(Path::new("/samples")));

        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].path, "/samples");
        assert!(roots[0].enabled);
        assert!(roots[0].recursive);
    }

    #[test]
    fn startup_scan_roots_keeps_user_roots_when_auto_scan_is_enabled() {
        let mut config = AppConfig::default();
        config.scan.auto_rescan_on_startup = true;
        config.songs.roots.push(PathEntry {
            path: "/songs".to_string(),
            enabled: true,
            recursive: false,
            disable_ir: false,
        });

        let roots = startup_scan_roots(&config, Some(Path::new("/samples")));

        assert_eq!(roots.len(), 2);
        assert_eq!(roots[0].path, "/songs");
        assert_eq!(roots[1].path, "/samples");
    }

    #[test]
    fn startup_scan_roots_deduplicates_sample_root() {
        let mut config = AppConfig::default();
        config.scan.auto_rescan_on_startup = true;
        config.songs.roots.push(PathEntry {
            path: "/samples".to_string(),
            enabled: true,
            recursive: false,
            disable_ir: false,
        });

        let roots = startup_scan_roots(&config, Some(Path::new("/samples")));

        assert_eq!(roots.len(), 1);
        assert!(!roots[0].recursive);
    }

    #[test]
    fn startup_scan_roots_deduplicates_sample_root_separator_variant() {
        let mut config = AppConfig::default();
        config.scan.auto_rescan_on_startup = true;
        config.songs.roots.push(PathEntry {
            path: "G:/samples".to_string(),
            enabled: true,
            recursive: false,
            disable_ir: false,
        });

        let roots = startup_scan_roots(&config, Some(Path::new(r"\\?\G:\samples")));

        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].path, "G:/samples");
        assert!(!roots[0].recursive);
    }

    #[test]
    fn select_defers_automatic_rescan_only_after_the_first_import() {
        let data = profile_tests::ProfileTestDir::new();
        data.paths.ensure_required_dirs().unwrap();
        let folder = data.paths.data_dir.join("songs");
        std::fs::create_dir_all(&folder).unwrap();
        let mut config = AppConfig::default();
        config.scan.auto_rescan_on_startup = true;
        config.songs.roots = vec![PathEntry {
            path: folder.to_string_lossy().into_owned(),
            enabled: true,
            recursive: true,
            disable_ir: false,
        }];
        save_app_config(&data.paths.config_toml, &config).unwrap();
        std::fs::write(folder.join("first.bms"), "#TITLE First\n#BPM 120\n#00111:01\n").unwrap();
        let first =
            bootstrap_with_paths_mode(data.paths.clone(), StartupScan::Select, None).unwrap();
        assert!(!first.deferred_startup_scan);
        assert_eq!(first.startup_scan.as_ref().unwrap().summary.imported, 1);
        drop(first);

        std::fs::write(folder.join("new.bms"), "#TITLE New\n#BPM 120\n#00111:01\n").unwrap();
        let next =
            bootstrap_with_paths_mode(data.paths.clone(), StartupScan::Select, None).unwrap();
        assert!(next.deferred_startup_scan);
        assert!(next.startup_scan.is_none());
        assert!(next.library_db.chart_id_by_title("First").unwrap().is_some());
        assert!(next.library_db.chart_id_by_title("New").unwrap().is_none());
        drop(next);

        let direct = bootstrap_with_paths(data.paths.clone()).unwrap();
        assert!(!direct.deferred_startup_scan);
        assert_eq!(direct.startup_scan.unwrap().summary.imported, 1);
        assert!(direct.library_db.chart_id_by_title("New").unwrap().is_some());
    }

    #[test]
    fn bundled_sample_root_imports_playable_chart() {
        let app_paths = test_app_paths();
        let sample_root =
            bundled_sample_song_root(&app_paths).expect("sample song root should exist");
        let sample_chart = sample_root.join("sample-playable.bms");
        let import = import_bms_chart(&sample_chart, None, true).unwrap();
        assert!(import.warnings.is_empty());
        assert_eq!(import.chart.sounds.len(), 1);
        assert!(import.chart.sounds[0].path.exists());

        let config = AppConfig::default();
        let roots = startup_scan_roots(&config, Some(&sample_root));
        let mut conn = Connection::open_in_memory().unwrap();
        configure_connection(&conn).unwrap();
        run_migrations(&mut conn, LIBRARY_MIGRATIONS).unwrap();
        let mut db = LibraryDatabase::from_connection(conn);

        let report = scan_song_roots(&mut db, &roots, &config.scan, 1_700_000_100, false).unwrap();

        assert_eq!(report.summary.failed, 0);
        assert!(report.summary.imported >= 1);
        let (title, total_notes): (String, u32) = db
            .conn()
            .query_row(
                "SELECT title, total_notes FROM charts WHERE title = 'BMZ Sample Playable'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(title, "BMZ Sample Playable");
        assert!(total_notes > 0);
    }

    #[test]
    fn viewer_start_measure_uses_source_measure_after_start_margin() {
        let path = std::env::temp_dir().join(format!(
            "bmz-viewer-measure-{}-{}.bms",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(b"#TITLE Viewer Measure\n#BPM 120\n#00011:01\n#00212:01\n").unwrap();
        file.sync_all().unwrap();

        let chart = import_bms_chart(&path, None, true).unwrap().chart;

        assert_eq!(viewer_measure_start_time(&chart, 0).unwrap(), TimeUs(1_000_000));
        assert_eq!(viewer_measure_start_time(&chart, 2).unwrap(), TimeUs(5_000_000));
        assert!(viewer_measure_start_time(&chart, 99).is_err());

        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn viewer_profile_override_loads_existing_profile_without_changing_active_profile() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root =
            std::env::temp_dir().join(format!("bmz-viewer-profile-{}-{nonce}", std::process::id()));
        let app_paths = AppPaths::from_dirs(
            root.join("resources"),
            root.join("data"),
            root.join("cache"),
            root.join("logs"),
        );
        app_paths.ensure_required_dirs().unwrap();

        let app_config = AppConfig::default();
        save_app_config(&app_paths.config_toml, &app_config).unwrap();
        let alt_paths = resolve_profile_paths(&app_paths, "alt").unwrap();
        alt_paths.ensure_dirs().unwrap();
        save_profile_config(&alt_paths.profile_toml, &ProfileConfig::new_default("alt", "Alt", 1))
            .unwrap();

        let boot = bootstrap_with_paths_mode(app_paths.clone(), StartupScan::Disabled, Some("alt"))
            .unwrap();
        assert_eq!(boot.profile_config.id, "alt");
        assert_eq!(boot.profile_paths.root_dir, alt_paths.root_dir);
        drop(boot);

        let saved = load_app_config(&app_paths.config_toml).unwrap();
        assert_eq!(saved.active_profile, "default");
        assert!(
            bootstrap_with_paths_mode(app_paths.clone(), StartupScan::Disabled, Some("missing"))
                .is_err()
        );
        assert!(!app_paths.profiles_dir.join("missing").exists());

        let _ = std::fs::remove_dir_all(root);
    }
}

/// Loads the Melodia AI difficulty predictions (`ai_difficulty.json` in the data folder), if present.
fn load_ai_difficulty(data_dir: &std::path::Path) {
    let path = data_dir.join("ai_difficulty.json");
    let Ok(text) = std::fs::read_to_string(&path) else { return };
    let predictions = bmz_render::ai_difficulty::parse(&text);
    tracing::info!(charts = predictions.len(), path = %path.display(), "loaded AI difficulty predictions");
    bmz_render::ai_difficulty::install(predictions);
}

/// Set while an AI difficulty fill runs, and asked again when another one is wanted meanwhile.
static AI_FILL_RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static AI_FILL_AGAIN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Predicts, on a background thread, the 7K, 14K, 9K, 4K, 5K, 6K and 8K charts of the library that have no AI difficulty
/// yet (new charts), with the models in `ai_models` of the resources (or of the data folder), and saves
/// the predictions with the others to `ai_difficulty.json`. Runs at startup and after every song scan that
/// imported charts. A call while a fill runs makes that fill go round once more instead of starting a second one.
pub(crate) fn spawn_ai_difficulty_fill(app_paths: &AppPaths) {
    use std::sync::atomic::Ordering;
    if AI_FILL_RUNNING.swap(true, Ordering::SeqCst) {
        AI_FILL_AGAIN.store(true, Ordering::SeqCst);
        return;
    }
    let model_dir = [app_paths.resource_dir.join("ai_models"), app_paths.data_dir.join("ai_models")]
        .into_iter()
        .find(|dir| dir.join("model_7.txt").exists());
    let Some(model_dir) = model_dir else {
        AI_FILL_RUNNING.store(false, Ordering::SeqCst);
        return;
    };
    let library_db = app_paths.library_db.clone();
    let output = app_paths.data_dir.join("ai_difficulty.json");
    let spawned = std::thread::Builder::new().name("ai-difficulty".into()).spawn(move || {
        let predictor = crate::ai_difficulty_model::AiPredictor::load(&model_dir);
        if !predictor.is_empty() {
            loop {
                AI_FILL_AGAIN.store(false, Ordering::SeqCst);
                match fill_ai_difficulty(&predictor, &library_db, &output) {
                    Ok(count) if count > 0 => tracing::info!(count, "predicted AI difficulty of new charts"),
                    Ok(_) => {}
                    Err(error) => tracing::warn!(%error, "AI difficulty prediction of new charts failed"),
                }
                if !AI_FILL_AGAIN.load(Ordering::SeqCst) {
                    break;
                }
            }
        }
        AI_FILL_RUNNING.store(false, Ordering::SeqCst);
    });
    if let Err(error) = spawned {
        AI_FILL_RUNNING.store(false, Ordering::SeqCst);
        tracing::warn!(%error, "could not start the AI difficulty thread");
    }
}

fn fill_ai_difficulty(
    predictor: &crate::ai_difficulty_model::AiPredictor,
    library_db: &std::path::Path,
    output: &std::path::Path,
) -> anyhow::Result<usize> {
    use bmz_chart::import::{AssetLookup, BmsRandomSource, import_chart_with_assets};
    let db = rusqlite::Connection::open_with_flags(library_db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut statement = db.prepare(
        "SELECT c.md5, f.path FROM charts c JOIN chart_file_links k ON k.chart_id = c.id \
         JOIN chart_files f ON f.id = k.chart_file_id WHERE c.mode IN ('7K', '14K', '9K', '4K', '5K', '6K', '8K')",
    )?;
    let rows: Vec<(String, String)> = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .filter_map(Result::ok)
        .collect();
    let mut seen = std::collections::HashSet::new();
    let mut batch = Vec::new();
    let mut count = 0;
    // charts inside song archives, by archive: one pass over an archive reads all of its charts
    let mut archived: std::collections::BTreeMap<std::path::PathBuf, Vec<(String, [u8; 16], String)>> =
        std::collections::BTreeMap::new();
    let mut add = |md5: [u8; 16], chart: &bmz_chart::model::PlayableChart, batch: &mut Vec<_>| {
        if let Some(prediction) = predictor.predict(chart) {
            batch.push((md5, prediction));
            count += 1;
        }
        if batch.len() >= 200 {
            bmz_render::ai_difficulty::insert_many(std::mem::take(batch));
        }
    };
    for (md5_text, path) in rows {
        let Some(md5) = parse_md5_hex(&md5_text) else { continue };
        if !seen.insert(md5) || bmz_render::ai_difficulty::value(&md5).is_some() {
            continue;
        }
        let file = std::path::Path::new(&path);
        match bmz_song_resource::SongPath::parse(file) {
            bmz_song_resource::SongPath::Archive { container, entry } => {
                archived.entry(container).or_default().push((entry, md5, path));
                continue;
            }
            bmz_song_resource::SongPath::Invalid => continue,
            bmz_song_resource::SongPath::File => {}
        }
        if !file.is_file() {
            continue;
        }
        let Ok(result) = import_chart_with_assets(file, BmsRandomSource::Seed(Some(0)), AssetLookup::Declared) else {
            continue;
        };
        add(md5, &result.chart, &mut batch);
    }
    for (container, charts) in archived {
        let wanted: std::collections::HashSet<&str> = charts.iter().map(|(entry, _, _)| entry.as_str()).collect();
        let pick = |entry: &crate::song_archive::ArchiveEntry| wanted.contains(entry.name.as_str());
        let control = crate::song_archive::ArchiveControl::default();
        let entries = match crate::song_archive::read_entries(&container, None, &control, &pick) {
            Ok((_, entries)) => entries,
            Err(error) => {
                tracing::debug!(%error, container = %container.display(), "AI difficulty: archive not readable");
                continue;
            }
        };
        let bytes: std::collections::HashMap<String, Vec<u8>> = entries.into_iter().collect();
        for (entry, md5, path) in &charts {
            let Some(data) = bytes.get(entry) else { continue };
            let Ok(result) = bmz_chart::import::import_chart_bytes_with_assets(
                std::path::Path::new(path),
                data,
                BmsRandomSource::Seed(Some(0)),
                AssetLookup::Declared,
            ) else {
                continue;
            };
            add(*md5, &result.chart, &mut batch);
        }
    }
    bmz_render::ai_difficulty::insert_many(batch);
    if count > 0 {
        save_ai_difficulty(output)?;
    }
    Ok(count)
}

fn parse_md5_hex(text: &str) -> Option<[u8; 16]> {
    if text.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

/// Writes every prediction to `ai_difficulty.json` through a temporary file.
fn save_ai_difficulty(output: &std::path::Path) -> anyhow::Result<()> {
    use std::fmt::Write as _;
    let table = bmz_render::ai_difficulty::snapshot();
    let mut json = String::from("{");
    for (index, (md5, entry)) in table.iter().enumerate() {
        if index > 0 {
            json.push(',');
        }
        let hex: String = md5.iter().map(|byte| format!("{byte:02x}")).collect();
        let level = serde_json::to_string(&entry.level)?;
        let _ = write!(json, "\"{hex}\":{{\"value\":{:.3},\"level\":{level}}}", entry.value);
    }
    json.push('}');
    let temporary = output.with_extension("json.tmp");
    std::fs::write(&temporary, json)?;
    std::fs::rename(&temporary, output)?;
    Ok(())
}
