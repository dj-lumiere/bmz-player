use super::*;

/// 既定 `SevenKeys` プロパティのゲージ定義（後方互換）。
pub fn default_gauge_definitions() -> Vec<GaugeDefinition> {
    gauge_definitions_for(GaugeProperty::default())
}

/// 指定 `GaugeProperty` に対応するゲージ定義一式を返す。
/// beatoraja `GaugeProperty.java` の全ゲージ値をプロパティ別に引く。
pub fn gauge_definitions_for(property: GaugeProperty) -> Vec<GaugeDefinition> {
    gauge_definition_table(property).to_vec()
}

pub fn gauge_definitions_for_rule_mode(
    property: GaugeProperty,
    rule_mode: RuleMode,
) -> Vec<GaugeDefinition> {
    gauge_definitions_for_rule_mode_and_keymode(property, rule_mode, KeyMode::K7)
}

pub fn gauge_definitions_for_rule_mode_and_keymode(
    property: GaugeProperty,
    rule_mode: RuleMode,
    key_mode: KeyMode,
) -> Vec<GaugeDefinition> {
    match rule_mode {
        RuleMode::Beatoraja => gauge_definitions_for(property),
        RuleMode::Lr2Oraja if property == GaugeProperty::Lr2 => lr2oraja_gauge_definitions(),
        RuleMode::Lr2Oraja => gauge_definitions_for(property),
        RuleMode::Lr2 => legacy_gauge_definitions(),
        RuleMode::Melodia => melodia_gauge_definitions(),
        RuleMode::Dx => {
            if key_mode == KeyMode::K9 {
                dx_pop_gauge_definition_table().to_vec()
            } else {
                dx_iidx_gauge_definitions()
            }
        }
    }
}

/// Melodia gauges: all survival, start at 100% and fail at 0%. The values come from
/// [`melodia_rule`]. Every judgement gives a fixed recovery and the chart's TOTAL is not used.
/// BAD and MISS damage follows the gauge type. By default HAZARD is EX-HARD with no recovery and
/// A-EZ, EZ, NM and HD take half of every damage while below 30%.
pub(super) fn melodia_gauge_definitions() -> Vec<GaugeDefinition> {
    let rule = &crate::rule::melodia_rule().gauge;
    let line = rule.half_damage_below as f32;
    let scale = rule.half_damage_scale as f32;
    // A definition holds its damage scale lines for the whole run, like the built-in tables.
    static HALF_DAMAGE: std::sync::OnceLock<[(f32, f32); 1]> = std::sync::OnceLock::new();
    let guts: &'static [(f32, f32)] = HALF_DAMAGE.get_or_init(|| [(line, scale)]);
    let mut definitions = gauge_definition_table(GaugeProperty::SevenKeys).to_vec();
    for definition in &mut definitions {
        let damage = match definition.gauge_type {
            GaugeType::AssistEasy => rule.assist_easy,
            GaugeType::Easy => rule.easy,
            GaugeType::Normal | GaugeType::Class => rule.normal,
            GaugeType::Hard | GaugeType::ExClass => rule.hard,
            GaugeType::ExHard | GaugeType::ExHardClass => rule.ex_hard,
            GaugeType::Hazard => rule.hazard,
        };
        let empty = 0.0;
        // The order is EASY > GRACE > ASSIST: a GRACE (A-EZ) clear takes the LIGHT ASSIST EASY
        // slot and the ASSIST EASY slot is left to plays with assist options.
        if definition.gauge_type == GaugeType::AssistEasy {
            definition.clear_type = Some(ClearType::LightAssistEasy);
        }
        definition.modifier = GaugeModifier::None;
        definition.min = 0.0;
        definition.max = 100.0;
        definition.init = 100.0;
        definition.border = 0.0;
        definition.death = 0.0;
        let recovery = if damage.recovers {
            [rule.cool_recovery, rule.great_recovery, rule.good_recovery].map(|value| value as f32)
        } else {
            [0.0; 3]
        };
        definition.values = [
            recovery[0],
            recovery[1],
            recovery[2],
            -damage.bad as f32,
            -damage.miss as f32,
            empty,
        ];
        if definition.gauge_type == GaugeType::Hazard {
            definition.clear_type = Some(ClearType::HazardClear);
        }
        definition.guts = if damage.half_damage { guts } else { &[] };
    }
    definitions
}

pub(super) fn lr2oraja_gauge_definitions() -> Vec<GaugeDefinition> {
    let mut definitions = gauge_definition_table(GaugeProperty::Lr2).to_vec();
    for definition in &mut definitions {
        match definition.gauge_type {
            GaugeType::Hard => {
                definition.guts = LR2_HARD_GUTS;
                definition.death = 2.0;
            }
            GaugeType::ExHard | GaugeType::Hazard | GaugeType::ExHardClass => {
                definition.death = 2.0;
            }
            GaugeType::Class | GaugeType::ExClass => {
                definition.guts = LR2_HARD_GUTS;
                definition.death = 2.0;
            }
            _ => {}
        }
    }
    definitions
}

/// LR2 のゲージ定義。GROOVE / HARD / EASY は OpenLR2 と同じ値の LR2oraja
/// 定義を使う。HAZARD は OpenLR2 の DEATH（`judge_damage[2]`）に合わせ、
/// PGREAT〜GOOD で回復せず、空POORでは減らない。
pub(super) fn legacy_gauge_definitions() -> Vec<GaugeDefinition> {
    let mut definitions = lr2oraja_gauge_definitions();
    for definition in &mut definitions {
        if definition.gauge_type == GaugeType::Hazard {
            definition.values = [0.0, 0.0, 0.0, -100.0, -100.0, 0.0];
        }
    }
    definitions
}

/// DX MODE（9K以外）の IIDX 用ゲージ定義。
/// LR2oraja Endless Dream (rian) 1.5.0 で、HARD / EXHARD / HAZARD と段位系は
/// 残量 2% 未満で 0%（閉店）になるよう death border が 2 に変更された。
pub(super) fn dx_iidx_gauge_definitions() -> Vec<GaugeDefinition> {
    let mut definitions = dx_gauge_definition_table().to_vec();
    for definition in &mut definitions {
        if matches!(
            definition.gauge_type,
            GaugeType::Hard
                | GaugeType::ExHard
                | GaugeType::Hazard
                | GaugeType::Class
                | GaugeType::ExClass
                | GaugeType::ExHardClass
        ) {
            definition.death = 2.0;
        }
    }
    definitions
}

/// beatoraja `GaugeProperty.java` の `GaugeElementProperty` 表。
pub(super) fn gauge_definition_table(property: GaugeProperty) -> [GaugeDefinition; 9] {
    match property {
        GaugeProperty::FiveKeys => [
            def(
                GaugeType::AssistEasy,
                Some(ClearType::LightAssistEasy),
                GaugeModifier::Total,
                2.0,
                100.0,
                20.0,
                50.0,
                [1.0, 1.0, 0.5, -1.5, -3.0, -0.5],
                &[],
            ),
            def(
                GaugeType::Easy,
                Some(ClearType::Easy),
                GaugeModifier::Total,
                2.0,
                100.0,
                20.0,
                75.0,
                [1.0, 1.0, 0.5, -1.5, -4.5, -1.0],
                &[],
            ),
            def(
                GaugeType::Normal,
                Some(ClearType::Normal),
                GaugeModifier::Total,
                2.0,
                100.0,
                20.0,
                75.0,
                [1.0, 1.0, 0.5, -3.0, -6.0, -2.0],
                &[],
            ),
            def(
                GaugeType::Hard,
                Some(ClearType::Hard),
                GaugeModifier::LimitIncrement,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.0, 0.0, 0.0, -5.0, -10.0, -5.0],
                &[],
            ),
            def(
                GaugeType::ExHard,
                Some(ClearType::ExHard),
                GaugeModifier::ModifyDamage,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.0, 0.0, 0.0, -10.0, -20.0, -10.0],
                &[],
            ),
            def(
                GaugeType::Hazard,
                None,
                GaugeModifier::None,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.0, 0.0, 0.0, -100.0, -100.0, -100.0],
                &[],
            ),
            def(
                GaugeType::Class,
                Some(ClearType::Normal),
                GaugeModifier::None,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.01, 0.01, 0.0, -0.5, -1.0, -0.5],
                &[],
            ),
            def(
                GaugeType::ExClass,
                Some(ClearType::Hard),
                GaugeModifier::None,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.01, 0.01, 0.0, -1.0, -2.0, -1.0],
                &[],
            ),
            def(
                GaugeType::ExHardClass,
                Some(ClearType::ExHard),
                GaugeModifier::None,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.01, 0.01, 0.0, -2.5, -5.0, -2.5],
                &[],
            ),
        ],
        GaugeProperty::SevenKeys => [
            def(
                GaugeType::AssistEasy,
                Some(ClearType::LightAssistEasy),
                GaugeModifier::Total,
                2.0,
                100.0,
                20.0,
                60.0,
                [1.0, 1.0, 0.5, -1.5, -3.0, -0.5],
                &[],
            ),
            def(
                GaugeType::Easy,
                Some(ClearType::Easy),
                GaugeModifier::Total,
                2.0,
                100.0,
                20.0,
                80.0,
                [1.0, 1.0, 0.5, -1.5, -4.5, -1.0],
                &[],
            ),
            def(
                GaugeType::Normal,
                Some(ClearType::Normal),
                GaugeModifier::Total,
                2.0,
                100.0,
                20.0,
                80.0,
                [1.0, 1.0, 0.5, -3.0, -6.0, -2.0],
                &[],
            ),
            def(
                GaugeType::Hard,
                Some(ClearType::Hard),
                GaugeModifier::LimitIncrement,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.15, 0.12, 0.03, -5.0, -10.0, -5.0],
                HARD_GUTS,
            ),
            def(
                GaugeType::ExHard,
                Some(ClearType::ExHard),
                GaugeModifier::LimitIncrement,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.15, 0.06, 0.0, -8.0, -16.0, -8.0],
                &[],
            ),
            def(
                GaugeType::Hazard,
                None,
                GaugeModifier::None,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.15, 0.06, 0.0, -100.0, -100.0, -10.0],
                &[],
            ),
            def(
                GaugeType::Class,
                Some(ClearType::Normal),
                GaugeModifier::None,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.15, 0.12, 0.06, -1.5, -3.0, -1.5],
                CLASS_GUTS,
            ),
            def(
                GaugeType::ExClass,
                Some(ClearType::Hard),
                GaugeModifier::None,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.15, 0.12, 0.03, -3.0, -6.0, -3.0],
                &[],
            ),
            def(
                GaugeType::ExHardClass,
                Some(ClearType::ExHard),
                GaugeModifier::None,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.15, 0.06, 0.0, -5.0, -10.0, -5.0],
                &[],
            ),
        ],
        GaugeProperty::Pms => [
            def(
                GaugeType::AssistEasy,
                Some(ClearType::LightAssistEasy),
                GaugeModifier::Total,
                2.0,
                120.0,
                30.0,
                65.0,
                [1.0, 1.0, 0.5, -1.0, -2.0, -2.0],
                &[],
            ),
            def(
                GaugeType::Easy,
                Some(ClearType::Easy),
                GaugeModifier::Total,
                2.0,
                120.0,
                30.0,
                85.0,
                [1.0, 1.0, 0.5, -1.0, -3.0, -3.0],
                &[],
            ),
            def(
                GaugeType::Normal,
                Some(ClearType::Normal),
                GaugeModifier::Total,
                2.0,
                120.0,
                30.0,
                85.0,
                [1.0, 1.0, 0.5, -2.0, -6.0, -6.0],
                &[],
            ),
            def(
                GaugeType::Hard,
                Some(ClearType::Hard),
                GaugeModifier::LimitIncrement,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.15, 0.12, 0.03, -5.0, -10.0, -10.0],
                HARD_GUTS,
            ),
            def(
                GaugeType::ExHard,
                Some(ClearType::ExHard),
                GaugeModifier::LimitIncrement,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.15, 0.06, 0.0, -10.0, -15.0, -15.0],
                &[],
            ),
            def(
                GaugeType::Hazard,
                None,
                GaugeModifier::None,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.15, 0.06, 0.0, -100.0, -100.0, -100.0],
                &[],
            ),
            def(
                GaugeType::Class,
                Some(ClearType::Normal),
                GaugeModifier::None,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.15, 0.12, 0.06, -1.5, -3.0, -3.0],
                CLASS_GUTS,
            ),
            def(
                GaugeType::ExClass,
                Some(ClearType::Hard),
                GaugeModifier::None,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.15, 0.12, 0.03, -3.0, -6.0, -6.0],
                &[],
            ),
            def(
                GaugeType::ExHardClass,
                Some(ClearType::ExHard),
                GaugeModifier::None,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.15, 0.06, 0.0, -5.0, -10.0, -10.0],
                &[],
            ),
        ],
        GaugeProperty::Keyboard => [
            def(
                GaugeType::AssistEasy,
                Some(ClearType::LightAssistEasy),
                GaugeModifier::Total,
                2.0,
                100.0,
                30.0,
                50.0,
                [1.0, 1.0, 0.5, -1.0, -2.0, -1.0],
                &[],
            ),
            def(
                GaugeType::Easy,
                Some(ClearType::Easy),
                GaugeModifier::Total,
                2.0,
                100.0,
                20.0,
                70.0,
                [1.0, 1.0, 0.5, -1.0, -3.0, -1.0],
                &[],
            ),
            def(
                GaugeType::Normal,
                Some(ClearType::Normal),
                GaugeModifier::Total,
                2.0,
                100.0,
                20.0,
                70.0,
                [1.0, 1.0, 0.5, -2.0, -4.0, -2.0],
                &[],
            ),
            def(
                GaugeType::Hard,
                Some(ClearType::Hard),
                GaugeModifier::LimitIncrement,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.2, 0.2, 0.1, -4.0, -8.0, -4.0],
                HARD_GUTS,
            ),
            def(
                GaugeType::ExHard,
                Some(ClearType::ExHard),
                GaugeModifier::LimitIncrement,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.2, 0.1, 0.0, -6.0, -12.0, -6.0],
                &[],
            ),
            def(
                GaugeType::Hazard,
                None,
                GaugeModifier::None,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.2, 0.1, 0.0, -100.0, -100.0, -100.0],
                &[],
            ),
            def(
                GaugeType::Class,
                Some(ClearType::Normal),
                GaugeModifier::None,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.2, 0.2, 0.1, -1.5, -3.0, -1.5],
                CLASS_GUTS,
            ),
            def(
                GaugeType::ExClass,
                Some(ClearType::Hard),
                GaugeModifier::None,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.2, 0.2, 0.1, -3.0, -6.0, -3.0],
                &[],
            ),
            def(
                GaugeType::ExHardClass,
                Some(ClearType::ExHard),
                GaugeModifier::None,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.2, 0.1, 0.0, -5.0, -10.0, -5.0],
                &[],
            ),
        ],
        GaugeProperty::Lr2 => [
            def(
                GaugeType::AssistEasy,
                Some(ClearType::LightAssistEasy),
                GaugeModifier::Total,
                2.0,
                100.0,
                20.0,
                60.0,
                [1.2, 1.2, 0.6, -3.2, -4.8, -1.6],
                &[],
            ),
            def(
                GaugeType::Easy,
                Some(ClearType::Easy),
                GaugeModifier::Total,
                2.0,
                100.0,
                20.0,
                80.0,
                [1.2, 1.2, 0.6, -3.2, -4.8, -1.6],
                &[],
            ),
            def(
                GaugeType::Normal,
                Some(ClearType::Normal),
                GaugeModifier::Total,
                2.0,
                100.0,
                20.0,
                80.0,
                [1.0, 1.0, 0.5, -4.0, -6.0, -2.0],
                &[],
            ),
            def(
                GaugeType::Hard,
                Some(ClearType::Hard),
                GaugeModifier::ModifyDamage,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.1, 0.1, 0.05, -6.0, -10.0, -2.0],
                BEATORAJA_LR2_GUTS,
            ),
            def(
                GaugeType::ExHard,
                Some(ClearType::ExHard),
                GaugeModifier::ModifyDamage,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.1, 0.1, 0.05, -12.0, -20.0, -2.0],
                &[],
            ),
            def(
                GaugeType::Hazard,
                None,
                GaugeModifier::None,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.15, 0.06, 0.0, -100.0, -100.0, -10.0],
                &[],
            ),
            def(
                GaugeType::Class,
                Some(ClearType::Normal),
                GaugeModifier::None,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.1, 0.1, 0.05, -2.0, -3.0, -2.0],
                BEATORAJA_LR2_GUTS,
            ),
            def(
                GaugeType::ExClass,
                Some(ClearType::Hard),
                GaugeModifier::None,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.1, 0.1, 0.05, -6.0, -10.0, -2.0],
                BEATORAJA_LR2_GUTS,
            ),
            def(
                GaugeType::ExHardClass,
                Some(ClearType::ExHard),
                GaugeModifier::None,
                0.0,
                100.0,
                100.0,
                0.0,
                [0.1, 0.1, 0.05, -12.0, -20.0, -2.0],
                &[],
            ),
        ],
    }
}
