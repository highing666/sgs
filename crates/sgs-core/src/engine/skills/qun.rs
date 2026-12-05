//! M2-7 Qun 6 generals: 标华佗 (Jijiu, Qingnang), 界吕布 (Wushuang, Liyu),
//! 界貂蝉 (Lijian, Biyue), 袁绍 (Luanji, Xueyi), 张角 (Leiji, Guidao, Huangtian),
//! 贾诩 (Wansha, Luanwu, Weimu).

use crate::deck::card_def;
use crate::engine::combat::{push_damage, push_lose_hp, push_slash};
use crate::engine::judge::{
    can_seat_retrial, has_eligible_retrial_card, push_judge, push_retrial_select,
};
use crate::engine::movement::{push_draw_cards, push_move_cards};
use crate::engine::request_card::{CardRequest, push_request_card};
use crate::engine::skills::{
    SlashLimitMod, find_lord_with_skill, is_phase_once_used, mark_limited_skill_used,
    mark_phase_once_used, push_skill_action, seat_has_active_skill, slash_limit_modifier,
};
use crate::engine::tricks_multi;
use crate::engine::{ChooseZoneRequest, FrameReturn, push_choose_zone_card};
use crate::events::{EventSink, GameEvent};
use crate::protocol::{
    Action, ActionError, ChooseZoneReason, PromptKind, RespondKind, SelectTargetsReason,
    SkillSource, UsableSkillHint,
};
use crate::queries::{
    alive_seats_in_order, distance, is_valid_card_target, seat_has_any_area_card,
};
use crate::skills::{SkillId, Timing};
use crate::state::{
    BasicEffectFrame, BasicEffectKind, DamageFrame, Frame, GameState, JudgeFrame, PhaseFrame,
    RequestCardKind, RetrialMode, SingleTrickFrame, SingleTrickStage, SkillActionFrame, StackEntry,
};
use crate::types::{
    CardCategory, CardColor, CardId, CardKind, CardPlay, DamageElement, EquipSlot, FixedVec,
    Gender, Kingdom, MoveReason, Phase, SEAT_COUNT, Seat, Suit, Zone,
};

const LIYU_STAGE_PICK_CARD: u8 = 0;
const LIYU_STAGE_AFTER_PICK: u8 = 1;
const LIYU_STAGE_SELECT_DUEL_TARGET: u8 = 2;

const LIJIAN_STAGE_START_DUEL: u8 = 0;

const LEIJI_STAGE_SELECT_TARGET: u8 = 0;
const LEIJI_STAGE_AFTER_JUDGE: u8 = 1;

const LUANWU_STAGE_NEXT_SEAT: u8 = 0;
const LUANWU_STAGE_SELECT_TARGET: u8 = 1;

#[inline]
fn subject_damage_frame(state: &GameState, subject_frame_idx: Option<u8>) -> Option<&DamageFrame> {
    let idx = usize::from(subject_frame_idx?);
    let entry = state.stack.get(idx)?;
    if entry.interrupted {
        return None;
    }
    match &entry.frame {
        Frame::Damage(f) => Some(f),
        _ => None,
    }
}

#[inline]
fn subject_phase_frame(state: &GameState, subject_frame_idx: Option<u8>) -> Option<&PhaseFrame> {
    let idx = usize::from(subject_frame_idx?);
    let entry = state.stack.get(idx)?;
    if entry.interrupted {
        return None;
    }
    match &entry.frame {
        Frame::Phase(f) => Some(f),
        _ => None,
    }
}

#[inline]
fn subject_basic_effect_frame(
    state: &GameState,
    subject_frame_idx: Option<u8>,
) -> Option<&BasicEffectFrame> {
    let idx = usize::from(subject_frame_idx?);
    let entry = state.stack.get(idx)?;
    if entry.interrupted {
        return None;
    }
    match &entry.frame {
        Frame::BasicEffect(f) => Some(f),
        _ => None,
    }
}

#[inline]
fn subject_judge_frame(state: &GameState, subject_frame_idx: Option<u8>) -> Option<&JudgeFrame> {
    let idx = usize::from(subject_frame_idx?);
    let entry = state.stack.get(idx)?;
    if entry.interrupted {
        return None;
    }
    match &entry.frame {
        Frame::Judge(f) => Some(f),
        _ => None,
    }
}

fn push_virtual_duel<S: EventSink>(
    state: &mut GameState,
    user: Seat,
    target: Seat,
    skill_id: SkillId,
    skip_nullify: bool,
    sink: &mut S,
) {
    let card_play = CardPlay::from_virtual(CardKind::Duel, &[], Some(skill_id));
    sink.emit_with(|| GameEvent::CardUsed {
        seat: user,
        kind: CardKind::Duel,
        cards: Vec::new(),
        targets: vec![target],
    });
    let duel_req_target = crate::engine::skills::duel_slashes_required(state, user);
    let duel_req_user = crate::engine::skills::duel_slashes_required(state, target);
    state
        .stack
        .push(StackEntry::new(Frame::SingleTrick(SingleTrickFrame {
            user,
            target,
            secondary_target: None,
            card_play,
            stage: SingleTrickStage::CardUsing,
            nullified: false,
            skip_nullify,
            before_effect_checked: false,
            duel_slashes_required_by_target: duel_req_target,
            duel_slashes_required_by_user: duel_req_user,
        })));
}

fn liyu_duel_eligible_targets(state: &GameState, owner: Seat, injured: Seat) -> FixedVec<Seat, 8> {
    let mut out = FixedVec::new();
    let virtual_duel = CardPlay::from_virtual(CardKind::Duel, &[], Some(SkillId::Liyu));
    for &s in alive_seats_in_order(state, injured.next()).iter() {
        if s != owner && s != injured && is_valid_card_target(state, owner, &virtual_duel, s) {
            out.push(s);
        }
    }
    out
}

// =============================================================================
// 1. 标华佗: 【急救】(Jijiu) & 【青囊】(Qingnang)
// =============================================================================

#[inline]
fn is_jijiu_card_eligible(state: &GameState, seat: Seat, card_id: CardId) -> bool {
    let zone_ok = match state.zones.zone_of(card_id) {
        Zone::Hand(s) => s == seat && !state.players[seat.index()].hand_cards_banned_until_turn_end,
        Zone::EquipmentZone(s, _) => s == seat,
        _ => false,
    };
    zone_ok && card_def(card_id).suit.color() == CardColor::Red
}

fn can_use_jijiu_now(
    state: &GameState,
    seat: Seat,
    respond_kind: RespondKind,
    required_cards: &[CardKind],
) -> bool {
    respond_kind == RespondKind::Use
        && required_cards.contains(&CardKind::Peach)
        && state.active_turn_seat != seat
        && seat_has_active_skill(state, seat, SkillId::Jijiu)
}

fn can_use_qingnang(state: &GameState, seat: Seat) -> bool {
    seat_has_active_skill(state, seat, SkillId::Qingnang)
        && !is_phase_once_used(state, seat, SkillId::Qingnang)
        && !state.zones.hand(seat).is_empty()
        && alive_seats_in_order(state, seat).iter().any(|&t| {
            let p = &state.players[t.index()];
            p.hp < p.max_hp
        })
}

fn is_lijian_target_pair_valid(state: &GameState, actor: Seat, t1: Seat, t2: Seat) -> bool {
    if t1 == actor || t2 == actor || t1 == t2 {
        return false;
    }
    let p1 = &state.players[t1.index()];
    let p2 = &state.players[t2.index()];
    if !p1.alive || !p2.alive || p1.gender != Gender::Male || p2.gender != Gender::Male {
        return false;
    }
    let virtual_duel = CardPlay::from_virtual(CardKind::Duel, &[], Some(SkillId::Lijian));
    is_valid_card_target(state, t2, &virtual_duel, t1)
}

fn seat_has_hand_or_equip(state: &GameState, seat: Seat) -> bool {
    !state.zones.hand(seat).is_empty()
        || EquipSlot::ALL
            .iter()
            .any(|&slot| state.zones.equip(seat, slot).is_some())
}

fn can_use_lijian(state: &GameState, seat: Seat) -> bool {
    if !seat_has_active_skill(state, seat, SkillId::Lijian)
        || is_phase_once_used(state, seat, SkillId::Lijian)
        || !seat_has_hand_or_equip(state, seat)
    {
        return false;
    }
    let alive = alive_seats_in_order(state, seat.next());
    for &t1 in alive.iter() {
        for &t2 in alive.iter() {
            if is_lijian_target_pair_valid(state, seat, t1, t2) {
                return true;
            }
        }
    }
    false
}

fn huangtian_lord_target(state: &GameState, actor: Seat) -> Option<Seat> {
    let p = &state.players[actor.index()];
    if !p.alive || p.kingdom != Kingdom::Qun || is_phase_once_used(state, actor, SkillId::Huangtian)
    {
        return None;
    }
    find_lord_with_skill(state, SkillId::Huangtian).filter(|&lord| lord != actor)
}

#[inline]
fn is_huangtian_card_eligible(state: &GameState, actor: Seat, card_id: CardId) -> bool {
    state.zones.zone_of(card_id) == Zone::Hand(actor)
        && matches!(card_def(card_id).kind, CardKind::Jink | CardKind::Lightning)
}

fn can_use_huangtian(state: &GameState, seat: Seat) -> bool {
    huangtian_lord_target(state, seat).is_some()
        && state
            .zones
            .hand(seat)
            .iter()
            .any(|&c| is_huangtian_card_eligible(state, seat, c))
}

fn can_use_luanwu(state: &GameState, seat: Seat) -> bool {
    seat_has_active_skill(state, seat, SkillId::Luanwu)
        && (0..SEAT_COUNT).any(|s| Seat(s) != seat && state.players[usize::from(s)].alive)
}

/// Nearest legal Slash targets for `responder` during `Luanwu`:
/// 1. Compute `min_dist` over ALL other alive seats (ignoring weapon attack range).
/// 2. Keep seats at `distance == Some(min_dist)` that are NOT immune to Slash (e.g. Kongcheng).
///    If the sole nearest seat(s) are immune, returns empty (responder must `LoseHp` 1).
fn luanwu_nearest_legal_targets(state: &GameState, responder: Seat) -> FixedVec<Seat, 8> {
    let mut out = FixedVec::new();
    if !state.players[responder.index()].alive
        || slash_limit_modifier(state, responder) == SlashLimitMod::Banned
    {
        return out;
    }
    let mut min_dist: Option<u8> = None;
    for s in 0..SEAT_COUNT {
        let other = Seat(s);
        if other == responder || !state.players[other.index()].alive {
            continue;
        }
        if let Some(d) = distance(state, responder, other) {
            min_dist = Some(match min_dist {
                Some(cur) => cur.min(d),
                None => d,
            });
        }
    }
    let Some(min_d) = min_dist else {
        return out;
    };
    let dummy_slash = CardPlay::from_virtual(CardKind::Slash, &[], None);
    for &other in alive_seats_in_order(state, responder.next()).iter() {
        if other != responder
            && distance(state, responder, other) == Some(min_d)
            && !crate::engine::skills::is_card_target_immune(state, responder, &dummy_slash, other)
        {
            out.push(other);
        }
    }
    out
}

// =============================================================================
// Dispatch Entry Points
// =============================================================================

pub(crate) fn trigger_condition_met(
    state: &GameState,
    seat: Seat,
    skill_id: SkillId,
    timing: Timing,
    _move_batch_idx: Option<u8>,
    subject_frame_idx: Option<u8>,
) -> bool {
    match (skill_id, timing) {
        (SkillId::Liyu, Timing::DamageDealt) => subject_damage_frame(state, subject_frame_idx)
            .is_some_and(|dmg| {
                !dmg.prevented
                    && dmg.amount > 0
                    && dmg.source == Some(seat)
                    && !dmg.is_chained_propagation
                    && dmg.from_card.is_some_and(|cp| cp.kind.is_slash())
                    && dmg.target != seat
                    && state.players[dmg.target.index()].alive
                    && seat_has_any_area_card(state, dmg.target)
            }),
        (SkillId::Biyue, Timing::PhaseEndStart) => subject_phase_frame(state, subject_frame_idx)
            .is_some_and(|pf| pf.seat == seat && pf.phase == Phase::End),
        (SkillId::Leiji, Timing::CardUsing | Timing::CardResponded) => {
            subject_basic_effect_frame(state, subject_frame_idx)
                .is_some_and(|bef| bef.actor == seat && bef.card_play.kind == CardKind::Jink)
        }
        (SkillId::Guidao, Timing::JudgeRetrial) => {
            subject_judge_frame(state, subject_frame_idx).is_some()
                && can_seat_retrial(state, seat)
                && has_eligible_retrial_card(state, seat, true, true)
        }
        _ => false,
    }
}

pub(crate) fn trigger_max_repeats(
    _state: &GameState,
    _seat: Seat,
    _skill_id: SkillId,
    _timing: Timing,
    _move_batch_idx: Option<u8>,
    _subject_frame_idx: Option<u8>,
) -> u8 {
    1
}

pub(crate) fn execute_trigger_skill<S: EventSink>(
    state: &mut GameState,
    seat: Seat,
    skill_id: SkillId,
    timing: Timing,
    _move_batch_idx: Option<u8>,
    subject_frame_idx: Option<u8>,
    sink: &mut S,
) {
    match (skill_id, timing) {
        (SkillId::Liyu, Timing::DamageDealt) => {
            if let Some(dmg) = subject_damage_frame(state, subject_frame_idx)
                && state.players[dmg.target.index()].alive
                && seat_has_any_area_card(state, dmg.target)
            {
                push_skill_action(
                    state,
                    SkillActionFrame {
                        skill_id: SkillId::Liyu,
                        owner: seat,
                        stage: LIYU_STAGE_PICK_CARD,
                        target: Some(dmg.target),
                        ..SkillActionFrame::default()
                    },
                );
            }
        }
        (SkillId::Biyue, Timing::PhaseEndStart) => {
            let draw_count = if state.zones.hand(seat).is_empty() {
                2
            } else {
                1
            };
            push_draw_cards(state, seat, draw_count, sink);
        }
        (SkillId::Leiji, Timing::CardUsing | Timing::CardResponded) => {
            push_skill_action(
                state,
                SkillActionFrame {
                    skill_id: SkillId::Leiji,
                    owner: seat,
                    stage: LEIJI_STAGE_SELECT_TARGET,
                    ..SkillActionFrame::default()
                },
            );
        }
        (SkillId::Guidao, Timing::JudgeRetrial) => {
            push_retrial_select(state, seat, RetrialMode::ReplaceAndObtainOld, true, true);
        }
        _ => {}
    }
}

fn luanji_play_has_target(state: &GameState, actor: Seat, play: &CardPlay) -> bool {
    alive_seats_in_order(state, actor.next())
        .iter()
        .copied()
        .any(|t| is_valid_card_target(state, actor, play, t))
}

fn can_use_luanji(state: &GameState, seat: Seat) -> bool {
    if !seat_has_active_skill(state, seat, SkillId::Luanji)
        || state.players[seat.index()].hand_cards_banned_until_turn_end
    {
        return false;
    }
    let mut suit_first: [Option<CardId>; 4] = [None; 4];
    for &c in state.zones.hand(seat) {
        let idx = card_def(c).suit as usize;
        if let Some(first) = suit_first[idx] {
            let play =
                CardPlay::from_virtual(CardKind::ArcheryAttack, &[first, c], Some(SkillId::Luanji));
            if luanji_play_has_target(state, seat, &play) {
                return true;
            }
        } else {
            suit_first[idx] = Some(c);
        }
    }
    false
}

pub(crate) fn collect_conversion_hints(
    state: &GameState,
    seat: Seat,
    hints: &mut Vec<UsableSkillHint>,
) {
    if can_use_luanji(state, seat) {
        hints.push(UsableSkillHint {
            skill_id: SkillId::Luanji,
            source: SkillSource::General,
            equip_slot: None,
        });
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn validate_conversion_use(
    state: &GameState,
    actor: Seat,
    skill_id: SkillId,
    cards: &[CardId],
    targets: &[Seat],
    as_card: Option<CardKind>,
    recast: bool,
) -> Option<Result<(), ActionError>> {
    if skill_id != SkillId::Luanji {
        return None;
    }
    if !seat_has_active_skill(state, actor, SkillId::Luanji) {
        return Some(Err(ActionError::InvalidSkillChoice(SkillId::Luanji)));
    }
    if state.players[actor.index()].hand_cards_banned_until_turn_end {
        return Some(Err(ActionError::InvalidCardSelection(
            "hand cards are banned until TurnEnd".into(),
        )));
    }
    if recast {
        return Some(Err(ActionError::InvalidCardSelection(
            "Luanji cannot be combined with recast".into(),
        )));
    }
    if let Some(k) = as_card
        && k != CardKind::ArcheryAttack
    {
        return Some(Err(ActionError::InvalidCardSelection(format!(
            "Luanji only converts into ArcheryAttack, got {k:?}"
        ))));
    }
    if !targets.is_empty() {
        return Some(Err(ActionError::InvalidTargetSelection(
            "Luanji ArcheryAttack automatically determines targets".into(),
        )));
    }
    if cards.len() != 2 {
        return Some(Err(ActionError::CardCountOutOfRange {
            min: 2,
            max: 2,
            actual: cards.len() as u8,
        }));
    }
    if cards[0] == cards[1] {
        return Some(Err(ActionError::DuplicateCard(cards[0])));
    }
    for &c in cards {
        if state.zones.zone_of(c) != Zone::Hand(actor) {
            return Some(Err(ActionError::InvalidCardSelection(format!(
                "Luanji requires Hand cards, got {c:?}"
            ))));
        }
    }
    if card_def(cards[0]).suit != card_def(cards[1]).suit {
        return Some(Err(ActionError::InvalidCardSelection(
            "Luanji requires 2 Hand cards of the same suit".into(),
        )));
    }
    let play = CardPlay::from_virtual(CardKind::ArcheryAttack, cards, Some(SkillId::Luanji));
    if !luanji_play_has_target(state, actor, &play) {
        return Some(Err(ActionError::InvalidTargetSelection(
            "no valid targets for Luanji ArcheryAttack".into(),
        )));
    }
    Some(Ok(()))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_conversion_use<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    skill_id: SkillId,
    cards: Vec<CardId>,
    targets: Vec<Seat>,
    _recast: bool,
    sink: &mut S,
) -> bool {
    if skill_id != SkillId::Luanji {
        return false;
    }
    sink.emit(GameEvent::SkillTriggered {
        seat: actor,
        skill_id: SkillId::Luanji,
        timing: Timing::CardUsing,
    });
    let play = CardPlay::from_virtual(CardKind::ArcheryAttack, &cards, Some(SkillId::Luanji));
    tricks_multi::apply_play_phase_multi_trick(state, actor, play, &targets, sink);
    true
}

pub(crate) fn enumerate_conversion_play(state: &GameState, seat: Seat, out: &mut Vec<Action>) {
    if !seat_has_active_skill(state, seat, SkillId::Luanji)
        || state.players[seat.index()].hand_cards_banned_until_turn_end
    {
        return;
    }
    let hand = state.zones.hand(seat);
    let mut by_suit: [Vec<CardId>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
    for &c in hand {
        let idx = match card_def(c).suit {
            Suit::Spade => 0,
            Suit::Heart => 1,
            Suit::Club => 2,
            Suit::Diamond => 3,
        };
        by_suit[idx].push(c);
    }

    let mut added = 0usize;
    let cap = 16usize;

    // Pass 1: emit 1 canonical representative pair from each eligible suit so both Black & Red
    // Luanji colors are always represented within the bounded budget.
    let mut suit_legal = [false; 4];
    for s_idx in 0..4 {
        if by_suit[s_idx].len() < 2 {
            continue;
        }
        let c0 = by_suit[s_idx][0];
        let c1 = by_suit[s_idx][1];
        let play =
            CardPlay::from_virtual(CardKind::ArcheryAttack, &[c0, c1], Some(SkillId::Luanji));
        if luanji_play_has_target(state, seat, &play) {
            suit_legal[s_idx] = true;
            out.push(Action::UseCard {
                cards: vec![c0, c1],
                targets: Vec::new(),
                as_card: Some(CardKind::ArcheryAttack),
                recast: false,
                skill_id: Some(SkillId::Luanji),
            });
            added += 1;
        }
    }

    // Pass 2: fill additional deterministic pairs up to `cap`.
    'fill: for s_idx in 0..4 {
        if !suit_legal[s_idx] {
            continue;
        }
        let cards = &by_suit[s_idx];
        for i in 0..cards.len() {
            for j in (i + 1)..cards.len() {
                if i == 0 && j == 1 {
                    continue;
                }
                if added >= cap {
                    break 'fill;
                }
                out.push(Action::UseCard {
                    cards: vec![cards[i], cards[j]],
                    targets: Vec::new(),
                    as_card: Some(CardKind::ArcheryAttack),
                    recast: false,
                    skill_id: Some(SkillId::Luanji),
                });
                added += 1;
            }
        }
    }
}

pub(crate) fn validate_conversion_response(
    state: &GameState,
    seat: Seat,
    skill_id: SkillId,
    respond_kind: RespondKind,
    required_cards: &[CardKind],
    cards: &[CardId],
    as_card: Option<CardKind>,
) -> Option<Result<(), ActionError>> {
    if skill_id != SkillId::Jijiu {
        return None;
    }
    if !can_use_jijiu_now(state, seat, respond_kind, required_cards) {
        return Some(Err(ActionError::InvalidSkillChoice(SkillId::Jijiu)));
    }
    if let Some(k) = as_card
        && k != CardKind::Peach
    {
        return Some(Err(ActionError::InvalidCardSelection(format!(
            "Jijiu only converts into Peach, got {k:?}"
        ))));
    }
    if cards.len() != 1 {
        return Some(Err(ActionError::CardCountOutOfRange {
            min: 1,
            max: 1,
            actual: cards.len() as u8,
        }));
    }
    if !is_jijiu_card_eligible(state, seat, cards[0]) {
        return Some(Err(ActionError::InvalidCardSelection(format!(
            "Jijiu requires a Red Hand or EquipmentZone card, got {:?}",
            cards[0]
        ))));
    }
    Some(Ok(()))
}

pub(crate) fn enumerate_conversion_response(
    state: &GameState,
    seat: Seat,
    respond_kind: RespondKind,
    required_cards: &[CardKind],
    out: &mut Vec<Action>,
) {
    if !can_use_jijiu_now(state, seat, respond_kind, required_cards) {
        return;
    }
    let mut added = 0usize;
    if !state.players[seat.index()].hand_cards_banned_until_turn_end {
        for &c in state.zones.hand(seat) {
            if card_def(c).suit.color() == CardColor::Red {
                out.push(Action::SubmitResponse {
                    cards: vec![c],
                    as_card: Some(CardKind::Peach),
                    skill_id: Some(SkillId::Jijiu),
                });
                added += 1;
                if added >= 16 {
                    return;
                }
            }
        }
    }
    for slot in EquipSlot::ALL {
        if let Some(c) = state.zones.equip(seat, slot)
            && card_def(c).suit.color() == CardColor::Red
        {
            out.push(Action::SubmitResponse {
                cards: vec![c],
                as_card: Some(CardKind::Peach),
                skill_id: Some(SkillId::Jijiu),
            });
            added += 1;
            if added >= 16 {
                return;
            }
        }
    }
}

pub(crate) fn collect_active_skill_hints(
    state: &GameState,
    seat: Seat,
    hints: &mut Vec<UsableSkillHint>,
) {
    if can_use_qingnang(state, seat) {
        hints.push(UsableSkillHint {
            skill_id: SkillId::Qingnang,
            source: SkillSource::General,
            equip_slot: None,
        });
    }
    if can_use_lijian(state, seat) {
        hints.push(UsableSkillHint {
            skill_id: SkillId::Lijian,
            source: SkillSource::General,
            equip_slot: None,
        });
    }
    if can_use_huangtian(state, seat) {
        hints.push(UsableSkillHint {
            skill_id: SkillId::Huangtian,
            source: SkillSource::General,
            equip_slot: None,
        });
    }
    if can_use_luanwu(state, seat) {
        hints.push(UsableSkillHint {
            skill_id: SkillId::Luanwu,
            source: SkillSource::General,
            equip_slot: None,
        });
    }
}

pub(crate) fn validate_active_skill(
    state: &GameState,
    actor: Seat,
    skill_id: SkillId,
    cards: &[CardId],
    targets: &[Seat],
    option: Option<u8>,
) -> Option<Result<(), ActionError>> {
    match skill_id {
        SkillId::Qingnang => {
            if option.is_some()
                || !seat_has_active_skill(state, actor, SkillId::Qingnang)
                || is_phase_once_used(state, actor, SkillId::Qingnang)
            {
                return Some(Err(ActionError::InvalidSkillChoice(SkillId::Qingnang)));
            }
            if cards.len() != 1 {
                return Some(Err(ActionError::CardCountOutOfRange {
                    min: 1,
                    max: 1,
                    actual: cards.len() as u8,
                }));
            }
            if state.zones.zone_of(cards[0]) != Zone::Hand(actor) {
                return Some(Err(ActionError::InvalidCardSelection(format!(
                    "Qingnang requires a Hand card, got {:?}",
                    cards[0]
                ))));
            }
            if targets.len() != 1 {
                return Some(Err(ActionError::InvalidTargetSelection(
                    "Qingnang requires exactly 1 wounded target".into(),
                )));
            }
            let target = targets[0];
            let tp = &state.players[target.index()];
            if !tp.alive || tp.hp >= tp.max_hp {
                return Some(Err(ActionError::InvalidTargetSelection(format!(
                    "{target:?} is not an alive wounded Qingnang target"
                ))));
            }
            Some(Ok(()))
        }
        SkillId::Lijian => {
            if option.is_some()
                || !seat_has_active_skill(state, actor, SkillId::Lijian)
                || is_phase_once_used(state, actor, SkillId::Lijian)
            {
                return Some(Err(ActionError::InvalidSkillChoice(SkillId::Lijian)));
            }
            if cards.len() != 1 {
                return Some(Err(ActionError::CardCountOutOfRange {
                    min: 1,
                    max: 1,
                    actual: cards.len() as u8,
                }));
            }
            let zone_ok = match state.zones.zone_of(cards[0]) {
                Zone::Hand(s) | Zone::EquipmentZone(s, _) => s == actor,
                _ => false,
            };
            if !zone_ok {
                return Some(Err(ActionError::InvalidCardSelection(format!(
                    "Lijian requires a Hand or EquipmentZone card, got {:?}",
                    cards[0]
                ))));
            }
            if targets.len() != 2 {
                return Some(Err(ActionError::InvalidTargetSelection(
                    "Lijian requires 2 ordered male targets [t1_defender, t2_duel_user]".into(),
                )));
            }
            if !is_lijian_target_pair_valid(state, actor, targets[0], targets[1]) {
                return Some(Err(ActionError::InvalidTargetSelection(format!(
                    "invalid Lijian target pair ({:?}, {:?})",
                    targets[0], targets[1]
                ))));
            }
            Some(Ok(()))
        }
        SkillId::Luanji => {
            if option.is_some() {
                return Some(Err(ActionError::InvalidSkillChoice(SkillId::Luanji)));
            }
            validate_conversion_use(
                state,
                actor,
                SkillId::Luanji,
                cards,
                targets,
                Some(CardKind::ArcheryAttack),
                false,
            )
        }
        SkillId::Huangtian => {
            if option.is_some() {
                return Some(Err(ActionError::InvalidSkillChoice(SkillId::Huangtian)));
            }
            let Some(lord) = huangtian_lord_target(state, actor) else {
                return Some(Err(ActionError::InvalidSkillChoice(SkillId::Huangtian)));
            };
            if cards.len() != 1 {
                return Some(Err(ActionError::CardCountOutOfRange {
                    min: 1,
                    max: 1,
                    actual: cards.len() as u8,
                }));
            }
            if !is_huangtian_card_eligible(state, actor, cards[0]) {
                return Some(Err(ActionError::InvalidCardSelection(format!(
                    "Huangtian requires a Hand Jink or Lightning, got {:?}",
                    cards[0]
                ))));
            }
            if !(targets.is_empty() || targets == [lord]) {
                return Some(Err(ActionError::InvalidTargetSelection(format!(
                    "Huangtian target must be Lord Zhangjiao ({lord:?})"
                ))));
            }
            Some(Ok(()))
        }
        SkillId::Luanwu => {
            if option.is_some() || !can_use_luanwu(state, actor) {
                return Some(Err(ActionError::InvalidSkillChoice(SkillId::Luanwu)));
            }
            if !cards.is_empty() {
                return Some(Err(ActionError::CardCountOutOfRange {
                    min: 0,
                    max: 0,
                    actual: cards.len() as u8,
                }));
            }
            if !targets.is_empty() {
                return Some(Err(ActionError::InvalidTargetSelection(
                    "Luanwu automatically targets all other alive seats in Seat Order".into(),
                )));
            }
            Some(Ok(()))
        }
        _ => None,
    }
}

pub(crate) fn apply_active_skill<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    skill_id: SkillId,
    cards: Vec<CardId>,
    targets: Vec<Seat>,
    _option: Option<u8>,
    sink: &mut S,
) -> bool {
    match skill_id {
        SkillId::Qingnang => {
            let card_id = cards[0];
            let target = targets[0];
            mark_phase_once_used(state, actor, SkillId::Qingnang);
            sink.emit(GameEvent::SkillTriggered {
                seat: actor,
                skill_id: SkillId::Qingnang,
                timing: Timing::PhasePlayStart,
            });
            // LIFO: push Heal first (runs second), then Discard (runs first).
            state
                .stack
                .push(StackEntry::new(Frame::BasicEffect(BasicEffectFrame {
                    actor,
                    target,
                    kind: BasicEffectKind::Heal { amount: 1 },
                    cards: FixedVec::new(),
                    card_play: CardPlay::default(),
                    from_hand: false,
                })));
            push_move_cards(
                state,
                &[(card_id, Zone::DiscardPile, None)],
                MoveReason::Discard,
                Some(actor),
            );
            true
        }
        SkillId::Lijian => {
            let card_id = cards[0];
            let t1 = targets[0];
            let t2 = targets[1];
            mark_phase_once_used(state, actor, SkillId::Lijian);
            sink.emit(GameEvent::SkillTriggered {
                seat: actor,
                skill_id: SkillId::Lijian,
                timing: Timing::PhasePlayStart,
            });
            // LIFO: push SkillAction(Lijian) first (runs second, launches un-nullifiable Duel t2 -> t1),
            // then Discard cost card (runs first, allowing AfterCardsMove such as SilverLion/Xiaoji).
            push_skill_action(
                state,
                SkillActionFrame {
                    skill_id: SkillId::Lijian,
                    owner: actor,
                    stage: LIJIAN_STAGE_START_DUEL,
                    target: Some(t1),
                    target2: Some(t2),
                    ..SkillActionFrame::default()
                },
            );
            push_move_cards(
                state,
                &[(card_id, Zone::DiscardPile, None)],
                MoveReason::Discard,
                Some(actor),
            );
            true
        }
        SkillId::Luanji => {
            apply_conversion_use(state, actor, SkillId::Luanji, cards, targets, false, sink)
        }
        SkillId::Huangtian => {
            let Some(lord) = huangtian_lord_target(state, actor) else {
                return false;
            };
            let card_id = cards[0];
            let def = card_def(card_id);
            mark_phase_once_used(state, actor, SkillId::Huangtian);
            sink.emit(GameEvent::SkillTriggered {
                seat: actor,
                skill_id: SkillId::Huangtian,
                timing: Timing::PhasePlayStart,
            });
            sink.emit(GameEvent::CardShown {
                seat: actor,
                card_id,
                suit: def.suit,
                rank: def.rank,
            });
            push_move_cards(
                state,
                &[(card_id, Zone::Hand(lord), None)],
                MoveReason::Obtain,
                Some(actor),
            );
            true
        }
        SkillId::Luanwu => {
            mark_limited_skill_used(state, actor, SkillId::Luanwu);
            sink.emit(GameEvent::SkillTriggered {
                seat: actor,
                skill_id: SkillId::Luanwu,
                timing: Timing::PhasePlayStart,
            });
            let mut order = FixedVec::<Seat, 8>::new();
            for &s in alive_seats_in_order(state, actor.next()).iter() {
                if s != actor {
                    order.push(s);
                }
            }
            push_skill_action(
                state,
                SkillActionFrame {
                    skill_id: SkillId::Luanwu,
                    owner: actor,
                    stage: LUANWU_STAGE_NEXT_SEAT,
                    targets: order,
                    ..SkillActionFrame::default()
                },
            );
            true
        }
        _ => false,
    }
}

pub(crate) fn enumerate_active_skill_actions(state: &GameState, seat: Seat, out: &mut Vec<Action>) {
    if can_use_qingnang(state, seat) {
        let mut added = 0usize;
        'qn: for &card_id in state.zones.hand(seat) {
            for &target in alive_seats_in_order(state, seat).iter() {
                let p = &state.players[target.index()];
                if p.hp < p.max_hp {
                    out.push(Action::UseActiveSkill {
                        skill_id: SkillId::Qingnang,
                        cards: vec![card_id],
                        targets: vec![target],
                        option: None,
                    });
                    added += 1;
                    if added >= 16 {
                        break 'qn;
                    }
                }
            }
        }
    }
    if can_use_lijian(state, seat) {
        let mut cost_cards: FixedVec<CardId, 16> = FixedVec::new();
        for &c in state.zones.hand(seat) {
            if !cost_cards.try_push(c) {
                break;
            }
        }
        for slot in EquipSlot::ALL {
            if let Some(c) = state.zones.equip(seat, slot)
                && !cost_cards.try_push(c)
            {
                break;
            }
        }
        let alive = alive_seats_in_order(state, seat.next());
        let mut added = 0usize;
        'lj: for &card_id in cost_cards.iter() {
            for &t1 in alive.iter() {
                for &t2 in alive.iter() {
                    if is_lijian_target_pair_valid(state, seat, t1, t2) {
                        out.push(Action::UseActiveSkill {
                            skill_id: SkillId::Lijian,
                            cards: vec![card_id],
                            targets: vec![t1, t2],
                            option: None,
                        });
                        added += 1;
                        if added >= 16 {
                            break 'lj;
                        }
                    }
                }
            }
        }
    }
    if let Some(lord) = huangtian_lord_target(state, seat) {
        let mut added = 0usize;
        for &card_id in state.zones.hand(seat) {
            if is_huangtian_card_eligible(state, seat, card_id) {
                out.push(Action::UseActiveSkill {
                    skill_id: SkillId::Huangtian,
                    cards: vec![card_id],
                    targets: vec![lord],
                    option: None,
                });
                added += 1;
                if added >= 16 {
                    break;
                }
            }
        }
    }
    if can_use_luanwu(state, seat) {
        out.push(Action::UseActiveSkill {
            skill_id: SkillId::Luanwu,
            cards: Vec::new(),
            targets: Vec::new(),
            option: None,
        });
    }
}

pub(crate) fn step_skill_action<S: EventSink>(state: &mut GameState, sink: &mut S) -> bool {
    let Some(&top) = state.stack.last() else {
        return false;
    };
    let Frame::SkillAction(mut frame) = top.frame else {
        return false;
    };

    match frame.skill_id {
        SkillId::Liyu => {
            let Some(injured) = frame.target else {
                state.stack.pop();
                return false;
            };
            match frame.stage {
                LIYU_STAGE_PICK_CARD => {
                    if !state.players[frame.owner.index()].alive
                        || !state.players[injured.index()].alive
                        || !seat_has_any_area_card(state, injured)
                    {
                        state.stack.pop();
                        return false;
                    }
                    frame.stage = LIYU_STAGE_AFTER_PICK;
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::SkillAction(frame);
                    }
                    push_choose_zone_card(
                        state,
                        ChooseZoneRequest {
                            allow_hand: true,
                            allow_equip: true,
                            allow_judge: true,
                            reason: ChooseZoneReason::Liyu,
                            ..ChooseZoneRequest::new(
                                frame.owner,
                                injured,
                                Zone::Hand(frame.owner),
                                MoveReason::Obtain,
                            )
                        },
                    );
                    false
                }
                LIYU_STAGE_AFTER_PICK => {
                    let Some(picked) = frame.card else {
                        state.stack.pop();
                        return false;
                    };
                    if card_def(picked).kind.category() != CardCategory::Equipment {
                        state.stack.pop();
                        if state.players[injured.index()].alive {
                            push_draw_cards(state, injured, 1, sink);
                        }
                        return false;
                    }
                    if !state.players[frame.owner.index()].alive
                        || !state.players[injured.index()].alive
                    {
                        state.stack.pop();
                        return false;
                    }
                    let eligible = liyu_duel_eligible_targets(state, frame.owner, injured);
                    if eligible.is_empty() {
                        state.stack.pop();
                        return false;
                    }
                    frame.stage = LIYU_STAGE_SELECT_DUEL_TARGET;
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::SkillAction(frame);
                    }
                    state.open_decision(injured);
                    true
                }
                LIYU_STAGE_SELECT_DUEL_TARGET => {
                    let eligible = liyu_duel_eligible_targets(state, frame.owner, injured);
                    if !state.players[frame.owner.index()].alive
                        || !state.players[injured.index()].alive
                        || eligible.is_empty()
                    {
                        state.stack.pop();
                        return false;
                    }
                    state.open_decision(injured);
                    true
                }
                _ => {
                    state.stack.pop();
                    false
                }
            }
        }
        SkillId::Lijian => {
            state.stack.pop();
            if let (Some(t1), Some(t2)) = (frame.target, frame.target2)
                && state.players[t1.index()].alive
                && state.players[t2.index()].alive
            {
                push_virtual_duel(state, t2, t1, SkillId::Lijian, true, sink);
            }
            false
        }
        SkillId::Leiji => match frame.stage {
            LEIJI_STAGE_SELECT_TARGET => {
                if !state.players[frame.owner.index()].alive {
                    state.stack.pop();
                    return false;
                }
                state.open_decision(frame.owner);
                true
            }
            LEIJI_STAGE_AFTER_JUDGE => {
                state.stack.pop();
                if frame.aux[0] == 1
                    && let Some(target) = frame.target
                    && state.players[target.index()].alive
                {
                    push_damage(
                        state,
                        Some(frame.owner),
                        target,
                        2,
                        DamageElement::Thunder,
                        false,
                        None,
                    );
                }
                false
            }
            _ => {
                state.stack.pop();
                false
            }
        },
        SkillId::Luanwu => match frame.stage {
            LUANWU_STAGE_NEXT_SEAT => {
                let mut idx = usize::from(frame.aux[0]);
                while idx < frame.targets.len() {
                    let responder = frame.targets.as_slice()[idx];
                    if state.players[responder.index()].alive {
                        break;
                    }
                    idx += 1;
                }
                if idx >= frame.targets.len() {
                    state.stack.pop();
                    return false;
                }
                let responder = frame.targets.as_slice()[idx];
                frame.aux[0] = (idx + 1) as u8;
                frame.target = Some(responder);
                frame.target2 = None;
                let eligible = luanwu_nearest_legal_targets(state, responder);
                if eligible.is_empty() {
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::SkillAction(frame);
                    }
                    push_lose_hp(state, responder, 1);
                    return false;
                }
                frame.stage = LUANWU_STAGE_SELECT_TARGET;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::SkillAction(frame);
                }
                state.open_decision(responder);
                true
            }
            LUANWU_STAGE_SELECT_TARGET => {
                let Some(responder) = frame.target else {
                    frame.stage = LUANWU_STAGE_NEXT_SEAT;
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::SkillAction(frame);
                    }
                    return false;
                };
                if !state.players[responder.index()].alive {
                    frame.stage = LUANWU_STAGE_NEXT_SEAT;
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::SkillAction(frame);
                    }
                    return false;
                }
                if luanwu_nearest_legal_targets(state, responder).is_empty() {
                    frame.stage = LUANWU_STAGE_NEXT_SEAT;
                    if let Some(slot) = state.stack.last_mut() {
                        slot.frame = Frame::SkillAction(frame);
                    }
                    push_lose_hp(state, responder, 1);
                    return false;
                }
                state.open_decision(responder);
                true
            }
            _ => {
                state.stack.pop();
                false
            }
        },
        _ => {
            state.stack.pop();
            false
        }
    }
}

pub(crate) fn skill_action_prompt(
    state: &GameState,
    frame: &SkillActionFrame,
) -> Option<PromptKind> {
    match (frame.skill_id, frame.stage) {
        (SkillId::Liyu, LIYU_STAGE_SELECT_DUEL_TARGET) => {
            let injured = frame.target?;
            let eligible = liyu_duel_eligible_targets(state, frame.owner, injured);
            Some(PromptKind::SelectTargets {
                min_count: 1,
                max_count: 1,
                allow_pass: false,
                eligible_targets: eligible.as_slice().to_vec(),
                reason: SelectTargetsReason::LiyuDuel,
            })
        }
        (SkillId::Leiji, LEIJI_STAGE_SELECT_TARGET) => Some(PromptKind::SelectTargets {
            min_count: 1,
            max_count: 1,
            allow_pass: false,
            eligible_targets: alive_seats_in_order(state, frame.owner).as_slice().to_vec(),
            reason: SelectTargetsReason::Leiji,
        }),
        (SkillId::Luanwu, LUANWU_STAGE_SELECT_TARGET) => {
            let responder = frame.target?;
            let eligible = luanwu_nearest_legal_targets(state, responder);
            Some(PromptKind::SelectTargets {
                min_count: 1,
                max_count: 1,
                allow_pass: true,
                eligible_targets: eligible.as_slice().to_vec(),
                reason: SelectTargetsReason::LuanwuSlash,
            })
        }
        _ => None,
    }
}

pub(crate) fn skill_action_prompt_label(frame: &SkillActionFrame) -> Option<&'static str> {
    match (frame.skill_id, frame.stage) {
        (SkillId::Liyu, LIYU_STAGE_SELECT_DUEL_TARGET)
        | (SkillId::Leiji, LEIJI_STAGE_SELECT_TARGET)
        | (SkillId::Luanwu, LUANWU_STAGE_SELECT_TARGET) => Some("SelectTargets"),
        _ => None,
    }
}

pub(crate) fn validate_skill_action(
    state: &GameState,
    frame: &SkillActionFrame,
    action: &Action,
) -> Result<(), ActionError> {
    match (frame.skill_id, frame.stage) {
        (SkillId::Liyu, LIYU_STAGE_SELECT_DUEL_TARGET) => {
            let Some(injured) = frame.target else {
                return Err(ActionError::NoActivePrompt);
            };
            let eligible = liyu_duel_eligible_targets(state, frame.owner, injured);
            match action {
                Action::Pass => Err(ActionError::PassNotAllowed),
                Action::ConfirmTargets { targets } => {
                    if targets.len() != 1 {
                        return Err(ActionError::InvalidTargetSelection(
                            "Liyu requires exactly 1 third-party Duel target".into(),
                        ));
                    }
                    if !eligible.contains(&targets[0]) {
                        return Err(ActionError::InvalidTargetSelection(format!(
                            "{:?} is not a legal Liyu Duel target",
                            targets[0]
                        )));
                    }
                    Ok(())
                }
                _ => Err(ActionError::WrongActionForPrompt),
            }
        }
        (SkillId::Leiji, LEIJI_STAGE_SELECT_TARGET) => match action {
            Action::Pass => Err(ActionError::PassNotAllowed),
            Action::ConfirmTargets { targets } => {
                if targets.len() != 1 {
                    return Err(ActionError::InvalidTargetSelection(
                        "Leiji requires exactly 1 alive target".into(),
                    ));
                }
                if !state.players[targets[0].index()].alive {
                    return Err(ActionError::InvalidTargetSelection(format!(
                        "{:?} is not alive for Leiji",
                        targets[0]
                    )));
                }
                Ok(())
            }
            _ => Err(ActionError::WrongActionForPrompt),
        },
        (SkillId::Luanwu, LUANWU_STAGE_SELECT_TARGET) => {
            let Some(responder) = frame.target else {
                return Err(ActionError::NoActivePrompt);
            };
            let eligible = luanwu_nearest_legal_targets(state, responder);
            match action {
                Action::Pass => Ok(()),
                Action::ConfirmTargets { targets } => {
                    if targets.len() != 1 {
                        return Err(ActionError::InvalidTargetSelection(
                            "Luanwu requires 1 nearest Slash target".into(),
                        ));
                    }
                    if !eligible.contains(&targets[0]) {
                        return Err(ActionError::InvalidTargetSelection(format!(
                            "{:?} is not a nearest legal Luanwu Slash target",
                            targets[0]
                        )));
                    }
                    Ok(())
                }
                _ => Err(ActionError::WrongActionForPrompt),
            }
        }
        _ => Err(ActionError::NoActivePrompt),
    }
}

pub(crate) fn apply_skill_action<S: EventSink>(
    state: &mut GameState,
    _actor: Seat,
    action: Action,
    sink: &mut S,
) {
    let Some(&top) = state.stack.last() else {
        return;
    };
    let Frame::SkillAction(frame) = top.frame else {
        return;
    };
    match (frame.skill_id, frame.stage, action) {
        (SkillId::Liyu, LIYU_STAGE_SELECT_DUEL_TARGET, Action::ConfirmTargets { targets }) => {
            state.stack.pop();
            if let Some(&third) = targets.first()
                && state.players[frame.owner.index()].alive
                && state.players[third.index()].alive
            {
                push_virtual_duel(state, frame.owner, third, SkillId::Liyu, false, sink);
            }
        }
        (SkillId::Leiji, LEIJI_STAGE_SELECT_TARGET, Action::ConfirmTargets { targets }) => {
            if let Some(&target) = targets.first() {
                let mut updated = frame;
                updated.target = Some(target);
                updated.stage = LEIJI_STAGE_AFTER_JUDGE;
                updated.aux[0] = 0;
                if let Some(slot) = state.stack.last_mut() {
                    slot.frame = Frame::SkillAction(updated);
                }
                push_judge(state, target);
            } else {
                state.stack.pop();
            }
        }
        (SkillId::Luanwu, LUANWU_STAGE_SELECT_TARGET, Action::Pass) => {
            let mut updated = frame;
            updated.stage = LUANWU_STAGE_NEXT_SEAT;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::SkillAction(updated);
            }
            if let Some(responder) = frame.target
                && state.players[responder.index()].alive
            {
                push_lose_hp(state, responder, 1);
            }
        }
        (SkillId::Luanwu, LUANWU_STAGE_SELECT_TARGET, Action::ConfirmTargets { targets }) => {
            let mut updated = frame;
            updated.stage = LUANWU_STAGE_NEXT_SEAT;
            updated.target2 = targets.first().copied();
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::SkillAction(updated);
            }
            if let (Some(responder), Some(victim)) = (updated.target, updated.target2)
                && state.players[responder.index()].alive
                && state.players[victim.index()].alive
            {
                push_request_card(
                    state,
                    CardRequest {
                        responder,
                        card_kind: RequestCardKind::Slash,
                        respond_kind: RespondKind::Use,
                        source_seat: Some(frame.owner),
                        target_seat: Some(victim),
                        ignore_armor: false,
                        auto_consume: false,
                        allow_lord_chain: true,
                    },
                );
            }
        }
        _ => {
            state.stack.pop();
        }
    }
}

pub(crate) fn on_skill_action_return<S: EventSink>(
    state: &mut GameState,
    parent_idx: usize,
    ret: FrameReturn,
    sink: &mut S,
) {
    let Some(Frame::SkillAction(frame)) = state
        .stack
        .as_mut_slice()
        .get_mut(parent_idx)
        .map(|e| &mut e.frame)
    else {
        return;
    };
    match (frame.skill_id, ret) {
        (SkillId::Liyu, FrameReturn::ZonePicked(picked)) => {
            frame.card = picked;
        }
        (SkillId::Leiji, FrameReturn::Judge(result)) => {
            frame.aux[0] = u8::from(result.is_some_and(|r| r.suit == Suit::Spade));
        }
        (SkillId::Luanwu, FrameReturn::CardResponse(response)) => {
            let responder = frame.target;
            let victim = frame.target2;
            if let Some(responder) = responder
                && state.players[responder.index()].alive
            {
                if let (Some(play), Some(victim)) = (response, victim)
                    && state.players[victim.index()].alive
                {
                    push_slash(state, responder, play, &[victim], false, false, 1, sink);
                } else {
                    push_lose_hp(state, responder, 1);
                }
            }
        }
        _ => {}
    }
}

pub(crate) fn cleanup_skill_action<S: EventSink>(
    _state: &mut GameState,
    _frame: SkillActionFrame,
    _sink: &mut S,
) {
}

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

pub(crate) fn is_card_target_immune(
    state: &GameState,
    _user: Seat,
    play: &CardPlay,
    target: Seat,
) -> bool {
    seat_has_active_skill(state, target, SkillId::Weimu)
        && play.color == CardColor::Black
        && matches!(
            play.kind.category(),
            CardCategory::Trick | CardCategory::DelayedTrick
        )
}

pub(crate) fn can_use_peach_in_dying(state: &GameState, actor: Seat, dying_seat: Seat) -> bool {
    let turn_seat = state.active_turn_seat;
    if seat_has_active_skill(state, turn_seat, SkillId::Wansha) {
        actor == turn_seat || actor == dying_seat
    } else {
        true
    }
}

pub(crate) fn slash_jink_required(state: &GameState, user: Seat) -> u8 {
    if seat_has_active_skill(state, user, SkillId::Wushuang) {
        2
    } else {
        1
    }
}

pub(crate) fn duel_slashes_required(state: &GameState, opponent: Seat) -> u8 {
    if seat_has_active_skill(state, opponent, SkillId::Wushuang) {
        2
    } else {
        1
    }
}
