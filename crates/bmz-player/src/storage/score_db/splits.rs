//! Melodia SUM OF BEST: the best score of each measure of a chart, per score key and rule version.

use super::*;
use crate::rescore::melodia_rule_version;

/// SUM OF BEST before and after a play was merged in, and whether the play raised it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SumOfBestUpdate {
    pub before: Option<u32>,
    pub after: u32,
    pub raised: bool,
}

impl ScoreDatabase {
    /// The best score of every measure of a chart under the current Melodia rule version, -1 for
    /// a measure no play has finished. `None` when no play was merged in.
    pub fn melodia_measure_bests(&self, key: ScoreKey) -> Result<Option<Vec<i32>>> {
        let data: Option<Vec<u8>> = self
            .conn
            .query_row(
                "SELECT data FROM melodia_measure_best
                 WHERE chart_sha256 = ?1 AND ln_policy = ?2 AND double_option = ?3 AND rule_version = ?4",
                params![
                    hash_to_hex(&key.chart_sha256),
                    key.ln_policy.as_str(),
                    key.double_option.as_str(),
                    melodia_rule_version()
                ],
                |row| row.get(0),
            )
            .optional()?;
        Ok(data.map(|data| bmz_gameplay::splits::decode(&data)))
    }

    /// The measure scores of the PERSONAL BEST play of the current rule version, `None` without them.
    pub fn melodia_pb_measures(&self, key: ScoreKey) -> Result<Option<Vec<i32>>> {
        let data: Option<Option<Vec<u8>>> = self
            .conn
            .query_row(
                "SELECT pb_data FROM melodia_measure_best
                 WHERE chart_sha256 = ?1 AND ln_policy = ?2 AND double_option = ?3 AND rule_version = ?4",
                params![
                    hash_to_hex(&key.chart_sha256),
                    key.ln_policy.as_str(),
                    key.double_option.as_str(),
                    melodia_rule_version()
                ],
                |row| row.get(0),
            )
            .optional()?;
        Ok(data.flatten().map(|data| bmz_gameplay::splits::decode(&data)))
    }

    /// SUM OF BEST of a chart, `None` when no play was merged in.
    pub fn melodia_sum_of_best(&self, key: ScoreKey) -> Result<Option<u32>> {
        Ok(self.melodia_measure_bests(key)?.map(|bests| bmz_gameplay::splits::sum_of_best(&bests)))
    }

    /// Merges the finished measures of a play (`played`, -1 for the others) into the bests, and
    /// marks `replay_path` (when not empty) as merged so the backfill does not judge it again.
    /// `personal_best` keeps the play's own measures as the PERSONAL BEST run.
    pub fn merge_melodia_measure_bests(
        &self,
        key: ScoreKey,
        played: &[i32],
        replay_path: &str,
        personal_best: bool,
    ) -> Result<SumOfBestUpdate> {
        let stored = self.melodia_measure_bests(key)?;
        let (merged, raised) = bmz_gameplay::splits::merge(stored.as_deref(), played);
        self.conn.execute(
            "INSERT INTO melodia_measure_best (chart_sha256, ln_policy, double_option, rule_version, data)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(chart_sha256, ln_policy, double_option, rule_version) DO UPDATE SET data = excluded.data",
            params![
                hash_to_hex(&key.chart_sha256),
                key.ln_policy.as_str(),
                key.double_option.as_str(),
                melodia_rule_version(),
                bmz_gameplay::splits::encode(&merged)
            ],
        )?;
        if personal_best {
            self.conn.execute(
                "UPDATE melodia_measure_best SET pb_data = ?5
                 WHERE chart_sha256 = ?1 AND ln_policy = ?2 AND double_option = ?3 AND rule_version = ?4",
                params![
                    hash_to_hex(&key.chart_sha256),
                    key.ln_policy.as_str(),
                    key.double_option.as_str(),
                    melodia_rule_version(),
                    bmz_gameplay::splits::encode(played)
                ],
            )?;
        }
        self.mark_melodia_split_source(replay_path)?;
        Ok(SumOfBestUpdate {
            before: stored.as_deref().map(bmz_gameplay::splits::sum_of_best),
            after: bmz_gameplay::splits::sum_of_best(&merged),
            raised,
        })
    }

    /// Notes that the replay file's measures are in the bests of the current rule version.
    pub fn mark_melodia_split_source(&self, replay_path: &str) -> Result<()> {
        if !replay_path.is_empty() {
            self.conn.execute(
                "INSERT OR IGNORE INTO melodia_split_sources (replay_path, rule_version) VALUES (?1, ?2)",
                params![replay_path, melodia_rule_version()],
            )?;
        }
        Ok(())
    }

    /// The replays of Melodia plays of the current rule version whose measures are not in the
    /// bests yet: plays stored before the splits existed. Course stage rows are left out, their
    /// single-chart rows (source Rescored) stand for them.
    pub fn melodia_replays_without_splits(&self) -> Result<Vec<ReplaySlotRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT h.chart_sha256, h.ln_policy, h.double_option, h.replay_path, MIN(h.played_at)
             FROM score_history h
             WHERE h.rule_mode = 'Melodia' AND h.source_kind IN ('Local', 'Rescored') AND h.autoplay = 0
               AND h.assist_mask = 0 AND h.normal_best_eligible = 1 AND h.replay_path <> ''
               AND h.melodia_rule_version = ?1 AND h.course_score_id IS NULL
               AND NOT EXISTS (SELECT 1 FROM score_history_course_stages s
                               WHERE s.score_history_id = h.id)
               AND NOT EXISTS (SELECT 1 FROM melodia_split_sources m
                               WHERE m.replay_path = h.replay_path AND m.rule_version = ?1)
             GROUP BY h.replay_path
             ORDER BY MIN(h.played_at)",
        )?;
        let rows = stmt.query_map([melodia_rule_version()], |row| {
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
}
