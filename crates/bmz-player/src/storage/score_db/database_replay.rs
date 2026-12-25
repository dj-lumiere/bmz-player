use super::*;
use crate::storage::course_score_db;

/// A stored replay of one course stage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CourseStageReplaySource {
    pub chart_sha256: [u8; 32],
    /// The policy of the course record or history row, for a replay file that names none.
    pub ln_policy: LnScorePolicy,
    pub replay_path: String,
}

pub(in crate::storage) struct CourseStageReplay {
    pub history_id: i64,
    pub played_at: i64,
    pub record: CourseReplayRecord,
}

/// A manual save can follow a stage save of the same attempt. Never replace
/// an existing history file or change a best earned by a different play.
fn link_history_replay(
    conn: &Connection,
    history_id: i64,
    chart_sha256: &[u8; 32],
    played_at: i64,
    path: &str,
) -> Result<()> {
    let linked = conn.execute(
        "UPDATE score_history SET replay_path = ?4
         WHERE id = ?1 AND chart_sha256 = ?2 AND played_at = ?3
           AND replay_path IN ('', ?4)",
        params![history_id, hash_to_hex(chart_sha256), played_at, path],
    )?;
    if linked != 1 {
        bail!("play history unavailable or changed for replay save (id={history_id})");
    }
    conn.execute(
        "UPDATE score_best SET replay_path = ?2
         WHERE best_score_history_id = ?1 AND replay_path = ''",
        params![history_id, path],
    )?;
    Ok(())
}

impl ScoreDatabase {
    pub(in crate::storage) fn save_manual_replay_slot(
        &mut self,
        history_id: i64,
        record: &ReplaySlotRecord,
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        link_history_replay(
            &tx,
            history_id,
            &record.chart_sha256,
            record.played_at,
            &record.replay_path,
        )?;
        upsert_replay_slot_on(&tx, record)?;
        tx.commit()?;
        Ok(())
    }

    pub(in crate::storage) fn save_manual_course_replay_slot(
        &mut self,
        record: &CourseReplaySlotRecord,
        stages: &[CourseStageReplay],
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        for stage in stages {
            link_history_replay(
                &tx,
                stage.history_id,
                &stage.record.chart_sha256,
                stage.played_at,
                &stage.record.replay_path,
            )?;
            course_score_db::insert_course_replay(&tx, record.course_score_id, &stage.record)?;
        }
        // Also validates that every played stage has a matching replay.
        course_score_db::upsert_course_replay_slot(&tx, record)?;
        tx.commit()?;
        Ok(())
    }

    pub fn replay_slots_for_charts(&self, keys: &[ScoreKey]) -> Result<Vec<ReplaySlotSummary>> {
        let mut seen = HashSet::with_capacity(keys.len());
        let unique_keys = keys.iter().copied().filter(|key| seen.insert(*key)).collect::<Vec<_>>();
        let mut found: HashMap<ScoreKey, [bool; 4]> = HashMap::with_capacity(unique_keys.len());

        for chunk in unique_keys.chunks(SCORE_KEY_LOOKUP_BATCH_SIZE) {
            let placeholders =
                std::iter::repeat_n("(?, ?, ?, ?)", chunk.len()).collect::<Vec<_>>().join(", ");
            let sql = format!(
                "SELECT chart_sha256, ln_policy, double_option, rule_mode, slot
                 FROM replay_slots
                 WHERE (chart_sha256, ln_policy, double_option, rule_mode)
                    IN ({placeholders})"
            );
            let mut stmt = self.conn.prepare_cached(&sql)?;
            let rows = stmt.query_map(params_from_iter(score_key_query_params(chunk)), |row| {
                let sha256_hex: String = row.get(0)?;
                let key = ScoreKey::with_options(
                    hex_to_hash::<32>(&sha256_hex)?,
                    ln_policy_from_row(row, 1)?,
                    double_option_from_row(row, 2)?,
                    rule_mode_from_row(row, 3)?,
                );
                Ok((key, row.get::<_, u8>(4)?))
            })?;
            for row in rows {
                let (key, slot) = row?;
                let replay_slots = found.entry(key).or_default();
                if (slot as usize) < 4 {
                    replay_slots[slot as usize] = true;
                }
            }
        }

        Ok(keys
            .iter()
            .filter_map(|key| {
                found.get(key).copied().map(|replay_slots| ReplaySlotSummary {
                    chart_sha256: key.chart_sha256,
                    ln_policy: key.ln_policy,
                    double_option: key.double_option,
                    rule_mode: key.rule_mode,
                    replay_slots,
                })
            })
            .collect())
    }

    /// The replay slots a Melodia rescore takes: the slots of every other rule, and the slots of
    /// `rule` whose long note policy is not `fixed_ln`, which an earlier Melodia kept in another
    /// bucket. The old rows stay as they are.
    pub fn replay_slots_to_rescore(
        &self,
        rule: RuleMode,
        fixed_ln: LnScorePolicy,
    ) -> Result<Vec<ReplaySlotRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT chart_sha256, ln_policy, double_option, rule_mode, slot, rule, replay_path, played_at, ex_score, bp, cb, max_combo, clear_rank, source_kind, source_path, source_fingerprint
             FROM replay_slots
             WHERE (rule_mode != ?1 OR ln_policy != ?2) AND replay_path != ''
             ORDER BY chart_sha256, ln_policy, double_option, rule_mode, slot",
        )?;
        let rows = stmt
            .query_map(params![rule.as_str(), fixed_ln.as_str()], replay_slot_record_from_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Every replay slot of a single chart that is not scored under `except`.
    pub fn replay_slots_except_rule(&self, except: RuleMode) -> Result<Vec<ReplaySlotRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT chart_sha256, ln_policy, double_option, rule_mode, slot, rule, replay_path, played_at, ex_score, bp, cb, max_combo, clear_rank, source_kind, source_path, source_fingerprint
             FROM replay_slots
             WHERE rule_mode != ?1 AND replay_path != ''
             ORDER BY chart_sha256, ln_policy, double_option, rule_mode, slot",
        )?;
        let rows = stmt
            .query_map(params![except.as_str()], replay_slot_record_from_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// The rescored history row of a replay: (id, ex_score, bp, clear_type).
    pub fn rescored_history_row(
        &self,
        key: ScoreKey,
        played_at: i64,
        random_seed: Option<i64>,
    ) -> Result<Option<(i64, u32, u32, String)>> {
        self.conn
            .query_row(
                "SELECT id, ex_score, bp, clear_type FROM score_history
                 WHERE chart_sha256 = ?1 AND ln_policy = ?2 AND double_option = ?3
                   AND rule_mode = ?4 AND source_kind = 'Rescored' AND played_at = ?5
                   AND random_seed IS ?6
                 ORDER BY id DESC LIMIT 1",
                params![
                    hash_to_hex(&key.chart_sha256),
                    key.ln_policy.as_str(),
                    key.double_option.as_str(),
                    key.rule_mode.as_str(),
                    played_at,
                    random_seed,
                ],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()
            .map_err(Into::into)
    }

    /// Rescored Melodia rows judged under another rule version than `version`. A changed rule
    /// value gives a version that can be higher or lower than the one before.
    pub fn stale_rescored_row_ids(&self, version: i32) -> Result<Vec<i64>> {
        let mut stmt = self.conn.prepare(
            "SELECT id FROM score_history
             WHERE source_kind = 'Rescored' AND rule_mode = 'Melodia' AND melodia_rule_version <> ?1",
        )?;
        let rows = stmt.query_map([version], |row| row.get::<_, i64>(0))?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Marks a history row as a play that was paused.
    pub fn set_paused(&self, id: i64) -> Result<()> {
        self.conn.execute("UPDATE score_history SET paused = 1 WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Whether the play of a history row was paused.
    pub fn was_paused(&self, id: i64) -> Result<bool> {
        Ok(self.conn.query_row("SELECT paused FROM score_history WHERE id = ?1", [id], |row| {
            row.get(0)
        })?)
    }

    /// Stores the COOL+ count of a Melodia play and the threshold in ms it was counted with.
    pub fn set_cool_plus(&self, id: i64, count: u32, threshold_ms: u32) -> Result<()> {
        self.conn.execute(
            "UPDATE score_history SET cool_plus = ?2, cool_plus_ms = ?3 WHERE id = ?1",
            params![id, count, threshold_ms],
        )?;
        Ok(())
    }

    /// The stored COOL+ count and threshold of a history row, NULL as `None`.
    pub fn cool_plus_of(&self, id: i64) -> Result<(Option<u32>, Option<u32>)> {
        Ok(self.conn.query_row(
            "SELECT cool_plus, cool_plus_ms FROM score_history WHERE id = ?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?)
    }

    /// Drops rescored history rows, in one transaction. The best of each affected key is built
    /// again from the history that remains (real plays, imports and the other rescored rows),
    /// and the replay slots that pointed at a dropped row's replay are cleared. Returns the replay
    /// files that nothing references any more. A row that is not rescored is never touched.
    pub fn drop_rescored_rows(&mut self, ids: &[i64]) -> Result<Vec<String>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let tx = self.conn.transaction()?;
        let mut keys: Vec<ScoreKey> = Vec::new();
        let mut paths: Vec<String> = Vec::new();
        let mut doomed: Vec<i64> = Vec::new();
        for chunk in ids.chunks(500) {
            let placeholders = std::iter::repeat_n("?", chunk.len()).collect::<Vec<_>>().join(", ");
            let sql = format!(
                "SELECT id, chart_sha256, ln_policy, double_option, rule_mode, replay_path
                 FROM score_history WHERE source_kind = 'Rescored' AND id IN ({placeholders})"
            );
            let mut stmt = tx.prepare(&sql)?;
            let mut rows = stmt.query(params_from_iter(chunk.iter()))?;
            while let Some(row) = rows.next()? {
                doomed.push(row.get(0)?);
                let sha: String = row.get(1)?;
                let ln = ln_policy_from_row(row, 2)?;
                let dbl = double_option_from_row(row, 3)?;
                let rule = rule_mode_from_row(row, 4)?;
                let key = ScoreKey::with_options(hex_to_hash::<32>(&sha)?, ln, dbl, rule);
                if !keys.contains(&key) {
                    keys.push(key);
                }
                paths.push(row.get(5)?);
            }
        }
        for chunk in doomed.chunks(500) {
            let placeholders = std::iter::repeat_n("?", chunk.len()).collect::<Vec<_>>().join(", ");
            tx.execute(
                &format!(
                    "UPDATE score_best SET best_score_history_id = NULL
                     WHERE best_score_history_id IN ({placeholders})"
                ),
                params_from_iter(chunk.iter()),
            )?;
        }
        delete_score_history_ids(&tx, &doomed)?;
        rebuild_best_for_keys(&tx, &keys)?;
        let mut free = Vec::new();
        for path in paths {
            if path.is_empty() {
                continue;
            }
            // A slot keeps a replay only while its score exists, so the slot goes too.
            let still_scored: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM score_history WHERE replay_path = ?1)
                    OR EXISTS(SELECT 1 FROM score_best WHERE replay_path = ?1)",
                [&path],
                |row| row.get(0),
            )?;
            if !still_scored {
                tx.execute(
                    "DELETE FROM replay_slots WHERE replay_path = ?1 AND rule_mode = 'Melodia'",
                    [&path],
                )?;
                if !super::database_delete::replay_path_is_referenced(&tx, &path)?
                    && !free.contains(&path) {
                    free.push(path);
                }
            }
        }
        tx.commit()?;
        Ok(free)
    }

    /// Removes one history row. A row a best still points to stays, and the call says so.
    pub fn delete_history_row_if_unused(&self, id: i64) -> bool {
        self.conn.execute("DELETE FROM score_history WHERE id = ?1", params![id]).is_ok_and(|n| n == 1)
    }

    pub fn replay_slot(&self, key: ScoreKey, slot: u8) -> Result<Option<ReplaySlotRecord>> {
        self.conn
            .query_row(
                "SELECT chart_sha256, ln_policy, double_option, rule_mode, slot, rule, replay_path, played_at, ex_score, bp, cb, max_combo, clear_rank, source_kind, source_path, source_fingerprint
                 FROM replay_slots
                 WHERE chart_sha256 = ?1 AND ln_policy = ?2 AND double_option = ?3
                   AND rule_mode = ?4 AND slot = ?5",
                params![
                    hash_to_hex(&key.chart_sha256),
                    key.ln_policy.as_str(),
                    key.double_option.as_str(),
                    key.rule_mode.as_str(),
                    slot,
                ],
                replay_slot_record_from_row,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn replay_slots_for_chart(&self, key: ScoreKey) -> Result<[Option<ReplaySlotRecord>; 4]> {
        let mut stmt = self.conn.prepare(
            "SELECT chart_sha256, ln_policy, double_option, rule_mode, slot, rule, replay_path, played_at, ex_score, bp, cb, max_combo, clear_rank, source_kind, source_path, source_fingerprint
             FROM replay_slots
             WHERE chart_sha256 = ?1 AND ln_policy = ?2 AND double_option = ?3
               AND rule_mode = ?4",
        )?;
        let rows = stmt
            .query_map(
                params![
                    hash_to_hex(&key.chart_sha256),
                    key.ln_policy.as_str(),
                    key.double_option.as_str(),
                    key.rule_mode.as_str(),
                ],
                replay_slot_record_from_row,
            )?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let mut out: [Option<ReplaySlotRecord>; 4] = [None, None, None, None];
        for record in rows {
            let slot = record.slot as usize;
            if slot < out.len() {
                out[slot] = Some(record);
            }
        }
        Ok(out)
    }

    pub fn upsert_replay_slot(&mut self, record: &ReplaySlotRecord) -> Result<()> {
        upsert_replay_slot_on(&self.conn, record)
    }

    pub fn upsert_replay_slots(&mut self, records: &[ReplaySlotRecord]) -> Result<()> {
        let tx = self.conn.transaction()?;
        for record in records {
            upsert_replay_slot_on(&tx, record)?;
        }
        tx.commit()?;
        Ok(())
    }
}

fn upsert_replay_slot_on(conn: &Connection, record: &ReplaySlotRecord) -> Result<()> {
    if record.slot > 3 {
        bail!("replay slot must be in 0..=3 (got {})", record.slot);
    }
    conn.execute(
            "INSERT INTO replay_slots (
                chart_sha256, ln_policy, double_option, rule_mode, slot, rule, replay_path, played_at,
                ex_score, bp, cb, max_combo, clear_rank, source_kind, source_path, source_fingerprint
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
            ON CONFLICT(chart_sha256, ln_policy, double_option, rule_mode, slot) DO UPDATE SET
                rule = excluded.rule,
                replay_path = excluded.replay_path,
                played_at = excluded.played_at,
                ex_score = excluded.ex_score,
                bp = excluded.bp,
                cb = excluded.cb,
                max_combo = excluded.max_combo,
                clear_rank = excluded.clear_rank,
                source_kind = excluded.source_kind,
                source_path = excluded.source_path,
                source_fingerprint = excluded.source_fingerprint",
            params![
                hash_to_hex(&record.chart_sha256),
                record.ln_policy.as_str(),
                record.double_option.as_str(),
                record.rule_mode.as_str(),
                record.slot,
                record.rule.as_str(),
                record.replay_path,
                record.played_at,
                record.ex_score,
                record.bp,
                record.cb,
                record.max_combo,
                record.clear_rank,
                record.source_kind.as_str(),
                record.source_path,
                record.source_fingerprint,
            ],
        )?;
    Ok(())
}
