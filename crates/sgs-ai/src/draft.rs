//! Seat-position-aware, role-aware, and revealed-`Lord`-synergy `Drafting` scoring
//! across all 32 `General`s (spec 03 §6), plus reusable clamped role-prior multipliers for M4-4.

use sgs_core::{GeneralId, Kingdom, Role, SEAT_COUNT, Seat, SkillId, general_def};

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

/// Static 32-`General` base role-affinity lookup keyed by `sgs_core::general_def(id).code`:
/// `[Lord, Loyalist, Rebel, Renegade]`.
fn base_role_scores(code: &str) -> [i32; 4] {
    match code {
        // Wei (8)
        "jie_caocao" => [92, 72, 66, 86],
        "jie_simayi" => [70, 82, 78, 84],
        "jie_guojia" => [72, 88, 80, 78],
        "jie_zhangliao" => [68, 76, 86, 90],
        "jie_zhenji" => [72, 74, 76, 76],
        "xunyu" => [70, 86, 84, 86],
        "caopi" => [84, 72, 70, 78],
        "zhanghe" => [66, 76, 80, 88],
        // Shu (9)
        "jie_liubei" => [88, 76, 74, 72],
        "jie_guanyu" => [68, 76, 84, 86],
        "jie_zhangfei" => [62, 68, 83, 68],
        "jie_zhaoyun" => [72, 82, 76, 82],
        "jie_machao" => [64, 72, 84, 86],
        "zhugeliang" => [70, 84, 78, 76],
        "jie_huangyueying" => [70, 76, 88, 80],
        "wolong_zhuge" => [72, 84, 76, 76],
        "pangtong" => [70, 76, 82, 84],
        // Wu (9)
        "jie_sunquan" => [98, 90, 92, 96],
        "jie_ganning" => [68, 76, 84, 88],
        "jie_huanggai" => [64, 72, 90, 72],
        "jie_zhouyu" => [72, 78, 86, 92],
        "jie_daqiao" => [68, 82, 80, 82],
        "jie_luxun" => [72, 78, 78, 78],
        "sunshangxiang" => [70, 76, 84, 84],
        "lusu" => [66, 84, 92, 74],
        "taishici" => [64, 72, 84, 80],
        // Qun (6)
        "huatuo" => [72, 88, 84, 82],
        "jie_lvbu" => [68, 76, 84, 88],
        "jie_diaochan" => [70, 78, 88, 94],
        "yuanshao" => [82, 70, 82, 68],
        "zhangjiao" => [84, 74, 74, 76],
        "jiaxu" => [72, 78, 84, 92],
        _ => [70, 75, 75, 75],
    }
}

/// Seat-position modifier based on relative distance from `Seat::LORD`, `my_role`, and `general_id`.
fn seat_position_bonus(seat: Seat, my_role: Role, general_id: GeneralId) -> i32 {
    if my_role == Role::Lord || seat == Seat::LORD {
        return 0;
    }
    let dist = seat_distance_to_lord(seat);
    let key = general_def(general_id).code;

    match my_role {
        Role::Rebel => {
            if dist == 1 {
                // Near-Lord (Seats 1 & 7): favor immediate dist-1 melee burst & hand/judge pressure.
                match key {
                    "jie_zhangfei" => 10,
                    "jie_huanggai" | "jie_lvbu" | "jie_guanyu" | "jie_ganning"
                    | "jie_zhangliao" | "jie_daqiao" => 8,
                    "taishici" | "jie_zhouyu" | "lusu" => 4,
                    "jie_machao" | "zhugeliang" | "zhanghe" => -3,
                    _ => 0,
                }
            } else if dist >= 3 {
                // Far-Seat (Seats 3, 4, 5): favor range/horse/trick/global control; penalize short-range melee.
                match key {
                    "jie_machao" | "jie_huangyueying" | "jie_diaochan" | "lusu" | "zhugeliang"
                    | "zhanghe" | "taishici" | "yuanshao" | "pangtong" => 8,
                    "jie_zhouyu" | "jie_sunquan" | "jiaxu" => 4,
                    "jie_zhangfei" | "jie_guanyu" | "jie_huanggai" | "jie_lvbu" => -4,
                    _ => 0,
                }
            } else {
                // Mid-distance (Seats 2 & 6): mild preference for flexible reach & disruption.
                match key {
                    "jie_machao" | "jie_ganning" | "lusu" | "jie_diaochan" | "jie_zhangliao"
                    | "jie_huangyueying" => 3,
                    _ => 0,
                }
            }
        }
        Role::Loyalist => {
            if dist == 1 {
                // Near-Lord Loyalist absorbs Rebel fire & protects Lord: favor durable shields/support.
                match key {
                    "jie_guojia" | "huatuo" | "jie_zhaoyun" | "wolong_zhuge" | "jie_daqiao"
                    | "xunyu" | "jie_simayi" => 8,
                    "jie_sunquan" | "jie_luxun" | "jiaxu" => 4,
                    "lusu" | "yuanshao" | "jie_zhangfei" | "jie_huanggai" => -6,
                    _ => 0,
                }
            } else if dist >= 3 {
                // Far-Seat Loyalist needs global reach / hand-swing / control to impact the table.
                match key {
                    "lusu" | "jie_diaochan" | "zhanghe" | "zhugeliang" | "jie_sunquan"
                    | "jie_zhouyu" | "jie_machao" | "jie_huangyueying" => 7,
                    "xunyu" | "huatuo" | "jie_simayi" => 3,
                    "jie_guanyu" | "jie_zhangfei" | "jie_zhaoyun" => -4,
                    _ => 0,
                }
            } else {
                match key {
                    "jie_guojia" | "xunyu" | "zhugeliang" | "wolong_zhuge" | "jie_daqiao"
                    | "huatuo" => 3,
                    _ => 0,
                }
            }
        }
        Role::Renegade => {
            if dist == 1 {
                // Near-Lord Renegade wants durable 4-HP / strong 1v1 engines that survive early focus.
                match key {
                    "jie_sunquan" | "jie_zhangliao" | "jiaxu" | "jie_lvbu" | "jie_caocao"
                    | "jie_zhaoyun" => 6,
                    "jie_zhouyu" | "jie_diaochan" | "jie_ganning" | "jie_simayi" => 3,
                    "lusu" | "yuanshao" | "jie_zhangfei" | "jie_huanggai" => -6,
                    _ => 0,
                }
            } else if dist >= 3 {
                // Far-Seat Renegade scales with control & late-game 1v1 carry engines.
                match key {
                    "jie_sunquan" | "jie_diaochan" | "jie_zhouyu" | "jie_zhangliao" | "zhanghe"
                    | "jie_machao" | "jiaxu" | "jie_ganning" => 6,
                    "jie_lvbu" | "xunyu" | "pangtong" | "jie_guanyu" => 3,
                    "jie_zhangfei" | "jie_huanggai" => -4,
                    _ => 0,
                }
            } else {
                match key {
                    "jie_sunquan" | "jie_diaochan" | "jie_zhouyu" | "jiaxu" | "jie_zhangliao" => 3,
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

    match (my_role, lord_def.code, cand_def.code) {
        // Lord jie_caocao (Jianxiong): AOE / Wei masochism Loyalists thrive; LoseHp / hand-disrupt Rebels counter.
        (Role::Loyalist, "jie_caocao", "jie_guojia" | "xunyu" | "yuanshao" | "jie_simayi") => {
            bonus += 5
        }
        (
            Role::Rebel,
            "jie_caocao",
            "jie_huanggai" | "jie_zhouyu" | "jie_diaochan" | "lusu" | "jie_zhangliao",
        ) => bonus += 5,

        // Lord jie_liubei (Rende): burst/card-conversion Loyalists thrive; hand-disrupt Rebels counter.
        (
            Role::Loyalist,
            "jie_liubei",
            "jie_zhangfei" | "jie_huangyueying" | "jie_guanyu" | "jie_zhaoyun" | "taishici",
        ) => bonus += 6,
        (Role::Rebel, "jie_liubei", "jie_zhangliao" | "lusu" | "jie_ganning") => bonus += 5,

        // Lord jie_sunquan (Zhiheng): control/burst Rebels counter.
        (Role::Rebel, "jie_sunquan", "jie_zhangliao" | "lusu" | "jie_daqiao" | "jie_huanggai") => {
            bonus += 4
        }

        // Lord caopi (Fangzhu / Songwei): Wei retrial/masochism Loyalists thrive.
        (Role::Loyalist, "caopi", "jie_simayi" | "jie_guojia" | "xunyu" | "jie_zhenji") => {
            bonus += 5
        }
        (Role::Rebel, "caopi", "jie_huanggai" | "jie_daqiao" | "lusu") => bonus += 4,

        // Lord yuanshao (Luanji): masochism/healer Loyalists thrive; defensive/Jink Rebels counter.
        (Role::Loyalist, "yuanshao", "jie_guojia" | "xunyu" | "jie_caocao" | "huatuo") => {
            bonus += 8
        }
        (Role::Rebel, "yuanshao", "wolong_zhuge" | "jie_zhenji" | "jiaxu" | "jie_zhaoyun") => {
            bonus += 6
        }

        // Lord zhangjiao (Leiji / Guidao): retrial/support Loyalists; un-jinkable burst Rebels counter.
        (Role::Loyalist, "zhangjiao", "jie_simayi" | "jie_guojia" | "huatuo" | "jie_diaochan") => {
            bonus += 5
        }
        (Role::Rebel, "zhangjiao", "jie_machao" | "jie_huanggai" | "lusu" | "jie_zhouyu") => {
            bonus += 5
        }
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
    let role_col = match my_role {
        Role::Lord => 0,
        Role::Loyalist => 1,
        Role::Rebel => 2,
        Role::Renegade => 3,
    };
    let mut score = base_role_scores(general_def(general_id).code)[role_col];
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
