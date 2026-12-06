//! Consolidated passive `General` rule queries and turn-scoped combat modifiers.
//!
//! All passive queries compute directly from `GameState` without caching (ADR-0004).

use crate::engine::skills::seat_has_active_skill;
use crate::skills::SkillId;
use crate::state::{GameState, TianyiState};
use crate::types::{
    CardCategory, CardColor, CardKind, CardPlay, EquipSlot, Kingdom, SEAT_COUNT, Seat, Suit,
};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum SlashLimitMod {
    Normal(u8),
    Unlimited,
    Banned,
}

/// 【马术】(`Mashu`): `-1` distance when calculating distance from `from` to any other seat.
pub(crate) fn distance_modifier(state: &GameState, from: Seat, to: Seat) -> i16 {
    if from != to && seat_has_active_skill(state, from, SkillId::Mashu) {
        -1
    } else {
        0
    }
}

/// 【英姿】(`Yingzi`): base hand limit becomes `max_hp` instead of current `hp`.
pub(crate) fn hand_limit_base_override(state: &GameState, seat: Seat) -> Option<i16> {
    seat_has_active_skill(state, seat, SkillId::Yingzi)
        .then(|| i16::from(state.players[seat.index()].max_hp))
}

/// 【血裔】(`Xueyi`): `+2` hand limit per other alive `Kingdom::Qun` seat.
pub(crate) fn hand_limit_bonus(state: &GameState, seat: Seat) -> i16 {
    if !seat_has_active_skill(state, seat, SkillId::Xueyi) {
        return 0;
    }
    let other_alive_qun = (0..SEAT_COUNT)
        .filter(|&s| {
            let other = Seat(s);
            other != seat
                && state.players[other.index()].alive
                && state.players[other.index()].kingdom == Kingdom::Qun
        })
        .count();
    (other_alive_qun as i16) * 2
}

/// 【天义】(`Tianyi`), 【咆哮】(`Paoxiao`), and 【诈降】(`Zhaxiang`) `Slash` quota modifiers.
pub(crate) fn slash_limit_modifier(state: &GameState, seat: Seat) -> SlashLimitMod {
    let p = &state.players[seat.index()];
    if p.tianyi_state == TianyiState::Lost {
        return SlashLimitMod::Banned;
    }
    if seat_has_active_skill(state, seat, SkillId::Paoxiao) {
        return SlashLimitMod::Unlimited;
    }
    let bonus = p
        .zhaxiang_slash_bonus
        .saturating_add(u8::from(p.tianyi_state == TianyiState::Won));
    SlashLimitMod::Normal(bonus)
}

/// 【武圣】(`Wusheng` Diamond `Slash`), 【诈降】(`Zhaxiang` Red `Slash`), 【天义】(`Tianyi` Won).
pub(crate) fn slash_ignores_distance(state: &GameState, user: Seat, play: &CardPlay) -> bool {
    let p = &state.players[user.index()];
    (seat_has_active_skill(state, user, SkillId::Wusheng)
        && play.kind.is_slash()
        && play.suit == Some(Suit::Diamond))
        || (p.zhaxiang_slash_bonus > 0 && play.kind.is_slash() && play.color == CardColor::Red)
        || p.tianyi_state == TianyiState::Won
}

/// 【天义】(`Tianyi` Won): `+1` extra target on `Slash`.
pub(crate) fn slash_extra_targets(state: &GameState, user: Seat, _play: &CardPlay) -> u8 {
    u8::from(state.players[user.index()].tianyi_state == TianyiState::Won)
}

/// 【奇才】(`Qicai`): tricks ignore distance restrictions.
pub(crate) fn trick_ignores_distance(state: &GameState, user: Seat) -> bool {
    seat_has_active_skill(state, user, SkillId::Qicai)
}

/// 【空城】(`Kongcheng`) and 【帷幕】(`Weimu`) target immunity checks.
pub(crate) fn is_card_target_immune(
    state: &GameState,
    _user: Seat,
    play: &CardPlay,
    target: Seat,
) -> bool {
    let kongcheng = (play.kind.is_slash() || play.kind == CardKind::Duel)
        && state.zones.hand(target).is_empty()
        && seat_has_active_skill(state, target, SkillId::Kongcheng);
    let weimu = seat_has_active_skill(state, target, SkillId::Weimu)
        && play.color == CardColor::Black
        && matches!(
            play.kind.category(),
            CardCategory::Trick | CardCategory::DelayedTrick
        );
    kongcheng || weimu
}

/// 【奇才】(`Qicai`): Armor and Horse cards in `target`'s `EquipmentZone` cannot be discarded by others.
pub(crate) fn equip_protected_from_other_discard(
    state: &GameState,
    chooser: Seat,
    target: Seat,
    slot: EquipSlot,
) -> bool {
    chooser != target
        && matches!(
            slot,
            EquipSlot::Armor | EquipSlot::OffensiveHorse | EquipSlot::DefensiveHorse
        )
        && seat_has_active_skill(state, target, SkillId::Qicai)
}

/// 【八阵】(`Bazhen`): virtual `EightDiagram` when unarmored and armor is not ignored.
pub(crate) fn virtual_armor(state: &GameState, seat: Seat, ignore_armor: bool) -> Option<CardKind> {
    if !ignore_armor
        && state.zones.equip(seat, EquipSlot::Armor).is_none()
        && seat_has_active_skill(state, seat, SkillId::Bazhen)
    {
        Some(CardKind::EightDiagram)
    } else {
        None
    }
}

/// 【完杀】(`Wansha`): during active seat's `Turn`, only the active seat and the `Dying` seat may use `Peach`.
pub(crate) fn can_use_peach_in_dying(state: &GameState, actor: Seat, dying_seat: Seat) -> bool {
    let turn_seat = state.active_turn_seat;
    if seat_has_active_skill(state, turn_seat, SkillId::Wansha) {
        actor == turn_seat || actor == dying_seat
    } else {
        true
    }
}

/// 【救援】(`Jiuyuan`): `+1` recovery when another alive Wu seat uses `Peach` on a Wu Lord.
pub(crate) fn peach_heal_bonus(state: &GameState, actor: Seat, target: Seat) -> u8 {
    if actor != target
        && state.players[actor.index()].alive
        && state.players[actor.index()].kingdom == Kingdom::Wu
        && seat_has_active_skill(state, target, SkillId::Jiuyuan)
    {
        1
    } else {
        0
    }
}

/// 【诈降】(`Zhaxiang`): Red `Slash` cannot be dodged by `Jink` while `zhaxiang_slash_bonus > 0`.
pub(crate) fn is_slash_undodgeable(
    state: &GameState,
    user: Seat,
    _target: Seat,
    play: &CardPlay,
) -> bool {
    state.players[user.index()].zhaxiang_slash_bonus > 0
        && play.kind.is_slash()
        && play.color == CardColor::Red
}

/// 【无双】(`Wushuang`): `Slash` requires `2` `Jink`s to dodge.
pub(crate) fn slash_jink_required(state: &GameState, user: Seat) -> u8 {
    if seat_has_active_skill(state, user, SkillId::Wushuang) {
        2
    } else {
        1
    }
}

/// 【无双】(`Wushuang`): `Duel` requires `2` `Slash`es per response against a `Wushuang` opponent.
pub(crate) fn duel_slashes_required(state: &GameState, opponent: Seat) -> u8 {
    if seat_has_active_skill(state, opponent, SkillId::Wushuang) {
        2
    } else {
        1
    }
}

/// 【咆哮】(`Paoxiao`): dodging a `Slash` banks `+1` damage for the next `Slash` this turn.
pub(crate) fn on_slash_dodged(state: &mut GameState, user: Seat) {
    if seat_has_active_skill(state, user, SkillId::Paoxiao) {
        state.players[user.index()].paoxiao_pending_bonus = state.players[user.index()]
            .paoxiao_pending_bonus
            .saturating_add(1);
    }
}

/// 【义绝】(`Yijue`): Heart `Slash` deals `+1` damage to a target whose `Yijue` mark is active.
pub(crate) fn slash_damage_bonus(
    state: &GameState,
    user: Seat,
    target: Seat,
    play: &CardPlay,
) -> u8 {
    if play.kind.is_slash()
        && play.suit == Some(Suit::Heart)
        && (state.players[target.index()].yijue_heart_slash_from_mask & (1u8 << user.0)) != 0
    {
        1
    } else {
        0
    }
}

/// 【咆哮】(`Paoxiao`): consume banked bonus damage when the next `Slash` deals damage.
pub(crate) fn consume_paoxiao_damage_bonus(state: &mut GameState, source: Seat) -> u8 {
    if seat_has_active_skill(state, source, SkillId::Paoxiao) {
        let pending = state.players[source.index()].paoxiao_pending_bonus;
        state.players[source.index()].paoxiao_pending_bonus = 0;
        pending
    } else {
        0
    }
}
