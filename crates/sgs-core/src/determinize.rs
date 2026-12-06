//! ISMCTS state determinization & hand negative-evidence weights (ADR-0005, spec 02 §4.2, spec 03 §5.4).

use rand_core::RngCore;

use crate::deck::card_def;
use crate::protocol::ViewerScope;
use crate::rng::{GameRng, gen_range_u64};
use crate::state::{Frame, GameState, ShuStrategySkillState, SkillActionFrame, SkillActionState};
use crate::types::{CardColor, CardId, CardKind, FixedVec, Role, SEAT_COUNT, Seat, Zone};
use crate::visibility;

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
///   `viewer`'s own hand (when alive), any visible `SpecialPile`, and prompt-revealed top
///   `DrawPile` cards visible to `viewer` (active `Guanxing` owned by `viewer`).
/// - Redistributes all unknown physical cards (other seats' hands + non-pinned `DrawPile` +
///   hidden `SpecialPile`s) using `neg_weights` and `sim_rng`, preserving exact zone counts and
///   160-card conservation.
/// - Assigns `sampled_roles` to seats whose `Role` is hidden from `viewer`.
/// - Reseeds the embedded `GameRng` from `sim_rng` so simulated future draws cannot peek at truth.
/// - Rebuilds `pending_blind_map` if an active `ChooseZoneCard` targets a redistributed hand,
///   remaps hidden in-hand `Pindian` choices, and refreshes hidden `Guanxing` pools to match the
///   newly sampled top of `DrawPile`.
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
    let scope = ViewerScope::Seat(viewer);

    // 1. Apply sampled roles ONLY to seats whose role is hidden from `viewer`.
    for idx in 0..usize::from(SEAT_COUNT) {
        let target = Seat(idx as u8);
        if !visibility::can_see_role(state, scope, target) {
            out.players[idx].role = sampled_roles[idx];
        }
    }

    // 2. Atomically gather and redistribute all unknown cards through `CardZones`
    //    (preserving exact zone counts, arbitrary `SpecialPileKind`s, prompt-revealed top
    //    `DrawPile` cards visible to `viewer`, and 160-card conservation).
    let pinned_draw_pile = visibility::pinned_draw_pile_cards(state, scope);
    let hidden_hand_counts = out.zones.resample_hidden_zones(
        |seat| visibility::can_see_hand(state, scope, seat),
        |owner, kind| visibility::can_see_special_pile(state, scope, owner, kind),
        pinned_draw_pile.as_slice(),
        |pool, seat, rng| {
            let chosen_idx =
                sample_weighted_index(pool.as_slice(), &neg_weights.seats[seat.index()], rng);
            swap_remove_fixed(pool, chosen_idx)
        },
        sim_rng,
    );

    // 3. If an active ChooseZoneCard blind-pick targets a redistributed hand, refresh pending_blind_map.
    if out.pending.is_active()
        && let Some(Frame::ChooseZoneCard(f)) = out.stack.last().map(|e| e.frame)
        && f.allow_hand
        && hidden_hand_counts[f.target.index()] > 0
    {
        visibility::shuffle_blind_hand_slots(
            &out.zones,
            f.target,
            sim_rng,
            &mut out.pending_blind_map,
        );
    }

    // 4. Remap any hidden in-hand Pindian card choices whose owning hand was redistributed,
    //    and refresh hidden Guanxing pools when `viewer` cannot see the revealed top DrawPile cards,
    //    so rollouts neither leak true cards nor reference cards now in another zone.
    for entry in out.stack.iter_mut() {
        match &mut entry.frame {
            Frame::Pindian(pf) => {
                if let Some(orig_init) = pf.initiator_card
                    && state.zones.zone_of(orig_init) == Zone::Hand(pf.initiator)
                    && !visibility::can_see_hand(state, scope, pf.initiator)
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
                    && !visibility::can_see_hand(state, scope, pf.target)
                {
                    let hand = out.zones.hand(pf.target);
                    pf.target_card = if hand.is_empty() {
                        None
                    } else {
                        Some(hand[gen_range_u64(sim_rng, hand.len())])
                    };
                }
            }
            Frame::SkillAction(SkillActionFrame {
                state: SkillActionState::ShuStrategy(ShuStrategySkillState::Guanxing { pool }),
                ..
            }) if pinned_draw_pile.is_empty() => {
                let keep = pool.len().min(out.zones.draw_pile.len());
                pool.clear();
                for &c in &out.zones.draw_pile.as_slice()[..keep] {
                    let _ = pool.try_push(c);
                }
            }
            _ => {}
        }
    }

    // 5. Isolate embedded GameRng so simulated rollouts cannot peek at real future draws.
    out.rng.reseed_from_rng(sim_rng);
    if out.rng == state.rng {
        out.rng.reseed_from_rng(sim_rng);
    }

    out
}

/// Opaque, `Copy + Send + Sync` per-`Seat` determinizer handle constructed by trusted hosts
/// (`sgs-server`, `sgs-sim`) and passed into `sgs-ai` (ADR-0002, ADR-0006).
///
/// Preserves compile-time zero-cheating isolation: exposes ZERO read access to the underlying
/// truth `GameState` (including redacted `Debug`) — callers can only inspect the pinned viewer
/// `Seat` and sample determinized `GameState` worlds consistent with `viewer`'s `PlayerView`.
#[derive(Copy, Clone)]
pub struct SeatDeterminizer {
    state: GameState,
    viewer: Seat,
}

impl core::fmt::Debug for SeatDeterminizer {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SeatDeterminizer")
            .field("viewer", &self.viewer)
            .finish_non_exhaustive()
    }
}

impl SeatDeterminizer {
    /// Construct an opaque determinizer pinned to `viewer`'s information scope.
    pub const fn from_state(state: &GameState, viewer: Seat) -> Self {
        Self {
            state: *state,
            viewer,
        }
    }

    /// Return the `Seat` whose `PlayerView` is preserved across every sampled world.
    pub const fn viewer_seat(&self) -> Seat {
        self.viewer
    }

    /// Sample a self-consistent determinized `GameState` from `viewer`'s perspective.
    pub fn sample(
        &self,
        sampled_roles: [Role; SEAT_COUNT as usize],
        neg_evidence: &HandNegEvidence,
        rng: &mut GameRng,
    ) -> GameState {
        rng.with_rng(|sim_rng| {
            determinize(
                &self.state,
                self.viewer,
                sampled_roles,
                neg_evidence,
                sim_rng,
            )
        })
    }
}
