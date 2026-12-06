//! Wu offense 5 generals (10 skills):
//! - 界孙权: 【制衡】(`Zhiheng`), 【救援】(`Jiuyuan` [passive])
//! - 界甘宁: 【奇袭】(`Qixi` [VIRTUAL_CONVERSIONS]), 【奋威】(`Fenwei`)
//! - 界黄盖: 【苦肉】(`Kurou`), 【诈降】(`Zhaxiang` [trigger + passive])
//! - 界周瑜: 【英姿】(`Yingzi` [trigger + passive]), 【反间】(`Fanjian`)
//! - 界大乔: 【国色】(`Guose`), 【流离】(`Liuli`)

use crate::deck::card_def;
use crate::engine::movement::{push_draw_cards, push_move_cards};
use crate::engine::skills::{
    is_hand_or_equip, is_phase_once_used, mark_limited_skill_used, mark_phase_once_used,
    push_skill_action, replace_top_skill_action, seat_has_active_skill, subject_lose_hp_frame,
    subject_multi_trick_frame, subject_multi_trick_frame_mut, subject_phase_frame,
    subject_phase_frame_mut, subject_slash_frame, subject_slash_frame_mut,
};
use crate::engine::{combat, judge};
use crate::events::{EventSink, GameEvent};
use crate::protocol::{
    Action, ActionError, ChooseOptionReason, PromptKind, PromptOption, SelectCardsReason,
    SelectTargetsReason, SkillSource, UsableSkillHint,
};
use crate::queries::{
    ZoneFilter, alive_seats_in_order, has_delayed_trick, in_attack_range, is_valid_card_target,
    seat_has_pickable_card,
};
use crate::skills::{SkillId, Timing};
use crate::state::{
    BasicEffectFrame, BasicEffectKind, Frame, GameState, MOVE_BATCH_MAX_CARDS, SkillActionFrame,
    SkillActionState, SlashFrame, StackEntry, WuOffenseSkillState,
};
use crate::types::{
    CardId, CardKind, CardPlay, EquipSlot, FixedVec, MoveReason, Phase, Seat, Suit, Zone,
};

// =============================================================================
// Faction Dispatch Entry Points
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
        (SkillId::Fenwei, Timing::TargetSpecified) => {
            state.players[seat.index()].hp >= 1
                && subject_multi_trick_frame(state, subject_frame_idx).is_some_and(|mt| {
                    mt.initial_target_count >= 2
                        && mt.targets.iter().any(|&t| state.players[t.index()].alive)
                })
        }
        (SkillId::Zhaxiang, Timing::AfterLoseHp) => subject_lose_hp_frame(state, subject_frame_idx)
            .is_some_and(|lh| lh.target == seat && lh.amount > 0),
        (SkillId::Yingzi, Timing::PhaseDrawCount) => subject_phase_frame(state, subject_frame_idx)
            .is_some_and(|pf| pf.seat == seat && pf.phase == Phase::Draw),
        (SkillId::Liuli, Timing::TargetConfirmed) => {
            seat_has_pickable_card(
                state,
                seat,
                seat,
                ZoneFilter::HAND_AND_EQUIP,
                MoveReason::Discard,
            ) && subject_slash_frame(state, subject_frame_idx).is_some_and(|slash| {
                !slash.cancel_current_target
                    && !slash.target_transferred
                    && slash.targets.get(usize::from(slash.target_idx)) == Some(&seat)
                    && !liuli_eligible_targets(state, seat, slash).is_empty()
            })
        }
        _ => false,
    }
}

pub(crate) fn trigger_max_repeats(
    state: &GameState,
    seat: Seat,
    skill_id: SkillId,
    timing: Timing,
    _move_batch_idx: Option<u8>,
    subject_frame_idx: Option<u8>,
) -> u8 {
    match (skill_id, timing) {
        (SkillId::Zhaxiang, Timing::AfterLoseHp) => subject_lose_hp_frame(state, subject_frame_idx)
            .filter(|lh| lh.target == seat)
            .map_or(1, |lh| lh.amount.max(1)),
        _ => 1,
    }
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
        (SkillId::Fenwei, Timing::TargetSpecified) => {
            fenwei_execute_trigger(state, seat, subject_frame_idx);
        }
        (SkillId::Zhaxiang, Timing::AfterLoseHp) => {
            if state.active_turn_seat == seat && state.active_phase == Some(Phase::Play) {
                state.players[seat.index()].zhaxiang_slash_bonus = state.players[seat.index()]
                    .zhaxiang_slash_bonus
                    .saturating_add(1);
            }
            push_draw_cards(state, seat, 3, sink);
        }
        (SkillId::Yingzi, Timing::PhaseDrawCount) => {
            if let Some(pf) = subject_phase_frame_mut(state, subject_frame_idx) {
                pf.draw_count = pf.draw_count.saturating_add(1);
            }
        }
        (SkillId::Liuli, Timing::TargetConfirmed) => {
            liuli_execute_trigger(state, seat, subject_frame_idx);
        }
        _ => {}
    }
}

pub(crate) fn collect_active_skill_hints(
    state: &GameState,
    seat: Seat,
    hints: &mut Vec<UsableSkillHint>,
) {
    if seat_has_active_skill(state, seat, SkillId::Zhiheng)
        && !is_phase_once_used(state, seat, SkillId::Zhiheng)
        && seat_has_pickable_card(
            state,
            seat,
            seat,
            ZoneFilter::HAND_AND_EQUIP,
            MoveReason::Discard,
        )
    {
        hints.push(UsableSkillHint {
            skill_id: SkillId::Zhiheng,
            source: SkillSource::General,
            equip_slot: None,
        });
    }
    if seat_has_active_skill(state, seat, SkillId::Kurou)
        && !is_phase_once_used(state, seat, SkillId::Kurou)
        && seat_has_pickable_card(
            state,
            seat,
            seat,
            ZoneFilter::HAND_AND_EQUIP,
            MoveReason::Discard,
        )
    {
        hints.push(UsableSkillHint {
            skill_id: SkillId::Kurou,
            source: SkillSource::General,
            equip_slot: None,
        });
    }
    if seat_has_active_skill(state, seat, SkillId::Fanjian)
        && !is_phase_once_used(state, seat, SkillId::Fanjian)
        && !state.zones.hand(seat).is_empty()
        && alive_seats_in_order(state, seat).iter().any(|&t| t != seat)
    {
        hints.push(UsableSkillHint {
            skill_id: SkillId::Fanjian,
            source: SkillSource::General,
            equip_slot: None,
        });
    }
    guose_collect_hint(state, seat, hints);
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
        SkillId::Zhiheng => {
            if !seat_has_active_skill(state, actor, SkillId::Zhiheng)
                || is_phase_once_used(state, actor, SkillId::Zhiheng)
            {
                return Some(Err(ActionError::InvalidSkillChoice(SkillId::Zhiheng)));
            }
            if option.is_some() {
                return Some(Err(ActionError::InvalidSkillChoice(SkillId::Zhiheng)));
            }
            if !targets.is_empty() {
                return Some(Err(ActionError::InvalidTargetSelection(
                    "Zhiheng takes no targets".into(),
                )));
            }
            if cards.is_empty() {
                return Some(Err(ActionError::CardCountOutOfRange {
                    min: 1,
                    max: 160,
                    actual: 0,
                }));
            }
            for (i, &c) in cards.iter().enumerate() {
                if cards[..i].contains(&c) {
                    return Some(Err(ActionError::DuplicateCard(c)));
                }
                if !is_hand_or_equip(state, actor, c) {
                    return Some(Err(ActionError::InvalidCardSelection(format!(
                        "Zhiheng card {c:?} must be in {actor:?}'s Hand or EquipmentZone"
                    ))));
                }
            }
            Some(Ok(()))
        }
        SkillId::Kurou => {
            if !seat_has_active_skill(state, actor, SkillId::Kurou)
                || is_phase_once_used(state, actor, SkillId::Kurou)
            {
                return Some(Err(ActionError::InvalidSkillChoice(SkillId::Kurou)));
            }
            if option.is_some() {
                return Some(Err(ActionError::InvalidSkillChoice(SkillId::Kurou)));
            }
            if !targets.is_empty() {
                return Some(Err(ActionError::InvalidTargetSelection(
                    "Kurou takes no targets".into(),
                )));
            }
            if cards.len() != 1 {
                return Some(Err(ActionError::CardCountOutOfRange {
                    min: 1,
                    max: 1,
                    actual: cards.len() as u8,
                }));
            }
            if !is_hand_or_equip(state, actor, cards[0]) {
                return Some(Err(ActionError::InvalidCardSelection(format!(
                    "Kurou card {:?} must be in {actor:?}'s Hand or EquipmentZone",
                    cards[0]
                ))));
            }
            Some(Ok(()))
        }
        SkillId::Fanjian => Some(fanjian_validate_active(
            state, actor, cards, targets, option,
        )),
        SkillId::Guose => Some(guose_validate_active(state, actor, cards, targets, option)),
        _ => None,
    }
}

pub(crate) fn apply_active_skill<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    skill_id: SkillId,
    cards: &[CardId],
    targets: &[Seat],
    option: Option<u8>,
    sink: &mut S,
) -> bool {
    match skill_id {
        SkillId::Zhiheng => {
            mark_phase_once_used(state, actor, SkillId::Zhiheng);
            sink.emit(GameEvent::SkillTriggered {
                seat: actor,
                skill_id: SkillId::Zhiheng,
                timing: Timing::PhasePlayStart,
            });
            let initial_hand_count = state.zones.hand(actor).len();
            let discarded_hand_count = cards
                .iter()
                .filter(|&&c| state.zones.zone_of(c) == Zone::Hand(actor))
                .count();
            let bonus =
                usize::from(initial_hand_count >= 1 && discarded_hand_count == initial_hand_count);
            let draw_count = cards.len().saturating_add(bonus).min(usize::from(u8::MAX)) as u8;

            // LIFO order: push Draw effect first (runs after discard completes & can reshuffle
            // discarded cards), then push discard moves on top (runs first).
            state
                .stack
                .push(StackEntry::new(Frame::BasicEffect(BasicEffectFrame {
                    actor,
                    target: actor,
                    kind: BasicEffectKind::Draw { count: draw_count },
                    cards: FixedVec::new(),
                    card_play: CardPlay::default(),
                    from_hand: false,
                })));
            for chunk in cards.chunks(MOVE_BATCH_MAX_CARDS).rev() {
                let mut moves =
                    FixedVec::<(CardId, Zone, Option<CardKind>), MOVE_BATCH_MAX_CARDS>::new();
                for &c in chunk {
                    moves.push((c, Zone::DiscardPile, None));
                }
                push_move_cards(state, moves.as_slice(), MoveReason::Discard, Some(actor));
            }
            true
        }
        SkillId::Kurou => {
            mark_phase_once_used(state, actor, SkillId::Kurou);
            sink.emit(GameEvent::SkillTriggered {
                seat: actor,
                skill_id: SkillId::Kurou,
                timing: Timing::PhasePlayStart,
            });
            // LIFO order: push LoseHp first (runs AFTER discard completes — e.g. discarding
            // SilverLion heals 1 HP before LoseHp!), then push discard move on top (runs first).
            combat::push_lose_hp(state, actor, 1);
            push_move_cards(
                state,
                &[(cards[0], Zone::DiscardPile, None)],
                MoveReason::Discard,
                Some(actor),
            );
            true
        }
        SkillId::Fanjian => fanjian_apply_active(state, actor, cards, targets, sink),
        SkillId::Guose => guose_apply_active(state, actor, cards, targets, option, sink),
        _ => false,
    }
}

pub(crate) fn enumerate_active_skill_actions(state: &GameState, seat: Seat, out: &mut Vec<Action>) {
    if seat_has_active_skill(state, seat, SkillId::Zhiheng)
        && !is_phase_once_used(state, seat, SkillId::Zhiheng)
    {
        let hand = state.zones.hand(seat);
        let mut equips = FixedVec::<CardId, 4>::new();
        for slot in EquipSlot::ALL {
            if let Some(c) = state.zones.equip(seat, slot) {
                equips.push(c);
            }
        }
        if !hand.is_empty() || !equips.is_empty() {
            let mut candidates: Vec<Vec<CardId>> = Vec::new();
            let mut push_unique = |subset: Vec<CardId>| {
                if !subset.is_empty() && candidates.len() < 16 && !candidates.contains(&subset) {
                    candidates.push(subset);
                }
            };
            // Key boundary: full hand (hits +1 extra draw bonus!)
            if !hand.is_empty() {
                push_unique(hand.to_vec());
            }
            // Key boundary: full hand + all equips
            if !equips.is_empty() {
                let mut all = hand.to_vec();
                all.extend_from_slice(equips.as_slice());
                push_unique(all);
            }
            // Key boundary: 2-card hand subset
            if hand.len() >= 2 {
                push_unique(vec![hand[0], hand[1]]);
            }
            // Single hand cards (bounded)
            for &c in hand.iter().take(6) {
                push_unique(vec![c]);
            }
            // Single equip cards
            for &c in equips.iter() {
                push_unique(vec![c]);
            }
            // Full hand + first equip (when >=2 equips)
            if !hand.is_empty() && equips.len() >= 2 {
                let mut combo = hand.to_vec();
                combo.push(equips.as_slice()[0]);
                push_unique(combo);
            }
            for cards in candidates {
                out.push(Action::UseActiveSkill {
                    skill_id: SkillId::Zhiheng,
                    cards,
                    targets: Vec::new(),
                    option: None,
                });
            }
        }
    }

    if seat_has_active_skill(state, seat, SkillId::Kurou)
        && !is_phase_once_used(state, seat, SkillId::Kurou)
    {
        let mut added = 0usize;
        for &c in state.zones.hand(seat) {
            if added >= 12 {
                break;
            }
            out.push(Action::UseActiveSkill {
                skill_id: SkillId::Kurou,
                cards: vec![c],
                targets: Vec::new(),
                option: None,
            });
            added += 1;
        }
        for slot in EquipSlot::ALL {
            if added >= 16 {
                break;
            }
            if let Some(c) = state.zones.equip(seat, slot) {
                out.push(Action::UseActiveSkill {
                    skill_id: SkillId::Kurou,
                    cards: vec![c],
                    targets: Vec::new(),
                    option: None,
                });
                added += 1;
            }
        }
    }

    fanjian_enumerate_actions(state, seat, out);
    guose_enumerate_actions(state, seat, out);
}

pub(crate) fn step_skill_action(
    state: &mut GameState,
    owner: Seat,
    skill_state: WuOffenseSkillState,
) -> bool {
    match skill_state {
        WuOffenseSkillState::FenweiSelectTargets {
            max_count,
            eligible,
            ..
        } => fenwei_step(state, owner, max_count, &eligible),
        WuOffenseSkillState::FanjianChoice { target, .. } => fanjian_step(state, target),
        WuOffenseSkillState::LiuliSelectTarget { eligible, .. } => {
            liuli_step_select_target(state, owner, &eligible)
        }
        WuOffenseSkillState::LiuliSelectDiscard { .. } => liuli_step_select_discard(state, owner),
    }
}

pub(crate) fn skill_action_prompt(
    state: &GameState,
    owner: Seat,
    skill_state: &WuOffenseSkillState,
) -> Option<PromptKind> {
    match skill_state {
        WuOffenseSkillState::FenweiSelectTargets {
            max_count,
            eligible,
            ..
        } => Some(fenwei_prompt(*max_count, eligible)),
        WuOffenseSkillState::FanjianChoice { .. } => Some(fanjian_prompt()),
        WuOffenseSkillState::LiuliSelectTarget { eligible, .. } => {
            Some(liuli_prompt_select_target(eligible))
        }
        WuOffenseSkillState::LiuliSelectDiscard { .. } => {
            Some(liuli_prompt_select_discard(state, owner))
        }
    }
}

pub(crate) fn skill_action_prompt_label(skill_state: &WuOffenseSkillState) -> Option<&'static str> {
    match skill_state {
        WuOffenseSkillState::FenweiSelectTargets { .. }
        | WuOffenseSkillState::LiuliSelectTarget { .. } => Some("SelectTargets"),
        WuOffenseSkillState::FanjianChoice { .. } => Some("ChooseOption"),
        WuOffenseSkillState::LiuliSelectDiscard { .. } => Some("SelectCards"),
    }
}

pub(crate) fn validate_skill_action(
    state: &GameState,
    owner: Seat,
    skill_state: &WuOffenseSkillState,
    action: &Action,
) -> Result<(), ActionError> {
    match skill_state {
        WuOffenseSkillState::FenweiSelectTargets {
            max_count,
            eligible,
            ..
        } => fenwei_validate(*max_count, eligible, action),
        WuOffenseSkillState::FanjianChoice { .. } => fanjian_validate(action),
        WuOffenseSkillState::LiuliSelectTarget { eligible, .. } => {
            liuli_validate_target(eligible, action)
        }
        WuOffenseSkillState::LiuliSelectDiscard { .. } => {
            liuli_validate_discard(state, owner, action)
        }
    }
}

pub(crate) fn apply_skill_action<S: EventSink>(
    state: &mut GameState,
    owner: Seat,
    skill_state: WuOffenseSkillState,
    action: Action,
    sink: &mut S,
) {
    match skill_state {
        WuOffenseSkillState::FenweiSelectTargets {
            trick_frame_idx, ..
        } => fenwei_apply(state, trick_frame_idx, action),
        WuOffenseSkillState::FanjianChoice { target, shown_card } => {
            fanjian_apply(state, target, shown_card, action, sink)
        }
        WuOffenseSkillState::LiuliSelectTarget {
            slash_frame_idx, ..
        } => liuli_apply_target(state, owner, slash_frame_idx, action),
        WuOffenseSkillState::LiuliSelectDiscard {
            slash_frame_idx,
            new_target,
        } => liuli_apply_discard(state, owner, slash_frame_idx, new_target, action),
    }
}

// =============================================================================
// 界甘宁: 【奋威】(`Fenwei`)
// =============================================================================

fn fenwei_execute_trigger(state: &mut GameState, seat: Seat, subject_frame_idx: Option<u8>) {
    let mut eligible = FixedVec::<Seat, 8>::new();
    if let Some(mt) = subject_multi_trick_frame(state, subject_frame_idx) {
        for &t in mt.targets.iter() {
            if state.players[t.index()].alive {
                let _ = eligible.try_push(t);
            }
        }
    }
    let max_count = (state.players[seat.index()].hp.max(0) as u8).min(eligible.len() as u8);
    if max_count >= 1 {
        mark_limited_skill_used(state, seat, SkillId::Fenwei);
        push_skill_action(
            state,
            SkillActionFrame::new(
                seat,
                SkillActionState::WuOffense(WuOffenseSkillState::FenweiSelectTargets {
                    trick_frame_idx: subject_frame_idx,
                    max_count,
                    eligible,
                }),
            ),
        );
    }
}

fn fenwei_step(
    state: &mut GameState,
    owner: Seat,
    max_count: u8,
    eligible: &FixedVec<Seat, 8>,
) -> bool {
    if !state.players[owner.index()].alive || eligible.is_empty() || max_count == 0 {
        state.stack.pop();
        return false;
    }
    state.open_decision(owner);
    true
}

fn fenwei_prompt(max_count: u8, eligible: &FixedVec<Seat, 8>) -> PromptKind {
    PromptKind::SelectTargets {
        min_count: 1,
        max_count,
        allow_pass: false,
        eligible_targets: eligible.as_slice().to_vec(),
        reason: SelectTargetsReason::CancelTarget,
    }
}

fn fenwei_validate(
    max_count: u8,
    eligible: &FixedVec<Seat, 8>,
    action: &Action,
) -> Result<(), ActionError> {
    match action {
        Action::Pass => Err(ActionError::PassNotAllowed),
        Action::ConfirmTargets { targets } => {
            let len = targets.len();
            let max = usize::from(max_count);
            if len < 1 || len > max {
                return Err(ActionError::InvalidTargetSelection(
                    "Fenwei target count out of range".into(),
                ));
            }
            for (i, &t) in targets.iter().enumerate() {
                if targets[..i].contains(&t) || !eligible.contains(&t) {
                    return Err(ActionError::InvalidTargetSelection(format!(
                        "invalid Fenwei target {t:?}"
                    )));
                }
            }
            Ok(())
        }
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

fn fenwei_apply(state: &mut GameState, trick_frame_idx: Option<u8>, action: Action) {
    state.stack.pop();
    if let Action::ConfirmTargets { targets: canceled } = action
        && let Some(mt) = subject_multi_trick_frame_mut(state, trick_frame_idx)
    {
        let mut remaining = FixedVec::<Seat, 8>::new();
        for &t in mt.targets.iter() {
            if !canceled.contains(&t) {
                remaining.push(t);
            }
        }
        mt.targets = remaining;
    }
}

// =============================================================================
// 界周瑜: 【反间】(`Fanjian`)
// =============================================================================

fn fanjian_validate_active(
    state: &GameState,
    actor: Seat,
    cards: &[CardId],
    targets: &[Seat],
    option: Option<u8>,
) -> Result<(), ActionError> {
    if !seat_has_active_skill(state, actor, SkillId::Fanjian)
        || is_phase_once_used(state, actor, SkillId::Fanjian)
    {
        return Err(ActionError::InvalidSkillChoice(SkillId::Fanjian));
    }
    if option.is_some() {
        return Err(ActionError::InvalidSkillChoice(SkillId::Fanjian));
    }
    if cards.len() != 1 {
        return Err(ActionError::CardCountOutOfRange {
            min: 1,
            max: 1,
            actual: cards.len() as u8,
        });
    }
    if state.zones.zone_of(cards[0]) != Zone::Hand(actor) {
        return Err(ActionError::InvalidCardSelection(format!(
            "Fanjian card {:?} must be in {actor:?}'s Hand",
            cards[0]
        )));
    }
    if targets.len() != 1 {
        return Err(ActionError::InvalidTargetSelection(format!(
            "Fanjian requires 1 target, got {}",
            targets.len()
        )));
    }
    let target = targets[0];
    if target == actor || !state.players[target.index()].alive {
        return Err(ActionError::InvalidTargetSelection(format!(
            "{target:?} is not a valid Fanjian target for {actor:?}"
        )));
    }
    Ok(())
}

fn fanjian_apply_active<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    cards: &[CardId],
    targets: &[Seat],
    sink: &mut S,
) -> bool {
    mark_phase_once_used(state, actor, SkillId::Fanjian);
    sink.emit(GameEvent::SkillTriggered {
        seat: actor,
        skill_id: SkillId::Fanjian,
        timing: Timing::PhasePlayStart,
    });
    let shown = cards[0];
    let target = targets[0];
    let def = card_def(shown);
    sink.emit(GameEvent::CardShown {
        seat: actor,
        card_id: shown,
        suit: def.suit,
        rank: def.rank,
    });
    // LIFO order: push SkillActionFrame(Fanjian) first (runs AFTER target receives `shown`),
    // then push Give move on top (runs first).
    push_skill_action(
        state,
        SkillActionFrame::new(
            actor,
            SkillActionState::WuOffense(WuOffenseSkillState::FanjianChoice {
                target,
                shown_card: shown,
            }),
        ),
    );
    push_move_cards(
        state,
        &[(shown, Zone::Hand(target), None)],
        MoveReason::Obtain,
        Some(actor),
    );
    true
}

fn fanjian_enumerate_actions(state: &GameState, seat: Seat, out: &mut Vec<Action>) {
    if !seat_has_active_skill(state, seat, SkillId::Fanjian)
        || is_phase_once_used(state, seat, SkillId::Fanjian)
    {
        return;
    }
    let mut added = 0usize;
    'fanjian: for &c in state.zones.hand(seat) {
        for &t in alive_seats_in_order(state, seat).iter() {
            if t == seat {
                continue;
            }
            out.push(Action::UseActiveSkill {
                skill_id: SkillId::Fanjian,
                cards: vec![c],
                targets: vec![t],
                option: None,
            });
            added += 1;
            if added >= 24 {
                break 'fanjian;
            }
        }
    }
}

fn fanjian_step(state: &mut GameState, target: Seat) -> bool {
    if !state.players[target.index()].alive {
        state.stack.pop();
        return false;
    }
    state.open_decision(target);
    true
}

fn fanjian_prompt() -> PromptKind {
    PromptKind::ChooseOption {
        reason: ChooseOptionReason::FanjianChoice,
        options: vec![
            PromptOption {
                index: 0,
                key: "show_and_discard_suit".into(),
            },
            PromptOption {
                index: 1,
                key: "lose_hp".into(),
            },
        ],
    }
}

fn fanjian_validate(action: &Action) -> Result<(), ActionError> {
    match action {
        Action::SelectOption { option_index } if *option_index < 2 => Ok(()),
        Action::SelectOption { option_index } => {
            Err(ActionError::InvalidOptionIndex(*option_index))
        }
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

fn fanjian_apply<S: EventSink>(
    state: &mut GameState,
    target: Seat,
    shown_card: CardId,
    action: Action,
    sink: &mut S,
) {
    state.stack.pop();
    if !state.players[target.index()].alive {
        return;
    }
    if let Action::SelectOption { option_index } = action {
        if option_index == 0 {
            let suit = card_def(shown_card).suit;
            // Show ALL hand cards of target (CardShown), then batch-discard all cards
            // of matching suit from Hand and EquipmentZone (NEVER JudgeZone).
            let mut to_discard = FixedVec::<(CardId, Zone, Option<CardKind>), 44>::new();
            for &c in state.zones.hand(target) {
                let d = card_def(c);
                sink.emit(GameEvent::CardShown {
                    seat: target,
                    card_id: c,
                    suit: d.suit,
                    rank: d.rank,
                });
                if d.suit == suit {
                    let _ = to_discard.try_push((c, Zone::DiscardPile, None));
                }
            }
            for slot in EquipSlot::ALL {
                if let Some(c) = state.zones.equip(target, slot)
                    && card_def(c).suit == suit
                {
                    let _ = to_discard.try_push((c, Zone::DiscardPile, None));
                }
            }
            if !to_discard.is_empty() {
                push_move_cards(
                    state,
                    to_discard.as_slice(),
                    MoveReason::Discard,
                    Some(target),
                );
            }
        } else {
            combat::push_lose_hp(state, target, 1);
        }
    }
}

// =============================================================================
// 界大乔: 【国色】(`Guose`)
// =============================================================================

#[inline]
fn is_guose_card(state: &GameState, seat: Seat, card_id: CardId, for_use: bool) -> bool {
    let zone_ok = match state.zones.zone_of(card_id) {
        Zone::Hand(s) => {
            s == seat && (!for_use || !state.players[seat.index()].hand_cards_banned_until_turn_end)
        }
        Zone::EquipmentZone(s, _) => s == seat,
        _ => false,
    };
    zone_ok && card_def(card_id).suit == Suit::Diamond
}

fn guose_collect_hint(state: &GameState, seat: Seat, hints: &mut Vec<UsableSkillHint>) {
    if !seat_has_active_skill(state, seat, SkillId::Guose)
        || is_phase_once_used(state, seat, SkillId::Guose)
    {
        return;
    }
    let mut any_use_diamond = None;
    let mut any_discard_diamond = false;
    for &c in state.zones.hand(seat) {
        if is_guose_card(state, seat, c, false) {
            any_discard_diamond = true;
        }
        if any_use_diamond.is_none() && is_guose_card(state, seat, c, true) {
            any_use_diamond = Some(c);
        }
    }
    for slot in EquipSlot::ALL {
        if let Some(c) = state.zones.equip(seat, slot)
            && is_guose_card(state, seat, c, false)
        {
            any_discard_diamond = true;
            if any_use_diamond.is_none() {
                any_use_diamond = Some(c);
            }
        }
    }
    let can_mode0 = any_use_diamond.is_some_and(|c| {
        let play = CardPlay::from_virtual(CardKind::Indulgence, &[c], Some(SkillId::Guose));
        alive_seats_in_order(state, seat)
            .iter()
            .copied()
            .any(|t| is_valid_card_target(state, seat, &play, t))
    });
    let can_mode1 = any_discard_diamond
        && alive_seats_in_order(state, seat)
            .iter()
            .copied()
            .any(|t| has_delayed_trick(state, t, CardKind::Indulgence));
    if can_mode0 || can_mode1 {
        hints.push(UsableSkillHint {
            skill_id: SkillId::Guose,
            source: SkillSource::General,
            equip_slot: None,
        });
    }
}

fn guose_validate_active(
    state: &GameState,
    actor: Seat,
    cards: &[CardId],
    targets: &[Seat],
    option: Option<u8>,
) -> Result<(), ActionError> {
    if !seat_has_active_skill(state, actor, SkillId::Guose)
        || is_phase_once_used(state, actor, SkillId::Guose)
    {
        return Err(ActionError::InvalidSkillChoice(SkillId::Guose));
    }
    let mode = option.unwrap_or(0);
    if mode > 1 {
        return Err(ActionError::InvalidOptionIndex(mode));
    }
    if cards.len() != 1 {
        return Err(ActionError::CardCountOutOfRange {
            min: 1,
            max: 1,
            actual: cards.len() as u8,
        });
    }
    if !is_guose_card(state, actor, cards[0], mode == 0) {
        return Err(ActionError::InvalidCardSelection(format!(
            "Guose requires a Diamond Hand or EquipmentZone card, got {:?}",
            cards[0]
        )));
    }
    if targets.len() != 1 {
        return Err(ActionError::InvalidTargetSelection(format!(
            "Guose requires 1 target, got {}",
            targets.len()
        )));
    }
    let target = targets[0];
    if mode == 0 {
        let play = CardPlay::from_virtual(CardKind::Indulgence, cards, Some(SkillId::Guose));
        if !is_valid_card_target(state, actor, &play, target) {
            return Err(ActionError::InvalidTargetSelection(format!(
                "{target:?} is not a valid Guose Indulgence target"
            )));
        }
    } else if !state.players[target.index()].alive
        || !has_delayed_trick(state, target, CardKind::Indulgence)
    {
        return Err(ActionError::InvalidTargetSelection(format!(
            "{target:?} has no Indulgence in JudgeZone for Guose Mode 1"
        )));
    }
    Ok(())
}

fn guose_apply_active<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    cards: &[CardId],
    targets: &[Seat],
    option: Option<u8>,
    sink: &mut S,
) -> bool {
    mark_phase_once_used(state, actor, SkillId::Guose);
    let mode = option.unwrap_or(0);
    let card = cards[0];
    let target = targets[0];
    if mode == 0 {
        sink.emit(GameEvent::SkillTriggered {
            seat: actor,
            skill_id: SkillId::Guose,
            timing: Timing::CardUsing,
        });
        // LIFO: push Draw(1) first (runs SECOND), then place virtual Indulgence (runs FIRST).
        state
            .stack
            .push(StackEntry::new(Frame::BasicEffect(BasicEffectFrame {
                actor,
                target: actor,
                kind: BasicEffectKind::Draw { count: 1 },
                cards: FixedVec::new(),
                card_play: CardPlay::default(),
                from_hand: false,
            })));
        let play = CardPlay::from_virtual(CardKind::Indulgence, &[card], Some(SkillId::Guose));
        judge::apply_play_phase_delayed_trick(state, actor, play, &[target], sink);
    } else {
        sink.emit(GameEvent::SkillTriggered {
            seat: actor,
            skill_id: SkillId::Guose,
            timing: Timing::PhasePlayStart,
        });
        let indulgence_card = state
            .zones
            .judge_zone(target)
            .iter()
            .find(|jc| jc.virtual_as == CardKind::Indulgence)
            .map(|jc| jc.card_id);
        // LIFO: 3rd = Draw(1), 2nd = discard target's Indulgence (unnullifiable), 1st = discard Diamond cost.
        state
            .stack
            .push(StackEntry::new(Frame::BasicEffect(BasicEffectFrame {
                actor,
                target: actor,
                kind: BasicEffectKind::Draw { count: 1 },
                cards: FixedVec::new(),
                card_play: CardPlay::default(),
                from_hand: false,
            })));
        if let Some(ind_id) = indulgence_card {
            push_move_cards(
                state,
                &[(ind_id, Zone::DiscardPile, None)],
                MoveReason::Discard,
                Some(actor),
            );
        }
        push_move_cards(
            state,
            &[(card, Zone::DiscardPile, None)],
            MoveReason::Discard,
            Some(actor),
        );
    }
    true
}

fn guose_enumerate_actions(state: &GameState, seat: Seat, out: &mut Vec<Action>) {
    if !seat_has_active_skill(state, seat, SkillId::Guose)
        || is_phase_once_used(state, seat, SkillId::Guose)
    {
        return;
    }
    let mut diamond_cards: Vec<CardId> = state
        .zones
        .hand(seat)
        .iter()
        .copied()
        .filter(|&c| is_guose_card(state, seat, c, false))
        .collect();
    for slot in EquipSlot::ALL {
        if let Some(c) = state.zones.equip(seat, slot)
            && is_guose_card(state, seat, c, false)
        {
            diamond_cards.push(c);
        }
    }
    let mut added = 0usize;
    // Mode 1 (discard Indulgence from any JudgeZone incl. self) first so AI/sim always sees it
    'guose_m1: for &c in &diamond_cards {
        for &t in alive_seats_in_order(state, seat).iter() {
            if has_delayed_trick(state, t, CardKind::Indulgence) {
                out.push(Action::UseActiveSkill {
                    skill_id: SkillId::Guose,
                    cards: vec![c],
                    targets: vec![t],
                    option: Some(1),
                });
                added += 1;
                if added >= 12 {
                    break 'guose_m1;
                }
            }
        }
    }
    // Mode 0 (use Diamond as Indulgence)
    'guose_m0: for &c in &diamond_cards {
        if !is_guose_card(state, seat, c, true) {
            continue;
        }
        let play = CardPlay::from_virtual(CardKind::Indulgence, &[c], Some(SkillId::Guose));
        for &t in alive_seats_in_order(state, seat).iter() {
            if is_valid_card_target(state, seat, &play, t) {
                out.push(Action::UseActiveSkill {
                    skill_id: SkillId::Guose,
                    cards: vec![c],
                    targets: vec![t],
                    option: Some(0),
                });
                added += 1;
                if added >= 24 {
                    break 'guose_m0;
                }
            }
        }
    }
}

// =============================================================================
// 界大乔: 【流离】(`Liuli`)
// =============================================================================

fn liuli_eligible_targets(state: &GameState, owner: Seat, slash: &SlashFrame) -> FixedVec<Seat, 8> {
    let mut out = FixedVec::new();
    for &t in alive_seats_in_order(state, owner).iter() {
        if t == owner || t == slash.user || slash.targets.contains(&t) {
            continue;
        }
        if !in_attack_range(state, owner, t) {
            continue;
        }
        if crate::engine::skills::is_card_target_immune(state, slash.user, &slash.card_play, t) {
            continue;
        }
        let _ = out.try_push(t);
    }
    out
}

fn liuli_execute_trigger(state: &mut GameState, seat: Seat, subject_frame_idx: Option<u8>) {
    if let Some(slash) = subject_slash_frame(state, subject_frame_idx) {
        let eligible = liuli_eligible_targets(state, seat, slash);
        if !eligible.is_empty() {
            push_skill_action(
                state,
                SkillActionFrame::new(
                    seat,
                    SkillActionState::WuOffense(WuOffenseSkillState::LiuliSelectTarget {
                        slash_frame_idx: subject_frame_idx,
                        eligible,
                    }),
                ),
            );
        }
    }
}

fn liuli_can_continue(state: &GameState, owner: Seat) -> bool {
    state.players[owner.index()].alive
        && seat_has_pickable_card(
            state,
            owner,
            owner,
            ZoneFilter::HAND_AND_EQUIP,
            MoveReason::Discard,
        )
}

fn liuli_step_select_target(
    state: &mut GameState,
    owner: Seat,
    eligible: &FixedVec<Seat, 8>,
) -> bool {
    if !liuli_can_continue(state, owner) || eligible.is_empty() {
        state.stack.pop();
        return false;
    }
    state.open_decision(owner);
    true
}

fn liuli_step_select_discard(state: &mut GameState, owner: Seat) -> bool {
    if !liuli_can_continue(state, owner) {
        state.stack.pop();
        return false;
    }
    state.open_decision(owner);
    true
}

fn liuli_prompt_select_target(eligible: &FixedVec<Seat, 8>) -> PromptKind {
    PromptKind::SelectTargets {
        min_count: 1,
        max_count: 1,
        allow_pass: true,
        eligible_targets: eligible.as_slice().to_vec(),
        reason: SelectTargetsReason::TransferTarget,
    }
}

fn liuli_prompt_select_discard(state: &GameState, owner: Seat) -> PromptKind {
    let mut selectable_cards = state.zones.hand(owner).to_vec();
    for slot in EquipSlot::ALL {
        if let Some(c) = state.zones.equip(owner, slot) {
            selectable_cards.push(c);
        }
    }
    PromptKind::SelectCards {
        min_count: 1,
        max_count: 1,
        allow_pass: true,
        selectable_cards,
        reason: SelectCardsReason::LiuliDiscard,
        is_combinatorial: false,
    }
}

fn liuli_validate_target(eligible: &FixedVec<Seat, 8>, action: &Action) -> Result<(), ActionError> {
    match action {
        Action::Pass => Ok(()),
        Action::ConfirmTargets { targets } => {
            if targets.len() != 1 {
                return Err(ActionError::InvalidTargetSelection(
                    "Liuli requires exactly 1 target".into(),
                ));
            }
            if !eligible.contains(&targets[0]) {
                return Err(ActionError::InvalidTargetSelection(format!(
                    "invalid Liuli target {:?}",
                    targets[0]
                )));
            }
            Ok(())
        }
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

fn liuli_validate_discard(
    state: &GameState,
    owner: Seat,
    action: &Action,
) -> Result<(), ActionError> {
    match action {
        Action::Pass => Ok(()),
        Action::ConfirmCards { cards } => {
            if cards.len() != 1 {
                return Err(ActionError::CardCountOutOfRange {
                    min: 1,
                    max: 1,
                    actual: cards.len() as u8,
                });
            }
            if !is_hand_or_equip(state, owner, cards[0]) {
                return Err(ActionError::InvalidCardSelection(format!(
                    "Liuli discard card {:?} must be in {owner:?}'s Hand or EquipmentZone",
                    cards[0]
                )));
            }
            Ok(())
        }
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

fn liuli_apply_target(
    state: &mut GameState,
    owner: Seat,
    slash_frame_idx: Option<u8>,
    action: Action,
) {
    match action {
        Action::ConfirmTargets { targets } => {
            replace_top_skill_action(
                state,
                SkillActionFrame::new(
                    owner,
                    SkillActionState::WuOffense(WuOffenseSkillState::LiuliSelectDiscard {
                        slash_frame_idx,
                        new_target: targets[0],
                    }),
                ),
            );
        }
        _ => {
            state.stack.pop();
        }
    }
}

fn liuli_apply_discard(
    state: &mut GameState,
    owner: Seat,
    slash_frame_idx: Option<u8>,
    new_target: Seat,
    action: Action,
) {
    state.stack.pop();
    if let Action::ConfirmCards { cards } = action {
        if let Some(slash) = subject_slash_frame_mut(state, slash_frame_idx) {
            let idx = usize::from(slash.target_idx);
            if idx < slash.targets.len() {
                slash.targets.as_mut_slice()[idx] = new_target;
                slash.target_transferred = true;
            }
        }
        push_move_cards(
            state,
            &[(cards[0], Zone::DiscardPile, None)],
            MoveReason::Discard,
            Some(owner),
        );
    }
}
