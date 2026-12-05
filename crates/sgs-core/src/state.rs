use crate::deck::{card_def, general_def};
use crate::protocol::{ChooseZoneReason, RespondKind};
use crate::rng::{GameRng, StableHasher};
use crate::skills::{SkillBucket, SkillId, Timing};
use crate::types::{
    CARD_COUNT, CardId, CardKind, CardMask, CardPlay, DamageElement, EquipSlot, FixedVec, Gender,
    GeneralId, JudgeCard, Kingdom, MatchConfig, MatchResult, MatchStatus, MoveReason, Phase,
    PromptId, Rank, Role, SEAT_COUNT, Seat, SpecialPileKind, Suit, Zone,
};

pub const CONTINUATION_STACK_CAP: usize = 64;
pub const MOVE_BATCH_POOL_CAP: usize = 4;
pub const MOVE_BATCH_MAX_CARDS: usize = 32;

/// Per-seat mutable runtime state (zero heap, `Copy`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PlayerState {
    pub seat: Seat,
    pub role: Role,
    pub role_revealed: bool,
    pub general: GeneralId,
    pub general_picked: bool,
    pub general_revealed: bool,
    pub kingdom: Kingdom,
    pub gender: Gender,
    pub hp: i8,
    pub max_hp: i8,
    pub alive: bool,
    pub chained: bool,
    pub turned_over: bool,
    pub drunk: bool,
    pub alcohol_used_in_play: u8,
    pub slash_used_in_play: u8,
    pub skills_sealed_until_turn_end: bool,
    pub limited_used_mask: u32,
    pub phase_skill_used_mask: u32,
    pub turn_skill_used_mask: u32,
    pub hand_limit_turn_delta: i8,
    pub exempt_from_hand_limit: CardMask,
    pub skip_phases_mask: u8,
    /// Optional declarative skills attached directly (used for rule hooks & test seams).
    pub extra_skills: FixedVec<SkillId, 4>,
}

impl Default for PlayerState {
    fn default() -> Self {
        Self::new(Seat(0), Role::Lord, GeneralId(0))
    }
}

impl PlayerState {
    pub fn new(seat: Seat, role: Role, general: GeneralId) -> Self {
        let def = general_def(general);
        let lord_bonus = if role == Role::Lord { 1 } else { 0 };
        let max_hp = def.max_hp + lord_bonus;
        Self {
            seat,
            role,
            role_revealed: role == Role::Lord,
            general,
            general_picked: true,
            general_revealed: true,
            kingdom: def.kingdom,
            gender: def.gender,
            hp: max_hp,
            max_hp,
            alive: true,
            chained: false,
            turned_over: false,
            drunk: false,
            alcohol_used_in_play: 0,
            slash_used_in_play: 0,
            skills_sealed_until_turn_end: false,
            limited_used_mask: 0,
            phase_skill_used_mask: 0,
            turn_skill_used_mask: 0,
            hand_limit_turn_delta: 0,
            exempt_from_hand_limit: CardMask::EMPTY,
            skip_phases_mask: 0,
            extra_skills: FixedVec::new(),
        }
    }

    pub fn new_undrafted(seat: Seat, role: Role) -> Self {
        Self {
            seat,
            role,
            role_revealed: role == Role::Lord,
            general: GeneralId(0),
            general_picked: false,
            general_revealed: false,
            kingdom: Kingdom::Wei,
            gender: Gender::Male,
            hp: 0,
            max_hp: 0,
            alive: true,
            chained: false,
            turned_over: false,
            drunk: false,
            alcohol_used_in_play: 0,
            slash_used_in_play: 0,
            skills_sealed_until_turn_end: false,
            limited_used_mask: 0,
            phase_skill_used_mask: 0,
            turn_skill_used_mask: 0,
            hand_limit_turn_delta: 0,
            exempt_from_hand_limit: CardMask::EMPTY,
            skip_phases_mask: 0,
            extra_skills: FixedVec::new(),
        }
    }

    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_u8(self.seat.0);
        h.write_u8(self.role as u8);
        h.write_bool(self.role_revealed);
        h.write_u8(self.general.0);
        h.write_bool(self.general_picked);
        h.write_bool(self.general_revealed);
        h.write_u8(self.kingdom as u8);
        h.write_u8(self.gender as u8);
        h.write_i8(self.hp);
        h.write_i8(self.max_hp);
        h.write_bool(self.alive);
        h.write_bool(self.chained);
        h.write_bool(self.turned_over);
        h.write_bool(self.drunk);
        h.write_u8(self.alcohol_used_in_play);
        h.write_u8(self.slash_used_in_play);
        h.write_bool(self.skills_sealed_until_turn_end);
        h.write_u32(self.limited_used_mask);
        h.write_u32(self.phase_skill_used_mask);
        h.write_u32(self.turn_skill_used_mask);
        h.write_i8(self.hand_limit_turn_delta);
        for w in self.exempt_from_hand_limit.words() {
            h.write_u64(w);
        }
        h.write_u8(self.skip_phases_mask);
        h.write_u8(self.extra_skills.len() as u8);
        for &s in self.extra_skills.iter() {
            h.write_u16(s as u16);
        }
    }
}

/// 7 mutually exclusive card zones backed by a single source-of-truth location table `card_zone[160]`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct CardZones {
    pub card_zone: [Zone; CARD_COUNT],
    /// Ordered draw pile: index 0 is the TOP of the draw pile (next card drawn).
    pub draw_pile: FixedVec<CardId, CARD_COUNT>,
    /// Ordered discard pile: last element is the most recently discarded card.
    pub discard_pile: FixedVec<CardId, CARD_COUNT>,
    pub processing_zone: FixedVec<CardId, 32>,
    /// Optional logical `Virtual Card` kind for cards currently residing in `ProcessingZone`.
    pub processing_virtual_as: [Option<CardKind>; CARD_COUNT],
    pub hands: [FixedVec<CardId, CARD_COUNT>; SEAT_COUNT as usize],
    pub equips: [[Option<CardId>; 4]; SEAT_COUNT as usize],
    /// LIFO judge zones: last element is judged first.
    pub judge_zones: [FixedVec<JudgeCard, 4>; SEAT_COUNT as usize],
    /// Ordered physical cards currently residing in any `SpecialPile(seat, kind)`.
    pub special_pile_cards: FixedVec<CardId, CARD_COUNT>,
}

impl Default for CardZones {
    fn default() -> Self {
        Self::new_all_in_draw_pile()
    }
}

impl CardZones {
    pub fn new_all_in_draw_pile() -> Self {
        let mut draw_pile = FixedVec::new();
        for id in 0..CARD_COUNT {
            draw_pile.push(CardId(id as u8));
        }
        Self {
            card_zone: [Zone::DrawPile; CARD_COUNT],
            draw_pile,
            discard_pile: FixedVec::new(),
            processing_zone: FixedVec::new(),
            processing_virtual_as: [None; CARD_COUNT],
            hands: [FixedVec::new(); SEAT_COUNT as usize],
            equips: [[None; 4]; SEAT_COUNT as usize],
            judge_zones: [FixedVec::new(); SEAT_COUNT as usize],
            special_pile_cards: FixedVec::new(),
        }
    }

    #[inline]
    pub fn zone_of(&self, card_id: CardId) -> Zone {
        self.card_zone[card_id.index()]
    }

    #[inline]
    pub fn processing_virtual_as(&self, card_id: CardId) -> Option<CardKind> {
        self.processing_virtual_as[card_id.index()]
    }

    #[inline]
    pub(crate) fn set_processing_virtual_as(
        &mut self,
        card_id: CardId,
        virtual_as: Option<CardKind>,
    ) {
        if self.card_zone[card_id.index()] == Zone::ProcessingZone {
            self.processing_virtual_as[card_id.index()] = virtual_as;
        }
    }

    pub fn hand(&self, seat: Seat) -> &[CardId] {
        self.hands[seat.index()].as_slice()
    }

    pub fn equip(&self, seat: Seat, slot: EquipSlot) -> Option<CardId> {
        self.equips[seat.index()][slot.index()]
    }

    pub fn judge_zone(&self, seat: Seat) -> &[JudgeCard] {
        self.judge_zones[seat.index()].as_slice()
    }

    pub fn special_pile_iter(
        &self,
        seat: Seat,
        kind: SpecialPileKind,
    ) -> impl Iterator<Item = CardId> + '_ {
        self.special_pile_cards
            .iter()
            .copied()
            .filter(move |&id| self.card_zone[id.index()] == Zone::SpecialPile(seat, kind))
    }

    pub fn special_pile_count(&self, seat: Seat, kind: SpecialPileKind) -> usize {
        self.special_pile_iter(seat, kind).count()
    }

    /// Low-level atomic relocation of a single card from its current zone to `to`.
    /// Updates both the source container, destination container, and `card_zone[card_id]`.
    pub(crate) fn relocate_card_raw(
        &mut self,
        card_id: CardId,
        to: Zone,
        judge_virtual_as: Option<CardKind>,
    ) {
        let from = self.card_zone[card_id.index()];
        if from == to {
            return;
        }
        self.remove_from_zone(card_id, from);
        self.insert_into_zone(card_id, to, judge_virtual_as);
        self.card_zone[card_id.index()] = to;
    }

    fn remove_from_zone(&mut self, card_id: CardId, zone: Zone) {
        let removed = match zone {
            Zone::DrawPile => self.draw_pile.remove_first(&card_id),
            Zone::DiscardPile => self.discard_pile.remove_first(&card_id),
            Zone::ProcessingZone => {
                self.processing_virtual_as[card_id.index()] = None;
                self.processing_zone.remove_first(&card_id)
            }
            Zone::Hand(s) => self.hands[s.index()].remove_first(&card_id),
            Zone::EquipmentZone(s, slot) => {
                if self.equips[s.index()][slot.index()] == Some(card_id) {
                    self.equips[s.index()][slot.index()] = None;
                    true
                } else {
                    false
                }
            }
            Zone::JudgeZone(s) => {
                if let Some(pos) = self.judge_zones[s.index()]
                    .iter()
                    .position(|jc| jc.card_id == card_id)
                {
                    self.judge_zones[s.index()].remove(pos);
                    true
                } else {
                    false
                }
            }
            Zone::SpecialPile(_, _) => self.special_pile_cards.remove_first(&card_id),
        };
        debug_assert!(
            removed,
            "card {:?} missing from expected zone {:?}",
            card_id, zone
        );
    }

    fn insert_into_zone(
        &mut self,
        card_id: CardId,
        zone: Zone,
        judge_virtual_as: Option<CardKind>,
    ) {
        match zone {
            Zone::DrawPile => self.draw_pile.push(card_id),
            Zone::DiscardPile => self.discard_pile.push(card_id),
            Zone::ProcessingZone => {
                self.processing_zone.push(card_id);
                self.processing_virtual_as[card_id.index()] = judge_virtual_as;
            }
            Zone::Hand(s) => self.hands[s.index()].push(card_id),
            Zone::EquipmentZone(s, slot) => {
                debug_assert!(
                    self.equips[s.index()][slot.index()].is_none(),
                    "equip slot {:?} on {:?} already occupied",
                    slot,
                    s
                );
                self.equips[s.index()][slot.index()] = Some(card_id);
            }
            Zone::JudgeZone(s) => {
                let virtual_as = judge_virtual_as.unwrap_or_else(|| card_def(card_id).kind);
                self.judge_zones[s.index()].push(JudgeCard {
                    card_id,
                    virtual_as,
                });
            }
            Zone::SpecialPile(_, _) => self.special_pile_cards.push(card_id),
        }
    }

    pub(crate) fn pin_to_draw_pile_top(&mut self, card_id: CardId) {
        let from = self.card_zone[card_id.index()];
        self.remove_from_zone(card_id, from);
        self.draw_pile.insert(0, card_id);
        self.card_zone[card_id.index()] = Zone::DrawPile;
    }

    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_u16(self.draw_pile.len() as u16);
        for &c in self.draw_pile.iter() {
            h.write_u8(c.0);
        }
        h.write_u16(self.discard_pile.len() as u16);
        for &c in self.discard_pile.iter() {
            h.write_u8(c.0);
        }
        h.write_u16(self.processing_zone.len() as u16);
        for &c in self.processing_zone.iter() {
            h.write_u8(c.0);
            match self.processing_virtual_as[c.index()] {
                Some(k) => {
                    h.write_u8(1);
                    h.write_u8(k as u8);
                }
                None => h.write_u8(0),
            }
        }
        for seat in 0..usize::from(SEAT_COUNT) {
            h.write_u16(self.hands[seat].len() as u16);
            for &c in self.hands[seat].iter() {
                h.write_u8(c.0);
            }
            for equip in &self.equips[seat] {
                match equip {
                    Some(c) => {
                        h.write_u8(1);
                        h.write_u8(c.0);
                    }
                    None => h.write_u8(0),
                }
            }
            h.write_u8(self.judge_zones[seat].len() as u8);
            for jc in self.judge_zones[seat].iter() {
                h.write_u8(jc.card_id.0);
                h.write_u8(jc.virtual_as as u8);
            }
        }
        h.write_u16(self.special_pile_cards.len() as u16);
        for &c in self.special_pile_cards.iter() {
            h.write_u8(c.0);
            hash_zone(self.card_zone[c.index()], h);
        }
    }
}

pub(crate) fn hash_zone(zone: Zone, h: &mut StableHasher) {
    match zone {
        Zone::DrawPile => h.write_u8(0),
        Zone::DiscardPile => h.write_u8(1),
        Zone::ProcessingZone => h.write_u8(2),
        Zone::Hand(s) => {
            h.write_u8(3);
            h.write_u8(s.0);
        }
        Zone::EquipmentZone(s, slot) => {
            h.write_u8(4);
            h.write_u8(s.0);
            h.write_u8(slot as u8);
        }
        Zone::JudgeZone(s) => {
            h.write_u8(5);
            h.write_u8(s.0);
        }
        Zone::SpecialPile(s, kind) => {
            h.write_u8(6);
            h.write_u8(s.0);
            h.write_u8(kind as u8);
        }
    }
}

/// Entry in a unified `MoveCards` batch.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct MoveEntry {
    pub card_id: CardId,
    pub expected_from: Zone,
    pub to: Zone,
    pub judge_virtual_as: Option<CardKind>,
}

/// Pooled `MoveBatch` stored on `GameState` so `MoveCardsFrame` stays compact.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct MoveBatch {
    pub in_use: bool,
    pub reason: MoveReason,
    pub actor: Option<Seat>,
    pub entries: FixedVec<MoveEntry, MOVE_BATCH_MAX_CARDS>,
}

impl MoveBatch {
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_bool(self.in_use);
        if !self.in_use {
            return;
        }
        h.write_u8(self.reason as u8);
        match self.actor {
            Some(s) => {
                h.write_u8(1);
                h.write_u8(s.0);
            }
            None => h.write_u8(0),
        }
        h.write_u8(self.entries.len() as u8);
        for e in self.entries.iter() {
            h.write_u8(e.card_id.0);
            hash_zone(e.expected_from, h);
            hash_zone(e.to, h);
            match e.judge_virtual_as {
                Some(k) => {
                    h.write_u8(1);
                    h.write_u8(k as u8);
                }
                None => h.write_u8(0),
            }
        }
    }
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum DraftStage {
    #[default]
    LordPick,
    OthersPick {
        next_seat: u8,
    },
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct DraftFrame {
    pub stage: DraftStage,
    pub lord_candidates: [GeneralId; 5],
    pub lord_general: GeneralId,
    pub other_pools: [[GeneralId; 3]; 7],
    pub picked_mask: u8,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum TurnStage {
    #[default]
    Start,
    RunPhase(Phase),
    End,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct TurnFrame {
    pub seat: Seat,
    pub stage: TurnStage,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum PhaseStage {
    #[default]
    Enter,
    Execute,
    AwaitAction,
    Exit,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct PhaseFrame {
    pub seat: Seat,
    pub phase: Phase,
    pub stage: PhaseStage,
    pub draw_count: u8,
    /// Delayed-trick physical cards already judged during this `Phase::Judge`
    /// (prevents infinite re-judging if Lightning wraps back to self).
    pub judged_cards: FixedVec<CardId, 4>,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum MoveStage {
    #[default]
    BeforeTrigger,
    ExecuteMove,
    AfterTrigger,
    Cleanup,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct MoveCardsFrame {
    pub batch_idx: u8,
    pub stage: MoveStage,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum TriggerStage {
    #[default]
    PreRefresh,
    MainScan,
    AwaitChoice,
    PostCleanup,
}

/// 3-stage `TriggerWindow` continuation frame (`General > Equipment > Rule` x `Seat Order`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct TriggerWindowFrame {
    pub timing: Timing,
    pub origin_seat: Seat,
    pub stage: TriggerStage,
    pub bucket_idx: u8,
    pub seat_offset: u8,
    /// Bitmask of skills already resolved or declined for the current `(bucket, seat)` scan.
    pub resolved_mask: u16,
    /// Optional index into `move_batches` when `timing == BeforeCardsMove` or `AfterCardsMove`.
    pub move_batch_idx: Option<u8>,
}

pub const EQUIP_SLOT_ALL_MASK: u8 = 0b1111;
pub const EQUIP_SLOT_HORSES_MASK: u8 =
    (1 << EquipSlot::OffensiveHorse.index()) | (1 << EquipSlot::DefensiveHorse.index());

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum ChooseZoneStage {
    #[default]
    Prompt,
    Resolved,
}

/// Blind-pick `ChooseZoneCard` continuation frame (reused by Snatch, Dismantlement, IceSword, KylinBow, etc.).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ChooseZoneCardFrame {
    pub chooser: Seat,
    pub target: Seat,
    pub allow_hand: bool,
    pub allow_equip: bool,
    pub allow_judge: bool,
    pub equip_slot_mask: u8,
    pub destination: Zone,
    pub move_reason: MoveReason,
    pub reason: ChooseZoneReason,
    pub stage: ChooseZoneStage,
    pub picked_card: Option<CardId>,
}

impl Default for ChooseZoneCardFrame {
    fn default() -> Self {
        Self {
            chooser: Seat(0),
            target: Seat(0),
            allow_hand: false,
            allow_equip: false,
            allow_judge: false,
            equip_slot_mask: EQUIP_SLOT_ALL_MASK,
            reason: ChooseZoneReason::SkillPick,
            destination: Zone::DiscardPile,
            move_reason: MoveReason::Discard,
            stage: ChooseZoneStage::Prompt,
            picked_card: None,
        }
    }
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct CleanupBarrierFrame {
    pub label_id: u8,
    pub flush_processing: bool,
    pub return_qianxun_seat: Option<Seat>,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum SlashStage {
    #[default]
    MoveToProcessing,
    TargetSpecified,
    TargetConfirmed,
    AwaitJink,
    AfterJink,
    Cleanup,
}

/// Explicit continuation frame for Normal / Fire / Thunder Slash resolution.
/// Pre-wired with `drunk_bonus`, `ignore_armor`, `is_followup`, `jink_required`, and multi-target
/// fields so M1-6/M1-7 weapons & armors and M2 skills plug in cleanly.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct SlashFrame {
    pub user: Seat,
    pub targets: FixedVec<Seat, 8>,
    pub target_idx: u8,
    pub card_play: CardPlay,
    pub stage: SlashStage,
    pub drunk_bonus: bool,
    pub ignore_armor: bool,
    pub is_followup: bool,
    pub jink_required: u8,
    pub jinks_used: u8,
    pub dodged: bool,
    pub cancel_current_target: bool,
    pub eight_diagram_checked: bool,
    pub offset_checked: bool,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum BasicEffectKind {
    #[default]
    CleanupOnly,
    Heal {
        amount: u8,
    },
    DrinkDrunk,
    Draw {
        count: u8,
    },
}

/// Lightweight continuation frame for resolving Peach, Alcohol, or post-ProcessingZone card cleanup.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct BasicEffectFrame {
    pub actor: Seat,
    pub target: Seat,
    pub kind: BasicEffectKind,
    pub cards: FixedVec<CardId, 4>,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum DamageStage {
    #[default]
    BeforeDamage,
    Modify,
    Taken,
    ApplyHp,
    AfterDamaged,
    ChainPropagate,
}

/// Explicit continuation frame for the `Damage` pipeline (distinct from `LoseHp`).
/// Pre-wired with `prevented`, `ignore_armor`, `is_chained_propagation`, `was_chained_origin`,
/// and `from_card` hooks for M1-5 iron-chain conduction and M1-6/M1-7 equipment modifiers.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct DamageFrame {
    pub source: Option<Seat>,
    pub target: Seat,
    pub amount: u8,
    pub element: DamageElement,
    pub stage: DamageStage,
    pub prevented: bool,
    pub ignore_armor: bool,
    pub is_chained_propagation: bool,
    pub was_chained_origin: bool,
    pub from_card: Option<CardPlay>,
}

/// Explicit continuation frame for `LoseHp` (bypasses all `Damage` prevention/modifiers/chain/hurt timings).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct LoseHpFrame {
    pub target: Seat,
    pub amount: u8,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum DyingStage {
    #[default]
    Enter,
    AskNext,
}

/// Explicit continuation frame for sequential `Seat Order` Dying rescue with single-seat consecutive rescue.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct DyingFrame {
    pub dying_seat: Seat,
    pub damage_source: Option<Seat>,
    pub origin_seat: Seat,
    pub seat_offset: u8,
    pub stage: DyingStage,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum DeathStage {
    #[default]
    RevealAndCheckWin,
    BeforeDeathHook,
    DiscardDeadCards,
    AfterDeathHook,
    RewardsAndPenalties,
    LordPenaltyDiscard,
    Finalize,
}

/// Explicit continuation frame for Death resolution:
/// Role reveal -> Win priority check -> BeforeDeath hooks -> Discard all dead seat cards ->
/// AfterDeath hooks -> Kill rewards / Lord penalty -> Active-turn LIFO cascade interruption.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct DeathFrame {
    pub dead_seat: Seat,
    pub killer: Option<Seat>,
    pub stage: DeathStage,
}

/// Structured outcome delivered by a completed `NullifyFrame` window.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct NullifyOutcome {
    pub was_nullified: bool,
    pub depth: u8,
}

/// Explicit continuation frame for arbitrary-depth nested Nullification (reusable across
/// delayed tricks, single-target tricks, and per-target multi-target tricks).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct NullifyFrame {
    pub trick_kind: CardKind,
    pub source_seat: Option<Seat>,
    pub target_seat: Option<Seat>,
    pub origin_seat: Seat,
    pub seat_offset: u8,
    pub depth: u8,
    pub currently_effective: bool,
    pub in_flight_cards: FixedVec<CardId, 16>,
}

/// Structured outcome delivered by a completed `JudgeFrame` window.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct JudgeResult {
    pub card_id: CardId,
    pub suit: Suit,
    pub rank: Rank,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum JudgeStage {
    #[default]
    FlipCard,
    EmitStartedAndRetrial,
    Resolve,
    Cleanup,
}

/// Explicit continuation frame for generic `Judge` with single-pass once-per-seat `JudgeRetrial`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct JudgeFrame {
    pub seat: Seat,
    pub stage: JudgeStage,
    pub card_id: Option<CardId>,
    /// Bitmask (`1 << seat.0`) of seats that have already retried this judge window.
    pub retried_seats: u8,
    pub result: Option<JudgeResult>,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum RetrialMode {
    /// Old judge card moves to `DiscardPile` (e.g. Guicai).
    #[default]
    ReplaceToDiscard,
    /// Retrier obtains the old judge card to `Hand` (e.g. Guidao).
    ReplaceAndObtainOld,
}

/// Interactive card-selection frame for a single retrial skill invocation.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct RetrialFrame {
    pub retrier: Seat,
    pub mode: RetrialMode,
    pub black_only: bool,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum DelayedTrickStage {
    #[default]
    Nullify,
    Judge,
    Resolve,
    Cleanup,
}

/// Explicit continuation frame for resolving one delayed trick popped LIFO in `Phase::Judge`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct DelayedTrickFrame {
    pub seat: Seat,
    pub card_id: CardId,
    pub virtual_as: CardKind,
    pub stage: DelayedTrickStage,
    pub nullified: bool,
    pub judge_result: Option<JudgeResult>,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum EightDiagramStage {
    #[default]
    AskTrigger,
    Resolve,
}

/// Reusable continuation frame for optional `EightDiagram` armor trigger (`Use` or `Respond` Jink).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct EightDiagramFrame {
    pub seat: Seat,
    pub respond_kind: RespondKind,
    pub stage: EightDiagramStage,
    pub judge_result: Option<JudgeResult>,
}

impl Default for EightDiagramFrame {
    fn default() -> Self {
        Self {
            seat: Seat(0),
            respond_kind: RespondKind::Use,
            stage: EightDiagramStage::AskTrigger,
            judge_result: None,
        }
    }
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum MultiTrickStage {
    #[default]
    MoveToProcessing,
    RevealAmazingGrace,
    TargetConfirmed,
    Nullify,
    Effect,
    Cleanup,
}

/// Explicit continuation frame for multi-target normal tricks (`SavageAssault`, `ArcheryAttack`,
/// `PeachGarden`, `AmazingGrace`) and `IronChain` `Use` (M1-5 / #25).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct MultiTrickFrame {
    pub user: Seat,
    pub card_play: CardPlay,
    pub targets: FixedVec<Seat, 8>,
    pub target_idx: u8,
    pub stage: MultiTrickStage,
    pub current_target_nullified: bool,
    pub cancel_current_target: bool,
    pub eight_diagram_checked: bool,
    /// Revealed public cards in `ProcessingZone` for `AmazingGrace`.
    pub amazing_grace_pool: FixedVec<CardId, 8>,
}

/// Explicit continuation frame for elemental (`Fire` / `Thunder`) `Chained` damage conduction
/// in strict `Seat Order` starting from `state.active_turn_seat` (M1-5 / #25).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct ChainPropagateFrame {
    pub source: Option<Seat>,
    pub amount: u8,
    pub element: DamageElement,
    pub from_card: Option<CardPlay>,
    pub origin_seat: Seat,
    pub seat_offset: u8,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum SingleTrickStage {
    #[default]
    CardUsing,
    TargetSpecified,
    TargetConfirmed,
    Nullify,
    Resolve,
    DuelAwaitSlash {
        responder: Seat,
        opponent: Seat,
        slashes_responded: u8,
    },
    CollateralAwaitSlash,
    FireAttackAwaitShow,
    FireAttackAwaitDiscard {
        shown_suit: Suit,
    },
    FireAttackApplyDamage,
    Cleanup,
}

/// Explicit continuation frame for single-target normal tricks
/// (ExNihilo, Dismantlement, Snatch, Duel, Collateral, FireAttack).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct SingleTrickFrame {
    pub user: Seat,
    pub target: Seat,
    /// Second ordered target for Collateral (`victim_seat`), `None` for other tricks.
    pub secondary_target: Option<Seat>,
    pub card_play: CardPlay,
    pub stage: SingleTrickStage,
    pub nullified: bool,
    pub duel_slashes_required_by_target: u8,
    pub duel_slashes_required_by_user: u8,
}

/// Structured outcome delivered by a completed `PindianFrame` window.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct PindianOutcome {
    pub initiator: Seat,
    pub target: Seat,
    pub initiator_card: CardId,
    pub initiator_rank: Rank,
    pub target_card: CardId,
    pub target_rank: Rank,
    pub initiator_won: bool,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum PindianStage {
    #[default]
    PickInitiator,
    PickTarget,
    RevealMove,
    CompareAndResolve,
    Cleanup,
}

/// Explicit continuation frame for generic `Pindian` (secret pick -> simultaneous reveal -> compare -> discard).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct PindianFrame {
    pub initiator: Seat,
    pub target: Seat,
    pub initiator_card: Option<CardId>,
    pub target_card: Option<CardId>,
    pub stage: PindianStage,
}

/// Reusable continuation frame for requesting a `Slash` via `RespondCard` (`Use` / `Respond` / `Discard`),
/// supporting physical Slash cards as well as `Spear` 2-hand-card conversion on `Use` and `Respond`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct RespondSlashFrame {
    pub responder: Seat,
    pub respond_kind: RespondKind,
    pub source_seat: Option<Seat>,
    pub target_seat: Option<Seat>,
}

impl Default for RespondSlashFrame {
    fn default() -> Self {
        Self {
            responder: Seat(0),
            respond_kind: RespondKind::Respond,
            source_seat: None,
            target_seat: None,
        }
    }
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum DoubleSwordsStage {
    #[default]
    ChooseOption,
    SelectDiscard,
}

/// Continuation frame for `DoubleSwords` opposite-gender choice (discard 1 hand card or attacker draws 1).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct DoubleSwordsFrame {
    pub attacker: Seat,
    pub target: Seat,
    pub stage: DoubleSwordsStage,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum BladeStage {
    #[default]
    AskTrigger,
    SelectSlash,
}

/// Continuation frame for `Blade` (青龙偃月刀) optional follow-up Slash on offset.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct BladeFrame {
    pub user: Seat,
    pub target: Seat,
    pub stage: BladeStage,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum AxeStage {
    #[default]
    AskTrigger,
    SelectDiscard,
}

/// Continuation frame for `Axe` (贯石斧) optional discard-2 force-hit on offset.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct AxeFrame {
    pub user: Seat,
    pub target: Seat,
    pub stage: AxeStage,
}

/// Continuation frame for `IceSword` (寒冰剑) sequential discard of up to 2 target Hand/EquipmentZone cards.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct IceSwordFrame {
    pub chooser: Seat,
    pub target: Seat,
    pub remaining_discards: u8,
}

/// Explicit continuation stack frame (ADR-0004: pure data, `Copy`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Frame {
    Draft(DraftFrame),
    Turn(TurnFrame),
    Phase(PhaseFrame),
    MoveCards(MoveCardsFrame),
    TriggerWindow(TriggerWindowFrame),
    ChooseZoneCard(ChooseZoneCardFrame),
    CleanupBarrier(CleanupBarrierFrame),
    Slash(SlashFrame),
    BasicEffect(BasicEffectFrame),
    Damage(DamageFrame),
    LoseHp(LoseHpFrame),
    Dying(DyingFrame),
    Death(DeathFrame),
    Nullify(NullifyFrame),
    Judge(JudgeFrame),
    Retrial(RetrialFrame),
    DelayedTrick(DelayedTrickFrame),
    EightDiagram(EightDiagramFrame),
    MultiTrick(MultiTrickFrame),
    ChainPropagate(ChainPropagateFrame),
    SingleTrick(SingleTrickFrame),
    Pindian(PindianFrame),
    RespondSlash(RespondSlashFrame),
    DoubleSwords(DoubleSwordsFrame),
    Blade(BladeFrame),
    Axe(AxeFrame),
    IceSword(IceSwordFrame),
}

impl Default for Frame {
    fn default() -> Self {
        Self::Turn(TurnFrame::default())
    }
}

/// Stack entry wrapping a `Frame` with uniform LIFO interruption and boundary flags.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct StackEntry {
    pub frame: Frame,
    pub interrupted: bool,
    pub is_boundary: bool,
}

impl StackEntry {
    pub const fn new(frame: Frame) -> Self {
        Self {
            frame,
            interrupted: false,
            is_boundary: false,
        }
    }

    pub const fn boundary(frame: Frame) -> Self {
        Self {
            frame,
            interrupted: false,
            is_boundary: true,
        }
    }
}

#[repr(u8)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum FrameTag {
    Draft = 0,
    Turn = 1,
    Phase = 2,
    MoveCards = 3,
    TriggerWindow = 4,
    ChooseZoneCard = 5,
    CleanupBarrier = 6,
    Slash = 7,
    BasicEffect = 8,
    Damage = 9,
    LoseHp = 10,
    Dying = 11,
    Death = 12,
    Nullify = 13,
    Judge = 14,
    Retrial = 15,
    DelayedTrick = 16,
    EightDiagram = 17,
    MultiTrick = 18,
    ChainPropagate = 19,
    SingleTrick = 20,
    Pindian = 21,
    RespondSlash = 22,
    DoubleSwords = 23,
    Blade = 24,
    Axe = 25,
    IceSword = 26,
}

#[repr(u8)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum BasicEffectTag {
    CleanupOnly = 0,
    Heal = 1,
    DrinkDrunk = 2,
    Draw = 3,
}

#[repr(u8)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum SingleTrickStageTag {
    CardUsing = 0,
    TargetSpecified = 1,
    TargetConfirmed = 2,
    Nullify = 3,
    Resolve = 4,
    DuelAwaitSlash = 5,
    CollateralAwaitSlash = 6,
    FireAttackAwaitShow = 7,
    FireAttackAwaitDiscard = 8,
    FireAttackApplyDamage = 9,
    Cleanup = 10,
}

impl Frame {
    const fn tag(&self) -> FrameTag {
        match self {
            Frame::Draft(_) => FrameTag::Draft,
            Frame::Turn(_) => FrameTag::Turn,
            Frame::Phase(_) => FrameTag::Phase,
            Frame::MoveCards(_) => FrameTag::MoveCards,
            Frame::TriggerWindow(_) => FrameTag::TriggerWindow,
            Frame::ChooseZoneCard(_) => FrameTag::ChooseZoneCard,
            Frame::CleanupBarrier(_) => FrameTag::CleanupBarrier,
            Frame::Slash(_) => FrameTag::Slash,
            Frame::BasicEffect(_) => FrameTag::BasicEffect,
            Frame::Damage(_) => FrameTag::Damage,
            Frame::LoseHp(_) => FrameTag::LoseHp,
            Frame::Dying(_) => FrameTag::Dying,
            Frame::Death(_) => FrameTag::Death,
            Frame::Nullify(_) => FrameTag::Nullify,
            Frame::Judge(_) => FrameTag::Judge,
            Frame::Retrial(_) => FrameTag::Retrial,
            Frame::DelayedTrick(_) => FrameTag::DelayedTrick,
            Frame::EightDiagram(_) => FrameTag::EightDiagram,
            Frame::MultiTrick(_) => FrameTag::MultiTrick,
            Frame::ChainPropagate(_) => FrameTag::ChainPropagate,
            Frame::SingleTrick(_) => FrameTag::SingleTrick,
            Frame::Pindian(_) => FrameTag::Pindian,
            Frame::RespondSlash(_) => FrameTag::RespondSlash,
            Frame::DoubleSwords(_) => FrameTag::DoubleSwords,
            Frame::Blade(_) => FrameTag::Blade,
            Frame::Axe(_) => FrameTag::Axe,
            Frame::IceSword(_) => FrameTag::IceSword,
        }
    }
}

impl BasicEffectKind {
    const fn tag(&self) -> BasicEffectTag {
        match self {
            BasicEffectKind::CleanupOnly => BasicEffectTag::CleanupOnly,
            BasicEffectKind::Heal { .. } => BasicEffectTag::Heal,
            BasicEffectKind::DrinkDrunk => BasicEffectTag::DrinkDrunk,
            BasicEffectKind::Draw { .. } => BasicEffectTag::Draw,
        }
    }
}

impl SingleTrickStage {
    const fn tag(&self) -> SingleTrickStageTag {
        match self {
            SingleTrickStage::CardUsing => SingleTrickStageTag::CardUsing,
            SingleTrickStage::TargetSpecified => SingleTrickStageTag::TargetSpecified,
            SingleTrickStage::TargetConfirmed => SingleTrickStageTag::TargetConfirmed,
            SingleTrickStage::Nullify => SingleTrickStageTag::Nullify,
            SingleTrickStage::Resolve => SingleTrickStageTag::Resolve,
            SingleTrickStage::DuelAwaitSlash { .. } => SingleTrickStageTag::DuelAwaitSlash,
            SingleTrickStage::CollateralAwaitSlash => SingleTrickStageTag::CollateralAwaitSlash,
            SingleTrickStage::FireAttackAwaitShow => SingleTrickStageTag::FireAttackAwaitShow,
            SingleTrickStage::FireAttackAwaitDiscard { .. } => {
                SingleTrickStageTag::FireAttackAwaitDiscard
            }
            SingleTrickStage::FireAttackApplyDamage => SingleTrickStageTag::FireAttackApplyDamage,
            SingleTrickStage::Cleanup => SingleTrickStageTag::Cleanup,
        }
    }
}

impl StackEntry {
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_bool(self.interrupted);
        h.write_bool(self.is_boundary);
        h.write_u8(self.frame.tag() as u8);
        match self.frame {
            Frame::Draft(f) => {
                match f.stage {
                    DraftStage::LordPick => h.write_u8(0),
                    DraftStage::OthersPick { next_seat } => {
                        h.write_u8(1);
                        h.write_u8(next_seat);
                    }
                }
                for g in f.lord_candidates {
                    h.write_u8(g.0);
                }
                h.write_u8(f.lord_general.0);
                for pool in f.other_pools {
                    for g in pool {
                        h.write_u8(g.0);
                    }
                }
                h.write_u8(f.picked_mask);
            }
            Frame::Turn(f) => {
                h.write_u8(f.seat.0);
                match f.stage {
                    TurnStage::Start => h.write_u8(0),
                    TurnStage::RunPhase(p) => {
                        h.write_u8(1);
                        h.write_u8(p as u8);
                    }
                    TurnStage::End => h.write_u8(2),
                }
            }
            Frame::Phase(f) => {
                h.write_u8(f.seat.0);
                h.write_u8(f.phase as u8);
                h.write_u8(f.stage as u8);
                h.write_u8(f.draw_count);
                h.write_u8(f.judged_cards.len() as u8);
                for &c in f.judged_cards.iter() {
                    h.write_u8(c.0);
                }
            }
            Frame::MoveCards(f) => {
                h.write_u8(f.batch_idx);
                h.write_u8(f.stage as u8);
            }
            Frame::TriggerWindow(f) => {
                h.write_u8(f.timing as u8);
                h.write_u8(f.origin_seat.0);
                h.write_u8(f.stage as u8);
                h.write_u8(f.bucket_idx);
                h.write_u8(f.seat_offset);
                h.write_u16(f.resolved_mask);
                match f.move_batch_idx {
                    Some(idx) => {
                        h.write_u8(1);
                        h.write_u8(idx);
                    }
                    None => h.write_u8(0),
                }
            }
            Frame::ChooseZoneCard(f) => {
                h.write_u8(f.chooser.0);
                h.write_u8(f.target.0);
                h.write_bool(f.allow_hand);
                h.write_bool(f.allow_equip);
                h.write_bool(f.allow_judge);
                h.write_u8(f.equip_slot_mask);
                hash_zone(f.destination, h);
                h.write_u8(f.move_reason as u8);
                h.write_u8(f.reason as u8);
                h.write_u8(f.stage as u8);
                match f.picked_card {
                    Some(c) => {
                        h.write_u8(1);
                        h.write_u8(c.0);
                    }
                    None => h.write_u8(0),
                }
            }
            Frame::CleanupBarrier(f) => {
                h.write_u8(f.label_id);
                h.write_bool(f.flush_processing);
                match f.return_qianxun_seat {
                    Some(s) => {
                        h.write_u8(1);
                        h.write_u8(s.0);
                    }
                    None => h.write_u8(0),
                }
            }
            Frame::Slash(f) => {
                h.write_u8(f.user.0);
                h.write_u8(f.targets.len() as u8);
                for &t in f.targets.iter() {
                    h.write_u8(t.0);
                }
                h.write_u8(f.target_idx);
                hash_card_play(&f.card_play, h);
                h.write_u8(f.stage as u8);
                h.write_bool(f.drunk_bonus);
                h.write_bool(f.ignore_armor);
                h.write_bool(f.is_followup);
                h.write_u8(f.jink_required);
                h.write_u8(f.jinks_used);
                h.write_bool(f.dodged);
                h.write_bool(f.cancel_current_target);
                h.write_bool(f.eight_diagram_checked);
                h.write_bool(f.offset_checked);
            }
            Frame::BasicEffect(f) => {
                h.write_u8(f.actor.0);
                h.write_u8(f.target.0);
                h.write_u8(f.kind.tag() as u8);
                match f.kind {
                    BasicEffectKind::CleanupOnly | BasicEffectKind::DrinkDrunk => {}
                    BasicEffectKind::Heal { amount } => {
                        h.write_u8(amount);
                    }
                    BasicEffectKind::Draw { count } => {
                        h.write_u8(count);
                    }
                }
                h.write_u8(f.cards.len() as u8);
                for &c in f.cards.iter() {
                    h.write_u8(c.0);
                }
            }
            Frame::Damage(f) => {
                match f.source {
                    Some(s) => {
                        h.write_u8(1);
                        h.write_u8(s.0);
                    }
                    None => h.write_u8(0),
                }
                h.write_u8(f.target.0);
                h.write_u8(f.amount);
                h.write_u8(f.element as u8);
                h.write_u8(f.stage as u8);
                h.write_bool(f.prevented);
                h.write_bool(f.ignore_armor);
                h.write_bool(f.is_chained_propagation);
                h.write_bool(f.was_chained_origin);
                match &f.from_card {
                    Some(cp) => {
                        h.write_u8(1);
                        hash_card_play(cp, h);
                    }
                    None => h.write_u8(0),
                }
            }
            Frame::LoseHp(f) => {
                h.write_u8(f.target.0);
                h.write_u8(f.amount);
            }
            Frame::Dying(f) => {
                h.write_u8(f.dying_seat.0);
                match f.damage_source {
                    Some(s) => {
                        h.write_u8(1);
                        h.write_u8(s.0);
                    }
                    None => h.write_u8(0),
                }
                h.write_u8(f.origin_seat.0);
                h.write_u8(f.seat_offset);
                h.write_u8(f.stage as u8);
            }
            Frame::Death(f) => {
                h.write_u8(f.dead_seat.0);
                match f.killer {
                    Some(k) => {
                        h.write_u8(1);
                        h.write_u8(k.0);
                    }
                    None => h.write_u8(0),
                }
                h.write_u8(f.stage as u8);
            }
            Frame::Nullify(f) => {
                h.write_u8(f.trick_kind as u8);
                match f.source_seat {
                    Some(s) => {
                        h.write_u8(1);
                        h.write_u8(s.0);
                    }
                    None => h.write_u8(0),
                }
                match f.target_seat {
                    Some(s) => {
                        h.write_u8(1);
                        h.write_u8(s.0);
                    }
                    None => h.write_u8(0),
                }
                h.write_u8(f.origin_seat.0);
                h.write_u8(f.seat_offset);
                h.write_u8(f.depth);
                h.write_bool(f.currently_effective);
                h.write_u8(f.in_flight_cards.len() as u8);
                for &c in f.in_flight_cards.iter() {
                    h.write_u8(c.0);
                }
            }
            Frame::Judge(f) => {
                h.write_u8(f.seat.0);
                h.write_u8(f.stage as u8);
                match f.card_id {
                    Some(c) => {
                        h.write_u8(1);
                        h.write_u8(c.0);
                    }
                    None => h.write_u8(0),
                }
                h.write_u8(f.retried_seats);
                match f.result {
                    Some(r) => {
                        h.write_u8(1);
                        h.write_u8(r.card_id.0);
                        h.write_u8(r.suit as u8);
                        h.write_u8(r.rank.0);
                    }
                    None => h.write_u8(0),
                }
            }
            Frame::Retrial(f) => {
                h.write_u8(f.retrier.0);
                h.write_u8(f.mode as u8);
                h.write_bool(f.black_only);
            }
            Frame::DelayedTrick(f) => {
                h.write_u8(f.seat.0);
                h.write_u8(f.card_id.0);
                h.write_u8(f.virtual_as as u8);
                h.write_u8(f.stage as u8);
                h.write_bool(f.nullified);
                match f.judge_result {
                    Some(r) => {
                        h.write_u8(1);
                        h.write_u8(r.card_id.0);
                        h.write_u8(r.suit as u8);
                        h.write_u8(r.rank.0);
                    }
                    None => h.write_u8(0),
                }
            }
            Frame::EightDiagram(f) => {
                h.write_u8(f.seat.0);
                h.write_u8(f.respond_kind as u8);
                h.write_u8(f.stage as u8);
                match f.judge_result {
                    Some(r) => {
                        h.write_u8(1);
                        h.write_u8(r.card_id.0);
                        h.write_u8(r.suit as u8);
                        h.write_u8(r.rank.0);
                    }
                    None => h.write_u8(0),
                }
            }
            Frame::MultiTrick(f) => {
                h.write_u8(f.user.0);
                hash_card_play(&f.card_play, h);
                h.write_u8(f.targets.len() as u8);
                for &t in f.targets.iter() {
                    h.write_u8(t.0);
                }
                h.write_u8(f.target_idx);
                h.write_u8(f.stage as u8);
                h.write_bool(f.current_target_nullified);
                h.write_bool(f.cancel_current_target);
                h.write_bool(f.eight_diagram_checked);
                h.write_u8(f.amazing_grace_pool.len() as u8);
                for &c in f.amazing_grace_pool.iter() {
                    h.write_u8(c.0);
                }
            }
            Frame::ChainPropagate(f) => {
                match f.source {
                    Some(s) => {
                        h.write_u8(1);
                        h.write_u8(s.0);
                    }
                    None => h.write_u8(0),
                }
                h.write_u8(f.amount);
                h.write_u8(f.element as u8);
                match &f.from_card {
                    Some(cp) => {
                        h.write_u8(1);
                        hash_card_play(cp, h);
                    }
                    None => h.write_u8(0),
                }
                h.write_u8(f.origin_seat.0);
                h.write_u8(f.seat_offset);
            }
            Frame::SingleTrick(f) => {
                h.write_u8(f.user.0);
                h.write_u8(f.target.0);
                match f.secondary_target {
                    Some(s) => {
                        h.write_u8(1);
                        h.write_u8(s.0);
                    }
                    None => h.write_u8(0),
                }
                hash_card_play(&f.card_play, h);
                h.write_u8(f.stage.tag() as u8);
                match f.stage {
                    SingleTrickStage::CardUsing
                    | SingleTrickStage::TargetSpecified
                    | SingleTrickStage::TargetConfirmed
                    | SingleTrickStage::Nullify
                    | SingleTrickStage::Resolve
                    | SingleTrickStage::CollateralAwaitSlash
                    | SingleTrickStage::FireAttackAwaitShow
                    | SingleTrickStage::FireAttackApplyDamage
                    | SingleTrickStage::Cleanup => {}
                    SingleTrickStage::DuelAwaitSlash {
                        responder,
                        opponent,
                        slashes_responded,
                    } => {
                        h.write_u8(responder.0);
                        h.write_u8(opponent.0);
                        h.write_u8(slashes_responded);
                    }
                    SingleTrickStage::FireAttackAwaitDiscard { shown_suit } => {
                        h.write_u8(shown_suit as u8);
                    }
                }
                h.write_bool(f.nullified);
                h.write_u8(f.duel_slashes_required_by_target);
                h.write_u8(f.duel_slashes_required_by_user);
            }
            Frame::Pindian(f) => {
                h.write_u8(f.initiator.0);
                h.write_u8(f.target.0);
                match f.initiator_card {
                    Some(c) => {
                        h.write_u8(1);
                        h.write_u8(c.0);
                    }
                    None => h.write_u8(0),
                }
                match f.target_card {
                    Some(c) => {
                        h.write_u8(1);
                        h.write_u8(c.0);
                    }
                    None => h.write_u8(0),
                }
                h.write_u8(f.stage as u8);
            }
            Frame::RespondSlash(f) => {
                h.write_u8(f.responder.0);
                h.write_u8(f.respond_kind as u8);
                match f.source_seat {
                    Some(s) => {
                        h.write_u8(1);
                        h.write_u8(s.0);
                    }
                    None => h.write_u8(0),
                }
                match f.target_seat {
                    Some(s) => {
                        h.write_u8(1);
                        h.write_u8(s.0);
                    }
                    None => h.write_u8(0),
                }
            }
            Frame::DoubleSwords(f) => {
                h.write_u8(f.attacker.0);
                h.write_u8(f.target.0);
                h.write_u8(f.stage as u8);
            }
            Frame::Blade(f) => {
                h.write_u8(f.user.0);
                h.write_u8(f.target.0);
                h.write_u8(f.stage as u8);
            }
            Frame::Axe(f) => {
                h.write_u8(f.user.0);
                h.write_u8(f.target.0);
                h.write_u8(f.stage as u8);
            }
            Frame::IceSword(f) => {
                h.write_u8(f.chooser.0);
                h.write_u8(f.target.0);
                h.write_u8(f.remaining_discards);
            }
        }
    }
}

fn hash_card_play(cp: &CardPlay, h: &mut StableHasher) {
    h.write_u8(cp.kind as u8);
    match cp.suit {
        Some(s) => {
            h.write_u8(1);
            h.write_u8(s as u8);
        }
        None => h.write_u8(0),
    }
    h.write_u8(cp.color as u8);
    match cp.rank {
        Some(r) => {
            h.write_u8(1);
            h.write_u8(r.0);
        }
        None => h.write_u8(0),
    }
    match cp.source_skill {
        Some(sk) => {
            h.write_u8(1);
            h.write_u16(sk as u16);
        }
        None => h.write_u8(0),
    }
    h.write_u8(cp.cards.len() as u8);
    for &c in cp.cards.iter() {
        h.write_u8(c.0);
    }
}

/// Compact `Copy` record of the currently active pending decision (if any).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum PendingDecisionKind {
    #[default]
    None,
    DraftLord {
        candidates: [GeneralId; 5],
    },
    DraftOther {
        candidates: [GeneralId; 3],
        lord_general: GeneralId,
    },
    PlayPhase,
    DiscardPhase {
        required_count: u8,
    },
    ChooseTriggerSkill {
        timing: Timing,
        bucket: SkillBucket,
        options: FixedVec<SkillId, 8>,
    },
    ChooseZoneCard {
        target: Seat,
        allow_hand: bool,
        allow_equip: bool,
        allow_judge: bool,
        equip_slot_mask: u8,
        reason: ChooseZoneReason,
    },
    ChooseOption {
        option_count: u8,
    },
    RespondSlashJink {
        slash_user: Seat,
        target: Seat,
    },
    RespondDying {
        dying_seat: Seat,
        allow_alcohol: bool,
        damage_source: Option<Seat>,
    },
    RespondNullify {
        trick_kind: CardKind,
        source_seat: Option<Seat>,
        target_seat: Option<Seat>,
        depth: u8,
        currently_effective: bool,
    },
    SelectRetrialCard {
        black_only: bool,
    },
    RespondMultiTrick {
        trick_kind: CardKind,
        user: Seat,
        target: Seat,
    },
    SelectAmazingGraceCard,
    RespondDuelSlash {
        opponent: Seat,
    },
    RespondCollateralSlash {
        trick_user: Seat,
        victim_seat: Seat,
    },
    FireAttackShow {
        trick_user: Seat,
    },
    FireAttackDiscard {
        target: Seat,
        required_suit: Suit,
    },
    SelectPindianCard {
        opponent: Seat,
        is_initiator: bool,
    },
    RespondSlash {
        respond_kind: RespondKind,
        source_seat: Option<Seat>,
        target_seat: Option<Seat>,
    },
    DoubleSwordsChoice,
    DoubleSwordsDiscard,
    BladeSlash {
        target: Seat,
    },
    AxeDiscard,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct PendingDecision {
    pub prompt_id: PromptId,
    pub seat: Seat,
    pub kind: PendingDecisionKind,
}

#[repr(u8)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum PendingDecisionTag {
    None = 0,
    PlayPhase = 1,
    DiscardPhase = 2,
    ChooseTriggerSkill = 3,
    ChooseZoneCard = 4,
    ChooseOption = 5,
    DraftLord = 6,
    DraftOther = 7,
    RespondSlashJink = 8,
    RespondDying = 9,
    RespondNullify = 10,
    SelectRetrialCard = 11,
    RespondMultiTrick = 12,
    SelectAmazingGraceCard = 13,
    RespondDuelSlash = 14,
    RespondCollateralSlash = 15,
    FireAttackShow = 16,
    FireAttackDiscard = 17,
    SelectPindianCard = 18,
    RespondSlash = 19,
    DoubleSwordsChoice = 20,
    DoubleSwordsDiscard = 21,
    BladeSlash = 22,
    AxeDiscard = 23,
}

impl PendingDecisionKind {
    const fn tag(&self) -> PendingDecisionTag {
        match self {
            PendingDecisionKind::None => PendingDecisionTag::None,
            PendingDecisionKind::PlayPhase => PendingDecisionTag::PlayPhase,
            PendingDecisionKind::DiscardPhase { .. } => PendingDecisionTag::DiscardPhase,
            PendingDecisionKind::ChooseTriggerSkill { .. } => {
                PendingDecisionTag::ChooseTriggerSkill
            }
            PendingDecisionKind::ChooseZoneCard { .. } => PendingDecisionTag::ChooseZoneCard,
            PendingDecisionKind::ChooseOption { .. } => PendingDecisionTag::ChooseOption,
            PendingDecisionKind::DraftLord { .. } => PendingDecisionTag::DraftLord,
            PendingDecisionKind::DraftOther { .. } => PendingDecisionTag::DraftOther,
            PendingDecisionKind::RespondSlashJink { .. } => PendingDecisionTag::RespondSlashJink,
            PendingDecisionKind::RespondDying { .. } => PendingDecisionTag::RespondDying,
            PendingDecisionKind::RespondNullify { .. } => PendingDecisionTag::RespondNullify,
            PendingDecisionKind::SelectRetrialCard { .. } => PendingDecisionTag::SelectRetrialCard,
            PendingDecisionKind::RespondMultiTrick { .. } => PendingDecisionTag::RespondMultiTrick,
            PendingDecisionKind::SelectAmazingGraceCard => {
                PendingDecisionTag::SelectAmazingGraceCard
            }
            PendingDecisionKind::RespondDuelSlash { .. } => PendingDecisionTag::RespondDuelSlash,
            PendingDecisionKind::RespondCollateralSlash { .. } => {
                PendingDecisionTag::RespondCollateralSlash
            }
            PendingDecisionKind::FireAttackShow { .. } => PendingDecisionTag::FireAttackShow,
            PendingDecisionKind::FireAttackDiscard { .. } => PendingDecisionTag::FireAttackDiscard,
            PendingDecisionKind::SelectPindianCard { .. } => PendingDecisionTag::SelectPindianCard,
            PendingDecisionKind::RespondSlash { .. } => PendingDecisionTag::RespondSlash,
            PendingDecisionKind::DoubleSwordsChoice => PendingDecisionTag::DoubleSwordsChoice,
            PendingDecisionKind::DoubleSwordsDiscard => PendingDecisionTag::DoubleSwordsDiscard,
            PendingDecisionKind::BladeSlash { .. } => PendingDecisionTag::BladeSlash,
            PendingDecisionKind::AxeDiscard => PendingDecisionTag::AxeDiscard,
        }
    }
}

impl PendingDecision {
    pub fn is_active(&self) -> bool {
        !matches!(self.kind, PendingDecisionKind::None)
    }

    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_u64(self.prompt_id.0);
        h.write_u8(self.seat.0);
        h.write_u8(self.kind.tag() as u8);
        match self.kind {
            PendingDecisionKind::None
            | PendingDecisionKind::PlayPhase
            | PendingDecisionKind::SelectAmazingGraceCard
            | PendingDecisionKind::DoubleSwordsChoice
            | PendingDecisionKind::DoubleSwordsDiscard
            | PendingDecisionKind::AxeDiscard => {}
            PendingDecisionKind::DraftLord { candidates } => {
                for g in candidates {
                    h.write_u8(g.0);
                }
            }
            PendingDecisionKind::DraftOther {
                candidates,
                lord_general,
            } => {
                for g in candidates {
                    h.write_u8(g.0);
                }
                h.write_u8(lord_general.0);
            }
            PendingDecisionKind::DiscardPhase { required_count } => {
                h.write_u8(required_count);
            }
            PendingDecisionKind::ChooseTriggerSkill {
                timing,
                bucket,
                options,
            } => {
                h.write_u8(timing as u8);
                h.write_u8(bucket as u8);
                h.write_u8(options.len() as u8);
                for &s in options.iter() {
                    h.write_u16(s as u16);
                }
            }
            PendingDecisionKind::ChooseZoneCard {
                target,
                allow_hand,
                allow_equip,
                allow_judge,
                equip_slot_mask,
                reason,
            } => {
                h.write_u8(target.0);
                h.write_bool(allow_hand);
                h.write_bool(allow_equip);
                h.write_bool(allow_judge);
                h.write_u8(equip_slot_mask);
                h.write_u8(reason as u8);
            }
            PendingDecisionKind::ChooseOption { option_count } => {
                h.write_u8(option_count);
            }
            PendingDecisionKind::RespondSlashJink { slash_user, target } => {
                h.write_u8(slash_user.0);
                h.write_u8(target.0);
            }
            PendingDecisionKind::RespondDying {
                dying_seat,
                allow_alcohol,
                damage_source,
            } => {
                h.write_u8(dying_seat.0);
                h.write_bool(allow_alcohol);
                match damage_source {
                    Some(s) => {
                        h.write_u8(1);
                        h.write_u8(s.0);
                    }
                    None => h.write_u8(0),
                }
            }
            PendingDecisionKind::RespondNullify {
                trick_kind,
                source_seat,
                target_seat,
                depth,
                currently_effective,
            } => {
                h.write_u8(trick_kind as u8);
                match source_seat {
                    Some(s) => {
                        h.write_u8(1);
                        h.write_u8(s.0);
                    }
                    None => h.write_u8(0),
                }
                match target_seat {
                    Some(s) => {
                        h.write_u8(1);
                        h.write_u8(s.0);
                    }
                    None => h.write_u8(0),
                }
                h.write_u8(depth);
                h.write_bool(currently_effective);
            }
            PendingDecisionKind::SelectRetrialCard { black_only } => {
                h.write_bool(black_only);
            }
            PendingDecisionKind::RespondMultiTrick {
                trick_kind,
                user,
                target,
            } => {
                h.write_u8(trick_kind as u8);
                h.write_u8(user.0);
                h.write_u8(target.0);
            }
            PendingDecisionKind::RespondDuelSlash { opponent } => {
                h.write_u8(opponent.0);
            }
            PendingDecisionKind::RespondCollateralSlash {
                trick_user,
                victim_seat,
            } => {
                h.write_u8(trick_user.0);
                h.write_u8(victim_seat.0);
            }
            PendingDecisionKind::FireAttackShow { trick_user } => {
                h.write_u8(trick_user.0);
            }
            PendingDecisionKind::FireAttackDiscard {
                target,
                required_suit,
            } => {
                h.write_u8(target.0);
                h.write_u8(required_suit as u8);
            }
            PendingDecisionKind::SelectPindianCard {
                opponent,
                is_initiator,
            } => {
                h.write_u8(opponent.0);
                h.write_bool(is_initiator);
            }
            PendingDecisionKind::RespondSlash {
                respond_kind,
                source_seat,
                target_seat,
            } => {
                h.write_u8(respond_kind as u8);
                match source_seat {
                    Some(s) => {
                        h.write_u8(1);
                        h.write_u8(s.0);
                    }
                    None => h.write_u8(0),
                }
                match target_seat {
                    Some(s) => {
                        h.write_u8(1);
                        h.write_u8(s.0);
                    }
                    None => h.write_u8(0),
                }
            }
            PendingDecisionKind::BladeSlash { target } => {
                h.write_u8(target.0);
            }
        }
    }
}

/// Structured invariant violation error reported by `GameState::verify_invariants`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InvariantError {
    CardCountMismatch {
        expected: usize,
        actual: usize,
    },
    DuplicateCard(CardId),
    MissingCard(CardId),
    ZoneMismatch {
        card_id: CardId,
        table: Zone,
        container: Zone,
    },
    EquipSlotInvalid {
        seat: Seat,
        slot: EquipSlot,
        card_id: CardId,
    },
    StackEmptyWhilePlaying,
    MoveBatchLeak {
        batch_idx: usize,
    },
    InvalidSeatCount(u8),
}

/// Complete, zero-heap, `Copy` POD game state (ADR-0004).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct GameState {
    pub match_id: u64,
    pub config: MatchConfig,
    pub status: MatchStatus,
    pub result: Option<MatchResult>,
    pub frame_seq: u64,
    pub next_prompt_id: u64,
    pub turn_count: u16,
    pub round: u16,
    pub active_turn_seat: Seat,
    pub active_phase: Option<Phase>,
    pub rng: GameRng,
    pub players: [PlayerState; SEAT_COUNT as usize],
    pub zones: CardZones,
    pub stack: FixedVec<StackEntry, CONTINUATION_STACK_CAP>,
    pub move_batches: [MoveBatch; MOVE_BATCH_POOL_CAP],
    pub pending: PendingDecision,
    /// Deterministic blind-pick permutation table for the active `ChooseZoneCard` prompt:
    /// `HiddenHandSlot(i)` maps to `pending_blind_map[i]`.
    pub pending_blind_map: FixedVec<CardId, CARD_COUNT>,
    /// General picks archived in `Seat Order` (populated during two-stage `Drafting`).
    pub draft_picks: [GeneralId; SEAT_COUNT as usize],
    /// Outcome of the most recently resolved `NullifyFrame` window.
    pub last_nullify_outcome: Option<NullifyOutcome>,
    /// Result of the most recently resolved `JudgeFrame` window (`None` on empty-deck skip).
    pub last_judge_result: Option<JudgeResult>,
    /// Outcome of the most recently resolved `PindianFrame` window.
    pub last_pindian_result: Option<PindianOutcome>,
    /// Outcome of the most recently resolved `EightDiagramFrame` (`Some(true)` = virtual Jink succeeded).
    pub last_eight_diagram_succeeded: Option<bool>,
    /// Outcome of the most recently resolved `RespondSlashFrame` (`Some(CardPlay)` if responded, `None` if passed).
    pub last_slash_response: Option<CardPlay>,
}

impl GameState {
    /// Construct a deterministic 8-player match initialized with shuffled roles (Lord at Seat 0)
    /// and a two-stage secret general draft (`DraftLord` -> `DraftOther`) before dealing 4 cards
    /// per seat and entering Lord's Turn 1.
    pub fn new_match(config: MatchConfig, seed: u64) -> Self {
        crate::engine::draft::init_new_match(config, seed)
    }

    /// Setup helper for tests and `ScenarioBuilder`: places a specific physical card into `to`
    /// while preserving exact 160-card conservation.
    pub fn force_place_card_for_setup(&mut self, card_id: CardId, to: Zone) {
        if let Zone::EquipmentZone(seat, slot) = to
            && let Some(existing) = self.zones.equip(seat, slot)
            && existing != card_id
        {
            self.zones
                .relocate_card_raw(existing, Zone::DiscardPile, None);
        }
        self.zones.relocate_card_raw(card_id, to, None);
    }

    pub fn force_place_judge_card_for_setup(
        &mut self,
        card_id: CardId,
        seat: Seat,
        virtual_as: CardKind,
    ) {
        self.zones
            .relocate_card_raw(card_id, Zone::JudgeZone(seat), Some(virtual_as));
    }

    pub fn pin_draw_pile_top_for_setup(&mut self, cards_top_first: &[CardId]) {
        for &c in cards_top_first.iter().rev() {
            self.zones.pin_to_draw_pile_top(c);
        }
    }

    pub fn alloc_prompt_id(&mut self) -> PromptId {
        let id = PromptId(self.next_prompt_id);
        self.next_prompt_id += 1;
        id
    }

    pub(crate) fn alloc_move_batch(&mut self, reason: MoveReason, actor: Option<Seat>) -> u8 {
        for (idx, slot) in self.move_batches.iter_mut().enumerate() {
            if !slot.in_use {
                *slot = MoveBatch {
                    in_use: true,
                    reason,
                    actor,
                    entries: FixedVec::new(),
                };
                return idx as u8;
            }
        }
        panic!("MoveBatch pool capacity ({MOVE_BATCH_POOL_CAP}) exceeded");
    }

    pub(crate) fn free_move_batch(&mut self, batch_idx: u8) {
        self.move_batches[usize::from(batch_idx)] = MoveBatch::default();
    }

    /// Cross-platform deterministic 64-bit state hash covering all rules-relevant fields
    /// AND the embedded `ChaCha8Rng` `(seed, stream, word_pos)` cursor.
    pub fn state_hash(&self) -> u64 {
        let mut h = StableHasher::new();
        h.write_u64(self.match_id);
        h.write_u8(self.config.seat_count);
        h.write_u16(self.config.turn_limit);
        h.write_u8(self.status as u8);
        match self.result {
            Some(r) => {
                h.write_u8(1);
                h.write_u8(r as u8);
            }
            None => h.write_u8(0),
        }
        h.write_u64(self.frame_seq);
        h.write_u64(self.next_prompt_id);
        h.write_u16(self.turn_count);
        h.write_u16(self.round);
        h.write_u8(self.active_turn_seat.0);
        match self.active_phase {
            Some(p) => {
                h.write_u8(1);
                h.write_u8(p as u8);
            }
            None => h.write_u8(0),
        }
        // Embedded ChaCha8Rng state & cursor
        h.write_bytes(&self.rng.seed_bytes());
        h.write_u64(self.rng.stream());
        h.write_u128(self.rng.word_pos());

        for player in &self.players {
            player.hash_into(&mut h);
        }
        self.zones.hash_into(&mut h);

        h.write_u16(self.stack.len() as u16);
        for entry in self.stack.iter() {
            entry.hash_into(&mut h);
        }
        for batch in &self.move_batches {
            batch.hash_into(&mut h);
        }
        self.pending.hash_into(&mut h);
        h.write_u16(self.pending_blind_map.len() as u16);
        for &c in self.pending_blind_map.iter() {
            h.write_u8(c.0);
        }
        for &g in &self.draft_picks {
            h.write_u8(g.0);
        }
        match self.last_nullify_outcome {
            Some(o) => {
                h.write_u8(1);
                h.write_bool(o.was_nullified);
                h.write_u8(o.depth);
            }
            None => h.write_u8(0),
        }
        match self.last_judge_result {
            Some(r) => {
                h.write_u8(1);
                h.write_u8(r.card_id.0);
                h.write_u8(r.suit as u8);
                h.write_u8(r.rank.0);
            }
            None => h.write_u8(0),
        }
        match self.last_pindian_result {
            Some(p) => {
                h.write_u8(1);
                h.write_u8(p.initiator.0);
                h.write_u8(p.target.0);
                h.write_u8(p.initiator_card.0);
                h.write_u8(p.initiator_rank.0);
                h.write_u8(p.target_card.0);
                h.write_u8(p.target_rank.0);
                h.write_bool(p.initiator_won);
            }
            None => h.write_u8(0),
        }
        match self.last_eight_diagram_succeeded {
            Some(v) => {
                h.write_u8(1);
                h.write_bool(v);
            }
            None => h.write_u8(0),
        }
        match &self.last_slash_response {
            Some(cp) => {
                h.write_u8(1);
                hash_card_play(cp, &mut h);
            }
            None => h.write_u8(0),
        }
        h.finish()
    }

    /// Enforce global structural invariants:
    /// 1. Exact 160-card conservation across the 7 mutually exclusive zones (no duplicates, no missing, exact sync with `card_zone[160]`).
    /// 2. Valid equipment slot matches.
    /// 3. Continuation stack and move-batch pool consistency.
    pub fn verify_invariants(&self) -> Result<(), InvariantError> {
        if self.config.seat_count != SEAT_COUNT {
            return Err(InvariantError::InvalidSeatCount(self.config.seat_count));
        }

        let mut seen = [false; CARD_COUNT];
        let mut total = 0usize;

        let mut visit = |card_id: CardId, container_zone: Zone| -> Result<(), InvariantError> {
            let idx = card_id.index();
            if idx >= CARD_COUNT {
                return Err(InvariantError::MissingCard(card_id));
            }
            if seen[idx] {
                return Err(InvariantError::DuplicateCard(card_id));
            }
            let table_zone = self.zones.card_zone[idx];
            if table_zone != container_zone {
                return Err(InvariantError::ZoneMismatch {
                    card_id,
                    table: table_zone,
                    container: container_zone,
                });
            }
            seen[idx] = true;
            total += 1;
            Ok(())
        };

        for &c in self.zones.draw_pile.iter() {
            visit(c, Zone::DrawPile)?;
        }
        for &c in self.zones.discard_pile.iter() {
            visit(c, Zone::DiscardPile)?;
        }
        for &c in self.zones.processing_zone.iter() {
            visit(c, Zone::ProcessingZone)?;
        }
        for s in 0..SEAT_COUNT {
            let seat = Seat(s);
            for &c in self.zones.hands[seat.index()].iter() {
                visit(c, Zone::Hand(seat))?;
            }
            for slot in EquipSlot::ALL {
                if let Some(c) = self.zones.equips[seat.index()][slot.index()] {
                    if card_def(c).kind.equip_slot() != Some(slot) {
                        return Err(InvariantError::EquipSlotInvalid {
                            seat,
                            slot,
                            card_id: c,
                        });
                    }
                    visit(c, Zone::EquipmentZone(seat, slot))?;
                }
            }
            for jc in self.zones.judge_zones[seat.index()].iter() {
                visit(jc.card_id, Zone::JudgeZone(seat))?;
            }
        }
        for &c in self.zones.special_pile_cards.iter() {
            let z = self.zones.card_zone[c.index()];
            if !matches!(z, Zone::SpecialPile(_, _)) {
                return Err(InvariantError::ZoneMismatch {
                    card_id: c,
                    table: z,
                    container: Zone::SpecialPile(Seat(0), SpecialPileKind::Qianxun),
                });
            }
            visit(c, z)?;
        }

        if total != CARD_COUNT {
            return Err(InvariantError::CardCountMismatch {
                expected: CARD_COUNT,
                actual: total,
            });
        }
        for (idx, was_seen) in seen.iter().enumerate() {
            if !was_seen {
                return Err(InvariantError::MissingCard(CardId(idx as u8)));
            }
        }

        if matches!(self.status, MatchStatus::Drafting | MatchStatus::Playing)
            && self.stack.is_empty()
        {
            return Err(InvariantError::StackEmptyWhilePlaying);
        }

        // Verify every in-use move batch is referenced by an active MoveCardsFrame on the stack
        for (idx, batch) in self.move_batches.iter().enumerate() {
            if batch.in_use {
                let referenced = self.stack.iter().any(|entry| {
                    matches!(
                        entry.frame,
                        Frame::MoveCards(MoveCardsFrame { batch_idx, .. }) if usize::from(batch_idx) == idx
                    )
                });
                if !referenced {
                    return Err(InvariantError::MoveBatchLeak { batch_idx: idx });
                }
            }
        }

        Ok(())
    }
}
