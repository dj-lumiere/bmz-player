//! The single-chart record of a Melodia course stage.
//!
//! The stage itself saves NO PLAY below a full combo. Its input is also judged as a single-chart
//! play, on its own thread, and the chart's record takes that result.

use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;

use anyhow::Result;
use bmz_gameplay::rule::RuleMode;

use super::*;
use crate::config::profile_config::KeyModeConversionConfig;
use crate::ln_policy::LnScorePolicy;
use crate::rescore::{RescoreOutcome, spawn_course_stage_record};
use crate::storage::score_db::ScoreKey;

pub(super) struct PendingStageRecord {
    worker: JoinHandle<Result<RescoreOutcome>>,
    score_db: PathBuf,
    finished: FinishedPlaySession,
}

/// Whether a finished course stage also counts as a single-chart Melodia play.
fn counts_as_single_play(finished: &FinishedPlaySession) -> bool {
    finished.rule_mode == RuleMode::Melodia
        && finished.score_data_changed
        && finished.stored.score_history_id > 0
        && finished.assist.level == bmz_gameplay::session::AssistLevel::None
        && finished.assist.score_update_enabled()
        // A replay does not keep a key mode conversion, so it cannot be judged again.
        && finished.applied_arrange.key_mode_conversion == KeyModeConversionConfig::Off
}

impl WinitApp {
    pub(super) fn start_course_stage_record(&mut self, finished: &FinishedPlaySession) {
        if !counts_as_single_play(finished) {
            return;
        }
        match spawn_course_stage_record(
            self.boot.app_paths.library_db.clone(),
            self.boot.profile_paths.clone(),
            self.boot.profile_config.clone(),
            finished.result.chart_sha256,
            finished.stored.clone(),
        ) {
            Ok(worker) => self.play.course_stage_records.push(PendingStageRecord {
                worker,
                score_db: self.boot.profile_paths.score_db.clone(),
                finished: finished.clone(),
            }),
            Err(error) => tracing::error!(%error, "failed to start the course stage record"),
        }
    }

    pub(super) fn poll_course_stage_records(&mut self) {
        let mut index = 0;
        while index < self.play.course_stage_records.len() {
            if self.play.course_stage_records[index].worker.is_finished() {
                let pending = self.play.course_stage_records.remove(index);
                self.complete_course_stage_record(pending);
            } else {
                index += 1;
            }
        }
    }

    pub(super) fn wait_for_course_stage_records(&mut self) {
        for pending in std::mem::take(&mut self.play.course_stage_records) {
            self.complete_course_stage_record(pending);
        }
    }

    fn complete_course_stage_record(&mut self, pending: PendingStageRecord) {
        match pending.worker.join() {
            Ok(Ok(RescoreOutcome::Skipped(reason))) => {
                tracing::warn!(reason = reason.label(), "course stage not recorded on its chart");
                return;
            }
            Ok(Ok(_)) => {}
            Ok(Err(error)) => {
                tracing::error!(error = %format!("{error:#}"), "course stage record failed");
                return;
            }
            Err(_) => {
                tracing::error!("course stage record thread panicked");
                return;
            }
        }
        // The profile may have changed while the stage was judged.
        if pending.score_db != self.boot.profile_paths.score_db {
            return;
        }
        let mut finished = pending.finished;
        finished.rule_mode = RuleMode::Melodia;
        finished.ln_policy = LnScorePolicy::ForceHcn;
        let key = ScoreKey::with_options(
            finished.result.chart_sha256,
            finished.ln_policy,
            finished.double_option,
            finished.rule_mode,
        );
        let best = self.boot.score_db.best_scores_for_charts(&[key]);
        finished.saved_best_score =
            best.ok().and_then(|bests| bests.into_iter().next()).map(Arc::new);
        if let Ok(slots) = self.boot.score_db.replay_slots_for_chart(key) {
            finished.summary.saved_replay_slots = slots.each_ref().map(Option::is_some);
        }
        self.apply_saved_score_to_select(&finished);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_saved_melodia_stage_counts_as_a_single_chart_play() {
        let mut finished = crate::app::result_runtime::debug_boot_finished_play_session();
        finished.rule_mode = RuleMode::Melodia;
        finished.score_data_changed = true;
        finished.stored.score_history_id = 1;
        assert!(counts_as_single_play(&finished));
        for rule in [RuleMode::Beatoraja, RuleMode::Lr2, RuleMode::Dx] {
            finished.rule_mode = rule;
            assert!(!counts_as_single_play(&finished), "{rule:?}");
        }
        finished.rule_mode = RuleMode::Melodia;
        finished.score_data_changed = false;
        assert!(!counts_as_single_play(&finished));
    }
}
