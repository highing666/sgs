//! Pure `PlayerView`-only evaluation helpers: role hostility, card valuation,
//! equipment/immunity helpers, and 32-general role-affinity drafting scores.

use sgs_core::{
    CardColor, CardId, CardKind, CardView, EquipSlot, GENERAL_COUNT, GeneralId, Kingdom,
    PlayerView, Role, SEAT_COUNT, Seat, SeatPublicView, Suit, general_def,
};

use crate::AiPreset;

// Well-known GeneralIds for readability (matches `sgs_core::GENERALS`).
pub(crate) const GEN_JIE_CAOCAO: GeneralId = GeneralId(0);
pub(crate) const GEN_JIE_SIMAYI: GeneralId = GeneralId(1);
pub(crate) const GEN_JIE_GUOJIA: GeneralId = GeneralId(2);
pub(crate) const GEN_JIE_ZHENJI: GeneralId = GeneralId(4);
pub(crate) const GEN_XUNYU: GeneralId = GeneralId(5);
pub(crate) const GEN_CAOPI: GeneralId = GeneralId(6);
pub(crate) const GEN_JIE_GUANYU: GeneralId = GeneralId(9);
pub(crate) const GEN_JIE_ZHANGFEI: GeneralId = GeneralId(10);
pub(crate) const GEN_JIE_ZHAOYUN: GeneralId = GeneralId(11);
pub(crate) const GEN_ZHUGELIANG: GeneralId = GeneralId(13);
pub(crate) const GEN_JIE_HUANGYUEYING: GeneralId = GeneralId(14);
pub(crate) const GEN_WOLONG_ZHUGE: GeneralId = GeneralId(15);
pub(crate) const GEN_PANGTONG: GeneralId = GeneralId(16);
pub(crate) const GEN_JIE_GANNING: GeneralId = GeneralId(18);
pub(crate) const GEN_JIE_HUANGGAI: GeneralId = GeneralId(19);
pub(crate) const GEN_JIE_DAQIAO: GeneralId = GeneralId(21);
pub(crate) const GEN_SUNSHANGXIANG: GeneralId = GeneralId(23);
pub(crate) const GEN_HUATUO: GeneralId = GeneralId(26);
pub(crate) const GEN_JIE_LVBU: GeneralId = GeneralId(27);
pub(crate) const GEN_ZHANGJIAO: GeneralId = GeneralId(30);
pub(crate) const GEN_JIAXU: GeneralId = GeneralId(31);

/// Deterministic SplitMix64 mixer for zero-dependency tie-breaking.
#[inline]
pub(crate) fn mix_seed(seed: u64, salt: u64) -> u64 {
    let mut z = seed.wrapping_add(salt).wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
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
pub(crate) fn is_kongcheng(sv: &SeatPublicView) -> bool {
    sv.general == Some(GEN_ZHUGELIANG) && sv.hand_count == 0
}

#[inline]
pub(crate) fn is_weimu_immune(sv: &SeatPublicView, color: CardColor) -> bool {
    // Weimu is a Locked Skill: immune to Black Tricks & Delayed Tricks even when skills_sealed.
    sv.general == Some(GEN_JIAXU) && color == CardColor::Black
}

#[inline]
pub(crate) fn is_qicai_active(sv: &SeatPublicView) -> bool {
    // Qicai is a Locked Skill: Armor & Horses cannot be discarded by others.
    sv.general == Some(GEN_JIE_HUANGYUEYING)
}

#[inline]
pub(crate) fn is_masochism_general(general: Option<GeneralId>) -> bool {
    matches!(
        general,
        Some(GEN_JIE_CAOCAO | GEN_JIE_SIMAYI | GEN_JIE_GUOJIA | GEN_XUNYU | GEN_CAOPI)
    )
}

/// Whether `me` might currently have `hand_cards_banned_until_turn_end` active from Jie Guan Yu's `Yijue`.
#[inline]
pub(crate) fn hand_might_be_banned_by_yijue(view: &PlayerView, me: Seat) -> bool {
    let sv = seat_view(view, me);
    sv.skills_sealed && seat_view(view, view.active_turn_seat).general == Some(GEN_JIE_GUANYU)
}

/// Collect all cards in `me`'s `EquipmentZone` as `CardView`s.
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

/// Whether `target` has at least one card that `actor` can discard (honoring `Qicai`).
pub(crate) fn seat_has_discardable_card(actor: Seat, target: &SeatPublicView) -> bool {
    if target.hand_count > 0 || !target.judge_zone.is_empty() {
        return true;
    }
    if target.equips.weapon.is_some() {
        return true;
    }
    if actor == target.seat || !is_qicai_active(target) {
        return target.equips.armor.is_some()
            || target.equips.offensive_horse.is_some()
            || target.equips.defensive_horse.is_some();
    }
    false
}

/// Pure `PlayerView`-only hostility score for `target` from `view.my_role`'s perspective.
///
/// Positive => hostile (prefer to attack / control / deprive).
/// Negative => friendly (prefer to heal / save / feed / protect).
pub(crate) fn role_hostility(view: &PlayerView, target: Seat) -> i32 {
    let Some(me) = my_seat(view) else {
        return 0;
    };
    if target == me {
        return -150;
    }
    let tv = seat_view(view, target);
    if !tv.alive {
        return 0;
    }
    let my_role = view.my_role.unwrap_or(Role::Rebel);

    // Count remaining hidden non-Lord roles strictly from public dead-seat reveals + my_role.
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

    let target_is_lord = tv.role == Some(Role::Lord) || target == Seat::LORD;
    let lord_hp = seat_view(view, Seat::LORD).hp;

    // Known-role fast path (e.g., Finished or revealed role).
    if let Some(known_role) = tv.role {
        match (my_role, known_role) {
            (Role::Lord, Role::Loyalist) | (Role::Loyalist, Role::Lord | Role::Loyalist) => {
                return -120;
            }
            (Role::Lord | Role::Loyalist, Role::Rebel | Role::Renegade) => return 120,
            (Role::Rebel, Role::Lord) => return 145,
            (Role::Rebel, Role::Loyalist) => return 90,
            (Role::Rebel, Role::Rebel) => return -80,
            (Role::Rebel, Role::Renegade) => return 35,
            (Role::Renegade, Role::Lord) => {
                if alive_count <= 2 {
                    return 150;
                }
                if lord_hp <= 2 {
                    return -80;
                }
                return -20;
            }
            (Role::Renegade, _) => return 85,
            (Role::Lord, Role::Lord) => return -150,
        }
    }

    // Unknown alive non-Lord target: expected hostility from remaining role composition.
    let base = match my_role {
        Role::Lord => {
            if rem_loyalists == 0 {
                110
            } else {
                // Rebels + Renegade outnumber Loyalists; apply steady pressure.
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
                // Only Loyalists + Renegade left besides Lord!
                95
            } else {
                // Mildly positive so Rebels can still eliminate threats when Lord is unreachable,
                // while strongly preferring Seat::LORD whenever Lord is a legal target.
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
                // Whittle down non-Lord seats so Renegade reaches 1v1 against Lord.
                80
            }
        }
    };

    // Public tactical modifiers (no hidden info): low HP kill focus & threat level.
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

/// Value of keeping a card in hand (higher = more valuable to retain / draw / take).
pub(crate) fn card_keep_value(view: &PlayerView, card: CardView) -> i32 {
    let me = my_seat(view);
    let my_sv = me.map(|s| seat_view(view, s));
    let wounded = my_sv.is_some_and(|s| s.hp < s.max_hp);
    let low_hp = my_sv.is_some_and(|s| s.hp <= 2);

    let jink_count = view
        .my_hand
        .iter()
        .filter(|c| c.kind == CardKind::Jink)
        .count();
    let slash_count = view.my_hand.iter().filter(|c| c.kind.is_slash()).count();

    let mut val = match card.kind {
        CardKind::Peach => {
            if low_hp {
                130
            } else if wounded {
                115
            } else {
                100
            }
        }
        CardKind::Nullification => 88,
        CardKind::ExNihilo => 86,
        CardKind::Jink => {
            if jink_count <= 2 {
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
            if low_hp {
                76
            } else if slash_count >= 1 {
                64
            } else {
                54
            }
        }
        CardKind::Duel => 62,
        CardKind::SavageAssault | CardKind::ArcheryAttack => 58,
        CardKind::FireAttack => 54,
        CardKind::FireSlash | CardKind::ThunderSlash => {
            if slash_count <= 2 {
                52
            } else {
                34
            }
        }
        CardKind::Slash => {
            if slash_count <= 1 {
                46
            } else {
                28
            }
        }
        CardKind::AmazingGrace => 50,
        CardKind::PeachGarden => {
            if wounded {
                60
            } else {
                36
            }
        }
        CardKind::IronChain => 42,
        CardKind::Collateral => 38,
        CardKind::Lightning => 14,
        // Equipment value depends heavily on whether our slot is empty
        kind => {
            let slot = kind.equip_slot();
            let slot_empty = match (my_sv, slot) {
                (Some(sv), Some(EquipSlot::Weapon)) => sv.equips.weapon.is_none(),
                (Some(sv), Some(EquipSlot::Armor)) => sv.equips.armor.is_none(),
                (Some(sv), Some(EquipSlot::OffensiveHorse)) => sv.equips.offensive_horse.is_none(),
                (Some(sv), Some(EquipSlot::DefensiveHorse)) => sv.equips.defensive_horse.is_none(),
                _ => false,
            };
            let base = equip_quality(kind);
            if slot_empty { base + 22 } else { 18 }
        }
    };

    // General-specific synergy bonuses (strictly from public general + card suit/color).
    if let Some(sv) = my_sv
        && !sv.skills_sealed
    {
        match sv.general {
            Some(GEN_JIE_ZHENJI) if card.color == CardColor::Black => val += 22,
            Some(GEN_HUATUO) if card.color == CardColor::Red => val += 28,
            Some(GEN_WOLONG_ZHUGE) if card.color == CardColor::Black => val += 24,
            Some(GEN_WOLONG_ZHUGE) if card.color == CardColor::Red => val += 10,
            Some(GEN_JIE_GUANYU) if card.color == CardColor::Red => val += 14,
            Some(GEN_JIE_GANNING) if card.color == CardColor::Black => val += 12,
            Some(GEN_PANGTONG) if card.suit == Suit::Club => val += 12,
            Some(GEN_JIE_DAQIAO) if card.suit == Suit::Diamond => val += 14,
            Some(GEN_JIE_ZHAOYUN) if card.kind.is_slash() || card.kind == CardKind::Jink => {
                val += 14;
            }
            Some(GEN_JIE_SIMAYI | GEN_ZHANGJIAO) if card.color == CardColor::Black => val += 8,
            Some(GEN_JIE_ZHANGFEI) if card.kind.is_slash() => val += 18,
            _ => {}
        }
    }

    val
}

#[inline]
pub(crate) fn card_id_keep_value(view: &PlayerView, id: CardId) -> i32 {
    card_keep_value(view, CardView::from_card_id(id))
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

/// Score a candidate `GeneralId` for drafting given `my_role`, optional revealed `lord_general`,
/// `AiPreset`, and deterministic `seed`.
pub(crate) fn draft_general_score(
    my_role: Role,
    general_id: GeneralId,
    lord_general: Option<GeneralId>,
    preset: AiPreset,
    seed: u64,
) -> i32 {
    let idx = general_id.index().min(GENERAL_COUNT - 1);
    let role_col = match my_role {
        Role::Lord => 0,
        Role::Loyalist => 1,
        Role::Rebel => 2,
        Role::Renegade => 3,
    };
    let mut score = GENERAL_ROLE_SCORES[idx][role_col];

    // Synergy with revealed Lord general for Loyalists (faction Lord skills) & Rebels (counter-picks).
    if let Some(lord_id) = lord_general {
        let lord_def = general_def(lord_id);
        let cand_def = general_def(general_id);
        if my_role == Role::Loyalist && cand_def.kingdom == lord_def.kingdom {
            // Same-kingdom Loyalist fuels Hujia / Songwei / Jijiang / Jiuyuan / Huangtian.
            score += match lord_def.kingdom {
                Kingdom::Wei | Kingdom::Shu | Kingdom::Wu | Kingdom::Qun => 10,
            };
        }
        if my_role == Role::Rebel && lord_id == GEN_JIE_CAOCAO && general_id == GEN_JIE_HUANGGAI {
            score += 4;
        }
    }

    // Small deterministic tie-break/jitter (larger in Fast preset, crisp in Standard/Master).
    let jitter_span: i32 = match preset {
        AiPreset::Fast => 9,
        AiPreset::Standard => 3,
        AiPreset::Master => 1,
    };
    let h = mix_seed(seed, u64::from(general_id.0) ^ ((role_col as u64) << 16));
    let jitter = (h % (jitter_span as u64 * 2 + 1)) as i32 - jitter_span;
    score + jitter
}
