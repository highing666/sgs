//! Unified stack-only `Copy` `Decision` seam for prompt metadata, wire `Prompt`
//! materialization, zero-allocation live `Action` validation, and bounded deterministic
//! legal-action enumeration.
//!
//! All 11 frozen `PromptKind` semantics live here as a single source of truth so
//! `current_prompt`, `project_view`, `project_god_view`, `validate_action`,
//! `legal_actions`, and `apply_action` cannot drift apart.

use crate::deck::card_def;
use crate::engine::{card_play, request_card, skills, triggers};
use crate::protocol::{
    Action, ActionError, CardAssignment, CardView, ChooseOptionReason, ChooseZoneReason,
    DyingContext, EquipZoneCardView, JudgeCardView, NullifyContext, Prompt, PromptKind,
    PromptOption, PromptOptionKey, RespondKind, RespondReason, ZoneCardPick,
};
use crate::skills::{SkillId, Timing};
use crate::state::{
    AxeStage, BladeStage, ChooseZoneStage, DoubleSwordsStage, DraftStage, Frame, GameState,
    LordChainStage, QunSkillState, RequestCardFrame, RequestCardKind, SingleTrickStage,
    SkillActionState, TriggerStage,
};
use crate::types::{
    CARD_COUNT, CardColor, CardId, CardKind, CardMask, EquipSlot, EquipSlotMask, FixedVec,
    GeneralId, HiddenHandSlot, JudgeCard, MatchStatus, Phase, PromptId, SEAT_COUNT, Seat, Zone,
};
use crate::view::resolve_blind_hand_slot;

// =============================================================================
// Stack-Only `Copy` Card Pool
// =============================================================================

/// Stack-only, `Copy`, `CardMask`-backed selectable card pool with guaranteed
/// membership/iteration consistency and zero heap allocation on membership checks.
#[derive(Copy, Clone, Debug)]
pub(crate) enum CardPool {
    /// O(1) full `Hand(seat)` check; iterates in `state.zones.hand(seat)` order.
    Hand(Seat),
    /// O(1) full `Hand(seat)` + `EquipmentZone(seat, slot)` for slots in `equip_slot_mask`.
    /// Iterates hand first, then `EquipSlot::ALL` filtered by `equip_slot_mask`.
    HandAndEquip {
        seat: Seat,
        equip_slot_mask: EquipSlotMask,
    },
    /// `CardMask`-backed filtered subset of `Hand(seat)` (and optionally `EquipmentZone(seat, *)`).
    /// O(1) membership and count via `CardMask`; iterates in hand-then-`EquipSlot::ALL` order.
    MaskedSeat {
        seat: Seat,
        include_equip: bool,
        mask: CardMask,
    },
    /// Small ordered inline pool (up to 8 cards; e.g. `AmazingGrace`, `Guanxing`, `Jizhi`).
    Ordered(FixedVec<CardId, 8>),
}

impl CardPool {
    /// Full `Hand(seat)` with O(1) zone membership checks.
    #[inline]
    pub(crate) const fn hand(seat: Seat) -> Self {
        Self::Hand(seat)
    }

    /// Full `Hand(seat)` plus all 4 `EquipmentZone(seat, *)` slots with O(1) zone checks.
    #[inline]
    pub(crate) const fn hand_and_equip(seat: Seat) -> Self {
        Self::HandAndEquip {
            seat,
            equip_slot_mask: EquipSlotMask::ALL,
        }
    }

    /// Full `Hand(seat)` plus `EquipmentZone(seat, slot)` filtered by `equip_slot_mask`.
    #[inline]
    pub(crate) const fn hand_and_equip_mask(seat: Seat, equip_slot_mask: EquipSlotMask) -> Self {
        Self::HandAndEquip {
            seat,
            equip_slot_mask,
        }
    }

    /// Inline predicate bitmask over `Hand(seat)` preserving exact hand order.
    pub(crate) fn hand_matching(
        state: &GameState,
        seat: Seat,
        mut predicate: impl FnMut(CardId) -> bool,
    ) -> Self {
        let mut mask = CardMask::EMPTY;
        for &c in state.zones.hand(seat) {
            if predicate(c) {
                mask.insert(c);
            }
        }
        Self::MaskedSeat {
            seat,
            include_equip: false,
            mask,
        }
    }

    /// Inline predicate bitmask over `Hand(seat)` and/or `EquipmentZone(seat, *)`,
    /// preserving exact hand-then-`EquipSlot::ALL` iteration order.
    pub(crate) fn hand_or_equip_matching(
        state: &GameState,
        seat: Seat,
        include_hand: bool,
        include_equip: bool,
        mut predicate: impl FnMut(CardId) -> bool,
    ) -> Self {
        let mut mask = CardMask::EMPTY;
        if include_hand {
            for &c in state.zones.hand(seat) {
                if predicate(c) {
                    mask.insert(c);
                }
            }
        }
        if include_equip {
            for slot in EquipSlot::ALL {
                if let Some(c) = state.zones.equip(seat, slot)
                    && predicate(c)
                {
                    mask.insert(c);
                }
            }
        }
        Self::MaskedSeat {
            seat,
            include_equip,
            mask,
        }
    }

    /// Small ordered inline pool from a slice (capacity 8).
    pub(crate) fn ordered(cards: &[CardId]) -> Self {
        let mut out = FixedVec::new();
        for &c in cards {
            let _ = out.try_push(c);
        }
        Self::Ordered(out)
    }

    /// Small ordered inline pool built from an iterator (capacity 8).
    pub(crate) fn ordered_from_iter(iter: impl IntoIterator<Item = CardId>) -> Self {
        let mut out = FixedVec::new();
        for c in iter {
            let _ = out.try_push(c);
        }
        Self::Ordered(out)
    }

    /// Single-card ordered inline pool.
    pub(crate) fn single(card_id: CardId) -> Self {
        let mut out = FixedVec::new();
        out.push(card_id);
        Self::Ordered(out)
    }

    /// O(1) membership test with zero heap allocation.
    #[inline]
    pub(crate) fn contains(self, state: &GameState, card_id: CardId) -> bool {
        let Some(zone) = state.zones.try_zone_of(card_id) else {
            return false;
        };
        match self {
            Self::Hand(seat) => zone == Zone::Hand(seat),
            Self::HandAndEquip {
                seat,
                equip_slot_mask,
            } => match zone {
                Zone::Hand(s) => s == seat,
                Zone::EquipmentZone(s, slot) => s == seat && equip_slot_mask.contains(slot),
                _ => false,
            },
            Self::MaskedSeat { mask, .. } => mask.contains(card_id),
            Self::Ordered(cards) => cards.contains(&card_id),
        }
    }

    /// O(1) pool cardinality with zero heap allocation.
    #[inline]
    pub(crate) fn len(self, state: &GameState) -> usize {
        match self {
            Self::Hand(seat) => state.zones.hand(seat).len(),
            Self::HandAndEquip {
                seat,
                equip_slot_mask,
            } => {
                let mut count = state.zones.hand(seat).len();
                for slot in EquipSlot::ALL {
                    if equip_slot_mask.contains(slot) && state.zones.equip(seat, slot).is_some() {
                        count += 1;
                    }
                }
                count
            }
            Self::MaskedSeat { mask, .. } => mask.count() as usize,
            Self::Ordered(cards) => cards.len(),
        }
    }

    /// Deterministic zero-allocation iteration matching `contains` 1-for-1.
    pub(crate) fn for_each(self, state: &GameState, mut f: impl FnMut(CardId)) {
        match self {
            Self::Hand(seat) => {
                for &c in state.zones.hand(seat) {
                    f(c);
                }
            }
            Self::HandAndEquip {
                seat,
                equip_slot_mask,
            } => {
                for &c in state.zones.hand(seat) {
                    f(c);
                }
                for slot in EquipSlot::ALL {
                    if equip_slot_mask.contains(slot)
                        && let Some(c) = state.zones.equip(seat, slot)
                    {
                        f(c);
                    }
                }
            }
            Self::MaskedSeat {
                seat,
                include_equip,
                mask,
            } => {
                for &c in state.zones.hand(seat) {
                    if mask.contains(c) {
                        f(c);
                    }
                }
                if include_equip {
                    for slot in EquipSlot::ALL {
                        if let Some(c) = state.zones.equip(seat, slot)
                            && mask.contains(c)
                        {
                            f(c);
                        }
                    }
                }
            }
            Self::Ordered(cards) => {
                for &c in cards.iter() {
                    f(c);
                }
            }
        }
    }

    /// Materialize the pool as an ordered `Vec<CardId>` (used only for wire `Prompt` / enumeration).
    pub(crate) fn to_vec(self, state: &GameState) -> Vec<CardId> {
        let mut out = Vec::with_capacity(self.len(state));
        self.for_each(state, |c| out.push(c));
        out
    }

    /// Materialize the pool as an ordered `Vec<CardView>` (used only for wire `Prompt`).
    pub(crate) fn to_card_views(self, state: &GameState) -> Vec<CardView> {
        let mut out = Vec::with_capacity(self.len(state));
        self.for_each(state, |c| out.push(CardView::from_card_id(c)));
        out
    }
}

// =============================================================================
// Supporting Stack-Only `Copy` Types & `ValidatedPick` Proof
// =============================================================================

/// Stack-only static option descriptor for `Decision::ChooseOption`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct StaticOption {
    pub index: u8,
    pub key: PromptOptionKey,
}

/// Stack-only `Copy` mirror of `NullifyContext` for `Decision::RespondCard`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct NullifyDecisionCtx {
    pub trick_kind: CardKind,
    pub target_seat: Option<Seat>,
    pub depth: u8,
    pub currently_effective: bool,
}

/// Stack-only `Copy` mirror of `DyingContext` for `Decision::RespondCard`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct DyingDecisionCtx {
    pub dying_seat: Seat,
    pub peaches_needed: u8,
    pub allow_alcohol: bool,
}

/// Zero-allocation proof returned by `decision::validate`, carrying the already-resolved
/// `HiddenHandSlot`, `EquipmentZone` slot, or filtered `JudgeZone` card for `Action::PickZoneCard`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum ValidatedPick {
    None,
    HandCard { card_id: CardId },
    EquipCard { slot: EquipSlot, card_id: CardId },
    JudgeCard { judge_card: JudgeCard },
}

impl ValidatedPick {
    #[inline]
    pub(crate) const fn card_id(self) -> Option<CardId> {
        match self {
            Self::None => None,
            Self::HandCard { card_id, .. } | Self::EquipCard { card_id, .. } => Some(card_id),
            Self::JudgeCard { judge_card, .. } => Some(judge_card.card_id),
        }
    }
}

// =============================================================================
// Unified Stack-Only `Copy` `Decision` Enum (All 11 Frozen `PromptKind` Semantics)
// =============================================================================

/// Declarative, stack-only `Copy` description of the active interactive decision.
#[derive(Copy, Clone, Debug)]
pub(crate) enum Decision {
    DraftLord {
        candidates: [GeneralId; 5],
    },
    DraftOther {
        candidates: [GeneralId; 3],
        lord_general: GeneralId,
    },
    PlayPhase,
    RespondCard {
        respond_kind: RespondKind,
        reason: RespondReason,
        required_cards: &'static [CardKind],
        min_count: u8,
        max_count: u8,
        allow_pass: bool,
        nullify_ctx: Option<NullifyDecisionCtx>,
        dying_ctx: Option<DyingDecisionCtx>,
        source_seat: Option<Seat>,
        target_seat: Option<Seat>,
    },
    ChooseZoneCard {
        target: Seat,
        allow_hand: bool,
        allow_equip: bool,
        allow_judge: bool,
        equip_slot_mask: EquipSlotMask,
        judge_cards: FixedVec<JudgeCard, 4>,
        reason: ChooseZoneReason,
    },
    GuanxingArrange {
        pool: CardPool,
    },
    DistributeCards {
        pool: CardPool,
        eligible_targets: FixedVec<Seat, 8>,
        max_targets: u8,
        min_assign: u8,
        max_assign: u8,
    },
    SelectCards {
        pool: CardPool,
        min_count: u8,
        max_count: u8,
        allow_pass: bool,
        reason: crate::protocol::SelectCardsReason,
        is_combinatorial: bool,
    },
    SelectTargets {
        eligible_targets: FixedVec<Seat, 8>,
        min_count: u8,
        max_count: u8,
        allow_pass: bool,
        reason: crate::protocol::SelectTargetsReason,
    },
    ChooseTriggerSkill {
        timing: Timing,
        options: FixedVec<SkillId, 8>,
    },
    ChooseOption {
        reason: ChooseOptionReason,
        options: FixedVec<StaticOption, 8>,
    },
}

impl Decision {
    // -------------------------------------------------------------------------
    // Fluent Declarative Constructors & Safe Defaults
    // -------------------------------------------------------------------------

    #[inline]
    pub(crate) const fn draft_lord(candidates: [GeneralId; 5]) -> Self {
        Self::DraftLord { candidates }
    }

    #[inline]
    pub(crate) const fn draft_other(candidates: [GeneralId; 3], lord_general: GeneralId) -> Self {
        Self::DraftOther {
            candidates,
            lord_general,
        }
    }

    #[inline]
    pub(crate) const fn play_phase() -> Self {
        Self::PlayPhase
    }

    /// Construct a `RespondCard` decision with safe defaults (`1..=1`, `allow_pass: true`).
    #[inline]
    pub(crate) const fn respond_card(
        respond_kind: RespondKind,
        reason: RespondReason,
        required_cards: &'static [CardKind],
    ) -> Self {
        Self::RespondCard {
            respond_kind,
            reason,
            required_cards,
            min_count: 1,
            max_count: 1,
            allow_pass: true,
            nullify_ctx: None,
            dying_ctx: None,
            source_seat: None,
            target_seat: None,
        }
    }

    #[inline]
    pub(crate) const fn with_nullify(
        mut self,
        trick_kind: CardKind,
        target_seat: Option<Seat>,
        depth: u8,
        currently_effective: bool,
    ) -> Self {
        if let Self::RespondCard { nullify_ctx, .. } = &mut self {
            *nullify_ctx = Some(NullifyDecisionCtx {
                trick_kind,
                target_seat,
                depth,
                currently_effective,
            });
        }
        self
    }

    #[inline]
    pub(crate) const fn with_dying(
        mut self,
        dying_seat: Seat,
        peaches_needed: u8,
        allow_alcohol: bool,
    ) -> Self {
        if let Self::RespondCard { dying_ctx, .. } = &mut self {
            *dying_ctx = Some(DyingDecisionCtx {
                dying_seat,
                peaches_needed,
                allow_alcohol,
            });
        }
        self
    }

    #[inline]
    pub(crate) const fn with_source(mut self, source: Option<Seat>) -> Self {
        if let Self::RespondCard { source_seat, .. } = &mut self {
            *source_seat = source;
        }
        self
    }

    #[inline]
    pub(crate) const fn with_target(mut self, target: Option<Seat>) -> Self {
        if let Self::RespondCard { target_seat, .. } = &mut self {
            *target_seat = target;
        }
        self
    }

    /// Construct a `ChooseZoneCard` decision with all zones initially disabled.
    #[inline]
    pub(crate) fn choose_zone_card(target: Seat, reason: ChooseZoneReason) -> Self {
        Self::ChooseZoneCard {
            target,
            allow_hand: false,
            allow_equip: false,
            allow_judge: false,
            equip_slot_mask: EquipSlotMask::EMPTY,
            judge_cards: FixedVec::new(),
            reason,
        }
    }

    #[inline]
    pub(crate) const fn with_hand(mut self, allow: bool) -> Self {
        if let Self::ChooseZoneCard { allow_hand, .. } = &mut self {
            *allow_hand = allow;
        }
        self
    }

    #[inline]
    pub(crate) const fn with_equip_mask(mut self, allow: bool, mask: EquipSlotMask) -> Self {
        if let Self::ChooseZoneCard {
            allow_equip,
            equip_slot_mask,
            ..
        } = &mut self
        {
            *allow_equip = allow;
            *equip_slot_mask = if allow { mask } else { EquipSlotMask::EMPTY };
        }
        self
    }

    /// Populate eligible equipment slots from `mask`, setting `allow_equip` true iff at least
    /// one masked slot is currently occupied on `target`.
    pub(crate) fn with_filtered_equips(mut self, state: &GameState, mask: EquipSlotMask) -> Self {
        if let Self::ChooseZoneCard {
            target,
            allow_equip,
            equip_slot_mask,
            ..
        } = &mut self
        {
            let has_any = !mask.is_empty()
                && EquipSlot::ALL
                    .iter()
                    .any(|&slot| mask.contains(slot) && state.zones.equip(*target, slot).is_some());
            *allow_equip = has_any;
            *equip_slot_mask = if has_any { mask } else { EquipSlotMask::EMPTY };
        }
        self
    }

    /// Include all cards currently in `target`'s `JudgeZone` when `allow` is true.
    pub(crate) fn with_all_judge(mut self, state: &GameState, allow: bool) -> Self {
        if let Self::ChooseZoneCard {
            target,
            allow_judge,
            judge_cards,
            ..
        } = &mut self
        {
            judge_cards.clear();
            *allow_judge = allow;
            if allow {
                judge_cards.extend_from_slice(state.zones.judge_zone(*target));
            }
        }
        self
    }

    /// Include a pre-filtered ordered list of `JudgeCard`s.
    pub(crate) fn with_filtered_judge(mut self, cards: FixedVec<JudgeCard, 4>) -> Self {
        if let Self::ChooseZoneCard {
            allow_judge,
            judge_cards,
            ..
        } = &mut self
        {
            *allow_judge = !cards.is_empty();
            *judge_cards = cards;
        }
        self
    }

    #[inline]
    pub(crate) const fn guanxing_arrange(pool: CardPool) -> Self {
        Self::GuanxingArrange { pool }
    }

    #[inline]
    pub(crate) const fn distribute_cards(
        pool: CardPool,
        eligible_targets: FixedVec<Seat, 8>,
        min_assign: u8,
        max_assign: u8,
    ) -> Self {
        Self::DistributeCards {
            pool,
            eligible_targets,
            max_targets: 0,
            min_assign,
            max_assign,
        }
    }

    #[inline]
    pub(crate) const fn max_targets(mut self, max: u8) -> Self {
        if let Self::DistributeCards { max_targets, .. } = &mut self {
            *max_targets = max;
        }
        self
    }

    /// Construct a `SelectCards` decision with safe defaults (`allow_pass: false`, `is_combinatorial: false`).
    #[inline]
    pub(crate) const fn select_cards(
        pool: CardPool,
        min_count: u8,
        max_count: u8,
        reason: crate::protocol::SelectCardsReason,
    ) -> Self {
        Self::SelectCards {
            pool,
            min_count,
            max_count,
            allow_pass: false,
            reason,
            is_combinatorial: false,
        }
    }

    /// Construct a `SelectTargets` decision with safe defaults (`allow_pass: false`).
    #[inline]
    pub(crate) const fn select_targets(
        eligible_targets: FixedVec<Seat, 8>,
        min_count: u8,
        max_count: u8,
        reason: crate::protocol::SelectTargetsReason,
    ) -> Self {
        Self::SelectTargets {
            eligible_targets,
            min_count,
            max_count,
            allow_pass: false,
            reason,
        }
    }

    #[inline]
    pub(crate) const fn allow_pass(mut self, allow: bool) -> Self {
        match &mut self {
            Self::SelectCards { allow_pass, .. }
            | Self::SelectTargets { allow_pass, .. }
            | Self::RespondCard { allow_pass, .. } => *allow_pass = allow,
            _ => {}
        }
        self
    }

    #[inline]
    pub(crate) const fn combinatorial(mut self, flag: bool) -> Self {
        if let Self::SelectCards {
            is_combinatorial, ..
        } = &mut self
        {
            *is_combinatorial = flag;
        }
        self
    }

    #[inline]
    pub(crate) const fn choose_trigger_skill(
        timing: Timing,
        options: FixedVec<SkillId, 8>,
    ) -> Self {
        Self::ChooseTriggerSkill { timing, options }
    }

    #[inline]
    pub(crate) fn single_trigger_skill(timing: Timing, skill_id: SkillId) -> Self {
        let mut options = FixedVec::new();
        options.push(skill_id);
        Self::ChooseTriggerSkill { timing, options }
    }

    #[inline]
    pub(crate) const fn choose_option(
        reason: ChooseOptionReason,
        options: FixedVec<StaticOption, 8>,
    ) -> Self {
        Self::ChooseOption { reason, options }
    }

    #[inline]
    pub(crate) fn choose_binary_option(
        reason: ChooseOptionReason,
        key0: PromptOptionKey,
        key1: PromptOptionKey,
    ) -> Self {
        let mut options = FixedVec::new();
        options.push(StaticOption {
            index: 0,
            key: key0,
        });
        options.push(StaticOption {
            index: 1,
            key: key1,
        });
        Self::ChooseOption { reason, options }
    }

    // -------------------------------------------------------------------------
    // Core Semantics: Label, Wire Materialization, Validation, Enumeration
    // -------------------------------------------------------------------------

    /// Static prompt label guaranteed by construction to match `Prompt::label()`.
    #[inline]
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::DraftLord { .. } => "DraftLord",
            Self::DraftOther { .. } => "DraftOther",
            Self::PlayPhase => "PlayPhase",
            Self::RespondCard { .. } => "RespondCard",
            Self::ChooseZoneCard { .. } => "ChooseZoneCard",
            Self::GuanxingArrange { .. } => "GuanxingArrange",
            Self::DistributeCards { .. } => "DistributeCards",
            Self::SelectCards { .. } => "SelectCards",
            Self::SelectTargets { .. } => "SelectTargets",
            Self::ChooseTriggerSkill { .. } => "ChooseTriggerSkill",
            Self::ChooseOption { .. } => "ChooseOption",
        }
    }

    /// On-demand materialization of the wire `PromptKind` DTO.
    fn materialize_kind(self, state: &GameState, seat: Seat) -> PromptKind {
        match self {
            Self::DraftLord { candidates } => PromptKind::DraftLord {
                candidates: candidates.to_vec(),
            },
            Self::DraftOther {
                candidates,
                lord_general,
            } => PromptKind::DraftOther {
                candidates: candidates.to_vec(),
                lord_general,
            },
            Self::PlayPhase => PromptKind::PlayPhase {
                playable_cards: card_play::compute_playable_cards(state, seat),
                usable_skills: card_play::compute_usable_skills(state, seat),
            },
            Self::RespondCard {
                respond_kind,
                reason,
                required_cards,
                min_count,
                max_count,
                allow_pass,
                nullify_ctx,
                dying_ctx,
                source_seat,
                target_seat,
            } => PromptKind::RespondCard {
                respond_kind,
                reason,
                required_cards: required_cards.to_vec(),
                selectable_cards: compute_respond_selectable_cards(
                    state,
                    seat,
                    required_cards,
                    dying_ctx,
                ),
                usable_skills: card_play::compute_respond_usable_skills(
                    state,
                    seat,
                    respond_kind,
                    required_cards,
                ),
                min_count,
                max_count,
                allow_pass,
                nullify_ctx: nullify_ctx.map(|c| NullifyContext {
                    trick_kind: c.trick_kind,
                    target_seat: c.target_seat,
                    depth: c.depth,
                    currently_effective: c.currently_effective,
                }),
                dying_ctx: dying_ctx.map(|c| DyingContext {
                    dying_seat: c.dying_seat,
                    peaches_needed: c.peaches_needed,
                    allow_alcohol: c.allow_alcohol,
                }),
                source_seat,
                target_seat,
            },
            Self::ChooseZoneCard {
                target,
                allow_hand,
                allow_equip,
                allow_judge,
                equip_slot_mask,
                judge_cards,
                reason,
            } => {
                let hand_slots = if allow_hand {
                    (0..state.pending_blind_map.len())
                        .map(|i| HiddenHandSlot(i as u8))
                        .collect()
                } else {
                    Vec::new()
                };
                let equips = if allow_equip {
                    EquipSlot::ALL
                        .iter()
                        .filter(|&&slot| equip_slot_mask.contains(slot))
                        .filter_map(|&slot| {
                            state
                                .zones
                                .equip(target, slot)
                                .map(|card_id| EquipZoneCardView {
                                    slot,
                                    card: CardView::from_card_id(card_id),
                                })
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                let judge_zone = if allow_judge {
                    judge_cards
                        .iter()
                        .map(|jc| JudgeCardView {
                            card: CardView::from_card_id(jc.card_id),
                            virtual_as: jc.virtual_as,
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                PromptKind::ChooseZoneCard {
                    target,
                    hand_slots,
                    equips,
                    judge_zone,
                    allow_hand,
                    allow_equip,
                    allow_judge,
                    reason,
                }
            }
            Self::GuanxingArrange { pool } => PromptKind::GuanxingArrange {
                cards: pool.to_card_views(state),
            },
            Self::DistributeCards {
                pool,
                eligible_targets,
                max_targets,
                min_assign,
                max_assign,
            } => PromptKind::DistributeCards {
                cards: pool.to_card_views(state),
                eligible_targets: eligible_targets.as_slice().to_vec(),
                max_targets,
                min_assign,
                max_assign,
            },
            Self::SelectCards {
                pool,
                min_count,
                max_count,
                allow_pass,
                reason,
                is_combinatorial,
            } => PromptKind::SelectCards {
                min_count,
                max_count,
                allow_pass,
                selectable_cards: pool.to_vec(state),
                reason,
                is_combinatorial,
            },
            Self::SelectTargets {
                eligible_targets,
                min_count,
                max_count,
                allow_pass,
                reason,
            } => PromptKind::SelectTargets {
                min_count,
                max_count,
                allow_pass,
                eligible_targets: eligible_targets.as_slice().to_vec(),
                reason,
            },
            Self::ChooseTriggerSkill { timing, options } => PromptKind::ChooseTriggerSkill {
                timing,
                options: options
                    .iter()
                    .map(|&sid| triggers::trigger_skill_option(sid))
                    .collect(),
            },
            Self::ChooseOption { reason, options } => PromptKind::ChooseOption {
                reason,
                options: options
                    .iter()
                    .map(|opt| PromptOption {
                        index: opt.index,
                        key: opt.key,
                    })
                    .collect(),
            },
        }
    }

    /// Zero-allocation (on `Ok`) validation of `action` against this `Decision`.
    fn validate_action(
        self,
        state: &GameState,
        seat: Seat,
        action: &Action,
    ) -> Result<ValidatedPick, ActionError> {
        match self {
            Self::DraftLord { candidates } => validate_draft_pick(action, &candidates),
            Self::DraftOther { candidates, .. } => validate_draft_pick(action, &candidates),
            Self::PlayPhase => {
                validate_play_phase(state, seat, action)?;
                Ok(ValidatedPick::None)
            }
            Self::RespondCard {
                respond_kind,
                required_cards,
                min_count,
                max_count,
                allow_pass,
                dying_ctx,
                ..
            } => match action {
                Action::Pass if allow_pass => Ok(ValidatedPick::None),
                Action::Pass => Err(ActionError::PassNotAllowed),
                Action::SubmitResponse {
                    cards,
                    as_card,
                    skill_id,
                } => {
                    if let Some(sid) = *skill_id {
                        card_play::validate_response_conversion(
                            state,
                            seat,
                            sid,
                            respond_kind,
                            required_cards,
                            cards,
                            *as_card,
                        )?;
                        return Ok(ValidatedPick::None);
                    }
                    if state.players[seat.index()].hand_cards_banned_until_turn_end {
                        return Err(ActionError::InvalidCardSelection(
                            "hand cards are banned until TurnEnd".into(),
                        ));
                    }
                    let len = cards.len();
                    if len < usize::from(min_count) || len > usize::from(max_count) {
                        return Err(ActionError::CardCountOutOfRange {
                            min: min_count,
                            max: max_count,
                            actual: len as u8,
                        });
                    }
                    for (i, &c) in cards.iter().enumerate() {
                        if cards[..i].contains(&c) {
                            return Err(ActionError::DuplicateCard(c));
                        }
                        if state.zones.try_zone_of(c) != Some(Zone::Hand(seat)) {
                            return Err(ActionError::InvalidCardSelection(format!(
                                "card {c:?} is not in {seat:?}'s hand"
                            )));
                        }
                    }
                    let Some(&first) = cards.first() else {
                        return Ok(ValidatedPick::None);
                    };
                    let def = card_def(first);
                    let effective_kind = as_card.unwrap_or(def.kind);
                    if effective_kind != def.kind {
                        return Err(ActionError::InvalidCardSelection(format!(
                            "cannot treat {:?} as {effective_kind:?} without a skill",
                            def.kind
                        )));
                    }
                    if !required_cards.contains(&effective_kind) {
                        return Err(ActionError::InvalidCardSelection(format!(
                            "card {effective_kind:?} does not match required {required_cards:?}"
                        )));
                    }
                    if let Some(dying) = dying_ctx
                        && effective_kind == CardKind::Alcohol
                        && !dying.allow_alcohol
                    {
                        return Err(ActionError::InvalidCardSelection(
                            "only the dying seat may use Alcohol".into(),
                        ));
                    }
                    Ok(ValidatedPick::None)
                }
                _ => Err(ActionError::WrongActionForPrompt),
            },
            Self::ChooseZoneCard {
                target,
                allow_hand,
                allow_equip,
                allow_judge,
                equip_slot_mask,
                judge_cards,
                ..
            } => match action {
                Action::PickZoneCard { pick } => match *pick {
                    ZoneCardPick::Hand { slot } => {
                        if !allow_hand {
                            return Err(ActionError::InvalidZonePick(
                                "hand pick not allowed".into(),
                            ));
                        }
                        let Some(card_id) = resolve_blind_hand_slot(state, slot) else {
                            return Err(ActionError::InvalidZonePick(format!(
                                "invalid hidden hand slot {slot:?}"
                            )));
                        };
                        Ok(ValidatedPick::HandCard { card_id })
                    }
                    ZoneCardPick::Equip { slot } => {
                        if !allow_equip {
                            return Err(ActionError::InvalidZonePick(
                                "equip pick not allowed".into(),
                            ));
                        }
                        let Some(card_id) = state.zones.equip(target, slot) else {
                            return Err(ActionError::InvalidZonePick(format!(
                                "equip slot {slot:?} is empty"
                            )));
                        };
                        if !equip_slot_mask.contains(slot) {
                            return Err(ActionError::InvalidZonePick(format!(
                                "equip slot {slot:?} is not eligible for this pick"
                            )));
                        }
                        Ok(ValidatedPick::EquipCard { slot, card_id })
                    }
                    ZoneCardPick::Judge { index } => {
                        if !allow_judge {
                            return Err(ActionError::InvalidZonePick(
                                "judge pick not allowed".into(),
                            ));
                        }
                        let Some(&judge_card) = judge_cards.get(usize::from(index)) else {
                            return Err(ActionError::InvalidZonePick(format!(
                                "judge index {index} out of bounds"
                            )));
                        };
                        if state.zones.zone_of(judge_card.card_id) != Zone::JudgeZone(target) {
                            return Err(ActionError::InvalidZonePick(format!(
                                "judge card at index {index} is no longer in {target:?}'s judge zone"
                            )));
                        }
                        Ok(ValidatedPick::JudgeCard { judge_card })
                    }
                },
                _ => Err(ActionError::WrongActionForPrompt),
            },
            Self::GuanxingArrange { pool } => match action {
                Action::SubmitGuanxing { top, bottom } => {
                    if top.len() + bottom.len() != pool.len(state) {
                        return Err(ActionError::InvalidCardSelection(
                            "guanxing card count mismatch".into(),
                        ));
                    }
                    let mut seen = CardMask::EMPTY;
                    for &c in top.iter().chain(bottom.iter()) {
                        if c.index() >= CARD_COUNT {
                            return Err(ActionError::InvalidCardSelection(format!(
                                "card {c:?} is not in guanxing pool"
                            )));
                        }
                        if seen.contains(c) {
                            return Err(ActionError::DuplicateCard(c));
                        }
                        if !pool.contains(state, c) {
                            return Err(ActionError::InvalidCardSelection(format!(
                                "card {c:?} is not in guanxing pool"
                            )));
                        }
                        seen.insert(c);
                    }
                    Ok(ValidatedPick::None)
                }
                _ => Err(ActionError::WrongActionForPrompt),
            },
            Self::DistributeCards {
                pool,
                eligible_targets,
                max_targets,
                min_assign,
                max_assign,
            } => match action {
                Action::SubmitDistribution { assignments } => {
                    let len = assignments.len();
                    if len < usize::from(min_assign) || len > usize::from(max_assign) {
                        return Err(ActionError::CardCountOutOfRange {
                            min: min_assign,
                            max: max_assign,
                            actual: len as u8,
                        });
                    }
                    let mut seen_cards = CardMask::EMPTY;
                    let mut distinct_targets_mask: u8 = 0;
                    for assignment in assignments {
                        if assignment.card_id.index() >= CARD_COUNT {
                            return Err(ActionError::InvalidCardSelection(format!(
                                "card {:?} is not eligible for distribution",
                                assignment.card_id
                            )));
                        }
                        if seen_cards.contains(assignment.card_id) {
                            return Err(ActionError::DuplicateCard(assignment.card_id));
                        }
                        if !pool.contains(state, assignment.card_id) {
                            return Err(ActionError::InvalidCardSelection(format!(
                                "card {:?} is not eligible for distribution",
                                assignment.card_id
                            )));
                        }
                        seen_cards.insert(assignment.card_id);
                        if assignment.target.0 >= SEAT_COUNT
                            || !eligible_targets.contains(&assignment.target)
                            || !state.players[assignment.target.index()].alive
                        {
                            return Err(ActionError::InvalidTargetSelection(format!(
                                "{:?} is not an eligible alive distribution target",
                                assignment.target
                            )));
                        }
                        distinct_targets_mask |= 1u8 << assignment.target.0;
                    }
                    if max_targets > 0
                        && distinct_targets_mask.count_ones() > u32::from(max_targets)
                    {
                        return Err(ActionError::InvalidTargetSelection(format!(
                            "assigned to {} distinct targets, max allowed is {max_targets}",
                            distinct_targets_mask.count_ones()
                        )));
                    }
                    Ok(ValidatedPick::None)
                }
                _ => Err(ActionError::WrongActionForPrompt),
            },
            Self::SelectCards {
                pool,
                min_count,
                max_count,
                allow_pass,
                ..
            } => match action {
                Action::Pass if allow_pass => Ok(ValidatedPick::None),
                Action::Pass => Err(ActionError::PassNotAllowed),
                Action::ConfirmCards { cards } => {
                    let len = cards.len();
                    if len < usize::from(min_count) || len > usize::from(max_count) {
                        return Err(ActionError::CardCountOutOfRange {
                            min: min_count,
                            max: max_count,
                            actual: len as u8,
                        });
                    }
                    let mut seen = CardMask::EMPTY;
                    for &c in cards {
                        if c.index() >= CARD_COUNT {
                            return Err(ActionError::InvalidCardSelection(format!(
                                "card {c:?} is not selectable"
                            )));
                        }
                        if seen.contains(c) {
                            return Err(ActionError::DuplicateCard(c));
                        }
                        if !pool.contains(state, c) {
                            return Err(ActionError::InvalidCardSelection(format!(
                                "card {c:?} is not selectable"
                            )));
                        }
                        seen.insert(c);
                    }
                    Ok(ValidatedPick::None)
                }
                _ => Err(ActionError::WrongActionForPrompt),
            },
            Self::SelectTargets {
                eligible_targets,
                min_count,
                max_count,
                allow_pass,
                ..
            } => match action {
                Action::Pass if allow_pass => Ok(ValidatedPick::None),
                Action::Pass => Err(ActionError::PassNotAllowed),
                Action::ConfirmTargets { targets } => {
                    let len = targets.len();
                    if len < usize::from(min_count) || len > usize::from(max_count) {
                        return Err(ActionError::InvalidTargetSelection(
                            "count out of range".into(),
                        ));
                    }
                    let mut seen_mask: u8 = 0;
                    for &t in targets {
                        if t.0 >= SEAT_COUNT {
                            return Err(ActionError::InvalidTargetSelection(format!(
                                "invalid target {t:?}"
                            )));
                        }
                        let bit = 1u8 << t.0;
                        if (seen_mask & bit) != 0 || !eligible_targets.contains(&t) {
                            return Err(ActionError::InvalidTargetSelection(format!(
                                "invalid target {t:?}"
                            )));
                        }
                        seen_mask |= bit;
                    }
                    Ok(ValidatedPick::None)
                }
                _ => Err(ActionError::WrongActionForPrompt),
            },
            Self::ChooseTriggerSkill { options, .. } => match action {
                Action::Pass => Ok(ValidatedPick::None),
                Action::TriggerSkill { skill_id } => {
                    if options.contains(skill_id) {
                        Ok(ValidatedPick::None)
                    } else {
                        Err(ActionError::InvalidSkillChoice(*skill_id))
                    }
                }
                _ => Err(ActionError::WrongActionForPrompt),
            },
            Self::ChooseOption { options, .. } => match action {
                Action::SelectOption { option_index } => {
                    if options.iter().any(|o| o.index == *option_index) {
                        Ok(ValidatedPick::None)
                    } else {
                        Err(ActionError::InvalidOptionIndex(*option_index))
                    }
                }
                _ => Err(ActionError::WrongActionForPrompt),
            },
        }
    }

    /// Bounded deterministic enumeration of legal `Action`s for this `Decision`.
    fn enumerate_legal(self, state: &GameState, seat: Seat, out: &mut Vec<Action>) {
        match self {
            Self::DraftLord { candidates } => {
                for general_id in candidates {
                    out.push(Action::PickGeneral { general_id });
                }
            }
            Self::DraftOther { candidates, .. } => {
                for general_id in candidates {
                    out.push(Action::PickGeneral { general_id });
                }
            }
            Self::PlayPhase => {
                let playable_cards = card_play::compute_playable_cards(state, seat);
                let usable_skills = card_play::compute_usable_skills(state, seat);
                card_play::enumerate_play_phase_legal_actions(
                    state,
                    seat,
                    &playable_cards,
                    &usable_skills,
                    out,
                );
            }
            Self::RespondCard {
                respond_kind,
                required_cards,
                min_count,
                max_count,
                allow_pass,
                dying_ctx,
                ..
            } => {
                if min_count == 1 && max_count == 1 {
                    for card_id in
                        compute_respond_selectable_cards(state, seat, required_cards, dying_ctx)
                    {
                        out.push(Action::SubmitResponse {
                            cards: vec![card_id],
                            as_card: None,
                            skill_id: None,
                        });
                    }
                }
                card_play::enumerate_response_conversions(
                    state,
                    seat,
                    respond_kind,
                    required_cards,
                    out,
                );
                if allow_pass {
                    out.push(Action::Pass);
                }
            }
            Self::ChooseZoneCard {
                target,
                allow_hand,
                allow_equip,
                allow_judge,
                equip_slot_mask,
                judge_cards,
                ..
            } => {
                if allow_hand {
                    for i in 0..state.pending_blind_map.len() {
                        out.push(Action::PickZoneCard {
                            pick: ZoneCardPick::Hand {
                                slot: HiddenHandSlot(i as u8),
                            },
                        });
                    }
                }
                if allow_equip {
                    for slot in EquipSlot::ALL {
                        if equip_slot_mask.contains(slot)
                            && state.zones.equip(target, slot).is_some()
                        {
                            out.push(Action::PickZoneCard {
                                pick: ZoneCardPick::Equip { slot },
                            });
                        }
                    }
                }
                if allow_judge {
                    for idx in 0..judge_cards.len() {
                        out.push(Action::PickZoneCard {
                            pick: ZoneCardPick::Judge { index: idx as u8 },
                        });
                    }
                }
            }
            Self::GuanxingArrange { pool } => {
                let ids = pool.to_vec(state);
                out.push(Action::SubmitGuanxing {
                    top: ids.clone(),
                    bottom: Vec::new(),
                });
                if !ids.is_empty() {
                    out.push(Action::SubmitGuanxing {
                        top: Vec::new(),
                        bottom: ids.clone(),
                    });
                }
                if ids.len() >= 2 {
                    let mut rev = ids.clone();
                    rev.reverse();
                    out.push(Action::SubmitGuanxing {
                        top: rev,
                        bottom: Vec::new(),
                    });
                    let mid = ids.len() / 2;
                    out.push(Action::SubmitGuanxing {
                        top: ids[..mid].to_vec(),
                        bottom: ids[mid..].to_vec(),
                    });
                    out.push(Action::SubmitGuanxing {
                        top: ids[1..].to_vec(),
                        bottom: vec![ids[0]],
                    });
                }
            }
            Self::DistributeCards {
                pool,
                eligible_targets,
                max_targets,
                min_assign,
                max_assign,
            } => {
                let cards = pool.to_vec(state);
                let mut alive_targets = FixedVec::<Seat, 8>::new();
                for &t in eligible_targets.iter() {
                    if state.players[t.index()].alive {
                        alive_targets.push(t);
                    }
                }
                let min = usize::from(min_assign);
                let max = usize::from(max_assign).min(cards.len());

                if min == 0 {
                    out.push(Action::SubmitDistribution {
                        assignments: Vec::new(),
                    });
                }
                if !alive_targets.is_empty() && cards.len() >= min.max(1) {
                    let cap = 16usize;
                    if min <= 1 && max >= 1 {
                        for &target in alive_targets.iter().take(4) {
                            if out.len() >= cap {
                                break;
                            }
                            out.push(Action::SubmitDistribution {
                                assignments: vec![CardAssignment {
                                    card_id: cards[0],
                                    target,
                                }],
                            });
                        }
                    }
                    let count = if min > 1 { min } else { max };
                    if count >= 2 && cards.len() >= count {
                        for &target in alive_targets.iter().take(2) {
                            if out.len() >= cap {
                                break;
                            }
                            out.push(Action::SubmitDistribution {
                                assignments: cards[..count]
                                    .iter()
                                    .map(|&card_id| CardAssignment { card_id, target })
                                    .collect(),
                            });
                        }
                        if (max_targets == 0 || max_targets >= 2)
                            && alive_targets.len() >= 2
                            && out.len() < cap
                        {
                            out.push(Action::SubmitDistribution {
                                assignments: cards[..count]
                                    .iter()
                                    .enumerate()
                                    .map(|(i, &card_id)| CardAssignment {
                                        card_id,
                                        target: alive_targets.as_slice()[i % 2],
                                    })
                                    .collect(),
                            });
                        }
                    }
                }
            }
            Self::SelectCards {
                pool,
                min_count,
                max_count,
                allow_pass,
                is_combinatorial,
                ..
            } => {
                if allow_pass {
                    out.push(Action::Pass);
                }
                let selectable = pool.to_vec(state);
                let min = usize::from(min_count);
                let max = usize::from(max_count);
                if is_combinatorial {
                    if selectable.len() >= min {
                        out.push(Action::ConfirmCards {
                            cards: selectable[..min].to_vec(),
                        });
                    }
                } else {
                    let mut cur = Vec::new();
                    enumerate_combinations(&selectable, 0, min, max, &mut cur, out, 64);
                }
            }
            Self::SelectTargets {
                eligible_targets,
                min_count,
                max_count,
                allow_pass,
                ..
            } => {
                if allow_pass {
                    out.push(Action::Pass);
                }
                let targets = eligible_targets.as_slice();
                let min = usize::from(min_count);
                let max = usize::from(max_count).min(targets.len());
                if min <= 1 && max >= 1 {
                    for &t in targets {
                        out.push(Action::ConfirmTargets { targets: vec![t] });
                    }
                }
                if max >= 2 {
                    let mut added = 0usize;
                    'pairs: for i in 0..targets.len() {
                        for j in (i + 1)..targets.len() {
                            out.push(Action::ConfirmTargets {
                                targets: vec![targets[i], targets[j]],
                            });
                            added += 1;
                            if added >= 16 {
                                break 'pairs;
                            }
                        }
                    }
                    if max >= 3 && targets.len() >= max {
                        out.push(Action::ConfirmTargets {
                            targets: targets[..max].to_vec(),
                        });
                    }
                }
            }
            Self::ChooseTriggerSkill { options, .. } => {
                for &skill_id in options.iter() {
                    out.push(Action::TriggerSkill { skill_id });
                }
                out.push(Action::Pass);
            }
            Self::ChooseOption { options, .. } => {
                for opt in options.iter() {
                    out.push(Action::SelectOption {
                        option_index: opt.index,
                    });
                }
            }
        }
    }
}

// =============================================================================
// Active Decision Handle & 3 Crate-Internal Entry Points
// =============================================================================

/// Zero-allocation `Copy` handle for the active interactive decision on `state.stack`.
#[derive(Copy, Clone, Debug)]
pub(crate) struct ActiveDecision {
    pub prompt_id: PromptId,
    pub seat: Seat,
    pub prompt_label: &'static str,
    decision: Decision,
}

impl ActiveDecision {
    /// Materialize the full wire `Prompt` DTO on demand.
    pub(crate) fn materialize_prompt(self, state: &GameState) -> Prompt {
        Prompt {
            id: self.prompt_id,
            seat: self.seat,
            kind: self.decision.materialize_kind(state, self.seat),
        }
    }

    /// Build the public `GameEvent::ResponsePassed` when `Action::Pass` is submitted
    /// on a `RespondCard` or `Lord Skill` response window (zero heap allocations).
    pub(crate) fn pass_response_event(self, state: &GameState) -> Option<crate::events::GameEvent> {
        match self.decision {
            Decision::RespondCard {
                reason,
                nullify_ctx,
                dying_ctx,
                target_seat,
                ..
            } => Some(crate::events::GameEvent::ResponsePassed {
                seat: self.seat,
                reason,
                target_seat: dying_ctx
                    .map(|d| d.dying_seat)
                    .or_else(|| nullify_ctx.and_then(|n| n.target_seat))
                    .or(target_seat),
                trick_kind: nullify_ctx.map(|n| n.trick_kind),
            }),
            Decision::ChooseTriggerSkill { options, .. }
                if options.iter().any(|&sid| sid == SkillId::Songwei) =>
            {
                let target_seat =
                    skills::find_lord_with_skill(state, SkillId::Songwei).or(Some(Seat::LORD));
                Some(crate::events::GameEvent::ResponsePassed {
                    seat: self.seat,
                    reason: RespondReason::Songwei,
                    target_seat,
                    trick_kind: None,
                })
            }
            _ => None,
        }
    }
}

/// Inspect the active decision without allocating a wire `Prompt`.
///
/// Covers all 16 core continuation frames and all 6 General skill modules.
pub(crate) fn inspect(state: &GameState) -> Option<ActiveDecision> {
    if !state.pending.is_active() {
        return None;
    }
    let seat = state.pending.seat;
    let top = state.stack.last()?;
    let decision = frame_decision(state, seat, &top.frame)?;
    Some(ActiveDecision {
        prompt_id: state.pending.prompt_id,
        seat,
        prompt_label: decision.label(),
        decision,
    })
}

/// Validate `action` against the live awaiting continuation frame with strictly zero
/// heap allocation on `Ok`, returning the inspected `Copy` `ActiveDecision` and `ValidatedPick`.
pub(crate) fn validate(
    state: &GameState,
    action: &Action,
) -> Result<(ActiveDecision, ValidatedPick), ActionError> {
    if state.status == MatchStatus::Finished {
        return Err(ActionError::MatchAlreadyFinished);
    }
    let active = inspect(state).ok_or(ActionError::NoActivePrompt)?;
    let pick = active
        .decision
        .validate_action(state, active.seat, action)?;
    Ok((active, pick))
}

/// Enumerate bounded deterministic legal `Action`s for the active `Decision`.
pub(crate) fn enumerate_legal(state: &GameState, out: &mut Vec<Action>) {
    out.clear();
    let Some(active) = inspect(state) else {
        return;
    };
    active.decision.enumerate_legal(state, active.seat, out);
}

// =============================================================================
// Single-Source Mapping for All Interactive Continuation Frames
// =============================================================================

fn frame_decision(state: &GameState, seat: Seat, frame: &Frame) -> Option<Decision> {
    match frame {
        Frame::Draft(f) => Some(match f.stage {
            DraftStage::LordPick => Decision::draft_lord(f.lord_candidates),
            DraftStage::OthersPick { next_seat } => {
                let pool_idx = usize::from(next_seat - 1);
                Decision::draft_other(f.other_pools[pool_idx], f.lord_general)
            }
        }),
        Frame::Phase(f) => match f.phase {
            Phase::Play => Some(Decision::play_phase()),
            Phase::Discard => {
                let required = f.discard_required;
                let exempt = state.players[f.seat.index()].exempt_from_hand_limit;
                let pool = CardPool::hand_matching(state, f.seat, |c| !exempt.contains(c));
                let count = pool.len(state);
                let is_combinatorial = count > usize::from(required) && required > 1 && count >= 5;
                Some(
                    Decision::select_cards(
                        pool,
                        required,
                        required,
                        crate::protocol::SelectCardsReason::DiscardPhase,
                    )
                    .combinatorial(is_combinatorial),
                )
            }
            _ => None,
        },
        Frame::TriggerWindow(f) if f.stage == TriggerStage::AwaitChoice => {
            let options = triggers::collect_awaiting_trigger_skills(state, f);
            Some(Decision::choose_trigger_skill(f.timing, options))
        }
        Frame::ChooseZoneCard(f) if f.stage == ChooseZoneStage::Prompt => Some(
            Decision::choose_zone_card(f.target, f.reason)
                .with_hand(f.allow_hand)
                .with_equip_mask(f.allow_equip, EquipSlotMask::from_bits(f.equip_slot_mask))
                .with_all_judge(state, f.allow_judge),
        ),
        Frame::Dying(f) => {
            let allow_alcohol = seat == f.dying_seat;
            let peaches_needed = (1 - state.players[f.dying_seat.index()].hp).max(0) as u8;
            let required_cards: &'static [CardKind] = if allow_alcohol {
                &[CardKind::Peach, CardKind::Alcohol]
            } else {
                &[CardKind::Peach]
            };
            Some(
                Decision::respond_card(RespondKind::Use, RespondReason::Dying, required_cards)
                    .with_dying(f.dying_seat, peaches_needed, allow_alcohol)
                    .with_source(f.damage_source)
                    .with_target(Some(f.dying_seat)),
            )
        }
        Frame::Nullify(f) => Some(
            Decision::respond_card(
                RespondKind::Use,
                RespondReason::Nullification,
                &[CardKind::Nullification],
            )
            .with_nullify(f.trick_kind, f.target_seat, f.depth, f.currently_effective)
            .with_source(f.source_seat)
            .with_target(f.target_seat),
        ),
        Frame::Retrial(f) => {
            let allow_hand = !state.players[f.retrier.index()].hand_cards_banned_until_turn_end;
            let pool = CardPool::hand_or_equip_matching(
                state,
                f.retrier,
                allow_hand,
                f.allow_equip,
                |c| !f.black_only || card_def(c).suit.color() == CardColor::Black,
            );
            Some(
                Decision::select_cards(pool, 1, 1, crate::protocol::SelectCardsReason::Retrial)
                    .allow_pass(true),
            )
        }
        Frame::MultiTrick(f) if f.card_play.kind == CardKind::AmazingGrace => {
            let pool = CardPool::ordered_from_iter(
                f.amazing_grace_pool
                    .iter()
                    .copied()
                    .filter(|&c| state.zones.zone_of(c) == Zone::ProcessingZone),
            );
            Some(Decision::select_cards(
                pool,
                1,
                1,
                crate::protocol::SelectCardsReason::AmazingGrace,
            ))
        }
        Frame::SingleTrick(f) => match f.stage {
            SingleTrickStage::FireAttackAwaitShow => Some(Decision::select_cards(
                CardPool::hand(f.target),
                1,
                1,
                crate::protocol::SelectCardsReason::FireAttackShow,
            )),
            SingleTrickStage::FireAttackAwaitDiscard { shown_suit } => {
                let pool =
                    CardPool::hand_matching(state, f.user, |c| card_def(c).suit == shown_suit);
                Some(
                    Decision::select_cards(
                        pool,
                        1,
                        1,
                        crate::protocol::SelectCardsReason::FireAttackDiscard,
                    )
                    .allow_pass(true),
                )
            }
            _ => None,
        },
        Frame::Pindian(_) => Some(Decision::select_cards(
            CardPool::hand(seat),
            1,
            1,
            crate::protocol::SelectCardsReason::Pindian,
        )),
        Frame::RequestCard(f) => Some(
            Decision::respond_card(
                f.respond_kind,
                derive_request_card_reason(state, f),
                request_card::required_cards_slice(f.card_kind),
            )
            .with_source(f.source_seat)
            .with_target(f.target_seat),
        ),
        Frame::EightDiagram(_) => Some(Decision::single_trigger_skill(
            Timing::CardUsing,
            SkillId::EightDiagram,
        )),
        Frame::DoubleSwords(f) => Some(match f.stage {
            DoubleSwordsStage::ChooseOption => Decision::choose_binary_option(
                ChooseOptionReason::DoubleSwordsChoice,
                PromptOptionKey::DiscardHandCard,
                PromptOptionKey::AttackerDrawCard,
            ),
            DoubleSwordsStage::SelectDiscard => Decision::select_cards(
                CardPool::hand(f.target),
                1,
                1,
                crate::protocol::SelectCardsReason::DoubleSwordsDiscard,
            ),
        }),
        Frame::Blade(f) if f.stage == BladeStage::AskTrigger => Some(
            Decision::single_trigger_skill(Timing::CardUsing, SkillId::Blade),
        ),
        Frame::Axe(f) => Some(match f.stage {
            AxeStage::AskTrigger => Decision::single_trigger_skill(Timing::CardUsing, SkillId::Axe),
            AxeStage::SelectDiscard => {
                let pool = CardPool::hand_and_equip_mask(
                    f.user,
                    EquipSlotMask::ALL.without(EquipSlot::Weapon),
                );
                let is_combinatorial = pool.len(state) >= 6;
                Decision::select_cards(pool, 2, 2, crate::protocol::SelectCardsReason::AxeForceHit)
                    .allow_pass(true)
                    .combinatorial(is_combinatorial)
            }
        }),
        Frame::LordChain(f) if f.stage == LordChainStage::AskTrigger => Some(
            Decision::single_trigger_skill(Timing::CardUsing, f.skill_id),
        ),
        Frame::SkillAction(f) => skills::skill_action_decision(state, f),
        _ => None,
    }
}

// =============================================================================
// Internal Helpers
// =============================================================================

fn compute_respond_selectable_cards(
    state: &GameState,
    seat: Seat,
    required_cards: &[CardKind],
    dying_ctx: Option<DyingDecisionCtx>,
) -> Vec<CardId> {
    if state.players[seat.index()].hand_cards_banned_until_turn_end {
        return Vec::new();
    }
    let mut out = Vec::new();
    for &card_id in state.zones.hand(seat) {
        let kind = card_def(card_id).kind;
        if !required_cards.contains(&kind) {
            continue;
        }
        if let Some(dying) = dying_ctx
            && kind == CardKind::Alcohol
            && !dying.allow_alcohol
        {
            continue;
        }
        out.push(card_id);
    }
    out
}

/// Derive `RespondReason` from the immediate non-interrupted parent frame below `RequestCard`
/// on `state.stack` so `RequestCardFrame` and `GameState::state_hash()` stay 100% replay-compatible.
fn derive_request_card_reason(state: &GameState, req: &RequestCardFrame) -> RespondReason {
    let stack = state.stack.as_slice();
    if let Some(parent) = stack.iter().rev().skip(1).find(|entry| !entry.interrupted) {
        match &parent.frame {
            Frame::Slash(_) => return RespondReason::Slash,
            Frame::SingleTrick(st) => {
                return if st.card_play.kind == CardKind::Collateral {
                    RespondReason::Collateral
                } else {
                    RespondReason::Duel
                };
            }
            Frame::MultiTrick(mt) => {
                return if mt.card_play.kind == CardKind::ArcheryAttack {
                    RespondReason::ArcheryAttack
                } else {
                    RespondReason::SavageAssault
                };
            }
            Frame::Blade(_) => return RespondReason::Blade,
            Frame::LordChain(lc) => {
                return if lc.skill_id == SkillId::Hujia {
                    RespondReason::Hujia
                } else {
                    RespondReason::Jijiang
                };
            }
            Frame::SkillAction(sa)
                if matches!(
                    sa.state,
                    SkillActionState::Qun(QunSkillState::LuanwuAwaitSlash { .. })
                ) =>
            {
                return RespondReason::Luanwu;
            }
            _ => {}
        }
    }
    match req.card_kind {
        RequestCardKind::Jink => RespondReason::Slash,
        RequestCardKind::Slash => match req.respond_kind {
            RespondKind::Use => RespondReason::Collateral,
            RespondKind::Respond | RespondKind::Discard => RespondReason::Duel,
        },
    }
}

fn validate_draft_pick(
    action: &Action,
    candidates: &[GeneralId],
) -> Result<ValidatedPick, ActionError> {
    match action {
        Action::PickGeneral { general_id } if candidates.contains(general_id) => {
            Ok(ValidatedPick::None)
        }
        Action::PickGeneral { .. } => Err(ActionError::InvalidCardSelection(
            "general not in pool".into(),
        )),
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

fn validate_play_phase(state: &GameState, seat: Seat, action: &Action) -> Result<(), ActionError> {
    match action {
        Action::EndPlayPhase => Ok(()),
        Action::UseCard {
            cards,
            targets,
            as_card,
            recast,
            skill_id,
        } => card_play::validate_play_phase_use_card(
            state, seat, cards, targets, *as_card, *recast, *skill_id,
        ),
        Action::UseActiveSkill {
            skill_id,
            cards,
            targets,
            option,
        } => card_play::validate_play_phase_active_skill(
            state, seat, *skill_id, cards, targets, *option,
        ),
        _ => Err(ActionError::WrongActionForPrompt),
    }
}

fn enumerate_combinations(
    pool: &[CardId],
    start: usize,
    min: usize,
    max: usize,
    cur: &mut Vec<CardId>,
    out: &mut Vec<Action>,
    cap: usize,
) {
    if out.len() >= cap {
        return;
    }
    if cur.len() >= min && cur.len() <= max {
        out.push(Action::ConfirmCards { cards: cur.clone() });
        if out.len() >= cap {
            return;
        }
    }
    if cur.len() == max {
        return;
    }
    for i in start..pool.len() {
        cur.push(pool[i]);
        enumerate_combinations(pool, i + 1, min, max, cur, out, cap);
        cur.pop();
        if out.len() >= cap {
            return;
        }
    }
}
