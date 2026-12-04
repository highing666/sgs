//! ISMCTS state determinization & hand negative-evidence weights (implemented in #22).

use rand_core::RngCore;

use crate::state::GameState;
use crate::types::{Role, SEAT_COUNT, Seat};

/// Per-seat lightweight negative-evidence weights for unknown hand cards (used by `determinize`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HandNegEvidence {
    pub seat_weights: [[f32; 4]; SEAT_COUNT as usize],
}

/// Stub signature reserved for M1 #22: fixes `viewer`'s known information, redistributes unknown
/// cards weighted by `neg_weights`, assigns `sampled_roles`, and reseeds `GameState.rng`.
pub fn determinize(
    state: &GameState,
    _viewer: Seat,
    sampled_roles: [Role; SEAT_COUNT as usize],
    _neg_weights: &HandNegEvidence,
    sim_rng: &mut impl RngCore,
) -> GameState {
    let mut out = *state;
    for (idx, role) in sampled_roles.into_iter().enumerate() {
        out.players[idx].role = role;
    }
    out.rng.reseed_from_rng(sim_rng);
    out
}
