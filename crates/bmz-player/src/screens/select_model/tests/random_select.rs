use super::*;
use crate::config::profile_config::SelectStateConfig;
use bmz_gameplay::rule::RuleMode;

fn all_enabled() -> SelectStateConfig {
    SelectStateConfig {
        random_select: true,
        random_select_no_play: true,
        random_select_failed: true,
        random_select_not_easy: true,
        random_select_not_clear: true,
        random_select_not_hard: true,
        random_select_not_ex_hard: true,
        random_select_not_full_combo: true,
        random_select_not_hazard: true,
        random_select_not_perfect: true,
        random_select_not_excellent: true,
        ..Default::default()
    }
}

fn bars(items: &[SelectItem], config: &SelectStateConfig) -> Vec<(String, Vec<i64>)> {
    bars_for_rule(items, config, RuleMode::Melodia)
}

fn bars_for_rule(
    items: &[SelectItem],
    config: &SelectStateConfig,
    rule_mode: RuleMode,
) -> Vec<(String, Vec<i64>)> {
    random_select_items_from_items(items, config, rule_mode)
        .into_iter()
        .map(|item| {
            let SelectItem::Executable(row) = item else {
                panic!("expected executable");
            };
            assert_eq!(row.kind, SelectExecutableKind::RandomSelect);
            (row.title, row.chart_ids)
        })
        .collect()
}

#[test]
fn random_select_uses_persisted_scores_and_all_clear_boundaries() {
    let (mut library, mut scores) = open_in_memory_dbs();
    let unplayed = chart("Unplayed");
    library.upsert_chart_import(&record_for_chart("/songs/unplayed.bms", &unplayed)).unwrap();
    let clears = [
        ClearType::NoPlay,
        ClearType::Failed,
        ClearType::AssistEasy,
        ClearType::LightAssistEasy,
        ClearType::Easy,
        ClearType::Normal,
        ClearType::Hard,
        ClearType::ExHard,
        ClearType::HazardClear,
        ClearType::FullCombo,
        ClearType::Perfect,
        ClearType::Max,
    ];
    for clear in clears {
        let chart = chart(clear.as_str());
        library
            .upsert_chart_import(&record_for_chart(
                &format!("/songs/{}.bms", clear.as_str()),
                &chart,
            ))
            .unwrap();
        let mut record = score_for_chart(chart.identity.file_sha256);
        record.clear_type = clear;
        scores.insert_score(&record).unwrap();
    }
    let load = |scores: &ScoreDatabase| {
        load_select_items_in_folder(&library, scores, "/songs", LnPolicySetting::AutoLn).unwrap()
    };
    let items = load(&scores);
    let result = bars(&items, &all_enabled());
    assert_eq!(
        result.iter().map(|(_, ids)| ids.len()).collect::<Vec<_>>(),
        vec![13, 1, 1, 5, 6, 7, 8, 9, 10, 11, 12]
    );
    for (index, threshold) in [
        (3, ClearType::Easy),
        (4, ClearType::Normal),
        (5, ClearType::Hard),
        (6, ClearType::ExHard),
        (7, ClearType::HazardClear),
        (8, ClearType::FullCombo),
        (9, ClearType::Perfect),
        (10, ClearType::Max),
    ] {
        for item in &items {
            let SelectItem::Chart(row) = item else {
                continue;
            };
            let expected = row.best_score.as_ref().is_none_or(|score| {
                ClearType::rank_from_label(&score.clear_type) < threshold as u8
            });
            assert_eq!(result[index].1.contains(&row.chart.as_ref().unwrap().chart_id), expected);
        }
    }
    // Other rules give no HAZARD CLEAR lamp, so they do not list NOT HAZARD.
    let other = bars_for_rule(&items, &all_enabled(), RuleMode::Beatoraja);
    let titles: Vec<_> = other.iter().map(|(title, _)| title.as_str()).collect();
    assert!(!titles.contains(&"NOT HAZARD RANDOM SELECT"));
    assert!(titles.contains(&"NOT PERFECT RANDOM SELECT"));
    assert!(titles.contains(&"NOT EXCELLENT RANDOM SELECT"));
    assert_eq!(other.len(), 10);
    // A successful play removes a chart from NO PLAY on the next list reload.
    scores.insert_score(&score_for_chart(unplayed.identity.file_sha256)).unwrap();
    assert!(
        !bars(&load(&scores), &all_enabled())
            .iter()
            .any(|(name, _)| name == "NO PLAY RANDOM SELECT")
    );
}

#[test]
fn random_select_respects_individual_flags_minimum_counts_and_missing_charts() {
    let (mut library, mut scores) = open_in_memory_dbs();
    let chart = chart("Single");
    library.upsert_chart_import(&record_for_chart("/songs/single.bms", &chart)).unwrap();
    scores.insert_score(&score_for_chart(chart.identity.file_sha256)).unwrap();
    let mut items =
        load_select_items_in_folder(&library, &scores, "/songs", LnPolicySetting::AutoLn).unwrap();
    let SelectItem::Chart(row) = &mut items[0] else {
        panic!("expected chart");
    };
    // Imported score data can have a lamp even when play_count is zero.
    row.best_score.as_mut().unwrap().play_count = 0;
    let mut missing = row.clone();
    missing.chart = None;
    items.push(SelectItem::Chart(missing));
    items.push(random_mix_item());
    items.extend(root_folder_items(&["/other".to_string()]));
    assert!(bars(&items, &SelectStateConfig::default()).is_empty());
    let config = SelectStateConfig {
        random_select: true,
        random_select_no_play: true,
        ..Default::default()
    };
    let result = bars(&items, &config);
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].0, "NO PLAY RANDOM SELECT");
    assert_eq!(result[0].1.len(), 1);
    assert!(bars(&[], &all_enabled()).is_empty());
}

#[test]
fn random_select_legacy_config_keeps_new_types_disabled() {
    let config: SelectStateConfig = toml::from_str("random_select = true").unwrap();
    assert_eq!(
        config.random_select_flags(),
        [true, false, false, false, false, false, false, false, false, false, false]
    );
}

#[test]
fn refresh_picks_take_charts_a_grade_under_sum_of_best_largest_gain_first() {
    let (mut library, mut scores) = open_in_memory_dbs();
    for name in ["small", "large", "same grade", "no splits", "unplayed"] {
        let mut chart = chart(name);
        chart.total_notes = 1_000;
        library
            .upsert_chart_import(&record_for_chart(&format!("/songs/{name}.bms"), &chart))
            .unwrap();
        if name != "unplayed" {
            scores.insert_score(&score_for_chart(chart.identity.file_sha256)).unwrap();
        }
    }
    let mut items =
        load_select_items_in_folder(&library, &scores, "/songs", LnPolicySetting::AutoLn).unwrap();
    for item in &mut items {
        let SelectItem::Chart(row) = item else { continue };
        let title = row.display_title().to_string();
        let Some(score) = row.best_score.as_mut() else { continue };
        // 1000 notes are worth 300000 at most: AA is 80%, AA+ 85%, AAA 90%.
        (score.ex_score, score.melodia_sum_of_best) = match title.as_str() {
            "small" => (250_000, Some(256_000)),
            "large" => (241_000, Some(271_000)),
            "same grade" => (240_000, Some(254_000)),
            _ => (240_000, None),
        };
    }
    items.push(random_mix_item());
    let titles: Vec<_> = refresh_pick_items(&items)
        .iter()
        .map(|item| match item {
            SelectItem::Chart(row) => row.display_title().to_string(),
            _ => panic!("expected chart"),
        })
        .collect();
    assert_eq!(titles, ["large", "small"]);
}

#[test]
fn today_counts_the_plays_since_local_midnight() {
    let (_, mut scores) = open_in_memory_dbs();
    let (start_at, end_at) = scores.recent_local_day_ranges(1).unwrap()[0];
    for (name, played_at) in [("yesterday", start_at - 1), ("today", start_at)] {
        let mut record = score_for_chart(chart(name).identity.file_sha256);
        record.played_at = played_at;
        scores.insert_score(&record).unwrap();
    }
    let (today, ends_at) = scores.today_player_stats().unwrap();
    assert_eq!(ends_at, end_at);
    assert_eq!(today.play_count, 1);
    assert_eq!(today.pgreat, 1);
    assert_eq!(today.score_update_count, 1);
    assert_eq!(today.clear_update_count, 1);
}
