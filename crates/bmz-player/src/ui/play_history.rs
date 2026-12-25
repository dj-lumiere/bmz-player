//! The play history of the chart selected on the select screen, with the Melodia rule version each
//! play was judged under.

use super::*;
use crate::rescore::melodia_rule_version;
use crate::storage::score_db::{ScoreDatabase, ScoreHistoryEntry, ScoreSourceKind};

/// How many plays the list shows.
const SHOWN_PLAYS: u32 = 30;

#[derive(Default)]
pub struct PlayHistory {
    /// The chart and the database state the rows were read for.
    read_for: Option<([u8; 32], (i64, i64))>,
    rows: Option<Vec<ScoreHistoryEntry>>,
}

impl PlayHistory {
    /// Reads the plays of `sha256` when the chart or the database changed.
    pub(crate) fn refresh(&mut self, score_db: &ScoreDatabase, sha256: Option<[u8; 32]>) {
        let wanted = sha256.and_then(|sha| Some((sha, score_db.write_stamp().ok()?)));
        if wanted == self.read_for {
            return;
        }
        self.read_for = wanted;
        self.rows = wanted.and_then(|(sha, _)| {
            score_db
                .chart_history(sha, SHOWN_PLAYS)
                .inspect_err(|error| tracing::warn!(%error, "failed to read the play history"))
                .ok()
        });
    }
}

pub(super) fn build_play_history_section(
    ui: &mut egui::Ui,
    history: &PlayHistory,
    melodia: bool,
    text: Localizer,
) {
    SettingsSection::new(SettingsPage::Select, tr!(text, "play-history-title"))
        .scope(tr!(text, "settings-scope-profile"))
        .id_salt("select_play_history")
        .show(ui, |ui| {
            if melodia {
                ui.label(tr!(text, "melodia-rule-version", "version" => melodia_rule_version()));
                ui.small(tr!(text, "play-history-version-help"));
            }
            let Some(rows) = &history.rows else {
                ui.small(tr!(text, "delete-score-chart-required"));
                return;
            };
            if rows.is_empty() {
                ui.small(tr!(text, "play-history-empty"));
                return;
            }
            egui::Grid::new("play_history_grid").striped(true).spacing([12.0, 4.0]).show(
                ui,
                |ui| {
                    for key in [
                        "play-history-date",
                        "play-history-clear",
                        "play-history-ex",
                        "play-history-bp",
                        "play-history-rule",
                        "play-history-version",
                    ] {
                        ui.weak(text.text(key));
                    }
                    ui.end_row();
                    for row in rows {
                        history_row(ui, row, text);
                        ui.end_row();
                    }
                },
            );
        });
}

fn history_row(ui: &mut egui::Ui, row: &ScoreHistoryEntry, text: Localizer) {
    let melodia = row.rule_mode == "Melodia";
    let at = crate::datetime::local_datetime(row.played_at);
    ui.label(format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        at.year, at.month, at.day, at.hour, at.minute
    ));
    ui.label(crate::screenshot_filename::shown_clear_name(&row.clear_type, melodia));
    ui.label(row.ex_score.to_string());
    ui.label(row.bp.to_string());
    ui.label(&row.rule_mode);
    let rescored = if row.source_kind == ScoreSourceKind::Rescored {
        format!(" ({})", text.text("play-history-rescored"))
    } else {
        String::new()
    };
    ui.label(match (melodia, row.melodia_rule_version) {
        (false, _) => "-".to_string(),
        (true, version) => format!("v{version}{rescored}"),
    });
}
