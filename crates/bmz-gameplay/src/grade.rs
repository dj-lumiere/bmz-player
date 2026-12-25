//! The twelve Melodia grades, picked from the accuracy `score / (COOL score * notes)`.

/// Score of a COOL in the Melodia rule, 300 by default. A held long note tick is worth the same.
pub fn cool_score() -> u32 {
    melodia_rule().cool_score
}

/// Score of a GREAT, 150 by default.
pub fn great_score() -> u32 {
    melodia_rule().great_score
}

/// Score of a GOOD, 41 by default.
pub fn good_score() -> u32 {
    melodia_rule().good_score
}

/// Result grade from best to worst. S is every note COOL.
use crate::rule::melodia_rule;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MelodiaGrade {
    S,
    AaaPlus,
    Aaa,
    AaPlus,
    Aa,
    APlus,
    A,
    B,
    C,
    D,
    E,
    F,
}

impl MelodiaGrade {
    pub const ALL: [Self; 12] = [
        Self::S,
        Self::AaaPlus,
        Self::Aaa,
        Self::AaPlus,
        Self::Aa,
        Self::APlus,
        Self::A,
        Self::B,
        Self::C,
        Self::D,
        Self::E,
        Self::F,
    ];

    /// Lower bound of the accuracy in percent. S needs 100%.
    pub const fn border_percent(self) -> u32 {
        [100, 95, 90, 85, 80, 75, 70, 60, 50, 40, 30, 0][self as usize]
    }

    /// The grade of `score` out of `max_score`. No notes yet is F.
    pub fn from_score(score: u32, max_score: u32) -> Self {
        if max_score == 0 {
            return Self::F;
        }
        let score = u64::from(score.min(max_score));
        let max = u64::from(max_score);
        if score == max {
            return Self::S;
        }
        for grade in &Self::ALL[1..11] {
            if score * 100 >= max * u64::from(grade.border_percent()) {
                return *grade;
            }
        }
        Self::F
    }

    /// The next better grade. S stays S.
    pub fn next(self) -> Self {
        if self == Self::S { Self::S } else { Self::ALL[self as usize - 1] }
    }

    /// The beatoraja skin rank slot: 0 AAA, 1 AA, 2 A, 3 B, 4 C, 5 D, 6 E, 7 F.
    pub const fn beatoraja_slot(self) -> usize {
        match self {
            Self::S | Self::AaaPlus | Self::Aaa => 0,
            Self::AaPlus | Self::Aa => 1,
            Self::APlus | Self::A => 2,
            other => other as usize - 4,
        }
    }

    pub const fn index(self) -> usize {
        self as usize
    }
}

/// What a refresh of a chart is worth: SUM OF BEST minus the best score, when the SUM OF BEST
/// grade is at least one grade above the best grade.
pub fn refresh_gain(best: u32, sum_of_best: u32, max_score: u32) -> Option<u32> {
    (MelodiaGrade::from_score(sum_of_best, max_score) < MelodiaGrade::from_score(best, max_score))
        .then(|| sum_of_best.saturating_sub(best))
}

/// The least score that reaches a border of `percent` of `max_score`, rounded up.
pub fn border_score(percent: u32, max_score: u32) -> u32 {
    (u64::from(max_score) * u64::from(percent)).div_ceil(100).min(u64::from(u32::MAX)) as u32
}

/// The score of a judge in the Melodia rule.
pub fn judge_score(judge: bmz_core::judge::Judge) -> u32 {
    use bmz_core::judge::Judge;
    match judge {
        Judge::PGreat => cool_score(),
        Judge::Great => great_score(),
        Judge::Good => good_score(),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_gain_needs_a_better_grade() {
        // 1000 notes: AA is 80% (240000), AA+ is 85% (255000).
        assert_eq!(refresh_gain(250_000, 254_999, 300_000), None);
        assert_eq!(refresh_gain(250_000, 255_000, 300_000), Some(5_000));
        assert_eq!(refresh_gain(299_700, 300_000, 300_000), Some(300));
        assert_eq!(refresh_gain(300_000, 300_000, 300_000), None);
    }

    #[test]
    fn grades_follow_the_accuracy_borders_inclusively() {
        let grade = |percent: u32| MelodiaGrade::from_score(percent, 100);
        assert_eq!(grade(100), MelodiaGrade::S);
        assert_eq!(grade(99), MelodiaGrade::AaaPlus);
        assert_eq!(grade(95), MelodiaGrade::AaaPlus);
        assert_eq!(grade(94), MelodiaGrade::Aaa);
        assert_eq!(grade(90), MelodiaGrade::Aaa);
        assert_eq!(grade(85), MelodiaGrade::AaPlus);
        assert_eq!(grade(80), MelodiaGrade::Aa);
        assert_eq!(grade(75), MelodiaGrade::APlus);
        assert_eq!(grade(70), MelodiaGrade::A);
        assert_eq!(grade(60), MelodiaGrade::B);
        assert_eq!(grade(50), MelodiaGrade::C);
        assert_eq!(grade(40), MelodiaGrade::D);
        assert_eq!(grade(30), MelodiaGrade::E);
        assert_eq!(grade(29), MelodiaGrade::F);
        assert_eq!(MelodiaGrade::from_score(0, 0), MelodiaGrade::F);
    }

    #[test]
    fn slots_and_next_follow_the_design_table() {
        let slots: Vec<_> = MelodiaGrade::ALL.iter().map(|g| g.beatoraja_slot()).collect();
        assert_eq!(slots, [0, 0, 0, 1, 1, 2, 2, 3, 4, 5, 6, 7]);
        assert_eq!(MelodiaGrade::S.next(), MelodiaGrade::S);
        assert_eq!(MelodiaGrade::F.next(), MelodiaGrade::E);
        assert_eq!(MelodiaGrade::Aaa.next(), MelodiaGrade::AaaPlus);
    }
}
