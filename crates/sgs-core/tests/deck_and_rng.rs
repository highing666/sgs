use sgs_core::{
    CARD_COUNT, CardCategory, CardColor, CardId, CardKind, CardSet, DECK_CARDS, GENERAL_COUNT,
    GENERALS, GameRng, Kingdom, Rank, Suit, card_def,
};

#[test]
fn deck_has_exact_160_ol_classic_junzheng_cards_and_poker_distributions() {
    assert_eq!(CARD_COUNT, 160);
    assert_eq!(DECK_CARDS.len(), 160);

    // Check Standard 104 = 2 complete 52-card poker decks
    // Check EX = 4 specific cards
    // Check Junzheng 52 = 1 complete 52-card poker deck
    let mut std_poker = [[0u8; 13]; 4];
    let mut jz_poker = [[0u8; 13]; 4];
    let mut std_count = 0usize;
    let mut ex_count = 0usize;
    let mut jz_count = 0usize;

    let mut basic_count = 0usize;
    let mut trick_count = 0usize;
    let mut equip_count = 0usize;

    let mut kind_counts = std::collections::BTreeMap::new();

    for (idx, def) in DECK_CARDS.iter().enumerate() {
        assert_eq!(def.id, CardId(idx as u8));
        assert_eq!(card_def(def.id), def);

        let suit_idx = match def.suit {
            Suit::Spade => 0,
            Suit::Heart => 1,
            Suit::Club => 2,
            Suit::Diamond => 3,
        };
        let rank_idx = (def.rank.value() - 1) as usize;
        assert!(rank_idx < 13);

        match def.set {
            CardSet::Standard => {
                std_count += 1;
                std_poker[suit_idx][rank_idx] += 1;
            }
            CardSet::Ex => {
                ex_count += 1;
            }
            CardSet::Junzheng => {
                jz_count += 1;
                jz_poker[suit_idx][rank_idx] += 1;
            }
        }

        match def.kind.category() {
            CardCategory::Basic => basic_count += 1,
            CardCategory::Trick | CardCategory::DelayedTrick => trick_count += 1,
            CardCategory::Equipment => equip_count += 1,
        }

        *kind_counts.entry(def.kind).or_insert(0usize) += 1;
    }

    assert_eq!(std_count, 104);
    assert_eq!(ex_count, 4);
    assert_eq!(jz_count, 52);

    for suit in 0..4 {
        for rank in 0..13 {
            assert_eq!(
                std_poker[suit][rank],
                2,
                "Standard 104 must contain 2 of suit={suit} rank={}",
                rank + 1
            );
            assert_eq!(
                jz_poker[suit][rank],
                1,
                "Junzheng 52 must contain 1 of suit={suit} rank={}",
                rank + 1
            );
        }
    }

    // Category totals: Basic 85 + Tricks 50 + Equip 25 = 160
    assert_eq!(basic_count, 85);
    assert_eq!(trick_count, 50);
    assert_eq!(equip_count, 25);

    // Exact per-kind totals from OL Classic Junzheng spec
    assert_eq!(kind_counts[&CardKind::Slash], 30);
    assert_eq!(kind_counts[&CardKind::FireSlash], 5);
    assert_eq!(kind_counts[&CardKind::ThunderSlash], 9);
    assert_eq!(kind_counts[&CardKind::Jink], 24);
    assert_eq!(kind_counts[&CardKind::Peach], 12);
    assert_eq!(kind_counts[&CardKind::Alcohol], 5);

    assert_eq!(kind_counts[&CardKind::Snatch], 5);
    assert_eq!(kind_counts[&CardKind::Dismantlement], 6);
    assert_eq!(kind_counts[&CardKind::ExNihilo], 4);
    assert_eq!(kind_counts[&CardKind::Duel], 3);
    assert_eq!(kind_counts[&CardKind::Collateral], 2);
    assert_eq!(kind_counts[&CardKind::SavageAssault], 3);
    assert_eq!(kind_counts[&CardKind::ArcheryAttack], 1);
    assert_eq!(kind_counts[&CardKind::PeachGarden], 1);
    assert_eq!(kind_counts[&CardKind::AmazingGrace], 2);
    assert_eq!(kind_counts[&CardKind::Nullification], 7);
    assert_eq!(kind_counts[&CardKind::FireAttack], 3);
    assert_eq!(kind_counts[&CardKind::IronChain], 6);
    assert_eq!(kind_counts[&CardKind::Indulgence], 3);
    assert_eq!(kind_counts[&CardKind::SupplyShortage], 2);
    assert_eq!(kind_counts[&CardKind::Lightning], 2);

    assert_eq!(kind_counts[&CardKind::ZhugeCrossbow], 2);
    assert_eq!(kind_counts[&CardKind::DoubleSwords], 1);
    assert_eq!(kind_counts[&CardKind::QinggangSword], 1);
    assert_eq!(kind_counts[&CardKind::Blade], 1);
    assert_eq!(kind_counts[&CardKind::Spear], 1);
    assert_eq!(kind_counts[&CardKind::Axe], 1);
    assert_eq!(kind_counts[&CardKind::Halberd], 1);
    assert_eq!(kind_counts[&CardKind::KylinBow], 1);
    assert_eq!(kind_counts[&CardKind::IceSword], 1);
    assert_eq!(kind_counts[&CardKind::GudingBlade], 1);
    assert_eq!(kind_counts[&CardKind::Fan], 1);
    assert_eq!(kind_counts[&CardKind::EightDiagram], 2);
    assert_eq!(kind_counts[&CardKind::RenwangShield], 1);
    assert_eq!(kind_counts[&CardKind::VineArmor], 2);
    assert_eq!(kind_counts[&CardKind::SilverLion], 1);
    assert_eq!(kind_counts[&CardKind::Chitu], 1);
    assert_eq!(kind_counts[&CardKind::Dayuan], 1);
    assert_eq!(kind_counts[&CardKind::Zixing], 1);
    assert_eq!(kind_counts[&CardKind::Jueying], 1);
    assert_eq!(kind_counts[&CardKind::Dilu], 1);
    assert_eq!(kind_counts[&CardKind::Zhuahuangfeidian], 1);
    assert_eq!(kind_counts[&CardKind::Hualiu], 1);

    // Check exact EX 4 cards
    let ex_cards: Vec<_> = DECK_CARDS
        .iter()
        .filter(|c| c.set == CardSet::Ex)
        .map(|c| (c.kind, c.suit, c.rank))
        .collect();
    assert_eq!(
        ex_cards,
        vec![
            (CardKind::IceSword, Suit::Spade, Rank::TWO),
            (CardKind::RenwangShield, Suit::Club, Rank::TWO),
            (CardKind::Lightning, Suit::Heart, Rank::QUEEN),
            (CardKind::Nullification, Suit::Diamond, Rank::QUEEN),
        ]
    );

    assert_eq!(Suit::Spade.color(), CardColor::Black);
    assert_eq!(Suit::Club.color(), CardColor::Black);
    assert_eq!(Suit::Heart.color(), CardColor::Red);
    assert_eq!(Suit::Diamond.color(), CardColor::Red);
}

#[test]
fn generals_table_has_32_generals_with_6_lords_and_kingdom_split() {
    assert_eq!(GENERAL_COUNT, 32);
    assert_eq!(GENERALS.len(), 32);

    let wei = GENERALS
        .iter()
        .filter(|g| g.kingdom == Kingdom::Wei)
        .count();
    let shu = GENERALS
        .iter()
        .filter(|g| g.kingdom == Kingdom::Shu)
        .count();
    let wu = GENERALS.iter().filter(|g| g.kingdom == Kingdom::Wu).count();
    let qun = GENERALS
        .iter()
        .filter(|g| g.kingdom == Kingdom::Qun)
        .count();
    let lords = GENERALS.iter().filter(|g| g.is_lord_general).count();

    assert_eq!((wei, shu, wu, qun), (8, 9, 9, 6));
    assert_eq!(lords, 6);
}

#[test]
fn generals_bind_all_64_static_general_skills_and_metadata() {
    use std::collections::HashSet;

    use sgs_core::{SkillBucket, SkillId, Timing, skill_meta};

    let mut seen = HashSet::new();
    let mut lord_skills = 0usize;
    let mut limited_skills = 0usize;

    for g in &GENERALS {
        assert!(
            !g.skills.is_empty(),
            "general {} must bind at least one static SkillId",
            g.code
        );
        for &sid in g.skills {
            assert_ne!(sid, SkillId::None);
            assert!(
                seen.insert(sid),
                "duplicate general SkillId {sid:?} on {}",
                g.code
            );
            let m = skill_meta(sid);
            assert_eq!(m.id, sid);
            assert_eq!(m.bucket, SkillBucket::General);
            if m.is_lord {
                assert!(
                    g.is_lord_general,
                    "lord skill {sid:?} must belong to a Lord general, got {}",
                    g.code
                );
                lord_skills += 1;
            }
            if m.is_limited {
                limited_skills += 1;
            }
        }
    }

    assert_eq!(
        seen.len(),
        64,
        "all 32 generals must bind exactly 64 unique SkillIds"
    );
    assert_eq!(
        lord_skills, 6,
        "6 Lord generals must each have 1 Lord skill"
    );
    assert_eq!(
        limited_skills, 3,
        "Niepan, Fenwei, Luanwu are the 3 Limited skills"
    );

    // Spot-check M2-1 tracer-bullet generals (Jie Caocao & Jie Simayi)
    assert_eq!(GENERALS[0].skills, &[SkillId::Jianxiong, SkillId::Hujia]);
    assert_eq!(GENERALS[1].skills, &[SkillId::Fankui, SkillId::Guicai]);
    assert!(
        skill_meta(SkillId::Jianxiong)
            .timings
            .contains(Timing::Damaged)
    );
    assert!(skill_meta(SkillId::Hujia).is_lord);
    assert!(
        skill_meta(SkillId::Fankui)
            .timings
            .contains(Timing::Damaged)
    );
    assert!(
        skill_meta(SkillId::Guicai)
            .timings
            .contains(Timing::JudgeRetrial)
    );
}

#[test]
fn game_rng_is_copy_deterministic_and_cursor_sensitive() {
    fn assert_copy<T: Copy>() {}
    assert_copy::<GameRng>();

    let mut a = GameRng::from_u64_seed(42);
    let mut b = a; // Copy!
    assert_eq!(a, b);

    let v1 = a.next_u64();
    assert_ne!(a, b); // Cursor moved!
    let v2 = b.next_u64();
    assert_eq!(v1, v2);
    assert_eq!(a, b);

    let mut xs = [0u8, 1, 2, 3, 4, 5, 6, 7];
    let mut ys = xs;
    a.shuffle(&mut xs);
    b.shuffle(&mut ys);
    assert_eq!(xs, ys);
}
