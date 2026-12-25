use super::*;
use crate::rescore::melodia_rule_version;

fn open() -> ScoreDatabase {
    let mut conn = Connection::open_in_memory().unwrap();
    configure_connection(&conn).unwrap();
    run_migrations(&mut conn, SCORE_MIGRATIONS).unwrap();
    ScoreDatabase { conn }
}

fn melodia(ex_score: u32, clear: ClearType) -> ScoreRecord {
    let mut record = record(ex_score, clear);
    record.rule_mode = "Melodia".into();
    record
}

fn key(rule: RuleMode) -> ScoreKey {
    ScoreKey::with_options([7; 32], LnScorePolicy::ForceLn, DoubleOptionScoreBucket::Off, rule)
}

fn version_of(db: &ScoreDatabase, id: i64) -> i32 {
    db.conn()
        .query_row("SELECT melodia_rule_version FROM score_history WHERE id = ?1", [id], |row| {
            row.get(0)
        })
        .unwrap()
}

fn best(db: &ScoreDatabase, rule: RuleMode) -> Option<BestScoreSummary> {
    db.best_scores_for_charts(&[key(rule)]).unwrap().pop()
}

#[test]
fn a_live_melodia_play_is_stamped_with_the_rule_version() {
    let mut db = open();
    let id = db.insert_score(&melodia(100, ClearType::Normal)).unwrap();
    assert_eq!(version_of(&db, id), melodia_rule_version());
    let other = db.insert_score(&record(100, ClearType::Normal)).unwrap();
    assert_eq!(version_of(&db, other), 0);
    let history = db.chart_history([7; 32], 10).unwrap();
    assert_eq!(history.len(), 2);
    assert!(history.iter().any(|row| row.melodia_rule_version == melodia_rule_version()));
}

#[test]
fn a_version_bump_rebuild_drops_older_melodia_bests_and_leaves_other_rules() {
    let mut db = open();
    db.insert_score(&melodia(200, ClearType::Hard)).unwrap();
    db.insert_score(&record(150, ClearType::Easy)).unwrap();

    assert!(sync_melodia_bests(db.conn_mut(), melodia_rule_version() + 1).unwrap());
    assert!(best(&db, RuleMode::Melodia).is_none());
    let other = best(&db, RuleMode::Beatoraja).unwrap();
    assert_eq!((other.ex_score, other.play_count), (150, 1));
    // The old row stays in the history.
    assert_eq!(db.chart_history([7; 32], 10).unwrap().len(), 2);
    // The same version again rebuilds nothing.
    assert!(!sync_melodia_bests(db.conn_mut(), melodia_rule_version() + 1).unwrap());

    // Going back brings the best back from the history.
    assert!(sync_melodia_bests(db.conn_mut(), melodia_rule_version()).unwrap());
    let again = best(&db, RuleMode::Melodia).unwrap();
    assert_eq!((again.ex_score, again.clear_type.as_str()), (200, "Hard"));
}

#[test]
fn melodia_bests_ignore_rows_of_an_older_version() {
    let mut db = open();
    let old = db.insert_score(&melodia(400, ClearType::ExHard)).unwrap();
    db.conn()
        .execute("UPDATE score_history SET melodia_rule_version = 0 WHERE id = ?1", [old])
        .unwrap();
    // An upgraded database has no built version yet.
    assert!(sync_melodia_bests(db.conn_mut(), melodia_rule_version()).unwrap());
    assert!(best(&db, RuleMode::Melodia).is_none());

    // The next live play starts the best over, without the old lamp, miss count or plays.
    let mut play = melodia(100, ClearType::Failed);
    play.played_at += 1;
    db.insert_score(&play).unwrap();
    let new = best(&db, RuleMode::Melodia).unwrap();
    assert_eq!((new.ex_score, new.clear_type.as_str(), new.play_count), (100, "Failed", 1));
}

#[test]
fn an_older_version_replay_does_not_hold_its_slot() {
    let mut db = open();
    let mut play = melodia(400, ClearType::Hard);
    play.replay_path = "replay/old".into();
    let id = db.insert_score(&play).unwrap();
    let mut slot = sample_slot(0, 400);
    slot.replay_path = "replay/old".into();
    slot.chart_sha256 = [7; 32];
    slot.rule_mode = RuleMode::Melodia;
    db.upsert_replay_slot(&slot).unwrap();
    let key = ScoreKey::with_options([7; 32], slot.ln_policy, slot.double_option, RuleMode::Melodia);
    assert!(db.replay_slot_to_beat(key, slot.slot).unwrap().is_some());
    db.conn()
        .execute("UPDATE score_history SET melodia_rule_version = 0 WHERE id = ?1", [id])
        .unwrap();
    assert!(db.replay_slot_to_beat(key, slot.slot).unwrap().is_none());
}
