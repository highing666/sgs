use crate::types::{
    CARD_COUNT, CardId, CardKind, CardSet, GENERAL_COUNT, Gender, GeneralId, Kingdom, Rank, Suit,
};

/// Static immutable specification of one physical card in the 160-card deck.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct CardDef {
    pub id: CardId,
    pub kind: CardKind,
    pub suit: Suit,
    pub rank: Rank,
    pub set: CardSet,
}

const fn card(id: u8, kind: CardKind, suit: Suit, rank: u8, set: CardSet) -> CardDef {
    CardDef {
        id: CardId(id),
        kind,
        suit,
        rank: Rank(rank),
        set,
    }
}

/// Complete 160-card OL Classic Junzheng physical deck:
/// Standard 104 (2x52 poker decks) + EX 4 + Junzheng 52 (1x52 poker deck).
pub const DECK_CARDS: [CardDef; CARD_COUNT] = [
    // =========================================================================
    // STANDARD 104 (IDs 0..=103)
    // =========================================================================
    // Standard Spades (26: 2 of every rank A..K)
    card(0, CardKind::Duel, Suit::Spade, 1, CardSet::Standard),
    card(1, CardKind::Lightning, Suit::Spade, 1, CardSet::Standard),
    card(2, CardKind::DoubleSwords, Suit::Spade, 2, CardSet::Standard),
    card(3, CardKind::EightDiagram, Suit::Spade, 2, CardSet::Standard),
    card(4, CardKind::Snatch, Suit::Spade, 3, CardSet::Standard),
    card(
        5,
        CardKind::Dismantlement,
        Suit::Spade,
        3,
        CardSet::Standard,
    ),
    card(6, CardKind::Snatch, Suit::Spade, 4, CardSet::Standard),
    card(
        7,
        CardKind::Dismantlement,
        Suit::Spade,
        4,
        CardSet::Standard,
    ),
    card(8, CardKind::Blade, Suit::Spade, 5, CardSet::Standard),
    card(9, CardKind::Jueying, Suit::Spade, 5, CardSet::Standard),
    card(10, CardKind::Indulgence, Suit::Spade, 6, CardSet::Standard),
    card(
        11,
        CardKind::QinggangSword,
        Suit::Spade,
        6,
        CardSet::Standard,
    ),
    card(12, CardKind::Slash, Suit::Spade, 7, CardSet::Standard),
    card(
        13,
        CardKind::SavageAssault,
        Suit::Spade,
        7,
        CardSet::Standard,
    ),
    card(14, CardKind::Slash, Suit::Spade, 8, CardSet::Standard),
    card(15, CardKind::Slash, Suit::Spade, 8, CardSet::Standard),
    card(16, CardKind::Slash, Suit::Spade, 9, CardSet::Standard),
    card(17, CardKind::Slash, Suit::Spade, 9, CardSet::Standard),
    card(18, CardKind::Slash, Suit::Spade, 10, CardSet::Standard),
    card(19, CardKind::Slash, Suit::Spade, 10, CardSet::Standard),
    card(20, CardKind::Snatch, Suit::Spade, 11, CardSet::Standard),
    card(
        21,
        CardKind::Nullification,
        Suit::Spade,
        11,
        CardSet::Standard,
    ),
    card(
        22,
        CardKind::Dismantlement,
        Suit::Spade,
        12,
        CardSet::Standard,
    ),
    card(23, CardKind::Spear, Suit::Spade, 12, CardSet::Standard),
    card(
        24,
        CardKind::SavageAssault,
        Suit::Spade,
        13,
        CardSet::Standard,
    ),
    card(25, CardKind::Dayuan, Suit::Spade, 13, CardSet::Standard),
    // Standard Hearts (26: 2 of every rank A..K)
    card(
        26,
        CardKind::ArcheryAttack,
        Suit::Heart,
        1,
        CardSet::Standard,
    ),
    card(27, CardKind::PeachGarden, Suit::Heart, 1, CardSet::Standard),
    card(28, CardKind::Jink, Suit::Heart, 2, CardSet::Standard),
    card(29, CardKind::Jink, Suit::Heart, 2, CardSet::Standard),
    card(30, CardKind::Peach, Suit::Heart, 3, CardSet::Standard),
    card(
        31,
        CardKind::AmazingGrace,
        Suit::Heart,
        3,
        CardSet::Standard,
    ),
    card(32, CardKind::Peach, Suit::Heart, 4, CardSet::Standard),
    card(
        33,
        CardKind::AmazingGrace,
        Suit::Heart,
        4,
        CardSet::Standard,
    ),
    card(34, CardKind::KylinBow, Suit::Heart, 5, CardSet::Standard),
    card(35, CardKind::Chitu, Suit::Heart, 5, CardSet::Standard),
    card(36, CardKind::Peach, Suit::Heart, 6, CardSet::Standard),
    card(37, CardKind::Indulgence, Suit::Heart, 6, CardSet::Standard),
    card(38, CardKind::Peach, Suit::Heart, 7, CardSet::Standard),
    card(39, CardKind::ExNihilo, Suit::Heart, 7, CardSet::Standard),
    card(40, CardKind::Peach, Suit::Heart, 8, CardSet::Standard),
    card(41, CardKind::ExNihilo, Suit::Heart, 8, CardSet::Standard),
    card(42, CardKind::Peach, Suit::Heart, 9, CardSet::Standard),
    card(43, CardKind::ExNihilo, Suit::Heart, 9, CardSet::Standard),
    card(44, CardKind::Slash, Suit::Heart, 10, CardSet::Standard),
    card(45, CardKind::Slash, Suit::Heart, 10, CardSet::Standard),
    card(46, CardKind::Slash, Suit::Heart, 11, CardSet::Standard),
    card(47, CardKind::ExNihilo, Suit::Heart, 11, CardSet::Standard),
    card(48, CardKind::Peach, Suit::Heart, 12, CardSet::Standard),
    card(
        49,
        CardKind::Dismantlement,
        Suit::Heart,
        12,
        CardSet::Standard,
    ),
    card(50, CardKind::Jink, Suit::Heart, 13, CardSet::Standard),
    card(
        51,
        CardKind::Zhuahuangfeidian,
        Suit::Heart,
        13,
        CardSet::Standard,
    ),
    // Standard Clubs (26: 2 of every rank A..K)
    card(52, CardKind::Duel, Suit::Club, 1, CardSet::Standard),
    card(
        53,
        CardKind::ZhugeCrossbow,
        Suit::Club,
        1,
        CardSet::Standard,
    ),
    card(54, CardKind::Slash, Suit::Club, 2, CardSet::Standard),
    card(55, CardKind::EightDiagram, Suit::Club, 2, CardSet::Standard),
    card(56, CardKind::Slash, Suit::Club, 3, CardSet::Standard),
    card(
        57,
        CardKind::Dismantlement,
        Suit::Club,
        3,
        CardSet::Standard,
    ),
    card(58, CardKind::Slash, Suit::Club, 4, CardSet::Standard),
    card(
        59,
        CardKind::Dismantlement,
        Suit::Club,
        4,
        CardSet::Standard,
    ),
    card(60, CardKind::Slash, Suit::Club, 5, CardSet::Standard),
    card(61, CardKind::Dilu, Suit::Club, 5, CardSet::Standard),
    card(62, CardKind::Slash, Suit::Club, 6, CardSet::Standard),
    card(63, CardKind::Indulgence, Suit::Club, 6, CardSet::Standard),
    card(64, CardKind::Slash, Suit::Club, 7, CardSet::Standard),
    card(
        65,
        CardKind::SavageAssault,
        Suit::Club,
        7,
        CardSet::Standard,
    ),
    card(66, CardKind::Slash, Suit::Club, 8, CardSet::Standard),
    card(67, CardKind::Slash, Suit::Club, 8, CardSet::Standard),
    card(68, CardKind::Slash, Suit::Club, 9, CardSet::Standard),
    card(69, CardKind::Slash, Suit::Club, 9, CardSet::Standard),
    card(70, CardKind::Slash, Suit::Club, 10, CardSet::Standard),
    card(71, CardKind::Slash, Suit::Club, 10, CardSet::Standard),
    card(72, CardKind::Slash, Suit::Club, 11, CardSet::Standard),
    card(73, CardKind::Slash, Suit::Club, 11, CardSet::Standard),
    card(74, CardKind::Collateral, Suit::Club, 12, CardSet::Standard),
    card(
        75,
        CardKind::Nullification,
        Suit::Club,
        12,
        CardSet::Standard,
    ),
    card(76, CardKind::Collateral, Suit::Club, 13, CardSet::Standard),
    card(
        77,
        CardKind::Nullification,
        Suit::Club,
        13,
        CardSet::Standard,
    ),
    // Standard Diamonds (26: 2 of every rank A..K)
    card(78, CardKind::Duel, Suit::Diamond, 1, CardSet::Standard),
    card(
        79,
        CardKind::ZhugeCrossbow,
        Suit::Diamond,
        1,
        CardSet::Standard,
    ),
    card(80, CardKind::Jink, Suit::Diamond, 2, CardSet::Standard),
    card(81, CardKind::Jink, Suit::Diamond, 2, CardSet::Standard),
    card(82, CardKind::Jink, Suit::Diamond, 3, CardSet::Standard),
    card(83, CardKind::Snatch, Suit::Diamond, 3, CardSet::Standard),
    card(84, CardKind::Jink, Suit::Diamond, 4, CardSet::Standard),
    card(85, CardKind::Snatch, Suit::Diamond, 4, CardSet::Standard),
    card(86, CardKind::Jink, Suit::Diamond, 5, CardSet::Standard),
    card(87, CardKind::Axe, Suit::Diamond, 5, CardSet::Standard),
    card(88, CardKind::Slash, Suit::Diamond, 6, CardSet::Standard),
    card(89, CardKind::Jink, Suit::Diamond, 6, CardSet::Standard),
    card(90, CardKind::Slash, Suit::Diamond, 7, CardSet::Standard),
    card(91, CardKind::Jink, Suit::Diamond, 7, CardSet::Standard),
    card(92, CardKind::Slash, Suit::Diamond, 8, CardSet::Standard),
    card(93, CardKind::Jink, Suit::Diamond, 8, CardSet::Standard),
    card(94, CardKind::Slash, Suit::Diamond, 9, CardSet::Standard),
    card(95, CardKind::Jink, Suit::Diamond, 9, CardSet::Standard),
    card(96, CardKind::Slash, Suit::Diamond, 10, CardSet::Standard),
    card(97, CardKind::Jink, Suit::Diamond, 10, CardSet::Standard),
    card(98, CardKind::Jink, Suit::Diamond, 11, CardSet::Standard),
    card(99, CardKind::Jink, Suit::Diamond, 11, CardSet::Standard),
    card(100, CardKind::Peach, Suit::Diamond, 12, CardSet::Standard),
    card(101, CardKind::Halberd, Suit::Diamond, 12, CardSet::Standard),
    card(102, CardKind::Slash, Suit::Diamond, 13, CardSet::Standard),
    card(103, CardKind::Zixing, Suit::Diamond, 13, CardSet::Standard),
    // =========================================================================
    // EX 4 (IDs 104..=107)
    // =========================================================================
    card(104, CardKind::IceSword, Suit::Spade, 2, CardSet::Ex),
    card(105, CardKind::RenwangShield, Suit::Club, 2, CardSet::Ex),
    card(106, CardKind::Lightning, Suit::Heart, 12, CardSet::Ex),
    card(107, CardKind::Nullification, Suit::Diamond, 12, CardSet::Ex),
    // =========================================================================
    // JUNZHENG 52 (IDs 108..=159; 1 complete 52-card poker deck)
    // =========================================================================
    // Junzheng Spades (13: A..K)
    card(
        108,
        CardKind::GudingBlade,
        Suit::Spade,
        1,
        CardSet::Junzheng,
    ),
    card(109, CardKind::VineArmor, Suit::Spade, 2, CardSet::Junzheng),
    card(110, CardKind::Alcohol, Suit::Spade, 3, CardSet::Junzheng),
    card(
        111,
        CardKind::ThunderSlash,
        Suit::Spade,
        4,
        CardSet::Junzheng,
    ),
    card(
        112,
        CardKind::ThunderSlash,
        Suit::Spade,
        5,
        CardSet::Junzheng,
    ),
    card(
        113,
        CardKind::ThunderSlash,
        Suit::Spade,
        6,
        CardSet::Junzheng,
    ),
    card(
        114,
        CardKind::ThunderSlash,
        Suit::Spade,
        7,
        CardSet::Junzheng,
    ),
    card(
        115,
        CardKind::ThunderSlash,
        Suit::Spade,
        8,
        CardSet::Junzheng,
    ),
    card(116, CardKind::Alcohol, Suit::Spade, 9, CardSet::Junzheng),
    card(
        117,
        CardKind::SupplyShortage,
        Suit::Spade,
        10,
        CardSet::Junzheng,
    ),
    card(118, CardKind::IronChain, Suit::Spade, 11, CardSet::Junzheng),
    card(119, CardKind::IronChain, Suit::Spade, 12, CardSet::Junzheng),
    card(
        120,
        CardKind::Nullification,
        Suit::Spade,
        13,
        CardSet::Junzheng,
    ),
    // Junzheng Hearts (13: A..K)
    card(
        121,
        CardKind::Nullification,
        Suit::Heart,
        1,
        CardSet::Junzheng,
    ),
    card(122, CardKind::FireAttack, Suit::Heart, 2, CardSet::Junzheng),
    card(123, CardKind::FireAttack, Suit::Heart, 3, CardSet::Junzheng),
    card(124, CardKind::FireSlash, Suit::Heart, 4, CardSet::Junzheng),
    card(125, CardKind::Peach, Suit::Heart, 5, CardSet::Junzheng),
    card(126, CardKind::Peach, Suit::Heart, 6, CardSet::Junzheng),
    card(127, CardKind::FireSlash, Suit::Heart, 7, CardSet::Junzheng),
    card(128, CardKind::Jink, Suit::Heart, 8, CardSet::Junzheng),
    card(129, CardKind::Jink, Suit::Heart, 9, CardSet::Junzheng),
    card(130, CardKind::FireSlash, Suit::Heart, 10, CardSet::Junzheng),
    card(131, CardKind::Jink, Suit::Heart, 11, CardSet::Junzheng),
    card(132, CardKind::Jink, Suit::Heart, 12, CardSet::Junzheng),
    card(
        133,
        CardKind::Nullification,
        Suit::Heart,
        13,
        CardSet::Junzheng,
    ),
    // Junzheng Clubs (13: A..K)
    card(134, CardKind::SilverLion, Suit::Club, 1, CardSet::Junzheng),
    card(135, CardKind::VineArmor, Suit::Club, 2, CardSet::Junzheng),
    card(136, CardKind::Alcohol, Suit::Club, 3, CardSet::Junzheng),
    card(
        137,
        CardKind::SupplyShortage,
        Suit::Club,
        4,
        CardSet::Junzheng,
    ),
    card(
        138,
        CardKind::ThunderSlash,
        Suit::Club,
        5,
        CardSet::Junzheng,
    ),
    card(
        139,
        CardKind::ThunderSlash,
        Suit::Club,
        6,
        CardSet::Junzheng,
    ),
    card(
        140,
        CardKind::ThunderSlash,
        Suit::Club,
        7,
        CardSet::Junzheng,
    ),
    card(
        141,
        CardKind::ThunderSlash,
        Suit::Club,
        8,
        CardSet::Junzheng,
    ),
    card(142, CardKind::Alcohol, Suit::Club, 9, CardSet::Junzheng),
    card(143, CardKind::IronChain, Suit::Club, 10, CardSet::Junzheng),
    card(144, CardKind::IronChain, Suit::Club, 11, CardSet::Junzheng),
    card(145, CardKind::IronChain, Suit::Club, 12, CardSet::Junzheng),
    card(146, CardKind::IronChain, Suit::Club, 13, CardSet::Junzheng),
    // Junzheng Diamonds (13: A..K)
    card(147, CardKind::Fan, Suit::Diamond, 1, CardSet::Junzheng),
    card(148, CardKind::Peach, Suit::Diamond, 2, CardSet::Junzheng),
    card(149, CardKind::Peach, Suit::Diamond, 3, CardSet::Junzheng),
    card(
        150,
        CardKind::FireSlash,
        Suit::Diamond,
        4,
        CardSet::Junzheng,
    ),
    card(
        151,
        CardKind::FireSlash,
        Suit::Diamond,
        5,
        CardSet::Junzheng,
    ),
    card(152, CardKind::Jink, Suit::Diamond, 6, CardSet::Junzheng),
    card(153, CardKind::Jink, Suit::Diamond, 7, CardSet::Junzheng),
    card(154, CardKind::Jink, Suit::Diamond, 8, CardSet::Junzheng),
    card(155, CardKind::Alcohol, Suit::Diamond, 9, CardSet::Junzheng),
    card(156, CardKind::Jink, Suit::Diamond, 10, CardSet::Junzheng),
    card(157, CardKind::Jink, Suit::Diamond, 11, CardSet::Junzheng),
    card(
        158,
        CardKind::FireAttack,
        Suit::Diamond,
        12,
        CardSet::Junzheng,
    ),
    card(159, CardKind::Hualiu, Suit::Diamond, 13, CardSet::Junzheng),
];

/// Look up static card specification for any physical `CardId`.
pub fn card_def(id: CardId) -> &'static CardDef {
    &DECK_CARDS[id.index()]
}

/// Static metadata for one of the 32 selected generals (blank placeholder skills in M1;
/// general-specific skills implemented in M2).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct GeneralDef {
    pub id: GeneralId,
    pub code: &'static str,
    pub kingdom: Kingdom,
    pub gender: Gender,
    pub max_hp: i8,
    pub is_lord_general: bool,
}

const fn gen_def(
    id: u8,
    code: &'static str,
    kingdom: Kingdom,
    gender: Gender,
    max_hp: i8,
    is_lord_general: bool,
) -> GeneralDef {
    GeneralDef {
        id: GeneralId(id),
        code,
        kingdom,
        gender,
        max_hp,
        is_lord_general,
    }
}

/// 32 selected generals (Wei 8 / Shu 9 / Wu 9 / Qun 6, including 6 Lord generals).
pub const GENERALS: [GeneralDef; GENERAL_COUNT] = [
    // Wei (8)
    gen_def(0, "jie_caocao", Kingdom::Wei, Gender::Male, 4, true),
    gen_def(1, "jie_simayi", Kingdom::Wei, Gender::Male, 3, false),
    gen_def(2, "jie_guojia", Kingdom::Wei, Gender::Male, 3, false),
    gen_def(3, "jie_zhangliao", Kingdom::Wei, Gender::Male, 4, false),
    gen_def(4, "jie_zhenji", Kingdom::Wei, Gender::Female, 3, false),
    gen_def(5, "xunyu", Kingdom::Wei, Gender::Male, 3, false),
    gen_def(6, "caopi", Kingdom::Wei, Gender::Male, 3, true),
    gen_def(7, "zhanghe", Kingdom::Wei, Gender::Male, 4, false),
    // Shu (9)
    gen_def(8, "jie_liubei", Kingdom::Shu, Gender::Male, 4, true),
    gen_def(9, "jie_guanyu", Kingdom::Shu, Gender::Male, 4, false),
    gen_def(10, "jie_zhangfei", Kingdom::Shu, Gender::Male, 4, false),
    gen_def(11, "jie_zhaoyun", Kingdom::Shu, Gender::Male, 4, false),
    gen_def(12, "jie_machao", Kingdom::Shu, Gender::Male, 4, false),
    gen_def(13, "zhugeliang", Kingdom::Shu, Gender::Male, 3, false),
    gen_def(
        14,
        "jie_huangyueying",
        Kingdom::Shu,
        Gender::Female,
        3,
        false,
    ),
    gen_def(15, "wolong_zhuge", Kingdom::Shu, Gender::Male, 3, false),
    gen_def(16, "pangtong", Kingdom::Shu, Gender::Male, 3, false),
    // Wu (9)
    gen_def(17, "jie_sunquan", Kingdom::Wu, Gender::Male, 4, true),
    gen_def(18, "jie_ganning", Kingdom::Wu, Gender::Male, 4, false),
    gen_def(19, "jie_huanggai", Kingdom::Wu, Gender::Male, 4, false),
    gen_def(20, "jie_zhouyu", Kingdom::Wu, Gender::Male, 3, false),
    gen_def(21, "jie_daqiao", Kingdom::Wu, Gender::Female, 3, false),
    gen_def(22, "jie_luxun", Kingdom::Wu, Gender::Male, 3, false),
    gen_def(23, "sunshangxiang", Kingdom::Wu, Gender::Female, 3, false),
    gen_def(24, "lusu", Kingdom::Wu, Gender::Male, 3, false),
    gen_def(25, "taishici", Kingdom::Wu, Gender::Male, 4, false),
    // Qun (6)
    gen_def(26, "huatuo", Kingdom::Qun, Gender::Male, 3, false),
    gen_def(27, "jie_lvbu", Kingdom::Qun, Gender::Male, 4, false),
    gen_def(28, "jie_diaochan", Kingdom::Qun, Gender::Female, 3, false),
    gen_def(29, "yuanshao", Kingdom::Qun, Gender::Male, 4, true),
    gen_def(30, "zhangjiao", Kingdom::Qun, Gender::Male, 3, true),
    gen_def(31, "jiaxu", Kingdom::Qun, Gender::Male, 3, false),
];

/// Look up static general definition by `GeneralId`.
pub fn general_def(id: GeneralId) -> &'static GeneralDef {
    &GENERALS[id.index()]
}
