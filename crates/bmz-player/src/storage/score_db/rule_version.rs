//! The Melodia rule version of records. Bests and lamps come only from the current version.

use super::*;
use crate::rescore::{MELODIA_CUSTOM_RULE_VERSIONS, melodia_rule_version};

/// SQL to append to a WHERE clause over `alias`, a `score_history` or `course_scores` row.
/// Rows of an older Melodia version do not pass. Rows of other rules always pass. A database
/// from before score.db v57 has no version to filter by.
pub(crate) fn current_rule_condition(conn: &Connection, alias: &str) -> String {
    if conn.prepare_cached("SELECT version FROM melodia_best_version LIMIT 0").is_err()
        || conn.prepare_cached("SELECT melodia_rule_version FROM score_history LIMIT 0").is_err()
    {
        return String::new();
    }
    let version = melodia_rule_version();
    format!(
        " AND ({alias}.rule_mode <> 'Melodia' OR {alias}.melodia_rule_version =
            COALESCE((SELECT version FROM melodia_best_version WHERE id = 1), {version}))"
    )
}

/// Builds the Melodia bests again when they were built for another rule version. Call it after
/// the migrations. Returns whether anything was rebuilt.
pub(crate) fn sync_melodia_bests(conn: &mut Connection, version: i32) -> Result<bool> {
    let tx = conn.transaction()?;
    let built: Option<i32> = tx
        .query_row("SELECT version FROM melodia_best_version WHERE id = 1", [], |row| row.get(0))
        .optional()?;
    if built == Some(version) {
        return Ok(false);
    }
    // Changed rule values can change the score and tick count of a chart, so the recorded chart
    // maxima are counted again when going to or from such values.
    if version >= MELODIA_CUSTOM_RULE_VERSIONS
        || built.is_some_and(|built| built >= MELODIA_CUSTOM_RULE_VERSIONS)
    {
        tx.execute("DELETE FROM melodia_chart_max", [])?;
    }
    tx.execute(
        "INSERT INTO melodia_best_version (id, version) VALUES (1, ?1)
         ON CONFLICT(id) DO UPDATE SET version = excluded.version",
        [version],
    )?;
    // A key can have rows of this version and no best, after going back to an older version.
    tx.execute(
        "INSERT OR IGNORE INTO score_best (
            chart_sha256, ln_policy, double_option, rule_mode, clear_type, gauge_type,
            ex_score, bp, cb, max_combo, fast_pgreat, slow_pgreat, fast_great, slow_great,
            fast_good, slow_good, fast_bad, slow_bad, fast_poor, slow_poor,
            fast_empty_poor, slow_empty_poor, played_at, replay_path
         )
         SELECT DISTINCT chart_sha256, ln_policy, double_option, rule_mode, 'NoPlay', '',
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, ''
         FROM score_history
         WHERE rule_mode = 'Melodia' AND normal_best_eligible = 1 AND melodia_rule_version = ?1",
        [version],
    )?;
    let keys = {
        let mut stmt = tx.prepare(
            "SELECT chart_sha256, ln_policy, double_option FROM score_best
             WHERE rule_mode = 'Melodia'",
        )?;
        stmt.query_map([], |row| {
            Ok(ScoreKey::with_options(
                hex_to_hash::<32>(&row.get::<_, String>(0)?)?,
                ln_policy_from_row(row, 1)?,
                double_option_from_row(row, 2)?,
                RuleMode::Melodia,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
    };
    rebuild_best_for_keys(&tx, &keys)?;
    tx.commit()?;
    Ok(true)
}

impl ScoreDatabase {
    /// The replays of real Melodia plays judged under another rule version. A rescore judges
    /// them again and keeps the old rows. Course stages are left out here, they come from
    /// [`Self::course_stage_replays_to_rescore`].
    pub fn old_version_melodia_replays(&self, version: i32) -> Result<Vec<ReplaySlotRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT h.chart_sha256, h.ln_policy, h.double_option, h.replay_path, h.played_at
             FROM score_history h
             WHERE h.rule_mode = 'Melodia' AND h.source_kind = 'Local' AND h.autoplay = 0
               AND h.assist_mask = 0 AND h.normal_best_eligible = 1 AND h.replay_path <> ''
               AND h.melodia_rule_version <> ?1 AND h.course_score_id IS NULL
               AND NOT EXISTS (SELECT 1 FROM score_history_course_stages s
                               WHERE s.score_history_id = h.id)
             ORDER BY h.played_at, h.id",
        )?;
        let rows = stmt.query_map([version], |row| {
            Ok(ReplaySlotRecord {
                chart_sha256: hex_to_hash::<32>(&row.get::<_, String>(0)?)?,
                ln_policy: ln_policy_from_row(row, 1)?,
                double_option: double_option_from_row(row, 2)?,
                rule_mode: RuleMode::Melodia,
                slot: 0,
                rule: ReplaySlotRule::Always,
                replay_path: row.get(3)?,
                played_at: row.get(4)?,
                ex_score: None,
                bp: None,
                cb: None,
                max_combo: None,
                clear_rank: None,
                source_kind: ScoreSourceKind::Local,
                source_path: String::new(),
                source_fingerprint: String::new(),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// The replays of course stages, of every rule: those of saved course records, then those
    /// only the play history holds, such as the stages of a course that was not finished.
    pub fn course_stage_replays_to_rescore(&self) -> Result<Vec<CourseStageReplaySource>> {
        let mut stmt = self.conn.prepare(
            "SELECT chart_sha256, ln_policy, replay_path FROM (
                 SELECT r.chart_sha256, c.ln_policy, r.replay_path, 0 AS in_history,
                        c.played_at, c.id AS id, r.position
                 FROM course_replays r JOIN course_scores c ON c.id = r.course_score_id
                 WHERE r.replay_path <> ''
                 UNION ALL
                 SELECT h.chart_sha256, h.ln_policy, h.replay_path, 1, h.played_at, h.id, 0
                 FROM score_history h
                 WHERE h.source_kind = 'Local' AND h.replay_path <> ''
                   AND (h.course_score_id IS NOT NULL
                        OR EXISTS (SELECT 1 FROM score_history_course_stages s
                                   WHERE s.score_history_id = h.id))
             ) ORDER BY in_history, played_at, id, position",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(CourseStageReplaySource {
                chart_sha256: hex_to_hash::<32>(&row.get::<_, String>(0)?)?,
                ln_policy: ln_policy_from_row(row, 1)?,
                replay_path: row.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// The slot an automatic replay save compares against. A Melodia replay of an older rule
    /// version does not hold its slot, so it counts as empty.
    pub fn replay_slot_to_beat(&self, key: ScoreKey, slot: u8) -> Result<Option<ReplaySlotRecord>> {
        let Some(record) = self.replay_slot(key, slot)? else { return Ok(None) };
        if key.rule_mode != RuleMode::Melodia {
            return Ok(Some(record));
        }
        let current = current_rule_condition(&self.conn, "h");
        let old: bool = self.conn.query_row(
            &format!(
                "SELECT EXISTS(SELECT 1 FROM score_history h WHERE h.replay_path = ?1)
                    AND NOT EXISTS(SELECT 1 FROM score_history h WHERE h.replay_path = ?1{current})"
            ),
            [&record.replay_path],
            |row| row.get(0),
        )?;
        Ok((!old).then_some(record))
    }

    /// Like [`Self::replay_slot_to_beat`] for a course slot.
    pub fn course_replay_slot_to_beat(
        &self,
        course_hash: &str,
        ln_policy: LnScorePolicy,
        rule_mode: RuleMode,
        slot: u8,
    ) -> Result<Option<CourseReplaySlotRecord>> {
        let Some(record) = self.course_replay_slot(course_hash, ln_policy, rule_mode, slot)? else {
            return Ok(None);
        };
        let current = current_rule_condition(&self.conn, "cs");
        let holds: bool = self.conn.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM course_scores cs WHERE cs.id = ?1{current})"),
            [record.course_score_id],
            |row| row.get(0),
        )?;
        Ok(holds.then_some(record))
    }
}
