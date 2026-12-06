//! Single source of truth for per-seat visibility and information-isolation policy (ADR-0002, ADR-0005).
//!
//! Shared by `view::project_view`, `view::verify_zero_leakage`, and `determinize::determinize`
//! so online UI views and ISMCTS determinization can never diverge.

use rand_core::RngCore;

use crate::protocol::ViewerScope;
use crate::rng::shuffle_slice;
use crate::state::{
    CardZones, Frame, GameState, ShuStrategySkillState, SkillActionFrame, SkillActionState,
};
use crate::types::{CARD_COUNT, CardId, FixedVec, MatchStatus, Seat, SpecialPileKind, Zone};

#[inline]
pub(crate) fn viewer_seat(viewer: ViewerScope) -> Option<Seat> {
    match viewer {
        ViewerScope::Seat(s) => Some(s),
        ViewerScope::PublicObserver => None,
    }
}

/// Whether `viewer` is permitted to see `target`'s `Role`.
#[inline]
pub(crate) fn can_see_role(state: &GameState, viewer: ViewerScope, target: Seat) -> bool {
    let p = &state.players[target.index()];
    state.status == MatchStatus::Finished
        || p.role_revealed
        || target == Seat::LORD
        || !p.alive
        || viewer == ViewerScope::Seat(target)
}

/// Whether `viewer` is permitted to see `target`'s `General` (plus kingdom, gender, hp, max_hp).
#[inline]
pub(crate) fn can_see_general(state: &GameState, viewer: ViewerScope, target: Seat) -> bool {
    let p = &state.players[target.index()];
    state.status == MatchStatus::Finished
        || p.general_revealed
        || (viewer == ViewerScope::Seat(target) && p.general_picked)
}

/// Whether `viewer` is permitted to see the cards in `target`'s `Hand`.
#[inline]
pub(crate) fn can_see_hand(state: &GameState, viewer: ViewerScope, target: Seat) -> bool {
    viewer == ViewerScope::Seat(target) && state.players[target.index()].alive
}

/// Whether `viewer` is permitted to see private (face-down) `Special Pile`s owned by `owner`.
#[inline]
pub(crate) fn can_see_private_piles(state: &GameState, viewer: ViewerScope, owner: Seat) -> bool {
    state.status == MatchStatus::Finished
        || (viewer == ViewerScope::Seat(owner) && state.players[owner.index()].alive)
}

/// Whether `viewer` is permitted to see cards in `Zone::SpecialPile(owner, kind)`.
#[inline]
pub(crate) fn can_see_special_pile(
    state: &GameState,
    viewer: ViewerScope,
    owner: Seat,
    kind: SpecialPileKind,
) -> bool {
    kind.is_public() || can_see_private_piles(state, viewer, owner)
}

/// Whether `viewer` is permitted to observe card identities entering or leaving `zone`
/// in event streams (`CardsMoved` / `CardMoveSkipped`).
///
/// Public zones (`DiscardPile`, `ProcessingZone`, `EquipmentZone`, `JudgeZone`) are always
/// visible; `DrawPile` is never public; `Hand` and `SpecialPile` defer to the single-source
/// helpers above (including dead-viewer suppression before `MatchStatus::Finished`).
#[inline]
pub(crate) fn can_see_zone(state: &GameState, viewer: ViewerScope, zone: Zone) -> bool {
    match zone {
        Zone::DiscardPile
        | Zone::ProcessingZone
        | Zone::EquipmentZone(_, _)
        | Zone::JudgeZone(_) => true,
        Zone::DrawPile => false,
        Zone::Hand(owner) => can_see_hand(state, viewer, owner),
        Zone::SpecialPile(owner, kind) => can_see_special_pile(state, viewer, owner, kind),
    }
}

/// Top-of-`DrawPile` cards currently revealed to `viewer` by an active `Guanxing` continuation.
///
/// Non-empty only for the active `Guanxing` owner's alive `Seat` (or once the match is `Finished`);
/// empty for other `Seat`s and `ViewerScope::PublicObserver`.
pub(crate) fn pinned_draw_pile_cards(
    state: &GameState,
    viewer: ViewerScope,
) -> FixedVec<CardId, 8> {
    let mut out = FixedVec::new();
    let Some((owner, pool)) = state.stack.iter().rev().find_map(|entry| {
        if entry.interrupted {
            return None;
        }
        match entry.frame {
            Frame::SkillAction(SkillActionFrame {
                owner,
                state: SkillActionState::ShuStrategy(ShuStrategySkillState::Guanxing { pool }),
            }) => Some((owner, pool)),
            _ => None,
        }
    }) else {
        return out;
    };
    if !can_see_private_piles(state, viewer, owner) {
        return out;
    }
    let top_len = pool.len().min(state.zones.draw_pile.len());
    let draw_top = &state.zones.draw_pile.as_slice()[..top_len];
    for &c in pool.iter() {
        if draw_top.contains(&c) {
            let _ = out.try_push(c);
        }
    }
    out
}

/// Whether `viewer` is permitted to know the identity (`CardId`) of a card in its current `Zone`.
/// Note: `DrawPile` cards are only visible when revealed by an active `Guanxing` continuation.
#[inline]
pub(crate) fn can_see_card(state: &GameState, viewer: ViewerScope, card_id: CardId) -> bool {
    match state.zones.zone_of(card_id) {
        Zone::DiscardPile
        | Zone::ProcessingZone
        | Zone::EquipmentZone(_, _)
        | Zone::JudgeZone(_) => true,
        Zone::DrawPile => pinned_draw_pile_cards(state, viewer).contains(&card_id),
        Zone::Hand(owner) => can_see_hand(state, viewer, owner),
        Zone::SpecialPile(owner, kind) => can_see_special_pile(state, viewer, owner, kind),
    }
}

/// Deterministically shuffle `target`'s hand into `out_map` using `rng` without heap allocation,
/// returning the number of opaque blind-pick slots written (`0..len`).
pub(crate) fn shuffle_blind_hand_slots<R: RngCore>(
    zones: &CardZones,
    target: Seat,
    rng: &mut R,
    out_map: &mut FixedVec<CardId, CARD_COUNT>,
) -> usize {
    out_map.clear();
    let hand = zones.hand(target);
    let len = hand.len();
    let mut shuffled = [CardId(0); CARD_COUNT];
    shuffled[..len].copy_from_slice(hand);
    shuffle_slice(&mut shuffled[..len], rng);
    for &card_id in &shuffled[..len] {
        out_map.push(card_id);
    }
    len
}
