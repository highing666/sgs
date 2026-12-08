use serde::{Deserialize, Serialize};

use crate::deck::card_def;
use crate::skills::{SkillId, Timing};
use crate::types::{
    CardColor, CardId, CardKind, EquipSlot, Gender, GeneralId, HiddenHandSlot, Kingdom,
    MatchResult, MatchStatus, Phase, PromptId, Rank, Role, SEAT_COUNT, Seat, SpecialPileKind, Suit,
};

/// Scope for projecting a `PlayerView` (ADR-0002).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum ViewerScope {
    Seat(Seat),
    PublicObserver,
}

/// Public view of a physical card when it is visible to the viewer.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct CardView {
    pub id: CardId,
    pub kind: CardKind,
    pub suit: Suit,
    pub rank: Rank,
    pub color: CardColor,
}

impl CardView {
    pub fn from_card_id(id: CardId) -> Self {
        let def = card_def(id);
        Self {
            id,
            kind: def.kind,
            suit: def.suit,
            rank: def.rank,
            color: def.suit.color(),
        }
    }
}

/// Public card entry in `Processing Zone` (physical card plus optional `Virtual Card` name).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ProcessingCardView {
    pub card: CardView,
    pub virtual_as: Option<CardKind>,
}

/// Public card entry in a seat's `Judge Zone`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct JudgeCardView {
    pub card: CardView,
    pub virtual_as: CardKind,
}

/// Public card entry in a seat's `Equipment Zone` inside `PromptKind::ChooseZoneCard`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct EquipZoneCardView {
    pub slot: EquipSlot,
    pub card: CardView,
}

/// Public view of a seat's four `Equipment Zone` slots.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct EquipSlotsView {
    pub weapon: Option<CardView>,
    pub armor: Option<CardView>,
    pub offensive_horse: Option<CardView>,
    pub defensive_horse: Option<CardView>,
}

/// Public/scoped view of a `Special Pile` on a seat's general card.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct SpecialPileView {
    pub kind: SpecialPileKind,
    pub count: u16,
    /// `None` when hidden from the viewer (e.g., another seat's Qianxun pile).
    pub visible_cards: Option<Vec<CardView>>,
}

/// Public indicator of which seat currently owns the active `Prompt`.
/// Deliberately omits `is_ai` and private options (ADR-0002 & spec §2.2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ActiveDecisionView {
    pub seat: Seat,
    pub prompt_id: PromptId,
    pub prompt_label: String,
}

/// Public information for one seat in `PlayerView`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct SeatPublicView {
    pub seat: Seat,
    pub general: Option<GeneralId>,
    pub kingdom: Option<Kingdom>,
    pub gender: Option<Gender>,
    pub hp: i8,
    pub max_hp: i8,
    pub alive: bool,
    /// Count only — NEVER carries another seat's hidden `CardId`s.
    pub hand_count: u16,
    pub equips: EquipSlotsView,
    pub judge_zone: Vec<JudgeCardView>,
    pub special_piles: Vec<SpecialPileView>,
    pub chained: bool,
    pub turned_over: bool,
    pub drunk: bool,
    pub skills_sealed: bool,
    pub hand_cards_banned: bool,
    /// Computed discard-phase `Hand` limit (`0` while general is hidden during `Drafting`).
    pub max_hand_size: u16,
    /// `Some` ONLY for Lord, self, dead seats, or after `MatchStatus::Finished`.
    pub role: Option<Role>,
    /// Precomputed by `sgs-core` pure uncached distance query for the viewer.
    pub distance_from_me: Option<u8>,
    /// Precomputed by `sgs-core` pure uncached attack-range query for the viewer.
    pub in_my_attack_range: bool,
}

/// Strictly isolated per-seat view projected by `sgs-core` (ADR-0002).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct PlayerView {
    #[cfg_attr(feature = "ts-rs", ts(type = "number"))]
    pub match_id: u64,
    #[cfg_attr(feature = "ts-rs", ts(type = "number"))]
    pub frame_seq: u64,
    pub turn_count: u16,
    pub round: u16,
    pub status: MatchStatus,
    pub result: Option<MatchResult>,
    pub active_turn_seat: Seat,
    pub active_phase: Option<Phase>,
    /// Count only — NEVER exposes draw pile card order.
    pub draw_pile_count: u16,
    pub discard_pile_count: u16,
    pub discard_pile_top: Vec<CardView>,
    pub processing_zone: Vec<ProcessingCardView>,
    pub active_decision: Option<ActiveDecisionView>,
    pub seats: [SeatPublicView; SEAT_COUNT as usize],
    pub viewer_seat: Option<Seat>,
    pub my_role: Option<Role>,
    /// Empty for `PublicObserver` or dead players before `MatchStatus::Finished`.
    pub my_hand: Vec<CardView>,
    /// `Some` only for the unique active decision seat.
    pub my_prompt: Option<Prompt>,
}

/// Full-information seat view used exclusively in post-game `GodView` replay.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct SeatGodView {
    pub seat: Seat,
    pub role: Role,
    pub general: GeneralId,
    pub kingdom: Kingdom,
    pub gender: Gender,
    pub hp: i8,
    pub max_hp: i8,
    pub alive: bool,
    pub hand: Vec<CardView>,
    pub equips: EquipSlotsView,
    pub judge_zone: Vec<JudgeCardView>,
    pub special_piles: Vec<SpecialPileView>,
    pub chained: bool,
    pub turned_over: bool,
    pub drunk: bool,
    pub skills_sealed: bool,
    pub hand_cards_banned: bool,
    pub max_hand_size: u16,
}

/// Unredacted full-state view for post-game replay inspection only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct GodView {
    #[cfg_attr(feature = "ts-rs", ts(type = "number"))]
    pub match_id: u64,
    #[cfg_attr(feature = "ts-rs", ts(type = "number"))]
    pub frame_seq: u64,
    #[cfg_attr(feature = "ts-rs", ts(type = "number"))]
    pub state_hash: u64,
    pub turn_count: u16,
    pub round: u16,
    pub status: MatchStatus,
    pub result: Option<MatchResult>,
    pub active_turn_seat: Seat,
    pub active_phase: Option<Phase>,
    pub draw_pile: Vec<CardView>,
    pub discard_pile: Vec<CardView>,
    pub processing_zone: Vec<ProcessingCardView>,
    pub active_decision: Option<ActiveDecisionView>,
    pub seats: [SeatGodView; SEAT_COUNT as usize],
}

// =============================================================================
// 11 Frozen Semantic Atomic Prompt / Action Protocol Types (Spec 04 §2.3)
// =============================================================================

/// Distinguishes general skills from equipment skills in `PlayPhase` prompts.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum SkillSource {
    General,
    Equipment,
}

/// Target selection hint for a playable card during `PlayPhase`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct PlayableCardHint {
    pub card_id: CardId,
    pub min_targets: u8,
    pub max_targets: u8,
    pub valid_targets: Vec<Seat>,
    /// For two-step targets like Collateral `(weapon_holder, attack_target)`.
    pub secondary_targets: Vec<CollateralTargetHint>,
    pub can_recast: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct CollateralTargetHint {
    pub weapon_holder: Seat,
    pub valid_slash_targets: Vec<Seat>,
}

/// Wire `Action` variant emitted when confirming a `PlayPhase` skill.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum SkillWireKind {
    UseCard,
    UseActiveSkill,
}

/// Dynamic card-count constraint for a `PlayPhase` skill.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum SkillCardCountRule {
    /// Fixed inclusive card count range `[min_cards, max_cards]`.
    Fixed,
    /// Required card count equals `|hand_count(t1) - hand_count(t2)|` (e.g. `Dimeng`).
    TargetHandDiff,
}

/// Dynamic card-dependent attack-range bypass rule for `Virtual Card` `Slash` skills.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum RangeBypassRule {
    /// No range bypass; only `valid_targets` are eligible.
    Never,
    /// Unconditional range bypass (e.g. `Tianyi` Won or `Wusheng` under `Zhaxiang`).
    Always,
    /// Range bypass applies iff every selected card is Red (e.g. `Spear`/`Longdan` under `Zhaxiang`).
    AllCardsRed,
    /// Range bypass applies iff any selected card is Diamond (e.g. `Wusheng` Diamond vs Heart).
    AnyCardDiamond,
}

/// Per-card `max_targets` override when selecting a specific card unlocks extra targets
/// (e.g. `Halberd` + `Wusheng` selecting the sole remaining `Hand` card vs a Red `Equipment Zone` card).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct CardTargetCapOverride {
    pub card_id: CardId,
    pub max_targets: u8,
}

/// Per-mode option hint for multi-mode `PlayPhase` skills (e.g. `Guose`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct SkillOptionHint {
    pub option: u8,
    pub eligible_cards: Vec<CardId>,
    pub valid_targets: Vec<Seat>,
}

/// Active or `Virtual Card` conversion skill available during `PlayPhase`
/// (equipment active skills carry `equip_slot`), carrying complete server-computed
/// legality in a single `PlayerView` snapshot (ADR-0005).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct UsableSkillHint {
    pub skill_id: SkillId,
    pub source: SkillSource,
    pub equip_slot: Option<EquipSlot>,
    pub wire_kind: SkillWireKind,
    /// Output `CardKind` for `UseCard` `Virtual Card` conversions (`None` for `UseActiveSkill`).
    pub output_kind: Option<CardKind>,
    pub eligible_cards: Vec<CardId>,
    pub min_cards: u8,
    pub max_cards: u8,
    pub card_count_rule: SkillCardCountRule,
    /// True when all selected cards must share the same suit (e.g. `Luanji`).
    pub same_suit: bool,
    pub valid_targets: Vec<Seat>,
    /// Slot-2 target pool when `ordered_targets` is true and slot 2 has asymmetric legality
    /// (e.g. `Lijian` `[t1_defender, t2_duel_user]`). Empty when slot 2 shares `valid_targets`.
    pub secondary_valid_targets: Vec<Seat>,
    pub min_targets: u8,
    pub max_targets: u8,
    /// Optional per-card `max_targets` override (e.g. `Halberd` + `Wusheng` sole `Hand` card).
    pub card_target_cap_override: Option<CardTargetCapOverride>,
    pub ordered_targets: bool,
    pub can_recast: bool,
    pub range_bypass: RangeBypassRule,
    /// Additional targets unlocked when `range_bypass` is satisfied.
    pub range_bypass_targets: Vec<Seat>,
    /// Per-mode options for multi-mode skills (e.g. `Guose`); empty for single-mode skills.
    pub options: Vec<SkillOptionHint>,
}

impl UsableSkillHint {
    /// Convenience constructor for standard single-mode `General` `UseActiveSkill` hints.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn active_general(
        skill_id: SkillId,
        eligible_cards: Vec<CardId>,
        min_cards: u8,
        max_cards: u8,
        valid_targets: Vec<Seat>,
        min_targets: u8,
        max_targets: u8,
    ) -> Self {
        Self {
            skill_id,
            source: SkillSource::General,
            equip_slot: None,
            wire_kind: SkillWireKind::UseActiveSkill,
            output_kind: None,
            eligible_cards,
            min_cards,
            max_cards,
            card_count_rule: SkillCardCountRule::Fixed,
            same_suit: false,
            valid_targets,
            secondary_valid_targets: Vec::new(),
            min_targets,
            max_targets,
            card_target_cap_override: None,
            ordered_targets: false,
            can_recast: false,
            range_bypass: RangeBypassRule::Never,
            range_bypass_targets: Vec::new(),
            options: Vec::new(),
        }
    }
}

/// Semantic distinction between `Use`, `Respond`, and `Discard` in `RespondCard`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum RespondKind {
    Use,
    Respond,
    Discard,
}

/// Structured cause of a `PromptKind::RespondCard` window.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum RespondReason {
    Slash,
    Duel,
    SavageAssault,
    ArcheryAttack,
    Collateral,
    Blade,
    Luanwu,
    Nullification,
    Dying,
    Hujia,
    Jijiang,
    Songwei,
}

/// `Virtual Card` conversion skill available inside `PromptKind::RespondCard`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct RespondSkillHint {
    pub skill_id: SkillId,
    pub source: SkillSource,
    pub equip_slot: Option<EquipSlot>,
    pub output_kind: CardKind,
    pub card_count: u8,
    pub eligible_cards: Vec<CardId>,
}

/// Extra context for nested Nullification windows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct NullifyContext {
    pub trick_kind: CardKind,
    pub target_seat: Option<Seat>,
    pub depth: u8,
    pub currently_effective: bool,
}

/// Extra context for Dying Peach / self-Alcohol windows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct DyingContext {
    pub dying_seat: Seat,
    pub peaches_needed: u8,
    pub allow_alcohol: bool,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum ChooseZoneReason {
    Snatch,
    Dismantlement,
    IceSword,
    KylinBow,
    #[default]
    SkillPick,
    Fankui,
    Tuxi,
    QiaobianDraw,
    QiaobianMove,
    Liyu,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum SelectCardsReason {
    DiscardPhase,
    Pindian,
    FireAttackShow,
    FireAttackDiscard,
    AxeForceHit,
    DoubleSwordsDiscard,
    AmazingGrace,
    Retrial,
    QiaobianSkip,
    YijueShow,
    TieqiDiscard,
    LiuliDiscard,
    JizhiDiscard,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum SelectTargetsReason {
    SkillTarget,
    TransferTarget,
    CancelTarget,
    Fangzhu,
    Jieming,
    Tuxi,
    QiaobianDraw,
    QiaobianMoveSource,
    QiaobianMoveDest,
    YajiaoGive,
    Lianying,
    QuhuDamage,
    LiyuDuel,
    Leiji,
    LuanwuSlash,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum ChooseOptionReason {
    DoubleSwordsChoice,
    FanjianChoice,
    RendeVirtualBasic,
    YijueHeal,
    YajiaoDiscard,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct TriggerSkillOption {
    pub skill_id: SkillId,
    pub source: SkillSource,
    pub equip_slot: Option<EquipSlot>,
}

/// Strongly typed key for a discrete `PromptKind::ChooseOption` choice.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum PromptOptionKey {
    DiscardHandCard,
    AttackerDrawCard,
    ShowAndDiscardSuit,
    LoseHp,
    Slash,
    FireSlash,
    ThunderSlash,
    Peach,
    Alcohol,
    #[default]
    Pass,
    HealTarget,
    Decline,
    Discard,
    KeepOnTop,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct PromptOption {
    pub index: u8,
    pub key: PromptOptionKey,
}

/// Single authoritative `Prompt` issued to the unique active decision seat.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct Prompt {
    pub id: PromptId,
    pub seat: Seat,
    pub kind: PromptKind,
}

impl Prompt {
    pub fn label(&self) -> &'static str {
        match &self.kind {
            PromptKind::DraftLord { .. } => "DraftLord",
            PromptKind::DraftOther { .. } => "DraftOther",
            PromptKind::PlayPhase { .. } => "PlayPhase",
            PromptKind::RespondCard { .. } => "RespondCard",
            PromptKind::ChooseZoneCard { .. } => "ChooseZoneCard",
            PromptKind::GuanxingArrange { .. } => "GuanxingArrange",
            PromptKind::DistributeCards { .. } => "DistributeCards",
            PromptKind::SelectCards { .. } => "SelectCards",
            PromptKind::SelectTargets { .. } => "SelectTargets",
            PromptKind::ChooseTriggerSkill { .. } => "ChooseTriggerSkill",
            PromptKind::ChooseOption { .. } => "ChooseOption",
        }
    }
}

/// All 11 frozen semantic `Prompt` variants covering the complete 32-general Junzheng ruleset.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum PromptKind {
    /// 1. Lord 5-pick-1 general draft.
    DraftLord { candidates: Vec<GeneralId> },
    /// 2. Non-Lord 3-pick-1 hidden general draft.
    DraftOther {
        candidates: Vec<GeneralId>,
        lord_general: GeneralId,
    },
    /// 3. Main Play phase action window.
    PlayPhase {
        playable_cards: Vec<PlayableCardHint>,
        usable_skills: Vec<UsableSkillHint>,
    },
    /// 4. Card response window (`Use` / `Respond` / `Discard`, including Nullification & Dying).
    RespondCard {
        respond_kind: RespondKind,
        reason: RespondReason,
        required_cards: Vec<CardKind>,
        selectable_cards: Vec<CardId>,
        usable_skills: Vec<RespondSkillHint>,
        min_count: u8,
        max_count: u8,
        allow_pass: bool,
        nullify_ctx: Option<NullifyContext>,
        dying_ctx: Option<DyingContext>,
        source_seat: Option<Seat>,
        target_seat: Option<Seat>,
    },
    /// 5. Cross-seat zone pick with opaque randomized `HiddenHandSlot`s for blind hand picks.
    ChooseZoneCard {
        target: Seat,
        hand_slots: Vec<HiddenHandSlot>,
        equips: Vec<EquipZoneCardView>,
        judge_zone: Vec<JudgeCardView>,
        allow_hand: bool,
        allow_equip: bool,
        allow_judge: bool,
        reason: ChooseZoneReason,
    },
    /// 6. Guanxing top/bottom deck arrangement.
    GuanxingArrange { cards: Vec<CardView> },
    /// 7. Atomic card distribution (e.g. Yiji / Haoshi).
    DistributeCards {
        cards: Vec<CardView>,
        eligible_targets: Vec<Seat>,
        max_targets: u8,
        min_assign: u8,
        max_assign: u8,
    },
    /// 8. Atomic card selection (Discard phase, Pindian, FireAttack, Axe, etc.).
    SelectCards {
        min_count: u8,
        max_count: u8,
        allow_pass: bool,
        selectable_cards: Vec<CardId>,
        reason: SelectCardsReason,
        is_combinatorial: bool,
    },
    /// 9. Target selection for trigger skills (Liuli, Fangzhu, Jieming, Lianying, etc.).
    SelectTargets {
        min_count: u8,
        max_count: u8,
        allow_pass: bool,
        eligible_targets: Vec<Seat>,
        reason: SelectTargetsReason,
    },
    /// 10. Simultaneous optional non-locked trigger skill choice within a bucket & seat.
    ChooseTriggerSkill {
        timing: Timing,
        options: Vec<TriggerSkillOption>,
    },
    /// 11. Explicit discrete option choice (DoubleSwords, Blade follow-up, Fanjian, etc.).
    ChooseOption {
        reason: ChooseOptionReason,
        options: Vec<PromptOption>,
    },
}

/// Pick specification for `Action::PickZoneCard`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "zone")]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum ZoneCardPick {
    Hand { slot: HiddenHandSlot },
    Equip { slot: EquipSlot },
    Judge { index: u8 },
}

/// Single `(card_id -> target)` assignment inside `Action::SubmitDistribution`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct CardAssignment {
    pub card_id: CardId,
    pub target: Seat,
}

/// Semantic atomic `Action` submitted in response to a `Prompt` (ADR-0005).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type")]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum Action {
    Pass,
    PickGeneral {
        general_id: GeneralId,
    },
    UseCard {
        cards: Vec<CardId>,
        targets: Vec<Seat>,
        as_card: Option<CardKind>,
        recast: bool,
        skill_id: Option<SkillId>,
    },
    UseActiveSkill {
        skill_id: SkillId,
        cards: Vec<CardId>,
        targets: Vec<Seat>,
        option: Option<u8>,
    },
    EndPlayPhase,
    SubmitResponse {
        cards: Vec<CardId>,
        as_card: Option<CardKind>,
        skill_id: Option<SkillId>,
    },
    PickZoneCard {
        pick: ZoneCardPick,
    },
    SubmitGuanxing {
        top: Vec<CardId>,
        bottom: Vec<CardId>,
    },
    SubmitDistribution {
        assignments: Vec<CardAssignment>,
    },
    ConfirmCards {
        cards: Vec<CardId>,
    },
    ConfirmTargets {
        targets: Vec<Seat>,
    },
    TriggerSkill {
        skill_id: SkillId,
    },
    SelectOption {
        option_index: u8,
    },
}

/// Outcome returned by synchronous `step_until_decision`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepOutcome {
    NeedDecision(Prompt),
    Finished(MatchResult),
}

/// Structured validation rejection returned by `validate_action` / `apply_action`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum ActionError {
    NoActivePrompt,
    MatchAlreadyFinished,
    WrongActionForPrompt,
    PassNotAllowed,
    InvalidCardSelection(String),
    InvalidTargetSelection(String),
    InvalidSkillChoice(SkillId),
    InvalidOptionIndex(u8),
    InvalidZonePick(String),
    DuplicateCard(CardId),
    CardCountOutOfRange { min: u8, max: u8, actual: u8 },
}

/// Export all `sgs-core` TypeScript declarations for `sgs-server`'s `gen_ts` binary.
#[cfg(feature = "ts-rs")]
pub fn ts_declarations() -> Vec<String> {
    use ts_rs::TS;

    use crate::events::{GameEvent, ViewEvent};
    use crate::skills::SkillBucket;
    use crate::types::{CardCategory, CardSet, DamageElement, MatchConfig, MoveReason, Zone};

    vec![
        Seat::decl(),
        CardId::decl(),
        GeneralId::decl(),
        PromptId::decl(),
        HiddenHandSlot::decl(),
        Role::decl(),
        Kingdom::decl(),
        Gender::decl(),
        CardSet::decl(),
        Suit::decl(),
        CardColor::decl(),
        Rank::decl(),
        CardCategory::decl(),
        EquipSlot::decl(),
        CardKind::decl(),
        SpecialPileKind::decl(),
        Zone::decl(),
        Phase::decl(),
        MatchStatus::decl(),
        MatchResult::decl(),
        DamageElement::decl(),
        MoveReason::decl(),
        MatchConfig::decl(),
        Timing::decl(),
        SkillBucket::decl(),
        SkillId::decl(),
        CardView::decl(),
        ProcessingCardView::decl(),
        JudgeCardView::decl(),
        EquipZoneCardView::decl(),
        EquipSlotsView::decl(),
        SpecialPileView::decl(),
        ActiveDecisionView::decl(),
        SeatPublicView::decl(),
        PlayerView::decl(),
        SeatGodView::decl(),
        GodView::decl(),
        SkillSource::decl(),
        SkillWireKind::decl(),
        SkillCardCountRule::decl(),
        RangeBypassRule::decl(),
        CardTargetCapOverride::decl(),
        SkillOptionHint::decl(),
        CollateralTargetHint::decl(),
        PlayableCardHint::decl(),
        UsableSkillHint::decl(),
        RespondKind::decl(),
        RespondReason::decl(),
        RespondSkillHint::decl(),
        NullifyContext::decl(),
        DyingContext::decl(),
        ChooseZoneReason::decl(),
        SelectCardsReason::decl(),
        SelectTargetsReason::decl(),
        ChooseOptionReason::decl(),
        TriggerSkillOption::decl(),
        PromptOptionKey::decl(),
        PromptOption::decl(),
        PromptKind::decl(),
        Prompt::decl(),
        ZoneCardPick::decl(),
        CardAssignment::decl(),
        Action::decl(),
        ActionError::decl(),
        GameEvent::decl(),
        ViewEvent::decl(),
    ]
}
