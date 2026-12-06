use serde::{Deserialize, Serialize};

pub const SEAT_COUNT: u8 = 8;
pub const CARD_COUNT: usize = 160;
pub const GENERAL_COUNT: usize = 32;
pub const TURN_LIMIT: u16 = 200;

/// Fixed-capacity stack-allocated `Copy` vector with zero heap allocation.
#[derive(Copy, Clone, Debug)]
pub struct FixedVec<T: Copy, const N: usize> {
    items: [T; N],
    len: u16,
}

impl<T: Copy + Default, const N: usize> Default for FixedVec<T, N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Copy + Default, const N: usize> FixedVec<T, N> {
    pub fn new() -> Self {
        Self {
            items: [T::default(); N],
            len: 0,
        }
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }

    pub fn try_push(&mut self, value: T) -> bool {
        let idx = usize::from(self.len);
        if idx >= N {
            return false;
        }
        self.items[idx] = value;
        self.len += 1;
        true
    }

    pub fn push(&mut self, value: T) {
        assert!(self.try_push(value), "FixedVec capacity {N} exceeded");
    }

    pub fn pop(&mut self) -> Option<T> {
        if self.len == 0 {
            return None;
        }
        self.len -= 1;
        Some(self.items[usize::from(self.len)])
    }

    pub fn insert(&mut self, index: usize, value: T) {
        let len = self.len();
        assert!(index <= len, "index {index} out of bounds for len {len}");
        assert!(len < N, "FixedVec capacity {N} exceeded");
        let mut i = len;
        while i > index {
            self.items[i] = self.items[i - 1];
            i -= 1;
        }
        self.items[index] = value;
        self.len += 1;
    }

    pub fn remove(&mut self, index: usize) -> T {
        let len = self.len();
        assert!(index < len, "index {index} out of bounds for len {len}");
        let removed = self.items[index];
        let mut i = index;
        while i + 1 < len {
            self.items[i] = self.items[i + 1];
            i += 1;
        }
        self.len -= 1;
        removed
    }

    pub fn remove_first(&mut self, needle: &T) -> bool
    where
        T: PartialEq,
    {
        if let Some(pos) = self.as_slice().iter().position(|x| x == needle) {
            self.remove(pos);
            true
        } else {
            false
        }
    }

    pub fn retain<F: FnMut(&T) -> bool>(&mut self, mut f: F) {
        let mut write = 0usize;
        let len = self.len();
        for read in 0..len {
            if f(&self.items[read]) {
                self.items[write] = self.items[read];
                write += 1;
            }
        }
        self.len = write as u16;
    }

    pub fn extend_from_slice(&mut self, slice: &[T]) {
        for &item in slice {
            self.push(item);
        }
    }
}

impl<T: Copy, const N: usize> FixedVec<T, N> {
    pub const fn len(&self) -> usize {
        self.len as usize
    }

    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub const fn is_full(&self) -> bool {
        (self.len as usize) >= N
    }

    pub fn as_slice(&self) -> &[T] {
        &self.items[..self.len()]
    }

    pub fn as_mut_slice(&mut self) -> &mut [T] {
        let len = self.len();
        &mut self.items[..len]
    }

    pub fn first(&self) -> Option<&T> {
        self.as_slice().first()
    }

    pub fn last(&self) -> Option<&T> {
        self.as_slice().last()
    }

    pub fn last_mut(&mut self) -> Option<&mut T> {
        self.as_mut_slice().last_mut()
    }

    pub fn get(&self, index: usize) -> Option<&T> {
        self.as_slice().get(index)
    }

    pub fn get_mut(&mut self, index: usize) -> Option<&mut T> {
        self.as_mut_slice().get_mut(index)
    }

    pub fn iter(&self) -> core::slice::Iter<'_, T> {
        self.as_slice().iter()
    }

    pub fn iter_mut(&mut self) -> core::slice::IterMut<'_, T> {
        self.as_mut_slice().iter_mut()
    }

    pub fn contains(&self, needle: &T) -> bool
    where
        T: PartialEq,
    {
        self.as_slice().contains(needle)
    }
}

impl<T: Copy + PartialEq, const N: usize> PartialEq for FixedVec<T, N> {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl<T: Copy + Eq, const N: usize> Eq for FixedVec<T, N> {}

impl<T: Copy + core::hash::Hash, const N: usize> core::hash::Hash for FixedVec<T, N> {
    fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
        self.as_slice().hash(state);
    }
}

/// Compact 160-bit mask for tracking sets of physical `CardId`s.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct CardMask {
    bits: [u64; 3],
}

impl CardMask {
    pub const EMPTY: Self = Self { bits: [0; 3] };

    pub fn insert(&mut self, id: CardId) {
        let idx = id.index();
        self.bits[idx / 64] |= 1u64 << (idx % 64);
    }

    pub fn remove(&mut self, id: CardId) {
        let idx = id.index();
        self.bits[idx / 64] &= !(1u64 << (idx % 64));
    }

    pub fn contains(self, id: CardId) -> bool {
        let idx = id.index();
        (self.bits[idx / 64] & (1u64 << (idx % 64))) != 0
    }

    pub fn clear(&mut self) {
        self.bits = [0; 3];
    }

    pub fn count(self) -> u32 {
        self.bits[0].count_ones() + self.bits[1].count_ones() + self.bits[2].count_ones()
    }

    pub fn words(self) -> [u64; 3] {
        self.bits
    }
}

/// Fixed physical seat on the 8-player table (`0..8`, Lord starts at `0`).
#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct Seat(pub u8);

impl Seat {
    pub const LORD: Self = Self(0);

    pub const fn new(index: u8) -> Option<Self> {
        if index < SEAT_COUNT {
            Some(Self(index))
        } else {
            None
        }
    }

    pub const fn index(self) -> usize {
        self.0 as usize
    }

    pub const fn next(self) -> Self {
        Self((self.0 + 1) % SEAT_COUNT)
    }
}

/// Physical card identifier in the 160-card OL Classic Junzheng deck (`0..160`).
#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct CardId(pub u8);

impl CardId {
    pub const fn new(index: u8) -> Option<Self> {
        if (index as usize) < CARD_COUNT {
            Some(Self(index))
        } else {
            None
        }
    }

    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

/// General identifier (`0..32`).
#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct GeneralId(pub u8);

impl GeneralId {
    pub const fn new(index: u8) -> Option<Self> {
        if (index as usize) < GENERAL_COUNT {
            Some(Self(index))
        } else {
            None
        }
    }

    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

/// Monotonic anti-replay identifier for a single active `Prompt`.
#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct PromptId(#[cfg_attr(feature = "ts-rs", ts(type = "number"))] pub u64);

/// Opaque randomized blind-pick index for choosing from another seat's hidden `Hand`.
#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct HiddenHandSlot(pub u8);

/// Hidden role (except Lord) defining win condition in an 8-player Identity match.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum Role {
    #[default]
    Lord,
    Loyalist,
    Rebel,
    Renegade,
}

/// General faction / kingdom.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum Kingdom {
    #[default]
    Wei,
    Shu,
    Wu,
    Qun,
}

/// General gender (used by DoubleSwords, Jieyin, Lijian, etc.).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum Gender {
    #[default]
    Male,
    Female,
}

/// Expansion set origin within the 160-card OL Classic Junzheng deck.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum CardSet {
    Standard,
    Ex,
    Junzheng,
}

/// Card suit.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum Suit {
    #[default]
    Spade,
    Heart,
    Club,
    Diamond,
}

impl Suit {
    pub const fn color(self) -> CardColor {
        match self {
            Self::Spade | Self::Club => CardColor::Black,
            Self::Heart | Self::Diamond => CardColor::Red,
        }
    }
}

/// Card color (including `Colorless` for multi-card Virtual Cards like Spear red+black).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum CardColor {
    Red,
    Black,
    #[default]
    Colorless,
}

/// Card rank (`1` = Ace .. `13` = King).
#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct Rank(pub u8);

impl Rank {
    pub const ACE: Self = Self(1);
    pub const TWO: Self = Self(2);
    pub const THREE: Self = Self(3);
    pub const FOUR: Self = Self(4);
    pub const FIVE: Self = Self(5);
    pub const SIX: Self = Self(6);
    pub const SEVEN: Self = Self(7);
    pub const EIGHT: Self = Self(8);
    pub const NINE: Self = Self(9);
    pub const TEN: Self = Self(10);
    pub const JACK: Self = Self(11);
    pub const QUEEN: Self = Self(12);
    pub const KING: Self = Self(13);

    pub const fn new(value: u8) -> Option<Self> {
        if value >= 1 && value <= 13 {
            Some(Self(value))
        } else {
            None
        }
    }

    pub const fn value(self) -> u8 {
        self.0
    }
}

/// High-level card category.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum CardCategory {
    Basic,
    Trick,
    DelayedTrick,
    Equipment,
}

/// Four slots of a seat's `Equipment Zone`.
#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum EquipSlot {
    #[default]
    Weapon,
    Armor,
    OffensiveHorse,
    DefensiveHorse,
}

impl EquipSlot {
    pub const ALL: [Self; 4] = [
        Self::Weapon,
        Self::Armor,
        Self::OffensiveHorse,
        Self::DefensiveHorse,
    ];

    pub const fn index(self) -> usize {
        match self {
            Self::Weapon => 0,
            Self::Armor => 1,
            Self::OffensiveHorse => 2,
            Self::DefensiveHorse => 3,
        }
    }
}

/// Compact 4-bit mask for tracking subsets of `EquipSlot`s.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct EquipSlotMask(u8);

impl EquipSlotMask {
    pub(crate) const EMPTY: Self = Self(0);
    pub(crate) const ALL: Self = Self(0b1111);
    pub(crate) const HORSES: Self = Self(
        Self::from_slot(EquipSlot::OffensiveHorse).0 | Self::from_slot(EquipSlot::DefensiveHorse).0,
    );

    #[inline]
    pub(crate) const fn from_bits(bits: u8) -> Self {
        Self(bits & Self::ALL.0)
    }

    #[inline]
    pub(crate) const fn bits(self) -> u8 {
        self.0
    }

    #[inline]
    pub(crate) const fn from_slot(slot: EquipSlot) -> Self {
        Self(1u8 << slot.index())
    }

    #[inline]
    pub(crate) const fn contains(self, slot: EquipSlot) -> bool {
        (self.0 & Self::from_slot(slot).0) != 0
    }

    #[inline]
    pub(crate) fn insert(&mut self, slot: EquipSlot) {
        self.0 |= Self::from_slot(slot).0;
    }

    #[inline]
    pub(crate) fn remove(&mut self, slot: EquipSlot) {
        self.0 &= !Self::from_slot(slot).0;
    }

    #[inline]
    pub(crate) const fn without(self, slot: EquipSlot) -> Self {
        Self(self.0 & !Self::from_slot(slot).0)
    }

    #[inline]
    pub(crate) const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// All card names in the 160-card OL Classic Junzheng deck.
#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum CardKind {
    // Basic
    #[default]
    Slash,
    FireSlash,
    ThunderSlash,
    Jink,
    Peach,
    Alcohol,
    // Normal Tricks
    Snatch,
    Dismantlement,
    ExNihilo,
    Duel,
    Collateral,
    SavageAssault,
    ArcheryAttack,
    PeachGarden,
    AmazingGrace,
    Nullification,
    FireAttack,
    IronChain,
    // Delayed Tricks
    Indulgence,
    SupplyShortage,
    Lightning,
    // Weapons (11 distinct kinds, 12 physical cards)
    ZhugeCrossbow,
    DoubleSwords,
    QinggangSword,
    Blade,
    Spear,
    Axe,
    Halberd,
    KylinBow,
    IceSword,
    GudingBlade,
    Fan,
    // Armors (4 distinct kinds, 6 physical cards)
    EightDiagram,
    RenwangShield,
    VineArmor,
    SilverLion,
    // Offensive Horses (-1)
    Chitu,
    Dayuan,
    Zixing,
    // Defensive Horses (+1)
    Jueying,
    Dilu,
    Zhuahuangfeidian,
    Hualiu,
}

impl CardKind {
    pub const fn category(self) -> CardCategory {
        match self {
            Self::Slash
            | Self::FireSlash
            | Self::ThunderSlash
            | Self::Jink
            | Self::Peach
            | Self::Alcohol => CardCategory::Basic,
            Self::Snatch
            | Self::Dismantlement
            | Self::ExNihilo
            | Self::Duel
            | Self::Collateral
            | Self::SavageAssault
            | Self::ArcheryAttack
            | Self::PeachGarden
            | Self::AmazingGrace
            | Self::Nullification
            | Self::FireAttack
            | Self::IronChain => CardCategory::Trick,
            Self::Indulgence | Self::SupplyShortage | Self::Lightning => CardCategory::DelayedTrick,
            Self::ZhugeCrossbow
            | Self::DoubleSwords
            | Self::QinggangSword
            | Self::Blade
            | Self::Spear
            | Self::Axe
            | Self::Halberd
            | Self::KylinBow
            | Self::IceSword
            | Self::GudingBlade
            | Self::Fan
            | Self::EightDiagram
            | Self::RenwangShield
            | Self::VineArmor
            | Self::SilverLion
            | Self::Chitu
            | Self::Dayuan
            | Self::Zixing
            | Self::Jueying
            | Self::Dilu
            | Self::Zhuahuangfeidian
            | Self::Hualiu => CardCategory::Equipment,
        }
    }

    pub const fn is_slash(self) -> bool {
        matches!(self, Self::Slash | Self::FireSlash | Self::ThunderSlash)
    }

    pub const fn damage_element(self) -> DamageElement {
        match self {
            Self::FireSlash => DamageElement::Fire,
            Self::ThunderSlash => DamageElement::Thunder,
            _ => DamageElement::Normal,
        }
    }

    pub const fn equip_slot(self) -> Option<EquipSlot> {
        match self {
            Self::ZhugeCrossbow
            | Self::DoubleSwords
            | Self::QinggangSword
            | Self::Blade
            | Self::Spear
            | Self::Axe
            | Self::Halberd
            | Self::KylinBow
            | Self::IceSword
            | Self::GudingBlade
            | Self::Fan => Some(EquipSlot::Weapon),
            Self::EightDiagram | Self::RenwangShield | Self::VineArmor | Self::SilverLion => {
                Some(EquipSlot::Armor)
            }
            Self::Chitu | Self::Dayuan | Self::Zixing => Some(EquipSlot::OffensiveHorse),
            Self::Jueying | Self::Dilu | Self::Zhuahuangfeidian | Self::Hualiu => {
                Some(EquipSlot::DefensiveHorse)
            }
            _ => None,
        }
    }

    pub const fn weapon_range(self) -> Option<u8> {
        match self {
            Self::ZhugeCrossbow => Some(1),
            Self::DoubleSwords | Self::QinggangSword | Self::IceSword | Self::GudingBlade => {
                Some(2)
            }
            Self::Blade | Self::Spear | Self::Axe => Some(3),
            Self::Halberd | Self::Fan => Some(4),
            Self::KylinBow => Some(5),
            _ => None,
        }
    }
}

/// Kind of `Special Pile` attached to a seat's general card.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum SpecialPileKind {
    /// Jie Lu Xun's Qianxun hidden pile (private / face-down to other seats).
    #[default]
    Qianxun,
    /// Publicly visible face-up special pile (reserved for future skills/tests).
    PublicPile,
}

impl SpecialPileKind {
    pub const ALL: [Self; 2] = [Self::Qianxun, Self::PublicPile];

    pub const fn is_public(self) -> bool {
        match self {
            Self::Qianxun => false,
            Self::PublicPile => true,
        }
    }
}

/// The 7 mutually exclusive card zones governing the 160-card conservation invariant.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum Zone {
    #[default]
    DrawPile,
    DiscardPile,
    ProcessingZone,
    Hand(Seat),
    EquipmentZone(Seat, EquipSlot),
    JudgeZone(Seat),
    SpecialPile(Seat, SpecialPileKind),
}

impl Zone {
    pub const fn owner(self) -> Option<Seat> {
        match self {
            Self::DrawPile | Self::DiscardPile | Self::ProcessingZone => None,
            Self::Hand(s)
            | Self::EquipmentZone(s, _)
            | Self::JudgeZone(s)
            | Self::SpecialPile(s, _) => Some(s),
        }
    }
}

/// Six phases executed in fixed order within a single `Turn`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum Phase {
    #[default]
    Prepare,
    Judge,
    Draw,
    Play,
    Discard,
    End,
}

impl Phase {
    pub const ORDER: [Self; 6] = [
        Self::Prepare,
        Self::Judge,
        Self::Draw,
        Self::Play,
        Self::Discard,
        Self::End,
    ];

    pub const fn bit(self) -> u8 {
        match self {
            Self::Prepare => 1 << 0,
            Self::Judge => 1 << 1,
            Self::Draw => 1 << 2,
            Self::Play => 1 << 3,
            Self::Discard => 1 << 4,
            Self::End => 1 << 5,
        }
    }

    pub const fn next(self) -> Option<Self> {
        match self {
            Self::Prepare => Some(Self::Judge),
            Self::Judge => Some(Self::Draw),
            Self::Draw => Some(Self::Play),
            Self::Play => Some(Self::Discard),
            Self::Discard => Some(Self::End),
            Self::End => None,
        }
    }
}

/// Match lifecycle status.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum MatchStatus {
    Drafting,
    #[default]
    Playing,
    Finished,
}

/// Terminal result of a match.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum MatchResult {
    LordLoyalistWin,
    RebelWin,
    RenegadeWin,
    DrawByTurnLimit,
}

/// Damage element distinguishing Normal, Fire, and Thunder `Damage`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum DamageElement {
    #[default]
    Normal,
    Fire,
    Thunder,
}

/// Reason a batch of cards is moved through `MoveCards`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum MoveReason {
    #[default]
    Rule,
    Draw,
    Use,
    Respond,
    Discard,
    Recast,
    Obtain,
    Equip,
    Judge,
    Pindian,
    PutSpecial,
    DeathDiscard,
    Reshuffle,
    Cleanup,
}

/// Match creation configuration (persisted in `Replay`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct MatchConfig {
    pub seat_count: u8,
    pub turn_limit: u16,
}

impl MatchConfig {
    pub const fn standard_eight_player() -> Self {
        Self {
            seat_count: SEAT_COUNT,
            turn_limit: TURN_LIMIT,
        }
    }
}

/// Entry in a seat's `Judge Zone` storing the physical card and its logical delayed-trick kind.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct JudgeCard {
    pub card_id: CardId,
    pub virtual_as: CardKind,
}

/// Lightweight value representation of a physical or `Virtual Card` in flight.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct CardPlay {
    pub kind: CardKind,
    pub suit: Option<Suit>,
    pub color: CardColor,
    pub rank: Option<Rank>,
    pub source_skill: Option<crate::SkillId>,
    pub cards: FixedVec<CardId, 4>,
}

impl CardPlay {
    pub fn from_physical(card_id: CardId) -> Self {
        let def = crate::card_def(card_id);
        let mut cards = FixedVec::new();
        cards.push(card_id);
        Self {
            kind: def.kind,
            suit: Some(def.suit),
            color: def.suit.color(),
            rank: Some(def.rank),
            source_skill: None,
            cards,
        }
    }

    pub fn from_virtual(
        kind: CardKind,
        backing_cards: &[CardId],
        source_skill: Option<crate::SkillId>,
    ) -> Self {
        let mut cards = FixedVec::new();
        for &c in backing_cards {
            cards.push(c);
        }
        let color = crate::queries::virtual_card_color(backing_cards);
        let suit = crate::queries::virtual_card_suit(backing_cards);
        let rank = crate::queries::virtual_card_rank(backing_cards);
        Self {
            kind,
            suit,
            color,
            rank,
            source_skill,
            cards,
        }
    }
}
