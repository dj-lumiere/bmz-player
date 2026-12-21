use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub enum RuleMode {
    #[default]
    Beatoraja,
    Lr2Oraja,
    Dx,
    Lr2,
    /// Melodia: its own windows, all-survival gauges and combo rule.
    Melodia,
}

impl RuleMode {
    pub const ALL: [Self; 3] = [Self::Beatoraja, Self::Lr2Oraja, Self::Dx];

    /// Whether a score of this rule can go to an IR. LR2 and Melodia scores stay local.
    pub const fn sends_to_ir(self) -> bool {
        !matches!(self, Self::Lr2 | Self::Melodia)
    }

    /// Melodia has no course gauges, so its scores are not played as a course.
    pub const fn plays_courses(self) -> bool {
        !matches!(self, Self::Melodia)
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Beatoraja => "beatoraja",
            Self::Lr2Oraja => "LR2oraja",
            Self::Dx => "DX",
            Self::Lr2 => "LR2",
            Self::Melodia => "Melodia",
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Beatoraja => "Beatoraja",
            Self::Lr2Oraja => "Lr2Oraja",
            Self::Dx => "Dx",
            Self::Lr2 => "Lr2",
            Self::Melodia => "Melodia",
        }
    }

    pub fn from_str_opt(value: &str) -> Option<Self> {
        match value {
            "Beatoraja" => Some(Self::Beatoraja),
            "Lr2Oraja" => Some(Self::Lr2Oraja),
            "Dx" => Some(Self::Dx),
            "Lr2" => Some(Self::Lr2),
            "Melodia" => Some(Self::Melodia),
            _ => None,
        }
    }
}
