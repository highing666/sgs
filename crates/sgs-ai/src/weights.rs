//! Serializable `EvalWeights` concentrating all static evaluation, 32-`General` archetype,
//! `Renegade` two-phase control, and Bayesian belief hyperparameters (ADR-0006, spec 03 §2–§4).

use serde::{Deserialize, Serialize};

/// Single serializable hyperparameter container for static evaluation, 32-`General` archetypes,
/// continuous two-phase `Renegade` control, and 105-dim Bayesian belief / `Hand` negative evidence.
///
/// Uses `#[serde(default)]` so M5 offline JSON configs can override individual weights while
/// inheriting compiled defaults for all remaining fields.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EvalWeights {
    // --- 1. Concave effective HP curve (7 base dimensions: dim 1) ---
    /// Effective HP value table indexed by clamped `hp` in `0..=5`.
    /// Encodes the steep `hp == 1` danger cliff, `hp == 2` risk zone, and `hp >= 3` concavity.
    pub hp_curve: [f32; 6],
    /// Marginal value per HP point above 5 (e.g. rare high-max-HP states).
    pub hp_extra_above_5: f32,
    /// Small bonus per point of missing HP capacity (`max_hp - hp`) representing healing headroom.
    pub max_hp_headroom_bonus: f32,

    // --- 2. Hand quality & overflow discount (dim 2) ---
    /// Multiplier applied to summed card quality scores in `Hand`.
    pub hand_card_scale: f32,
    /// Discount multiplier applied to countable cards exceeding `max_hand_size` (default `0.5`).
    /// Exempt cards (such as 【洛神】 via `SimWorld::is_exempt_from_hand_limit`) always keep `1.0`.
    pub hand_overflow_discount: f32,
    /// Penalty while `Hand Ban` is active (`hand_cards_banned`).
    pub hand_ban_penalty: f32,

    // --- 3. Equipment Zone synergy (dim 3) ---
    /// Weight multiplier for equipped `Weapon`.
    pub equip_weapon_weight: f32,
    /// Weight multiplier for equipped `Armor`.
    pub equip_armor_weight: f32,
    /// Value of an equipped `-1` (`OffensiveHorse`).
    pub equip_off_horse_weight: f32,
    /// Value of an equipped `+1` (`DefensiveHorse`).
    pub equip_def_horse_weight: f32,
    /// Extra synergy bonus for 【诸葛连弩】 on burst/multi-Slash generals.
    pub equip_crossbow_bonus: f32,
    /// Penalty on 【藤甲】 when enemies pose an active fire threat.
    pub equip_vine_fire_risk_penalty: f32,

    // --- 4. Judge Zone & Retrial mitigation (dim 4) ---
    /// Base penalty for 【乐不思蜀】 in `Judge Zone`.
    pub judge_indulgence_penalty: f32,
    /// Additional 【乐不思蜀】 penalty scaled by the affected `Player`'s hand/offense potential.
    pub judge_indulgence_strength_scale: f32,
    /// Base penalty for 【兵粮寸断】 in `Judge Zone`.
    pub judge_shortage_penalty: f32,
    /// Base penalty for 【闪电】 in `Judge Zone` (scaled by low-HP vulnerability).
    pub judge_lightning_penalty: f32,
    /// Multiplier applied to `Judge Zone` penalties when an allied `Retrial` `General` is alive
    /// (default `0.5` = halved).
    pub judge_retrial_mitigation: f32,
    /// Extra penalty on 【闪电】 when an enemy `Retrial` `General` is alive.
    pub judge_lightning_enemy_retrial_penalty: f32,

    // --- 5 & 6. Turned Over, Chained elemental threat, Seal & Drunk (dims 5–6) ---
    /// Heavy full-turn penalty when `Turned Over`.
    pub turned_over_penalty: f32,
    /// Penalty when `Chained` while elemental threats (Fire/Thunder/【火攻】) exist on board.
    pub chained_elemental_penalty: f32,
    /// Temporary penalty when non-locked `General` skills are sealed (`Skill Seal`).
    pub skills_sealed_penalty: f32,
    /// Immediate burst bonus while `drunk` is active.
    pub drunk_bonus: f32,

    // --- 7. Distance / attack range & Seat Order initiative (dim 7) ---
    /// Bonus per reachable hostile `Seat` inside attack range (plus distance-1 bonus).
    pub attack_range_reach_bonus: f32,
    /// Turn-order initiative bonus relative to `active_turn_seat` along `Seat Order`.
    pub seat_initiative_bonus: f32,

    // --- 32-General 6-Archetype modifiers ---
    /// Archetype 1 (Masochism Core): convertible masochism potential per HP above 1 (`hp >= 2`).
    pub masochism_healthy_bonus: f32,
    /// Archetype 1 (Masochism Core): steep extra cliff penalty when `hp == 1`.
    pub masochism_hp1_cliff_penalty: f32,
    /// Archetype 1: hand/ally synergy for 界郭嘉 / 荀彧 when healthy.
    pub masochism_hand_synergy: f32,
    /// Archetype 1: per un-turned-over enemy core bonus for 曹丕【放逐】.
    pub caopi_unflipped_enemy_bonus: f32,

    /// Archetype 2 (Draw/Control Engine): base active engine bonus.
    pub draw_engine_base_bonus: f32,
    /// Archetype 2: per-card 【制衡】 refresh premium for 界孙权.
    pub zhiheng_hand_refresh_bonus: f32,
    /// Archetype 2: 【空城】 defense bonus when 标诸葛亮 holds 0 cards.
    pub kongcheng_empty_hand_bonus: f32,
    /// Archetype 2: value per card stored in 界陆逊 `Special Pile`【谦逊】.
    pub qianxun_pile_card_value: f32,
    /// Archetype 2: bonus per non-delayed trick card in 界黄月英's `Hand`.
    pub jizhi_trick_hand_bonus: f32,
    /// Archetype 2: bonus per black card in 界甄姬's `Hand` for 【倾国】.
    pub qingguo_black_card_bonus: f32,

    /// Archetype 3 (Burst Weapon Core): multiplier for weapon value (default `2.0`).
    pub burst_weapon_multiplier: f32,
    /// Archetype 3 (Burst Weapon Core): multiplier for attack-range reachability (default `2.0`).
    pub burst_range_multiplier: f32,
    /// Archetype 3: bonus per `paoxiao_pending_bonus` stack on 界张飞.
    pub paoxiao_pending_bonus_weight: f32,
    /// Archetype 3: bonus per `zhaxiang_slash_bonus` stack on 界黄盖.
    pub zhaxiang_slash_bonus_weight: f32,
    /// Archetype 3: 【苦肉】 burst potential per HP above 1 (`hp >= 2`) on 界黄盖.
    pub kurou_healthy_bonus: f32,
    /// Archetype 3: 【乱击】 clearing potential scale for 袁绍.
    pub luanji_hand_scale: f32,

    /// Archetype 4 (Disruption / Card-Advantage Core): base disruption value.
    pub disruption_base_bonus: f32,
    /// Archetype 4: 【缔盟】 hand-difference leverage weight for 鲁肃.
    pub dimeng_hand_diff_weight: f32,
    /// Archetype 4: suit-resource conversion value (大乔 Diamond / 甘宁 Black / 庞统 Club).
    pub suit_resource_card_bonus: f32,
    /// Archetype 4: 【鬼道】/【鬼才】 active retrial leverage bonus.
    pub guidao_retrial_bonus: f32,

    /// Archetype 5 (Team Sustain / Defense Core): base sustain/defense bonus.
    pub sustain_base_bonus: f32,
    /// Archetype 5: 【枭姬】 extra draw premium per equipped item on 标孙尚香.
    pub xiaoji_equip_bonus: f32,
    /// Archetype 5: 【八阵】 virtual armor bonus when 卧龙诸葛亮 has an empty armor slot.
    pub bazhen_no_armor_bonus: f32,
    /// Archetype 5: 【急救】/【青囊】 red-card sustain bonus for 标华佗.
    pub huatuo_red_wounded_bonus: f32,
    /// Archetype 5: 【帷幕】 black-trick immunity bonus for 贾诩.
    pub weimu_immunity_bonus: f32,

    /// Archetype 6 (Unused `Limited Skill` Residual): 庞统【涅槃】 (~+2.5 effective survival).
    pub limited_niepan_residual: f32,
    /// Archetype 6: 贾诩【乱武】 residual value per alive enemy (capped).
    pub limited_luanwu_residual_per_enemy: f32,
    /// Archetype 6: 界甘宁【奋威】 residual value per alive enemy/ally density unit.
    pub limited_fenwei_residual_per_enemy: f32,

    // --- Faction aggregation & sigmoid normalization ---
    /// Extra survival weight on `Seat::LORD`'s HP safety inside `LordTeam` strength.
    pub lord_survival_weight: f32,
    /// Sigmoid temperature mapping `LordTeam` vs `Rebel` strength delta into `[0.0, 1.0]`.
    pub faction_sigmoid_scale: f32,
    /// Continuous three-`Faction` counterbalancing weight for `Renegade` strength inside
    /// `FactionValues.rebel` when `LordTeam` outweighs `Rebel`s with `Loyalist`s alive and
    /// `Lord` not near death.
    pub rebel_renegade_counter_weight: f32,

    // --- Continuous two-phase Renegade control ---
    /// Phase A asymmetric steep penalty when `Rebel`s live and `Lord` `hp <= 2`.
    pub renegade_lord_danger_penalty: f32,
    /// Phase A extra cliff penalty when `Rebel`s live and `Lord` `hp <= 1`.
    pub renegade_lord_hp1_extra_penalty: f32,
    /// Phase A balance weight `lambda_bal` multiplying `|S_LordTeam - S_Rebel|`.
    pub renegade_balance_lambda: f32,
    /// Phase A reward weight for `Renegade`'s own sustain/defense/unused `Limited Skill`.
    pub renegade_self_sustain_weight: f32,
    /// Phase A mild penalty for early wounds / high exposure while many players live.
    pub renegade_early_aggro_penalty: f32,
    /// Phase A sigmoid scaling factor.
    pub renegade_phase_a_scale: f32,
    /// Phase B (1v1 / endgame) sigmoid scaling factor.
    pub renegade_phase_b_scale: f32,
    /// Phase B extra drag per surviving `Loyalist` before the pure 1v1 against `Lord`.
    pub renegade_phase_b_loyalist_drag: f32,

    // --- 105-dim Bayesian belief & Hand negative-evidence hyperparameters (shared with M4-4) ---
    /// Inverse-planning Softmax temperature `beta`.
    pub inverse_planning_beta: f32,
    /// Anti-deception smoothing floor `epsilon` (recommended `[0.08, 0.15]`, default `0.10`).
    pub anti_deception_epsilon: f32,
    /// Maximum absolute per-event log-likelihood update step (default `1.5`).
    pub max_log_likelihood_step: f32,
    /// Minimum per-`Seat` initial role-prior multiplier clamp (`0.7`).
    pub prior_clamp_min: f32,
    /// Maximum per-`Seat` initial role-prior multiplier clamp (`1.5`).
    pub prior_clamp_max: f32,
    /// Negative-evidence decay multiplier after missing 【闪】 (`0.15`).
    pub neg_decay_jink: f32,
    /// Negative-evidence decay multiplier after missing 【桃】 (`0.05`).
    pub neg_decay_peach: f32,
    /// Negative-evidence decay multiplier after missing 【无懈可击】 (`0.25`).
    pub neg_decay_nullify: f32,
    /// Negative-evidence decay multiplier after an empty `Play` `Phase` (`0.40`).
    pub neg_decay_offense: f32,
    /// Negative-evidence decay multiplier after missing a color-restricted response (`0.35`).
    pub neg_decay_color: f32,
    /// Negative-evidence decay multiplier after losing/missing a high-rank check (`0.45`).
    pub neg_decay_high_point: f32,
    /// Lower floor for soft negative-evidence multipliers (`0.05`).
    pub neg_evidence_floor: f32,
}

impl Default for EvalWeights {
    fn default() -> Self {
        Self {
            // Concave HP curve: delta(1->2)=1.55 > delta(2->3)=1.30 > delta(3->4)=0.95 > delta(4->5)=0.70
            hp_curve: [0.0, 1.15, 2.70, 4.00, 4.95, 5.65],
            hp_extra_above_5: 0.55,
            max_hp_headroom_bonus: 0.14,

            hand_card_scale: 0.72,
            hand_overflow_discount: 0.50,
            hand_ban_penalty: 1.40,

            equip_weapon_weight: 0.55,
            equip_armor_weight: 0.95,
            equip_off_horse_weight: 0.75,
            equip_def_horse_weight: 0.90,
            equip_crossbow_bonus: 0.55,
            equip_vine_fire_risk_penalty: 0.85,

            judge_indulgence_penalty: 2.02,
            judge_indulgence_strength_scale: 0.20,
            judge_shortage_penalty: 1.15,
            judge_lightning_penalty: 0.65,
            judge_retrial_mitigation: 0.50,
            judge_lightning_enemy_retrial_penalty: 0.70,

            turned_over_penalty: 2.60,
            chained_elemental_penalty: 0.95,
            skills_sealed_penalty: 0.55,
            drunk_bonus: 0.60,

            attack_range_reach_bonus: 0.16,
            seat_initiative_bonus: 0.45,

            masochism_healthy_bonus: 0.65,
            masochism_hp1_cliff_penalty: 0.85,
            masochism_hand_synergy: 0.30,
            caopi_unflipped_enemy_bonus: 0.25,

            draw_engine_base_bonus: 0.65,
            zhiheng_hand_refresh_bonus: 0.16,
            kongcheng_empty_hand_bonus: 1.15,
            qianxun_pile_card_value: 0.55,
            jizhi_trick_hand_bonus: 0.35,
            qingguo_black_card_bonus: 0.22,

            burst_weapon_multiplier: 2.00,
            burst_range_multiplier: 2.00,
            paoxiao_pending_bonus_weight: 0.75,
            zhaxiang_slash_bonus_weight: 0.55,
            kurou_healthy_bonus: 0.60,
            luanji_hand_scale: 0.18,

            disruption_base_bonus: 0.55,
            dimeng_hand_diff_weight: 0.24,
            suit_resource_card_bonus: 0.20,
            guidao_retrial_bonus: 0.50,

            sustain_base_bonus: 0.50,
            xiaoji_equip_bonus: 0.55,
            bazhen_no_armor_bonus: 0.85,
            huatuo_red_wounded_bonus: 0.28,
            weimu_immunity_bonus: 0.65,

            limited_niepan_residual: 2.50,
            limited_luanwu_residual_per_enemy: 0.45,
            limited_fenwei_residual_per_enemy: 0.38,

            lord_survival_weight: 1.00,
            faction_sigmoid_scale: 0.14,
            rebel_renegade_counter_weight: 0.22,

            renegade_lord_danger_penalty: 3.60,
            renegade_lord_hp1_extra_penalty: 4.80,
            renegade_balance_lambda: 0.36,
            renegade_self_sustain_weight: 0.64,
            renegade_early_aggro_penalty: 0.70,
            renegade_phase_a_scale: 0.18,
            renegade_phase_b_scale: 0.22,
            renegade_phase_b_loyalist_drag: 0.38,

            inverse_planning_beta: 1.32,
            anti_deception_epsilon: 0.095,
            max_log_likelihood_step: 1.55,
            prior_clamp_min: 0.70,
            prior_clamp_max: 1.50,
            neg_decay_jink: 0.15,
            neg_decay_peach: 0.05,
            neg_decay_nullify: 0.25,
            neg_decay_offense: 0.40,
            neg_decay_color: 0.35,
            neg_decay_high_point: 0.45,
            neg_evidence_floor: 0.05,
        }
    }
}
