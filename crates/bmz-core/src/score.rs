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
    let max_score = u64::from(total_notes) * 300;
    if max_score == 0 {
        return None;
    }
    let score = u64::from(score).min(max_score);
    Some([90_u64, 80, 70, 60, 50, 40, 30].iter().position(|border| score * 100 >= max_score * border).unwrap_or(7))
}

/// `score_rank_index` for a play that scores `per_note` at most for a note (2, or 300 in Melodia).
pub fn score_rank_index_scaled(score: u32, total_notes: u32, per_note: u32) -> Option<usize> {
    if per_note == 300 { melodia_rank_index(score, total_notes) } else { score_rank_index(score, total_notes) }
}
