//! Unified `Phase::Play` card legality, `PlayableCardHint` generation, `validate_action`,
//! `legal_actions` enumeration, and shared declarative `Virtual Card` conversion table.

use crate::deck::card_def;
use crate::engine::{combat, equip, judge, tricks_multi, tricks_single};
use crate::events::{EventSink, GameEvent};
use crate::protocol::{
    Action, ActionError, CardTargetCapOverride, CollateralTargetHint, PlayableCardHint,
    RangeBypassRule, RespondKind, RespondSkillHint, SkillCardCountRule, SkillSource, SkillWireKind,
    UsableSkillHint,
};
use crate::queries::{
    alive_seats_in_order, can_use_slash_in_play_phase, in_attack_range, is_valid_card_target,
};
use crate::skills::{SkillId, Timing};
use crate::state::GameState;
use crate::types::{
    CARD_COUNT, CardColor, CardId, CardKind, CardPlay, EquipSlot, FixedVec, Seat, Suit, Zone,
};

// =============================================================================
// Shared Declarative Virtual Card Conversion Table (PlayPhase + RequestCard)
// =============================================================================

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum CardFilter {
    Any,
    Color(CardColor),
    Suit(Suit),
    Kind(CardKind),
    IsSlash,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum SourceZoneRule {
    HandOnly,
    HandOrEquip,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct VirtualConversionSpec {
    pub skill_id: SkillId,
    pub source: SkillSource,
    pub equip_slot: Option<EquipSlot>,
    pub card_count: u8,
    pub card_filter: CardFilter,
    pub zone_rule: SourceZoneRule,
    pub output_kind: CardKind,
    pub allow_play_phase: bool,
    pub allow_use_response: bool,
    pub allow_respond: bool,
    pub same_suit_pair: bool,
    pub allow_recast: bool,
    pub outside_own_turn_only: bool,
}

/// Static declarative table of all 10 pure `Virtual Card` conversion skills shared by
/// `Phase::Play` and `RespondCard` (`Longdan` registers one entry per direction).
pub(crate) const VIRTUAL_CONVERSIONS: &[VirtualConversionSpec] = &[
    // 1. 【丈八蛇矛】 2 Hand -> Slash
    VirtualConversionSpec {
        skill_id: SkillId::Spear,
        source: SkillSource::Equipment,
        equip_slot: Some(EquipSlot::Weapon),
        card_count: 2,
        card_filter: CardFilter::Any,
        zone_rule: SourceZoneRule::HandOnly,
        output_kind: CardKind::Slash,
        allow_play_phase: true,
        allow_use_response: true,
        allow_respond: true,
        same_suit_pair: false,
        allow_recast: false,
        outside_own_turn_only: false,
    },
    // 2. 【武圣】 1 Red Hand/Equip -> Slash
    VirtualConversionSpec {
        skill_id: SkillId::Wusheng,
        source: SkillSource::General,
        equip_slot: None,
        card_count: 1,
        card_filter: CardFilter::Color(CardColor::Red),
        zone_rule: SourceZoneRule::HandOrEquip,
        output_kind: CardKind::Slash,
        allow_play_phase: true,
        allow_use_response: true,
        allow_respond: true,
        same_suit_pair: false,
        allow_recast: false,
        outside_own_turn_only: false,
    },
    // 3a. 【龙胆】 1 Hand Jink -> Slash (unambiguous PlayPhase entry)
    VirtualConversionSpec {
        skill_id: SkillId::Longdan,
        source: SkillSource::General,
        equip_slot: None,
        card_count: 1,
        card_filter: CardFilter::Kind(CardKind::Jink),
        zone_rule: SourceZoneRule::HandOnly,
        output_kind: CardKind::Slash,
        allow_play_phase: true,
        allow_use_response: true,
        allow_respond: true,
        same_suit_pair: false,
        allow_recast: false,
        outside_own_turn_only: false,
    },
    // 3b. 【龙胆】 1 Hand Slash -> Jink (response-only)
    VirtualConversionSpec {
        skill_id: SkillId::Longdan,
        source: SkillSource::General,
        equip_slot: None,
        card_count: 1,
        card_filter: CardFilter::IsSlash,
        zone_rule: SourceZoneRule::HandOnly,
        output_kind: CardKind::Jink,
        allow_play_phase: false,
        allow_use_response: true,
        allow_respond: true,
        same_suit_pair: false,
        allow_recast: false,
        outside_own_turn_only: false,
    },
    // 4. 【倾国】 1 Black Hand -> Jink (response-only)
    VirtualConversionSpec {
        skill_id: SkillId::Qingguo,
        source: SkillSource::General,
        equip_slot: None,
        card_count: 1,
        card_filter: CardFilter::Color(CardColor::Black),
        zone_rule: SourceZoneRule::HandOnly,
        output_kind: CardKind::Jink,
        allow_play_phase: false,
        allow_use_response: true,
        allow_respond: true,
        same_suit_pair: false,
        allow_recast: false,
        outside_own_turn_only: false,
    },
    // 5. 【火计】 1 Red Hand -> FireAttack
    VirtualConversionSpec {
        skill_id: SkillId::Huoji,
        source: SkillSource::General,
        equip_slot: None,
        card_count: 1,
        card_filter: CardFilter::Color(CardColor::Red),
        zone_rule: SourceZoneRule::HandOnly,
        output_kind: CardKind::FireAttack,
        allow_play_phase: true,
        allow_use_response: false,
        allow_respond: false,
        same_suit_pair: false,
        allow_recast: false,
        outside_own_turn_only: false,
    },
    // 6. 【看破】 1 Black Hand -> Nullification (Use response only)
    VirtualConversionSpec {
        skill_id: SkillId::Kanpo,
        source: SkillSource::General,
        equip_slot: None,
        card_count: 1,
        card_filter: CardFilter::Color(CardColor::Black),
        zone_rule: SourceZoneRule::HandOnly,
        output_kind: CardKind::Nullification,
        allow_play_phase: false,
        allow_use_response: true,
        allow_respond: false,
        same_suit_pair: false,
        allow_recast: false,
        outside_own_turn_only: false,
    },
    // 7. 【连环】 1 Club Hand -> IronChain (with Recast)
    VirtualConversionSpec {
        skill_id: SkillId::Lianhuan,
        source: SkillSource::General,
        equip_slot: None,
        card_count: 1,
        card_filter: CardFilter::Suit(Suit::Club),
        zone_rule: SourceZoneRule::HandOnly,
        output_kind: CardKind::IronChain,
        allow_play_phase: true,
        allow_use_response: false,
        allow_respond: false,
        same_suit_pair: false,
        allow_recast: true,
        outside_own_turn_only: false,
    },
    // 8. 【奇袭】 1 Black Hand/Equip -> Dismantlement
    VirtualConversionSpec {
        skill_id: SkillId::Qixi,
        source: SkillSource::General,
        equip_slot: None,
        card_count: 1,
        card_filter: CardFilter::Color(CardColor::Black),
        zone_rule: SourceZoneRule::HandOrEquip,
        output_kind: CardKind::Dismantlement,
        allow_play_phase: true,
        allow_use_response: false,
        allow_respond: false,
        same_suit_pair: false,
        allow_recast: false,
        outside_own_turn_only: false,
    },
    // 9. 【乱击】 2 same-suit Hand -> ArcheryAttack
    VirtualConversionSpec {
        skill_id: SkillId::Luanji,
        source: SkillSource::General,
        equip_slot: None,
        card_count: 2,
        card_filter: CardFilter::Any,
        zone_rule: SourceZoneRule::HandOnly,
        output_kind: CardKind::ArcheryAttack,
        allow_play_phase: true,
        allow_use_response: false,
        allow_respond: false,
        same_suit_pair: true,
        allow_recast: false,
        outside_own_turn_only: false,
    },
    // 10. 【急救】 1 Red Hand/Equip -> Peach (Use response outside own Turn)
    VirtualConversionSpec {
        skill_id: SkillId::Jijiu,
        source: SkillSource::General,
        equip_slot: None,
        card_count: 1,
        card_filter: CardFilter::Color(CardColor::Red),
        zone_rule: SourceZoneRule::HandOrEquip,
        output_kind: CardKind::Peach,
        allow_play_phase: false,
        allow_use_response: true,
        allow_respond: false,
        same_suit_pair: false,
        allow_recast: false,
        outside_own_turn_only: true,
    },
];

pub(crate) fn play_conversion_spec(skill_id: SkillId) -> Option<&'static VirtualConversionSpec> {
    VIRTUAL_CONVERSIONS
        .iter()
        .find(|spec| spec.skill_id == skill_id && spec.allow_play_phase)
}

fn seat_owns_conversion_skill(state: &GameState, seat: Seat, spec: &VirtualConversionSpec) -> bool {
    if !state.players[seat.index()].alive {
        return false;
    }
    if spec.outside_own_turn_only && state.active_turn_seat == seat {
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
            crate::engine::skills::seat_has_active_skill(state, seat, spec.skill_id)
        }
    }
}

fn card_matches_conversion(
    state: &GameState,
    seat: Seat,
    spec: &VirtualConversionSpec,
    card_id: CardId,
) -> bool {
    let Some(zone) = state.zones.try_zone_of(card_id) else {
        return false;
    };
    let hand_banned = state.players[seat.index()].hand_cards_banned_until_turn_end;
    let in_zone = match spec.zone_rule {
        SourceZoneRule::HandOnly => !hand_banned && zone == Zone::Hand(seat),
        SourceZoneRule::HandOrEquip => match zone {
            Zone::Hand(s) => s == seat && !hand_banned,
            Zone::EquipmentZone(s, _) => s == seat,
            _ => false,
        },
    };
    if !in_zone {
        return false;
    }
    let def = card_def(card_id);
    match spec.card_filter {
        CardFilter::Any => true,
        CardFilter::Color(color) => def.suit.color() == color,
        CardFilter::Suit(suit) => def.suit == suit,
        CardFilter::Kind(kind) => def.kind == kind,
        CardFilter::IsSlash => def.kind.is_slash(),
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
    if spec.same_suit_pair && cards.len() == 2 && card_def(cards[0]).suit != card_def(cards[1]).suit
    {
        return Err(ActionError::InvalidCardSelection(format!(
            "{:?} requires 2 cards of the same suit",
            spec.skill_id
        )));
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
    let mut matched_any = false;
    let mut last_err: Option<ActionError> = None;
    for spec in VIRTUAL_CONVERSIONS {
        if spec.skill_id != skill_id {
            continue;
        }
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
        matched_any = true;
        match validate_conversion_cards(state, seat, spec, cards, as_card) {
            Ok(_) => return Ok(()),
            Err(err) => last_err = Some(err),
        }
    }
    if matched_any {
        Err(last_err.unwrap_or(ActionError::InvalidSkillChoice(skill_id)))
    } else {
        Err(ActionError::InvalidSkillChoice(skill_id))
    }
}

/// Compute authoritative `Virtual Card` conversion hints for `PromptKind::RespondCard`.
pub(crate) fn compute_respond_usable_skills(
    state: &GameState,
    seat: Seat,
    respond_kind: RespondKind,
    required_cards: &[CardKind],
) -> Vec<RespondSkillHint> {
    let mut out = Vec::new();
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
        let eligible_cards = eligible_conversion_cards(state, seat, spec);
        if eligible_cards.len() < usize::from(spec.card_count) {
            continue;
        }
        out.push(RespondSkillHint {
            skill_id: spec.skill_id,
            source: spec.source,
            equip_slot: spec.equip_slot,
            output_kind: spec.output_kind,
            card_count: spec.card_count,
            eligible_cards,
        });
    }
    out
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
                        if spec.same_suit_pair && card_def(pool[i]).suit != card_def(pool[j]).suit {
                            continue;
                        }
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
}

/// Pick up to one representative pair per distinct 2-card virtual color outcome
/// (`Red+Red -> Red`, `Black+Black -> Black`, `Red+Black -> Colorless`) in a single O(n) pass.
fn representative_two_card_pairs(pool: &[CardId]) -> FixedVec<[CardId; 2], 3> {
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
    let mut pairs = FixedVec::new();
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

/// Pick up to one canonical representative same-suit pair per suit (Spade/Heart/Club/Diamond)
/// so both Black and Red virtual trick colors are always tested and represented.
fn representative_same_suit_pairs(pool: &[CardId]) -> FixedVec<[CardId; 2], 4> {
    let mut first: [Option<CardId>; 4] = [None; 4];
    let mut second: [Option<CardId>; 4] = [None; 4];
    for &c in pool {
        let idx = match card_def(c).suit {
            Suit::Spade => 0,
            Suit::Heart => 1,
            Suit::Club => 2,
            Suit::Diamond => 3,
        };
        if first[idx].is_none() {
            first[idx] = Some(c);
        } else if second[idx].is_none() {
            second[idx] = Some(c);
        }
    }
    let mut pairs = FixedVec::new();
    for s in 0..4 {
        if let (Some(a), Some(b)) = (first[s], second[s]) {
            pairs.push([a, b]);
        }
    }
    pairs
}

fn targets_for_conversion_play(
    state: &GameState,
    seat: Seat,
    play: &CardPlay,
    allow_halberd: bool,
) -> Vec<Vec<Seat>> {
    let Some(rule) = play_spec_for_card(state, seat, play, allow_halberd) else {
        return Vec::new();
    };
    match rule {
        TargetRule::SelfOnly | TargetRule::AutoAll => {
            if play_spec_has_legal_play(state, seat, play, allow_halberd) {
                vec![Vec::new()]
            } else {
                Vec::new()
            }
        }
        TargetRule::Explicit { max, .. } => {
            let mut valid = FixedVec::<Seat, 8>::new();
            for &t in alive_seats_in_order(state, seat).iter() {
                if is_valid_card_target(state, seat, play, t) {
                    valid.push(t);
                }
            }
            let vt = valid.as_slice();
            let mut out = Vec::new();
            for &t in vt {
                out.push(vec![t]);
            }
            if max >= 2 {
                let mut pairs = 0usize;
                'pair_loop: for i in 0..vt.len() {
                    for j in (i + 1)..vt.len() {
                        out.push(vec![vt[i], vt[j]]);
                        pairs += 1;
                        if pairs >= 28 {
                            break 'pair_loop;
                        }
                    }
                }
            }
            if max >= 3 {
                let mut triples = 0usize;
                'triple_loop: for i in 0..vt.len() {
                    for j in (i + 1)..vt.len() {
                        for k in (j + 1)..vt.len() {
                            out.push(vec![vt[i], vt[j], vt[k]]);
                            triples += 1;
                            if triples >= 16 {
                                break 'triple_loop;
                            }
                        }
                    }
                }
            }
            out
        }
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
        let allow_halberd = spec.source == SkillSource::General;
        if let Some(hint) = build_conversion_skill_hint(state, seat, spec, pool, allow_halberd) {
            hints.push(hint);
        }
    }
    crate::engine::skills::collect_active_skill_hints(state, seat, &mut hints);
    hints
}

fn build_conversion_skill_hint(
    state: &GameState,
    seat: Seat,
    spec: &VirtualConversionSpec,
    pool: Vec<CardId>,
    allow_halberd: bool,
) -> Option<UsableSkillHint> {
    let need = usize::from(spec.card_count);
    if spec.output_kind.is_slash() {
        if !can_use_slash_in_play_phase(state, seat) {
            return None;
        }
        let dummy_slash = CardPlay::from_virtual(spec.output_kind, &[], Some(spec.skill_id));
        let mut in_range_targets = Vec::new();
        let mut out_of_range_targets = Vec::new();
        for &t in alive_seats_in_order(state, seat).iter() {
            if t == seat
                || crate::engine::skills::is_card_target_immune(state, seat, &dummy_slash, t)
            {
                continue;
            }
            if in_attack_range(state, seat, t) {
                in_range_targets.push(t);
            } else {
                out_of_range_targets.push(t);
            }
        }

        let p = &state.players[seat.index()];
        let tianyi_won = p.tianyi_state == crate::state::TianyiState::Won;
        let zhaxiang_active = p.zhaxiang_slash_bonus > 0;

        let (eligible_cards, range_bypass, valid_targets, range_bypass_targets) =
            if tianyi_won || (spec.skill_id == SkillId::Wusheng && zhaxiang_active) {
                (
                    pool,
                    RangeBypassRule::Always,
                    in_range_targets,
                    out_of_range_targets,
                )
            } else if spec.skill_id == SkillId::Wusheng {
                let has_diamond = pool.iter().any(|&c| card_def(c).suit == Suit::Diamond);
                if has_diamond && !out_of_range_targets.is_empty() {
                    if in_range_targets.is_empty() {
                        let diamonds: Vec<CardId> = pool
                            .into_iter()
                            .filter(|&c| card_def(c).suit == Suit::Diamond)
                            .collect();
                        (
                            diamonds,
                            RangeBypassRule::AnyCardDiamond,
                            Vec::new(),
                            out_of_range_targets,
                        )
                    } else {
                        (
                            pool,
                            RangeBypassRule::AnyCardDiamond,
                            in_range_targets,
                            out_of_range_targets,
                        )
                    }
                } else {
                    (pool, RangeBypassRule::Never, in_range_targets, Vec::new())
                }
            } else if zhaxiang_active {
                let red_count = pool
                    .iter()
                    .filter(|&&c| card_def(c).suit.color() == CardColor::Red)
                    .count();
                if red_count >= need && !out_of_range_targets.is_empty() {
                    if in_range_targets.is_empty() {
                        let reds: Vec<CardId> = pool
                            .into_iter()
                            .filter(|&c| card_def(c).suit.color() == CardColor::Red)
                            .collect();
                        (
                            reds,
                            RangeBypassRule::AllCardsRed,
                            Vec::new(),
                            out_of_range_targets,
                        )
                    } else {
                        (
                            pool,
                            RangeBypassRule::AllCardsRed,
                            in_range_targets,
                            out_of_range_targets,
                        )
                    }
                } else {
                    (pool, RangeBypassRule::Never, in_range_targets, Vec::new())
                }
            } else {
                (pool, RangeBypassRule::Never, in_range_targets, Vec::new())
            };

        if eligible_cards.len() < need {
            return None;
        }
        let total_reachable = valid_targets.len()
            + if range_bypass != RangeBypassRule::Never {
                range_bypass_targets.len()
            } else {
                0
            };
        if total_reachable == 0 {
            return None;
        }

        let base_max = 1u8
            .saturating_add(u8::from(tianyi_won))
            .min(total_reachable as u8);
        let (max_targets, card_target_cap_override) = if allow_halberd
            && need == 1
            && equip::active_weapon(state, seat) == Some(CardKind::Halberd)
            && state.zones.hand(seat).len() == 1
        {
            let sole_hand = state.zones.hand(seat)[0];
            if eligible_cards.contains(&sole_hand) {
                let play =
                    CardPlay::from_virtual(spec.output_kind, &[sole_hand], Some(spec.skill_id));
                let sole_reachable = alive_seats_in_order(state, seat)
                    .iter()
                    .copied()
                    .filter(|&t| is_valid_card_target(state, seat, &play, t))
                    .count();
                let halberd_max = 3u8
                    .saturating_add(u8::from(tianyi_won))
                    .min(sole_reachable as u8);
                if eligible_cards.len() == 1 {
                    (halberd_max, None)
                } else {
                    let ov = (halberd_max > base_max).then_some(CardTargetCapOverride {
                        card_id: sole_hand,
                        max_targets: halberd_max,
                    });
                    (base_max, ov)
                }
            } else {
                (base_max, None)
            }
        } else {
            (base_max, None)
        };

        return Some(UsableSkillHint {
            skill_id: spec.skill_id,
            source: spec.source,
            equip_slot: spec.equip_slot,
            wire_kind: SkillWireKind::UseCard,
            output_kind: Some(spec.output_kind),
            eligible_cards,
            min_cards: spec.card_count,
            max_cards: spec.card_count,
            card_count_rule: SkillCardCountRule::Fixed,
            same_suit: false,
            valid_targets,
            secondary_valid_targets: Vec::new(),
            min_targets: 1,
            max_targets,
            card_target_cap_override,
            ordered_targets: false,
            can_recast: false,
            range_bypass,
            range_bypass_targets,
            options: Vec::new(),
        });
    }

    if spec.same_suit_pair && need == 2 {
        let mut legal_suits = [false; 4];
        for pair in representative_same_suit_pairs(&pool).iter() {
            let play = CardPlay::from_virtual(spec.output_kind, pair, Some(spec.skill_id));
            if play_spec_has_legal_play(state, seat, &play, allow_halberd) {
                let idx = suit_index(card_def(pair[0]).suit);
                legal_suits[idx] = true;
            }
        }
        let eligible_cards: Vec<CardId> = pool
            .into_iter()
            .filter(|&c| legal_suits[suit_index(card_def(c).suit)])
            .collect();
        if eligible_cards.len() < 2 {
            return None;
        }
        return Some(UsableSkillHint {
            skill_id: spec.skill_id,
            source: spec.source,
            equip_slot: spec.equip_slot,
            wire_kind: SkillWireKind::UseCard,
            output_kind: Some(spec.output_kind),
            eligible_cards,
            min_cards: spec.card_count,
            max_cards: spec.card_count,
            card_count_rule: SkillCardCountRule::Fixed,
            same_suit: true,
            valid_targets: Vec::new(),
            secondary_valid_targets: Vec::new(),
            min_targets: 0,
            max_targets: 0,
            card_target_cap_override: None,
            ordered_targets: false,
            can_recast: false,
            range_bypass: RangeBypassRule::Never,
            range_bypass_targets: Vec::new(),
            options: Vec::new(),
        });
    }

    // 1-card trick conversions (`Huoji`, `Lianhuan`, `Qixi`): all eligible cards share identical
    // target/color legality.
    let rep = CardPlay::from_virtual(spec.output_kind, &[pool[0]], Some(spec.skill_id));
    let rule = play_spec_for_card(state, seat, &rep, allow_halberd)?;
    match rule {
        TargetRule::SelfOnly | TargetRule::AutoAll => {
            if !play_spec_has_legal_play(state, seat, &rep, allow_halberd) {
                return None;
            }
            Some(UsableSkillHint {
                skill_id: spec.skill_id,
                source: spec.source,
                equip_slot: spec.equip_slot,
                wire_kind: SkillWireKind::UseCard,
                output_kind: Some(spec.output_kind),
                eligible_cards: pool,
                min_cards: spec.card_count,
                max_cards: spec.card_count,
                card_count_rule: SkillCardCountRule::Fixed,
                same_suit: false,
                valid_targets: Vec::new(),
                secondary_valid_targets: Vec::new(),
                min_targets: 0,
                max_targets: 0,
                card_target_cap_override: None,
                ordered_targets: false,
                can_recast: spec.allow_recast,
                range_bypass: RangeBypassRule::Never,
                range_bypass_targets: Vec::new(),
                options: Vec::new(),
            })
        }
        TargetRule::Explicit {
            min,
            max,
            can_recast,
        } => {
            let valid_targets: Vec<Seat> = alive_seats_in_order(state, seat)
                .iter()
                .copied()
                .filter(|&t| is_valid_card_target(state, seat, &rep, t))
                .collect();
            let clamped_max = max.min(valid_targets.len() as u8);
            let effective_recast = can_recast && spec.allow_recast;
            if clamped_max == 0 && !effective_recast {
                return None;
            }
            Some(UsableSkillHint {
                skill_id: spec.skill_id,
                source: spec.source,
                equip_slot: spec.equip_slot,
                wire_kind: SkillWireKind::UseCard,
                output_kind: Some(spec.output_kind),
                eligible_cards: pool,
                min_cards: spec.card_count,
                max_cards: spec.card_count,
                card_count_rule: SkillCardCountRule::Fixed,
                same_suit: false,
                valid_targets,
                secondary_valid_targets: Vec::new(),
                min_targets: if clamped_max > 0 { min } else { 0 },
                max_targets: clamped_max,
                card_target_cap_override: None,
                ordered_targets: false,
                can_recast: effective_recast,
                range_bypass: RangeBypassRule::Never,
                range_bypass_targets: Vec::new(),
                options: Vec::new(),
            })
        }
        TargetRule::CollateralPair => None,
    }
}

#[inline]
fn suit_index(suit: Suit) -> usize {
    match suit {
        Suit::Spade => 0,
        Suit::Heart => 1,
        Suit::Club => 2,
        Suit::Diamond => 3,
    }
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
        let Some(spec) = play_conversion_spec(hint.skill_id) else {
            continue;
        };
        let pool = eligible_conversion_cards(state, seat, spec);
        let need = usize::from(spec.card_count);
        if pool.len() < need {
            continue;
        }
        match need {
            1 => {
                let allow_halberd = spec.source == SkillSource::General;
                let mut added = 0usize;
                'single: for &c in &pool {
                    if spec.allow_recast {
                        out.push(Action::UseCard {
                            cards: vec![c],
                            targets: Vec::new(),
                            as_card: Some(spec.output_kind),
                            recast: true,
                            skill_id: Some(spec.skill_id),
                        });
                        added += 1;
                        if added >= 32 {
                            break 'single;
                        }
                    }
                    let play = CardPlay::from_virtual(spec.output_kind, &[c], Some(spec.skill_id));
                    let target_sets =
                        targets_for_conversion_play(state, seat, &play, allow_halberd);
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
                let cap = if spec.same_suit_pair { 16 } else { 32 };
                enumerate_two_card_conversions(
                    state,
                    seat,
                    spec,
                    &pool,
                    spec.same_suit_pair,
                    cap,
                    out,
                );
            }
            _ => {}
        }
    }
}

/// Emit representative 2-card pairs first (per-suit when `same_suit_pair`, or per-color
/// outcome otherwise) followed by remaining distinct pairs up to `cap`, preserving deterministic
/// enumeration order.
fn enumerate_two_card_conversions(
    state: &GameState,
    seat: Seat,
    spec: &VirtualConversionSpec,
    pool: &[CardId],
    same_suit_pair: bool,
    cap: usize,
    out: &mut Vec<Action>,
) {
    let allow_halberd = spec.source == SkillSource::General;
    let same_suit_reps;
    let color_reps;
    let reps: &[[CardId; 2]] = if same_suit_pair {
        same_suit_reps = representative_same_suit_pairs(pool);
        same_suit_reps.as_slice()
    } else {
        color_reps = representative_two_card_pairs(pool);
        color_reps.as_slice()
    };

    let mut added = 0usize;
    let mut emit_pair = |pair: [CardId; 2]| -> bool {
        let play = CardPlay::from_virtual(spec.output_kind, &pair, Some(spec.skill_id));
        for targets in targets_for_conversion_play(state, seat, &play, allow_halberd) {
            out.push(Action::UseCard {
                cards: vec![pair[0], pair[1]],
                targets,
                as_card: Some(spec.output_kind),
                recast: false,
                skill_id: Some(spec.skill_id),
            });
            added += 1;
            if added >= cap {
                return true;
            }
        }
        false
    };

    for &pair in reps {
        if emit_pair(pair) {
            return;
        }
    }
    for i in 0..pool.len() {
        for j in (i + 1)..pool.len() {
            if same_suit_pair && card_def(pool[i]).suit != card_def(pool[j]).suit {
                continue;
            }
            let pair = [pool[i], pool[j]];
            if reps.contains(&pair) {
                continue;
            }
            if emit_pair(pair) {
                return;
            }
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
    if armed.0 >= crate::types::SEAT_COUNT || victim.0 >= crate::types::SEAT_COUNT {
        return false;
    }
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
    if let Some(&bad) = targets.iter().find(|t| t.0 >= crate::types::SEAT_COUNT) {
        return Err(ActionError::InvalidTargetSelection(format!(
            "target {bad:?} is out of range"
        )));
    }
    let (play, allow_halberd) = if let Some(sid) = skill_id {
        // Thin UseCard bridge for dual-mode Guose (stays in active-skill module).
        if sid == SkillId::Guose {
            if recast {
                return Err(ActionError::InvalidCardSelection(
                    "Guose Indulgence cannot be recasted".into(),
                ));
            }
            if let Some(k) = as_card
                && k != CardKind::Indulgence
            {
                return Err(ActionError::InvalidCardSelection(format!(
                    "Guose only converts into Indulgence, got {k:?}"
                )));
            }
            if let Some(&bad) = cards.iter().find(|c| c.index() >= CARD_COUNT) {
                return Err(ActionError::InvalidCardSelection(format!(
                    "card {bad:?} is out of range"
                )));
            }
            return crate::engine::skills::validate_active_skill(
                state,
                actor,
                SkillId::Guose,
                cards,
                targets,
                Some(0),
            )
            .unwrap_or(Err(ActionError::InvalidSkillChoice(SkillId::Guose)));
        }
        let Some(spec) = play_conversion_spec(sid) else {
            return Err(ActionError::InvalidSkillChoice(sid));
        };
        if !seat_owns_conversion_skill(state, actor, spec) {
            return Err(ActionError::InvalidSkillChoice(sid));
        }
        if recast && !spec.allow_recast {
            return Err(ActionError::InvalidCardSelection(
                "recast cannot be combined with a conversion skill".into(),
            ));
        }
        let play = validate_conversion_cards(state, actor, spec, cards, as_card)?;
        (play, spec.source == SkillSource::General)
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
        if state.zones.try_zone_of(card_id) != Some(Zone::Hand(actor)) {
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
    if let Some(&bad) = cards.iter().find(|c| c.index() >= CARD_COUNT) {
        return Err(ActionError::InvalidCardSelection(format!(
            "card {bad:?} is out of range"
        )));
    }
    if let Some(&bad) = targets.iter().find(|t| t.0 >= crate::types::SEAT_COUNT) {
        return Err(ActionError::InvalidTargetSelection(format!(
            "target {bad:?} is out of range"
        )));
    }
    if let Some(res) =
        crate::engine::skills::validate_active_skill(state, actor, skill_id, cards, targets, option)
    {
        return res;
    }
    if option.is_some() {
        return Err(ActionError::InvalidSkillChoice(skill_id));
    }
    let Some(spec) = play_conversion_spec(skill_id) else {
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
    if skill_id == Some(SkillId::Guose) {
        crate::engine::skills::apply_active_skill(
            state,
            actor,
            SkillId::Guose,
            &cards,
            &targets,
            Some(0),
            sink,
        );
        return;
    }
    let play = if let Some(sid) = skill_id {
        let Some(spec) = play_conversion_spec(sid) else {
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
            if targets.len() > base_max_without_halberd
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
