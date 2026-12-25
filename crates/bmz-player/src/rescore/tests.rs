use super::*;
use crate::screens::play_finish::{
    FinishResultMode, FinishSessionResultRequest, FinishedPlaySession,
};
use crate::storage::migration::{LIBRARY_MIGRATIONS, SCORE_MIGRATIONS, run_migrations};
use crate::storage::replay::{ReplayInputs, save_replay};
use crate::storage::score_db::{
    CourseReplayRecord, CourseScoreChartRecord, CourseScoreInsert, ReplaySlotRecord, ScoreDatabase,
};
use bmz_core::input::InputKind;
use bmz_core::replay::ReplayEvent;
use bmz_core::time::TimeUs;

/// Four taps on KEY1 at 2.0, 2.5, 3.0 and 3.5 s.
const CHART: &str = "#TITLE Rescore fixture\n#BPM 120\n#WAV01 a.wav\n#00111:01010101\n";

struct Fixture {
    root: PathBuf,
    paths: ProfilePaths,
    library: LibraryDatabase,
    score_db: ScoreDatabase,
    profile: ProfileConfig,
    sha: [u8; 32],
    note_times: Vec<TimeUs>,
}

impl Fixture {
    fn new(chart_text: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "bmz-rescore-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(root.join("replay")).unwrap();
        let paths = ProfilePaths {
            root_dir: root.clone(),
            profile_toml: root.join("profile.toml"),
            collection_db: root.join("collection.db"),
            score_db: root.join("score.db"),
            network_db: root.join("network.db"),
            replay_dir: root.join("replay"),
        };
        let chart_path = root.join("chart.bms");
        std::fs::write(&chart_path, chart_text).unwrap();
        let mut library = LibraryDatabase::open(std::path::Path::new(":memory:")).unwrap();
        run_migrations(library.conn_mut(), LIBRARY_MIGRATIONS).unwrap();
        let imported = crate::storage::import::import_chart_file_with_encoding_source(
            &mut library,
            &chart_path,
            None,
            Some(1),
            0,
            None,
        )
        .unwrap();
        let mut score_db = ScoreDatabase::open(&paths.score_db).unwrap();
        run_migrations(score_db.conn_mut(), SCORE_MIGRATIONS).unwrap();
        let note_times = imported
            .chart
            .notes_for_lane(bmz_core::lane::Lane::Key1)
            .iter()
            .map(|note| note.time)
            .collect();
        Self {
            root,
            paths,
            library,
            score_db,
            profile: ProfileConfig::new_default("test", "Test", 1),
            sha: imported.chart.identity.file_sha256,
            note_times,
        }
    }

    /// A replay that presses KEY1 at each note with the given offset in ms. `None` leaves a note.
    fn replay(&self, name: &str, offsets_ms: &[Option<i64>]) -> ReplaySlotRecord {
        let mut events = Vec::new();
        for (time, offset) in self.note_times.iter().zip(offsets_ms) {
            let Some(offset) = offset else { continue };
            for (kind, extra) in [(InputKind::Press, 0), (InputKind::Release, 20_000)] {
                events.push(ReplayEvent {
                    applied_after: None,
                    lane: bmz_core::lane::Lane::Key1,
                    kind,
                    time: TimeUs(time.0 + offset * 1000 + extra),
                    device_kind: Default::default(),
                    scratch_direction: None,
                });
            }
        }
        let key = ScoreKey::with_options(
            self.sha,
            LnScorePolicy::AutoLn,
            crate::select_options::DoubleOptionScoreBucket::Off,
            RuleMode::Beatoraja,
        );
        let file = ReplayFile::new_with_policy(
            self.sha,
            key.ln_policy,
            key.double_option,
            1_700_000_000 + i64::from(name.len() as u8),
            None,
            crate::select_options::ArrangeOption::Normal,
            crate::select_options::ArrangeOption::Normal,
            None,
            None,
            ReplayInputs { events, ready_holds: Vec::new(), kaleid: None },
        );
        let relative = format!("replay/{name}.bmzreplay");
        save_replay(&self.root.join(&relative), &file).unwrap();
        ReplaySlotRecord {
            chart_sha256: self.sha,
            ln_policy: key.ln_policy,
            double_option: key.double_option,
            rule_mode: RuleMode::Beatoraja,
            slot: name.len() as u8 % 4,
            rule: crate::config::profile_config::ReplaySlotRule::Always,
            replay_path: relative,
            played_at: file.played_at,
            ex_score: None,
            bp: None,
            cb: None,
            max_combo: None,
            clear_rank: None,
            source_kind: ScoreSourceKind::Beatoraja,
            source_path: String::new(),
            source_fingerprint: String::new(),
        }
    }

    fn add_slot(&mut self, slot: &ReplaySlotRecord) {
        self.score_db.upsert_replay_slot(slot).unwrap();
    }

    fn rescore(&mut self) -> RescoreSummary {
        let mut ctx = RescoreContext {
            library: &self.library,
            score_db: &mut self.score_db,
            paths: &self.paths,
            profile: &self.profile,
        };
        rescore_all(&mut ctx, &AtomicBool::new(false), |_, _| {}).unwrap()
    }

    fn melodia_key(&self) -> ScoreKey {
        ScoreKey::with_options(
            self.sha,
            LnScorePolicy::ForceHcn,
            crate::select_options::DoubleOptionScoreBucket::Off,
            RuleMode::Melodia,
        )
    }

    fn rescored_rows(&self) -> i64 {
        self.score_db
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM score_history WHERE source_kind = 'Rescored'",
                [],
                |row| row.get(0),
            )
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn a_replay_scores_under_the_melodia_windows_and_gauges() {
    let mut fixture = Fixture::new(CHART);
    // COOL (0 ms), GREAT (+50 ms), GOOD (-100 ms) and a note nobody hit.
    let slot = fixture.replay("one", &[Some(0), Some(50), Some(-100), None]);
    fixture.add_slot(&slot);
    let summary = fixture.rescore();
    assert_eq!((summary.total, summary.rescored, summary.failed.len()), (1, 1, 0), "{summary:?}");

    let best = fixture.score_db.best_scores_for_charts(&[fixture.melodia_key()]).unwrap().remove(0);
    // 300 + 150 + 41 and the MISS: BP is BAD + MISS only.
    assert_eq!(best.ex_score, 491);
    assert_eq!(best.bp, 1);
    // HAZARD takes one MISS and survives: the lamp is HAZARD CLEAR.
    assert_eq!(best.clear_type, "HazardClear");
    // A rescored row records the chart's maximum: four notes, no long notes.
    assert_eq!(best.melodia_max_score, Some(1_200));
    // The Beatoraja slot is untouched and the new row is marked as rescored.
    assert_eq!(fixture.rescored_rows(), 1);
    let melodia_slots = fixture.score_db.replay_slots_for_chart(fixture.melodia_key()).unwrap();
    assert!(melodia_slots.iter().any(Option::is_some), "a Melodia replay slot was filled");
}

#[test]
fn a_rescored_good_adds_to_the_combo_as_in_live_play() {
    use bmz_core::judge::{Judge, TimingSide};
    assert_eq!(melodia_rule_version(), MELODIA_BASE_RULE_VERSION);
    let mut fixture = Fixture::new(CHART);
    // COOL, GOOD, GOOD, COOL.
    let slot = fixture.replay("goods", &[Some(0), Some(-100), Some(100), Some(0)]);
    fixture.add_slot(&slot);
    assert_eq!(fixture.rescore().rescored, 1);
    let mut live = bmz_gameplay::score::ScoreState::for_rule_mode(
        bmz_core::lane::KeyMode::K7,
        RuleMode::Melodia,
    );
    for (i, judge) in
        [Judge::PGreat, Judge::Good, Judge::Good, Judge::PGreat].into_iter().enumerate()
    {
        live.apply(&bmz_gameplay::judge::model::JudgementEvent {
            note_id: Some(bmz_core::ids::NoteId(i as u32)),
            lane: bmz_core::lane::Lane::Key1,
            judge,
            side: TimingSide::Slow,
            delta: TimeUs(0),
            time: fixture.note_times[i],
            affects_score: true,
            advances_score: true,
        });
    }
    let best = melodia_best(&fixture);
    assert_eq!(best.ex_score, live.ex_score());
    assert_eq!((live.max_combo, best.max_combo), (4, 4));
    assert_eq!(best.clear_type, "FullCombo");
}

#[test]
fn a_perfect_replay_is_excellent() {
    let mut fixture = Fixture::new(CHART);
    let slot = fixture.replay("perfect", &[Some(0), Some(10), Some(-20), Some(0)]);
    fixture.add_slot(&slot);
    fixture.rescore();
    let best = fixture.score_db.best_scores_for_charts(&[fixture.melodia_key()]).unwrap().remove(0);
    assert_eq!((best.ex_score, best.bp), (1200, 0));
    assert_eq!(best.clear_type, "Max");
}

#[test]
fn an_earlier_melodia_slot_in_another_ln_bucket_is_rescored_into_the_current_one() {
    let mut fixture = Fixture::new(CHART);
    let slot = fixture.replay("old", &[Some(0), Some(0), Some(0), Some(0)]);
    // A Melodia play recorded before the long note setting was fixed: the AutoLn bucket.
    let old = ReplaySlotRecord { rule_mode: RuleMode::Melodia, ..slot.clone() };
    fixture.add_slot(&old);
    let summary = fixture.rescore();
    assert_eq!((summary.total, summary.rescored), (1, 1), "{summary:?}");
    let best = fixture.score_db.best_scores_for_charts(&[fixture.melodia_key()]).unwrap().remove(0);
    assert_eq!(best.ex_score, 1200);
    assert_eq!(best.ln_policy, LnScorePolicy::ForceHcn);
    // The old slot is still there, and a slot already in the current bucket is not taken again.
    let old_key = ScoreKey::with_options(
        fixture.sha,
        LnScorePolicy::AutoLn,
        crate::select_options::DoubleOptionScoreBucket::Off,
        RuleMode::Melodia,
    );
    assert!(fixture.score_db.replay_slots_for_chart(old_key).unwrap().iter().any(Option::is_some));
    let again = fixture.rescore();
    assert_eq!(again.total, 1, "{again:?}");
    assert_eq!(again.rescored, 0, "{again:?}");
    assert_eq!(again.unchanged, 1, "{again:?}");
}

fn melodia_best(fixture: &Fixture) -> crate::storage::score_db::BestScoreSummary {
    fixture.score_db.best_scores_for_charts(&[fixture.melodia_key()]).unwrap().remove(0)
}

#[test]
fn a_rescore_under_new_rules_replaces_the_old_rescored_rows_and_rebuilds_the_best() {
    let mut fixture = Fixture::new(CHART);
    let slot = fixture.replay("rules", &[Some(0), Some(0), Some(0), Some(0)]);
    fixture.add_slot(&slot);
    assert_eq!(fixture.rescore().rescored, 1);
    assert_eq!(melodia_best(&fixture).ex_score, 1200);
    // The row was judged under an older rule that scored more, so the best is out of reach now.
    fixture
        .score_db
        .conn()
        .execute(
            "UPDATE score_history SET melodia_rule_version = 1, ex_score = 2000 WHERE source_kind = 'Rescored'",
            [],
        )
        .unwrap();
    fixture
        .score_db
        .conn()
        .execute("UPDATE score_best SET ex_score = 2000 WHERE rule_mode = 'Melodia'", [])
        .unwrap();
    let summary = fixture.rescore();
    assert_eq!(summary.rescored, 1, "{summary:?}");
    // The best is the new result, not the larger old one, and there is one rescored row.
    assert_eq!(melodia_best(&fixture).ex_score, 1200);
    assert_eq!(fixture.rescored_rows(), 1);
    let version: i64 = fixture
        .score_db
        .conn()
        .query_row(
            "SELECT melodia_rule_version FROM score_history WHERE source_kind = 'Rescored'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(version, i64::from(melodia_rule_version()));
    // No play was counted by any of it.
    assert_eq!(melodia_best(&fixture).play_count, 0);
}

#[test]
fn a_rescore_cancelled_after_dropping_old_rows_leaves_a_consistent_database() {
    let mut fixture = Fixture::new(CHART);
    let slot = fixture.replay("cancel", &[Some(0), Some(0), Some(0), Some(0)]);
    fixture.add_slot(&slot);
    fixture.rescore();
    fixture
        .score_db
        .conn()
        .execute(
            "UPDATE score_history SET melodia_rule_version = 1 WHERE source_kind = 'Rescored'",
            [],
        )
        .unwrap();
    let mut ctx = RescoreContext {
        library: &fixture.library,
        score_db: &mut fixture.score_db,
        paths: &fixture.paths,
        profile: &fixture.profile,
    };
    let summary = rescore_all(&mut ctx, &AtomicBool::new(true), |_, _| {}).unwrap();
    assert!(summary.cancelled);
    // The stale row and its best are gone together, with nothing dangling.
    assert_eq!(fixture.rescored_rows(), 0);
    assert!(fixture.score_db.best_scores_for_charts(&[fixture.melodia_key()]).unwrap().is_empty());
    let dangling: i64 = fixture
        .score_db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM score_best b WHERE b.best_score_history_id IS NOT NULL
             AND NOT EXISTS (SELECT 1 FROM score_history h WHERE h.id = b.best_score_history_id)",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(dangling, 0);
    // The next rescore fills it again.
    assert_eq!(fixture.rescore().rescored, 1);
    assert_eq!(melodia_best(&fixture).ex_score, 1200);
}

#[test]
fn rescoring_twice_does_not_add_a_second_row() {
    let mut fixture = Fixture::new(CHART);
    let slot = fixture.replay("again", &[Some(0), Some(0), Some(0), Some(0)]);
    fixture.add_slot(&slot);
    let first = fixture.rescore();
    assert_eq!(first.rescored, 1);
    let second = fixture.rescore();
    assert_eq!((second.rescored, second.unchanged), (0, 1), "{second:?}");
    assert_eq!(fixture.rescored_rows(), 1);
}

#[test]
fn the_best_only_moves_up() {
    let mut fixture = Fixture::new(CHART);
    let good = fixture.replay("good", &[Some(0), Some(0), Some(0), Some(0)]);
    let worse = fixture.replay("worse-one", &[Some(0), Some(50), None, None]);
    fixture.add_slot(&good);
    fixture.add_slot(&ReplaySlotRecord { slot: 3, ..worse });
    let summary = fixture.rescore();
    assert_eq!(summary.rescored, 2, "{summary:?}");
    assert_eq!(fixture.rescored_rows(), 2);
    let best = fixture.score_db.best_scores_for_charts(&[fixture.melodia_key()]).unwrap().remove(0);
    assert_eq!(best.ex_score, 1200);
}

#[test]
fn a_rescore_does_not_raise_any_play_count() {
    let mut fixture = Fixture::new(CHART);
    let first = fixture.replay("first", &[Some(0), Some(50), None, None]);
    let second = fixture.replay("second", &[Some(0), Some(0), Some(0), Some(0)]);
    fixture.add_slot(&first);
    fixture.add_slot(&ReplaySlotRecord { slot: 3, ..second });
    let summary = fixture.rescore();
    assert_eq!(summary.rescored, 2, "{summary:?}");
    let conn = fixture.score_db.conn();
    let (plays, clears): (i64, i64) = conn
        .query_row(
            "SELECT COALESCE(SUM(play_count), 0), COALESCE(SUM(clear_count), 0) FROM score_best",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!((plays, clears), (0, 0));
    let (stat_plays, stat_clears, playtime): (i64, i64, i64) = conn
        .query_row(
            "SELECT COALESCE(SUM(play_count), 0), COALESCE(SUM(clear_count), 0),
                    COALESCE(SUM(playtime_seconds), 0) FROM player_stats",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!((stat_plays, stat_clears, playtime), (0, 0, 0));
    assert_eq!(fixture.score_db.daily_player_stats_between(0, i64::MAX).unwrap().play_count, 0);
    // The best and the lamp still moved.
    let best = fixture.score_db.best_scores_for_charts(&[fixture.melodia_key()]).unwrap().remove(0);
    assert_eq!(best.ex_score, 1200);
}

#[test]
fn replays_that_cannot_be_rescored_are_skipped_with_a_reason() {
    let mut fixture = Fixture::new(CHART);
    // A chart the library does not know.
    let mut missing = fixture.replay("missing", &[Some(0), None, None, None]);
    missing.chart_sha256 = [9; 32];
    // A replay whose play used assist.
    let assisted = fixture.replay("assisted", &[Some(0), Some(0), None, None]);
    fixture.add_slot(&ReplaySlotRecord { slot: 1, ..assisted.clone() });
    fixture
        .score_db
        .conn()
        .execute(
            "INSERT INTO score_history (chart_sha256, played_at, clear_type, gauge_type, gauge_value,
             total_notes, ex_score, bp, cb, max_combo, fast_pgreat, slow_pgreat, fast_great, slow_great,
             fast_good, slow_good, fast_bad, slow_bad, fast_poor, slow_poor, fast_empty_poor,
             slow_empty_poor, gauge_option, assist_mask, autoplay, replay_path)
             VALUES (?1, 1, 'Normal', 'Normal', 50, 4, 2, 0, 0, 1, 0,0,0,0,0,0,0,0,0,0,0,0, '', 1, 0, ?2)",
            rusqlite::params![crate::storage::common::hash_to_hex(&fixture.sha), assisted.replay_path],
        )
        .unwrap();
    // A replay file that is gone.
    let gone = fixture.replay("gone", &[Some(0), None, None, None]);
    std::fs::remove_file(fixture.root.join(&gone.replay_path)).unwrap();
    fixture.add_slot(&ReplaySlotRecord { slot: 2, ..gone });
    // A replay of a LN policy Melodia does not take.
    fixture.add_slot(&ReplaySlotRecord { chart_sha256: [9; 32], slot: 0, ..missing });
    let summary = fixture.rescore();
    assert_eq!(summary.rescored, 0, "{summary:?}");
    assert_eq!(summary.skipped.get(&SkipReason::Assist), Some(&1), "{summary:?}");
    assert_eq!(summary.skipped.get(&SkipReason::ReplayUnreadable), Some(&2), "{summary:?}");
    assert_eq!(fixture.rescored_rows(), 0);
}

#[test]
fn only_the_melodia_key_modes_are_rescored() {
    for (mode, expected) in [
        (KeyMode::K4, true),
        (KeyMode::K5, true),
        (KeyMode::K6, true),
        (KeyMode::K7, true),
        (KeyMode::K8, true),
        (KeyMode::K9, true),
        (KeyMode::K10, true),
        (KeyMode::K14, true),
        (KeyMode::K24, false),
        (KeyMode::K48, false),
    ] {
        assert_eq!(melodia_plays(mode), expected, "{mode:?}");
    }
    assert_eq!(ln_setting_for(LnScorePolicy::ForceHln), None);
    assert_eq!(ln_setting_for(LnScorePolicy::ForceCn), Some(LnPolicySetting::ForceCn));
}

#[test]
fn a_cancelled_rescore_stops_between_replays() {
    let mut fixture = Fixture::new(CHART);
    let slot = fixture.replay("cancel", &[Some(0), Some(0), Some(0), Some(0)]);
    fixture.add_slot(&slot);
    let mut ctx = RescoreContext {
        library: &fixture.library,
        score_db: &mut fixture.score_db,
        paths: &fixture.paths,
        profile: &fixture.profile,
    };
    let summary = rescore_all(&mut ctx, &AtomicBool::new(true), |_, _| {}).unwrap();
    assert!(summary.cancelled);
    assert_eq!(summary.rescored, 0);
}

#[test]
fn a_rescore_judges_an_older_melodia_play_again_and_keeps_its_row() {
    let mut fixture = Fixture::new(CHART);
    let slot = fixture.replay("live", &[Some(0), Some(0), Some(0), Some(0)]);
    let mut live =
        crate::storage::score_db::fixture_score_record(2, bmz_core::clear::ClearType::Easy);
    live.chart_sha256 = fixture.sha;
    live.rule_mode = "Melodia".to_string();
    live.ln_policy = slot.ln_policy;
    live.played_at = slot.played_at;
    live.replay_path = slot.replay_path.clone();
    let live_id = fixture.score_db.insert_score(&live).unwrap();
    fixture
        .score_db
        .conn()
        .execute("UPDATE score_history SET melodia_rule_version = 0 WHERE id = ?1", [live_id])
        .unwrap();

    let summary = fixture.rescore();
    assert_eq!((summary.total, summary.rescored), (1, 1), "{summary:?}");
    let versions: Vec<(String, i32)> = {
        let mut stmt = fixture
            .score_db
            .conn()
            .prepare("SELECT source_kind, melodia_rule_version FROM score_history ORDER BY id")
            .unwrap();
        stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    assert_eq!(
        versions,
        vec![("Local".to_string(), 0), ("Rescored".to_string(), melodia_rule_version())]
    );
    assert_eq!(melodia_best(&fixture).ex_score, 1200);
}

/// A course record of one stage over the fixture chart, with that stage's replay.
fn add_course(fixture: &mut Fixture, replay_path: &str) -> i64 {
    let record = CourseScoreInsert {
        folder_ir_disabled: false,
        freq_semitones: None,
        course_hash: "course".to_string(),
        ln_policy: LnScorePolicy::AutoLn,
        rule_mode: RuleMode::Beatoraja,
        source: "test".to_string(),
        course_key: "key".to_string(),
        title: "Course".to_string(),
        kind: "Dan".to_string(),
        constraints_json: "[]".to_string(),
        chart_sha256s_json: "[]".to_string(),
        ex_score: 5,
        max_ex_score: 8,
        clear_type: "Normal".to_string(),
        gauge_type: "Class".to_string(),
        gauge_value: 12.0,
        max_combo: 2,
        bp: 1,
        course_failed: false,
        course_clear: true,
        arrange: "Normal".to_string(),
        trophies_json: "[]".to_string(),
        played_at: 1_700_000_100,
        charts: vec![CourseScoreChartRecord {
            position: 0,
            chart_sha256: fixture.sha,
            ex_score: 5,
            max_combo: 2,
            clear_type: "Normal".to_string(),
            gauge_value: 12.0,
        }],
        replays: vec![CourseReplayRecord {
            position: 0,
            chart_sha256: fixture.sha,
            replay_path: replay_path.to_string(),
        }],
        achieved_trophies: Vec::new(),
    };
    fixture.score_db.insert_course_score(&record).unwrap()
}

/// Every column of the course tables, as text.
fn course_rows(fixture: &Fixture) -> Vec<String> {
    let mut rows = Vec::new();
    for table in ["course_scores", "course_score_charts", "course_replays"] {
        let mut stmt = fixture.score_db.conn().prepare(&format!("SELECT * FROM {table}")).unwrap();
        let columns = stmt.column_count();
        let mut query = stmt.query([]).unwrap();
        while let Some(row) = query.next().unwrap() {
            let values: Vec<String> = (0..columns)
                .map(|i| format!("{:?}", row.get::<_, rusqlite::types::Value>(i).unwrap()))
                .collect();
            rows.push(values.join("|"));
        }
    }
    rows
}

#[test]
fn a_course_stage_replay_is_rescored_as_a_single_chart_play() {
    let mut fixture = Fixture::new(CHART);
    let slot = fixture.replay("stage", &[Some(0), Some(50), Some(-100), None]);
    // The course took GOOD away. The single-chart play gives it back.
    let path = fixture.root.join(&slot.replay_path);
    let mut file = crate::storage::replay::load_replay(&path).unwrap();
    let mut rates = bmz_gameplay::judge::window::JudgeWindowRates::default();
    rates.keys[2] = 0;
    file.judge_window_rates = Some(rates);
    save_replay(&path, &file).unwrap();
    add_course(&mut fixture, &slot.replay_path);
    let before = course_rows(&fixture);

    let summary = fixture.rescore();
    assert_eq!((summary.total, summary.rescored, summary.failed.len()), (1, 1, 0), "{summary:?}");
    assert_eq!(fixture.rescored_rows(), 1);
    // The same result as the single-chart replay of the same keys, which starts at 100%.
    let best = melodia_best(&fixture);
    assert_eq!((best.ex_score, best.bp), (491, 1));
    assert_eq!(best.clear_type, "HazardClear");
    let (replay_path, course_id): (String, Option<i64>) = fixture
        .score_db
        .conn()
        .query_row(
            "SELECT replay_path, course_score_id FROM score_history
             WHERE source_kind = 'Rescored'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert!(fixture.root.join(replay_path).is_file());
    assert_eq!(course_id, None);

    let again = fixture.rescore();
    assert_eq!((again.total, again.rescored, again.unchanged), (1, 0, 1), "{again:?}");
    assert_eq!(fixture.rescored_rows(), 1);
    assert_eq!(course_rows(&fixture), before);
    assert!(fixture.root.join(&slot.replay_path).is_file());
}

/// A history row of a course stage that no course record holds.
fn add_stage_history(fixture: &mut Fixture, slot: &ReplaySlotRecord, assist_mask: u32) {
    let mut record =
        crate::storage::score_db::fixture_score_record(2, bmz_core::clear::ClearType::NoPlay);
    record.chart_sha256 = fixture.sha;
    record.ln_policy = slot.ln_policy;
    record.played_at = slot.played_at;
    record.replay_path = slot.replay_path.clone();
    record.assist_mask = assist_mask;
    fixture
        .score_db
        .insert_score_with_mode(&record, crate::storage::score_db::ScoreInsertMode::CourseStage)
        .unwrap();
}

#[test]
fn a_stage_of_an_unfinished_course_is_rescored_from_the_history() {
    let mut fixture = Fixture::new(CHART);
    let slot = fixture.replay("unfinished", &[Some(0), Some(0), Some(0), Some(0)]);
    add_stage_history(&mut fixture, &slot, 0);
    let summary = fixture.rescore();
    assert_eq!((summary.total, summary.rescored), (1, 1), "{summary:?}");
    assert_eq!(melodia_best(&fixture).ex_score, 1200);
}

#[test]
fn a_course_stage_with_assist_is_skipped() {
    let mut fixture = Fixture::new(CHART);
    let slot = fixture.replay("assisted-stage", &[Some(0), Some(0), Some(0), Some(0)]);
    add_stage_history(&mut fixture, &slot, 1);
    add_course(&mut fixture, &slot.replay_path);
    let summary = fixture.rescore();
    assert_eq!((summary.total, summary.rescored), (1, 0), "{summary:?}");
    assert_eq!(summary.skipped.get(&SkipReason::Assist), Some(&1), "{summary:?}");
    assert_eq!(fixture.rescored_rows(), 0);
}

/// Forty taps on KEY1, a quarter of a second apart, from 2.0 s.
const LONG_CHART: &str = "#TITLE Stage fixture\n#BPM 120\n#WAV01 a.wav\n\
#00111:0101010101010101\n#00211:0101010101010101\n#00311:0101010101010101\n\
#00411:0101010101010101\n#00511:0101010101010101\n";

/// Plays `input` and finishes it the way a live play does, as a course stage or on its own.
/// `stop_us` empties the course gauge at that chart time.
fn live_play(
    fixture: &mut Fixture,
    input: &ReplaySlotRecord,
    rates: Option<bmz_gameplay::judge::window::JudgeWindowRates>,
    mode: FinishResultMode,
    stop_us: Option<i64>,
) -> FinishedPlaySession {
    let mut file =
        crate::storage::replay::load_replay(&fixture.root.join(&input.replay_path)).unwrap();
    file.judge_window_rates = rates;
    let mut profile = fixture.profile.clone();
    profile.play.rule_mode = RuleMode::Melodia;
    profile.play.ln_mode_policy = LnPolicySetting::ForceHcn;
    profile.activate_play_mode(KeyMode::K7);
    let chart_id =
        fixture.library.preferred_chart_metadata(fixture.sha).unwrap().remove(0).chart.chart_id;
    let mut options = crate::app::offline_play_options(&profile);
    options.rule_mode = RuleMode::Melodia;
    let probe = prepare_play_chart(&fixture.library, chart_id, &options, false).unwrap();
    crate::video_export::apply_replay_play_options(&mut options, &profile, &probe.chart, &file)
        .unwrap();
    let prepared = prepare_play_chart(&fixture.library, chart_id, &options, false).unwrap();
    let preloaded = preload_prepared_play_chart_silent(prepared, &options).unwrap();
    let mut play = build_prepared_play_session_from_preloaded(
        preloaded,
        &profile,
        options,
        Box::new(NullInputBackend),
    );
    let session = &mut play.session;
    session.offsets.input_offset_us = 0;
    session.input_offset_auto_adjust_enabled = false;
    session.input_offset_auto_adjust = None;
    match stop_us {
        None => run_headless(session).unwrap(),
        Some(stop) => {
            let frames = Arc::new(AtomicU64::new(0));
            session.audio_clock =
                AudioClock::with_position(48_000, 0, -COUNTDOWN_US, frames.clone(), false);
            session.audio_clock.running = true;
            let mut queue = ScheduledSoundQueue::new();
            while session.audio_clock.now().0 < stop {
                frames.fetch_add(FRAME_STEP, Ordering::Relaxed);
                advance_offline_session_frame(session, &mut queue);
                queue.drain_in_request_order().for_each(drop);
            }
            session.state = PlayState::Failed;
        }
    }
    // The input came from a player, not from a replay.
    session.replay_player = None;
    session.replay_recorder.events = file.events.clone();
    crate::storage::migration::migrate_network_db(&fixture.paths.network_db).unwrap();
    let mut network =
        crate::storage::network_db::NetworkDatabase::open(&fixture.paths.network_db).unwrap();
    let key = fixture.melodia_key();
    crate::screens::play_finish::finish_session_result(
        &mut fixture.score_db,
        &mut network,
        FinishSessionResultRequest {
            ir_privacy: None,
            profile_paths: &fixture.paths,
            replay_config: &profile.replay,
            ir_config: &Default::default(),
            session: &play.session,
            played_at: 1_800_000_000,
            applied_arrange: &play.applied_arrange,
            source_ln_profile: crate::ln_policy::ChartLnProfile::from_chart(&play.session.chart),
            chart_length_ms: None,
            play_duration_ms: None,
            target_ex_score: None,
            score_key: key,
            practice_mode: false,
            finish_mode: mode,
        },
    )
    .unwrap()
}

fn record_stage(fixture: &mut Fixture, stage: &FinishedPlaySession) -> RescoreOutcome {
    let mut ctx = RescoreContext {
        library: &fixture.library,
        score_db: &mut fixture.score_db,
        paths: &fixture.paths,
        profile: &fixture.profile,
    };
    record_course_stage(&mut ctx, stage.result.chart_sha256, &stage.stored).unwrap()
}

/// The result columns of the newest history row of a source kind.
fn result_row(fixture: &Fixture, source_kind: &str) -> Vec<String> {
    fixture
        .score_db
        .conn()
        .query_row(
            "SELECT clear_type, gauge_type, gauge_value, ex_score, bp, cb, max_combo,
                    fast_pgreat + slow_pgreat, fast_great + slow_great, fast_good + slow_good,
                    fast_bad + slow_bad, fast_poor + slow_poor, melodia_rule_version
             FROM score_history WHERE source_kind = ?1 ORDER BY id DESC LIMIT 1",
            [source_kind],
            |row| {
                (0..13)
                    .map(|i| Ok(format!("{:?}", row.get::<_, rusqlite::types::Value>(i)?)))
                    .collect()
            },
        )
        .unwrap()
}

fn history_rows(fixture: &Fixture) -> i64 {
    fixture
        .score_db
        .conn()
        .query_row("SELECT COUNT(*) FROM score_history", [], |row| row.get(0))
        .unwrap()
}

/// Every note on time except one GOOD and several notes nobody hit.
fn hard_offsets() -> Vec<Option<i64>> {
    let mut offsets = vec![Some(0); 40];
    offsets[5] = Some(-100);
    for index in (10..40).step_by(3) {
        offsets[index] = None;
    }
    offsets
}

#[test]
fn a_live_course_stage_records_the_single_chart_result_once() {
    // The play of the same input on its own.
    let mut alone = Fixture::new(LONG_CHART);
    let input = alone.replay("alone", &hard_offsets());
    live_play(&mut alone, &input, None, FinishResultMode::Normal, None);
    let expected = result_row(&alone, "Local");

    let mut fixture = Fixture::new(LONG_CHART);
    let input = fixture.replay("stage", &hard_offsets());
    // The course takes GOOD away.
    let mut rates = bmz_gameplay::judge::window::JudgeWindowRates::default();
    rates.keys[2] = 0;
    let stage = live_play(&mut fixture, &input, Some(rates), FinishResultMode::CourseStage, None);
    assert_eq!(melodia_best(&fixture).clear_type, "NoPlay");
    add_course(&mut fixture, &stage.stored.replay_path);
    let course_before = course_rows(&fixture);

    assert_eq!(record_stage(&mut fixture, &stage), RescoreOutcome::Rescored);
    let recorded = result_row(&fixture, "Rescored");
    assert_eq!(recorded, expected);
    let best = melodia_best(&fixture);
    assert_eq!(best.clear_type, "Hard", "{recorded:?}");
    assert_eq!(best.play_count, 1, "the stage already counted the play");
    assert_eq!(course_rows(&fixture), course_before);

    let rows = history_rows(&fixture);
    assert_eq!(rows, 2);
    assert_eq!(record_stage(&mut fixture, &stage), RescoreOutcome::Unchanged);
    let summary = fixture.rescore();
    assert_eq!((summary.rescored, summary.unchanged), (0, 1), "{summary:?}");
    assert_eq!(history_rows(&fixture), rows);
}

#[test]
fn a_course_stage_is_recorded_with_replay_saving_off() {
    let mut fixture = Fixture::new(LONG_CHART);
    fixture.profile.replay.auto_save = false;
    let input = fixture.replay("unsaved", &hard_offsets());
    let stage = live_play(&mut fixture, &input, None, FinishResultMode::CourseStage, None);
    assert!(stage.stored.replay_path.is_empty());
    assert_eq!(record_stage(&mut fixture, &stage), RescoreOutcome::Rescored);
    assert_eq!(melodia_best(&fixture).clear_type, "Hard");
}

#[test]
fn a_stage_the_course_gauge_stopped_is_recorded_as_a_stopped_play() {
    let mut fixture = Fixture::new(LONG_CHART);
    let input = fixture.replay("failed-stage", &vec![Some(0); 40]);
    // The gauge empties after the twelfth note.
    let stop = fixture.note_times[11].0 + 100_000;
    let stage = live_play(&mut fixture, &input, None, FinishResultMode::CourseStage, Some(stop));
    assert_eq!(record_stage(&mut fixture, &stage), RescoreOutcome::Rescored);
    let best = melodia_best(&fixture);
    assert_eq!(best.clear_type, "Failed");
    assert_eq!((best.ex_score, best.bp), (12 * 300, 28));
    let summary = fixture.rescore();
    assert_eq!((summary.rescored, summary.unchanged), (0, 1), "{summary:?}");
    assert_eq!(history_rows(&fixture), 2);
}

#[test]
fn an_older_replay_that_ended_well_before_the_last_note_is_a_stopped_play() {
    let mut fixture = Fixture::new(LONG_CHART);
    let slot = fixture.replay("legacy-stage", &vec![Some(0); 40]);
    let path = fixture.root.join(&slot.replay_path);
    let mut file = crate::storage::replay::load_replay(&path).unwrap();
    file.kaleid = Some(bmz_chart::kaleid::KaleidPlayEvidence {
        ended_at: TimeUs(fixture.note_times[11].0 + 100_000),
        ..Default::default()
    });
    save_replay(&path, &file).unwrap();
    add_stage_history(&mut fixture, &slot, 0);
    assert_eq!(fixture.rescore().rescored, 1);
    let best = melodia_best(&fixture);
    assert_eq!((best.clear_type.as_str(), best.ex_score), ("Failed", 12 * 300));
}

#[test]
fn a_rescored_replay_copy_keeps_the_start_margin_flag() {
    let mut fixture = Fixture::new(CHART);
    let slot = fixture.replay("imported", &[Some(0), Some(0), Some(0), Some(0)]);
    let path = fixture.root.join(&slot.replay_path);
    let mut file = crate::storage::replay::load_replay(&path).unwrap();
    file.input_excludes_start_margin = true;
    save_replay(&path, &file).unwrap();
    fixture.add_slot(&slot);
    assert_eq!(fixture.rescore().rescored, 1);
    let copy: String = fixture
        .score_db
        .conn()
        .query_row(
            "SELECT replay_path FROM score_history WHERE source_kind = 'Rescored'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_ne!(copy, slot.replay_path);
    let copy = crate::storage::replay::load_replay(&fixture.root.join(copy)).unwrap();
    assert!(copy.input_excludes_start_margin);
}

/// Two taps on KEY1 in measure 1 (2.0, 3.0 s) and two in measure 2 (4.0, 5.0 s).
const TWO_MEASURES: &str =
    "#TITLE Splits fixture\n#BPM 120\n#WAV01 a.wav\n#00111:0101\n#00211:0101\n";

#[test]
fn a_rescore_fills_sum_of_best_with_the_best_of_each_measure() {
    let mut fixture = Fixture::new(TWO_MEASURES);
    let first = fixture.replay("first", &[Some(0), Some(0), None, None]);
    let second = fixture.replay("second-one", &[None, None, Some(0), Some(0)]);
    fixture.add_slot(&first);
    fixture.add_slot(&second);
    let summary = fixture.rescore();
    assert_eq!(summary.rescored, 2, "{summary:?}");
    let key = fixture.melodia_key();
    assert_eq!(melodia_best(&fixture).ex_score, 600);
    assert_eq!(fixture.score_db.melodia_sum_of_best(key).unwrap(), Some(1_200));
    let bests = fixture.score_db.melodia_measure_bests(key).unwrap().unwrap();
    assert_eq!(bests.iter().filter(|best| **best == 600).count(), 2, "{bests:?}");
    // the select screen reads it with the best
    assert_eq!(melodia_best(&fixture).melodia_sum_of_best, Some(1_200));
    // the first play set the best score, so its measures are the PERSONAL BEST run
    let pb = fixture.score_db.melodia_pb_measures(key).unwrap().unwrap();
    assert_eq!(pb.iter().filter(|m| **m == 600).count(), 1, "{pb:?}");
    assert_eq!(bmz_gameplay::splits::sum_of_best(&pb), 600);
    // a second rescore judges nothing new into it
    let again = fixture.rescore();
    assert_eq!(again.splits_filled, 0, "{again:?}");
    assert_eq!(fixture.score_db.melodia_sum_of_best(key).unwrap(), Some(1_200));
}

#[test]
fn a_rescore_fills_sum_of_best_from_current_melodia_plays_once() {
    let mut fixture = Fixture::new(TWO_MEASURES);
    let slot = fixture.replay("live", &[Some(0), Some(0), Some(0), None]);
    let mut live =
        crate::storage::score_db::fixture_score_record(2, bmz_core::clear::ClearType::Easy);
    live.chart_sha256 = fixture.sha;
    live.rule_mode = "Melodia".to_string();
    live.ln_policy = slot.ln_policy;
    live.played_at = slot.played_at;
    live.replay_path = slot.replay_path.clone();
    let live_id = fixture.score_db.insert_score(&live).unwrap();
    fixture
        .score_db
        .conn()
        .execute(
            "UPDATE score_history SET melodia_rule_version = ?2 WHERE id = ?1",
            [live_id, i64::from(melodia_rule_version())],
        )
        .unwrap();
    let key =
        ScoreKey::with_options(fixture.sha, slot.ln_policy, slot.double_option, RuleMode::Melodia);
    assert_eq!(fixture.score_db.melodia_sum_of_best(key).unwrap(), None);
    let summary = fixture.rescore();
    assert_eq!((summary.splits_filled, summary.rescored), (1, 0), "{summary:?}");
    assert_eq!(fixture.score_db.melodia_sum_of_best(key).unwrap(), Some(900));
    assert!(fixture.score_db.melodia_pb_measures(key).unwrap().is_some());
    let again = fixture.rescore();
    assert_eq!(again.splits_filled, 0, "{again:?}");
}

#[test]
fn the_default_rule_has_the_base_version_and_a_changed_value_another() {
    let default = MelodiaRule::default();
    assert_eq!(rule_version_of(&default), MELODIA_BASE_RULE_VERSION);
    let grace = MelodiaRule { long_note_end_grace_ms: 100, ..default.clone() };
    let mut gauge = default.clone();
    gauge.gauge.hard.miss = 8.0;
    let versions = [rule_version_of(&grace), rule_version_of(&gauge)];
    assert!(versions.iter().all(|version| *version >= MELODIA_CUSTOM_RULE_VERSIONS));
    assert_ne!(versions[0], versions[1]);
    assert_eq!(rule_version_of(&grace), versions[0]);
}
