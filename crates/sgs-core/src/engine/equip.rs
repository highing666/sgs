//! Equipment placement/replacement, 4 Armors & Horses (#26), and 11 Weapons (#27).

use crate::deck::card_def;
use crate::engine::judge::push_judge;
use crate::engine::movement::push_move_cards;
use crate::events::{EventSink, GameEvent};
use crate::protocol::{ActionError, PlayableCardHint, RespondKind};
use crate::skills::{SkillBucket, SkillId, Timing};
use crate::state::{
    EightDiagramFrame, EightDiagramStage, Frame, GameState, MultiTrickStage, PendingDecision,
    PendingDecisionKind, SlashStage, StackEntry,
};
use crate::types::{
    CardColor, CardId, CardKind, CardPlay, EquipSlot, FixedVec, MoveReason, Seat, Zone,
};

/// Returns the active armor `CardKind` currently protecting `seat`, or `None` when
/// `ignore_armor` is set, `seat` is dead, or no armor is equipped.
pub fn active_armor(state: &GameState, seat: Seat, ignore_armor: bool) -> Option<CardKind> {
    if ignore_armor || !state.players[seat.index()].alive {
        return None;
    }
    state
        .zones
        .equip(seat, EquipSlot::Armor)
        .map(|id| card_def(id).kind)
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

/// Pure uncached computation of playable equipment cards for `seat` during `Phase::Play`.
pub(crate) fn compute_playable_equipment_cards(
    state: &GameState,
    seat: Seat,
) -> Vec<PlayableCardHint> {
    let mut hints = Vec::new();
    if !state.players[seat.index()].alive {
        return hints;
    }
    for &card_id in state.zones.hand(seat) {
        if card_def(card_id).kind.equip_slot().is_some() {
            hints.push(PlayableCardHint {
                card_id,
                min_targets: 0,
                max_targets: 0,
                valid_targets: Vec::new(),
                secondary_targets: Vec::new(),
                can_recast: false,
            });
        }
    }
    hints
}

/// Validate an equipment card used in `Phase::Play`.
pub(crate) fn validate_play_phase_equipment(
    _state: &GameState,
    actor: Seat,
    card_id: CardId,
    targets: &[Seat],
) -> Result<(), ActionError> {
    let def = card_def(card_id);
    if def.kind.equip_slot().is_none() {
        return Err(ActionError::InvalidCardSelection(format!(
            "card {:?} is not an equipment card",
            def.kind
        )));
    }
    if !(targets.is_empty() || targets == [actor]) {
        return Err(ActionError::InvalidTargetSelection(
            "Equipment in PlayPhase only targets self".into(),
        ));
    }
    Ok(())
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
    sink.emit(GameEvent::CardUsed {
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
                deliver_eight_diagram_outcome(state, false);
                return false;
            }
            let mut options = FixedVec::new();
            options.push(SkillId::EightDiagram);
            let prompt_id = state.alloc_prompt_id();
            state.pending = PendingDecision {
                prompt_id,
                seat: frame.seat,
                kind: PendingDecisionKind::ChooseTriggerSkill {
                    timing: Timing::CardUsing,
                    bucket: SkillBucket::Equipment,
                    options,
                },
            };
            true
        }
        EightDiagramStage::Resolve => {
            let succeeded = frame
                .judge_result
                .is_some_and(|r| r.suit.color() == CardColor::Red);
            if succeeded {
                match frame.respond_kind {
                    RespondKind::Use => {
                        sink.emit(GameEvent::CardUsed {
                            seat: frame.seat,
                            kind: CardKind::Jink,
                            cards: Vec::new(),
                            targets: Vec::new(),
                        });
                    }
                    RespondKind::Respond | RespondKind::Discard => {
                        sink.emit(GameEvent::CardResponded {
                            seat: frame.seat,
                            kind: CardKind::Jink,
                            cards: Vec::new(),
                        });
                    }
                }
            }
            state.stack.pop();
            deliver_eight_diagram_outcome(state, succeeded);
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
            deliver_eight_diagram_outcome(state, false);
        }
    }
}

fn deliver_eight_diagram_outcome(state: &mut GameState, succeeded: bool) {
    state.last_eight_diagram_succeeded = Some(succeeded);
    if !succeeded {
        return;
    }
    for entry in state.stack.iter_mut().rev() {
        if entry.interrupted {
            continue;
        }
        match &mut entry.frame {
            Frame::Slash(slash) => {
                slash.jinks_used = slash.jinks_used.saturating_add(1);
                slash.eight_diagram_checked = false;
                if slash.jinks_used >= slash.jink_required {
                    slash.dodged = true;
                    slash.stage = SlashStage::AfterJink;
                }
                return;
            }
            Frame::MultiTrick(mt) => {
                mt.target_idx = mt.target_idx.saturating_add(1);
                mt.stage = MultiTrickStage::TargetConfirmed;
                return;
            }
            _ => {}
        }
    }
}
