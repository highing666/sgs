//! Precomputed per-decision `EvalContext`, O(1) hostility & card valuation,
//! deterministic action-identity tie-breaking (`StableHasher`), and 32-general draft scoring.

use sgs_core::{
    Action, CardColor, CardId, CardKind, CardView, EquipSlot, GENERAL_COUNT, GeneralId, Kingdom,
    Phase, PlayerView, Role, SEAT_COUNT, Seat, SeatPublicView, SkillBucket, SkillId, StableHasher,
    Suit, ZoneCardPick, general_def, skill_meta,
};

use crate::AiPreset;
use crate::observed::{ActiveJudge, JudgeSource, ObservedState};

/// Whether `general` owns `skill_id` in `sgs_core::GENERALS` metadata.
#[inline]
pub(crate) fn general_has_skill(general: Option<GeneralId>, skill_id: SkillId) -> bool {
    general.is_some_and(|gid| general_def(gid).skills.contains(&skill_id))
}

/// Whether `sv` has `skill_id` active according to `sgs_core::GENERALS` and `sgs_core::skill_meta`.
/// Matches `sgs-core` `Skill Seal` semantics: sealing suppresses non-locked General skills only;
/// `Locked Skill`s (such as `Weimu`, `Wushuang`, `Paoxiao`, and `Zhaxiang`) remain active.
#[inline]
pub(crate) fn seat_has_active_skill(sv: &SeatPublicView, skill_id: SkillId) -> bool {
    if !sv.alive {
        return false;
    }
    let meta = skill_meta(skill_id);
    if meta.is_lord && sv.role != Some(Role::Lord) {
        return false;
    }
    if sv.skills_sealed && meta.bucket == SkillBucket::General && !meta.is_locked {
        return false;
    }
    general_has_skill(sv.general, skill_id)
}

/// Deterministic SplitMix64 mixer for zero-dependency draft jitter.
#[inline]
pub(crate) fn mix_seed(seed: u64, salt: u64) -> u64 {
    let mut z = seed.wrapping_add(salt).wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Cross-platform deterministic tie-breaking key hashing `seed` alongside the full semantic
/// identity of `action` via `sgs_core::StableHasher` (SipHash-2-4, never `DefaultHasher`).
pub(crate) fn action_tie_key(seed: u64, action: &Action) -> u64 {
    let mut h = StableHasher::new();
    h.write_u64(seed);
    match action {
        Action::Pass => h.write_u8(0),
        Action::PickGeneral { general_id } => {
            h.write_u8(1);
            h.write_u8(general_id.0);
        }
        Action::UseCard {
            cards,
            targets,
            as_card,
            recast,
            skill_id,
        } => {
            h.write_u8(2);
            h.write_u16(cards.len() as u16);
            for &c in cards {
                h.write_u8(c.0);
            }
            h.write_u16(targets.len() as u16);
            for &t in targets {
                h.write_u8(t.0);
            }
            h.write_u16(as_card.map_or(u16::MAX, |k| k as u16));
            h.write_bool(*recast);
            h.write_u16(skill_id.map_or(u16::MAX, |s| s as u16));
        }
        Action::UseActiveSkill {
            skill_id,
            cards,
            targets,
            option,
        } => {
            h.write_u8(3);
            h.write_u16(*skill_id as u16);
            h.write_u16(cards.len() as u16);
            for &c in cards {
                h.write_u8(c.0);
            }
            h.write_u16(targets.len() as u16);
            for &t in targets {
                h.write_u8(t.0);
            }
            h.write_u8(option.unwrap_or(u8::MAX));
        }
        Action::EndPlayPhase => h.write_u8(4),
        Action::SubmitResponse {
            cards,
            as_card,
            skill_id,
        } => {
            h.write_u8(5);
            h.write_u16(cards.len() as u16);
            for &c in cards {
                h.write_u8(c.0);
            }
            h.write_u16(as_card.map_or(u16::MAX, |k| k as u16));
            h.write_u16(skill_id.map_or(u16::MAX, |s| s as u16));
        }
        Action::PickZoneCard { pick } => {
            h.write_u8(6);
            match pick {
                ZoneCardPick::Hand { slot } => {
                    h.write_u8(0);
                    h.write_u8(slot.0);
                }
                ZoneCardPick::Equip { slot } => {
                    h.write_u8(1);
                    h.write_u8(*slot as u8);
                }
                ZoneCardPick::Judge { index } => {
                    h.write_u8(2);
                    h.write_u8(*index);
                }
            }
        }
        Action::SubmitGuanxing { top, bottom } => {
            h.write_u8(7);
            h.write_u16(top.len() as u16);
            for &c in top {
                h.write_u8(c.0);
            }
            h.write_u16(bottom.len() as u16);
            for &c in bottom {
                h.write_u8(c.0);
            }
        }
        Action::SubmitDistribution { assignments } => {
            h.write_u8(8);
            h.write_u16(assignments.len() as u16);
            for a in assignments {
                h.write_u8(a.card_id.0);
                h.write_u8(a.target.0);
            }
        }
        Action::ConfirmCards { cards } => {
            h.write_u8(9);
            h.write_u16(cards.len() as u16);
            for &c in cards {
                h.write_u8(c.0);
            }
        }
        Action::ConfirmTargets { targets } => {
            h.write_u8(10);
            h.write_u16(targets.len() as u16);
            for &t in targets {
                h.write_u8(t.0);
            }
        }
        Action::TriggerSkill { skill_id } => {
            h.write_u8(11);
            h.write_u16(*skill_id as u16);
        }
        Action::SelectOption { option_index } => {
            h.write_u8(12);
            h.write_u8(*option_index);
        }
    }
    h.finish()
}

#[inline]
pub(crate) fn my_seat(view: &PlayerView) -> Option<Seat> {
    view.viewer_seat
        .or_else(|| view.my_prompt.as_ref().map(|p| p.seat))
}

#[inline]
pub(crate) fn seat_view(view: &PlayerView, seat: Seat) -> &SeatPublicView {
    &view.seats[seat.index()]
}

#[inline]
pub(crate) fn is_masochism_general(general: Option<GeneralId>) -> bool {
    general.is_some_and(|gid| {
        general_def(gid).skills.iter().any(|skill| {
            matches!(
                skill,
                SkillId::Jianxiong
                    | SkillId::Fankui
                    | SkillId::Yiji
                    | SkillId::Jieming
                    | SkillId::Fangzhu
            )
        })
    })
}

/// Collect all cards in `sv`'s `EquipmentZone` as `(EquipSlot, CardView)` pairs.
pub(crate) fn equip_cards(sv: &SeatPublicView) -> Vec<(EquipSlot, CardView)> {
    let mut out = Vec::with_capacity(4);
    if let Some(c) = sv.equips.weapon {
        out.push((EquipSlot::Weapon, c));
    }
    if let Some(c) = sv.equips.armor {
        out.push((EquipSlot::Armor, c));
    }
    if let Some(c) = sv.equips.offensive_horse {
        out.push((EquipSlot::OffensiveHorse, c));
    }
    if let Some(c) = sv.equips.defensive_horse {
        out.push((EquipSlot::DefensiveHorse, c));
    }
    out
}

/// Precomputed per-general skill card-keep bonuses so `EvalContext::card_keep_value`
/// executes in O(1) without rescanning `general_def(gid).skills` on every card.
#[derive(Copy, Clone, Debug, Default)]
struct SkillCardBonuses {
    red_bonus: i32,
    black_bonus: i32,
    club_bonus: i32,
    diamond_bonus: i32,
    slash_bonus: i32,
    jink_bonus: i32,
}

impl SkillCardBonuses {
    fn from_seat(sv: Option<&SeatPublicView>) -> Self {
        let mut out = Self::default();
        if let Some(sv) = sv
            && !sv.skills_sealed
            && let Some(gid) = sv.general
        {
            for &skill in general_def(gid).skills {
                match skill {
                    SkillId::Qingguo => out.black_bonus += 22,
                    SkillId::Jijiu => out.red_bonus += 28,
                    SkillId::Kanpo => out.black_bonus += 24,
                    SkillId::Huoji => out.red_bonus += 10,
                    SkillId::Wusheng => out.red_bonus += 14,
                    SkillId::Qixi => out.black_bonus += 12,
                    SkillId::Lianhuan => out.club_bonus += 12,
                    SkillId::Guose => out.diamond_bonus += 14,
                    SkillId::Longdan => {
                        out.slash_bonus += 14;
                        out.jink_bonus += 14;
                    }
                    SkillId::Guicai | SkillId::Guidao => out.black_bonus += 8,
                    SkillId::Paoxiao => out.slash_bonus += 18,
                    _ => {}
                }
            }
        }
        out
    }
}

/// Per-decision precomputed evaluation context built ONCE per `AiSeat::decide` call.
///
/// Eliminates repeated O(8) hostility rescans and O(H^2 log H) card-valuation sort loops
/// across `PlayPhase`, `RespondCard`, and all other prompts.
#[derive(Clone, Debug)]
pub struct EvalContext {
    me: Option<Seat>,
    my_role: Role,
    preset: AiPreset,
    hostility: [i32; SEAT_COUNT as usize],
    alive_others: u8,
    hostile_low_count: u8,
    hand_jink_count: u8,
    hand_slash_count: u8,
    has_peach_in_hand: bool,
    has_elemental_damage: bool,
    my_max_hand_rank: u8,
    my_wounded: bool,
    my_low_hp: bool,
    my_equip_empty_mask: u8,
    skill_bonuses: SkillCardBonuses,
    hand_sorted_asc: Vec<(i32, CardView)>,
    enemy_has_armor: bool,
    enemy_has_vine: bool,
    enemy_at_dist_one: bool,
    has_strong_ally: bool,
    active_slash_target: Option<Seat>,
    active_judge: Option<ActiveJudge>,
}

impl EvalContext {
    /// Build a stateless `EvalContext` directly from a `PlayerView` (zero observed events).
    pub fn from_view(view: &PlayerView, preset: AiPreset) -> Self {
        Self::build(view, &ObservedState::new(), preset)
    }

    pub(crate) fn build(view: &PlayerView, observed: &ObservedState, preset: AiPreset) -> Self {
        let me = my_seat(view);
        let my_role = view.my_role.unwrap_or(Role::Rebel);
        let my_sv = me.map(|s| seat_view(view, s));

        // 1. Single O(8) pass for alive count & dead revealed roles.
        let mut dead_loyalists = 0i32;
        let mut dead_rebels = 0i32;
        let mut dead_renegades = 0i32;
        let mut alive_count = 0i32;
        for s in 0..SEAT_COUNT {
            let sv = &view.seats[usize::from(s)];
            if sv.alive {
                alive_count += 1;
            } else if let Some(r) = sv.role {
                match r {
                    Role::Loyalist => dead_loyalists += 1,
                    Role::Rebel => dead_rebels += 1,
                    Role::Renegade => dead_renegades += 1,
                    Role::Lord => {}
                }
            }
        }
        let rem_loyalists = (2 - dead_loyalists - i32::from(my_role == Role::Loyalist)).max(0);
        let rem_rebels = (4 - dead_rebels - i32::from(my_role == Role::Rebel)).max(0);
        let rem_renegades = (1 - dead_renegades - i32::from(my_role == Role::Renegade)).max(0);
        let lord_hp = seat_view(view, Seat::LORD).hp;

        // 2. Precompute the 8-seat hostility vector & table-wide enemy/ally flags once.
        let mut hostility = [0i32; SEAT_COUNT as usize];
        let mut alive_others = 0u8;
        let mut hostile_low_count = 0u8;
        let mut enemy_has_armor = false;
        let mut enemy_has_vine = false;
        let mut enemy_at_dist_one = false;
        let mut has_strong_ally = false;

        for s in 0..SEAT_COUNT {
            let target = Seat(s);
            let h = compute_seat_hostility(
                me,
                my_role,
                target,
                &view.seats[usize::from(s)],
                alive_count,
                lord_hp,
                rem_loyalists,
                rem_rebels,
                rem_renegades,
                observed.lord_clue(target),
            );
            hostility[usize::from(s)] = h;

            let sv = &view.seats[usize::from(s)];
            if Some(target) != me && sv.alive {
                alive_others += 1;
                if h > 20 && sv.hp <= 2 {
                    hostile_low_count += 1;
                }
                if h > 0 {
                    if let Some(armor) = sv.equips.armor {
                        enemy_has_armor = true;
                        if armor.kind == CardKind::VineArmor {
                            enemy_has_vine = true;
                        }
                    }
                    if sv.distance_from_me == Some(1) {
                        enemy_at_dist_one = true;
                    }
                }
                if h <= -30 {
                    has_strong_ally = true;
                }
            }
        }

        // 3. Single O(H) pass over `view.my_hand` for counts, ranks, elemental flags.
        let mut hand_jink_count = 0u8;
        let mut hand_slash_count = 0u8;
        let mut has_peach_in_hand = false;
        let mut has_elemental_damage = false;
        let mut my_max_hand_rank = 0u8;

        for c in &view.my_hand {
            if c.kind == CardKind::Jink {
                hand_jink_count = hand_jink_count.saturating_add(1);
            }
            if c.kind.is_slash() {
                hand_slash_count = hand_slash_count.saturating_add(1);
            }
            if c.kind == CardKind::Peach {
                has_peach_in_hand = true;
            }
            if matches!(
                c.kind,
                CardKind::FireSlash | CardKind::ThunderSlash | CardKind::FireAttack
            ) {
                has_elemental_damage = true;
            }
            my_max_hand_rank = my_max_hand_rank.max(c.rank.value());
        }

        let my_wounded = my_sv.is_some_and(|s| s.hp < s.max_hp);
        let my_low_hp = my_sv.is_some_and(|s| s.hp <= 2);
        let mut my_equip_empty_mask = 0u8;
        if let Some(sv) = my_sv {
            if sv.equips.weapon.is_none() {
                my_equip_empty_mask |= 1 << (EquipSlot::Weapon as u8);
            }
            if sv.equips.armor.is_none() {
                my_equip_empty_mask |= 1 << (EquipSlot::Armor as u8);
            }
            if sv.equips.offensive_horse.is_none() {
                my_equip_empty_mask |= 1 << (EquipSlot::OffensiveHorse as u8);
            }
            if sv.equips.defensive_horse.is_none() {
                my_equip_empty_mask |= 1 << (EquipSlot::DefensiveHorse as u8);
            }
        }
        let skill_bonuses = SkillCardBonuses::from_seat(my_sv);

        let active_judge = observed
            .active_judge()
            .or_else(|| infer_judge_from_view(view));

        let mut ctx = Self {
            me,
            my_role,
            preset,
            hostility,
            alive_others,
            hostile_low_count,
            hand_jink_count,
            hand_slash_count,
            has_peach_in_hand,
            has_elemental_damage,
            my_max_hand_rank,
            my_wounded,
            my_low_hp,
            my_equip_empty_mask,
            skill_bonuses,
            hand_sorted_asc: Vec::with_capacity(view.my_hand.len()),
            enemy_has_armor,
            enemy_has_vine,
            enemy_at_dist_one,
            has_strong_ally,
            active_slash_target: observed.active_slash_target(),
            active_judge,
        };

        // 4. Precompute and sort hand keep values ONCE in O(H log H) with O(1) key evaluation.
        for &c in &view.my_hand {
            ctx.hand_sorted_asc.push((ctx.card_keep_value(c), c));
        }
        ctx.hand_sorted_asc.sort_by_key(|&(v, c)| (v, c.id.0));

        ctx
    }

    #[inline]
    pub const fn me(&self) -> Option<Seat> {
        self.me
    }

    #[inline]
    pub const fn my_role(&self) -> Role {
        self.my_role
    }

    #[inline]
    pub const fn preset(&self) -> AiPreset {
        self.preset
    }

    /// O(1) precomputed hostility score for `seat`.
    /// Positive => hostile, negative => friendly.
    #[inline]
    pub fn hostility(&self, seat: Seat) -> i32 {
        self.hostility[seat.index()]
    }

    #[inline]
    pub const fn hostility_table(&self) -> &[i32; SEAT_COUNT as usize] {
        &self.hostility
    }

    #[inline]
    pub const fn alive_others(&self) -> u8 {
        self.alive_others
    }

    #[inline]
    pub const fn hostile_low_count(&self) -> u8 {
        self.hostile_low_count
    }

    #[inline]
    pub const fn hand_slash_count(&self) -> u8 {
        self.hand_slash_count
    }

    #[inline]
    pub const fn has_peach_in_hand(&self) -> bool {
        self.has_peach_in_hand
    }

    #[inline]
    pub const fn has_elemental_damage(&self) -> bool {
        self.has_elemental_damage
    }

    #[inline]
    pub const fn my_max_hand_rank(&self) -> u8 {
        self.my_max_hand_rank
    }

    #[inline]
    pub const fn enemy_has_armor(&self) -> bool {
        self.enemy_has_armor
    }

    #[inline]
    pub const fn enemy_has_vine(&self) -> bool {
        self.enemy_has_vine
    }

    #[inline]
    pub const fn enemy_at_dist_one(&self) -> bool {
        self.enemy_at_dist_one
    }

    #[inline]
    pub const fn has_strong_ally(&self) -> bool {
        self.has_strong_ally
    }

    /// Pre-sorted ascending `(keep_value, CardView)` of `view.my_hand`.
    #[inline]
    pub fn sorted_hand_asc(&self) -> &[(i32, CardView)] {
        &self.hand_sorted_asc
    }

    /// Currently active `Slash` target tracked from public `ViewEvent`s (used by `IceSword` & `Tieqi`).
    #[inline]
    pub const fn active_slash_target(&self) -> Option<Seat> {
        self.active_slash_target
    }

    /// Currently active `Judge` context tracked from public `ViewEvent`s (with `Phase::Judge` fallback).
    #[inline]
    pub(crate) const fn active_judge(&self) -> Option<ActiveJudge> {
        self.active_judge
    }

    /// O(1) keep value of `card` using precomputed hand counts, HP flags, empty equip mask,
    /// and precomputed skill synergy bonuses.
    #[inline]
    pub fn card_keep_value(&self, card: CardView) -> i32 {
        let mut val = match card.kind {
            CardKind::Peach => {
                if self.my_low_hp {
                    130
                } else if self.my_wounded {
                    115
                } else {
                    100
                }
            }
            CardKind::Nullification => 88,
            CardKind::ExNihilo => 86,
            CardKind::Jink => {
                if self.hand_jink_count <= 2 {
                    80
                } else {
                    55
                }
            }
            CardKind::Indulgence => 74,
            CardKind::Snatch => 70,
            CardKind::SupplyShortage => 68,
            CardKind::Dismantlement => 66,
            CardKind::Alcohol => {
                if self.my_low_hp {
                    76
                } else if self.hand_slash_count >= 1 {
                    64
                } else {
                    54
                }
            }
            CardKind::Duel => 62,
            CardKind::SavageAssault | CardKind::ArcheryAttack => 58,
            CardKind::FireAttack => 54,
            CardKind::FireSlash | CardKind::ThunderSlash => {
                if self.hand_slash_count <= 2 {
                    52
                } else {
                    34
                }
            }
            CardKind::Slash => {
                if self.hand_slash_count <= 1 {
                    46
                } else {
                    28
                }
            }
            CardKind::AmazingGrace => 50,
            CardKind::PeachGarden => {
                if self.my_wounded {
                    60
                } else {
                    36
                }
            }
            CardKind::IronChain => 42,
            CardKind::Collateral => 38,
            CardKind::Lightning => 14,
            kind => {
                let slot_empty = kind
                    .equip_slot()
                    .is_some_and(|slot| (self.my_equip_empty_mask & (1 << (slot as u8))) != 0);
                let base = equip_quality(kind);
                if slot_empty { base + 22 } else { 18 }
            }
        };

        match card.color {
            CardColor::Red => val += self.skill_bonuses.red_bonus,
            CardColor::Black => val += self.skill_bonuses.black_bonus,
            CardColor::Colorless => {}
        }
        match card.suit {
            Suit::Club => val += self.skill_bonuses.club_bonus,
            Suit::Diamond => val += self.skill_bonuses.diamond_bonus,
            Suit::Spade | Suit::Heart => {}
        }
        if card.kind.is_slash() {
            val += self.skill_bonuses.slash_bonus;
        } else if card.kind == CardKind::Jink {
            val += self.skill_bonuses.jink_bonus;
        }

        val
    }

    #[inline]
    pub fn card_id_keep_value(&self, id: CardId) -> i32 {
        self.card_keep_value(CardView::from_card_id(id))
    }

    /// Rank server-provided `eligible` cards (across `Hand` and `Equipment Zone`) by ascending
    /// keep cost in O(N log N) with O(1) per-card valuation.
    pub(crate) fn rank_eligible_cards(
        &self,
        view: &PlayerView,
        eligible: &[CardId],
        equip_penalty: i32,
    ) -> Vec<(i32, CardView)> {
        let equips = self
            .me
            .map(|me| equip_cards(seat_view(view, me)))
            .unwrap_or_default();
        let mut ranked = Vec::with_capacity(eligible.len());
        for &id in eligible {
            if let Some(&hand_card) = view.my_hand.iter().find(|c| c.id == id) {
                ranked.push((self.card_keep_value(hand_card), hand_card));
            } else if let Some(&(_, eq_card)) = equips.iter().find(|(_, c)| c.id == id) {
                ranked.push((equip_quality(eq_card.kind) + equip_penalty, eq_card));
            }
        }
        ranked.sort_by_key(|&(v, c)| (v, c.id.0));
        ranked
    }
}

/// Fallback judge inference when `AiSeat` has not observed prior events (e.g., stateless shim).
fn infer_judge_from_view(view: &PlayerView) -> Option<ActiveJudge> {
    if view.active_phase != Some(Phase::Judge) {
        return None;
    }
    let flipped = view.processing_zone.last()?.card;
    let judge_seat = view.active_turn_seat;
    // The resolving delayed trick card sits in `processing_zone` prior to `flipped`,
    // or fallback to `judge_zone.last()` if present.
    let trick_kind = view
        .processing_zone
        .iter()
        .rev()
        .skip(1)
        .find_map(|p| {
            let k = p.virtual_as.unwrap_or(p.card.kind);
            matches!(
                k,
                CardKind::Indulgence | CardKind::SupplyShortage | CardKind::Lightning
            )
            .then_some(k)
        })
        .or_else(|| {
            seat_view(view, judge_seat)
                .judge_zone
                .last()
                .map(|j| j.virtual_as)
        });
    let source = match trick_kind {
        Some(CardKind::Indulgence) => JudgeSource::Indulgence,
        Some(CardKind::SupplyShortage) => JudgeSource::SupplyShortage,
        Some(CardKind::Lightning) => JudgeSource::Lightning,
        _ => JudgeSource::Unknown,
    };
    Some(ActiveJudge {
        judge_seat,
        source,
        current_card: flipped.id,
        current_suit: flipped.suit,
        current_rank: flipped.rank,
    })
}

#[allow(clippy::too_many_arguments)]
fn compute_seat_hostility(
    me: Option<Seat>,
    my_role: Role,
    target: Seat,
    tv: &SeatPublicView,
    alive_count: i32,
    lord_hp: i8,
    rem_loyalists: i32,
    rem_rebels: i32,
    rem_renegades: i32,
    lord_clue: i32,
) -> i32 {
    let Some(me) = me else {
        return 0;
    };
    if target == me {
        return -150;
    }
    if !tv.alive {
        return 0;
    }

    let target_is_lord = tv.role == Some(Role::Lord) || target == Seat::LORD;

    if let Some(known_role) = tv.role {
        return match (my_role, known_role) {
            (Role::Lord, Role::Loyalist) | (Role::Loyalist, Role::Lord | Role::Loyalist) => -120,
            (Role::Lord | Role::Loyalist, Role::Rebel | Role::Renegade) => 120,
            (Role::Rebel, Role::Lord) => 145,
            (Role::Rebel, Role::Loyalist) => 90,
            (Role::Rebel, Role::Rebel) => -80,
            (Role::Rebel, Role::Renegade) => 35,
            (Role::Renegade, Role::Lord) => {
                if alive_count <= 2 {
                    150
                } else if lord_hp <= 2 {
                    -80
                } else {
                    -20
                }
            }
            (Role::Renegade, _) => 85,
            (Role::Lord, Role::Lord) => -150,
        };
    }

    let mut base = match my_role {
        Role::Lord => {
            if rem_loyalists == 0 {
                110
            } else {
                let enemies = rem_rebels + rem_renegades;
                let total = (enemies + rem_loyalists).max(1);
                ((enemies * 90 - rem_loyalists * 40) / total).max(20)
            }
        }
        Role::Loyalist => {
            if target_is_lord {
                -130
            } else if rem_loyalists == 0 {
                115
            } else {
                let enemies = rem_rebels + rem_renegades;
                let total = (enemies + rem_loyalists).max(1);
                ((enemies * 95 - rem_loyalists * 35) / total).max(30)
            }
        }
        Role::Rebel => {
            if target_is_lord {
                145
            } else if rem_rebels == 0 {
                95
            } else {
                let enemies = rem_loyalists + rem_renegades;
                let total = (enemies + rem_rebels).max(1);
                (enemies * 35 - rem_rebels * 10) / total
            }
        }
        Role::Renegade => {
            if target_is_lord {
                if alive_count <= 2 {
                    150
                } else if lord_hp <= 2 {
                    -80
                } else {
                    -20
                }
            } else {
                80
            }
        }
    };

    // Apply bounded public Lord-interaction clues for unknown non-Lord seats.
    if !target_is_lord && lord_clue != 0 {
        match my_role {
            Role::Lord | Role::Loyalist => {
                if lord_clue > 0 {
                    base += (lord_clue * 18).min(36);
                } else {
                    base += (lord_clue * 22).max(-44);
                }
            }
            Role::Rebel => {
                if lord_clue > 0 {
                    base -= (lord_clue * 14).min(28);
                } else {
                    base += (-lord_clue * 20).min(40);
                }
            }
            Role::Renegade => {}
        }
    }

    let mut score = base;
    if base > 0 {
        if tv.hp <= 1 {
            score += 32;
        } else if tv.hp == 2 {
            score += 14;
        }
        if tv.hand_count == 0 {
            score += 12;
        }
        if tv.equips.weapon.is_some() {
            score += 6;
        }
        if tv.equips.armor.is_some() {
            score += 4;
        }
    }
    score
}

/// Static comparative quality of equipment cards (for equip upgrades & stealing/stripping).
#[inline]
pub(crate) fn equip_quality(kind: CardKind) -> i32 {
    match kind {
        CardKind::EightDiagram => 58,
        CardKind::RenwangShield => 54,
        CardKind::VineArmor => 48,
        CardKind::SilverLion => 44,
        other if other.equip_slot() == Some(EquipSlot::DefensiveHorse) => 52,
        other if other.equip_slot() == Some(EquipSlot::OffensiveHorse) => 46,
        CardKind::ZhugeCrossbow => 50,
        CardKind::QinggangSword => 46,
        CardKind::IceSword => 45,
        CardKind::KylinBow => 44,
        CardKind::Axe => 43,
        CardKind::Spear => 42,
        CardKind::DoubleSwords => 41,
        CardKind::Fan => 41,
        CardKind::Blade => 40,
        CardKind::Halberd => 38,
        CardKind::GudingBlade => 39,
        _ => 20,
    }
}

/// Static 32-general role-affinity table: `[Lord, Loyalist, Rebel, Renegade]`.
/// Indexed by `GeneralId(0..32)`.
const GENERAL_ROLE_SCORES: [[i32; 4]; GENERAL_COUNT] = [
    // 0: jie_caocao (Wei, Lord)
    [92, 72, 66, 74],
    // 1: jie_simayi (Wei)
    [70, 82, 78, 84],
    // 2: jie_guojia (Wei)
    [72, 88, 80, 76],
    // 3: jie_zhangliao (Wei)
    [68, 76, 86, 78],
    // 4: jie_zhenji (Wei)
    [72, 74, 76, 86],
    // 5: xunyu (Wei)
    [70, 86, 84, 74],
    // 6: caopi (Wei, Lord)
    [84, 72, 70, 78],
    // 7: zhanghe (Wei)
    [66, 76, 80, 82],
    // 8: jie_liubei (Shu, Lord)
    [88, 76, 74, 72],
    // 9: jie_guanyu (Shu)
    [68, 76, 84, 76],
    // 10: jie_zhangfei (Shu)
    [62, 68, 80, 68],
    // 11: jie_zhaoyun (Shu)
    [72, 82, 76, 88],
    // 12: jie_machao (Shu)
    [64, 72, 84, 72],
    // 13: zhugeliang (Shu)
    [70, 84, 78, 82],
    // 14: jie_huangyueying (Shu)
    [70, 76, 88, 76],
    // 15: wolong_zhuge (Shu)
    [72, 84, 76, 86],
    // 16: pangtong (Shu)
    [70, 76, 82, 86],
    // 17: jie_sunquan (Wu, Lord)
    [98, 90, 92, 96],
    // 18: jie_ganning (Wu)
    [68, 76, 84, 76],
    // 19: jie_huanggai (Wu)
    [64, 72, 90, 72],
    // 20: jie_zhouyu (Wu)
    [72, 78, 86, 88],
    // 21: jie_daqiao (Wu)
    [68, 82, 80, 80],
    // 22: jie_luxun (Wu)
    [72, 78, 78, 88],
    // 23: sunshangxiang (Wu)
    [70, 76, 84, 82],
    // 24: lusu (Wu)
    [66, 84, 92, 74],
    // 25: taishici (Wu)
    [64, 72, 84, 74],
    // 26: huatuo (Qun)
    [72, 88, 84, 82],
    // 27: jie_lvbu (Qun)
    [68, 76, 84, 80],
    // 28: jie_diaochan (Qun)
    [70, 78, 88, 90],
    // 29: yuanshao (Qun, Lord)
    [82, 70, 82, 68],
    // 30: zhangjiao (Qun, Lord)
    [84, 74, 74, 76],
    // 31: jiaxu (Qun)
    [72, 78, 84, 88],
];

/// Pure deterministic base role-affinity + Lord-synergy draft score (no jitter).
pub(crate) fn draft_general_base_score(
    my_role: Role,
    general_id: GeneralId,
    lord_general: Option<GeneralId>,
) -> i32 {
    let idx = general_id.index().min(GENERAL_COUNT - 1);
    let role_col = match my_role {
        Role::Lord => 0,
        Role::Loyalist => 1,
        Role::Rebel => 2,
        Role::Renegade => 3,
    };
    let mut score = GENERAL_ROLE_SCORES[idx][role_col];

    if let Some(lord_id) = lord_general {
        let lord_def = general_def(lord_id);
        let cand_def = general_def(general_id);
        if my_role == Role::Loyalist && cand_def.kingdom == lord_def.kingdom {
            score += match lord_def.kingdom {
                Kingdom::Wei | Kingdom::Shu | Kingdom::Wu | Kingdom::Qun => 10,
            };
        }
        if my_role == Role::Rebel
            && lord_def.skills.contains(&SkillId::Jianxiong)
            && cand_def.skills.contains(&SkillId::Kurou)
        {
            score += 4;
        }
    }

    score
}

/// Score a candidate `GeneralId` for drafting given `my_role`, optional revealed `lord_general`,
/// `AiPreset`, and deterministic `seed`.
pub(crate) fn draft_general_score(
    my_role: Role,
    general_id: GeneralId,
    lord_general: Option<GeneralId>,
    preset: AiPreset,
    seed: u64,
) -> i32 {
    let role_col = match my_role {
        Role::Lord => 0,
        Role::Loyalist => 1,
        Role::Rebel => 2,
        Role::Renegade => 3,
    };
    let score = draft_general_base_score(my_role, general_id, lord_general);

    let jitter_span: i32 = match preset {
        AiPreset::Fast => 9,
        AiPreset::Standard => 3,
        AiPreset::Master => 1,
    };
    let h = mix_seed(seed, u64::from(general_id.0) ^ ((role_col as u64) << 16));
    let jitter = (h % (jitter_span as u64 * 2 + 1)) as i32 - jitter_span;
    score + jitter
}
