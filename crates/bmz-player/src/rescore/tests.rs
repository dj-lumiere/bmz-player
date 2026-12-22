use super::*;
use crate::storage::migration::{LIBRARY_MIGRATIONS, SCORE_MIGRATIONS, run_migrations};
use crate::storage::replay::{ReplayInputs, save_replay};
use crate::storage::score_db::{ReplaySlotRecord, ScoreDatabase};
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
        .query_row("SELECT melodia_rule_version FROM score_history WHERE source_kind = 'Rescored'", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, i64::from(MELODIA_RULE_VERSION));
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
        .execute("UPDATE score_history SET melodia_rule_version = 1 WHERE source_kind = 'Rescored'", [])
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
    let mut live = crate::storage::score_db::fixture_score_record(2, bmz_core::clear::ClearType::Easy);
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
        vec![("Local".to_string(), 0), ("Rescored".to_string(), MELODIA_RULE_VERSION)]
    );
    assert_eq!(melodia_best(&fixture).ex_score, 1200);
}
