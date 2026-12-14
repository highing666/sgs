//! Precomputed per-decision `EvalContext`, O(1) hostility & card valuation,
//! deterministic action-identity tie-breaking (`StableHasher`), and 32-general draft scoring.

use sgs_core::{
    Action, CardColor, CardId, CardKind, CardView, EquipSlot, GeneralId, Phase, PlayerView, Role,
    SEAT_COUNT, Seat, SeatPublicView, SimPlayerView, SimWorld, SkillBucket, SkillId, StableHasher,
    Suit, ZoneCardPick, general_def, skill_meta,
};

use crate::AiPreset;
use crate::belief::role_index;
use crate::observed::{ActiveJudge, JudgeSource, ObservedState};

/// Whether `general` owns `skill_id` in `sgs_core::GENERALS` metadata.
#[inline]
pub(crate) fn general_has_skill(general: Option<GeneralId>, skill_id: SkillId) -> bool {
    general.is_some_and(|gid| general_def(gid).skills.contains(&skill_id))
}

/// Whether `general` with seal status `skills_sealed` and `role` has `skill_id` active
/// according to `sgs_core::GENERALS` and `sgs_core::skill_meta` (ADR-0005).
/// Matches `sgs-core` `Skill Seal` semantics: sealing suppresses non-locked General skills only;
/// `Locked Skill`s (such as `Weimu`, `Wushuang`, `Paoxiao`, `Kongcheng`, `Yingzi`, `Bazhen`,
/// and `Zhaxiang`) remain active.
#[inline]
pub(crate) fn has_active_general_skill(
    general: Option<GeneralId>,
    role: Option<Role>,
    skills_sealed: bool,
    skill_id: SkillId,
) -> bool {
    let meta = skill_meta(skill_id);
    if meta.is_lord && role != Some(Role::Lord) {
        return false;
    }
    if skills_sealed && meta.bucket == SkillBucket::General && !meta.is_locked {
        return false;
    }
    general_has_skill(general, skill_id)
}

/// Whether `sv` has `skill_id` active according to `sgs_core::GENERALS` and `sgs_core::skill_meta`.
#[inline]
pub(crate) fn seat_has_active_skill(sv: &SeatPublicView, skill_id: SkillId) -> bool {
    sv.alive && has_active_general_skill(sv.general, sv.role, sv.skills_sealed, skill_id)
}

/// Zero-allocation helper checking whether a sampled `SimPlayerView` has `skill_id` active.
#[inline]
pub(crate) fn sim_player_has_active_skill(p: SimPlayerView, skill_id: SkillId) -> bool {
    p.alive && has_active_general_skill(Some(p.general), Some(p.role), p.skills_sealed, skill_id)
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

/// Minimum HP at which a masochism general comfortably tanks 1 non-lethal `Slash` to convert
/// damage into card advantage (higher for `Role::Lord` to preserve survival margin).
#[inline]
pub(crate) const fn masochist_safe_hp(role: Role) -> i8 {
    if matches!(role, Role::Lord) { 5 } else { 3 }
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
    red_slash_bonus: i32,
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
                    SkillId::Zhaxiang => out.red_slash_bonus += 42,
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
    my_min_hand_rank: u8,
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

struct EvalBuildInput<'a> {
    me: Option<Seat>,
    my_role: Role,
    my_sv: Option<&'a SeatPublicView>,
    alive_count: i32,
    lord_hp: i8,
    marginals: [[f64; 4]; SEAT_COUNT as usize],
    active_slash_target: Option<Seat>,
    active_judge: Option<ActiveJudge>,
    preset: AiPreset,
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

        // 1. Single O(8) pass for alive count & publicly revealed roles in `view`.
        let mut alive_count = 0i32;
        let mut view_revealed_roles = [None; SEAT_COUNT as usize];
        for s in 0..SEAT_COUNT {
            let sv = &view.seats[usize::from(s)];
            if sv.alive {
                alive_count += 1;
            }
            if let Some(r) = sv.role {
                view_revealed_roles[usize::from(s)] = Some(r);
            }
        }
        let lord_hp = seat_view(view, Seat::LORD).hp;

        // Project 105-dim public belief onto `(me, my_role)` intersected with view's public roles.
        let marginals = me.map_or([[0.0; 4]; SEAT_COUNT as usize], |viewer| {
            let m = observed.role_marginals_with_revealed(viewer, my_role, view_revealed_roles);
            // Guard against synthetic ScenarioBuilder tests with illegal role multisets
            // (e.g., 4 dead Rebels + 1 dead Renegade while match is still live).
            let impossible_live_lord_team = matches!(my_role, Role::Lord | Role::Loyalist)
                && (1..usize::from(SEAT_COUNT))
                    .filter(|&s| s != viewer.index() && view.seats[s].alive)
                    .all(|s| m[s][2] + m[s][3] < 1e-6);
            if impossible_live_lord_team {
                observed.role_marginals(viewer, my_role)
            } else {
                m
            }
        });

        let active_judge = observed
            .active_judge()
            .or_else(|| infer_judge_from_view(view));
        Self::build_with_marginals(
            view,
            EvalBuildInput {
                me,
                my_role,
                my_sv,
                alive_count,
                lord_hp,
                marginals,
                active_slash_target: observed.active_slash_target(),
                active_judge,
                preset,
            },
        )
    }

    /// Build a fast interior-search `EvalContext` driven directly by a sampled `SimWorld`'s
    /// determinized `Role`s (O(8), zero 105-dim marginal overhead, strictly inside a sampled world).
    pub(crate) fn from_sampled_world(
        view: &PlayerView,
        world: &SimWorld,
        preset: AiPreset,
    ) -> Self {
        let me = my_seat(view);
        let my_role = me
            .map(|s| world.player(s).role)
            .or(view.my_role)
            .unwrap_or(Role::Rebel);
        let my_sv = me.map(|s| seat_view(view, s));

        let mut alive_count = 0i32;
        let mut marginals = [[0.0f64; 4]; SEAT_COUNT as usize];
        for s in 0..SEAT_COUNT {
            let idx = usize::from(s);
            let p = world.player(Seat(s));
            if p.alive {
                alive_count += 1;
            }
            marginals[idx][role_index(p.role)] = 1.0;
        }
        let lord_hp = world.player(Seat::LORD).hp;

        Self::build_with_marginals(
            view,
            EvalBuildInput {
                me,
                my_role,
                my_sv,
                alive_count,
                lord_hp,
                marginals,
                active_slash_target: None,
                active_judge: infer_judge_from_view(view),
                preset,
            },
        )
    }

    fn build_with_marginals(view: &PlayerView, input: EvalBuildInput<'_>) -> Self {
        let EvalBuildInput {
            me,
            my_role,
            my_sv,
            alive_count,
            lord_hp,
            marginals,
            active_slash_target,
            active_judge,
            preset,
        } = input;
        // 2. Precompute expected faction balance & 8-seat hostility vector once.
        let mut expected_lt_power = 0.0f64;
        let mut expected_reb_power = 0.0f64;
        let mut expected_alive_rebels = 0.0f64;
        let mut expected_alive_loyalists = 0.0f64;
        for s in 0..SEAT_COUNT {
            let sv = &view.seats[usize::from(s)];
            if !sv.alive {
                continue;
            }
            let power = f64::from(sv.hp.max(0)) + 0.5 * (sv.hand_count.min(4) as f64) + 2.0;
            let (p_lord, p_loy, p_reb) = if let Some(known) = sv.role {
                match known {
                    Role::Lord => (1.0, 0.0, 0.0),
                    Role::Loyalist => (0.0, 1.0, 0.0),
                    Role::Rebel => (0.0, 0.0, 1.0),
                    Role::Renegade => (0.0, 0.0, 0.0),
                }
            } else if Seat(s) == Seat::LORD {
                (1.0, 0.0, 0.0)
            } else {
                let m = marginals[usize::from(s)];
                (m[0], m[1], m[2])
            };
            expected_lt_power += (p_lord + p_loy) * power;
            expected_reb_power += p_reb * power;
            expected_alive_rebels += p_reb;
            expected_alive_loyalists += p_loy;
        }
        let board_balance = HostilityBoardSummary {
            alive_count,
            lord_hp,
            expected_lt_power,
            expected_reb_power,
            expected_alive_rebels,
            expected_alive_loyalists,
        };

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
                &board_balance,
                marginals[usize::from(s)],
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
        let mut my_min_hand_rank = u8::MAX;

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
            my_min_hand_rank = my_min_hand_rank.min(c.rank.value());
        }
        if my_min_hand_rank == u8::MAX {
            my_min_hand_rank = 0;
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
            my_min_hand_rank,
            my_wounded,
            my_low_hp,
            my_equip_empty_mask,
            skill_bonuses,
            hand_sorted_asc: Vec::with_capacity(view.my_hand.len()),
            enemy_has_armor,
            enemy_has_vine,
            enemy_at_dist_one,
            has_strong_ally,
            active_slash_target,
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
    pub const fn my_min_hand_rank(&self) -> u8 {
        self.my_min_hand_rank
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
        let is_solo = self.my_role == Role::Renegade;
        let mut val = match card.kind {
            CardKind::Peach => {
                let base = if self.my_low_hp {
                    130
                } else if self.my_wounded {
                    115
                } else {
                    100
                };
                if is_solo { base + 10 } else { base }
            }
            CardKind::Nullification => {
                if is_solo {
                    96
                } else {
                    88
                }
            }
            CardKind::ExNihilo => 86,
            CardKind::Jink => {
                let jink_cap = if matches!(self.my_role, Role::Lord | Role::Renegade) {
                    3
                } else {
                    2
                };
                if self.hand_jink_count <= jink_cap {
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
                let base = if self.my_low_hp {
                    76
                } else if self.hand_slash_count >= 1 {
                    64
                } else {
                    54
                };
                if is_solo { base + 10 } else { base }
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
            if card.color == CardColor::Red {
                val += self.skill_bonuses.red_slash_bonus;
            }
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

#[derive(Copy, Clone, Debug)]
struct HostilityBoardSummary {
    alive_count: i32,
    lord_hp: i8,
    expected_lt_power: f64,
    expected_reb_power: f64,
    expected_alive_rebels: f64,
    expected_alive_loyalists: f64,
}

fn renegade_lord_hostility(board: &HostilityBoardSummary) -> i32 {
    if board.alive_count <= 2 {
        150
    } else if board.lord_hp <= 1 {
        -110
    } else if board.lord_hp == 2 {
        if board.expected_alive_rebels < 0.35 {
            -55
        } else {
            -85
        }
    } else if board.alive_count == 3 {
        if board.expected_alive_rebels < 0.35 {
            if board.lord_hp >= 4 { 20 } else { -10 }
        } else if board.lord_hp >= 4 {
            35
        } else {
            10
        }
    } else {
        -25
    }
}

fn renegade_role_weights(board: &HostilityBoardSummary) -> (f64, f64) {
    // Once all Rebels are eliminated, surviving Loyalists are the mandatory #1 kill target
    // before entering 1v1 against the Lord — regardless of how low the Lord's HP is!
    if board.expected_alive_rebels < 0.35 {
        return (145.0, 90.0);
    }
    if board.expected_reb_power > board.expected_lt_power + 1.0
        || (board.lord_hp <= 2 && board.expected_alive_rebels >= 1.5)
        || board.lord_hp <= 1
    {
        let loy_w = if board.lord_hp <= 2 { -60.0 } else { -35.0 };
        (loy_w, 115.0)
    } else if board.expected_lt_power > board.expected_reb_power + 2.0 {
        let reb_w = if board.alive_count >= 4 && board.expected_alive_rebels <= 1.25 {
            -25.0
        } else {
            30.0
        };
        (120.0, reb_w)
    } else {
        (75.0, 95.0)
    }
}

/// Select a LordTeam-vs-Renegade hostility tier from `expected_alive_rebels`
/// (`>= 1.5` multi-Rebel truce, `>= 0.5` single-Rebel caution, `< 0.5` Rebel-cleared threat).
#[inline]
fn lord_team_renegade_tier<T>(expected_alive_rebels: f64, many: T, single: T, none: T) -> T {
    if expected_alive_rebels >= 1.5 {
        many
    } else if expected_alive_rebels >= 0.5 {
        single
    } else {
        none
    }
}

/// Continuous Rebel-vs-Renegade hostility weight driven by expected faction balance,
/// remaining `Loyalist` presence, and `Lord` HP safety (symmetric to `lord_team_renegade_tier`).
///
/// - When `LordTeam` outweighs `Rebel`s while `Loyalist`s remain alive and `Lord` is not
///   near death, `Renegade` is a vital counterbalance (modulated smoothly down toward `-18.0`,
///   sparing `Renegade` from offensive/steal targeting without crossing the `<= -20` / `<= -30`
///   ally-save/gift thresholds).
/// - When `Rebel`s are even/ahead, no `Loyalist`s remain (`1v1v1`), or `Lord` is critical
///   (`hp <= 1`), `Renegade` returns smoothly to standard rivalry (`+35.0`).
#[inline]
fn rebel_renegade_weight(board: &HostilityBoardSummary) -> f64 {
    let lt_advantage = (board.expected_lt_power - board.expected_reb_power).max(0.0);
    let power_factor = (lt_advantage / 4.0).clamp(0.0, 1.0);
    let loyalist_factor = board.expected_alive_loyalists.clamp(0.0, 1.0);
    let lord_safety_factor = ((f64::from(board.lord_hp) - 1.5) / 1.5).clamp(0.0, 1.0);
    let coop = power_factor * loyalist_factor * lord_safety_factor;
    35.0 - 53.0 * coop
}

fn compute_seat_hostility(
    me: Option<Seat>,
    my_role: Role,
    target: Seat,
    tv: &SeatPublicView,
    board: &HostilityBoardSummary,
    target_marginals: [f64; 4],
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
            (Role::Lord | Role::Loyalist, Role::Rebel) => 120,
            (Role::Lord | Role::Loyalist, Role::Renegade) => {
                lord_team_renegade_tier(board.expected_alive_rebels, 0, 15, 120)
            }
            (Role::Rebel, Role::Lord) => 145,
            (Role::Rebel, Role::Loyalist) => 90,
            (Role::Rebel, Role::Rebel) => -80,
            (Role::Rebel, Role::Renegade) => rebel_renegade_weight(board).round() as i32,
            (Role::Renegade, Role::Lord) => renegade_lord_hostility(board),
            (Role::Renegade, Role::Loyalist) => renegade_role_weights(board).0.round() as i32,
            (Role::Renegade, Role::Rebel) => renegade_role_weights(board).1.round() as i32,
            (Role::Renegade, Role::Renegade) => 40,
            (Role::Lord, Role::Lord) => -150,
        };
    }

    // Expected hostility driven directly by the 105-dim Bayesian `Role` marginals
    // `[Lord, Loyalist, Rebel, Renegade]`.
    let p_loy = target_marginals[1];
    let p_reb = target_marginals[2];
    let p_ren = target_marginals[3];
    let lord_team_ren_w = lord_team_renegade_tier(board.expected_alive_rebels, 0.0, 12.0, 115.0);

    let base = match my_role {
        Role::Lord => {
            if p_loy <= 1e-6 && p_reb <= 1e-6 {
                110
            } else {
                (p_loy * -105.0 + p_reb * 115.0 + p_ren * lord_team_ren_w).round() as i32
            }
        }
        Role::Loyalist => {
            if target_is_lord {
                -130
            } else if p_loy <= 1e-6 && p_reb <= 1e-6 {
                115
            } else {
                (p_loy * -105.0 + p_reb * 115.0 + p_ren * lord_team_ren_w).round() as i32
            }
        }
        Role::Rebel => {
            if target_is_lord {
                145
            } else {
                let rebel_ren_w = rebel_renegade_weight(board);
                (p_loy * 95.0 + p_reb * -75.0 + p_ren * rebel_ren_w).round() as i32
            }
        }
        Role::Renegade => {
            if target_is_lord {
                renegade_lord_hostility(board)
            } else {
                let (loy_w, reb_w) = renegade_role_weights(board);
                (p_loy * loy_w + p_reb * reb_w + p_ren * 40.0).round() as i32
            }
        }
    };

    let mut score = base;
    if base >= 20 {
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

/// Publicly observable seat distance derived directly from `PlayerView`
/// (circular alive seat distance + horses + active `Mashu`), matching `sgs-core` semantics.
pub(crate) fn view_distance(view: &PlayerView, from: Seat, to: Seat) -> Option<u8> {
    let from_sv = seat_view(view, from);
    let to_sv = seat_view(view, to);
    if !from_sv.alive || !to_sv.alive {
        return None;
    }
    if from == to {
        return Some(0);
    }
    let mut len = 0usize;
    let mut pos_from = 0usize;
    let mut pos_to = 0usize;
    for s in 0..SEAT_COUNT {
        if view.seats[usize::from(s)].alive {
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
    let mut dist = diff.min(len - diff) as i32;
    if from_sv.equips.offensive_horse.is_some() {
        dist -= 1;
    }
    if seat_has_active_skill(from_sv, SkillId::Mashu) {
        dist -= 1;
    }
    if to_sv.equips.defensive_horse.is_some() {
        dist += 1;
    }
    Some(dist.max(1) as u8)
}

/// Publicly observable attack range of `seat` from `PlayerView` (weapon range or 1).
#[inline]
pub(crate) fn view_attack_range(view: &PlayerView, seat: Seat) -> u8 {
    seat_view(view, seat)
        .equips
        .weapon
        .and_then(|w| w.kind.weapon_range())
        .unwrap_or(1)
}

/// Whether `to` is publicly inside `from`'s attack range in `PlayerView`.
#[inline]
pub(crate) fn view_in_attack_range(view: &PlayerView, from: Seat, to: Seat) -> bool {
    from != to && view_distance(view, from, to).is_some_and(|d| d <= view_attack_range(view, from))
}

/// Whether taking 1 Normal `Damage` from a `Quhu` `Pindian` loss is safe (does not enter Dying
/// before `Jieming` resolves, with an extra survival buffer for `Role::Lord`).
#[inline]
pub(crate) const fn quhu_jieming_safe_hp(role: Role, hp: i8) -> bool {
    if matches!(role, Role::Lord) {
        hp >= 3
    } else {
        hp >= 2
    }
}

/// Maximum friendly `Jieming` card-refill headroom (cards drawn) for `my_sv`, optionally
/// accounting for `my_sv` and/or `spend_target` each spending 1 hand card in `Pindian`.
fn jieming_best_friendly_draw(
    ctx: &EvalContext,
    view: &PlayerView,
    my_sv: &SeatPublicView,
    spend_me: bool,
    spend_target: Option<Seat>,
) -> usize {
    if !seat_has_active_skill(my_sv, SkillId::Jieming) {
        return 0;
    }
    let Some(me) = ctx.me() else {
        return 0;
    };
    let mut best_draw = 0usize;
    for s in 0..SEAT_COUNT {
        let seat = Seat(s);
        let sv = seat_view(view, seat);
        if !sv.alive {
            continue;
        }
        if seat != me && ctx.hostility(seat) > -20 {
            continue;
        }
        let post_hand = if seat == me {
            if spend_me {
                view.my_hand.len().saturating_sub(1)
            } else {
                view.my_hand.len()
            }
        } else if spend_target == Some(seat) {
            usize::from(sv.hand_count.saturating_sub(1))
        } else {
            usize::from(sv.hand_count)
        };
        let cap = usize::from(sv.max_hp.clamp(0, 5) as u8);
        best_draw = best_draw.max(cap.saturating_sub(post_hand));
    }
    best_draw
}

/// Maximum friendly `Jieming` card-refill headroom (cards drawn) after both actor and optional
/// `pindian_target` spend 1 hand card in `Pindian`. Returns `0` if `Jieming` is not active.
pub(crate) fn jieming_post_pindian_refill_draw(
    ctx: &EvalContext,
    view: &PlayerView,
    my_sv: &SeatPublicView,
    pindian_target: Option<Seat>,
) -> usize {
    jieming_best_friendly_draw(ctx, view, my_sv, true, pindian_target)
}

/// Shared valuation of dealing 1 Normal `Damage` to `victim` via `SelectTargetsReason::QuhuDamage`.
/// Used by both `PlayPhase` (`Quhu` target evaluation) and `SelectTargets(QuhuDamage)`.
pub(crate) fn quhu_damage_victim_score(ctx: &EvalContext, view: &PlayerView, victim: Seat) -> i32 {
    let h = ctx.hostility(victim);
    let vv = seat_view(view, victim);
    if h > 0 {
        let mut sc = h;
        if vv.hp <= 1 {
            sc += 50;
        } else if vv.hp == 2 {
            sc += 15;
        }
        if is_masochism_general(vv.general) && !vv.skills_sealed && vv.hp >= 2 {
            sc -= 20;
        }
        return sc.max(10);
    }
    if ctx.me() == Some(victim) {
        if quhu_jieming_safe_hp(ctx.my_role(), vv.hp)
            && jieming_best_friendly_draw(ctx, view, vv, false, None) >= 2
        {
            return 5;
        }
        return if vv.hp <= 1 { -260 } else { -150 };
    }
    if h == 0 {
        return if vv.hp <= 1 { -15 } else { 0 };
    }
    let mut sc = h;
    if vv.hp <= 1 {
        sc -= 90;
    } else if vv.hp == 2 {
        sc -= 35;
    }
    let victim_role = if victim == Seat::LORD || vv.role == Some(Role::Lord) {
        Role::Lord
    } else {
        Role::Rebel
    };
    if is_masochism_general(vv.general)
        && !vv.skills_sealed
        && vv.hp >= masochist_safe_hp(victim_role)
    {
        sc += 35;
    }
    sc
}
