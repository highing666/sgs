use serde::{Deserialize, Serialize};

/// Exact rule pipeline timing nodes where skills or responses may trigger.
#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[repr(u8)]
pub enum Timing {
    #[default]
    TurnStart = 0,
    PhasePrepareStart = 1,
    PhaseJudgeStart = 2,
    PhaseDrawStart = 3,
    PhaseDrawCount = 4,
    PhasePlayStart = 5,
    PhaseDiscardStart = 6,
    PhaseEndStart = 7,
    TurnEnd = 8,
    BeforeCardsMove = 9,
    AfterCardsMove = 10,
    CardUsing = 11,
    TargetSpecified = 12,
    TargetConfirmed = 13,
    BeforeDamage = 14,
    DamageModify = 15,
    DamageTaken = 16,
    Damaged = 17,
    Dying = 18,
    BeforeDeath = 19,
    Death = 20,
    JudgeRetrial = 21,
    JudgeResolved = 22,
}

impl Timing {
    pub const fn mask(self) -> TimingMask {
        TimingMask(1u128 << (self as u8))
    }
}

/// Bitmask of `Timing` nodes monitored by a skill.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct TimingMask(pub u128);

impl TimingMask {
    pub const EMPTY: Self = Self(0);

    pub const fn with(self, timing: Timing) -> Self {
        Self(self.0 | (1u128 << (timing as u8)))
    }

    pub const fn contains(self, timing: Timing) -> bool {
        (self.0 & (1u128 << (timing as u8))) != 0
    }
}

/// Priority bucket in the 3-stage `TriggerWindow`: `General > Equipment > Rule`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum SkillBucket {
    General = 0,
    Equipment = 1,
    Rule = 2,
}

impl SkillBucket {
    pub const ORDER: [Self; 3] = [Self::General, Self::Equipment, Self::Rule];
}

/// Static exhaustive skill identifier enum (ADR-0004: no trait objects or dynamic scripts).
#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[repr(u16)]
pub enum SkillId {
    #[default]
    None = 0,
    // Equipment skills (M1 #26 & #27)
    ZhugeCrossbow = 1,
    DoubleSwords = 2,
    QinggangSword = 3,
    Blade = 4,
    Spear = 5,
    Axe = 6,
    Halberd = 7,
    KylinBow = 8,
    IceSword = 9,
    GudingBlade = 10,
    Fan = 11,
    EightDiagram = 12,
    RenwangShield = 13,
    VineArmor = 14,
    SilverLion = 15,
    // Built-in rule/seam hooks for testing & verifying TriggerWindow and BeforeCardsMove.
    // Explicitly skipped from `ts-rs` export so production TypeScript protocol never sees `Hook*`.
    /// Locked General-bucket hook: intercepts the first card in a `BeforeCardsMove` batch
    /// to this seat's `Hand` (verifies per-card zone re-validation skips relocated cards).
    #[cfg(any(test, feature = "test-hooks"))]
    #[cfg_attr(feature = "ts-rs", ts(skip))]
    HookInterceptBeforeMove = 100,
    /// Locked General-bucket hook on `PhasePrepareStart`: draws 1 card.
    #[cfg(any(test, feature = "test-hooks"))]
    #[cfg_attr(feature = "ts-rs", ts(skip))]
    HookLockedGeneralPrepare = 101,
    /// Optional General-bucket hook on `PhasePrepareStart`: draws 1 card when chosen.
    #[cfg(any(test, feature = "test-hooks"))]
    #[cfg_attr(feature = "ts-rs", ts(skip))]
    HookOptionalGeneralPrepare = 102,
    /// Second optional General-bucket hook on `PhasePrepareStart`: draws 1 card when chosen.
    #[cfg(any(test, feature = "test-hooks"))]
    #[cfg_attr(feature = "ts-rs", ts(skip))]
    HookOptionalGeneralPrepareAlt = 103,
    /// Optional Equipment-bucket hook on `PhasePrepareStart`: draws 1 card when chosen.
    #[cfg(any(test, feature = "test-hooks"))]
    #[cfg_attr(feature = "ts-rs", ts(skip))]
    HookOptionalEquipPrepare = 104,
    /// Optional Rule-bucket hook on `PhasePrepareStart`: draws 1 card when chosen.
    #[cfg(any(test, feature = "test-hooks"))]
    #[cfg_attr(feature = "ts-rs", ts(skip))]
    HookOptionalRulePrepare = 105,
    /// Locked General-bucket hook on `BeforeDamage`: prevents incoming Damage to this seat.
    #[cfg(any(test, feature = "test-hooks"))]
    #[cfg_attr(feature = "ts-rs", ts(skip))]
    HookBeforeDamagePrevent = 106,
    /// Locked General-bucket hook on `DamageModify`: increases incoming Damage to this seat by +1.
    #[cfg(any(test, feature = "test-hooks"))]
    #[cfg_attr(feature = "ts-rs", ts(skip))]
    HookDamageModifyPlusOne = 107,
    /// Locked General-bucket hook on `Damaged`: draws 1 card after this seat takes Damage.
    #[cfg(any(test, feature = "test-hooks"))]
    #[cfg_attr(feature = "ts-rs", ts(skip))]
    HookDamagedDrawOne = 108,
    /// Locked General-bucket hook on `BeforeDeath`: captures dead seat's cards before DeathDiscard.
    #[cfg(any(test, feature = "test-hooks"))]
    #[cfg_attr(feature = "ts-rs", ts(skip))]
    HookBeforeDeathCaptureAll = 109,
    /// Optional General-bucket hook on `JudgeRetrial`: Guicai-style retrial (old judge card -> DiscardPile).
    #[cfg(any(test, feature = "test-hooks"))]
    #[cfg_attr(feature = "ts-rs", ts(skip))]
    HookOptionalRetrialDiscard = 110,
    /// Optional General-bucket hook on `JudgeRetrial`: Guidao-style retrial (retrier obtains old judge card).
    #[cfg(any(test, feature = "test-hooks"))]
    #[cfg_attr(feature = "ts-rs", ts(skip))]
    HookOptionalRetrialSwap = 111,
    /// Optional General-bucket hook on `JudgeResolved`: Tiandu-style capture of resolved judge card to Hand.
    #[cfg(any(test, feature = "test-hooks"))]
    #[cfg_attr(feature = "ts-rs", ts(skip))]
    HookOptionalJudgeResolvedCapture = 112,
}

/// Declarative metadata for a static `SkillId`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct SkillMeta {
    pub id: SkillId,
    pub timings: TimingMask,
    pub bucket: SkillBucket,
    pub is_locked: bool,
    pub is_limited: bool,
    pub is_lord: bool,
}

const fn meta(
    id: SkillId,
    timings: TimingMask,
    bucket: SkillBucket,
    is_locked: bool,
    is_limited: bool,
    is_lord: bool,
) -> SkillMeta {
    SkillMeta {
        id,
        timings,
        bucket,
        is_locked,
        is_limited,
        is_lord,
    }
}

/// Look up static declarative metadata for any `SkillId`.
pub const fn skill_meta(id: SkillId) -> SkillMeta {
    match id {
        SkillId::None => meta(
            id,
            TimingMask::EMPTY,
            SkillBucket::Rule,
            false,
            false,
            false,
        ),
        SkillId::ZhugeCrossbow => meta(
            id,
            TimingMask::EMPTY,
            SkillBucket::Equipment,
            true,
            false,
            false,
        ),
        SkillId::DoubleSwords => meta(
            id,
            TimingMask::EMPTY.with(Timing::TargetSpecified),
            SkillBucket::Equipment,
            false,
            false,
            false,
        ),
        SkillId::QinggangSword => meta(
            id,
            TimingMask::EMPTY.with(Timing::TargetSpecified),
            SkillBucket::Equipment,
            true,
            false,
            false,
        ),
        SkillId::Blade => meta(
            id,
            TimingMask::EMPTY,
            SkillBucket::Equipment,
            false,
            false,
            false,
        ),
        SkillId::Spear => meta(
            id,
            TimingMask::EMPTY,
            SkillBucket::Equipment,
            false,
            false,
            false,
        ),
        SkillId::Axe => meta(
            id,
            TimingMask::EMPTY,
            SkillBucket::Equipment,
            false,
            false,
            false,
        ),
        SkillId::Halberd => meta(
            id,
            TimingMask::EMPTY,
            SkillBucket::Equipment,
            false,
            false,
            false,
        ),
        SkillId::KylinBow => meta(
            id,
            TimingMask::EMPTY.with(Timing::DamageTaken),
            SkillBucket::Equipment,
            false,
            false,
            false,
        ),
        SkillId::IceSword => meta(
            id,
            TimingMask::EMPTY.with(Timing::BeforeDamage),
            SkillBucket::Equipment,
            false,
            false,
            false,
        ),
        SkillId::GudingBlade => meta(
            id,
            TimingMask::EMPTY.with(Timing::DamageModify),
            SkillBucket::Equipment,
            true,
            false,
            false,
        ),
        SkillId::Fan => meta(
            id,
            TimingMask::EMPTY.with(Timing::CardUsing),
            SkillBucket::Equipment,
            false,
            false,
            false,
        ),
        SkillId::EightDiagram => meta(
            id,
            TimingMask::EMPTY,
            SkillBucket::Equipment,
            false,
            false,
            false,
        ),
        SkillId::RenwangShield => meta(
            id,
            TimingMask::EMPTY,
            SkillBucket::Equipment,
            true,
            false,
            false,
        ),
        SkillId::VineArmor => meta(
            id,
            TimingMask::EMPTY.with(Timing::DamageModify),
            SkillBucket::Equipment,
            true,
            false,
            false,
        ),
        SkillId::SilverLion => meta(
            id,
            TimingMask::EMPTY
                .with(Timing::DamageTaken)
                .with(Timing::AfterCardsMove),
            SkillBucket::Equipment,
            true,
            false,
            false,
        ),
        #[cfg(any(test, feature = "test-hooks"))]
        SkillId::HookInterceptBeforeMove => meta(
            id,
            TimingMask::EMPTY.with(Timing::BeforeCardsMove),
            SkillBucket::General,
            true,
            false,
            false,
        ),
        #[cfg(any(test, feature = "test-hooks"))]
        SkillId::HookLockedGeneralPrepare => meta(
            id,
            TimingMask::EMPTY.with(Timing::PhasePrepareStart),
            SkillBucket::General,
            true,
            false,
            false,
        ),
        #[cfg(any(test, feature = "test-hooks"))]
        SkillId::HookOptionalGeneralPrepare => meta(
            id,
            TimingMask::EMPTY.with(Timing::PhasePrepareStart),
            SkillBucket::General,
            false,
            false,
            false,
        ),
        #[cfg(any(test, feature = "test-hooks"))]
        SkillId::HookOptionalGeneralPrepareAlt => meta(
            id,
            TimingMask::EMPTY.with(Timing::PhasePrepareStart),
            SkillBucket::General,
            false,
            false,
            false,
        ),
        #[cfg(any(test, feature = "test-hooks"))]
        SkillId::HookOptionalEquipPrepare => meta(
            id,
            TimingMask::EMPTY.with(Timing::PhasePrepareStart),
            SkillBucket::Equipment,
            false,
            false,
            false,
        ),
        #[cfg(any(test, feature = "test-hooks"))]
        SkillId::HookOptionalRulePrepare => meta(
            id,
            TimingMask::EMPTY.with(Timing::PhasePrepareStart),
            SkillBucket::Rule,
            false,
            false,
            false,
        ),
        #[cfg(any(test, feature = "test-hooks"))]
        SkillId::HookBeforeDamagePrevent => meta(
            id,
            TimingMask::EMPTY.with(Timing::BeforeDamage),
            SkillBucket::General,
            true,
            false,
            false,
        ),
        #[cfg(any(test, feature = "test-hooks"))]
        SkillId::HookDamageModifyPlusOne => meta(
            id,
            TimingMask::EMPTY.with(Timing::DamageModify),
            SkillBucket::General,
            true,
            false,
            false,
        ),
        #[cfg(any(test, feature = "test-hooks"))]
        SkillId::HookDamagedDrawOne => meta(
            id,
            TimingMask::EMPTY.with(Timing::Damaged),
            SkillBucket::General,
            true,
            false,
            false,
        ),
        #[cfg(any(test, feature = "test-hooks"))]
        SkillId::HookBeforeDeathCaptureAll => meta(
            id,
            TimingMask::EMPTY.with(Timing::BeforeDeath),
            SkillBucket::General,
            true,
            false,
            false,
        ),
        #[cfg(any(test, feature = "test-hooks"))]
        SkillId::HookOptionalRetrialDiscard | SkillId::HookOptionalRetrialSwap => meta(
            id,
            TimingMask::EMPTY.with(Timing::JudgeRetrial),
            SkillBucket::General,
            false,
            false,
            false,
        ),
        #[cfg(any(test, feature = "test-hooks"))]
        SkillId::HookOptionalJudgeResolvedCapture => meta(
            id,
            TimingMask::EMPTY.with(Timing::JudgeResolved),
            SkillBucket::General,
            false,
            false,
            false,
        ),
    }
}
