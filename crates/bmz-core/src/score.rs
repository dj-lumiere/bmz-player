/// The EX score rank from AAA (0) to F (7). Charts with no scored notes have no rank.
pub fn score_rank_index(ex_score: u32, total_notes: u32) -> Option<usize> {
    let max_score = total_notes.saturating_mul(2);
    if max_score == 0 {
        return None;
    }

    // E starts at 2/9 of the maximum, and AAA starts at 8/9.
    let ninths = u64::from(ex_score.min(max_score)) * 9 / u64::from(max_score);
    Some(8 - ninths.clamp(1, 8) as usize)
}

/// The beatoraja rank slot (0 AAA ... 7 F) of a Melodia score out of 300 a note.
/// AAA starts at 90%, AA at 80%, A at 70%, B at 60%, C at 50%, D at 40% and E at 30%.
pub fn melodia_rank_index(score: u32, total_notes: u32) -> Option<usize> {
    melodia_rank_index_scaled(score, total_notes, 300)
}

/// `melodia_rank_index` over `total_notes * per_note` as the most. A chart with long notes has a
/// maximum that is not a whole number of 300 notes, so it is given in units of 100.
pub fn melodia_rank_index_scaled(score: u32, total_notes: u32, per_note: u32) -> Option<usize> {
    let max_score = u64::from(total_notes) * u64::from(per_note);
    if max_score == 0 {
        return None;
    }
    let score = u64::from(score).min(max_score);
    Some([90_u64, 80, 70, 60, 50, 40, 30].iter().position(|border| score * 100 >= max_score * border).unwrap_or(7))
}

/// The score a note gives at most is 2 in the EX score and 300 or 100 in the Melodia rule, where
/// 100 stands for the units a chart with long notes is counted in.
pub const fn is_melodia_per_note(per_note: u32) -> bool {
    per_note >= 100
}

/// `score_rank_index` for a play that scores `per_note` at most for a note (2, or 300 in Melodia).
pub fn score_rank_index_scaled(score: u32, total_notes: u32, per_note: u32) -> Option<usize> {
    if is_melodia_per_note(per_note) {
        melodia_rank_index_scaled(score, total_notes, per_note)
    } else {
        score_rank_index(score, total_notes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn melodia_ranks_follow_a_maximum_in_units_of_100() {
        // 25 units of 100 is a maximum of 2500.
        assert_eq!(melodia_rank_index_scaled(2_250, 25, 100), Some(0));
        assert_eq!(melodia_rank_index_scaled(2_249, 25, 100), Some(1));
        assert_eq!(score_rank_index_scaled(2_250, 25, 100), Some(0));
        assert_eq!(score_rank_index_scaled(2_250, 10, 300), Some(2));
        assert!(is_melodia_per_note(300) && is_melodia_per_note(100) && !is_melodia_per_note(2));
    }
}
