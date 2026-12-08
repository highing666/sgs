//! Deterministic per-seat pure public board shadow and observation state updated strictly
//! from `&ViewEvent` (ADR-0006, spec 03 §1.2 & §4).
//!
//! Used by `AiSeat::observe` and `AiSeat::rebuild_from_history` so live incremental observation
//! and cold-start mid-match takeover history rebuild produce 100% bit-identical tactical context,
//! 105-dim `Role` beliefs, and 7-factor `HandNegEvidence`.

use sgs_core::{
    CardId, CardKind, EquipSlot, GameRng, GeneralId, HandNegEvidence, Phase, Rank, RespondReason,
    Role, SEAT_COUNT, Seat, SkillId, SpecialPileKind, Suit, Timing, ViewEvent, Zone, card_def,
    general_def, limited_skill_bit,
};

use crate::belief::{BeliefState, BeliefUpdater, ROLE_PERM_COUNT};
use crate::weights::EvalWeights;

/// Semantic cause of the currently active `Judge` window (covering both `Phase::Judge`
/// delayed tricks and non-`Judge`-phase skill judges).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum JudgeSource {
    Indulgence,
    SupplyShortage,
    Lightning,
    EightDiagram,
    Luoshen,
    Leiji { owner: Seat },
    Tieqi { attacker: Seat },
    Unknown,
}

/// Snapshot of an in-flight `Judge` window observed from public `ViewEvent`s.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct ActiveJudge {
    pub judge_seat: Seat,
    pub source: JudgeSource,
    pub current_card: CardId,
    pub current_suit: Suit,
    pub current_rank: Rank,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ActiveSlash {
    user: Seat,
    remaining_targets: Vec<Seat>,
}

/// Shadow entry inside a seat's public `Judge Zone`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct JudgeShadow {
    pub card_id: Option<CardId>,
    pub virtual_as: CardKind,
}

/// In-flight multi-event active/triggered skill context reconstructed from public `ViewEvent`s.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum PendingSkill {
    Lijian {
        actor: Seat,
    },
    Dimeng {
        actor: Seat,
        first_transfer: Option<(Seat, Seat, u16)>,
    },
    Rende {
        actor: Seat,
    },
    Jieyin {
        actor: Seat,
    },
    Fankui {
        actor: Seat,
    },
    Fangzhu {
        actor: Seat,
    },
    GuoseRemove {
        actor: Seat,
    },
    Qingnang {
        actor: Seat,
    },
    Yiji {
        actor: Seat,
    },
    Haoshi {
        actor: Seat,
    },
    Jieming {
        actor: Seat,
    },
    Huangtian {
        actor: Seat,
    },
}

/// Tracks an in-flight 【火攻】 (`FireAttack`) so a missed suit-discard updates `HandNegEvidence`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingFireAttack {
    pub attacker: Seat,
    pub target: Seat,
    pub shown_suit: Option<Suit>,
}

/// Tracks an in-flight trick whose `Nullification` window may be active, including chain polarity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ActiveTrick {
    pub trick_kind: CardKind,
    pub remaining_targets: Vec<Seat>,
    pub nullify_chain_effective: bool,
}

impl ActiveTrick {
    #[inline]
    pub(crate) fn current_target(&self) -> Option<Seat> {
        self.remaining_targets.first().copied()
    }
}

/// Tracks an in-flight `Dismantlement` or `Snatch` against a seat with a non-empty `Judge Zone`
/// so `CardsMoved` disambiguates removing a delayed trick (helpful) vs stealing/discarding Hand/Equip.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingDisrupt {
    pub actor: Seat,
    pub target: Seat,
    pub is_snatch: bool,
}

/// Tracks an active `Lord Skill` faction response chain (`Hujia` / `Jijiang`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingLordChain {
    pub lord: Seat,
    pub skill_id: SkillId,
}

/// Pure public per-`Seat` board shadow reconstructed solely from `&ViewEvent`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicSeatShadow {
    pub general: Option<GeneralId>,
    pub hp: i8,
    pub max_hp: i8,
    pub alive: bool,
    pub revealed_role: Option<Role>,
    pub hand_count: usize,
    pub equips: [Option<CardId>; 4],
    pub judge_zone: Vec<JudgeShadow>,
    pub special_pile_counts: [u8; 2],
    pub turned_over: bool,
    pub chained: bool,
    pub limited_used_mask: u32,
    pub acted_offensively_in_play: bool,
}

impl PublicSeatShadow {
    fn new(seat: Seat) -> Self {
        let is_lord = seat == Seat::LORD;
        let max_hp = if is_lord { 5 } else { 4 };
        Self {
            general: None,
            hp: max_hp,
            max_hp,
            alive: true,
            revealed_role: is_lord.then_some(Role::Lord),
            hand_count: 0,
            equips: [None; 4],
            judge_zone: Vec::new(),
            special_pile_counts: [0; 2],
            turned_over: false,
            chained: false,
            limited_used_mask: 0,
            acted_offensively_in_play: false,
        }
    }

    #[inline]
    pub fn equip(&self, slot: EquipSlot) -> Option<CardId> {
        self.equips[slot.index()]
    }

    #[inline]
    pub fn special_pile_count(&self, kind: SpecialPileKind) -> u8 {
        self.special_pile_counts[special_pile_index(kind)]
    }

    #[inline]
    pub fn has_judge_kind(&self, kind: CardKind) -> bool {
        self.judge_zone.iter().any(|j| j.virtual_as == kind)
    }

    #[inline]
    pub fn equip_count(&self) -> usize {
        self.equips.iter().filter(|e| e.is_some()).count()
    }
}

#[inline]
const fn special_pile_index(kind: SpecialPileKind) -> usize {
    match kind {
        SpecialPileKind::Qianxun => 0,
        SpecialPileKind::PublicPile => 1,
    }
}

/// Lightweight pure public table shadow reconstructed strictly from `&ViewEvent`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicBoardShadow {
    seats: [PublicSeatShadow; SEAT_COUNT as usize],
    generals_revealed: bool,
    active_turn_seat: Seat,
    active_phase: Option<Phase>,
    active_slash: Option<ActiveSlash>,
    active_trick: Option<ActiveTrick>,
    pending_judge_source: Option<JudgeSource>,
    active_judge: Option<ActiveJudge>,
    pending_delayed_trick: Option<(Seat, CardKind)>,
    pending_disrupt: Option<PendingDisrupt>,
    pending_skill: Option<PendingSkill>,
    pending_lord_chain: Option<PendingLordChain>,
    pending_fire_attack: Option<PendingFireAttack>,
}

impl Default for PublicBoardShadow {
    fn default() -> Self {
        Self::new()
    }
}

impl PublicBoardShadow {
    pub fn new() -> Self {
        Self {
            seats: core::array::from_fn(|i| PublicSeatShadow::new(Seat(i as u8))),
            generals_revealed: false,
            active_turn_seat: Seat::LORD,
            active_phase: None,
            active_slash: None,
            active_trick: None,
            pending_judge_source: None,
            active_judge: None,
            pending_delayed_trick: None,
            pending_disrupt: None,
            pending_skill: None,
            pending_lord_chain: None,
            pending_fire_attack: None,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    #[inline]
    pub fn seat(&self, seat: Seat) -> &PublicSeatShadow {
        &self.seats[seat.index()]
    }

    #[inline]
    pub fn seats(&self) -> &[PublicSeatShadow; SEAT_COUNT as usize] {
        &self.seats
    }

    #[inline]
    pub const fn generals_revealed(&self) -> bool {
        self.generals_revealed
    }

    #[inline]
    pub const fn active_turn_seat(&self) -> Seat {
        self.active_turn_seat
    }

    #[inline]
    pub const fn active_phase(&self) -> Option<Phase> {
        self.active_phase
    }

    #[inline]
    pub fn lord_general(&self) -> Option<GeneralId> {
        self.seats[Seat::LORD.index()].general
    }

    #[inline]
    pub fn alive_count(&self) -> u8 {
        self.seats.iter().filter(|s| s.alive).count() as u8
    }

    #[inline]
    pub(crate) fn active_slash_target(&self) -> Option<Seat> {
        self.active_slash
            .as_ref()
            .and_then(|s| s.remaining_targets.first().copied())
    }

    #[inline]
    pub(crate) const fn active_judge(&self) -> Option<ActiveJudge> {
        self.active_judge
    }

    #[inline]
    pub(crate) const fn pending_skill(&self) -> Option<PendingSkill> {
        self.pending_skill
    }

    #[inline]
    pub(crate) const fn pending_disrupt(&self) -> Option<PendingDisrupt> {
        self.pending_disrupt
    }

    #[inline]
    pub(crate) const fn pending_lord_chain(&self) -> Option<PendingLordChain> {
        self.pending_lord_chain
    }

    #[inline]
    pub(crate) fn active_trick(&self) -> Option<&ActiveTrick> {
        self.active_trick.as_ref()
    }

    /// Return current Nullification chain polarity for `(target, trick_kind)` (`true` = trick will take effect
    /// unless nullified; `false` = trick is currently nullified and requires counter-nullification to restore).
    #[inline]
    pub(crate) fn active_trick_nullify_effective_for(
        &self,
        target: Seat,
        trick_kind: CardKind,
    ) -> bool {
        match self.active_trick.as_ref() {
            Some(at) if at.trick_kind == trick_kind && at.current_target() == Some(target) => {
                at.nullify_chain_effective
            }
            _ => true,
        }
    }

    #[inline]
    pub(crate) const fn pending_fire_attack(&self) -> Option<PendingFireAttack> {
        self.pending_fire_attack
    }

    /// Publicly observable seat distance (circular alive seat distance + horses + Mashu).
    pub fn distance(&self, from: Seat, to: Seat) -> Option<u8> {
        if !self.seats[from.index()].alive || !self.seats[to.index()].alive {
            return None;
        }
        if from == to {
            return Some(0);
        }
        let mut len = 0usize;
        let mut pos_from = 0usize;
        let mut pos_to = 0usize;
        for s in 0..SEAT_COUNT {
            if self.seats[usize::from(s)].alive {
                if s == from.0 {
                    pos_from = len;
                }
                if s == to.0 {
                    pos_to = len;
                }
                len += 1;
            }
        }
        if len <= 1 {
            return Some(0);
        }
        let diff = pos_from.abs_diff(pos_to);
        let raw = diff.min(len - diff) as i32;
        let mut dist = raw;
        let attacker = &self.seats[from.index()];
        let defender = &self.seats[to.index()];
        if attacker.equip(EquipSlot::OffensiveHorse).is_some() {
            dist -= 1;
        }
        if attacker
            .general
            .is_some_and(|g| general_def(g).skills.contains(&SkillId::Mashu))
        {
            dist -= 1;
        }
        if defender.equip(EquipSlot::DefensiveHorse).is_some() {
            dist += 1;
        }
        Some(dist.max(1) as u8)
    }

    /// Publicly observable attack range of `seat`.
    pub fn attack_range(&self, seat: Seat) -> u8 {
        self.seats[seat.index()]
            .equip(EquipSlot::Weapon)
            .and_then(|cid| card_def(cid).kind.weapon_range())
            .unwrap_or(1)
    }

    /// Whether `to` is publicly inside `from`'s attack range.
    pub fn in_attack_range(&self, from: Seat, to: Seat) -> bool {
        if from == to {
            return false;
        }
        self.distance(from, to)
            .is_some_and(|d| d <= self.attack_range(from))
    }

    /// Apply one public `ViewEvent` to mutate the public board shadow deterministically.
    pub(crate) fn apply_event(&mut self, event: &ViewEvent) {
        match event {
            ViewEvent::GeneralsRevealed { generals, max_hps } => {
                self.generals_revealed = true;
                for s in 0..usize::from(SEAT_COUNT) {
                    let seat = &mut self.seats[s];
                    seat.general = Some(generals[s]);
                    seat.max_hp = max_hps[s];
                    seat.hp = max_hps[s];
                    seat.alive = true;
                    seat.revealed_role = if s == 0 { Some(Role::Lord) } else { None };
                }
            }
            ViewEvent::TurnStarted { seat, .. } => {
                self.active_turn_seat = *seat;
                self.clear_phase_transients();
            }
            ViewEvent::PhaseStarted { seat, phase } => {
                self.active_phase = Some(*phase);
                if *phase == Phase::Play {
                    self.seats[seat.index()].acted_offensively_in_play = false;
                }
            }
            ViewEvent::PhaseEnded { .. } | ViewEvent::TurnEnded { .. } => {
                self.clear_phase_transients();
            }
            ViewEvent::CardsMoved {
                card_count,
                cards,
                from,
                to,
                ..
            } => {
                let count = usize::from(*card_count);

                // Track JudgeZone -> ProcessingZone transition during Phase::Judge to seed `active_trick`
                // for the delayed trick's Nullification window.
                let popped_judge_kind = if self.active_phase == Some(Phase::Judge)
                    && let Zone::JudgeZone(s) = *from
                    && *to == Zone::ProcessingZone
                {
                    let jz = &self.seats[s.index()].judge_zone;
                    cards
                        .as_ref()
                        .and_then(|ids| ids.last())
                        .and_then(|cid| {
                            jz.iter()
                                .rposition(|j| j.card_id == Some(*cid))
                                .map(|pos| jz[pos].virtual_as)
                        })
                        .or_else(|| jz.last().map(|j| j.virtual_as))
                        .map(|kind| (s, kind))
                } else {
                    None
                };
                if let Some((judge_seat, trick_kind)) = popped_judge_kind {
                    self.active_trick = Some(ActiveTrick {
                        trick_kind,
                        remaining_targets: vec![judge_seat],
                        nullify_chain_effective: true,
                    });
                }
                // 1. Remove from source zone.
                match *from {
                    Zone::Hand(s) => {
                        let seat = &mut self.seats[s.index()];
                        seat.hand_count = seat.hand_count.saturating_sub(count);
                    }
                    Zone::EquipmentZone(s, slot) => {
                        self.seats[s.index()].equips[slot.index()] = None;
                    }
                    Zone::JudgeZone(s) => {
                        let jz = &mut self.seats[s.index()].judge_zone;
                        if let Some(ids) = cards {
                            for cid in ids {
                                if let Some(pos) = jz.iter().rposition(|j| j.card_id == Some(*cid))
                                {
                                    jz.remove(pos);
                                } else {
                                    let _ = jz.pop();
                                }
                            }
                        } else {
                            for _ in 0..count {
                                let _ = jz.pop();
                            }
                        }
                    }
                    Zone::SpecialPile(s, kind) => {
                        let idx = special_pile_index(kind);
                        let c = &mut self.seats[s.index()].special_pile_counts[idx];
                        *c = c.saturating_sub(count.min(u8::MAX as usize) as u8);
                    }
                    Zone::DrawPile | Zone::DiscardPile | Zone::ProcessingZone => {}
                }

                // 2. Insert into destination zone.
                match *to {
                    Zone::Hand(s) => {
                        let seat = &mut self.seats[s.index()];
                        seat.hand_count = seat.hand_count.saturating_add(count);
                    }
                    Zone::EquipmentZone(s, slot) => {
                        if let Some(ids) = cards
                            && let Some(&cid) = ids.last()
                        {
                            self.seats[s.index()].equips[slot.index()] = Some(cid);
                        }
                    }
                    Zone::JudgeZone(s) => {
                        let pending_kind = self
                            .pending_delayed_trick
                            .take()
                            .filter(|(t, _)| *t == s)
                            .map(|(_, k)| k);
                        let jz = &mut self.seats[s.index()].judge_zone;
                        if let Some(ids) = cards {
                            for &cid in ids {
                                let virtual_as = pending_kind.unwrap_or_else(|| card_def(cid).kind);
                                jz.push(JudgeShadow {
                                    card_id: Some(cid),
                                    virtual_as,
                                });
                            }
                        } else if let Some(kind) = pending_kind {
                            for _ in 0..count {
                                jz.push(JudgeShadow {
                                    card_id: None,
                                    virtual_as: kind,
                                });
                            }
                        }
                    }
                    Zone::SpecialPile(s, kind) => {
                        let idx = special_pile_index(kind);
                        let c = &mut self.seats[s.index()].special_pile_counts[idx];
                        *c = c.saturating_add(count.min(u8::MAX as usize) as u8);
                    }
                    Zone::DrawPile | Zone::DiscardPile | Zone::ProcessingZone => {}
                }

                // 3. Advance/clear in-flight multi-event skill/disrupt trackers.
                if let Some(disrupt) = self.pending_disrupt
                    && from.owner() == Some(disrupt.target)
                {
                    self.pending_disrupt = None;
                }
                match self.pending_skill {
                    Some(PendingSkill::Rende { actor })
                    | Some(PendingSkill::Yiji { actor })
                    | Some(PendingSkill::Haoshi { actor })
                    | Some(PendingSkill::Huangtian { actor }) => {
                        if *from == Zone::Hand(actor) && matches!(*to, Zone::Hand(t) if t != actor)
                        {
                            self.pending_skill = None;
                        }
                    }
                    Some(PendingSkill::Fankui { actor }) => {
                        if *to == Zone::Hand(actor) && from.owner().is_some_and(|s| s != actor) {
                            self.pending_skill = None;
                        }
                    }
                    Some(PendingSkill::Jieming { actor }) => {
                        if *from == Zone::DrawPile && matches!(*to, Zone::Hand(t) if t != actor) {
                            self.pending_skill = None;
                        }
                    }
                    Some(PendingSkill::GuoseRemove { actor: _ }) => {
                        if matches!(*from, Zone::JudgeZone(_)) && *to == Zone::DiscardPile {
                            self.pending_skill = None;
                        }
                    }
                    Some(PendingSkill::Dimeng {
                        actor,
                        first_transfer,
                    }) => {
                        if let (Zone::Hand(s1), Zone::Hand(s2)) = (*from, *to)
                            && s1 != s2
                        {
                            if first_transfer.is_none() {
                                // If s2 now has only the cards s1 just moved (meaning s2 was empty),
                                // there will be no second CardsMoved event — clear now.
                                if self.seats[s2.index()].hand_count == count {
                                    self.pending_skill = None;
                                } else {
                                    self.pending_skill = Some(PendingSkill::Dimeng {
                                        actor,
                                        first_transfer: Some((s1, s2, *card_count)),
                                    });
                                }
                            } else {
                                self.pending_skill = None;
                            }
                        }
                    }
                    _ => {}
                }
            }
            ViewEvent::CardUsed {
                seat,
                kind,
                cards,
                targets,
            } => {
                // Any fresh CardUsed clears stale FireAttack failure window.
                if *kind != CardKind::Nullification {
                    self.pending_fire_attack = None;
                }
                if let Some(chain) = self.pending_lord_chain
                    && *seat == chain.lord
                {
                    self.pending_lord_chain = None;
                }

                // Track Nullification chain polarity & active instant trick targets.
                if *kind == CardKind::Nullification {
                    if let Some(at) = self.active_trick.as_mut() {
                        at.nullify_chain_effective = !at.nullify_chain_effective;
                    }
                } else if is_nullifiable_instant_trick(*kind) {
                    let mut rem = targets.clone();
                    if *kind == CardKind::ExNihilo && rem.is_empty() {
                        rem.push(*seat);
                    }
                    if !rem.is_empty() {
                        self.active_trick = Some(ActiveTrick {
                            trick_kind: *kind,
                            remaining_targets: rem,
                            nullify_chain_effective: true,
                        });
                    }
                }

                if kind.is_slash() && !targets.is_empty() {
                    self.active_slash = Some(ActiveSlash {
                        user: *seat,
                        remaining_targets: targets.clone(),
                    });
                } else if *kind == CardKind::Jink {
                    // Advance multi-target Slash queue when the front target dodges.
                    // For single-target Slash, keep the sole target intact so Lv Bu's
                    // Wushuang (2 Jinks required) still knows the target if the 2nd Jink fails.
                    if let Some(slash) = self.active_slash.as_mut()
                        && slash.remaining_targets.len() > 1
                        && slash.remaining_targets.first() == Some(seat)
                    {
                        slash.remaining_targets.remove(0);
                    }
                }

                if self.active_phase == Some(Phase::Play)
                    && *seat == self.active_turn_seat
                    && is_offensive_card(*kind)
                {
                    self.seats[seat.index()].acted_offensively_in_play = true;
                }

                if matches!(
                    kind,
                    CardKind::Indulgence | CardKind::SupplyShortage | CardKind::Lightning
                ) && let Some(&t) = targets.first()
                {
                    self.pending_delayed_trick = Some((t, *kind));
                }

                if matches!(kind, CardKind::Dismantlement | CardKind::Snatch)
                    && let Some(&t) = targets.first()
                    && !self.seats[t.index()].judge_zone.is_empty()
                {
                    self.pending_disrupt = Some(PendingDisrupt {
                        actor: *seat,
                        target: t,
                        is_snatch: *kind == CardKind::Snatch,
                    });
                }

                if *kind == CardKind::FireAttack
                    && let Some(&t) = targets.first()
                {
                    self.pending_fire_attack = Some(PendingFireAttack {
                        attacker: *seat,
                        target: t,
                        shown_suit: None,
                    });
                }

                if matches!(self.pending_skill, Some(PendingSkill::Lijian { .. }))
                    && *kind == CardKind::Duel
                    && cards.is_empty()
                {
                    self.pending_skill = None;
                }
            }
            ViewEvent::CardShown { seat, suit, .. } => {
                if let Some(fa) = self.pending_fire_attack.as_mut()
                    && fa.target == *seat
                {
                    fa.shown_suit = Some(*suit);
                }
            }
            ViewEvent::DamageDealt {
                source,
                target,
                amount,
                ..
            } => {
                self.seats[target.index()].hp =
                    self.seats[target.index()].hp.saturating_sub(*amount as i8);
                if let Some(src) = source
                    && let Some(slash) = self.active_slash.as_mut()
                    && slash.user == *src
                    && slash.remaining_targets.first() == Some(target)
                {
                    slash.remaining_targets.remove(0);
                    if slash.remaining_targets.is_empty() {
                        self.active_slash = None;
                    }
                }
                if let Some(fa) = self.pending_fire_attack
                    && fa.target == *target
                {
                    self.pending_fire_attack = None;
                }
                if let Some(chain) = self.pending_lord_chain
                    && chain.lord == *target
                {
                    self.pending_lord_chain = None;
                }
            }
            ViewEvent::CardResponded { seat, kind, .. } => {
                if let Some(chain) = self.pending_lord_chain
                    && *seat != chain.lord
                    && ((chain.skill_id == SkillId::Hujia && *kind == CardKind::Jink)
                        || (chain.skill_id == SkillId::Jijiang && kind.is_slash()))
                {
                    self.pending_lord_chain = None;
                }
            }
            ViewEvent::ResponsePassed {
                seat,
                reason,
                target_seat,
                trick_kind,
            } => {
                if let Some(chain) = self.pending_lord_chain
                    && *seat == chain.lord
                {
                    self.pending_lord_chain = None;
                }
                if *reason == RespondReason::Nullification
                    && let (Some(target), Some(kind)) = (*target_seat, *trick_kind)
                {
                    // Synchronize `active_trick` if e.g. Fenwei cancelled an earlier target or a synthetic
                    // test jumped straight into a Nullification prompt.
                    match self.active_trick.as_mut() {
                        Some(at)
                            if at.trick_kind == kind && at.current_target() == Some(target) => {}
                        Some(at) if at.trick_kind == kind => {
                            if let Some(pos) =
                                at.remaining_targets.iter().position(|&t| t == target)
                            {
                                at.remaining_targets.drain(..pos);
                                at.nullify_chain_effective = true;
                            } else {
                                *at = ActiveTrick {
                                    trick_kind: kind,
                                    remaining_targets: vec![target],
                                    nullify_chain_effective: true,
                                };
                            }
                        }
                        _ => {
                            self.active_trick = Some(ActiveTrick {
                                trick_kind: kind,
                                remaining_targets: vec![target],
                                nullify_chain_effective: true,
                            });
                        }
                    }
                }
            }
            ViewEvent::HpLost { seat, amount } => {
                self.seats[seat.index()].hp =
                    self.seats[seat.index()].hp.saturating_sub(*amount as i8);
            }
            ViewEvent::HpRecovered { seat, amount } => {
                let p = &mut self.seats[seat.index()];
                p.hp = p.hp.saturating_add(*amount as i8).min(p.max_hp);
                if let Some(PendingSkill::Jieyin { actor } | PendingSkill::Qingnang { actor }) =
                    self.pending_skill
                    && *seat != actor
                {
                    self.pending_skill = None;
                }
            }
            ViewEvent::PlayerChainedChanged { seat, chained } => {
                self.seats[seat.index()].chained = *chained;
            }
            ViewEvent::PlayerTurnedOverChanged { seat, turned_over } => {
                self.seats[seat.index()].turned_over = *turned_over;
                if matches!(self.pending_skill, Some(PendingSkill::Fangzhu { .. })) {
                    self.pending_skill = None;
                }
            }
            ViewEvent::PlayerDied { seat, role, .. } => {
                let p = &mut self.seats[seat.index()];
                p.alive = false;
                p.hp = 0;
                p.revealed_role = Some(*role);
                p.chained = false;
                p.turned_over = false;
            }
            ViewEvent::SkillTriggered {
                seat,
                skill_id,
                timing,
            } => {
                if let Some(bit) = limited_skill_bit(*skill_id) {
                    self.seats[seat.index()].limited_used_mask |= bit;
                }
                if self.active_phase == Some(Phase::Play)
                    && *seat == self.active_turn_seat
                    && is_offensive_skill(*skill_id)
                {
                    self.seats[seat.index()].acted_offensively_in_play = true;
                }
                match skill_id {
                    SkillId::EightDiagram => {
                        self.pending_judge_source = Some(JudgeSource::EightDiagram);
                    }
                    SkillId::Luoshen => {
                        self.pending_judge_source = Some(JudgeSource::Luoshen);
                    }
                    SkillId::Leiji => {
                        self.pending_judge_source = Some(JudgeSource::Leiji { owner: *seat });
                    }
                    SkillId::Tieqi => {
                        self.pending_judge_source = Some(JudgeSource::Tieqi { attacker: *seat });
                    }
                    SkillId::IceSword => {
                        if let Some(slash) = self.active_slash.as_mut()
                            && slash.user == *seat
                            && !slash.remaining_targets.is_empty()
                        {
                            slash.remaining_targets.remove(0);
                            if slash.remaining_targets.is_empty() {
                                self.active_slash = None;
                            }
                        }
                    }
                    SkillId::RenwangShield | SkillId::VineArmor => {
                        if let Some(slash) = self.active_slash.as_mut()
                            && slash.remaining_targets.first() == Some(seat)
                        {
                            slash.remaining_targets.remove(0);
                            if slash.remaining_targets.is_empty() {
                                self.active_slash = None;
                            }
                        }
                    }
                    SkillId::Lijian => {
                        self.pending_skill = Some(PendingSkill::Lijian { actor: *seat });
                    }
                    SkillId::Dimeng => {
                        self.pending_skill = Some(PendingSkill::Dimeng {
                            actor: *seat,
                            first_transfer: None,
                        });
                    }
                    SkillId::Rende => {
                        self.pending_skill = Some(PendingSkill::Rende { actor: *seat });
                    }
                    SkillId::Jieyin => {
                        self.pending_skill = Some(PendingSkill::Jieyin { actor: *seat });
                    }
                    SkillId::Fankui => {
                        self.pending_skill = Some(PendingSkill::Fankui { actor: *seat });
                    }
                    SkillId::Fangzhu => {
                        self.pending_skill = Some(PendingSkill::Fangzhu { actor: *seat });
                    }
                    SkillId::Guose if *timing == Timing::PhasePlayStart => {
                        self.pending_skill = Some(PendingSkill::GuoseRemove { actor: *seat });
                    }
                    SkillId::Qingnang => {
                        self.pending_skill = Some(PendingSkill::Qingnang { actor: *seat });
                    }
                    SkillId::Yiji => {
                        self.pending_skill = Some(PendingSkill::Yiji { actor: *seat });
                    }
                    SkillId::Haoshi => {
                        self.pending_skill = Some(PendingSkill::Haoshi { actor: *seat });
                    }
                    SkillId::Jieming => {
                        self.pending_skill = Some(PendingSkill::Jieming { actor: *seat });
                    }
                    SkillId::Huangtian => {
                        self.pending_skill = Some(PendingSkill::Huangtian { actor: *seat });
                    }
                    SkillId::Hujia | SkillId::Jijiang => {
                        self.pending_lord_chain = Some(PendingLordChain {
                            lord: *seat,
                            skill_id: *skill_id,
                        });
                    }
                    _ => {}
                }
            }
            ViewEvent::NullifyResolved {
                trick_kind,
                target_seat,
                was_nullified,
                ..
            } => {
                if let Some(at) = self.active_trick.as_mut() {
                    if let Some(t) = *target_seat
                        && let Some(pos) = at.remaining_targets.iter().position(|&s| s == t)
                    {
                        at.remaining_targets.drain(..=pos);
                    } else if !at.remaining_targets.is_empty() {
                        at.remaining_targets.remove(0);
                    }
                    at.nullify_chain_effective = true;
                    if at.remaining_targets.is_empty() {
                        self.active_trick = None;
                    }
                }
                if !was_nullified {
                    match trick_kind {
                        CardKind::Indulgence => {
                            self.pending_judge_source = Some(JudgeSource::Indulgence);
                        }
                        CardKind::SupplyShortage => {
                            self.pending_judge_source = Some(JudgeSource::SupplyShortage);
                        }
                        CardKind::Lightning => {
                            self.pending_judge_source = Some(JudgeSource::Lightning);
                        }
                        _ => {}
                    }
                } else if *trick_kind == CardKind::FireAttack {
                    self.pending_fire_attack = None;
                } else if matches!(trick_kind, CardKind::Dismantlement | CardKind::Snatch) {
                    self.pending_disrupt = None;
                }
            }
            ViewEvent::JudgeStarted {
                seat,
                card_id,
                suit,
                rank,
            } => {
                let source = self
                    .pending_judge_source
                    .take()
                    .unwrap_or(JudgeSource::Unknown);
                self.active_judge = Some(ActiveJudge {
                    judge_seat: *seat,
                    source,
                    current_card: *card_id,
                    current_suit: *suit,
                    current_rank: *rank,
                });
            }
            ViewEvent::JudgeRetried {
                judge_seat,
                new_card,
                new_suit,
                new_rank,
                ..
            } => {
                if let Some(aj) = self.active_judge.as_mut() {
                    aj.judge_seat = *judge_seat;
                    aj.current_card = *new_card;
                    aj.current_suit = *new_suit;
                    aj.current_rank = *new_rank;
                } else {
                    self.active_judge = Some(ActiveJudge {
                        judge_seat: *judge_seat,
                        source: JudgeSource::Unknown,
                        current_card: *new_card,
                        current_suit: *new_suit,
                        current_rank: *new_rank,
                    });
                }
            }
            ViewEvent::JudgeResolved { .. } => {
                self.active_judge = None;
                self.pending_judge_source = None;
            }
            _ => {}
        }
    }

    fn clear_phase_transients(&mut self) {
        self.active_phase = None;
        self.active_slash = None;
        self.active_trick = None;
        self.active_judge = None;
        self.pending_judge_source = None;
        self.pending_delayed_trick = None;
        self.pending_disrupt = None;
        self.pending_skill = None;
        self.pending_lord_chain = None;
        self.pending_fire_attack = None;
    }
}

#[inline]
fn is_nullifiable_instant_trick(kind: CardKind) -> bool {
    matches!(
        kind,
        CardKind::ExNihilo
            | CardKind::Duel
            | CardKind::FireAttack
            | CardKind::Snatch
            | CardKind::Dismantlement
            | CardKind::Collateral
            | CardKind::SavageAssault
            | CardKind::ArcheryAttack
            | CardKind::PeachGarden
            | CardKind::AmazingGrace
            | CardKind::IronChain
    )
}

#[inline]
fn is_offensive_card(kind: CardKind) -> bool {
    kind.is_slash()
        || matches!(
            kind,
            CardKind::Duel
                | CardKind::FireAttack
                | CardKind::SavageAssault
                | CardKind::ArcheryAttack
                | CardKind::Snatch
                | CardKind::Dismantlement
                | CardKind::Indulgence
                | CardKind::SupplyShortage
                | CardKind::Collateral
        )
}

#[inline]
fn is_offensive_skill(skill: SkillId) -> bool {
    matches!(
        skill,
        SkillId::Lijian
            | SkillId::Dimeng
            | SkillId::Qixi
            | SkillId::Guose
            | SkillId::Fanjian
            | SkillId::Tianyi
            | SkillId::Quhu
            | SkillId::Yijue
            | SkillId::Luanji
            | SkillId::Luanwu
            | SkillId::Huoji
    )
}

/// Pure public-event-derived state maintained by each `AiSeat`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ObservedState {
    event_count: usize,
    shadow: PublicBoardShadow,
    belief: BeliefState,
}

impl ObservedState {
    pub(crate) fn new() -> Self {
        Self {
            event_count: 0,
            shadow: PublicBoardShadow::new(),
            belief: BeliefState::new(),
        }
    }

    pub(crate) fn reset(&mut self, updater: &mut dyn BeliefUpdater) {
        self.event_count = 0;
        self.shadow.reset();
        self.belief.reset();
        updater.reset();
    }

    #[inline]
    pub(crate) const fn event_count(&self) -> usize {
        self.event_count
    }

    #[inline]
    pub(crate) const fn shadow(&self) -> &PublicBoardShadow {
        &self.shadow
    }

    #[inline]
    pub(crate) fn active_slash_target(&self) -> Option<Seat> {
        self.shadow.active_slash_target()
    }

    #[inline]
    pub(crate) const fn active_judge(&self) -> Option<ActiveJudge> {
        self.shadow.active_judge()
    }

    #[inline]
    pub(crate) const fn public_belief(&self) -> &[f64; ROLE_PERM_COUNT] {
        &self.belief.public_belief
    }

    #[inline]
    pub(crate) fn hand_evidence(&self) -> &HandNegEvidence {
        &self.belief.hand_evidence
    }

    #[inline]
    pub(crate) fn role_marginals(
        &self,
        viewer_seat: Seat,
        my_role: Role,
    ) -> [[f64; 4]; SEAT_COUNT as usize] {
        self.belief.role_marginals(viewer_seat, my_role)
    }

    #[inline]
    pub(crate) fn role_marginals_with_revealed(
        &self,
        viewer_seat: Seat,
        my_role: Role,
        extra_revealed: [Option<Role>; SEAT_COUNT as usize],
    ) -> [[f64; 4]; SEAT_COUNT as usize] {
        self.belief
            .role_marginals_with_revealed(viewer_seat, my_role, extra_revealed)
    }

    #[inline]
    pub(crate) fn sample_roles(
        &self,
        viewer_seat: Seat,
        my_role: Role,
        rng: &mut GameRng,
    ) -> [Role; SEAT_COUNT as usize] {
        self.belief.sample_roles(viewer_seat, my_role, rng)
    }

    #[inline]
    pub(crate) fn sample_roles_with_revealed(
        &self,
        viewer_seat: Seat,
        my_role: Role,
        extra_revealed: [Option<Role>; SEAT_COUNT as usize],
        rng: &mut GameRng,
    ) -> [Role; SEAT_COUNT as usize] {
        self.belief
            .sample_roles_with_revealed(viewer_seat, my_role, extra_revealed, rng)
    }

    pub(crate) fn observe(
        &mut self,
        event: &ViewEvent,
        updater: &mut dyn BeliefUpdater,
        weights: &EvalWeights,
    ) {
        self.event_count = self.event_count.saturating_add(1);

        match event {
            // GeneralsRevealed & PlayerDied update shadow first so the updater sees revealed state.
            ViewEvent::GeneralsRevealed { .. } | ViewEvent::PlayerDied { .. } => {
                self.shadow.apply_event(event);
                updater.on_event(&self.shadow, event, &mut self.belief, weights);
            }
            // All other events run belief/evidence inference against the pre-event board shadow,
            // then advance the board shadow.
            _ => {
                updater.on_event(&self.shadow, event, &mut self.belief, weights);
                self.shadow.apply_event(event);
            }
        }
    }

    pub(crate) fn rebuild_from_history(
        &mut self,
        events: &[ViewEvent],
        updater: &mut dyn BeliefUpdater,
        weights: &EvalWeights,
    ) {
        self.reset(updater);
        for ev in events {
            self.observe(ev, updater, weights);
        }
    }
}
