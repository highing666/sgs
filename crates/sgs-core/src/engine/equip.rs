//! Equipment placement/replacement, 4 Armors & Horses (#26), and 11 Weapons (#27).

use crate::deck::card_def;
use crate::engine::combat::push_slash;
use crate::engine::judge::push_judge;
use crate::engine::movement::{push_draw_cards, push_move_cards};
use crate::events::{EventSink, GameEvent};
use crate::protocol::{
    ActionError, ChooseZoneReason, PlayableCardHint, RespondKind, SkillSource, UsableSkillHint,
};
use crate::queries::{alive_seats_in_order, can_use_slash_in_play_phase, is_valid_card_target};
use crate::skills::{SkillBucket, SkillId, Timing};
use crate::state::{
    AxeFrame, AxeStage, BasicEffectFrame, BasicEffectKind, BladeFrame, BladeStage,
    DoubleSwordsFrame, DoubleSwordsStage, EQUIP_SLOT_ALL_MASK, EightDiagramFrame,
    EightDiagramStage, Frame, GameState, IceSwordFrame, MultiTrickStage, PendingDecision,
    PendingDecisionKind, RespondSlashFrame, SlashStage, StackEntry,
};
use crate::types::{
    CardColor, CardId, CardKind, CardPlay, EquipSlot, FixedVec, MoveReason, Seat, Zone,
};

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

/// Pure uncached maximum number of targets `actor` may designate for a `Slash` backed by `cards`.
/// `Halberd` expands max targets to 3 when `cards` consumes all remaining cards in `actor`'s `Hand`.
pub(crate) fn slash_max_targets(state: &GameState, actor: Seat, cards: &[CardId]) -> usize {
    if active_weapon(state, actor) == Some(CardKind::Halberd) && !cards.is_empty() {
        let hand = state.zones.hand(actor);
        if !hand.is_empty() && hand.iter().all(|c| cards.contains(c)) {
            return 3;
        }
    }
    1
}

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

/// Pure uncached computation of usable equipment active/conversion skills in `Phase::Play`
/// (e.g. Spear: convert 2 Hand cards into a virtual Normal Slash).
pub(crate) fn compute_usable_equipment_skills(
    state: &GameState,
    seat: Seat,
) -> Vec<UsableSkillHint> {
    let mut hints = Vec::new();
    if can_use_spear_in_play_phase(state, seat) {
        hints.push(UsableSkillHint {
            skill_id: SkillId::Spear,
            source: SkillSource::Equipment,
            equip_slot: Some(EquipSlot::Weapon),
        });
    }
    hints
}

/// Pure uncached check whether `seat` can currently activate `Spear` in `Phase::Play`.
pub(crate) fn can_use_spear_in_play_phase(state: &GameState, seat: Seat) -> bool {
    if active_weapon(state, seat) != Some(CardKind::Spear)
        || !can_use_slash_in_play_phase(state, seat)
        || state.zones.hand(seat).len() < 2
    {
        return false;
    }
    let dummy_slash = CardPlay::from_virtual(CardKind::Slash, &[], Some(SkillId::Spear));
    alive_seats_in_order(state, seat)
        .iter()
        .any(|&t| is_valid_card_target(state, seat, &dummy_slash, t))
}

/// Validate `Spear` 2-hand-card conversion to Normal Slash in `Phase::Play`.
pub(crate) fn validate_spear_play_phase(
    state: &GameState,
    actor: Seat,
    cards: &[CardId],
    targets: &[Seat],
    as_card: Option<CardKind>,
) -> Result<(), ActionError> {
    if active_weapon(state, actor) != Some(CardKind::Spear) {
        return Err(ActionError::InvalidSkillChoice(SkillId::Spear));
    }
    if !can_use_slash_in_play_phase(state, actor) {
        return Err(ActionError::InvalidCardSelection(
            "play-phase slash limit already reached".into(),
        ));
    }
    if let Some(k) = as_card
        && k != CardKind::Slash
    {
        return Err(ActionError::InvalidCardSelection(format!(
            "Spear only converts into Normal Slash, got {k:?}"
        )));
    }
    validate_spear_hand_pair(state, actor, cards)?;
    if targets.len() != 1 {
        return Err(ActionError::InvalidTargetSelection(
            "Spear Slash requires exactly 1 target".into(),
        ));
    }
    let play = CardPlay::from_virtual(CardKind::Slash, cards, Some(SkillId::Spear));
    if !is_valid_card_target(state, actor, &play, targets[0]) {
        return Err(ActionError::InvalidTargetSelection(format!(
            "{:?} is not a valid Spear Slash target for {actor:?}",
            targets[0]
        )));
    }
    Ok(())
}

/// Validate exactly 2 distinct Hand cards belonging to `actor` for `Spear` conversion.
pub(crate) fn validate_spear_hand_pair(
    state: &GameState,
    actor: Seat,
    cards: &[CardId],
) -> Result<(), ActionError> {
    if cards.len() != 2 {
        return Err(ActionError::CardCountOutOfRange {
            min: 2,
            max: 2,
            actual: cards.len() as u8,
        });
    }
    if cards[0] == cards[1] {
        return Err(ActionError::DuplicateCard(cards[0]));
    }
    for &c in cards {
        if state.zones.zone_of(c) != Zone::Hand(actor) {
            return Err(ActionError::InvalidCardSelection(format!(
                "Spear requires Hand cards; {c:?} is not in {actor:?}'s hand"
            )));
        }
    }
    Ok(())
}

/// Apply validated `Spear` virtual Normal Slash in `Phase::Play`.
pub(crate) fn apply_spear_play_phase<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    cards: Vec<CardId>,
    targets: Vec<Seat>,
    sink: &mut S,
) {
    state.players[actor.index()].slash_used_in_play = state.players[actor.index()]
        .slash_used_in_play
        .saturating_add(1);
    sink.emit(GameEvent::SkillTriggered {
        seat: actor,
        skill_id: SkillId::Spear,
        timing: Timing::CardUsing,
    });
    let play = CardPlay::from_virtual(CardKind::Slash, &cards, Some(SkillId::Spear));
    push_slash(state, actor, play, &targets, false, false, 1, sink);
}

// =============================================================================
// Reusable RespondSlash Frame (supports physical Slash + Spear Use/Respond)
// =============================================================================

/// Push a reusable `RespondSlashFrame` onto the continuation stack requesting a `Slash`
/// (`RespondKind::Use` e.g. Collateral, `RespondKind::Respond` e.g. Duel/SavageAssault, or `Discard`).
/// Stores the resulting `Option<CardPlay>` in `state.last_slash_response`.
pub fn push_respond_slash(
    state: &mut GameState,
    responder: Seat,
    respond_kind: RespondKind,
    source_seat: Option<Seat>,
    target_seat: Option<Seat>,
) {
    state
        .stack
        .push(StackEntry::new(Frame::RespondSlash(RespondSlashFrame {
            responder,
            respond_kind,
            source_seat,
            target_seat,
        })));
}

pub(crate) fn step_respond_slash(state: &mut GameState) -> bool {
    let Some(&top) = state.stack.last() else {
        return false;
    };
    let Frame::RespondSlash(frame) = top.frame else {
        return false;
    };
    if !state.players[frame.responder.index()].alive {
        state.stack.pop();
        state.last_slash_response = None;
        return false;
    }
    let prompt_id = state.alloc_prompt_id();
    state.pending = PendingDecision {
        prompt_id,
        seat: frame.responder,
        kind: PendingDecisionKind::RespondSlash {
            respond_kind: frame.respond_kind,
            source_seat: frame.source_seat,
            target_seat: frame.target_seat,
        },
    };
    true
}

pub(crate) fn apply_respond_slash<S: EventSink>(
    state: &mut GameState,
    responder: Seat,
    cards: Option<Vec<CardId>>,
    skill_id: Option<SkillId>,
    sink: &mut S,
) {
    let Some(entry) = state.stack.pop() else {
        return;
    };
    let Frame::RespondSlash(frame) = entry.frame else {
        return;
    };

    let Some(submitted_cards) = cards else {
        state.last_slash_response = None;
        return;
    };

    let play = if skill_id == Some(SkillId::Spear) {
        sink.emit(GameEvent::SkillTriggered {
            seat: responder,
            skill_id: SkillId::Spear,
            timing: Timing::CardUsing,
        });
        CardPlay::from_virtual(CardKind::Slash, &submitted_cards, Some(SkillId::Spear))
    } else {
        CardPlay::from_physical(submitted_cards[0])
    };

    match frame.respond_kind {
        RespondKind::Use => {
            sink.emit_with(|| GameEvent::CardUsed {
                seat: responder,
                kind: play.kind,
                cards: submitted_cards.clone(),
                targets: frame.target_seat.into_iter().collect(),
            });
        }
        RespondKind::Respond | RespondKind::Discard => {
            sink.emit_with(|| GameEvent::CardResponded {
                seat: responder,
                kind: play.kind,
                cards: submitted_cards.clone(),
            });
        }
    }

    state.last_slash_response = Some(play);

    let mut f_cards = FixedVec::new();
    for &c in &submitted_cards {
        f_cards.push(c);
    }
    let move_reason = match frame.respond_kind {
        RespondKind::Use => MoveReason::Use,
        RespondKind::Respond => MoveReason::Respond,
        RespondKind::Discard => MoveReason::Discard,
    };
    state
        .stack
        .push(StackEntry::new(Frame::BasicEffect(BasicEffectFrame {
            actor: responder,
            target: frame.target_seat.unwrap_or(responder),
            kind: BasicEffectKind::CleanupOnly,
            cards: f_cards,
        })));
    let virtual_as = if skill_id == Some(SkillId::Spear) {
        Some(CardKind::Slash)
    } else {
        None
    };
    let moves: Vec<(CardId, Zone, Option<CardKind>)> = submitted_cards
        .into_iter()
        .map(|c| (c, Zone::ProcessingZone, virtual_as))
        .collect();
    push_move_cards(state, &moves, move_reason, Some(responder));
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
            let prompt_id = state.alloc_prompt_id();
            state.pending = PendingDecision {
                prompt_id,
                seat: frame.target,
                kind: PendingDecisionKind::DoubleSwordsChoice,
            };
            true
        }
        DoubleSwordsStage::SelectDiscard => {
            if state.zones.hand(frame.target).is_empty() {
                state.stack.pop();
                push_draw_cards(state, frame.attacker, 1, sink);
                return false;
            }
            let prompt_id = state.alloc_prompt_id();
            state.pending = PendingDecision {
                prompt_id,
                seat: frame.target,
                kind: PendingDecisionKind::DoubleSwordsDiscard,
            };
            true
        }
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
            let mut options = FixedVec::new();
            options.push(SkillId::Blade);
            let prompt_id = state.alloc_prompt_id();
            state.pending = PendingDecision {
                prompt_id,
                seat: frame.user,
                kind: PendingDecisionKind::ChooseTriggerSkill {
                    timing: Timing::CardUsing,
                    bucket: SkillBucket::Equipment,
                    options,
                },
            };
            true
        }
        BladeStage::SelectSlash => {
            let prompt_id = state.alloc_prompt_id();
            state.pending = PendingDecision {
                prompt_id,
                seat: frame.user,
                kind: PendingDecisionKind::BladeSlash {
                    target: frame.target,
                },
            };
            true
        }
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

pub(crate) fn apply_blade_slash_response<S: EventSink>(
    state: &mut GameState,
    cards: Option<Vec<CardId>>,
    sink: &mut S,
) {
    let Some(entry) = state.stack.pop() else {
        return;
    };
    let Frame::Blade(frame) = entry.frame else {
        return;
    };
    if let Some(slash_cards) = cards
        && let Some(&card_id) = slash_cards.first()
    {
        // Follow-up Slash: does NOT consume PlayPhase slash quota and `is_followup = true`
        // guarantees it NEVER inherits prior Alcohol drunk bonus!
        let play = CardPlay::from_physical(card_id);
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
        AxeStage::AskTrigger => {
            let mut options = FixedVec::new();
            options.push(SkillId::Axe);
            let prompt_id = state.alloc_prompt_id();
            state.pending = PendingDecision {
                prompt_id,
                seat: frame.user,
                kind: PendingDecisionKind::ChooseTriggerSkill {
                    timing: Timing::CardUsing,
                    bucket: SkillBucket::Equipment,
                    options,
                },
            };
            true
        }
        AxeStage::SelectDiscard => {
            let prompt_id = state.alloc_prompt_id();
            state.pending = PendingDecision {
                prompt_id,
                seat: frame.user,
                kind: PendingDecisionKind::AxeDiscard,
            };
            true
        }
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

pub(crate) fn apply_axe_discard(state: &mut GameState, user: Seat, cards: Option<Vec<CardId>>) {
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
    // Force the underlying SlashFrame to hit despite the Jink!
    if let Some(slash) = crate::engine::combat::active_slash_frame_mut(state) {
        slash.dodged = false;
    }
    let moves: Vec<(CardId, Zone, Option<CardKind>)> = discard_cards
        .into_iter()
        .map(|c| (c, Zone::DiscardPile, None))
        .collect();
    push_move_cards(state, &moves, MoveReason::Discard, Some(user));
}

// =============================================================================
// KylinBow (麒麟弓) & IceSword (寒冰剑) Helpers & Continuation Frame
// =============================================================================

pub(crate) fn seat_has_horse(state: &GameState, seat: Seat) -> bool {
    state.zones.equip(seat, EquipSlot::OffensiveHorse).is_some()
        || state.zones.equip(seat, EquipSlot::DefensiveHorse).is_some()
}

pub(crate) fn seat_has_hand_or_equip(state: &GameState, seat: Seat) -> bool {
    !state.zones.hand(seat).is_empty()
        || EquipSlot::ALL
            .iter()
            .any(|&slot| state.zones.equip(seat, slot).is_some())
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
        || !seat_has_hand_or_equip(state, frame.target)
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
