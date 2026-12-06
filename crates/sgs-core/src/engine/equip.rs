//! Equipment placement/replacement, 4 Armors & Horses (#26), and 11 Weapons (#27).

use crate::deck::card_def;
use crate::engine::combat::push_slash;
use crate::engine::judge::push_judge;
use crate::engine::movement::{push_draw_cards, push_move_cards};
use crate::engine::request_card::{CardRequest, push_request_card};
use crate::engine::{FrameReturn, deliver_return_to_parent};
use crate::events::{EventSink, GameEvent};
use crate::protocol::{
    ChooseOptionReason, ChooseZoneReason, PromptKind, PromptOption, RespondKind, SelectCardsReason,
};
use crate::skills::{SkillId, Timing};
use crate::state::{
    AxeFrame, AxeStage, BladeFrame, BladeStage, DoubleSwordsFrame, DoubleSwordsStage,
    EQUIP_SLOT_ALL_MASK, EightDiagramFrame, EightDiagramStage, Frame, GameState, IceSwordFrame,
    RequestCardKind, StackEntry,
};
use crate::types::{CardColor, CardId, CardKind, CardPlay, EquipSlot, MoveReason, Seat, Zone};

/// Returns the active weapon `CardKind` currently equipped by `seat`, or `None` if dead/unarmed.
pub fn active_weapon(state: &GameState, seat: Seat) -> Option<CardKind> {
    if !state.players[seat.index()].alive {
        return None;
    }
    state
        .zones
        .equip(seat, EquipSlot::Weapon)
        .map(|id| card_def(id).kind)
}

/// Returns `true` when `actor` has `Halberd` equipped and `play.cards` consumes all remaining
/// cards in `Hand` (the OL condition for `Halberd` adding +2 Slash target capacity).
pub(crate) fn halberd_active(state: &GameState, actor: Seat, play: &CardPlay) -> bool {
    if active_weapon(state, actor) != Some(CardKind::Halberd) || play.cards.is_empty() {
        return false;
    }
    let hand = state.zones.hand(actor);
    !hand.is_empty() && hand.iter().all(|c| play.cards.contains(c))
}

/// Pure uncached maximum number of targets `actor` may designate for a `Slash` `play`.
/// `Halberd` expands base targets to 3 when `play.cards` consumes all remaining cards in `Hand`;
/// `Tianyi` (won) stacks `+1` extra target on top.
pub(crate) fn slash_max_targets(state: &GameState, actor: Seat, play: &CardPlay) -> usize {
    let base = if halberd_active(state, actor, play) {
        3
    } else {
        1
    };
    base + usize::from(crate::engine::skills::slash_extra_targets(
        state, actor, play,
    ))
}

/// Returns the active armor `CardKind` currently protecting `seat`, or `None` when
/// `ignore_armor` is set, `seat` is dead, or no armor is equipped (falls back to virtual armor e.g. `Bazhen`).
pub fn active_armor(state: &GameState, seat: Seat, ignore_armor: bool) -> Option<CardKind> {
    if ignore_armor || !state.players[seat.index()].alive {
        return None;
    }
    state
        .zones
        .equip(seat, EquipSlot::Armor)
        .map(|id| card_def(id).kind)
        .or_else(|| crate::engine::skills::virtual_armor(state, seat, ignore_armor))
}

/// Returns the blocking armor `SkillId` when `target`'s active armor nullifies `slash_play`:
/// - `RenwangShield`: blocks any `Slash` with `CardColor::Black` (Red and Colorless pass through).
/// - `VineArmor`: blocks Normal `Slash` (`CardKind::Slash`) regardless of color (Fire/Thunder pass through).
///
/// Suppressed whenever `ignore_armor` is true.
pub fn armor_blocks_slash(
    state: &GameState,
    target: Seat,
    slash_play: &CardPlay,
    ignore_armor: bool,
) -> Option<SkillId> {
    match active_armor(state, target, ignore_armor) {
        Some(CardKind::RenwangShield) if slash_play.color == CardColor::Black => {
            Some(SkillId::RenwangShield)
        }
        Some(CardKind::VineArmor) if slash_play.kind == CardKind::Slash => Some(SkillId::VineArmor),
        _ => None,
    }
}

/// Returns the blocking armor `SkillId` when `target`'s active armor nullifies `trick_kind`:
/// - `VineArmor`: blocks `CardKind::SavageAssault` and `CardKind::ArcheryAttack`.
///
/// Suppressed whenever `ignore_armor` is true.
pub fn armor_blocks_trick(
    state: &GameState,
    target: Seat,
    trick_kind: CardKind,
    ignore_armor: bool,
) -> Option<SkillId> {
    match active_armor(state, target, ignore_armor) {
        Some(CardKind::VineArmor)
            if matches!(
                trick_kind,
                CardKind::SavageAssault | CardKind::ArcheryAttack
            ) =>
        {
            Some(SkillId::VineArmor)
        }
        _ => None,
    }
}

/// Map an equipment `CardKind` to its static `SkillId` (if any; horses have passive distance rules).
pub const fn equip_skill_id(kind: CardKind) -> Option<SkillId> {
    match kind {
        CardKind::ZhugeCrossbow => Some(SkillId::ZhugeCrossbow),
        CardKind::DoubleSwords => Some(SkillId::DoubleSwords),
        CardKind::QinggangSword => Some(SkillId::QinggangSword),
        CardKind::Blade => Some(SkillId::Blade),
        CardKind::Spear => Some(SkillId::Spear),
        CardKind::Axe => Some(SkillId::Axe),
        CardKind::Halberd => Some(SkillId::Halberd),
        CardKind::KylinBow => Some(SkillId::KylinBow),
        CardKind::IceSword => Some(SkillId::IceSword),
        CardKind::GudingBlade => Some(SkillId::GudingBlade),
        CardKind::Fan => Some(SkillId::Fan),
        CardKind::EightDiagram => Some(SkillId::EightDiagram),
        CardKind::RenwangShield => Some(SkillId::RenwangShield),
        CardKind::VineArmor => Some(SkillId::VineArmor),
        CardKind::SilverLion => Some(SkillId::SilverLion),
        _ => None,
    }
}

/// Map an equipment `SkillId` back to its `EquipSlot` for UI / protocol metadata.
pub const fn skill_equip_slot(skill_id: SkillId) -> Option<EquipSlot> {
    match skill_id {
        SkillId::ZhugeCrossbow
        | SkillId::DoubleSwords
        | SkillId::QinggangSword
        | SkillId::Blade
        | SkillId::Spear
        | SkillId::Axe
        | SkillId::Halberd
        | SkillId::KylinBow
        | SkillId::IceSword
        | SkillId::GudingBlade
        | SkillId::Fan => Some(EquipSlot::Weapon),
        SkillId::EightDiagram
        | SkillId::RenwangShield
        | SkillId::VineArmor
        | SkillId::SilverLion => Some(EquipSlot::Armor),
        _ => None,
    }
}

// =============================================================================
// Reusable Slash Request Helper (delegates to unified `RequestCardFrame`)
// =============================================================================

/// Push a unified `RequestCardFrame` requesting a `Slash` (`Use` / `Respond` / `Discard`).
#[cfg(feature = "test-hooks")]
pub fn push_respond_slash(
    state: &mut GameState,
    responder: Seat,
    respond_kind: RespondKind,
    source_seat: Option<Seat>,
    target_seat: Option<Seat>,
) {
    push_request_card(
        state,
        CardRequest {
            responder,
            card_kind: RequestCardKind::Slash,
            respond_kind,
            source_seat,
            target_seat,
            ignore_armor: false,
            auto_consume: true,
            allow_lord_chain: true,
        },
    );
}

/// Apply a validated equipment `UseCard` in `Phase::Play`:
/// moves any existing card in the target `EquipSlot` to `DiscardPile` and equips the new card
/// in one atomic `MoveCards` batch so `BeforeCardsMove` and `AfterCardsMove` observe the full transition.
pub(crate) fn apply_play_phase_equipment<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    card_id: CardId,
    sink: &mut S,
) {
    let kind = card_def(card_id).kind;
    let Some(slot) = kind.equip_slot() else {
        return;
    };
    sink.emit_with(|| GameEvent::CardUsed {
        seat: actor,
        kind,
        cards: vec![card_id],
        targets: vec![actor],
    });
    let mut moves: Vec<(CardId, Zone, Option<CardKind>)> = Vec::with_capacity(2);
    if let Some(old_equip) = state.zones.equip(actor, slot)
        && old_equip != card_id
    {
        moves.push((old_equip, Zone::DiscardPile, None));
    }
    moves.push((card_id, Zone::EquipmentZone(actor, slot), None));
    push_move_cards(state, &moves, MoveReason::Equip, Some(actor));
}

// =============================================================================
// EightDiagram (八卦阵) Optional Trigger & Virtual Jink Continuation Frame
// =============================================================================

/// Push a reusable `EightDiagramFrame` onto the continuation stack whenever `seat`
/// needs to `Use` (e.g. Slash) or `Respond` (e.g. ArcheryAttack) a `Jink`.
///
/// The caller must already have verified `active_armor(state, seat, ignore_armor) == Some(CardKind::EightDiagram)`.
pub fn push_eight_diagram(state: &mut GameState, seat: Seat, respond_kind: RespondKind) {
    state
        .stack
        .push(StackEntry::new(Frame::EightDiagram(EightDiagramFrame {
            seat,
            respond_kind,
            stage: EightDiagramStage::AskTrigger,
            judge_result: None,
        })));
}

/// Advance the top `EightDiagramFrame`. Returns `true` when awaiting `ChooseTriggerSkill(EightDiagram)`.
pub(crate) fn step_eight_diagram<S: EventSink>(state: &mut GameState, sink: &mut S) -> bool {
    let Some(&top) = state.stack.last() else {
        return false;
    };
    let Frame::EightDiagram(frame) = top.frame else {
        return false;
    };

    match frame.stage {
        EightDiagramStage::AskTrigger => {
            if !state.players[frame.seat.index()].alive {
                state.stack.pop();
                deliver_return_to_parent(state, FrameReturn::EightDiagram(false), sink);
                return false;
            }
            state.open_decision(frame.seat);
            true
        }
        EightDiagramStage::Resolve => {
            let succeeded = frame
                .judge_result
                .is_some_and(|r| r.suit.color() == CardColor::Red);
            let seat = frame.seat;
            let respond_kind = frame.respond_kind;
            if succeeded {
                match respond_kind {
                    RespondKind::Use => {
                        sink.emit_with(|| GameEvent::CardUsed {
                            seat,
                            kind: CardKind::Jink,
                            cards: Vec::new(),
                            targets: Vec::new(),
                        });
                    }
                    RespondKind::Respond | RespondKind::Discard => {
                        sink.emit_with(|| GameEvent::CardResponded {
                            seat,
                            kind: CardKind::Jink,
                            cards: Vec::new(),
                        });
                    }
                }
            }
            state.stack.pop();
            deliver_return_to_parent(state, FrameReturn::EightDiagram(succeeded), sink);
            if succeeded {
                let timing = match respond_kind {
                    RespondKind::Use => Timing::CardUsing,
                    RespondKind::Respond | RespondKind::Discard => Timing::CardResponded,
                };
                let play = CardPlay::from_virtual(CardKind::Jink, &[], Some(SkillId::EightDiagram));
                state.stack.push(StackEntry::new(Frame::BasicEffect(
                    crate::state::BasicEffectFrame {
                        actor: seat,
                        target: seat,
                        kind: crate::state::BasicEffectKind::CleanupOnly,
                        cards: crate::types::FixedVec::new(),
                        card_play: play,
                        from_hand: false,
                    },
                )));
                let effect_idx = state.stack.len().checked_sub(1).map(|i| i as u8);
                crate::engine::push_trigger_window_for(
                    state,
                    timing,
                    state.active_turn_seat,
                    None,
                    effect_idx,
                );
            }
            false
        }
    }
}

/// Apply `Action::Pass` or `Action::TriggerSkill(EightDiagram)` to the awaiting `EightDiagramFrame`.
pub(crate) fn apply_eight_diagram_choice<S: EventSink>(
    state: &mut GameState,
    chosen: Option<SkillId>,
    sink: &mut S,
) {
    let Some(&top) = state.stack.last() else {
        return;
    };
    let Frame::EightDiagram(mut frame) = top.frame else {
        return;
    };

    match chosen {
        Some(SkillId::EightDiagram) => {
            sink.emit(GameEvent::SkillTriggered {
                seat: frame.seat,
                skill_id: SkillId::EightDiagram,
                timing: Timing::CardUsing,
            });
            frame.stage = EightDiagramStage::Resolve;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::EightDiagram(frame);
            }
            push_judge(state, frame.seat);
        }
        _ => {
            state.stack.pop();
            deliver_return_to_parent(state, FrameReturn::EightDiagram(false), sink);
        }
    }
}

// =============================================================================
// DoubleSwords (雌雄双股剑) Opposite-Gender Choice Continuation Frame
// =============================================================================

pub(crate) fn push_double_swords(state: &mut GameState, attacker: Seat, target: Seat) {
    state
        .stack
        .push(StackEntry::new(Frame::DoubleSwords(DoubleSwordsFrame {
            attacker,
            target,
            stage: DoubleSwordsStage::ChooseOption,
        })));
}

pub(crate) fn step_double_swords<S: EventSink>(state: &mut GameState, sink: &mut S) -> bool {
    let Some(&top) = state.stack.last() else {
        return false;
    };
    let Frame::DoubleSwords(frame) = top.frame else {
        return false;
    };

    if !state.players[frame.attacker.index()].alive || !state.players[frame.target.index()].alive {
        state.stack.pop();
        return false;
    }

    match frame.stage {
        DoubleSwordsStage::ChooseOption => {
            if state.zones.hand(frame.target).is_empty() {
                state.stack.pop();
                push_draw_cards(state, frame.attacker, 1, sink);
                return false;
            }
            state.open_decision(frame.target);
            true
        }
        DoubleSwordsStage::SelectDiscard => {
            if state.zones.hand(frame.target).is_empty() {
                state.stack.pop();
                push_draw_cards(state, frame.attacker, 1, sink);
                return false;
            }
            state.open_decision(frame.target);
            true
        }
    }
}

pub(crate) fn double_swords_prompt(state: &GameState, frame: &DoubleSwordsFrame) -> PromptKind {
    match frame.stage {
        DoubleSwordsStage::ChooseOption => PromptKind::ChooseOption {
            reason: ChooseOptionReason::DoubleSwordsChoice,
            options: vec![
                PromptOption {
                    index: 0,
                    key: "discard_hand_card".to_owned(),
                },
                PromptOption {
                    index: 1,
                    key: "attacker_draw_card".to_owned(),
                },
            ],
        },
        DoubleSwordsStage::SelectDiscard => PromptKind::SelectCards {
            min_count: 1,
            max_count: 1,
            allow_pass: false,
            selectable_cards: state.zones.hand(frame.target).to_vec(),
            reason: SelectCardsReason::DoubleSwordsDiscard,
            is_combinatorial: false,
        },
    }
}

pub(crate) fn double_swords_prompt_label(frame: &DoubleSwordsFrame) -> &'static str {
    match frame.stage {
        DoubleSwordsStage::ChooseOption => "ChooseOption",
        DoubleSwordsStage::SelectDiscard => "SelectCards",
    }
}

pub(crate) fn apply_double_swords_choice<S: EventSink>(
    state: &mut GameState,
    option_index: u8,
    sink: &mut S,
) {
    let Some(&top) = state.stack.last() else {
        return;
    };
    let Frame::DoubleSwords(mut frame) = top.frame else {
        return;
    };
    match option_index {
        0 => {
            frame.stage = DoubleSwordsStage::SelectDiscard;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::DoubleSwords(frame);
            }
        }
        _ => {
            state.stack.pop();
            push_draw_cards(state, frame.attacker, 1, sink);
        }
    }
}

pub(crate) fn apply_double_swords_discard(state: &mut GameState, target: Seat, card_id: CardId) {
    state.stack.pop();
    push_move_cards(
        state,
        &[(card_id, Zone::DiscardPile, None)],
        MoveReason::Discard,
        Some(target),
    );
}

// =============================================================================
// Blade (青龙偃月刀) & Axe (贯石斧) Slash-Offset Continuation Frames
// =============================================================================

pub(crate) fn seat_has_slash_in_hand(state: &GameState, seat: Seat) -> bool {
    state
        .zones
        .hand(seat)
        .iter()
        .any(|&c| card_def(c).kind.is_slash())
}

/// Cards `seat` may discard for `Axe` (all Hand cards + all EquipmentZone cards EXCEPT the Weapon itself).
pub(crate) fn axe_eligible_cards(state: &GameState, seat: Seat) -> Vec<CardId> {
    let mut cards: Vec<CardId> = state.zones.hand(seat).to_vec();
    for slot in [
        EquipSlot::Armor,
        EquipSlot::OffensiveHorse,
        EquipSlot::DefensiveHorse,
    ] {
        if let Some(c) = state.zones.equip(seat, slot) {
            cards.push(c);
        }
    }
    cards
}

pub(crate) fn push_blade(state: &mut GameState, user: Seat, target: Seat) {
    state.stack.push(StackEntry::new(Frame::Blade(BladeFrame {
        user,
        target,
        stage: BladeStage::AskTrigger,
    })));
}

pub(crate) fn step_blade(state: &mut GameState) -> bool {
    let Some(&top) = state.stack.last() else {
        return false;
    };
    let Frame::Blade(frame) = top.frame else {
        return false;
    };
    if !state.players[frame.user.index()].alive
        || !state.players[frame.target.index()].alive
        || !seat_has_slash_in_hand(state, frame.user)
    {
        state.stack.pop();
        return false;
    }

    match frame.stage {
        BladeStage::AskTrigger => {
            state.open_decision(frame.user);
            true
        }
        BladeStage::SelectSlash => {
            push_request_card(
                state,
                CardRequest {
                    responder: frame.user,
                    card_kind: RequestCardKind::Slash,
                    respond_kind: RespondKind::Use,
                    source_seat: Some(frame.user),
                    target_seat: Some(frame.target),
                    ignore_armor: false,
                    auto_consume: false,
                    allow_lord_chain: true,
                },
            );
            false
        }
    }
}

pub(crate) fn blade_prompt() -> PromptKind {
    PromptKind::ChooseTriggerSkill {
        timing: Timing::CardUsing,
        options: vec![crate::engine::triggers::trigger_skill_option(
            SkillId::Blade,
        )],
    }
}

pub(crate) fn apply_blade_trigger_choice<S: EventSink>(
    state: &mut GameState,
    chosen: Option<SkillId>,
    sink: &mut S,
) {
    let Some(&top) = state.stack.last() else {
        return;
    };
    let Frame::Blade(mut frame) = top.frame else {
        return;
    };
    match chosen {
        Some(SkillId::Blade) => {
            sink.emit(GameEvent::SkillTriggered {
                seat: frame.user,
                skill_id: SkillId::Blade,
                timing: Timing::CardUsing,
            });
            frame.stage = BladeStage::SelectSlash;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Blade(frame);
            }
        }
        _ => {
            state.stack.pop();
        }
    }
}

/// Handle a `RequestCard` (`Slash`) return delivered to an awaiting `BladeFrame` (preserves `skill_id`!).
pub(crate) fn on_blade_card_response<S: EventSink>(
    state: &mut GameState,
    parent_idx: usize,
    response: Option<CardPlay>,
    sink: &mut S,
) {
    let Some(&entry) = state.stack.as_slice().get(parent_idx) else {
        return;
    };
    let Frame::Blade(frame) = entry.frame else {
        return;
    };
    if parent_idx + 1 == state.stack.len() {
        state.stack.pop();
    } else {
        state.stack.as_mut_slice()[parent_idx].interrupted = true;
    }
    if let Some(play) = response {
        // Follow-up Slash: does NOT consume PlayPhase slash quota and `is_followup = true`
        // guarantees it NEVER inherits prior Alcohol drunk bonus!
        push_slash(
            state,
            frame.user,
            play,
            &[frame.target],
            true,
            false,
            1,
            sink,
        );
    }
}

pub(crate) fn push_axe(state: &mut GameState, user: Seat, target: Seat) {
    state.stack.push(StackEntry::new(Frame::Axe(AxeFrame {
        user,
        target,
        stage: AxeStage::AskTrigger,
    })));
}

pub(crate) fn step_axe(state: &mut GameState) -> bool {
    let Some(&top) = state.stack.last() else {
        return false;
    };
    let Frame::Axe(frame) = top.frame else {
        return false;
    };
    if !state.players[frame.user.index()].alive
        || !state.players[frame.target.index()].alive
        || axe_eligible_cards(state, frame.user).len() < 2
    {
        state.stack.pop();
        return false;
    }

    match frame.stage {
        AxeStage::AskTrigger | AxeStage::SelectDiscard => {
            state.open_decision(frame.user);
            true
        }
    }
}

pub(crate) fn axe_prompt(state: &GameState, frame: &AxeFrame) -> PromptKind {
    match frame.stage {
        AxeStage::AskTrigger => PromptKind::ChooseTriggerSkill {
            timing: Timing::CardUsing,
            options: vec![crate::engine::triggers::trigger_skill_option(SkillId::Axe)],
        },
        AxeStage::SelectDiscard => {
            let selectable_cards = axe_eligible_cards(state, frame.user);
            let is_combinatorial = selectable_cards.len() >= 6;
            PromptKind::SelectCards {
                min_count: 2,
                max_count: 2,
                allow_pass: true,
                selectable_cards,
                reason: SelectCardsReason::AxeForceHit,
                is_combinatorial,
            }
        }
    }
}

pub(crate) fn axe_prompt_label(frame: &AxeFrame) -> &'static str {
    match frame.stage {
        AxeStage::AskTrigger => "ChooseTriggerSkill",
        AxeStage::SelectDiscard => "SelectCards",
    }
}

#[inline]
pub(crate) fn is_axe_card_eligible(state: &GameState, seat: Seat, card_id: CardId) -> bool {
    match state.zones.zone_of(card_id) {
        Zone::Hand(s) => s == seat,
        Zone::EquipmentZone(s, slot) => s == seat && slot != EquipSlot::Weapon,
        _ => false,
    }
}

pub(crate) fn eight_diagram_prompt() -> PromptKind {
    PromptKind::ChooseTriggerSkill {
        timing: Timing::CardUsing,
        options: vec![crate::engine::triggers::trigger_skill_option(
            SkillId::EightDiagram,
        )],
    }
}

pub(crate) fn apply_axe_trigger_choice<S: EventSink>(
    state: &mut GameState,
    chosen: Option<SkillId>,
    sink: &mut S,
) {
    let Some(&top) = state.stack.last() else {
        return;
    };
    let Frame::Axe(mut frame) = top.frame else {
        return;
    };
    match chosen {
        Some(SkillId::Axe) => {
            sink.emit(GameEvent::SkillTriggered {
                seat: frame.user,
                skill_id: SkillId::Axe,
                timing: Timing::CardUsing,
            });
            frame.stage = AxeStage::SelectDiscard;
            if let Some(slot) = state.stack.last_mut() {
                slot.frame = Frame::Axe(frame);
            }
        }
        _ => {
            state.stack.pop();
        }
    }
}

pub(crate) fn apply_axe_discard<S: EventSink>(
    state: &mut GameState,
    user: Seat,
    cards: Option<Vec<CardId>>,
    sink: &mut S,
) {
    let Some(entry) = state.stack.pop() else {
        return;
    };
    let Frame::Axe(_) = entry.frame else {
        return;
    };
    let Some(discard_cards) = cards else {
        return;
    };
    if discard_cards.len() != 2 {
        return;
    }
    // Deliver forced-hit outcome directly to the immediate owning SlashFrame.
    deliver_return_to_parent(state, FrameReturn::AxeForcedHit, sink);
    let moves: Vec<(CardId, Zone, Option<CardKind>)> = discard_cards
        .into_iter()
        .map(|c| (c, Zone::DiscardPile, None))
        .collect();
    push_move_cards(state, &moves, MoveReason::Discard, Some(user));
}

// =============================================================================
// KylinBow (麒麟弓) & IceSword (寒冰剑) Helpers & Continuation Frame
// =============================================================================

pub(crate) fn seat_has_discardable_horse(state: &GameState, chooser: Seat, target: Seat) -> bool {
    [EquipSlot::OffensiveHorse, EquipSlot::DefensiveHorse]
        .iter()
        .any(|&slot| {
            state.zones.equip(target, slot).is_some()
                && !crate::engine::skills::equip_protected_from_other_discard(
                    state, chooser, target, slot,
                )
        })
}

pub(crate) fn seat_has_hand_or_equip(state: &GameState, seat: Seat) -> bool {
    !state.zones.hand(seat).is_empty()
        || EquipSlot::ALL
            .iter()
            .any(|&slot| state.zones.equip(seat, slot).is_some())
}

pub(crate) fn seat_has_discardable_hand_or_equip(
    state: &GameState,
    chooser: Seat,
    target: Seat,
) -> bool {
    !state.zones.hand(target).is_empty()
        || EquipSlot::ALL.iter().any(|&slot| {
            state.zones.equip(target, slot).is_some()
                && !crate::engine::skills::equip_protected_from_other_discard(
                    state, chooser, target, slot,
                )
        })
}

pub(crate) fn push_ice_sword(state: &mut GameState, chooser: Seat, target: Seat) {
    state
        .stack
        .push(StackEntry::new(Frame::IceSword(IceSwordFrame {
            chooser,
            target,
            remaining_discards: 2,
        })));
}

pub(crate) fn step_ice_sword(state: &mut GameState) {
    let Some(&top) = state.stack.last() else {
        return;
    };
    let Frame::IceSword(mut frame) = top.frame else {
        return;
    };

    if frame.remaining_discards == 0
        || !state.players[frame.chooser.index()].alive
        || !state.players[frame.target.index()].alive
        || !seat_has_discardable_hand_or_equip(state, frame.chooser, frame.target)
    {
        state.stack.pop();
        return;
    }

    frame.remaining_discards -= 1;
    let chooser = frame.chooser;
    let target = frame.target;
    if let Some(slot) = state.stack.last_mut() {
        slot.frame = Frame::IceSword(frame);
    }
    crate::engine::push_choose_zone_card(
        state,
        crate::engine::ChooseZoneRequest {
            chooser,
            target,
            allow_hand: true,
            allow_equip: true,
            allow_judge: false,
            equip_slot_mask: EQUIP_SLOT_ALL_MASK,
            reason: ChooseZoneReason::IceSword,
            destination: Zone::DiscardPile,
            move_reason: MoveReason::Discard,
        },
    );
}
