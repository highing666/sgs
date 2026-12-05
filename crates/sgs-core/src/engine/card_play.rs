//! Unified `Phase::Play` card legality, `PlayableCardHint` generation, `validate_action`,
//! `legal_actions` enumeration, and shared declarative `Virtual Card` conversion table.

use crate::deck::card_def;
use crate::engine::{combat, equip, judge, tricks_multi, tricks_single};
use crate::events::{EventSink, GameEvent};
use crate::protocol::{
    Action, ActionError, CollateralTargetHint, PlayableCardHint, RespondKind, SkillSource,
    UsableSkillHint,
};
use crate::queries::{
    alive_seats_in_order, can_use_slash_in_play_phase, in_attack_range, is_valid_card_target,
};
use crate::skills::{SkillId, Timing};
use crate::state::GameState;
use crate::types::{CardColor, CardId, CardKind, CardPlay, EquipSlot, Seat, Zone};

// =============================================================================
// Shared Declarative Virtual Card Conversion Table (PlayPhase + RequestCard)
// =============================================================================

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum CardColorFilter {
    Any,
    #[allow(dead_code)]
    Red,
    #[allow(dead_code)]
    Black,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum SourceZoneRule {
    HandOnly,
    #[allow(dead_code)]
    HandOrEquip,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct VirtualConversionSpec {
    pub skill_id: SkillId,
    pub source: SkillSource,
    pub equip_slot: Option<EquipSlot>,
    pub card_count: u8,
    pub color_filter: CardColorFilter,
    pub zone_rule: SourceZoneRule,
    pub output_kind: CardKind,
    pub allow_play_phase: bool,
    pub allow_use_response: bool,
    pub allow_respond: bool,
}

/// Static declarative table of `Virtual Card` conversion skills shared by `Phase::Play` and `RespondCard`.
/// M2 general conversion skills (Wusheng, Longdan, Guose, Qixi, Luanji, Jijiu) register here once.
pub(crate) const VIRTUAL_CONVERSIONS: &[VirtualConversionSpec] = &[VirtualConversionSpec {
    skill_id: SkillId::Spear,
    source: SkillSource::Equipment,
    equip_slot: Some(EquipSlot::Weapon),
    card_count: 2,
    color_filter: CardColorFilter::Any,
    zone_rule: SourceZoneRule::HandOnly,
    output_kind: CardKind::Slash,
    allow_play_phase: true,
    allow_use_response: true,
    allow_respond: true,
}];

pub(crate) fn conversion_spec(skill_id: SkillId) -> Option<&'static VirtualConversionSpec> {
    VIRTUAL_CONVERSIONS
        .iter()
        .find(|spec| spec.skill_id == skill_id)
}

fn seat_owns_conversion_skill(state: &GameState, seat: Seat, spec: &VirtualConversionSpec) -> bool {
    if !state.players[seat.index()].alive {
        return false;
    }
    match spec.source {
        SkillSource::Equipment => match spec.equip_slot {
            Some(EquipSlot::Weapon) => {
                equip::active_weapon(state, seat).and_then(equip::equip_skill_id)
                    == Some(spec.skill_id)
            }
            Some(EquipSlot::Armor) => {
                equip::active_armor(state, seat, false).and_then(equip::equip_skill_id)
                    == Some(spec.skill_id)
            }
            _ => false,
        },
        SkillSource::General => {
            let p = &state.players[seat.index()];
            let meta = crate::skills::skill_meta(spec.skill_id);
            if p.skills_sealed_until_turn_end && !meta.is_locked {
                return false;
            }
            p.extra_skills.contains(&spec.skill_id)
        }
    }
}

fn card_matches_conversion(
    state: &GameState,
    seat: Seat,
    spec: &VirtualConversionSpec,
    card_id: CardId,
) -> bool {
    let hand_banned = state.players[seat.index()].hand_cards_banned_until_turn_end;
    let in_zone = match spec.zone_rule {
        SourceZoneRule::HandOnly => {
            !hand_banned && state.zones.zone_of(card_id) == Zone::Hand(seat)
        }
        SourceZoneRule::HandOrEquip => match state.zones.zone_of(card_id) {
            Zone::Hand(s) => s == seat && !hand_banned,
            Zone::EquipmentZone(s, _) => s == seat,
            _ => false,
        },
    };
    if !in_zone {
        return false;
    }
    match spec.color_filter {
        CardColorFilter::Any => true,
        CardColorFilter::Red => card_def(card_id).suit.color() == CardColor::Red,
        CardColorFilter::Black => card_def(card_id).suit.color() == CardColor::Black,
    }
}

fn eligible_conversion_cards(
    state: &GameState,
    seat: Seat,
    spec: &VirtualConversionSpec,
) -> Vec<CardId> {
    let mut cards: Vec<CardId> = state
        .zones
        .hand(seat)
        .iter()
        .copied()
        .filter(|&c| card_matches_conversion(state, seat, spec, c))
        .collect();
    if spec.zone_rule == SourceZoneRule::HandOrEquip {
        for slot in EquipSlot::ALL {
            if let Some(c) = state.zones.equip(seat, slot)
                && card_matches_conversion(state, seat, spec, c)
            {
                cards.push(c);
            }
        }
    }
    cards
}

fn validate_conversion_cards(
    state: &GameState,
    actor: Seat,
    spec: &VirtualConversionSpec,
    cards: &[CardId],
    as_card: Option<CardKind>,
) -> Result<CardPlay, ActionError> {
    if let Some(k) = as_card
        && k != spec.output_kind
    {
        return Err(ActionError::InvalidCardSelection(format!(
            "{:?} only converts into {:?}, got {k:?}",
            spec.skill_id, spec.output_kind
        )));
    }
    let need = usize::from(spec.card_count);
    if cards.len() != need {
        return Err(ActionError::CardCountOutOfRange {
            min: spec.card_count,
            max: spec.card_count,
            actual: cards.len() as u8,
        });
    }
    for (i, &c) in cards.iter().enumerate() {
        if cards[..i].contains(&c) {
            return Err(ActionError::DuplicateCard(c));
        }
        if !card_matches_conversion(state, actor, spec, c) {
            return Err(ActionError::InvalidCardSelection(format!(
                "{:?} cannot consume card {c:?} for {actor:?}",
                spec.skill_id
            )));
        }
    }
    Ok(CardPlay::from_virtual(
        spec.output_kind,
        cards,
        Some(spec.skill_id),
    ))
}

/// Validate a `Virtual Card` conversion submitted in `Action::SubmitResponse`.
pub(crate) fn validate_response_conversion(
    state: &GameState,
    seat: Seat,
    skill_id: SkillId,
    respond_kind: RespondKind,
    required_cards: &[CardKind],
    cards: &[CardId],
    as_card: Option<CardKind>,
) -> Result<(), ActionError> {
    if let Some(res) = crate::engine::skills::validate_general_conversion_response(
        state,
        seat,
        skill_id,
        respond_kind,
        required_cards,
        cards,
        as_card,
    ) {
        return res;
    }
    let Some(spec) = conversion_spec(skill_id) else {
        return Err(ActionError::InvalidSkillChoice(skill_id));
    };
    let mode_ok = match respond_kind {
        RespondKind::Use => spec.allow_use_response,
        RespondKind::Respond => spec.allow_respond,
        RespondKind::Discard => false,
    };
    if !mode_ok
        || !seat_owns_conversion_skill(state, seat, spec)
        || !required_cards.contains(&spec.output_kind)
    {
        return Err(ActionError::InvalidSkillChoice(skill_id));
    }
    let _ = validate_conversion_cards(state, seat, spec, cards, as_card)?;
    Ok(())
}

/// Enumerate bounded legal `Action::SubmitResponse` candidates for any active conversion skills.
pub(crate) fn enumerate_response_conversions(
    state: &GameState,
    seat: Seat,
    respond_kind: RespondKind,
    required_cards: &[CardKind],
    out: &mut Vec<Action>,
) {
    for spec in VIRTUAL_CONVERSIONS {
        let mode_ok = match respond_kind {
            RespondKind::Use => spec.allow_use_response,
            RespondKind::Respond => spec.allow_respond,
            RespondKind::Discard => false,
        };
        if !mode_ok
            || !required_cards.contains(&spec.output_kind)
            || !seat_owns_conversion_skill(state, seat, spec)
        {
            continue;
        }
        let pool = eligible_conversion_cards(state, seat, spec);
        let need = usize::from(spec.card_count);
        if pool.len() < need {
            continue;
        }
        let mut added = 0usize;
        match need {
            1 => {
                for &c in &pool {
                    out.push(Action::SubmitResponse {
                        cards: vec![c],
                        as_card: Some(spec.output_kind),
                        skill_id: Some(spec.skill_id),
                    });
                    added += 1;
                    if added >= 16 {
                        break;
                    }
                }
            }
            2 => {
                'pair: for i in 0..pool.len() {
                    for j in (i + 1)..pool.len() {
                        out.push(Action::SubmitResponse {
                            cards: vec![pool[i], pool[j]],
                            as_card: Some(spec.output_kind),
                            skill_id: Some(spec.skill_id),
                        });
                        added += 1;
                        if added >= 16 {
                            break 'pair;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    crate::engine::skills::enumerate_general_conversion_response(
        state,
        seat,
        respond_kind,
        required_cards,
        out,
    );
}

/// Pick up to one representative pair per distinct 2-card virtual color outcome
/// (`Red+Red -> Red`, `Black+Black -> Black`, `Red+Black -> Colorless`) in a single O(n) pass.
fn representative_two_card_pairs(pool: &[CardId]) -> crate::types::FixedVec<[CardId; 2], 3> {
    let mut red1 = None;
    let mut red2 = None;
    let mut blk1 = None;
    let mut blk2 = None;
    for &c in pool {
        match card_def(c).suit.color() {
            CardColor::Red => {
                if red1.is_none() {
                    red1 = Some(c);
                } else if red2.is_none() {
                    red2 = Some(c);
                }
            }
            CardColor::Black | CardColor::Colorless => {
                if blk1.is_none() {
                    blk1 = Some(c);
                } else if blk2.is_none() {
                    blk2 = Some(c);
                }
            }
        }
        if red2.is_some() && blk2.is_some() {
            break;
        }
    }
    let mut pairs = crate::types::FixedVec::new();
    if let (Some(a), Some(b)) = (red1, red2) {
        pairs.push([a, b]);
    }
    if let (Some(a), Some(b)) = (blk1, blk2) {
        pairs.push([a, b]);
    }
    if let (Some(a), Some(b)) = (red1, blk1) {
        pairs.push([a, b]);
    }
    pairs
}

fn targets_for_conversion_play(state: &GameState, seat: Seat, play: &CardPlay) -> Vec<Vec<Seat>> {
    let Some(rule) = play_spec_for_card(state, seat, play, false) else {
        return Vec::new();
    };
    match rule {
        TargetRule::SelfOnly | TargetRule::AutoAll => {
            if play_spec_has_legal_play(state, seat, play, false) {
                vec![Vec::new()]
            } else {
                Vec::new()
            }
        }
        TargetRule::Explicit { .. } => alive_seats_in_order(state, seat)
            .iter()
            .copied()
            .filter(|&t| is_valid_card_target(state, seat, play, t))
            .map(|t| vec![t])
            .collect(),
        TargetRule::CollateralPair => collateral_target_hints(state, seat, play)
            .1
            .into_iter()
            .flat_map(|col| {
                col.valid_slash_targets
                    .into_iter()
                    .map(move |victim| vec![col.weapon_holder, victim])
            })
            .collect(),
    }
}

/// Compute all usable active/conversion skills for `seat` during `Phase::Play`.
pub(crate) fn compute_usable_skills(state: &GameState, seat: Seat) -> Vec<UsableSkillHint> {
    let mut hints = Vec::new();
    for spec in VIRTUAL_CONVERSIONS {
        if !spec.allow_play_phase || !seat_owns_conversion_skill(state, seat, spec) {
            continue;
        }
        let pool = eligible_conversion_cards(state, seat, spec);
        let need = usize::from(spec.card_count);
        if pool.len() < need {
            continue;
        }
        let has_legal = match need {
            1 => pool.iter().any(|&c| {
                let play = CardPlay::from_virtual(spec.output_kind, &[c], Some(spec.skill_id));
                play_spec_has_legal_play(state, seat, &play, false)
            }),
            2 => representative_two_card_pairs(&pool).iter().any(|pair| {
                let play = CardPlay::from_virtual(spec.output_kind, pair, Some(spec.skill_id));
                play_spec_has_legal_play(state, seat, &play, false)
            }),
            _ => {
                let dummy = CardPlay::from_virtual(spec.output_kind, &[], Some(spec.skill_id));
                play_spec_has_legal_play(state, seat, &dummy, false)
            }
        };
        if has_legal {
            hints.push(UsableSkillHint {
                skill_id: spec.skill_id,
                source: spec.source,
                equip_slot: spec.equip_slot,
            });
        }
    }
    crate::engine::skills::collect_general_conversion_hints(state, seat, &mut hints);
    crate::engine::skills::collect_active_skill_hints(state, seat, &mut hints);
    hints
}

/// Enumerate all bounded legal actions for `PromptKind::PlayPhase` (physical cards,
/// recasts, virtual-card skill conversions, and `Action::EndPlayPhase`).
pub(crate) fn enumerate_play_phase_legal_actions(
    state: &GameState,
    seat: Seat,
    playable_cards: &[PlayableCardHint],
    usable_skills: &[UsableSkillHint],
    out: &mut Vec<Action>,
) {
    for hint in playable_cards {
        if hint.can_recast {
            out.push(Action::UseCard {
                cards: vec![hint.card_id],
                targets: Vec::new(),
                as_card: None,
                recast: true,
                skill_id: None,
            });
        }
        if hint.min_targets == 0 && hint.max_targets == 0 {
            out.push(Action::UseCard {
                cards: vec![hint.card_id],
                targets: Vec::new(),
                as_card: None,
                recast: false,
                skill_id: None,
            });
        } else if !hint.secondary_targets.is_empty() {
            for col in &hint.secondary_targets {
                for &victim in &col.valid_slash_targets {
                    out.push(Action::UseCard {
                        cards: vec![hint.card_id],
                        targets: vec![col.weapon_holder, victim],
                        as_card: None,
                        recast: false,
                        skill_id: None,
                    });
                }
            }
        } else if hint.min_targets == 1 && hint.max_targets >= 1 {
            for &target in &hint.valid_targets {
                out.push(Action::UseCard {
                    cards: vec![hint.card_id],
                    targets: vec![target],
                    as_card: None,
                    recast: false,
                    skill_id: None,
                });
            }
            if hint.max_targets >= 2 {
                let mut added = 0usize;
                'pair_loop: for i in 0..hint.valid_targets.len() {
                    for j in (i + 1)..hint.valid_targets.len() {
                        out.push(Action::UseCard {
                            cards: vec![hint.card_id],
                            targets: vec![hint.valid_targets[i], hint.valid_targets[j]],
                            as_card: None,
                            recast: false,
                            skill_id: None,
                        });
                        added += 1;
                        if added >= 28 {
                            break 'pair_loop;
                        }
                    }
                }
            }
            if hint.max_targets >= 3 {
                let mut added = 0usize;
                'triple_loop: for i in 0..hint.valid_targets.len() {
                    for j in (i + 1)..hint.valid_targets.len() {
                        for k in (j + 1)..hint.valid_targets.len() {
                            out.push(Action::UseCard {
                                cards: vec![hint.card_id],
                                targets: vec![
                                    hint.valid_targets[i],
                                    hint.valid_targets[j],
                                    hint.valid_targets[k],
                                ],
                                as_card: None,
                                recast: false,
                                skill_id: None,
                            });
                            added += 1;
                            if added >= 16 {
                                break 'triple_loop;
                            }
                        }
                    }
                }
            }
        }
    }
    enumerate_play_phase_conversions(state, seat, usable_skills, out);
    crate::engine::skills::enumerate_general_conversion_play(state, seat, out);
    crate::engine::skills::enumerate_active_skill_actions(state, seat, out);
    out.push(Action::EndPlayPhase);
}

/// Enumerate bounded legal `Action::UseCard` candidates for usable conversion skills in `Phase::Play`.
fn enumerate_play_phase_conversions(
    state: &GameState,
    seat: Seat,
    usable_skills: &[UsableSkillHint],
    out: &mut Vec<Action>,
) {
    for hint in usable_skills {
        let Some(spec) = conversion_spec(hint.skill_id) else {
            continue;
        };
        let pool = eligible_conversion_cards(state, seat, spec);
        let need = usize::from(spec.card_count);
        if pool.len() < need {
            continue;
        }
        let mut added = 0usize;
        match need {
            1 => {
                'single: for &c in &pool {
                    let play = CardPlay::from_virtual(spec.output_kind, &[c], Some(spec.skill_id));
                    let target_sets = targets_for_conversion_play(state, seat, &play);
                    for targets in target_sets {
                        out.push(Action::UseCard {
                            cards: vec![c],
                            targets,
                            as_card: Some(spec.output_kind),
                            recast: false,
                            skill_id: Some(spec.skill_id),
                        });
                        added += 1;
                        if added >= 32 {
                            break 'single;
                        }
                    }
                }
            }
            2 => {
                // Emit representative color pairs first so Red+Red (e.g. Zhaxiang no-distance Red Slash)
                // is never starved out of the bounded 32-action cap by earlier Black pairs.
                let reps = representative_two_card_pairs(&pool);
                'reps: for &pair in reps.iter() {
                    let play = CardPlay::from_virtual(spec.output_kind, &pair, Some(spec.skill_id));
                    let target_sets = targets_for_conversion_play(state, seat, &play);
                    for targets in target_sets {
                        out.push(Action::UseCard {
                            cards: vec![pair[0], pair[1]],
                            targets,
                            as_card: Some(spec.output_kind),
                            recast: false,
                            skill_id: Some(spec.skill_id),
                        });
                        added += 1;
                        if added >= 32 {
                            break 'reps;
                        }
                    }
                }
                if added < 32 {
                    'pair: for i in 0..pool.len() {
                        for j in (i + 1)..pool.len() {
                            let pair = [pool[i], pool[j]];
                            if reps.iter().any(|&r| r == pair) {
                                continue;
                            }
                            let play = CardPlay::from_virtual(
                                spec.output_kind,
                                &pair,
                                Some(spec.skill_id),
                            );
                            let target_sets = targets_for_conversion_play(state, seat, &play);
                            for targets in target_sets {
                                out.push(Action::UseCard {
                                    cards: vec![pair[0], pair[1]],
                                    targets,
                                    as_card: Some(spec.output_kind),
                                    recast: false,
                                    skill_id: Some(spec.skill_id),
                                });
                                added += 1;
                                if added >= 32 {
                                    break 'pair;
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

// =============================================================================
// Unified Phase::Play Card Targeting, Hints, Validation & Dispatch
// =============================================================================

enum TargetRule {
    /// Targets self (`targets` may be `[]` or `[actor]`).
    SelfOnly,
    /// Automatically determines targets (`targets` MUST be `[]`).
    AutoAll,
    /// Explicit distinct targets validated by `is_valid_card_target`.
    Explicit { min: u8, max: u8, can_recast: bool },
    /// Ordered pair `[armed_seat, victim_seat]` for `Collateral`.
    CollateralPair,
}

fn play_spec_for_card(
    state: &GameState,
    actor: Seat,
    play: &CardPlay,
    allow_halberd: bool,
) -> Option<TargetRule> {
    let player = &state.players[actor.index()];
    if !player.alive {
        return None;
    }
    match play.kind {
        CardKind::Slash | CardKind::FireSlash | CardKind::ThunderSlash => {
            if !can_use_slash_in_play_phase(state, actor) {
                return None;
            }
            let max = if allow_halberd {
                equip::slash_max_targets(state, actor, play) as u8
            } else {
                1u8.saturating_add(crate::engine::skills::slash_extra_targets(
                    state, actor, play,
                ))
            };
            Some(TargetRule::Explicit {
                min: 1,
                max,
                can_recast: false,
            })
        }
        CardKind::Peach => (player.hp < player.max_hp).then_some(TargetRule::SelfOnly),
        CardKind::Alcohol => {
            (player.alcohol_used_in_play < 1 && !player.drunk).then_some(TargetRule::SelfOnly)
        }
        CardKind::ExNihilo | CardKind::Lightning => Some(TargetRule::SelfOnly),
        CardKind::Dismantlement
        | CardKind::Snatch
        | CardKind::Duel
        | CardKind::FireAttack
        | CardKind::Indulgence
        | CardKind::SupplyShortage => Some(TargetRule::Explicit {
            min: 1,
            max: 1,
            can_recast: false,
        }),
        CardKind::Collateral => Some(TargetRule::CollateralPair),
        CardKind::SavageAssault
        | CardKind::ArcheryAttack
        | CardKind::PeachGarden
        | CardKind::AmazingGrace => Some(TargetRule::AutoAll),
        CardKind::IronChain => Some(TargetRule::Explicit {
            min: 1,
            max: 2,
            can_recast: true,
        }),
        kind if kind.equip_slot().is_some() => Some(TargetRule::SelfOnly),
        _ => None,
    }
}

fn play_spec_has_legal_play(
    state: &GameState,
    actor: Seat,
    play: &CardPlay,
    allow_halberd: bool,
) -> bool {
    let Some(rule) = play_spec_for_card(state, actor, play, allow_halberd) else {
        return false;
    };
    match rule {
        TargetRule::SelfOnly => match play.kind {
            CardKind::ExNihilo | CardKind::Lightning => {
                is_valid_card_target(state, actor, play, actor)
            }
            _ => true,
        },
        TargetRule::AutoAll => alive_seats_in_order(state, actor)
            .iter()
            .copied()
            .any(|t| is_valid_card_target(state, actor, play, t)),
        TargetRule::Explicit { can_recast, .. } => {
            can_recast
                || alive_seats_in_order(state, actor)
                    .iter()
                    .copied()
                    .any(|t| is_valid_card_target(state, actor, play, t))
        }
        TargetRule::CollateralPair => alive_seats_in_order(state, actor).iter().any(|&armed| {
            is_valid_card_target(state, actor, play, armed)
                && alive_seats_in_order(state, actor)
                    .iter()
                    .any(|&victim| is_valid_collateral_victim(state, armed, victim))
        }),
    }
}

/// Single-pass uncached computation of all playable cards for `seat` during `Phase::Play`
/// (preserves exact `Hand` order).
pub(crate) fn compute_playable_cards(state: &GameState, seat: Seat) -> Vec<PlayableCardHint> {
    let mut hints = Vec::new();
    if !state.players[seat.index()].alive
        || state.players[seat.index()].hand_cards_banned_until_turn_end
    {
        return hints;
    }

    for &card_id in state.zones.hand(seat) {
        let play = CardPlay::from_physical(card_id);
        let Some(rule) = play_spec_for_card(state, seat, &play, true) else {
            continue;
        };
        match rule {
            TargetRule::SelfOnly => {
                if matches!(play.kind, CardKind::ExNihilo | CardKind::Lightning)
                    && !is_valid_card_target(state, seat, &play, seat)
                {
                    continue;
                }
                hints.push(PlayableCardHint {
                    card_id,
                    min_targets: 0,
                    max_targets: 0,
                    valid_targets: Vec::new(),
                    secondary_targets: Vec::new(),
                    can_recast: false,
                });
            }
            TargetRule::AutoAll => {
                let has_target = alive_seats_in_order(state, seat)
                    .iter()
                    .copied()
                    .any(|t| is_valid_card_target(state, seat, &play, t));
                if !has_target {
                    continue;
                }
                hints.push(PlayableCardHint {
                    card_id,
                    min_targets: 0,
                    max_targets: 0,
                    valid_targets: Vec::new(),
                    secondary_targets: Vec::new(),
                    can_recast: false,
                });
            }
            TargetRule::Explicit {
                min,
                max,
                can_recast,
            } => {
                let valid_targets: Vec<Seat> = alive_seats_in_order(state, seat)
                    .iter()
                    .copied()
                    .filter(|&t| is_valid_card_target(state, seat, &play, t))
                    .collect();
                let clamped_max = max.min(valid_targets.len() as u8);
                if clamped_max == 0 && !can_recast {
                    continue;
                }
                hints.push(PlayableCardHint {
                    card_id,
                    min_targets: if clamped_max > 0 { min } else { 0 },
                    max_targets: clamped_max,
                    valid_targets,
                    secondary_targets: Vec::new(),
                    can_recast,
                });
            }
            TargetRule::CollateralPair => {
                let (valid_targets, secondary_targets) =
                    collateral_target_hints(state, seat, &play);
                if !secondary_targets.is_empty() {
                    hints.push(PlayableCardHint {
                        card_id,
                        min_targets: 2,
                        max_targets: 2,
                        valid_targets,
                        secondary_targets,
                        can_recast: false,
                    });
                }
            }
        }
    }

    hints
}

#[inline]
fn is_valid_collateral_victim(state: &GameState, armed: Seat, victim: Seat) -> bool {
    in_attack_range(state, armed, victim)
        && !crate::engine::skills::is_card_target_immune(
            state,
            armed,
            &CardPlay::from_virtual(CardKind::Slash, &[], None),
            victim,
        )
}

fn collateral_target_hints(
    state: &GameState,
    seat: Seat,
    play: &CardPlay,
) -> (Vec<Seat>, Vec<CollateralTargetHint>) {
    let mut valid_targets = Vec::new();
    let mut secondary_targets = Vec::new();
    for &armed in alive_seats_in_order(state, seat).iter() {
        if !is_valid_card_target(state, seat, play, armed) {
            continue;
        }
        let slash_targets: Vec<Seat> = alive_seats_in_order(state, seat)
            .iter()
            .copied()
            .filter(|&victim| is_valid_collateral_victim(state, armed, victim))
            .collect();
        if !slash_targets.is_empty() {
            valid_targets.push(armed);
            secondary_targets.push(CollateralTargetHint {
                weapon_holder: armed,
                valid_slash_targets: slash_targets,
            });
        }
    }
    (valid_targets, secondary_targets)
}

/// Unified validation for `Action::UseCard` in `Phase::Play` (physical cards & `Virtual Card` conversions).
pub(crate) fn validate_play_phase_use_card(
    state: &GameState,
    actor: Seat,
    cards: &[CardId],
    targets: &[Seat],
    as_card: Option<CardKind>,
    recast: bool,
    skill_id: Option<SkillId>,
) -> Result<(), ActionError> {
    let (play, allow_halberd) = if let Some(sid) = skill_id {
        if let Some(res) = crate::engine::skills::validate_general_conversion_use(
            state, actor, sid, cards, targets, as_card, recast,
        ) {
            return res;
        }
        if recast {
            return Err(ActionError::InvalidCardSelection(
                "recast cannot be combined with a conversion skill".into(),
            ));
        }
        let Some(spec) = conversion_spec(sid) else {
            return Err(ActionError::InvalidSkillChoice(sid));
        };
        if !spec.allow_play_phase || !seat_owns_conversion_skill(state, actor, spec) {
            return Err(ActionError::InvalidSkillChoice(sid));
        }
        let play = validate_conversion_cards(state, actor, spec, cards, as_card)?;
        (play, false)
    } else {
        if state.players[actor.index()].hand_cards_banned_until_turn_end {
            return Err(ActionError::InvalidCardSelection(
                "hand cards are banned until TurnEnd".into(),
            ));
        }
        if cards.len() != 1 {
            return Err(ActionError::CardCountOutOfRange {
                min: 1,
                max: 1,
                actual: cards.len() as u8,
            });
        }
        let card_id = cards[0];
        if state.zones.zone_of(card_id) != Zone::Hand(actor) {
            return Err(ActionError::InvalidCardSelection(format!(
                "card {card_id:?} is not in {actor:?}'s hand"
            )));
        }
        let def = card_def(card_id);
        if let Some(k) = as_card
            && k != def.kind
        {
            return Err(ActionError::InvalidCardSelection(format!(
                "cannot treat {:?} as {k:?} without a conversion skill",
                def.kind
            )));
        }
        (CardPlay::from_physical(card_id), true)
    };

    if recast {
        if play.kind != CardKind::IronChain {
            return Err(ActionError::InvalidCardSelection(
                "recast is only allowed for IronChain".into(),
            ));
        }
        if !targets.is_empty() {
            return Err(ActionError::InvalidTargetSelection(
                "IronChain Recast takes no targets".into(),
            ));
        }
        return Ok(());
    }

    let Some(rule) = play_spec_for_card(state, actor, &play, allow_halberd) else {
        return Err(ActionError::InvalidCardSelection(format!(
            "card {:?} is not currently playable in PlayPhase",
            play.kind
        )));
    };

    match rule {
        TargetRule::SelfOnly => {
            if !(targets.is_empty() || targets == [actor]) {
                return Err(ActionError::InvalidTargetSelection(format!(
                    "{:?} in PlayPhase only targets self",
                    play.kind
                )));
            }
            if matches!(play.kind, CardKind::ExNihilo | CardKind::Lightning)
                && !is_valid_card_target(state, actor, &play, actor)
            {
                return Err(ActionError::InvalidTargetSelection(format!(
                    "{actor:?} is not a valid {:?} target",
                    play.kind
                )));
            }
            Ok(())
        }
        TargetRule::AutoAll => {
            if !targets.is_empty() {
                return Err(ActionError::InvalidTargetSelection(format!(
                    "{:?} automatically determines its targets",
                    play.kind
                )));
            }
            let has_target = alive_seats_in_order(state, actor)
                .iter()
                .copied()
                .any(|t| is_valid_card_target(state, actor, &play, t));
            if !has_target {
                return Err(ActionError::InvalidTargetSelection(format!(
                    "no valid targets for {:?}",
                    play.kind
                )));
            }
            Ok(())
        }
        TargetRule::Explicit { min, max, .. } => {
            if targets.len() < usize::from(min) || targets.len() > usize::from(max) {
                return Err(ActionError::InvalidTargetSelection(format!(
                    "{:?} requires {min}..={max} target(s), got {}",
                    play.kind,
                    targets.len()
                )));
            }
            for (i, &target) in targets.iter().enumerate() {
                if targets[..i].contains(&target) {
                    return Err(ActionError::InvalidTargetSelection(format!(
                        "duplicate target {target:?} for {:?}",
                        play.kind
                    )));
                }
                if !is_valid_card_target(state, actor, &play, target) {
                    return Err(ActionError::InvalidTargetSelection(format!(
                        "{target:?} is not a valid {:?} target for {actor:?}",
                        play.kind
                    )));
                }
            }
            Ok(())
        }
        TargetRule::CollateralPair => {
            if targets.len() != 2 {
                return Err(ActionError::InvalidTargetSelection(
                    "Collateral requires 2 ordered targets [armed_seat, victim_seat]".into(),
                ));
            }
            let armed = targets[0];
            let victim = targets[1];
            if !is_valid_card_target(state, actor, &play, armed) {
                return Err(ActionError::InvalidTargetSelection(format!(
                    "{armed:?} is not a valid armed Collateral target for {actor:?}"
                )));
            }
            if !is_valid_collateral_victim(state, armed, victim) {
                return Err(ActionError::InvalidTargetSelection(format!(
                    "{victim:?} is not a valid Collateral Slash target for {armed:?}"
                )));
            }
            Ok(())
        }
    }
}

/// Unified validation for `Action::UseActiveSkill` in `Phase::Play`.
pub(crate) fn validate_play_phase_active_skill(
    state: &GameState,
    actor: Seat,
    skill_id: SkillId,
    cards: &[CardId],
    targets: &[Seat],
    option: Option<u8>,
) -> Result<(), ActionError> {
    if let Some(res) =
        crate::engine::skills::validate_active_skill(state, actor, skill_id, cards, targets, option)
    {
        return res;
    }
    if option.is_some() {
        return Err(ActionError::InvalidSkillChoice(skill_id));
    }
    let Some(spec) = conversion_spec(skill_id) else {
        return Err(ActionError::InvalidSkillChoice(skill_id));
    };
    validate_play_phase_use_card(
        state,
        actor,
        cards,
        targets,
        Some(spec.output_kind),
        false,
        Some(skill_id),
    )
}

/// Apply a validated `Action::UseActiveSkill` in `Phase::Play`.
pub(crate) fn apply_play_phase_active_skill<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    skill_id: SkillId,
    cards: Vec<CardId>,
    targets: Vec<Seat>,
    option: Option<u8>,
    sink: &mut S,
) {
    if crate::engine::skills::apply_active_skill(
        state, actor, skill_id, &cards, &targets, option, sink,
    ) {
        return;
    }
    apply_play_phase_use_card(state, actor, cards, targets, false, Some(skill_id), sink);
}

/// Apply a validated `Action::UseCard` or conversion `Action::UseActiveSkill` in `Phase::Play`.
pub(crate) fn apply_play_phase_use_card<S: EventSink>(
    state: &mut GameState,
    actor: Seat,
    cards: Vec<CardId>,
    targets: Vec<Seat>,
    recast: bool,
    skill_id: Option<SkillId>,
    sink: &mut S,
) {
    if let Some(sid) = skill_id
        && crate::engine::skills::apply_general_conversion_use(
            state, actor, sid, &cards, &targets, recast, sink,
        )
    {
        return;
    }
    let play = if let Some(sid) = skill_id {
        let Some(spec) = conversion_spec(sid) else {
            return;
        };
        sink.emit(GameEvent::SkillTriggered {
            seat: actor,
            skill_id: sid,
            timing: Timing::CardUsing,
        });
        CardPlay::from_virtual(spec.output_kind, &cards, Some(sid))
    } else {
        CardPlay::from_physical(cards[0])
    };

    if recast && play.kind == CardKind::IronChain {
        tricks_multi::apply_iron_chain_recast(state, actor, cards[0], sink);
        return;
    }

    match play.kind {
        CardKind::Slash | CardKind::FireSlash | CardKind::ThunderSlash => {
            state.players[actor.index()].slash_used_in_play = state.players[actor.index()]
                .slash_used_in_play
                .saturating_add(1);
            let base_max_without_halberd = 1usize
                + usize::from(crate::engine::skills::slash_extra_targets(
                    state, actor, &play,
                ));
            if skill_id.is_none()
                && targets.len() > base_max_without_halberd
                && equip::halberd_active(state, actor, &play)
            {
                sink.emit(GameEvent::SkillTriggered {
                    seat: actor,
                    skill_id: SkillId::Halberd,
                    timing: Timing::CardUsing,
                });
            }
            combat::push_slash(state, actor, play, &targets, false, false, 1, sink);
        }
        CardKind::Peach | CardKind::Alcohol => {
            combat::apply_play_phase_basic_self_card(state, actor, play, sink);
        }
        CardKind::ExNihilo
        | CardKind::Dismantlement
        | CardKind::Snatch
        | CardKind::Duel
        | CardKind::Collateral
        | CardKind::FireAttack => {
            tricks_single::apply_play_phase_single_trick(state, actor, play, &targets, sink);
        }
        CardKind::Indulgence | CardKind::SupplyShortage | CardKind::Lightning => {
            judge::apply_play_phase_delayed_trick(state, actor, play, &targets, sink);
        }
        CardKind::SavageAssault
        | CardKind::ArcheryAttack
        | CardKind::PeachGarden
        | CardKind::AmazingGrace
        | CardKind::IronChain => {
            tricks_multi::apply_play_phase_multi_trick(state, actor, play, &targets, sink);
        }
        kind if kind.equip_slot().is_some() => {
            equip::apply_play_phase_equipment(state, actor, cards[0], sink);
        }
        _ => {}
    }
}
