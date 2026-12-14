//! Zero-allocation static `Evaluator`, `FactionValues`, `MindsetAdvisor`,
//! 32-`General` archetype modifiers, and continuous two-phase `Renegade` utility
//! (ADR-0006, spec 03 §2–§3).

use sgs_core::{
    CardCategory, CardColor, CardId, CardKind, EquipSlot, GENERAL_COUNT, GeneralId, MatchResult,
    MatchStatus, Role, SEAT_COUNT, Seat, SimPlayerView, SimWorld, SkillId, SpecialPileKind, Suit,
    card_def, general_def, limited_skill_bit, skill_meta,
};

use crate::eval::sim_player_has_active_skill;
use crate::weights::EvalWeights;

/// Normalized `[0.0, 1.0]` three-`Faction` value vector returned by [`Evaluator::evaluate`].
///
/// Terminal outcomes map strictly to:
/// - `LordLoyalistWin` => `(1.0, 0.0, 0.0)`
/// - `RebelWin`        => `(0.0, 1.0, 0.0)`
/// - `RenegadeWin`     => `(0.0, 0.0, 1.0)`
/// - `DrawByTurnLimit` => `(0.33, 0.33, 0.33)`
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct FactionValues {
    pub lord_team: f32,
    pub rebel: f32,
    pub renegade: f32,
}

impl FactionValues {
    /// Exact value mapping for terminal [`MatchResult`] outcomes.
    #[inline]
    pub const fn terminal(result: Option<MatchResult>) -> Self {
        match result {
            Some(MatchResult::LordLoyalistWin) => Self {
                lord_team: 1.0,
                rebel: 0.0,
                renegade: 0.0,
            },
            Some(MatchResult::RebelWin) => Self {
                lord_team: 0.0,
                rebel: 1.0,
                renegade: 0.0,
            },
            Some(MatchResult::RenegadeWin) => Self {
                lord_team: 0.0,
                rebel: 0.0,
                renegade: 1.0,
            },
            Some(MatchResult::DrawByTurnLimit) | None => Self {
                lord_team: 0.33,
                rebel: 0.33,
                renegade: 0.33,
            },
        }
    }

    /// Project the three-`Faction` vector onto a specific `Role`.
    #[inline]
    pub const fn for_role(self, role: Role) -> f32 {
        match role {
            Role::Lord | Role::Loyalist => self.lord_team,
            Role::Rebel => self.rebel,
            Role::Renegade => self.renegade,
        }
    }
}

/// Pluggable static or neural position evaluator seam (ADR-0006, spec 03 §2).
///
/// Implementations must execute without peeking at any hidden truth outside the sampled `SimWorld`
/// and return finite utilities within `[0.0, 1.0]`.
pub trait Evaluator: Send + Sync {
    fn evaluate(&self, world: &SimWorld) -> FactionValues;
}

/// Optional zero-overhead value-adjustment advisor seam (spec 03 §3).
/// Defaults to [`NoopMindsetAdvisor`] in v1.
pub trait MindsetAdvisor: Send + Sync {
    fn adjust_values(&self, world: &SimWorld, values: FactionValues) -> FactionValues;
}

/// Default zero-overhead [`MindsetAdvisor`] passing `FactionValues` through unchanged.
#[derive(Copy, Clone, Debug, Default)]
pub struct NoopMindsetAdvisor;

impl MindsetAdvisor for NoopMindsetAdvisor {
    #[inline]
    fn adjust_values(&self, _world: &SimWorld, values: FactionValues) -> FactionValues {
        values
    }
}

/// Logical 3-way `Faction` index matching `GLOSSARY.md` (`LordTeam`, `Rebel`, `Renegade`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Faction {
    LordTeam = 0,
    Rebel = 1,
    Renegade = 2,
}

impl Faction {
    #[inline]
    pub const fn from_role(role: Role) -> Self {
        match role {
            Role::Lord | Role::Loyalist => Self::LordTeam,
            Role::Rebel => Self::Rebel,
            Role::Renegade => Self::Renegade,
        }
    }

    #[inline]
    pub const fn index(self) -> usize {
        self as usize
    }
}

/// Six composable capability archetypes across all 32 `General`s (spec 03 §2.2).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum GeneralArchetype {
    Masochism = 0,
    DrawEngine = 1,
    BurstWeapon = 2,
    Disruption = 3,
    TeamSustain = 4,
    LimitedSkill = 5,
}

/// Composable primary + optional secondary archetype profile for a `General`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct GeneralArchetypeProfile {
    pub primary: GeneralArchetype,
    pub secondary: Option<GeneralArchetype>,
}

impl GeneralArchetypeProfile {
    const fn one(primary: GeneralArchetype) -> Self {
        Self {
            primary,
            secondary: None,
        }
    }

    const fn two(primary: GeneralArchetype, secondary: GeneralArchetype) -> Self {
        Self {
            primary,
            secondary: Some(secondary),
        }
    }

    #[inline]
    pub const fn has(self, arch: GeneralArchetype) -> bool {
        (self.primary as u8) == (arch as u8)
            || match self.secondary {
                Some(sec) => (sec as u8) == (arch as u8),
                None => false,
            }
    }
}

/// Complete 32-`General` archetype table indexed by `GeneralId(0..32)`.
pub const GENERAL_ARCHETYPES: [GeneralArchetypeProfile; GENERAL_COUNT] = [
    // 0: jie_caocao (Jianxiong, Hujia)
    GeneralArchetypeProfile::one(GeneralArchetype::Masochism),
    // 1: jie_simayi (Fankui, Guicai)
    GeneralArchetypeProfile::two(GeneralArchetype::Masochism, GeneralArchetype::Disruption),
    // 2: jie_guojia (Tiandu, Yiji)
    GeneralArchetypeProfile::two(GeneralArchetype::Masochism, GeneralArchetype::TeamSustain),
    // 3: jie_zhangliao (Tuxi)
    GeneralArchetypeProfile::one(GeneralArchetype::Disruption),
    // 4: jie_zhenji (Qingguo, Luoshen)
    GeneralArchetypeProfile::two(GeneralArchetype::DrawEngine, GeneralArchetype::TeamSustain),
    // 5: xunyu (Quhu, Jieming)
    GeneralArchetypeProfile::two(GeneralArchetype::Masochism, GeneralArchetype::DrawEngine),
    // 6: caopi (Xingshang, Fangzhu, Songwei)
    GeneralArchetypeProfile::two(GeneralArchetype::Masochism, GeneralArchetype::Disruption),
    // 7: zhanghe (Qiaobian)
    GeneralArchetypeProfile::one(GeneralArchetype::Disruption),
    // 8: jie_liubei (Rende, Jijiang)
    GeneralArchetypeProfile::one(GeneralArchetype::TeamSustain),
    // 9: jie_guanyu (Wusheng, Yijue)
    GeneralArchetypeProfile::one(GeneralArchetype::BurstWeapon),
    // 10: jie_zhangfei (Paoxiao)
    GeneralArchetypeProfile::one(GeneralArchetype::BurstWeapon),
    // 11: jie_zhaoyun (Longdan, Yajiao)
    GeneralArchetypeProfile::two(GeneralArchetype::TeamSustain, GeneralArchetype::BurstWeapon),
    // 12: jie_machao (Mashu, Tieqi)
    GeneralArchetypeProfile::one(GeneralArchetype::BurstWeapon),
    // 13: zhugeliang (Guanxing, Kongcheng)
    GeneralArchetypeProfile::two(GeneralArchetype::DrawEngine, GeneralArchetype::TeamSustain),
    // 14: jie_huangyueying (Jizhi, Qicai)
    GeneralArchetypeProfile::two(GeneralArchetype::DrawEngine, GeneralArchetype::BurstWeapon),
    // 15: wolong_zhuge (Bazhen, Huoji, Kanpo)
    GeneralArchetypeProfile::two(GeneralArchetype::TeamSustain, GeneralArchetype::DrawEngine),
    // 16: pangtong (Lianhuan, Niepan)
    GeneralArchetypeProfile::two(GeneralArchetype::Disruption, GeneralArchetype::LimitedSkill),
    // 17: jie_sunquan (Zhiheng, Jiuyuan)
    GeneralArchetypeProfile::two(GeneralArchetype::DrawEngine, GeneralArchetype::TeamSustain),
    // 18: jie_ganning (Qixi, Fenwei)
    GeneralArchetypeProfile::two(GeneralArchetype::Disruption, GeneralArchetype::LimitedSkill),
    // 19: jie_huanggai (Kurou, Zhaxiang)
    GeneralArchetypeProfile::two(GeneralArchetype::BurstWeapon, GeneralArchetype::DrawEngine),
    // 20: jie_zhouyu (Yingzi, Fanjian)
    GeneralArchetypeProfile::two(GeneralArchetype::DrawEngine, GeneralArchetype::BurstWeapon),
    // 21: jie_daqiao (Guose, Liuli)
    GeneralArchetypeProfile::two(GeneralArchetype::Disruption, GeneralArchetype::TeamSustain),
    // 22: jie_luxun (Qianxun, Lianying)
    GeneralArchetypeProfile::two(GeneralArchetype::DrawEngine, GeneralArchetype::TeamSustain),
    // 23: sunshangxiang (Jieyin, Xiaoji)
    GeneralArchetypeProfile::two(GeneralArchetype::TeamSustain, GeneralArchetype::DrawEngine),
    // 24: lusu (Haoshi, Dimeng)
    GeneralArchetypeProfile::two(GeneralArchetype::Disruption, GeneralArchetype::DrawEngine),
    // 25: taishici (Tianyi)
    GeneralArchetypeProfile::one(GeneralArchetype::BurstWeapon),
    // 26: huatuo (Jijiu, Qingnang)
    GeneralArchetypeProfile::one(GeneralArchetype::TeamSustain),
    // 27: jie_lvbu (Wushuang, Liyu)
    GeneralArchetypeProfile::one(GeneralArchetype::BurstWeapon),
    // 28: jie_diaochan (Lijian, Biyue)
    GeneralArchetypeProfile::two(GeneralArchetype::DrawEngine, GeneralArchetype::Disruption),
    // 29: yuanshao (Luanji, Xueyi)
    GeneralArchetypeProfile::one(GeneralArchetype::BurstWeapon),
    // 30: zhangjiao (Leiji, Guidao, Huangtian)
    GeneralArchetypeProfile::two(GeneralArchetype::Disruption, GeneralArchetype::TeamSustain),
    // 31: jiaxu (Wansha, Luanwu, Weimu)
    GeneralArchetypeProfile::two(
        GeneralArchetype::TeamSustain,
        GeneralArchetype::LimitedSkill,
    ),
];

/// Look up the composable archetype profile for any of the 32 `General`s.
#[inline]
pub const fn general_archetype_profile(general: GeneralId) -> GeneralArchetypeProfile {
    let idx = if (general.0 as usize) < GENERAL_COUNT {
        general.0 as usize
    } else {
        0
    };
    GENERAL_ARCHETYPES[idx]
}

/// Reusable concave effective-HP score shared with M4-4 analytic inverse planning.
#[inline]
pub fn effective_hp_value(hp: i8, max_hp: i8, weights: &EvalWeights) -> f32 {
    if hp <= 0 {
        return 0.0;
    }
    let base = if (hp as usize) < weights.hp_curve.len() {
        weights.hp_curve[hp as usize]
    } else {
        let extra = (hp - 5) as f32;
        weights.hp_curve[5] + extra * weights.hp_extra_above_5
    };
    let headroom = (max_hp - hp).max(0) as f32 * weights.max_hp_headroom_bonus;
    base + headroom
}

/// Reusable static equipment value shared with M4-4 analytic inverse planning.
#[inline]
pub fn static_equip_value(
    kind: CardKind,
    is_burst_core: bool,
    has_fire_threat: bool,
    weights: &EvalWeights,
) -> f32 {
    match kind {
        CardKind::ZhugeCrossbow => {
            let w_mult = if is_burst_core {
                weights.burst_weapon_multiplier
            } else {
                1.0
            };
            (1.10 * weights.equip_weapon_weight + weights.equip_crossbow_bonus) * w_mult
        }
        CardKind::QinggangSword
        | CardKind::IceSword
        | CardKind::KylinBow
        | CardKind::Axe
        | CardKind::Spear
        | CardKind::DoubleSwords
        | CardKind::Fan
        | CardKind::Blade
        | CardKind::Halberd
        | CardKind::GudingBlade => {
            let raw = match kind {
                CardKind::QinggangSword | CardKind::IceSword => 0.96,
                CardKind::KylinBow | CardKind::Axe | CardKind::Spear => 0.90,
                CardKind::DoubleSwords | CardKind::Fan | CardKind::Blade => 0.84,
                CardKind::GudingBlade | CardKind::Halberd => 0.78,
                _ => 0.75,
            };
            let w_mult = if is_burst_core {
                weights.burst_weapon_multiplier
            } else {
                1.0
            };
            raw * weights.equip_weapon_weight * w_mult
        }
        CardKind::EightDiagram => 1.15 * weights.equip_armor_weight,
        CardKind::RenwangShield => 1.05 * weights.equip_armor_weight,
        CardKind::SilverLion => 0.92 * weights.equip_armor_weight,
        CardKind::VineArmor => {
            let base = 1.02 * weights.equip_armor_weight;
            if has_fire_threat {
                (base - weights.equip_vine_fire_risk_penalty).max(0.05)
            } else {
                base
            }
        }
        k if k.equip_slot() == Some(EquipSlot::OffensiveHorse) => weights.equip_off_horse_weight,
        k if k.equip_slot() == Some(EquipSlot::DefensiveHorse) => weights.equip_def_horse_weight,
        _ => 0.0,
    }
}

/// Whether the board has transitioned into `Renegade` Phase B (1v1 endgame maximization).
/// Shared between [`aggregate_faction_values`] and M4-4 analytic inverse planning.
#[inline]
pub(crate) const fn is_renegade_phase_b(
    alive_rebels: u8,
    alive_loyalists: u8,
    alive_count: u8,
    lord_alive: bool,
    renegade_alive: bool,
) -> bool {
    (alive_rebels == 0 && alive_loyalists <= 1)
        || (alive_count <= 3 && lord_alive && renegade_alive)
}

/// Asymmetric `Lord` danger penalty preventing `Renegade` Kingmaking whenever any third player
/// (`Rebel` or `Loyalist`) still lives — in SGS rules, `Lord` dying with `alive_count > 2` hands
/// victory immediately to `Rebel`s!
/// Shared between [`aggregate_faction_values`] and M4-4 analytic inverse planning.
#[inline]
pub(crate) fn lord_danger_score(
    lord_hp: i8,
    lord_hand_len: usize,
    alive_rebels: u8,
    alive_loyalists: u8,
    weights: &EvalWeights,
) -> f32 {
    if alive_rebels == 0 && alive_loyalists == 0 {
        return 0.0;
    }
    if alive_rebels == 0 {
        if lord_hp <= 0 {
            weights.renegade_lord_danger_penalty + weights.renegade_lord_hp1_extra_penalty + 4.5
        } else if lord_hp == 1 {
            let hand_risk = if lord_hand_len <= 1 { 1.2 } else { 0.0 };
            weights.renegade_lord_danger_penalty
                + weights.renegade_lord_hp1_extra_penalty
                + hand_risk
        } else if lord_hp == 2 && lord_hand_len == 0 {
            0.45 * weights.renegade_lord_danger_penalty
        } else {
            0.0
        }
    } else if lord_hp <= 0 {
        weights.renegade_lord_danger_penalty + weights.renegade_lord_hp1_extra_penalty + 4.5
    } else if lord_hp == 1 {
        let hand_risk = if lord_hand_len <= 1 { 1.2 } else { 0.0 };
        weights.renegade_lord_danger_penalty + weights.renegade_lord_hp1_extra_penalty + hand_risk
    } else if lord_hp == 2 {
        let hand_risk = if lord_hand_len == 0 { 0.8 } else { 0.0 };
        weights.renegade_lord_danger_penalty + hand_risk
    } else if lord_hp == 3 && lord_hand_len == 0 {
        0.25 * weights.renegade_lord_danger_penalty
    } else {
        0.0
    }
}

/// Return the first unused `Limited Skill` owned by `general` according to `sgs_core::general_def`
/// and `sgs_core::skill_meta` (zero allocations, ADR-0005 compliant).
#[inline]
pub(crate) fn unused_limited_skill(general: GeneralId, limited_used_mask: u32) -> Option<SkillId> {
    general_def(general).skills.iter().copied().find(|&skill| {
        skill_meta(skill).is_limited
            && limited_skill_bit(skill).is_some_and(|bit| (limited_used_mask & bit) == 0)
    })
}

/// Reusable normalized board summary for projecting 8-`Seat` strengths onto any `Role` assignment
/// (shared between [`StaticEvaluator::evaluate`] and M4-4 analytic inverse planning).
#[derive(Copy, Clone, Debug)]
pub struct BoardFactionInput {
    pub roles: [Role; SEAT_COUNT as usize],
    pub alive: [bool; SEAT_COUNT as usize],
    pub strengths: [f32; SEAT_COUNT as usize],
    pub lord_hp: i8,
    pub lord_hand_len: usize,
    pub renegade_sustain: f32,
    pub renegade_early_exposure: f32,
}

/// Aggregate an 8-`Seat` strength vector into normalized `[0.0, 1.0]` [`FactionValues`].
/// Pure, zero-allocation, and directly reusable across all 105 `Role` permutations in M4-4.
pub fn aggregate_faction_values(input: &BoardFactionInput, weights: &EvalWeights) -> FactionValues {
    let mut lord_team_strength = 0.0f32;
    let mut rebel_strength = 0.0f32;
    let mut renegade_strength = 0.0f32;
    let mut alive_rebels = 0u8;
    let mut alive_loyalists = 0u8;
    let mut alive_count = 0u8;
    let mut lord_alive = false;
    let mut renegade_alive = false;

    for idx in 0..usize::from(SEAT_COUNT) {
        if !input.alive[idx] {
            continue;
        }
        alive_count += 1;
        let s = input.strengths[idx].max(0.0);
        match input.roles[idx] {
            Role::Lord => {
                lord_alive = true;
                lord_team_strength += s;
            }
            Role::Loyalist => {
                alive_loyalists += 1;
                lord_team_strength += s;
            }
            Role::Rebel => {
                alive_rebels += 1;
                rebel_strength += s;
            }
            Role::Renegade => {
                renegade_alive = true;
                renegade_strength += s;
            }
        }
    }

    // Extra Lord survival weighting inside LordTeam (Lord death = instant defeat).
    let lord_hp_bonus = if lord_alive {
        let lord_hp_safety = effective_hp_value(input.lord_hp, input.lord_hp.max(4), weights);
        weights.lord_survival_weight * lord_hp_safety
    } else {
        0.0
    };
    lord_team_strength += lord_hp_bonus;

    let lord_team = if !lord_alive {
        0.0
    } else if alive_rebels == 0 && !renegade_alive {
        1.0
    } else {
        // Asymmetric Rebel-priority threat: while any Rebel lives, Rebels carry full `1.0x`
        // weight while Renegade carries only `0.15x` (with zero early/mid sigmoid shift so
        // LordTeam retains sharp decision gradients). Once `alive_rebels == 0`, threat transitions
        // to full `1.0x` Renegade strength minus a `5.8` Rebel-cleared endgame offset so killing
        // the last Rebel has zero discontinuity cliff AND 1v1/2v1 fights Renegade at full `1.0x`.
        let lord_threat = if !renegade_alive {
            rebel_strength
        } else if alive_rebels == 0 {
            renegade_strength - 5.8
        } else {
            rebel_strength + 0.15 * renegade_strength
        };
        sigmoid(weights.faction_sigmoid_scale * (lord_team_strength - lord_threat))
    };

    let raw_lord_team_strength = (lord_team_strength - lord_hp_bonus).max(0.0);
    let lord_str = input.strengths[Seat::LORD.index()].max(0.0);
    let remaining_loyalist_str = (raw_lord_team_strength - lord_str).max(0.0);

    let rebel = if !lord_alive {
        if renegade_alive && alive_count == 1 {
            0.0
        } else {
            1.0
        }
    } else if alive_rebels == 0 {
        0.0
    } else {
        // Continuous three-Faction counterbalancing term: when `LordTeam` outweighs `Rebel`s in
        // raw board strength while `Loyalist`s remain active (`remaining_loyalist_str > 0`) and
        // `Lord` is not critical (`hp > 1`), a healthy `Renegade` slows `LordTeam` down and helps
        // `Rebel`s survive. Gating with `min(deficit_gate, loyalist_gate)` (`D_0 = 5.0`,
        // `Y_0 = 4.0`) and bounded `eff_renegade < 6.5` keeps the gate flat (`slope = 0`) across
        // healthy `Loyalist` combat, keeps max ramp slope `0.22 * 6.4 / 4.0 = 0.352` (preserving
        // strong attack gradient against `LordTeam` and strictly positive reward even for
        // finishing a 1-HP empty-hand `Loyalist`, zero discontinuity cliffs), and vanishes cleanly
        // in 3p `1v1v1` (avoiding stall draws), at `Lord` 1 HP, or when `Rebel`s lead.
        let renegade_counter = if renegade_alive && weights.rebel_renegade_counter_weight > 0.0 {
            let raw_lt_deficit = (raw_lord_team_strength - rebel_strength).max(0.0);
            let deficit_gate = (raw_lt_deficit / 5.0).clamp(0.0, 1.0);
            let loyalist_gate = (remaining_loyalist_str / 4.0).clamp(0.0, 1.0);
            let lord_safety_gate = ((f32::from(input.lord_hp) - 1.0) / 2.0).clamp(0.0, 1.0);
            let eff_renegade =
                renegade_strength.min(6.0) + 0.1 * (renegade_strength - 6.0).clamp(0.0, 4.0);
            weights.rebel_renegade_counter_weight
                * lord_safety_gate
                * deficit_gate.min(loyalist_gate)
                * eff_renegade
        } else {
            0.0
        };
        sigmoid(
            weights.faction_sigmoid_scale
                * (rebel_strength - lord_team_strength + renegade_counter),
        )
    };

    let renegade = if !renegade_alive || !lord_alive {
        0.0
    } else {
        let phase_b = is_renegade_phase_b(
            alive_rebels,
            alive_loyalists,
            alive_count,
            lord_alive,
            renegade_alive,
        );
        if phase_b {
            // In 1v1v1 (`Lord + 1 Rebel + Renegade`), Lord and Rebel fight each other so they do
            // not combine at full 1+1 strength against Renegade, while keeping `0.78x` weight on
            // the weaker opponent (strictly rewarding spending a `Slash` to damage either opponent
            // to avoid stall loops) and remaining continuous with pure 1v1 (`rebel_strength -> 0`).
            let opponent_strength = if alive_rebels > 0 && alive_loyalists == 0 {
                lord_str.max(rebel_strength) + 0.78 * (lord_str.min(rebel_strength) - 1.2).max(0.0)
            } else {
                lord_str
                    + remaining_loyalist_str * (1.0 + weights.renegade_phase_b_loyalist_drag)
                    + rebel_strength
            };
            sigmoid(weights.renegade_phase_b_scale * (renegade_strength - opponent_strength))
        } else {
            let lord_danger = lord_danger_score(
                input.lord_hp,
                input.lord_hand_len,
                alive_rebels,
                alive_loyalists,
                weights,
            );

            // Exclude `lord_hp_bonus` (already accounted for by `lord_danger`) and include a
            // per-alive-seat tempo term (`2.0` per alive seat) with asymmetric Rebel-surplus
            // pressure (`1.65x`), because Rebel numerical dominance threatens an abrupt Lord-kill
            // Kingmaking loss whereas LordTeam dominance takes multiple rounds to resolve.
            let lt_balance_str = raw_lord_team_strength + 2.0 * f32::from(1 + alive_loyalists);
            let reb_balance_str = rebel_strength + 2.0 * f32::from(alive_rebels);
            let reb_surplus = (reb_balance_str - lt_balance_str).max(0.0);
            let lt_surplus = (lt_balance_str - reb_balance_str).max(0.0);
            let imbalance = 1.65 * reb_surplus + lt_surplus;
            // Once Rebels are thinned to <= 1, surviving Loyalists directly block Renegade from
            // entering 1v1v1 / 1v1 endgame; penalizing them smoothly bridges Phase A into Phase B.
            let loyalist_endgame_barrier = if alive_rebels <= 1 {
                5.0 * f32::from(alive_loyalists)
            } else {
                0.0
            };
            let alive_drag = 0.30 * f32::from(alive_count.saturating_sub(3));
            let raw_phase_a = -lord_danger - weights.renegade_balance_lambda * imbalance
                + weights.renegade_self_sustain_weight * (input.renegade_sustain - 3.0)
                - weights.renegade_early_aggro_penalty * input.renegade_early_exposure
                - loyalist_endgame_barrier
                - alive_drag;
            sigmoid(weights.renegade_phase_a_scale * raw_phase_a)
        }
    };

    FactionValues {
        lord_team: clamp01(lord_team),
        rebel: clamp01(rebel),
        renegade: clamp01(renegade),
    }
}

/// Pure-Rust zero-allocation static evaluator parameterized by [`EvalWeights`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StaticEvaluator {
    weights: EvalWeights,
}

impl StaticEvaluator {
    pub const fn new(weights: EvalWeights) -> Self {
        Self { weights }
    }

    #[inline]
    pub const fn weights(&self) -> &EvalWeights {
        &self.weights
    }

    #[inline]
    pub fn set_weights(&mut self, weights: EvalWeights) {
        self.weights = weights;
    }

    /// Compute the 8-`Seat` player strength vector over `world` with zero heap allocations.
    pub fn evaluate_seat_strengths(&self, world: &SimWorld) -> [f32; SEAT_COUNT as usize] {
        let ctx = BoardScan::scan(world);
        let mut out = [0.0f32; SEAT_COUNT as usize];
        for idx in 0..usize::from(SEAT_COUNT) {
            if ctx.players[idx].alive {
                out[idx] = self.score_single_seat(world, &ctx, idx);
            }
        }
        out
    }

    fn score_single_seat(&self, world: &SimWorld, ctx: &BoardScan, idx: usize) -> f32 {
        let p = ctx.players[idx];
        let seat = Seat(idx as u8);
        let w = &self.weights;
        let faction = Faction::from_role(p.role);
        let profile = general_archetype_profile(p.general);
        let is_burst = profile.has(GeneralArchetype::BurstWeapon);

        // 1. Concave effective HP with hp == 1 danger cliff.
        let mut score = effective_hp_value(p.hp, p.max_hp, w);

        // 2. Hand quality + half-price overflow discount respecting exempt cards (e.g. Luoshen).
        let hand = world.hand(seat);
        let hand_stats = score_hand_zero_alloc(world, seat, p, hand, w);
        score += hand_stats.value;
        if p.hand_cards_banned {
            score -= w.hand_ban_penalty;
        }

        // 3. Equipment Zone synergy.
        let mut equip_count = 0u8;
        for slot in EquipSlot::ALL {
            if let Some(cid) = world.equip(seat, slot) {
                equip_count += 1;
                let kind = card_def(cid).kind;
                let has_enemy_fire = ctx.enemy_fire_threat(faction);
                score += static_equip_value(kind, is_burst, has_enemy_fire, w);
            }
        }

        // 4. Judge Zone penalties (halved when an allied Retrial general is alive).
        let allied_retrial = ctx.faction_has_retrial[faction.index()];
        let enemy_retrial = ctx.any_other_faction_has_retrial(faction);
        let retrial_mult = if allied_retrial {
            w.judge_retrial_mitigation
        } else {
            1.0
        };
        for j in world.judge_zone(seat) {
            match j.virtual_as {
                CardKind::Indulgence => {
                    let base_pen = w.judge_indulgence_penalty
                        + w.judge_indulgence_strength_scale * (hand.len().min(6) as f32);
                    score -= base_pen * retrial_mult;
                }
                CardKind::SupplyShortage => {
                    score -= w.judge_shortage_penalty * retrial_mult;
                }
                CardKind::Lightning => {
                    let vuln = if p.hp <= 3 { 1.45 } else { 1.0 };
                    let mut pen = w.judge_lightning_penalty * vuln;
                    if allied_retrial {
                        pen *= 0.40;
                    }
                    if enemy_retrial {
                        pen += w.judge_lightning_enemy_retrial_penalty;
                    }
                    score -= pen;
                }
                _ => {}
            }
        }

        // 5. Turned Over heavy full-turn penalty (+ Skill Seal / Drunk status).
        if p.turned_over {
            score -= w.turned_over_penalty;
        }
        if p.skills_sealed {
            score -= w.skills_sealed_penalty;
        }
        if p.drunk {
            score += w.drunk_bonus;
        }

        // 6. Chained elemental threat penalty (ONLY active under elemental threats!).
        if p.chained && ctx.has_elemental_threat {
            let allied_chained = ctx.faction_chained_count[faction.index()];
            let scale = if allied_chained >= 2 {
                1.45
            } else if ctx.total_chained_count >= 2 {
                1.0
            } else {
                0.35
            };
            score -= w.chained_elemental_penalty * scale;
        }

        // 7. Distance / attack-range reachability + Seat Order initiative.
        let mut reachable_enemies = 0.0f32;
        for (other_idx, &other_player) in ctx.players.iter().enumerate() {
            if other_idx == idx || !other_player.alive {
                continue;
            }
            if Faction::from_role(other_player.role) == faction {
                continue;
            }
            let other = Seat(other_idx as u8);
            if world.in_attack_range(seat, other) {
                reachable_enemies += 1.0;
                if world.distance(seat, other) == Some(1) {
                    reachable_enemies += 0.25;
                }
            }
        }
        let range_mult = if is_burst {
            w.burst_range_multiplier
        } else {
            1.0
        };
        score += reachable_enemies.min(4.0) * w.attack_range_reach_bonus * range_mult;

        if !p.turned_over && ctx.alive_count > 1 {
            let step = ctx.turn_order_step[idx] as f32;
            let denom = ctx.alive_count as f32;
            let init_factor = (1.0 - step / denom).clamp(0.0, 1.0);
            score += w.seat_initiative_bonus * init_factor;
        }

        // 8. 32-General 6-Archetype modifiers (kept cleanly modularized in helper).
        score += score_general_archetype(world, ctx, idx, &hand_stats, equip_count, w);

        score.max(0.0)
    }
}

impl Evaluator for StaticEvaluator {
    fn evaluate(&self, world: &SimWorld) -> FactionValues {
        if world.status() == MatchStatus::Finished {
            return FactionValues::terminal(world.result());
        }

        let ctx = BoardScan::scan(world);
        let mut strengths = [0.0f32; SEAT_COUNT as usize];
        let mut roles = [Role::Rebel; SEAT_COUNT as usize];
        let mut alive = [false; SEAT_COUNT as usize];
        let mut renegade_sustain = 0.0f32;
        let mut renegade_early_exposure = 0.0f32;

        for idx in 0..usize::from(SEAT_COUNT) {
            let p = ctx.players[idx];
            roles[idx] = p.role;
            alive[idx] = p.alive;
            if p.alive {
                strengths[idx] = self.score_single_seat(world, &ctx, idx);
                if p.role == Role::Renegade {
                    let seat = Seat(idx as u8);
                    renegade_sustain = compute_renegade_sustain(world, p, seat, &self.weights);
                    if ctx.alive_count >= 5 && p.hp < p.max_hp {
                        if p.hp <= 2 || p.hp < p.max_hp.saturating_sub(1) {
                            renegade_early_exposure = (p.max_hp - p.hp) as f32;
                        } else if ctx.alive_count >= 6 {
                            renegade_early_exposure = 0.45 * (p.max_hp - p.hp) as f32;
                        }
                    }
                }
            }
        }

        let lord = ctx.players[Seat::LORD.index()];
        let input = BoardFactionInput {
            roles,
            alive,
            strengths,
            lord_hp: lord.hp,
            lord_hand_len: world.hand(Seat::LORD).len(),
            renegade_sustain,
            renegade_early_exposure,
        };
        aggregate_faction_values(&input, &self.weights)
    }
}

#[inline]
fn sigmoid(x: f32) -> f32 {
    if !x.is_finite() {
        return 0.5;
    }
    1.0 / (1.0 + (-x.clamp(-20.0, 20.0)).exp())
}

#[inline]
fn clamp01(x: f32) -> f32 {
    if x.is_finite() {
        x.clamp(0.0, 1.0)
    } else {
        0.5
    }
}

/// Zero-allocation pre-scan of all 8 seats in a `SimWorld`.
struct BoardScan {
    players: [SimPlayerView; SEAT_COUNT as usize],
    alive_count: u8,
    faction_has_retrial: [bool; 3],
    faction_has_fire_threat: [bool; 3],
    has_elemental_threat: bool,
    total_chained_count: u8,
    faction_chained_count: [u8; 3],
    turn_order_step: [u8; SEAT_COUNT as usize],
}

impl BoardScan {
    fn scan(world: &SimWorld) -> Self {
        let players = core::array::from_fn(|i| world.player(Seat(i as u8)));
        let mut alive_count = 0u8;
        let mut faction_has_retrial = [false; 3];
        let mut faction_has_fire_threat = [false; 3];
        let mut has_elemental_threat = false;
        let mut total_chained_count = 0u8;
        let mut faction_chained_count = [0u8; 3];

        for (idx, &p) in players.iter().enumerate() {
            if !p.alive {
                continue;
            }
            alive_count += 1;
            let seat = Seat(idx as u8);
            let f_idx = Faction::from_role(p.role).index();

            if p.chained {
                total_chained_count += 1;
                faction_chained_count[f_idx] += 1;
            }

            // Retrial skills (`Guicai` / `Guidao`) queried directly from `sgs_core` metadata.
            if sim_player_has_active_skill(p, SkillId::Guicai)
                || sim_player_has_active_skill(p, SkillId::Guidao)
            {
                faction_has_retrial[f_idx] = true;
            }

            // Elemental threats: FireSlash / ThunderSlash / FireAttack in hand, Fan equipped,
            // `Huoji` with a red card, or `Leiji` with a Jink.
            let hand = world.hand(seat);
            let mut has_red = false;
            let mut has_jink = false;
            for &cid in hand {
                let def = card_def(cid);
                if def.suit.color() == CardColor::Red {
                    has_red = true;
                }
                if def.kind == CardKind::Jink {
                    has_jink = true;
                }
                match def.kind {
                    CardKind::FireSlash | CardKind::FireAttack => {
                        has_elemental_threat = true;
                        faction_has_fire_threat[f_idx] = true;
                    }
                    CardKind::ThunderSlash => {
                        has_elemental_threat = true;
                    }
                    _ => {}
                }
            }
            if let Some(w_cid) = world.equip(seat, EquipSlot::Weapon)
                && card_def(w_cid).kind == CardKind::Fan
            {
                has_elemental_threat = true;
                faction_has_fire_threat[f_idx] = true;
            }
            if sim_player_has_active_skill(p, SkillId::Huoji) && has_red {
                has_elemental_threat = true;
                faction_has_fire_threat[f_idx] = true;
            }
            if sim_player_has_active_skill(p, SkillId::Leiji) && has_jink {
                has_elemental_threat = true;
            }
        }

        // Compute turn-order distance from `active_turn_seat` along alive `Seat Order`.
        let mut turn_order_step = [0u8; SEAT_COUNT as usize];
        let start = world.active_turn_seat().0;
        let mut step = 0u8;
        for offset in 0..SEAT_COUNT {
            let s = ((start + offset) % SEAT_COUNT) as usize;
            if players[s].alive {
                turn_order_step[s] = step;
                step += 1;
            }
        }

        Self {
            players,
            alive_count,
            faction_has_retrial,
            faction_has_fire_threat,
            has_elemental_threat,
            total_chained_count,
            faction_chained_count,
            turn_order_step,
        }
    }

    #[inline]
    fn any_other_faction_has_retrial(&self, my_faction: Faction) -> bool {
        let me = my_faction.index();
        (0..3).any(|f| f != me && self.faction_has_retrial[f])
    }

    #[inline]
    fn enemy_fire_threat(&self, my_faction: Faction) -> bool {
        let me = my_faction.index();
        (0..3).any(|f| f != me && self.faction_has_fire_threat[f])
    }
}

/// Zero-allocation summary of a seat's `Hand` computed in a single pass.
struct HandScan {
    value: f32,
    red_count: u8,
    black_count: u8,
    diamond_count: u8,
    club_count: u8,
    spade_count: u8,
    slash_count: u8,
    jink_count: u8,
    trick_count: u8,
    high_rank_count: u8,
}

#[inline]
fn static_card_quality(kind: CardKind, wounded: bool, slot_empty: bool) -> f32 {
    match kind {
        CardKind::Peach => {
            if wounded {
                1.45
            } else {
                1.25
            }
        }
        CardKind::Nullification => 1.15,
        CardKind::ExNihilo => 1.15,
        CardKind::Indulgence | CardKind::SupplyShortage => 1.00,
        CardKind::Jink => 0.95,
        CardKind::Snatch | CardKind::Dismantlement => 0.95,
        CardKind::Alcohol => {
            if wounded {
                0.95
            } else {
                0.82
            }
        }
        CardKind::Duel
        | CardKind::SavageAssault
        | CardKind::ArcheryAttack
        | CardKind::FireAttack => 0.85,
        CardKind::FireSlash | CardKind::ThunderSlash => 0.78,
        CardKind::Slash => 0.68,
        CardKind::IronChain
        | CardKind::AmazingGrace
        | CardKind::PeachGarden
        | CardKind::Collateral => 0.62,
        CardKind::Lightning => 0.25,
        _ => {
            if slot_empty {
                0.76
            } else {
                0.42
            }
        }
    }
}

const HAND_OVERFLOW_STACK_CAP: usize = 32;

/// Zero-allocation stack-buffered hand-value accumulator applying `overflow_discount`
/// to countable cards beyond `max_hand_size` while keeping exempt cards at full value.
struct HandOverflowScorer {
    countable: [f32; HAND_OVERFLOW_STACK_CAP],
    countable_len: usize,
    countable_sum: f32,
    exempt_sum: f32,
}

impl HandOverflowScorer {
    #[inline]
    const fn new() -> Self {
        Self {
            countable: [0.0; HAND_OVERFLOW_STACK_CAP],
            countable_len: 0,
            countable_sum: 0.0,
            exempt_sum: 0.0,
        }
    }

    #[inline]
    fn push(&mut self, value: f32, exempt: bool) {
        if exempt {
            self.exempt_sum += value;
        } else {
            self.countable_sum += value;
            if self.countable_len < HAND_OVERFLOW_STACK_CAP {
                self.countable[self.countable_len] = value;
            }
            self.countable_len += 1;
        }
    }

    #[inline]
    fn finish(mut self, max_hand_size: u16, overflow_discount: f32) -> f32 {
        let limit = usize::from(max_hand_size);
        let countable_score = if self.countable_len <= limit {
            self.countable_sum
        } else if self.countable_len <= HAND_OVERFLOW_STACK_CAP {
            // Insertion-sort descending on the stack buffer so the top `limit` cards keep 1.0x
            // and overflow cards receive `overflow_discount`.
            for i in 1..self.countable_len {
                let key = self.countable[i];
                let mut j = i;
                while j > 0 && self.countable[j - 1] < key {
                    self.countable[j] = self.countable[j - 1];
                    j -= 1;
                }
                self.countable[j] = key;
            }
            let mut kept = 0.0f32;
            for &v in &self.countable[..limit] {
                kept += v;
            }
            let mut overflow = 0.0f32;
            for &v in &self.countable[limit..self.countable_len] {
                overflow += v;
            }
            kept + overflow * overflow_discount
        } else {
            // Rare >32-card hand fallback: proportional overflow discount, still 0 heap allocations.
            let kept_frac = limit as f32 / self.countable_len as f32;
            let over_frac = 1.0 - kept_frac;
            self.countable_sum * (kept_frac + over_frac * overflow_discount)
        };
        self.exempt_sum + countable_score
    }
}

fn score_hand_zero_alloc(
    world: &SimWorld,
    seat: Seat,
    p: SimPlayerView,
    hand: &[CardId],
    weights: &EvalWeights,
) -> HandScan {
    let wounded = p.hp < p.max_hp;
    let empty_weapon = world.equip(seat, EquipSlot::Weapon).is_none();
    let empty_armor = world.equip(seat, EquipSlot::Armor).is_none();
    let empty_off = world.equip(seat, EquipSlot::OffensiveHorse).is_none();
    let empty_def = world.equip(seat, EquipSlot::DefensiveHorse).is_none();

    let mut scan = HandScan {
        value: 0.0,
        red_count: 0,
        black_count: 0,
        diamond_count: 0,
        club_count: 0,
        spade_count: 0,
        slash_count: 0,
        jink_count: 0,
        trick_count: 0,
        high_rank_count: 0,
    };

    let mut scorer = HandOverflowScorer::new();

    for &cid in hand {
        let def = card_def(cid);
        match def.suit {
            Suit::Heart => scan.red_count = scan.red_count.saturating_add(1),
            Suit::Diamond => {
                scan.red_count = scan.red_count.saturating_add(1);
                scan.diamond_count = scan.diamond_count.saturating_add(1);
            }
            Suit::Club => {
                scan.black_count = scan.black_count.saturating_add(1);
                scan.club_count = scan.club_count.saturating_add(1);
            }
            Suit::Spade => {
                scan.black_count = scan.black_count.saturating_add(1);
                scan.spade_count = scan.spade_count.saturating_add(1);
            }
        }
        if def.kind.is_slash() {
            scan.slash_count = scan.slash_count.saturating_add(1);
        } else if def.kind == CardKind::Jink {
            scan.jink_count = scan.jink_count.saturating_add(1);
        }
        if def.kind.category() == CardCategory::Trick {
            scan.trick_count = scan.trick_count.saturating_add(1);
        }
        if def.rank.value() >= 10 {
            scan.high_rank_count = scan.high_rank_count.saturating_add(1);
        }

        let slot_empty = match def.kind.equip_slot() {
            Some(EquipSlot::Weapon) => empty_weapon,
            Some(EquipSlot::Armor) => empty_armor,
            Some(EquipSlot::OffensiveHorse) => empty_off,
            Some(EquipSlot::DefensiveHorse) => empty_def,
            None => false,
        };
        let q = static_card_quality(def.kind, wounded, slot_empty);
        scorer.push(q, world.is_exempt_from_hand_limit(seat, cid));
    }

    scan.value =
        scorer.finish(p.max_hand_size, weights.hand_overflow_discount) * weights.hand_card_scale;
    scan
}

fn score_general_archetype(
    world: &SimWorld,
    ctx: &BoardScan,
    idx: usize,
    hand_stats: &HandScan,
    equip_count: u8,
    w: &EvalWeights,
) -> f32 {
    let p = ctx.players[idx];
    let seat = Seat(idx as u8);
    let faction = Faction::from_role(p.role);
    let profile = general_archetype_profile(p.general);
    let hand_len = world.hand(seat).len();
    let mut bonus = 0.0f32;

    // Archetype 1: Masochism Core (Jianxiong, Fankui, Yiji, Jieming, Fangzhu)
    if profile.has(GeneralArchetype::Masochism) && !p.skills_sealed {
        if p.hp >= 2 {
            let hp_cap = if ctx.alive_count <= 3 { 4 } else { 3 };
            bonus += w.masochism_healthy_bonus * ((p.hp - 1).min(hp_cap) as f32);
            if sim_player_has_active_skill(p, SkillId::Yiji)
                || sim_player_has_active_skill(p, SkillId::Jieming)
            {
                bonus += w.masochism_hand_synergy * ((hand_len.min(4) as f32) * 0.25 + 0.5);
            }
            if sim_player_has_active_skill(p, SkillId::Fangzhu) {
                let mut unflipped_enemies = 0u8;
                for &o in &ctx.players {
                    if o.alive && !o.turned_over && Faction::from_role(o.role) != faction {
                        unflipped_enemies += 1;
                    }
                }
                bonus += w.caopi_unflipped_enemy_bonus * (unflipped_enemies.min(3) as f32);
            }
        } else {
            // Steep hp == 1 danger cliff for masochism cores!
            bonus -= w.masochism_hp1_cliff_penalty;
        }
    }

    // Archetype 2: Draw / Control Engine
    if profile.has(GeneralArchetype::DrawEngine) && !p.skills_sealed {
        bonus += w.draw_engine_base_bonus;
    }

    // Archetype 4: Disruption / Card-Advantage Core base
    if profile.has(GeneralArchetype::Disruption) && !p.skills_sealed {
        bonus += w.disruption_base_bonus;
    }

    // Archetype 5: Team Sustain / Defense Core base
    if profile.has(GeneralArchetype::TeamSustain) && !p.skills_sealed {
        bonus += w.sustain_base_bonus;
    }

    // Skill-specific synergies driven strictly by `sgs_core::general_def` + `sgs_core::skill_meta`
    // (ADR-0005: locked skills remain active under `Skill Seal`; non-locked skills deactivate).
    for &skill in general_def(p.general).skills {
        // Cards already stored in Lu Xun's `Qianxun` Special Pile still return to hand even if sealed.
        if skill == SkillId::Qianxun {
            let pile = world.special_pile_count(seat, SpecialPileKind::Qianxun);
            bonus += (pile.min(6) as f32) * w.qianxun_pile_card_value;
            continue;
        }
        if !sim_player_has_active_skill(p, skill) {
            continue;
        }
        match skill {
            // Draw / Control Engine skills
            SkillId::Zhiheng => {
                bonus += w.zhiheng_hand_refresh_bonus * (hand_len.min(5) as f32);
            }
            SkillId::Kongcheng => {
                if hand_len == 0 {
                    bonus += w.kongcheng_empty_hand_bonus;
                }
            }
            SkillId::Qingguo => {
                bonus += w.qingguo_black_card_bonus * (hand_stats.black_count.min(4) as f32);
            }
            SkillId::Jizhi => {
                bonus += w.jizhi_trick_hand_bonus * (hand_stats.trick_count.min(4) as f32);
            }
            SkillId::Yingzi => {
                bonus += 0.35 * w.draw_engine_base_bonus;
            }
            // Burst Weapon Core skills
            SkillId::Paoxiao => {
                bonus += f32::from(p.paoxiao_pending_bonus) * w.paoxiao_pending_bonus_weight;
                bonus += f32::from(hand_stats.slash_count.min(4)) * 0.18;
            }
            SkillId::Kurou => {
                if p.hp >= 2 {
                    bonus += w.kurou_healthy_bonus * ((p.hp - 1).min(2) as f32);
                }
            }
            SkillId::Zhaxiang => {
                bonus += f32::from(p.zhaxiang_slash_bonus) * w.zhaxiang_slash_bonus_weight;
            }
            SkillId::Wusheng => {
                bonus += f32::from(hand_stats.red_count.min(4)) * 0.14;
            }
            SkillId::Wushuang => {
                bonus += 0.35 + f32::from(hand_stats.slash_count.min(3)) * 0.16;
            }
            SkillId::Tianyi => {
                bonus += f32::from(hand_stats.high_rank_count.min(3)) * 0.18;
            }
            SkillId::Luanji => {
                bonus += (hand_len.min(6) as f32) * w.luanji_hand_scale;
            }
            // Disruption / Card-Advantage Core skills
            SkillId::Qixi => {
                bonus += f32::from(hand_stats.black_count.min(4)) * w.suit_resource_card_bonus;
            }
            SkillId::Guose => {
                bonus += f32::from(hand_stats.diamond_count.min(4)) * w.suit_resource_card_bonus;
            }
            SkillId::Lianhuan => {
                bonus += f32::from(hand_stats.club_count.min(3)) * w.suit_resource_card_bonus;
            }
            SkillId::Dimeng => {
                let mut max_enemy_hand = 0usize;
                let mut min_ally_hand = usize::MAX;
                for (other_idx, &other_player) in ctx.players.iter().enumerate() {
                    if other_idx == idx || !other_player.alive {
                        continue;
                    }
                    let hlen = world.hand(Seat(other_idx as u8)).len();
                    if Faction::from_role(other_player.role) == faction {
                        min_ally_hand = min_ally_hand.min(hlen);
                    } else {
                        max_enemy_hand = max_enemy_hand.max(hlen);
                    }
                }
                if min_ally_hand < usize::MAX && max_enemy_hand > min_ally_hand {
                    let diff = (max_enemy_hand - min_ally_hand).min(6) as f32;
                    bonus += diff * w.dimeng_hand_diff_weight;
                }
            }
            SkillId::Guicai | SkillId::Guidao => {
                bonus += w.guidao_retrial_bonus;
            }
            SkillId::Leiji => {
                bonus += f32::from((hand_stats.spade_count + hand_stats.jink_count).min(4)) * 0.14;
            }
            // Team Sustain / Defense Core skills
            SkillId::Xiaoji => {
                bonus += f32::from(equip_count) * w.xiaoji_equip_bonus;
            }
            SkillId::Bazhen => {
                if world.equip(seat, EquipSlot::Armor).is_none() {
                    bonus += w.bazhen_no_armor_bonus;
                }
            }
            SkillId::Kanpo => {
                bonus += f32::from(hand_stats.black_count.min(3)) * 0.18;
            }
            SkillId::Jijiu => {
                let mut wounded_allies = 0u8;
                for &o in &ctx.players {
                    if o.alive && Faction::from_role(o.role) == faction && o.hp < o.max_hp {
                        wounded_allies += 1;
                    }
                }
                let ally_mult = 0.6 + 0.4 * f32::from(wounded_allies.min(3));
                bonus +=
                    f32::from(hand_stats.red_count.min(4)) * w.huatuo_red_wounded_bonus * ally_mult;
            }
            SkillId::Weimu => {
                bonus += w.weimu_immunity_bonus;
            }
            SkillId::Longdan => {
                bonus += f32::from((hand_stats.slash_count + hand_stats.jink_count).min(4)) * 0.12;
            }
            _ => {}
        }
    }

    // Archetype 6: Unused Limited Skill residual value (cleared to 0.0 immediately upon use!)
    if let Some(lim_skill) = unused_limited_skill(p.general, p.limited_used_mask) {
        let mut alive_enemies = 0u8;
        for &o in &ctx.players {
            if o.alive && Faction::from_role(o.role) != faction {
                alive_enemies += 1;
            }
        }
        match lim_skill {
            SkillId::Niepan => bonus += w.limited_niepan_residual,
            SkillId::Luanwu => {
                bonus += f32::from(alive_enemies.min(5)) * w.limited_luanwu_residual_per_enemy;
            }
            SkillId::Fenwei => {
                bonus += f32::from(alive_enemies.min(5)) * w.limited_fenwei_residual_per_enemy;
            }
            _ => {}
        }
    }

    bonus
}

/// Compute `Renegade`'s own sustain / defensive / resource / unused-limited-skill reserve
/// for Phase A control (zero heap allocations, respecting `max_hand_size` overflow discount).
fn compute_renegade_sustain(
    world: &SimWorld,
    p: SimPlayerView,
    seat: Seat,
    w: &EvalWeights,
) -> f32 {
    let mut sustain = effective_hp_value(p.hp, p.max_hp, w);
    let mut scorer = HandOverflowScorer::new();

    for &cid in world.hand(seat) {
        let q = match card_def(cid).kind {
            CardKind::Peach => 1.00,
            CardKind::Nullification => 0.90,
            CardKind::ExNihilo => 0.85,
            CardKind::Jink => 0.62,
            CardKind::Alcohol => 0.55,
            CardKind::Indulgence
            | CardKind::SupplyShortage
            | CardKind::Snatch
            | CardKind::Dismantlement => 0.28,
            CardKind::Duel
            | CardKind::SavageAssault
            | CardKind::ArcheryAttack
            | CardKind::FireAttack => 0.22,
            CardKind::Slash | CardKind::FireSlash | CardKind::ThunderSlash => 0.18,
            CardKind::Lightning => 0.08,
            kind if kind.equip_slot().is_some() => 0.20,
            _ => 0.14,
        };
        scorer.push(q, world.is_exempt_from_hand_limit(seat, cid));
    }

    sustain += scorer.finish(p.max_hand_size, w.hand_overflow_discount);

    if world.equip(seat, EquipSlot::Armor).is_some() {
        sustain += 1.25;
    }
    if world.equip(seat, EquipSlot::DefensiveHorse).is_some() {
        sustain += 1.00;
    }
    if world.equip(seat, EquipSlot::Weapon).is_some() {
        sustain += 0.65;
    }
    if world.equip(seat, EquipSlot::OffensiveHorse).is_some() {
        sustain += 0.55;
    }
    for j in world.judge_zone(seat) {
        match j.virtual_as {
            CardKind::Indulgence => sustain -= 1.25,
            CardKind::SupplyShortage => sustain -= 0.85,
            _ => {}
        }
    }
    if p.turned_over {
        sustain -= 1.80;
    }
    // Unused Limited Skill preservation bonus for Renegade (deduplicated via `unused_limited_skill`).
    if unused_limited_skill(p.general, p.limited_used_mask).is_some() {
        sustain += 1.50;
    }
    sustain
}
