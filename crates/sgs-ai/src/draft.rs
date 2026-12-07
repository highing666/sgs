//! Seat-position-aware, role-aware, and revealed-`Lord`-synergy `Drafting` scoring
//! across all 32 `General`s (spec 03 §6), plus reusable clamped role-prior multipliers for M4-4.

use sgs_core::{GENERAL_COUNT, GeneralId, Kingdom, Role, SEAT_COUNT, Seat, SkillId, general_def};

use crate::AiPreset;
use crate::eval::mix_seed;

/// Circular seat distance from `seat` to `Seat::LORD` (`0` for Lord, `1` for Seats 1 & 7,
/// `2` for Seats 2 & 6, `3` for Seats 3 & 5, `4` for Seat 4).
#[inline]
pub const fn seat_distance_to_lord(seat: Seat) -> u8 {
    let idx = seat.0 % SEAT_COUNT;
    let rev = SEAT_COUNT - idx;
    if idx <= rev { idx } else { rev }
}

/// Static 32-`General` base role-affinity table: `[Lord, Loyalist, Rebel, Renegade]`.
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
    [62, 68, 83, 68],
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

/// Seat-position modifier based on relative distance from `Seat::LORD`, `my_role`, and `general_id`.
fn seat_position_bonus(seat: Seat, my_role: Role, general_id: GeneralId) -> i32 {
    if my_role == Role::Lord || seat == Seat::LORD {
        return 0;
    }
    let dist = seat_distance_to_lord(seat);
    let g = general_id.0;

    match my_role {
        Role::Rebel => {
            if dist == 1 {
                // Near-Lord (Seats 1 & 7): favor immediate dist-1 melee burst & hand/judge pressure.
                match g {
                    10 => 10,                       // jie_zhangfei shines as a lethal near-Lord Rebel
                    19 | 27 | 9 | 18 | 3 | 21 => 8, // huanggai, lvbu, guanyu, ganning, zhangliao, daqiao
                    25 | 20 | 24 => 4,              // taishici, zhouyu, lusu
                    12 | 13 | 7 => -3,              // mashu/far-utility less critical at dist 1
                    _ => 0,
                }
            } else if dist >= 3 {
                // Far-Seat (Seats 3, 4, 5): favor range/horse/trick/global control; penalize short-range melee.
                match g {
                    12 | 14 | 28 | 24 | 13 | 7 | 25 | 29 | 16 => 8, // machao, hyy, diaochan, lusu, zgl, zhanghe, taishici, yuanshao, pangtong
                    20 | 17 | 31 => 4,
                    10 | 9 | 19 | 27 => -4, // melee attackers struggle to reach Lord from dist 3–4
                    _ => 0,
                }
            } else {
                // Mid-distance (Seats 2 & 6): mild preference for flexible reach & disruption.
                match g {
                    12 | 18 | 24 | 28 | 3 | 14 => 3,
                    _ => 0,
                }
            }
        }
        Role::Loyalist => {
            if dist == 1 {
                // Near-Lord Loyalist absorbs Rebel fire & protects Lord: favor durable shields/support.
                match g {
                    2 | 26 | 11 | 15 | 21 | 5 | 1 => 8, // guojia, huatuo, zhaoyun, wolong, daqiao, xunyu, simayi
                    17 | 22 | 31 => 4,
                    24 | 29 | 10 | 19 => -6, // fragile aggro magnets or melee-only weak as near-Lord Loyalist
                    _ => 0,
                }
            } else if dist >= 3 {
                // Far-Seat Loyalist needs global reach / hand-swing / control to impact the table.
                match g {
                    24 | 28 | 7 | 13 | 17 | 20 | 12 | 14 => 7, // lusu, diaochan, zhanghe, zgl, sunquan, zhouyu, machao, hyy
                    5 | 26 | 1 => 3,
                    9..=11 => -4,
                    _ => 0,
                }
            } else {
                match g {
                    2 | 5 | 13 | 15 | 21 | 26 => 3,
                    _ => 0,
                }
            }
        }
        Role::Renegade => {
            if dist == 1 {
                // Near-Lord Renegade wants durable low-aggro survival to avoid early focus.
                match g {
                    17 | 11 | 31 | 22 | 15 | 4 => 7, // sunquan, zhaoyun, jiaxu, luxun, wolong, zhenji
                    1 | 20 | 16 => 3,
                    24 | 29 | 10 | 19 => -6, // high-taunt/fragile picks get focused early at dist 1
                    _ => 0,
                }
            } else if dist >= 3 {
                // Far-Seat Renegade scales with control & late-game 1v1 engines.
                match g {
                    17 | 28 | 20 | 16 | 7 | 22 | 31 | 13 => 6,
                    11 | 15 | 1 => 3,
                    10 | 19 => -4,
                    _ => 0,
                }
            } else {
                match g {
                    17 | 11 | 22 | 31 | 28 => 3,
                    _ => 0,
                }
            }
        }
        Role::Lord => 0,
    }
}

/// Revealed `Lord` `General` synergy / counter-synergy modifier.
fn lord_synergy_bonus(my_role: Role, general_id: GeneralId, lord_general: GeneralId) -> i32 {
    let lord_def = general_def(lord_general);
    let cand_def = general_def(general_id);
    let mut bonus = 0i32;

    if my_role == Role::Loyalist && cand_def.kingdom == lord_def.kingdom {
        bonus += match lord_def.kingdom {
            Kingdom::Wei | Kingdom::Shu | Kingdom::Wu | Kingdom::Qun => 10,
        };
    }

    match (my_role, lord_general.0, general_id.0) {
        // Lord jie_caocao (Jianxiong): AOE / Wei masochism Loyalists thrive; LoseHp / hand-disrupt Rebels counter.
        (Role::Loyalist, 0, 2 | 5 | 29 | 1) => bonus += 5,
        (Role::Rebel, 0, 19 | 20 | 28 | 24 | 3) => bonus += 5,

        // Lord jie_liubei (Rende): burst/card-conversion Loyalists thrive; hand-disrupt Rebels counter.
        (Role::Loyalist, 8, 10 | 14 | 9 | 11 | 25) => bonus += 6,
        (Role::Rebel, 8, 3 | 24 | 18) => bonus += 5,

        // Lord jie_sunquan (Zhiheng): control/burst Rebels counter.
        (Role::Rebel, 17, 3 | 24 | 21 | 19) => bonus += 4,

        // Lord caopi (Fangzhu / Songwei): Wei retrial/masochism Loyalists thrive.
        (Role::Loyalist, 6, 1 | 2 | 5 | 4) => bonus += 5,
        (Role::Rebel, 6, 19 | 21 | 24) => bonus += 4,

        // Lord yuanshao (Luanji): masochism/healer Loyalists thrive; defensive/Jink Rebels counter.
        (Role::Loyalist, 29, 2 | 5 | 0 | 26) => bonus += 8,
        (Role::Rebel, 29, 15 | 4 | 31 | 11) => bonus += 6,

        // Lord zhangjiao (Leiji / Guidao): retrial/support Loyalists; un-jinkable burst Rebels counter.
        (Role::Loyalist, 30, 1 | 2 | 26 | 28) => bonus += 5,
        (Role::Rebel, 30, 12 | 19 | 24 | 20) => bonus += 5,
        _ => {
            if my_role == Role::Rebel
                && lord_def.skills.contains(&SkillId::Jianxiong)
                && cand_def.skills.contains(&SkillId::Kurou)
            {
                bonus += 4;
            }
        }
    }

    bonus
}

/// Pure deterministic draft score combining `Role` affinity, relative `Seat` distance to `Seat::LORD`,
/// and revealed `Lord` `General` synergy (no jitter).
pub fn draft_general_base_score(
    seat: Seat,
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
    score += seat_position_bonus(seat, my_role, general_id);
    if let Some(lord_id) = lord_general {
        score += lord_synergy_bonus(my_role, general_id, lord_id);
    }
    score
}

/// Score a candidate `GeneralId` for drafting given `seat`, `my_role`, optional revealed `lord_general`,
/// `AiPreset`, and deterministic `seed`.
pub(crate) fn draft_general_score(
    seat: Seat,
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
    let score = draft_general_base_score(seat, my_role, general_id, lord_general);

    let jitter_span: i32 = match preset {
        AiPreset::Fast => 9,
        AiPreset::Standard => 3,
        AiPreset::Master => 1,
    };
    let h = mix_seed(
        seed,
        u64::from(general_id.0) ^ ((role_col as u64) << 16) ^ ((seat.0 as u64) << 24),
    );
    let jitter = (h % (jitter_span as u64 * 2 + 1)) as i32 - jitter_span;
    score + jitter
}

/// Reusable clamped `[Loyalist, Rebel, Renegade]` initial role-prior multipliers for a revealed
/// non-`Lord` `Seat`, derived from the same seat-aware draft affinity model (for M4-4).
///
/// Each returned multiplier is normalized around `1.0` and strictly clamped to `[clamp_min, clamp_max]`.
pub fn role_prior_multipliers(
    seat: Seat,
    general_id: GeneralId,
    lord_general: Option<GeneralId>,
    clamp_min: f32,
    clamp_max: f32,
) -> [f32; 3] {
    let raw = [
        draft_general_base_score(seat, Role::Loyalist, general_id, lord_general) as f32,
        draft_general_base_score(seat, Role::Rebel, general_id, lord_general) as f32,
        draft_general_base_score(seat, Role::Renegade, general_id, lord_general) as f32,
    ];
    let mean = (raw[0] + raw[1] + raw[2]) / 3.0;
    let lo = clamp_min.min(clamp_max);
    let hi = clamp_max.max(clamp_min);
    if mean <= 1e-3 {
        return [1.0, 1.0, 1.0];
    }
    [
        (raw[0] / mean).clamp(lo, hi),
        (raw[1] / mean).clamp(lo, hi),
        (raw[2] / mean).clamp(lo, hi),
    ]
}
