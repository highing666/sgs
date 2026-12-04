//! ISMCTS state determinization & hand negative-evidence weights (ADR-0005, spec 02 §4.2, spec 03 §5.4).

use rand_core::RngCore;

use crate::deck::card_def;
use crate::rng::{gen_range_u64, shuffle_slice};
use crate::state::{Frame, GameState, PendingDecisionKind};
use crate::types::{
    CARD_COUNT, CardColor, CardId, CardKind, FixedVec, MatchStatus, Role, SEAT_COUNT, Seat,
    SpecialPileKind, Zone,
};

/// Recommended lower floor for soft negative-evidence multipliers (spec 03 §5.4).
pub const MIN_NEG_EVIDENCE_WEIGHT: f32 = 0.05;

/// Lightweight per-seat hand negative-evidence multipliers passed into `determinize`.
/// All multipliers default to `1.0` (neutral prior). Values in `[0.0, 1.0)` down-weight
/// matching cards when sampling unknown hidden hands for that seat.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct SeatHandEvidence {
    /// Multiplier for Jink (【闪】) cards.
    pub jink: f32,
    /// Multiplier for Peach (【桃】) cards.
    pub peach: f32,
    /// Multiplier for Nullification (【无懈可击】) cards.
    pub nullify: f32,
    /// Multiplier for Slash & direct offensive trick cards.
    pub offense: f32,
    /// Multiplier for Red cards (Heart / Diamond).
    pub red: f32,
    /// Multiplier for Black cards (Spade / Club).
    pub black: f32,
    /// Multiplier for high-rank cards (rank >= 10, i.e. 10/J/Q/K).
    pub high_point: f32,
}

impl Default for SeatHandEvidence {
    fn default() -> Self {
        Self::neutral()
    }
}

impl SeatHandEvidence {
    pub const fn neutral() -> Self {
        Self {
            jink: 1.0,
            peach: 1.0,
            nullify: 1.0,
            offense: 1.0,
            red: 1.0,
            black: 1.0,
            high_point: 1.0,
        }
    }

    /// Reset all multipliers back to neutral `1.0` (e.g. when a seat's hand becomes empty).
    pub fn reset(&mut self) {
        *self = Self::neutral();
    }

    /// Linearly regress all multipliers toward `1.0` when `drawn` unknown cards enter a hand
    /// that previously held `old_hand_len` cards: `w_new = (n * w_old + d * 1.0) / (n + d)`.
    pub fn decay_on_draw(&mut self, old_hand_len: usize, drawn: usize) {
        if drawn == 0 {
            return;
        }
        if old_hand_len == 0 {
            self.reset();
            return;
        }
        let n = old_hand_len as f32;
        let d = drawn as f32;
        let denom = n + d;
        for w in [
            &mut self.jink,
            &mut self.peach,
            &mut self.nullify,
            &mut self.offense,
            &mut self.red,
            &mut self.black,
            &mut self.high_point,
        ] {
            *w = (n * *w + d) / denom;
        }
    }

    /// Compute the composite sampling weight for placing `card_id` into this seat's hidden hand.
    pub fn card_weight(&self, card_id: CardId) -> f32 {
        let def = card_def(card_id);
        let mut w = 1.0f32;
        match def.kind {
            CardKind::Jink => w *= self.jink.max(0.0),
            CardKind::Peach => w *= self.peach.max(0.0),
            CardKind::Nullification => w *= self.nullify.max(0.0),
            CardKind::Slash
            | CardKind::FireSlash
            | CardKind::ThunderSlash
            | CardKind::Duel
            | CardKind::FireAttack
            | CardKind::SavageAssault
            | CardKind::ArcheryAttack => w *= self.offense.max(0.0),
            _ => {}
        }
        match def.suit.color() {
            CardColor::Red => w *= self.red.max(0.0),
            CardColor::Black => w *= self.black.max(0.0),
            CardColor::Colorless => {}
        }
        if def.rank.value() >= 10 {
            w *= self.high_point.max(0.0);
        }
        if w.is_finite() { w.max(0.0) } else { 0.0 }
    }
}

/// Per-seat lightweight negative-evidence weights for unknown hand cards (used by `determinize`).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct HandNegEvidence {
    pub seats: [SeatHandEvidence; SEAT_COUNT as usize],
}

impl Default for HandNegEvidence {
    fn default() -> Self {
        Self::neutral()
    }
}

impl HandNegEvidence {
    pub const fn neutral() -> Self {
        Self {
            seats: [SeatHandEvidence::neutral(); SEAT_COUNT as usize],
        }
    }
}

/// Draw one index from `pool` proportional to `evidence.card_weight(card)`.
/// Falls back to uniform draw if all remaining cards have zero total weight.
fn sample_weighted_index(
    pool: &[CardId],
    evidence: &SeatHandEvidence,
    rng: &mut impl RngCore,
) -> usize {
    let mut total = 0.0f64;
    for &card in pool {
        total += f64::from(evidence.card_weight(card));
    }
    if total <= 0.0 || !total.is_finite() {
        return gen_range_u64(rng, pool.len());
    }

    // Uniform f64 in [0.0, 1.0) using top 53 random bits.
    let unit = ((rng.next_u64() >> 11) as f64) * (1.0 / ((1u64 << 53) as f64));
    let target = unit * total;
    let mut acc = 0.0f64;
    for (idx, &card) in pool.iter().enumerate() {
        acc += f64::from(evidence.card_weight(card));
        if acc > target {
            return idx;
        }
    }
    pool.len() - 1
}

/// Swap-remove `index` from a `FixedVec` in O(1) when order inside the pool does not matter.
fn swap_remove_fixed<const N: usize>(vec: &mut FixedVec<CardId, N>, index: usize) -> CardId {
    let last_idx = vec.len() - 1;
    if index != last_idx {
        let slice = vec.as_mut_slice();
        slice.swap(index, last_idx);
    }
    vec.pop().expect("non-empty pool")
}

/// Construct a self-consistent determinized world for SO-ISMCTS from `viewer`'s perspective:
/// - Fixes all public zones, known roles (Lord, self, dead, revealed, or `Finished`),
///   `viewer`'s own hand (when alive), and any visible `SpecialPile`.
/// - Redistributes all unknown physical cards (other seats' hands + `DrawPile` + hidden
///   `SpecialPile`s) using `neg_weights` and `sim_rng`, preserving exact zone counts and
///   160-card conservation.
/// - Assigns `sampled_roles` to seats whose `Role` is hidden from `viewer`.
/// - Reseeds the embedded `GameRng` from `sim_rng` so simulated future draws cannot peek at truth.
/// - Rebuilds `pending_blind_map` if an active `ChooseZoneCard` targets a redistributed hand.
///
/// Guarantees:
/// 1. `project_view(&det, ViewerScope::Seat(viewer)) == project_view(state, ViewerScope::Seat(viewer))`
/// 2. `det.verify_invariants().is_ok()` (when `state.verify_invariants().is_ok()`)
pub fn determinize(
    state: &GameState,
    viewer: Seat,
    sampled_roles: [Role; SEAT_COUNT as usize],
    neg_weights: &HandNegEvidence,
    sim_rng: &mut impl RngCore,
) -> GameState {
    let mut out = *state;
    let is_finished = state.status == MatchStatus::Finished;
    let viewer_alive = state.players[viewer.index()].alive;

    // 1. Apply sampled roles ONLY to seats whose role is hidden from `viewer`.
    for idx in 0..usize::from(SEAT_COUNT) {
        let target = Seat(idx as u8);
        let p = &state.players[idx];
        let role_visible =
            is_finished || p.role_revealed || target == Seat::LORD || !p.alive || target == viewer;
        if !role_visible {
            out.players[idx].role = sampled_roles[idx];
        }
    }

    // 2. Gather all unknown cards into `pool` and record exact counts to refill.
    let mut pool: FixedVec<CardId, CARD_COUNT> = FixedVec::new();
    let mut hidden_hand_counts = [0usize; SEAT_COUNT as usize];

    for s in 0..usize::from(SEAT_COUNT) {
        let seat = Seat(s as u8);
        let hand_is_known = seat == viewer && viewer_alive;
        if !hand_is_known {
            let hand = state.zones.hand(seat);
            hidden_hand_counts[s] = hand.len();
            for &c in hand {
                pool.push(c);
            }
            out.zones.hands[s].clear();
        }
    }

    // Hidden SpecialPiles (e.g. another seat's Qianxun pile before Finished).
    let mut hidden_special_counts = [0usize; SEAT_COUNT as usize];
    let mut kept_special: FixedVec<CardId, CARD_COUNT> = FixedVec::new();
    for &c in state.zones.special_pile_cards.iter() {
        if let Zone::SpecialPile(owner, kind) = state.zones.zone_of(c) {
            let can_see = kind.is_public()
                || is_finished
                || (owner == viewer && state.players[owner.index()].alive);
            if can_see {
                kept_special.push(c);
            } else {
                debug_assert_eq!(kind, SpecialPileKind::Qianxun);
                hidden_special_counts[owner.index()] += 1;
                pool.push(c);
            }
        }
    }
    out.zones.special_pile_cards = kept_special;

    // DrawPile is always unknown.
    for &c in state.zones.draw_pile.iter() {
        pool.push(c);
    }
    out.zones.draw_pile.clear();

    // 3. Weighted sampling without replacement into hidden hands in randomized seat order.
    let mut seat_order: [usize; SEAT_COUNT as usize] = core::array::from_fn(|i| i);
    shuffle_slice(&mut seat_order, sim_rng);

    for s_idx in seat_order {
        let need = hidden_hand_counts[s_idx];
        if need == 0 {
            continue;
        }
        let evidence = &neg_weights.seats[s_idx];
        let seat = Seat(s_idx as u8);
        for _ in 0..need {
            let chosen_idx = sample_weighted_index(pool.as_slice(), evidence, sim_rng);
            let card = swap_remove_fixed(&mut pool, chosen_idx);
            out.zones.hands[s_idx].push(card);
            out.zones.card_zone[card.index()] = Zone::Hand(seat);
        }
    }

    // 4. Uniformly redistribute remaining unknown cards into hidden special piles and draw pile.
    shuffle_slice(pool.as_mut_slice(), sim_rng);

    for (s_idx, &need) in hidden_special_counts.iter().enumerate() {
        if need == 0 {
            continue;
        }
        let seat = Seat(s_idx as u8);
        for _ in 0..need {
            let card = pool.pop().expect("pool count matches hidden zones");
            out.zones.special_pile_cards.push(card);
            out.zones.card_zone[card.index()] = Zone::SpecialPile(seat, SpecialPileKind::Qianxun);
        }
    }

    while let Some(card) = pool.pop() {
        out.zones.draw_pile.push(card);
        out.zones.card_zone[card.index()] = Zone::DrawPile;
    }

    // 5. If an active ChooseZoneCard blind-pick targets a redistributed hand, refresh pending_blind_map.
    if let PendingDecisionKind::ChooseZoneCard {
        target,
        allow_hand: true,
        ..
    } = out.pending.kind
        && hidden_hand_counts[target.index()] > 0
    {
        out.pending_blind_map.clear();
        let hand = out.zones.hand(target);
        let len = hand.len();
        let mut shuffled = [CardId(0); CARD_COUNT];
        shuffled[..len].copy_from_slice(hand);
        shuffle_slice(&mut shuffled[..len], sim_rng);
        for &c in &shuffled[..len] {
            out.pending_blind_map.push(c);
        }
    }

    // 5b. Remap any hidden in-hand Pindian card choices whose owning hand was redistributed
    //     so rollouts neither leak the true card rank nor reference a card now in another zone.
    for entry in out.stack.iter_mut() {
        if let Frame::Pindian(pf) = &mut entry.frame {
            if let Some(orig_init) = pf.initiator_card
                && state.zones.zone_of(orig_init) == Zone::Hand(pf.initiator)
                && !(pf.initiator == viewer && viewer_alive)
            {
                let hand = out.zones.hand(pf.initiator);
                pf.initiator_card = if hand.is_empty() {
                    None
                } else {
                    Some(hand[gen_range_u64(sim_rng, hand.len())])
                };
            }
            if let Some(orig_tgt) = pf.target_card
                && state.zones.zone_of(orig_tgt) == Zone::Hand(pf.target)
                && !(pf.target == viewer && viewer_alive)
            {
                let hand = out.zones.hand(pf.target);
                pf.target_card = if hand.is_empty() {
                    None
                } else {
                    Some(hand[gen_range_u64(sim_rng, hand.len())])
                };
            }
        }
    }

    // 6. Isolate embedded GameRng so simulated rollouts cannot peek at real future draws.
    out.rng.reseed_from_rng(sim_rng);
    if out.rng == state.rng {
        out.rng.reseed_from_rng(sim_rng);
    }

    out
}
