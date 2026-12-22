use serde::{Deserialize, Serialize};

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClearType {
    NoPlay = 0,
    Failed = 1,
    AssistEasy = 2,
    LightAssistEasy = 3,
    Easy = 4,
    Normal = 5,
    Hard = 6,
    ExHard = 7,
    /// Melodia only: a cleared HAZARD play that is not a FULL COMBO. Skins draw it as EXHARD.
    HazardClear = 8,
    FullCombo = 9,
    Perfect = 10,
    Max = 11,
}

impl ClearType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NoPlay => "NoPlay",
            Self::Failed => "Failed",
            Self::AssistEasy => "AssistEasy",
            Self::LightAssistEasy => "LightAssistEasy",
            Self::Easy => "Easy",
            Self::Normal => "Normal",
            Self::Hard => "Hard",
            Self::ExHard => "ExHard",
            Self::HazardClear => "HazardClear",
            Self::FullCombo => "FullCombo",
            Self::Perfect => "Perfect",
            Self::Max => "Max",
        }
    }

    /// `as_str()` の逆変換。DB / snapshot に保存された clear type ラベルを
    /// enum へ戻す。未知のラベルは `None`。
    pub fn from_label(label: &str) -> Option<Self> {
        Some(match label {
            "NoPlay" => Self::NoPlay,
            "Failed" => Self::Failed,
            "AssistEasy" => Self::AssistEasy,
            "LightAssistEasy" => Self::LightAssistEasy,
            "Easy" => Self::Easy,
            "Normal" => Self::Normal,
            "Hard" => Self::Hard,
            "ExHard" => Self::ExHard,
            "HazardClear" => Self::HazardClear,
            "FullCombo" => Self::FullCombo,
            "Perfect" => Self::Perfect,
            "Max" => Self::Max,
            _ => return None,
        })
    }

    /// The lamp number a skin draws: 0 to 10 as in beatoraja. HAZARD CLEAR uses the EXHARD slot (7).
    pub const fn lamp_index(self) -> u8 {
        match self {
            Self::HazardClear => Self::ExHard as u8,
            Self::FullCombo | Self::Perfect | Self::Max => self as u8 - 1,
            other => other as u8,
        }
    }

    /// `lamp_index` of a stored label. NoPlay and unknown labels are 0.
    pub fn lamp_index_from_label(label: &str) -> u8 {
        Self::from_label(label).map_or(0, Self::lamp_index)
    }

    /// CLEAR ソート / フォルダランプ用の順位。`NoPlay` と未知ラベルは 0、
    /// それ以外は enum discriminant 順 (Failed=1 .. Max=11)。
    pub fn rank_from_label(label: &str) -> u8 {
        Self::from_label(label).map_or(0, |clear| clear as u8)
    }
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GaugeType {
    AssistEasy = 0,
    Easy = 1,
    Normal = 2,
    Hard = 3,
    ExHard = 4,
    Hazard = 5,
    Class = 6,
    ExClass = 7,
    ExHardClass = 8,
}

impl GaugeType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AssistEasy => "AssistEasy",
            Self::Easy => "Easy",
            Self::Normal => "Normal",
            Self::Hard => "Hard",
            Self::ExHard => "ExHard",
            Self::Hazard => "Hazard",
            Self::Class => "Class",
            Self::ExClass => "ExClass",
            Self::ExHardClass => "ExHardClass",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_CLEAR_TYPES: [ClearType; 12] = [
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

    #[test]
    fn clear_type_label_roundtrips() {
        for clear in ALL_CLEAR_TYPES {
            assert_eq!(ClearType::from_label(clear.as_str()), Some(clear));
        }
        assert_eq!(ClearType::from_label("unknown"), None);
    }

    #[test]
    fn clear_type_rank_follows_discriminant_order() {
        for clear in ALL_CLEAR_TYPES {
            assert_eq!(ClearType::rank_from_label(clear.as_str()), clear as u8);
        }
        // NoPlay と未知ラベルはどちらも 0。
        assert_eq!(ClearType::rank_from_label("NoPlay"), 0);
        assert_eq!(ClearType::rank_from_label("unknown"), 0);
    }

    #[test]
    fn hazard_clear_ranks_between_exhard_and_full_combo_but_skins_see_the_exhard_slot() {
        assert!(ClearType::HazardClear as u8 > ClearType::ExHard as u8);
        assert!((ClearType::HazardClear as u8) < ClearType::FullCombo as u8);
        assert_eq!(ClearType::rank_from_label("HazardClear"), ClearType::HazardClear as u8);
        // Skins keep the beatoraja lamp numbers 0 to 10.
        let lamps: Vec<u8> = ALL_CLEAR_TYPES.iter().map(|clear| clear.lamp_index()).collect();
        assert_eq!(lamps, vec![0, 1, 2, 3, 4, 5, 6, 7, 7, 8, 9, 10]);
        assert_eq!(ClearType::lamp_index_from_label("HazardClear"), 7);
        assert_eq!(ClearType::from_label("HazardClear"), Some(ClearType::HazardClear));
    }
}
