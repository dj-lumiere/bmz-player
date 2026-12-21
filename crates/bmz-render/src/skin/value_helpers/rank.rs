use super::*;

pub(super) fn best_rank_op_matches(op: i32, state: &SkinDrawState) -> bool {
    if state.in_settings {
        return false;
    }
    let score = if state.result_failed.is_some() {
        result_mybest_ex_score_display(state)
    } else {
        result_mybest_ex_score(state)
    };
    let (notes, per_note) = state.basis_play();
    let Some(rank) = rank_index(score, notes, per_note) else {
        return false;
    };
    op == 320 + rank as i32
}

/// 現在のランク判定の基準値 (ex_score, notes)。
/// Play 画面では beatoraja の `qualifyNowRank` と同じく past notes を分母にする。
pub(super) fn current_rank_inputs(state: &SkinDrawState) -> (Option<u32>, u32, u32) {
    if state.result_failed.is_some() {
        let (notes, per_note) = state.basis_play();
        (Some(state.ex_score), notes, per_note)
    } else if state.select_screen {
        let (notes, per_note) = state.basis_select();
        (state.select_ex_score, notes, per_note)
    } else if current_score_rate_notes(state).is_some() {
        let (notes, per_note) = state.basis_judged();
        (Some(state.ex_score), notes, per_note)
    } else {
        let (notes, per_note) = state.basis_play();
        (Some(state.ex_score), notes, per_note)
    }
}

pub(super) fn current_rank_index(state: &SkinDrawState) -> Option<usize> {
    let (ex_score, total_notes, per_note) = current_rank_inputs(state);
    if !state.select_screen
        && state.result_failed.is_none()
        && total_notes == 0
        && current_score_rate_notes(state) == Some(0)
    {
        return rank_index(Some(if state.score_per_note == 300 { 300 } else { 2 }), 1, state.score_per_note);
    }
    rank_index(ex_score, total_notes, per_note)
}

pub(super) fn rank_index(ex_score: Option<u32>, total_notes: u32, per_note: u32) -> Option<usize> {
    bmz_core::score::score_rank_index_scaled(ex_score?, total_notes, per_note)
}
