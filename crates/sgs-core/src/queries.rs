use crate::deck::card_def;
use crate::state::{DraftStage, Frame, GameState};
use crate::types::{
    CardColor, CardId, CardKind, CardPlay, EquipSlot, FixedVec, GeneralId, MatchStatus, MoveReason,
    Rank, SEAT_COUNT, Seat, Suit,
};

/// Read-only query for `DraftStage::OthersPick`: returns `(lord_general, [GeneralId; 3])`
/// for any non-Lord `Seat(1..=7)` while the match is in the non-Lord drafting stage.
///
/// Returns `None` outside `DraftStage::OthersPick`, for `Seat::LORD`, or for out-of-range seats.
/// Does not alter `GameState: Copy`, `Replay`, or sequential `Seat Order` execution.
pub fn draft_other_pool(state: &GameState, seat: Seat) -> Option<(GeneralId, [GeneralId; 3])> {
    if state.status != MatchStatus::Drafting || seat == Seat::LORD || seat.0 >= SEAT_COUNT {
        return None;
    }
    let frame = state.stack.iter().rev().find_map(|entry| {
        if entry.interrupted {
            return None;
        }
        match entry.frame {
            Frame::Draft(f) => Some(f),
            _ => None,
        }
    })?;
    match frame.stage {
        DraftStage::OthersPick { .. } => {
            let pool_idx = usize::from(seat.0 - 1);
            Some((frame.lord_general, frame.other_pools[pool_idx]))
        }
        DraftStage::LordPick => None,
    }
}

/// Ordered alive seats starting from `origin` (inclusive if alive) along `Seat Order`.
pub fn alive_seats_in_order(state: &GameState, origin: Seat) -> FixedVec<Seat, 8> {
    let mut out = FixedVec::new();
    for offset in 0..SEAT_COUNT {
        let seat = Seat((origin.0 + offset) % SEAT_COUNT);
        if state.players[seat.index()].alive {
            out.push(seat);
        }
    }
    out
}

/// Next alive seat strictly after `from` in `Seat Order` (wrapping around).
pub fn next_alive_seat(state: &GameState, from: Seat) -> Option<Seat> {
    for offset in 1..=SEAT_COUNT {
        let seat = Seat((from.0 + offset) % SEAT_COUNT);
        if state.players[seat.index()].alive {
            return Some(seat);
        }
    }
    None
}

/// Pure uncached distance from `from` to `to` (returns `None` if either seat is dead).
/// Takes into account alive seat circle, OffensiveHorse (-1), DefensiveHorse (+1),
/// clamped to minimum 1 for distinct seats.
pub fn distance(state: &GameState, from: Seat, to: Seat) -> Option<u8> {
    if !state.players[from.index()].alive || !state.players[to.index()].alive {
        return None;
    }
    if from == to {
        return Some(0);
    }

    let alive = alive_seats_in_order(state, Seat::LORD);
    let n = alive.len();
    let pos_from = alive.iter().position(|&s| s == from)?;
    let pos_to = alive.iter().position(|&s| s == to)?;

    let forward = (pos_to + n - pos_from) % n;
    let backward = (pos_from + n - pos_to) % n;
    let base = forward.min(backward) as i16;

    let mut delta: i16 = 0;
    if state.zones.equip(from, EquipSlot::OffensiveHorse).is_some() {
        delta -= 1;
    }
    if state.zones.equip(to, EquipSlot::DefensiveHorse).is_some() {
        delta += 1;
    }
    delta += crate::engine::skills::distance_modifier(state, from, to);

    Some((base + delta).max(1) as u8)
}

/// Pure uncached attack range of `seat` (weapon range if equipped, else 1).
pub fn attack_range(state: &GameState, seat: Seat) -> u8 {
    if let Some(weapon_id) = state.zones.equip(seat, EquipSlot::Weapon) {
        card_def(weapon_id).kind.weapon_range().unwrap_or(1)
    } else {
        1
    }
}

/// Pure uncached check whether `to` is within `from`'s attack range (`from != to`, both alive).
pub fn in_attack_range(state: &GameState, from: Seat, to: Seat) -> bool {
    if from == to {
        return false;
    }
    match distance(state, from, to) {
        Some(dist) => dist <= attack_range(state, from),
        None => false,
    }
}

/// Pure uncached hand limit for `seat` at discard phase.
pub fn max_hand_size(state: &GameState, seat: Seat) -> usize {
    let p = &state.players[seat.index()];
    let base =
        crate::engine::skills::hand_limit_base_override(state, seat).unwrap_or(i16::from(p.hp));
    let bonus = crate::engine::skills::hand_limit_bonus(state, seat);
    let raw = base + bonus + i16::from(p.hand_limit_turn_delta);
    raw.max(0) as usize
}

/// Number of cards in `seat`'s `Hand` that count toward the discard-phase hand limit
/// (excluding turn-scoped exempt cards such as Jie Zhenji's Luoshen cards).
pub fn countable_hand_size(state: &GameState, seat: Seat) -> usize {
    let exempt = state.players[seat.index()].exempt_from_hand_limit;
    state
        .zones
        .hand(seat)
        .iter()
        .filter(|&&c| !exempt.contains(c))
        .count()
}

/// Pure uncached Play-phase Slash limit (`None` = unlimited, e.g. ZhugeCrossbow / Paoxiao).
pub fn slash_limit(state: &GameState, seat: Seat) -> Option<u8> {
    match crate::engine::skills::slash_limit_modifier(state, seat) {
        crate::engine::skills::SlashLimitMod::Banned => Some(0),
        crate::engine::skills::SlashLimitMod::Unlimited => None,
        crate::engine::skills::SlashLimitMod::Normal(bonus) => {
            if let Some(weapon_id) = state.zones.equip(seat, EquipSlot::Weapon)
                && card_def(weapon_id).kind == CardKind::ZhugeCrossbow
            {
                return None;
            }
            Some(1u8.saturating_add(bonus))
        }
    }
}

/// Pure uncached check whether `seat` has remaining Play-phase Slash quota.
pub fn can_use_slash_in_play_phase(state: &GameState, seat: Seat) -> bool {
    match slash_limit(state, seat) {
        None => true,
        Some(limit) => state.players[seat.index()].slash_used_in_play < limit,
    }
}

/// Pure uncached target legality check for using `card_play` from `user` onto `target`.
pub fn is_valid_card_target(
    state: &GameState,
    user: Seat,
    card_play: &CardPlay,
    target: Seat,
) -> bool {
    if user.0 >= SEAT_COUNT
        || target.0 >= SEAT_COUNT
        || !state.players[user.index()].alive
        || !state.players[target.index()].alive
    {
        return false;
    }
    if crate::engine::skills::is_card_target_immune(state, user, card_play, target) {
        return false;
    }
    match card_play.kind {
        CardKind::Slash | CardKind::FireSlash | CardKind::ThunderSlash => {
            user != target
                && (crate::engine::skills::slash_ignores_distance(state, user, card_play)
                    || in_attack_range(state, user, target))
        }
        CardKind::Peach => {
            user == target && state.players[user.index()].hp < state.players[user.index()].max_hp
        }
        CardKind::Alcohol => user == target,
        CardKind::Snatch => {
            user != target
                && (crate::engine::skills::trick_ignores_distance(state, user)
                    || distance(state, user, target).is_some_and(|d| d <= 1))
                && seat_has_pickable_card(
                    state,
                    user,
                    target,
                    ZoneFilter::ALL_AREAS,
                    MoveReason::Obtain,
                )
        }
        CardKind::Dismantlement => {
            user != target
                && seat_has_pickable_card(
                    state,
                    user,
                    target,
                    ZoneFilter::ALL_AREAS,
                    MoveReason::Discard,
                )
        }
        CardKind::Duel => user != target,
        CardKind::Collateral => {
            user != target && state.zones.equip(target, EquipSlot::Weapon).is_some()
        }
        CardKind::FireAttack => !state.zones.hand(target).is_empty(),
        CardKind::IronChain => true,
        CardKind::ExNihilo | CardKind::Lightning => {
            user == target && !has_delayed_trick(state, target, card_play.kind)
        }
        CardKind::Indulgence => {
            user != target && !has_delayed_trick(state, target, CardKind::Indulgence)
        }
        CardKind::SupplyShortage => {
            user != target
                && (crate::engine::skills::trick_ignores_distance(state, user)
                    || distance(state, user, target).is_some_and(|d| d <= 1))
                && !has_delayed_trick(state, target, CardKind::SupplyShortage)
        }
        CardKind::SavageAssault | CardKind::ArcheryAttack => user != target,
        CardKind::PeachGarden | CardKind::AmazingGrace => true,
        CardKind::Nullification => false,
        other if other.equip_slot().is_some() => user == target,
        _ => false,
    }
}

/// Parameterized zone filter for `seat_has_pickable_card`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct ZoneFilter {
    pub allow_hand: bool,
    pub allow_equip: bool,
    pub allow_judge: bool,
    pub equip_slot_mask: crate::types::EquipSlotMask,
}

impl ZoneFilter {
    pub(crate) const ALL_AREAS: Self = Self {
        allow_hand: true,
        allow_equip: true,
        allow_judge: true,
        equip_slot_mask: crate::types::EquipSlotMask::ALL,
    };

    pub(crate) const HAND_AND_EQUIP: Self = Self {
        allow_hand: true,
        allow_equip: true,
        allow_judge: false,
        equip_slot_mask: crate::types::EquipSlotMask::ALL,
    };

    pub(crate) const HORSES: Self = Self {
        allow_hand: false,
        allow_equip: true,
        allow_judge: false,
        equip_slot_mask: crate::types::EquipSlotMask::HORSES,
    };
}

/// Compute the effective `Equipment Zone` slot mask for `chooser` picking from `target` under
/// `move_reason`, masking out slots protected from other-seat discard (e.g., `Qicai`).
#[inline]
pub(crate) fn effective_pickable_equip_mask(
    state: &GameState,
    chooser: Seat,
    target: Seat,
    equip_slot_mask: crate::types::EquipSlotMask,
    move_reason: MoveReason,
) -> crate::types::EquipSlotMask {
    let mut mask = equip_slot_mask;
    if move_reason == MoveReason::Discard && chooser != target {
        for slot in EquipSlot::ALL {
            if crate::engine::skills::equip_protected_from_other_discard(
                state, chooser, target, slot,
            ) {
                mask.remove(slot);
            }
        }
    }
    mask
}

/// Pure uncached check whether `chooser` can pick at least one card from `target` matching
/// `zone_filter` for `move_reason` (honors `Qicai` armor/horse protection on other-seat discards).
pub(crate) fn seat_has_pickable_card(
    state: &GameState,
    chooser: Seat,
    target: Seat,
    zone_filter: ZoneFilter,
    move_reason: MoveReason,
) -> bool {
    if zone_filter.allow_hand && !state.zones.hand(target).is_empty() {
        return true;
    }
    if zone_filter.allow_judge && !state.zones.judge_zone(target).is_empty() {
        return true;
    }
    if zone_filter.allow_equip {
        let mask = effective_pickable_equip_mask(
            state,
            chooser,
            target,
            zone_filter.equip_slot_mask,
            move_reason,
        );
        if !mask.is_empty()
            && EquipSlot::ALL
                .iter()
                .any(|&slot| mask.contains(slot) && state.zones.equip(target, slot).is_some())
        {
            return true;
        }
    }
    false
}

pub fn has_delayed_trick(state: &GameState, seat: Seat, kind: CardKind) -> bool {
    state
        .zones
        .judge_zone(seat)
        .iter()
        .any(|jc| jc.virtual_as == kind)
}

/// Pure uncached computation of a `Virtual Card`'s color from its backing physical cards:
/// - 0 cards -> `Colorless`
/// - all Red -> `Red`
/// - all Black -> `Black`
/// - mixed Red + Black (e.g. Spear 1 red + 1 black) -> `Colorless`
pub fn virtual_card_color(cards: &[CardId]) -> CardColor {
    if cards.is_empty() {
        return CardColor::Colorless;
    }
    let mut has_red = false;
    let mut has_black = false;
    for &id in cards {
        match card_def(id).suit.color() {
            CardColor::Red => has_red = true,
            CardColor::Black => has_black = true,
            CardColor::Colorless => {}
        }
    }
    match (has_red, has_black) {
        (true, false) => CardColor::Red,
        (false, true) => CardColor::Black,
        _ => CardColor::Colorless,
    }
}

/// Pure uncached computation of a `Virtual Card`'s suit (only defined for a single physical card).
pub fn virtual_card_suit(cards: &[CardId]) -> Option<Suit> {
    if cards.len() == 1 {
        Some(card_def(cards[0]).suit)
    } else {
        None
    }
}

/// Pure uncached computation of a `Virtual Card`'s rank (only defined for a single physical card).
pub fn virtual_card_rank(cards: &[CardId]) -> Option<Rank> {
    if cards.len() == 1 {
        Some(card_def(cards[0]).rank)
    } else {
        None
    }
}
