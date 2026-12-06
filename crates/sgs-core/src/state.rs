use crate::deck::{card_def, general_def};
use crate::protocol::{ChooseZoneReason, RespondKind};
use crate::rng::{GameRng, StableHasher};
use crate::skills::{SkillId, Timing};
use crate::types::{
    CARD_COUNT, CardId, CardKind, CardMask, CardPlay, DamageElement, EquipSlot, FixedVec, Gender,
    GeneralId, JudgeCard, Kingdom, MatchConfig, MatchResult, MatchStatus, MoveReason, Phase,
    PromptId, Rank, Role, SEAT_COUNT, Seat, SpecialPileKind, Suit, Zone,
};

pub const CONTINUATION_STACK_CAP: usize = 64;
pub const MOVE_BATCH_POOL_CAP: usize = 4;
pub const MOVE_BATCH_MAX_CARDS: usize = CARD_COUNT;

/// Taishi Ci `Tianyi` turn-scoped Pindian outcome state.
#[repr(u8)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum TianyiState {
    #[default]
    None = 0,
    Won = 1,
    Lost = 2,
}

/// Per-seat mutable runtime state (zero heap, `Copy`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PlayerState {
    pub seat: Seat,
    pub role: Role,
    pub role_revealed: bool,
    pub general: GeneralId,
    pub general_picked: bool,
    pub general_revealed: bool,
    pub kingdom: Kingdom,
    pub gender: Gender,
    pub hp: i8,
    pub max_hp: i8,
    pub alive: bool,
    pub chained: bool,
    pub turned_over: bool,
    pub drunk: bool,
    pub alcohol_used_in_play: u8,
    pub slash_used_in_play: u8,
    pub skills_sealed_until_turn_end: bool,
    /// Yijue black card: bans using/responding/converting `Hand` cards until TurnEnd (allows Equip skills).
    pub hand_cards_banned_until_turn_end: bool,
    /// Yijue black card: bitmask (`1 << attacker.0`) of attackers whose Heart Slash deals +1 to this seat.
    pub yijue_heart_slash_from_mask: u8,
    /// Jie Zhangfei Paoxiao: accumulated +1 per Jink-dodged Slash this turn, consumed on next Slash damage.
    pub paoxiao_pending_bonus: u8,
    /// Jie Huanggai Zhaxiang: accumulated Play-phase Slash quota bonus (`> 0` => red Slash no-dist & undodgeable).
    pub zhaxiang_slash_bonus: u8,
    /// Taishici Tianyi turn-scoped Pindian outcome (`None` / `Won` / `Lost`).
    pub tianyi_state: TianyiState,
    /// Jie Liubei Rende (phase-scoped): bitmask of seats already given cards in this Play phase.
    pub rende_given_targets_mask: u8,
    /// Jie Liubei Rende (phase-scoped): total cards given in this Play phase.
    pub rende_given_count: u8,
    /// Jie Liubei Rende (phase-scoped): whether the virtual basic card has already been used.
    pub rende_virtual_used: bool,
    /// Jie Liubei Jijiang (phase-scoped): locked for remainder of Play phase after active all-pass.
    pub jijiang_locked_in_play: bool,
    pub limited_used_mask: u32,
    pub phase_skill_used_mask: u32,
    pub turn_skill_used_mask: u32,
    pub hand_limit_turn_delta: i8,
    pub exempt_from_hand_limit: CardMask,
    pub skip_phases_mask: u8,
    /// Optional declarative skills attached directly (used for rule hooks & test seams).
    pub extra_skills: FixedVec<SkillId, 4>,
}

impl Default for PlayerState {
    fn default() -> Self {
        Self::new(Seat(0), Role::Lord, GeneralId(0))
    }
}

impl PlayerState {
    pub fn new(seat: Seat, role: Role, general: GeneralId) -> Self {
        let def = general_def(general);
        let lord_bonus = if role == Role::Lord { 1 } else { 0 };
        let max_hp = def.max_hp + lord_bonus;
        Self {
            seat,
            role,
            role_revealed: role == Role::Lord,
            general,
            general_picked: true,
            general_revealed: true,
            kingdom: def.kingdom,
            gender: def.gender,
            hp: max_hp,
            max_hp,
            alive: true,
            chained: false,
            turned_over: false,
            drunk: false,
            alcohol_used_in_play: 0,
            slash_used_in_play: 0,
            skills_sealed_until_turn_end: false,
            hand_cards_banned_until_turn_end: false,
            yijue_heart_slash_from_mask: 0,
            paoxiao_pending_bonus: 0,
            zhaxiang_slash_bonus: 0,
            tianyi_state: TianyiState::None,
            rende_given_targets_mask: 0,
            rende_given_count: 0,
            rende_virtual_used: false,
            jijiang_locked_in_play: false,
            limited_used_mask: 0,
            phase_skill_used_mask: 0,
            turn_skill_used_mask: 0,
            hand_limit_turn_delta: 0,
            exempt_from_hand_limit: CardMask::EMPTY,
            skip_phases_mask: 0,
            extra_skills: FixedVec::new(),
        }
    }

    pub fn new_undrafted(seat: Seat, role: Role) -> Self {
        Self {
            seat,
            role,
            role_revealed: role == Role::Lord,
            general: GeneralId(0),
            general_picked: false,
            general_revealed: false,
            kingdom: Kingdom::Wei,
            gender: Gender::Male,
            hp: 0,
            max_hp: 0,
            alive: true,
            chained: false,
            turned_over: false,
            drunk: false,
            alcohol_used_in_play: 0,
            slash_used_in_play: 0,
            skills_sealed_until_turn_end: false,
            hand_cards_banned_until_turn_end: false,
            yijue_heart_slash_from_mask: 0,
            paoxiao_pending_bonus: 0,
            zhaxiang_slash_bonus: 0,
            tianyi_state: TianyiState::None,
            rende_given_targets_mask: 0,
            rende_given_count: 0,
            rende_virtual_used: false,
            jijiang_locked_in_play: false,
            limited_used_mask: 0,
            phase_skill_used_mask: 0,
            turn_skill_used_mask: 0,
            hand_limit_turn_delta: 0,
            exempt_from_hand_limit: CardMask::EMPTY,
            skip_phases_mask: 0,
            extra_skills: FixedVec::new(),
        }
    }

    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_u8(self.seat.0);
        h.write_u8(self.role as u8);
        h.write_bool(self.role_revealed);
        h.write_u8(self.general.0);
        h.write_bool(self.general_picked);
        h.write_bool(self.general_revealed);
        h.write_u8(self.kingdom as u8);
        h.write_u8(self.gender as u8);
        h.write_i8(self.hp);
        h.write_i8(self.max_hp);
        h.write_bool(self.alive);
        h.write_bool(self.chained);
        h.write_bool(self.turned_over);
        h.write_bool(self.drunk);
        h.write_u8(self.alcohol_used_in_play);
        h.write_u8(self.slash_used_in_play);
        h.write_bool(self.skills_sealed_until_turn_end);
        h.write_bool(self.hand_cards_banned_until_turn_end);
        h.write_u8(self.yijue_heart_slash_from_mask);
        h.write_u8(self.paoxiao_pending_bonus);
        h.write_u8(self.zhaxiang_slash_bonus);
        h.write_u8(self.tianyi_state as u8);
        h.write_u8(self.rende_given_targets_mask);
        h.write_u8(self.rende_given_count);
        h.write_bool(self.rende_virtual_used);
        h.write_bool(self.jijiang_locked_in_play);
        h.write_u32(self.limited_used_mask);
        h.write_u32(self.phase_skill_used_mask);
        h.write_u32(self.turn_skill_used_mask);
        h.write_i8(self.hand_limit_turn_delta);
        for w in self.exempt_from_hand_limit.words() {
            h.write_u64(w);
        }
        h.write_u8(self.skip_phases_mask);
        h.write_u8(self.extra_skills.len() as u8);
        for &s in self.extra_skills.iter() {
            h.write_u16(s as u16);
        }
    }
}

/// 7 mutually exclusive card zones backed by a single source-of-truth location table `card_zone[160]`.
/// All container fields are `pub(crate)` so external callers cannot break 160-card conservation.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct CardZones {
    pub(crate) card_zone: [Zone; CARD_COUNT],
    /// Ordered draw pile: index 0 is the TOP of the draw pile (next card drawn).
    pub(crate) draw_pile: FixedVec<CardId, CARD_COUNT>,
    /// Ordered discard pile: last element is the most recently discarded card.
    pub(crate) discard_pile: FixedVec<CardId, CARD_COUNT>,
    pub(crate) processing_zone: FixedVec<CardId, 32>,
    /// Optional logical `Virtual Card` kind for cards currently residing in `ProcessingZone`.
    pub(crate) processing_virtual_as: [Option<CardKind>; CARD_COUNT],
    pub(crate) hands: [FixedVec<CardId, CARD_COUNT>; SEAT_COUNT as usize],
    pub(crate) equips: [[Option<CardId>; 4]; SEAT_COUNT as usize],
    /// LIFO judge zones: last element is judged first.
    pub(crate) judge_zones: [FixedVec<JudgeCard, 4>; SEAT_COUNT as usize],
    /// Ordered physical cards currently residing in any `SpecialPile(seat, kind)`.
    pub(crate) special_pile_cards: FixedVec<CardId, CARD_COUNT>,
}

impl Default for CardZones {
    fn default() -> Self {
        Self::new_all_in_draw_pile()
    }
}

impl CardZones {
    pub fn new_all_in_draw_pile() -> Self {
        let mut draw_pile = FixedVec::new();
        for id in 0..CARD_COUNT {
            draw_pile.push(CardId(id as u8));
        }
        Self {
            card_zone: [Zone::DrawPile; CARD_COUNT],
            draw_pile,
            discard_pile: FixedVec::new(),
            processing_zone: FixedVec::new(),
            processing_virtual_as: [None; CARD_COUNT],
            hands: [FixedVec::new(); SEAT_COUNT as usize],
            equips: [[None; 4]; SEAT_COUNT as usize],
            judge_zones: [FixedVec::new(); SEAT_COUNT as usize],
            special_pile_cards: FixedVec::new(),
        }
    }

    #[inline]
    pub fn zone_of(&self, card_id: CardId) -> Zone {
        self.card_zone[card_id.index()]
    }

    #[inline]
    pub(crate) fn try_zone_of(&self, card_id: CardId) -> Option<Zone> {
        self.card_zone.get(card_id.index()).copied()
    }

    #[inline]
    pub fn processing_virtual_as(&self, card_id: CardId) -> Option<CardKind> {
        self.processing_virtual_as[card_id.index()]
    }

    #[inline]
    pub(crate) fn set_processing_virtual_as(
        &mut self,
        card_id: CardId,
        virtual_as: Option<CardKind>,
    ) {
        if self.card_zone[card_id.index()] == Zone::ProcessingZone {
            self.processing_virtual_as[card_id.index()] = virtual_as;
        }
    }

    pub fn draw_pile(&self) -> &[CardId] {
        self.draw_pile.as_slice()
    }

    pub fn discard_pile(&self) -> &[CardId] {
        self.discard_pile.as_slice()
    }

    pub fn processing_zone(&self) -> &[CardId] {
        self.processing_zone.as_slice()
    }

    pub fn special_pile_cards(&self) -> &[CardId] {
        self.special_pile_cards.as_slice()
    }

    pub fn hand(&self, seat: Seat) -> &[CardId] {
        self.hands[seat.index()].as_slice()
    }

    pub fn equip(&self, seat: Seat, slot: EquipSlot) -> Option<CardId> {
        self.equips[seat.index()][slot.index()]
    }

    pub fn judge_zone(&self, seat: Seat) -> &[JudgeCard] {
        self.judge_zones[seat.index()].as_slice()
    }

    pub fn special_pile_iter(
        &self,
        seat: Seat,
        kind: SpecialPileKind,
    ) -> impl Iterator<Item = CardId> + '_ {
        self.special_pile_cards
            .iter()
            .copied()
            .filter(move |&id| self.card_zone[id.index()] == Zone::SpecialPile(seat, kind))
    }

    pub fn special_pile_count(&self, seat: Seat, kind: SpecialPileKind) -> usize {
        self.special_pile_iter(seat, kind).count()
    }

    /// Low-level atomic relocation of a single card from its current zone to `to`.
    /// Updates both the source container, destination container, and `card_zone[card_id]`.
    pub(crate) fn relocate_card_raw(
        &mut self,
        card_id: CardId,
        to: Zone,
        judge_virtual_as: Option<CardKind>,
    ) {
        let from = self.card_zone[card_id.index()];
        if from == to {
            return;
        }
        self.remove_from_zone(card_id, from);
        self.insert_into_zone(card_id, to, judge_virtual_as);
        self.card_zone[card_id.index()] = to;
    }

    fn remove_from_zone(&mut self, card_id: CardId, zone: Zone) {
        let removed = match zone {
            Zone::DrawPile => self.draw_pile.remove_first(&card_id),
            Zone::DiscardPile => self.discard_pile.remove_first(&card_id),
            Zone::ProcessingZone => {
                self.processing_virtual_as[card_id.index()] = None;
                self.processing_zone.remove_first(&card_id)
            }
            Zone::Hand(s) => self.hands[s.index()].remove_first(&card_id),
            Zone::EquipmentZone(s, slot) => {
                if self.equips[s.index()][slot.index()] == Some(card_id) {
                    self.equips[s.index()][slot.index()] = None;
                    true
                } else {
                    false
                }
            }
            Zone::JudgeZone(s) => {
                if let Some(pos) = self.judge_zones[s.index()]
                    .iter()
                    .position(|jc| jc.card_id == card_id)
                {
                    self.judge_zones[s.index()].remove(pos);
                    true
                } else {
                    false
                }
            }
            Zone::SpecialPile(_, _) => self.special_pile_cards.remove_first(&card_id),
        };
        debug_assert!(
            removed,
            "card {:?} missing from expected zone {:?}",
            card_id, zone
        );
    }

    fn insert_into_zone(
        &mut self,
        card_id: CardId,
        zone: Zone,
        judge_virtual_as: Option<CardKind>,
    ) {
        match zone {
            Zone::DrawPile => self.draw_pile.push(card_id),
            Zone::DiscardPile => self.discard_pile.push(card_id),
            Zone::ProcessingZone => {
                self.processing_zone.push(card_id);
                self.processing_virtual_as[card_id.index()] = judge_virtual_as;
            }
            Zone::Hand(s) => self.hands[s.index()].push(card_id),
            Zone::EquipmentZone(s, slot) => {
                debug_assert!(
                    self.equips[s.index()][slot.index()].is_none(),
                    "equip slot {:?} on {:?} already occupied",
                    slot,
                    s
                );
                self.equips[s.index()][slot.index()] = Some(card_id);
            }
            Zone::JudgeZone(s) => {
                let virtual_as = judge_virtual_as.unwrap_or_else(|| card_def(card_id).kind);
                self.judge_zones[s.index()].push(JudgeCard {
                    card_id,
                    virtual_as,
                });
            }
            Zone::SpecialPile(_, _) => self.special_pile_cards.push(card_id),
        }
    }

    pub(crate) fn pin_to_draw_pile_top(&mut self, card_id: CardId) {
        let from = self.card_zone[card_id.index()];
        self.remove_from_zone(card_id, from);
        self.draw_pile.insert(0, card_id);
        self.card_zone[card_id.index()] = Zone::DrawPile;
    }

    /// Atomically gather all hidden cards (unknown hands, hidden `SpecialPile`s of any kind,
    /// and non-pinned `DrawPile` cards), redistribute them while keeping `pinned_draw_pile` fixed
    /// at the top of `DrawPile` and preserving exact zone counts and the 160-card `card_zone`
    /// bijection, and return the count of redistributed hand cards per seat.
    pub(crate) fn resample_hidden_zones<R, FK, FS, FP>(
        &mut self,
        is_hand_known: FK,
        is_special_visible: FS,
        pinned_draw_pile: &[CardId],
        mut pick_hand_card: FP,
        rng: &mut R,
    ) -> [usize; SEAT_COUNT as usize]
    where
        R: rand_core::RngCore,
        FK: Fn(Seat) -> bool,
        FS: Fn(Seat, SpecialPileKind) -> bool,
        FP: FnMut(&mut FixedVec<CardId, CARD_COUNT>, Seat, &mut R) -> CardId,
    {
        let mut pool: FixedVec<CardId, CARD_COUNT> = FixedVec::new();
        let mut hidden_hand_counts = [0usize; SEAT_COUNT as usize];

        for s in 0..usize::from(SEAT_COUNT) {
            let seat = Seat(s as u8);
            if !is_hand_known(seat) {
                hidden_hand_counts[s] = self.hands[s].len();
                for &c in self.hands[s].iter() {
                    pool.push(c);
                }
                self.hands[s].clear();
            }
        }

        let mut hidden_special_slots: FixedVec<(Seat, SpecialPileKind), CARD_COUNT> =
            FixedVec::new();
        let mut kept_special: FixedVec<CardId, CARD_COUNT> = FixedVec::new();
        for &c in self.special_pile_cards.iter() {
            if let Zone::SpecialPile(owner, kind) = self.card_zone[c.index()] {
                if is_special_visible(owner, kind) {
                    kept_special.push(c);
                } else {
                    hidden_special_slots.push((owner, kind));
                    pool.push(c);
                }
            }
        }
        self.special_pile_cards = kept_special;

        let mut pinned_mask = CardMask::EMPTY;
        let mut pinned: FixedVec<CardId, 8> = FixedVec::new();
        for &c in pinned_draw_pile {
            if self.card_zone[c.index()] == Zone::DrawPile
                && !pinned_mask.contains(c)
                && pinned.try_push(c)
            {
                pinned_mask.insert(c);
            }
        }

        for &c in self.draw_pile.iter() {
            if !pinned_mask.contains(c) {
                pool.push(c);
            }
        }
        self.draw_pile.clear();

        let mut seat_order: [usize; SEAT_COUNT as usize] = core::array::from_fn(|i| i);
        crate::rng::shuffle_slice(&mut seat_order, rng);
        for s_idx in seat_order {
            let need = hidden_hand_counts[s_idx];
            if need == 0 {
                continue;
            }
            let seat = Seat(s_idx as u8);
            for _ in 0..need {
                let card = pick_hand_card(&mut pool, seat, rng);
                self.hands[s_idx].push(card);
                self.card_zone[card.index()] = Zone::Hand(seat);
            }
        }

        crate::rng::shuffle_slice(pool.as_mut_slice(), rng);

        for &(seat, kind) in hidden_special_slots.iter() {
            let card = pool.pop().expect("pool count matches hidden zones");
            self.special_pile_cards.push(card);
            self.card_zone[card.index()] = Zone::SpecialPile(seat, kind);
        }

        for &card in pinned.iter() {
            self.draw_pile.push(card);
            self.card_zone[card.index()] = Zone::DrawPile;
        }
        while let Some(card) = pool.pop() {
            self.draw_pile.push(card);
            self.card_zone[card.index()] = Zone::DrawPile;
        }

        hidden_hand_counts
    }

    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_u16(self.draw_pile.len() as u16);
        for &c in self.draw_pile.iter() {
            h.write_u8(c.0);
        }
        h.write_u16(self.discard_pile.len() as u16);
        for &c in self.discard_pile.iter() {
            h.write_u8(c.0);
        }
        h.write_u16(self.processing_zone.len() as u16);
        for &c in self.processing_zone.iter() {
            h.write_u8(c.0);
            match self.processing_virtual_as[c.index()] {
                Some(k) => {
                    h.write_u8(1);
                    h.write_u8(k as u8);
                }
                None => h.write_u8(0),
            }
        }
        for seat in 0..usize::from(SEAT_COUNT) {
            h.write_u16(self.hands[seat].len() as u16);
            for &c in self.hands[seat].iter() {
                h.write_u8(c.0);
            }
            for equip in &self.equips[seat] {
                match equip {
                    Some(c) => {
                        h.write_u8(1);
                        h.write_u8(c.0);
                    }
                    None => h.write_u8(0),
                }
            }
            h.write_u8(self.judge_zones[seat].len() as u8);
            for jc in self.judge_zones[seat].iter() {
                h.write_u8(jc.card_id.0);
                h.write_u8(jc.virtual_as as u8);
            }
        }
        h.write_u16(self.special_pile_cards.len() as u16);
        for &c in self.special_pile_cards.iter() {
            h.write_u8(c.0);
            hash_zone(self.card_zone[c.index()], h);
        }
    }
}

pub(crate) fn hash_zone(zone: Zone, h: &mut StableHasher) {
    match zone {
        Zone::DrawPile => h.write_u8(0),
        Zone::DiscardPile => h.write_u8(1),
        Zone::ProcessingZone => h.write_u8(2),
        Zone::Hand(s) => {
            h.write_u8(3);
            h.write_u8(s.0);
        }
        Zone::EquipmentZone(s, slot) => {
            h.write_u8(4);
            h.write_u8(s.0);
            h.write_u8(slot as u8);
        }
        Zone::JudgeZone(s) => {
            h.write_u8(5);
            h.write_u8(s.0);
        }
        Zone::SpecialPile(s, kind) => {
            h.write_u8(6);
            h.write_u8(s.0);
            h.write_u8(kind as u8);
        }
    }
}

/// Compact 1-byte bijective encoding of `Zone` so `MoveEntry` fits in 4 bytes and
/// `MoveBatch` can hold all `CARD_COUNT` (160) cards atomically within the 10 KiB `GameState` budget.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct PackedZone(u8);

impl PackedZone {
    #[inline]
    pub const fn pack(zone: Zone) -> Self {
        let code = match zone {
            Zone::DrawPile => 0,
            Zone::DiscardPile => 1,
            Zone::ProcessingZone => 2,
            Zone::Hand(s) => 3 + s.0,
            Zone::EquipmentZone(s, slot) => 11 + s.0 * 4 + (slot.index() as u8),
            Zone::JudgeZone(s) => 43 + s.0,
            Zone::SpecialPile(s, SpecialPileKind::Qianxun) => 51 + s.0,
            Zone::SpecialPile(s, SpecialPileKind::PublicPile) => 59 + s.0,
        };
        Self(code)
    }

    #[inline]
    pub const fn unpack(self) -> Zone {
        match self.0 {
            0 => Zone::DrawPile,
            1 => Zone::DiscardPile,
            2 => Zone::ProcessingZone,
            3..=10 => Zone::Hand(Seat(self.0 - 3)),
            11..=42 => {
                let rel = self.0 - 11;
                let seat = Seat(rel / 4);
                let slot = EquipSlot::ALL[(rel % 4) as usize];
                Zone::EquipmentZone(seat, slot)
            }
            43..=50 => Zone::JudgeZone(Seat(self.0 - 43)),
            51..=58 => Zone::SpecialPile(Seat(self.0 - 51), SpecialPileKind::Qianxun),
            59..=66 => Zone::SpecialPile(Seat(self.0 - 59), SpecialPileKind::PublicPile),
            _ => Zone::DrawPile,
        }
    }
}

/// Entry in a unified `MoveCards` batch (4 bytes compact POD).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct MoveEntry {
    pub card_id: CardId,
    expected_from: PackedZone,
    to: PackedZone,
    pub judge_virtual_as: Option<CardKind>,
}

impl MoveEntry {
    #[inline]
    pub const fn new(
        card_id: CardId,
        expected_from: Zone,
        to: Zone,
        judge_virtual_as: Option<CardKind>,
    ) -> Self {
        Self {
            card_id,
            expected_from: PackedZone::pack(expected_from),
            to: PackedZone::pack(to),
            judge_virtual_as,
        }
    }

    #[inline]
    pub const fn expected_from(&self) -> Zone {
        self.expected_from.unpack()
    }

    #[inline]
    pub const fn to(&self) -> Zone {
        self.to.unpack()
    }
}

/// Pooled `MoveBatch` stored on `GameState` so `MoveCardsFrame` stays compact.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct MoveBatch {
    pub in_use: bool,
    pub reason: MoveReason,
    pub actor: Option<Seat>,
    /// When `true`, entries targeting `Zone::DrawPile` are placed at the TOP of `DrawPile`
    /// (`draw_pile[0]`) instead of the bottom.
    pub to_draw_pile_top: bool,
    pub entries: FixedVec<MoveEntry, MOVE_BATCH_MAX_CARDS>,
}

impl MoveBatch {
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_bool(self.in_use);
        if !self.in_use {
            return;
        }
        h.write_u8(self.reason as u8);
        match self.actor {
            Some(s) => {
                h.write_u8(1);
                h.write_u8(s.0);
            }
            None => h.write_u8(0),
        }
        h.write_bool(self.to_draw_pile_top);
        h.write_u8(self.entries.len() as u8);
        for e in self.entries.iter() {
            h.write_u8(e.card_id.0);
            hash_zone(e.expected_from(), h);
            hash_zone(e.to(), h);
            match e.judge_virtual_as {
                Some(k) => {
                    h.write_u8(1);
                    h.write_u8(k as u8);
                }
                None => h.write_u8(0),
            }
        }
    }
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum DraftStage {
    #[default]
    LordPick,
    OthersPick {
        next_seat: u8,
    },
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct DraftFrame {
    pub stage: DraftStage,
    pub lord_candidates: [GeneralId; 5],
    pub lord_general: GeneralId,
    pub other_pools: [[GeneralId; 3]; 7],
    pub picked_mask: u8,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum TurnStage {
    #[default]
    Start,
    RunPhase(Phase),
    End,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct TurnFrame {
    pub seat: Seat,
    pub stage: TurnStage,
    pub turn_end_triggered: bool,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum PhaseStage {
    #[default]
    Enter,
    Execute,
    AwaitAction,
    Exit,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct PhaseFrame {
    pub seat: Seat,
    pub phase: Phase,
    pub stage: PhaseStage,
    pub draw_count: u8,
    pub draw_count_checked: bool,
    /// Number of hand cards required to be discarded during `Phase::Discard`.
    pub discard_required: u8,
    /// Delayed-trick physical cards already judged during this `Phase::Judge`
    /// (prevents infinite re-judging if Lightning wraps back to self).
    pub judged_cards: FixedVec<CardId, 4>,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum MoveStage {
    #[default]
    BeforeTrigger,
    ExecuteMove,
    AfterTrigger,
    Cleanup,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct MoveCardsFrame {
    pub batch_idx: u8,
    pub stage: MoveStage,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum TriggerStage {
    #[default]
    PreRefresh,
    MainScan,
    AwaitChoice,
    PostCleanup,
}

/// 3-stage `TriggerWindow` continuation frame (`General > Equipment > Rule` x `Seat Order`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct TriggerWindowFrame {
    pub timing: Timing,
    pub origin_seat: Seat,
    pub stage: TriggerStage,
    pub bucket_idx: u8,
    pub seat_offset: u8,
    /// Bitmask of skills already resolved or declined for the current `(bucket, seat)` scan.
    pub resolved_mask: u16,
    /// Number of times the current repeatable skill (e.g. Fankui/Yiji/Jieming/Xiaoji/Zhaxiang) has triggered.
    pub repeat_count: u8,
    /// Optional index into `move_batches` when `timing == BeforeCardsMove` or `AfterCardsMove`.
    pub move_batch_idx: Option<u8>,
    /// Stack index of the originating frame that opened this `TriggerWindow`.
    /// Scopes skill condition/effect lookups so nested `Timing` windows cannot clobber outer frames.
    pub subject_frame_idx: Option<u8>,
}

pub const EQUIP_SLOT_ALL_MASK: u8 = crate::types::EquipSlotMask::ALL.bits();
pub const EQUIP_SLOT_HORSES_MASK: u8 = crate::types::EquipSlotMask::HORSES.bits();

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum ChooseZoneStage {
    #[default]
    Prompt,
    Resolved,
}

/// Blind-pick `ChooseZoneCard` continuation frame (reused by Snatch, Dismantlement, IceSword, KylinBow, etc.).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ChooseZoneCardFrame {
    pub chooser: Seat,
    pub target: Seat,
    pub allow_hand: bool,
    pub allow_equip: bool,
    pub allow_judge: bool,
    pub equip_slot_mask: u8,
    pub destination: Zone,
    pub move_reason: MoveReason,
    pub reason: ChooseZoneReason,
    pub stage: ChooseZoneStage,
    pub picked_card: Option<CardId>,
}

impl Default for ChooseZoneCardFrame {
    fn default() -> Self {
        Self {
            chooser: Seat(0),
            target: Seat(0),
            allow_hand: false,
            allow_equip: false,
            allow_judge: false,
            equip_slot_mask: EQUIP_SLOT_ALL_MASK,
            reason: ChooseZoneReason::SkillPick,
            destination: Zone::DiscardPile,
            move_reason: MoveReason::Discard,
            stage: ChooseZoneStage::Prompt,
            picked_card: None,
        }
    }
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct CleanupBarrierFrame {
    pub label_id: u8,
    pub flush_processing: bool,
    pub return_qianxun_seat: Option<Seat>,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum SlashStage {
    #[default]
    MoveToProcessing,
    TargetSpecified,
    TargetConfirmed,
    AwaitJink,
    AfterJink,
    Cleanup,
}

/// Explicit continuation frame for Normal / Fire / Thunder Slash resolution.
/// Pre-wired with `drunk_bonus`, `ignore_armor`, `is_followup`, `jink_required`, and multi-target
/// fields so M1-6/M1-7 weapons & armors and M2 skills plug in cleanly.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct SlashFrame {
    pub user: Seat,
    pub targets: FixedVec<Seat, 8>,
    pub target_idx: u8,
    pub card_play: CardPlay,
    pub stage: SlashStage,
    pub drunk_bonus: bool,
    pub ignore_armor: bool,
    pub is_followup: bool,
    pub jink_required: u8,
    pub jinks_used: u8,
    pub dodged: bool,
    pub cancel_current_target: bool,
    pub offset_checked: bool,
    pub cannot_jink: bool,
    pub target_transferred: bool,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum BasicEffectKind {
    #[default]
    CleanupOnly,
    Heal {
        amount: u8,
    },
    DrinkDrunk,
    Draw {
        count: u8,
    },
}

/// Lightweight continuation frame for resolving Peach, Alcohol, or post-ProcessingZone card cleanup.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct BasicEffectFrame {
    pub actor: Seat,
    pub target: Seat,
    pub kind: BasicEffectKind,
    pub cards: FixedVec<CardId, 4>,
    pub card_play: CardPlay,
    pub from_hand: bool,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum DamageStage {
    #[default]
    BeforeDamage,
    Modify,
    Taken,
    ApplyHp,
    AfterDamageDealt,
    AfterDamaged,
    ChainPropagate,
}

/// Explicit continuation frame for the `Damage` pipeline (distinct from `LoseHp`).
/// Pre-wired with `prevented`, `ignore_armor`, `is_chained_propagation`, `was_chained_origin`,
/// and `from_card` hooks for M1-5 iron-chain conduction and M1-6/M1-7 equipment modifiers.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct DamageFrame {
    pub source: Option<Seat>,
    pub target: Seat,
    pub amount: u8,
    pub element: DamageElement,
    pub stage: DamageStage,
    pub prevented: bool,
    pub ignore_armor: bool,
    pub is_chained_propagation: bool,
    pub was_chained_origin: bool,
    pub from_card: Option<CardPlay>,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum LoseHpStage {
    #[default]
    Apply,
    AfterLoseHp,
    Done,
}

/// Explicit continuation frame for `LoseHp` (bypasses all `Damage` prevention/modifiers/chain/hurt timings).
/// Runs Dying rescue before triggering `Timing::AfterLoseHp` if the target survives.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct LoseHpFrame {
    pub target: Seat,
    pub amount: u8,
    pub stage: LoseHpStage,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum DyingStage {
    #[default]
    Enter,
    AskNext,
}

/// Explicit continuation frame for sequential `Seat Order` Dying rescue with single-seat consecutive rescue.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct DyingFrame {
    pub dying_seat: Seat,
    pub damage_source: Option<Seat>,
    pub origin_seat: Seat,
    pub seat_offset: u8,
    pub stage: DyingStage,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum DeathStage {
    #[default]
    RevealAndCheckWin,
    BeforeDeathHook,
    DiscardDeadCards,
    AfterDeathHook,
    RewardsAndPenalties,
    LordPenaltyDiscard,
    Finalize,
}

/// Explicit continuation frame for Death resolution:
/// Role reveal -> Win priority check -> BeforeDeath hooks -> Discard all dead seat cards ->
/// AfterDeath hooks -> Kill rewards / Lord penalty -> Active-turn LIFO cascade interruption.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct DeathFrame {
    pub dead_seat: Seat,
    pub killer: Option<Seat>,
    pub stage: DeathStage,
}

/// Structured outcome delivered by a completed `NullifyFrame` window.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct NullifyOutcome {
    pub was_nullified: bool,
    pub depth: u8,
}

/// Explicit continuation frame for arbitrary-depth nested Nullification (reusable across
/// delayed tricks, single-target tricks, and per-target multi-target tricks).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct NullifyFrame {
    pub trick_kind: CardKind,
    pub source_seat: Option<Seat>,
    pub target_seat: Option<Seat>,
    pub origin_seat: Seat,
    pub seat_offset: u8,
    pub depth: u8,
    pub currently_effective: bool,
    pub last_user: Option<Seat>,
    pub last_used_card: Option<CardId>,
    pub last_from_hand: bool,
    pub in_flight_cards: FixedVec<CardId, 16>,
}

/// Structured outcome delivered by a completed `JudgeFrame` window.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct JudgeResult {
    pub card_id: CardId,
    pub suit: Suit,
    pub rank: Rank,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum JudgeStage {
    #[default]
    FlipCard,
    EmitStartedAndRetrial,
    Resolve,
    Cleanup,
}

/// Explicit continuation frame for generic `Judge` with single-pass once-per-seat `JudgeRetrial`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct JudgeFrame {
    pub seat: Seat,
    pub stage: JudgeStage,
    pub card_id: Option<CardId>,
    /// Bitmask (`1 << seat.0`) of seats that have already retried this judge window.
    pub retried_seats: u8,
    pub result: Option<JudgeResult>,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum RetrialMode {
    /// Old judge card moves to `DiscardPile` (e.g. Guicai).
    #[default]
    ReplaceToDiscard,
    /// Retrier obtains the old judge card to `Hand` (e.g. Guidao).
    ReplaceAndObtainOld,
}

/// Interactive card-selection frame for a single retrial skill invocation.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct RetrialFrame {
    pub retrier: Seat,
    pub mode: RetrialMode,
    pub black_only: bool,
    pub allow_equip: bool,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum DelayedTrickStage {
    #[default]
    Nullify,
    Judge,
    Resolve,
    Cleanup,
}

/// Explicit continuation frame for resolving one delayed trick popped LIFO in `Phase::Judge`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct DelayedTrickFrame {
    pub seat: Seat,
    pub card_id: CardId,
    pub virtual_as: CardKind,
    pub stage: DelayedTrickStage,
    pub nullified: bool,
    pub before_effect_checked: bool,
    pub judge_result: Option<JudgeResult>,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum EightDiagramStage {
    #[default]
    AskTrigger,
    Resolve,
}

/// Reusable continuation frame for optional `EightDiagram` armor trigger (`Use` or `Respond` Jink).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct EightDiagramFrame {
    pub seat: Seat,
    pub respond_kind: RespondKind,
    pub stage: EightDiagramStage,
    pub judge_result: Option<JudgeResult>,
}

impl Default for EightDiagramFrame {
    fn default() -> Self {
        Self {
            seat: Seat(0),
            respond_kind: RespondKind::Use,
            stage: EightDiagramStage::AskTrigger,
            judge_result: None,
        }
    }
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum MultiTrickStage {
    #[default]
    MoveToProcessing,
    TargetSpecified,
    RevealAmazingGrace,
    TargetConfirmed,
    Nullify,
    Effect,
    Cleanup,
}

/// Explicit continuation frame for multi-target normal tricks (`SavageAssault`, `ArcheryAttack`,
/// `PeachGarden`, `AmazingGrace`) and `IronChain` `Use` (M1-5 / #25).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct MultiTrickFrame {
    pub user: Seat,
    pub card_play: CardPlay,
    pub targets: FixedVec<Seat, 8>,
    pub target_idx: u8,
    pub initial_target_count: u8,
    pub stage: MultiTrickStage,
    pub current_target_nullified: bool,
    pub cancel_current_target: bool,
    pub before_effect_checked: bool,
    /// Revealed public cards in `ProcessingZone` for `AmazingGrace`.
    pub amazing_grace_pool: FixedVec<CardId, 8>,
}

/// Explicit continuation frame for elemental (`Fire` / `Thunder`) `Chained` damage conduction
/// in strict `Seat Order` starting from `state.active_turn_seat` (M1-5 / #25).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct ChainPropagateFrame {
    pub source: Option<Seat>,
    pub amount: u8,
    pub element: DamageElement,
    pub from_card: Option<CardPlay>,
    pub origin_seat: Seat,
    pub seat_offset: u8,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum SingleTrickStage {
    #[default]
    CardUsing,
    TargetSpecified,
    TargetConfirmed,
    Nullify,
    Resolve,
    DuelAwaitSlash {
        responder: Seat,
        opponent: Seat,
        slashes_responded: u8,
    },
    CollateralAwaitSlash,
    FireAttackAwaitShow,
    FireAttackAwaitDiscard {
        shown_suit: Suit,
    },
    FireAttackApplyDamage,
    Cleanup,
}

/// Explicit continuation frame for single-target normal tricks
/// (ExNihilo, Dismantlement, Snatch, Duel, Collateral, FireAttack).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct SingleTrickFrame {
    pub user: Seat,
    pub target: Seat,
    /// Second ordered target for Collateral (`victim_seat`), `None` for other tricks.
    pub secondary_target: Option<Seat>,
    pub card_play: CardPlay,
    pub stage: SingleTrickStage,
    pub nullified: bool,
    pub skip_nullify: bool,
    pub before_effect_checked: bool,
    pub duel_slashes_required_by_target: u8,
    pub duel_slashes_required_by_user: u8,
}

/// Structured outcome delivered by a completed `PindianFrame` window.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct PindianOutcome {
    pub initiator: Seat,
    pub target: Seat,
    pub initiator_card: CardId,
    pub initiator_rank: Rank,
    pub target_card: CardId,
    pub target_rank: Rank,
    pub initiator_won: bool,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum PindianStage {
    #[default]
    PickInitiator,
    PickTarget,
    RevealMove,
    CompareAndResolve,
    Cleanup,
}

/// Explicit continuation frame for generic `Pindian` (secret pick -> simultaneous reveal -> compare -> discard).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct PindianFrame {
    pub initiator: Seat,
    pub target: Seat,
    pub initiator_card: Option<CardId>,
    pub target_card: Option<CardId>,
    pub stage: PindianStage,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum RequestCardKind {
    #[default]
    Slash,
    Jink,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum RequestCardStage {
    #[default]
    CheckLordChain,
    CheckArmor,
    AwaitCard,
}

/// Unified single-seat continuation frame for requesting a `Slash` or `Jink` via `RespondCard`
/// (`Use` / `Respond` / `Discard`), absorbing `LordChain`, `EightDiagram`/`Bazhen`,
/// `Virtual Card` conversion skills, and `Processing Zone` cleanup.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct RequestCardFrame {
    pub responder: Seat,
    pub card_kind: RequestCardKind,
    pub respond_kind: RespondKind,
    pub source_seat: Option<Seat>,
    pub target_seat: Option<Seat>,
    pub ignore_armor: bool,
    pub auto_consume: bool,
    pub allow_lord_chain: bool,
    pub lord_chain_tried: bool,
    pub stage: RequestCardStage,
}

impl Default for RequestCardFrame {
    fn default() -> Self {
        Self {
            responder: Seat(0),
            card_kind: RequestCardKind::Slash,
            respond_kind: RespondKind::Respond,
            source_seat: None,
            target_seat: None,
            ignore_armor: false,
            auto_consume: true,
            allow_lord_chain: true,
            lord_chain_tried: false,
            stage: RequestCardStage::CheckLordChain,
        }
    }
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum LordChainStage {
    #[default]
    AskTrigger,
    AskNext,
}

/// Reusable sequential faction response chain frame shared by Lord skills (`Hujia`, `Jijiang`).
/// Filters strictly by public `Kingdom` (never private hand) and delegates to child `RequestCardFrame`
/// with `allow_lord_chain = false` to allow nested armor/conversion skills while preventing recursion.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct LordChainFrame {
    pub skill_id: SkillId,
    pub lord: Seat,
    pub kingdom: Kingdom,
    pub card_kind: RequestCardKind,
    pub respond_kind: RespondKind,
    pub source_seat: Option<Seat>,
    pub target_seat: Option<Seat>,
    pub seat_offset: u8,
    pub from_play_phase: bool,
    pub play_targets: FixedVec<Seat, 8>,
    pub stage: LordChainStage,
}

impl Default for LordChainFrame {
    fn default() -> Self {
        Self {
            skill_id: SkillId::None,
            lord: Seat::LORD,
            kingdom: Kingdom::Wei,
            card_kind: RequestCardKind::Jink,
            respond_kind: RespondKind::Use,
            source_seat: None,
            target_seat: None,
            seat_offset: 1,
            from_play_phase: false,
            play_targets: FixedVec::new(),
            stage: LordChainStage::AskTrigger,
        }
    }
}

/// Typed target-zone discriminator for Zhang He's `Qiaobian` field-card move.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum QiaobianMoveKind {
    Equip(EquipSlot),
    Judge(CardKind),
}

/// Faction-scoped `Copy` continuation states for Wei multi-step `General` skills.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum WeiSkillState {
    YijiDistribute,
    TuxiSelectTargets {
        phase_frame_idx: Option<u8>,
    },
    TuxiPickLoop {
        targets: FixedVec<Seat, 8>,
        cursor: u8,
    },
    LuoshenStartJudge,
    LuoshenAwaitJudge,
    LuoshenAskContinue,
    LuoshenDone,
    QuhuAwaitPindian {
        target: Seat,
    },
    QuhuResolve {
        target: Seat,
        won: bool,
    },
    QuhuSelectVictim {
        target: Seat,
    },
    JiemingSelectTarget,
    FangzhuSelectTarget,
    QiaobianSelectDiscard {
        phase: Phase,
        phase_frame_idx: Option<u8>,
    },
    QiaobianDrawSelectTargets,
    QiaobianDrawPickLoop {
        targets: FixedVec<Seat, 8>,
        cursor: u8,
    },
    QiaobianMoveSelectSource,
    QiaobianMovePickCard {
        source: Seat,
    },
    QiaobianMoveSelectDest {
        source: Seat,
        card: CardId,
        kind: QiaobianMoveKind,
    },
}

impl WeiSkillState {
    #[inline]
    pub const fn skill_id(&self) -> SkillId {
        match self {
            Self::YijiDistribute => SkillId::Yiji,
            Self::TuxiSelectTargets { .. } | Self::TuxiPickLoop { .. } => SkillId::Tuxi,
            Self::LuoshenStartJudge
            | Self::LuoshenAwaitJudge
            | Self::LuoshenAskContinue
            | Self::LuoshenDone => SkillId::Luoshen,
            Self::QuhuAwaitPindian { .. }
            | Self::QuhuResolve { .. }
            | Self::QuhuSelectVictim { .. } => SkillId::Quhu,
            Self::JiemingSelectTarget => SkillId::Jieming,
            Self::FangzhuSelectTarget => SkillId::Fangzhu,
            Self::QiaobianSelectDiscard { .. }
            | Self::QiaobianDrawSelectTargets
            | Self::QiaobianDrawPickLoop { .. }
            | Self::QiaobianMoveSelectSource
            | Self::QiaobianMovePickCard { .. }
            | Self::QiaobianMoveSelectDest { .. } => SkillId::Qiaobian,
        }
    }

    fn hash_into(&self, h: &mut StableHasher) {
        match self {
            Self::YijiDistribute => h.write_u8(0),
            Self::TuxiSelectTargets { phase_frame_idx } => {
                h.write_u8(1);
                hash_opt_u8(*phase_frame_idx, h);
            }
            Self::TuxiPickLoop { targets, cursor } => {
                h.write_u8(2);
                hash_seat_vec(targets, h);
                h.write_u8(*cursor);
            }
            Self::LuoshenStartJudge => h.write_u8(3),
            Self::LuoshenAwaitJudge => h.write_u8(4),
            Self::LuoshenAskContinue => h.write_u8(5),
            Self::LuoshenDone => h.write_u8(6),
            Self::QuhuAwaitPindian { target } => {
                h.write_u8(7);
                h.write_u8(target.0);
            }
            Self::QuhuResolve { target, won } => {
                h.write_u8(8);
                h.write_u8(target.0);
                h.write_bool(*won);
            }
            Self::QuhuSelectVictim { target } => {
                h.write_u8(9);
                h.write_u8(target.0);
            }
            Self::JiemingSelectTarget => h.write_u8(10),
            Self::FangzhuSelectTarget => h.write_u8(11),
            Self::QiaobianSelectDiscard {
                phase,
                phase_frame_idx,
            } => {
                h.write_u8(12);
                h.write_u8(*phase as u8);
                hash_opt_u8(*phase_frame_idx, h);
            }
            Self::QiaobianDrawSelectTargets => h.write_u8(13),
            Self::QiaobianDrawPickLoop { targets, cursor } => {
                h.write_u8(14);
                hash_seat_vec(targets, h);
                h.write_u8(*cursor);
            }
            Self::QiaobianMoveSelectSource => h.write_u8(15),
            Self::QiaobianMovePickCard { source } => {
                h.write_u8(16);
                h.write_u8(source.0);
            }
            Self::QiaobianMoveSelectDest { source, card, kind } => {
                h.write_u8(17);
                h.write_u8(source.0);
                h.write_u8(card.0);
                match kind {
                    QiaobianMoveKind::Equip(slot) => {
                        h.write_u8(0);
                        h.write_u8(slot.index() as u8);
                    }
                    QiaobianMoveKind::Judge(virtual_as) => {
                        h.write_u8(1);
                        h.write_u8(*virtual_as as u8);
                    }
                }
            }
        }
    }
}

/// Faction-scoped `Copy` continuation states for Shu combat multi-step `General` skills.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ShuCombatSkillState {
    RendeChooseBasic,
    RendeSelectSlashTarget {
        slash_kind: CardKind,
    },
    YijueAwaitShow {
        target: Seat,
    },
    YijueCheckHeal {
        target: Seat,
    },
    YajiaoSameGive {
        card: CardId,
    },
    YajiaoDiffChoice {
        card: CardId,
    },
    TieqiAwaitJudge {
        target: Seat,
        slash_frame_idx: Option<u8>,
    },
    TieqiAwaitDiscard {
        target: Seat,
        suit: Suit,
        slash_frame_idx: Option<u8>,
    },
    TieqiDone,
}

impl ShuCombatSkillState {
    #[inline]
    pub const fn skill_id(&self) -> SkillId {
        match self {
            Self::RendeChooseBasic | Self::RendeSelectSlashTarget { .. } => SkillId::Rende,
            Self::YijueAwaitShow { .. } | Self::YijueCheckHeal { .. } => SkillId::Yijue,
            Self::YajiaoSameGive { .. } | Self::YajiaoDiffChoice { .. } => SkillId::Yajiao,
            Self::TieqiAwaitJudge { .. } | Self::TieqiAwaitDiscard { .. } | Self::TieqiDone => {
                SkillId::Tieqi
            }
        }
    }

    fn hash_into(&self, h: &mut StableHasher) {
        match self {
            Self::RendeChooseBasic => h.write_u8(0),
            Self::RendeSelectSlashTarget { slash_kind } => {
                h.write_u8(1);
                h.write_u8(*slash_kind as u8);
            }
            Self::YijueAwaitShow { target } => {
                h.write_u8(2);
                h.write_u8(target.0);
            }
            Self::YijueCheckHeal { target } => {
                h.write_u8(3);
                h.write_u8(target.0);
            }
            Self::YajiaoSameGive { card } => {
                h.write_u8(4);
                h.write_u8(card.0);
            }
            Self::YajiaoDiffChoice { card } => {
                h.write_u8(5);
                h.write_u8(card.0);
            }
            Self::TieqiAwaitJudge {
                target,
                slash_frame_idx,
            } => {
                h.write_u8(6);
                h.write_u8(target.0);
                hash_opt_u8(*slash_frame_idx, h);
            }
            Self::TieqiAwaitDiscard {
                target,
                suit,
                slash_frame_idx,
            } => {
                h.write_u8(7);
                h.write_u8(target.0);
                h.write_u8(*suit as u8);
                hash_opt_u8(*slash_frame_idx, h);
            }
            Self::TieqiDone => h.write_u8(8),
        }
    }
}

/// Faction-scoped `Copy` continuation states for Shu strategy multi-step `General` skills.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ShuStrategySkillState {
    Guanxing { pool: FixedVec<CardId, 8> },
    JizhiDraw,
    JizhiAwaitDiscard { card: CardId },
    NiepanDiscardAll,
    NiepanResetAndDraw,
    NiepanHeal,
}

impl ShuStrategySkillState {
    #[inline]
    pub const fn skill_id(&self) -> SkillId {
        match self {
            Self::Guanxing { .. } => SkillId::Guanxing,
            Self::JizhiDraw | Self::JizhiAwaitDiscard { .. } => SkillId::Jizhi,
            Self::NiepanDiscardAll | Self::NiepanResetAndDraw | Self::NiepanHeal => SkillId::Niepan,
        }
    }

    fn hash_into(&self, h: &mut StableHasher) {
        match self {
            Self::Guanxing { pool } => {
                h.write_u8(0);
                hash_card_vec(pool, h);
            }
            Self::JizhiDraw => h.write_u8(1),
            Self::JizhiAwaitDiscard { card } => {
                h.write_u8(2);
                h.write_u8(card.0);
            }
            Self::NiepanDiscardAll => h.write_u8(3),
            Self::NiepanResetAndDraw => h.write_u8(4),
            Self::NiepanHeal => h.write_u8(5),
        }
    }
}

/// Faction-scoped `Copy` continuation states for Wu offense multi-step `General` skills.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum WuOffenseSkillState {
    FenweiSelectTargets {
        trick_frame_idx: Option<u8>,
        max_count: u8,
        eligible: FixedVec<Seat, 8>,
    },
    FanjianChoice {
        target: Seat,
        shown_card: CardId,
    },
    LiuliSelectTarget {
        slash_frame_idx: Option<u8>,
        eligible: FixedVec<Seat, 8>,
    },
    LiuliSelectDiscard {
        slash_frame_idx: Option<u8>,
        new_target: Seat,
    },
}

impl WuOffenseSkillState {
    #[inline]
    pub const fn skill_id(&self) -> SkillId {
        match self {
            Self::FenweiSelectTargets { .. } => SkillId::Fenwei,
            Self::FanjianChoice { .. } => SkillId::Fanjian,
            Self::LiuliSelectTarget { .. } | Self::LiuliSelectDiscard { .. } => SkillId::Liuli,
        }
    }

    fn hash_into(&self, h: &mut StableHasher) {
        match self {
            Self::FenweiSelectTargets {
                trick_frame_idx,
                max_count,
                eligible,
            } => {
                h.write_u8(0);
                hash_opt_u8(*trick_frame_idx, h);
                h.write_u8(*max_count);
                hash_seat_vec(eligible, h);
            }
            Self::FanjianChoice { target, shown_card } => {
                h.write_u8(1);
                h.write_u8(target.0);
                h.write_u8(shown_card.0);
            }
            Self::LiuliSelectTarget {
                slash_frame_idx,
                eligible,
            } => {
                h.write_u8(2);
                hash_opt_u8(*slash_frame_idx, h);
                hash_seat_vec(eligible, h);
            }
            Self::LiuliSelectDiscard {
                slash_frame_idx,
                new_target,
            } => {
                h.write_u8(3);
                hash_opt_u8(*slash_frame_idx, h);
                h.write_u8(new_target.0);
            }
        }
    }
}

/// Faction-scoped `Copy` continuation states for Wu economy multi-step `General` skills.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum WuEconomySkillState {
    LianyingSelectTargets {
        max_targets: u8,
    },
    LianyingDrawNext {
        targets: FixedVec<Seat, 8>,
        cursor: u8,
    },
    JieyinHeal {
        target: Seat,
    },
    HaoshiDraw {
        draw_count: u8,
    },
    HaoshiCheckDistribute,
    HaoshiAwaitDistribute {
        eligible: FixedVec<Seat, 8>,
        assign_count: u8,
    },
    DimengSwapHands {
        first: Seat,
        second: Seat,
    },
    TianyiAwaitPindian,
}

impl WuEconomySkillState {
    #[inline]
    pub const fn skill_id(&self) -> SkillId {
        match self {
            Self::LianyingSelectTargets { .. } | Self::LianyingDrawNext { .. } => SkillId::Lianying,
            Self::JieyinHeal { .. } => SkillId::Jieyin,
            Self::HaoshiDraw { .. }
            | Self::HaoshiCheckDistribute
            | Self::HaoshiAwaitDistribute { .. } => SkillId::Haoshi,
            Self::DimengSwapHands { .. } => SkillId::Dimeng,
            Self::TianyiAwaitPindian => SkillId::Tianyi,
        }
    }

    fn hash_into(&self, h: &mut StableHasher) {
        match self {
            Self::LianyingSelectTargets { max_targets } => {
                h.write_u8(0);
                h.write_u8(*max_targets);
            }
            Self::LianyingDrawNext { targets, cursor } => {
                h.write_u8(1);
                hash_seat_vec(targets, h);
                h.write_u8(*cursor);
            }
            Self::JieyinHeal { target } => {
                h.write_u8(2);
                h.write_u8(target.0);
            }
            Self::HaoshiDraw { draw_count } => {
                h.write_u8(3);
                h.write_u8(*draw_count);
            }
            Self::HaoshiCheckDistribute => h.write_u8(4),
            Self::HaoshiAwaitDistribute {
                eligible,
                assign_count,
            } => {
                h.write_u8(5);
                hash_seat_vec(eligible, h);
                h.write_u8(*assign_count);
            }
            Self::DimengSwapHands { first, second } => {
                h.write_u8(6);
                h.write_u8(first.0);
                h.write_u8(second.0);
            }
            Self::TianyiAwaitPindian => h.write_u8(7),
        }
    }
}

/// Faction-scoped `Copy` continuation states for Qun multi-step `General` skills.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum QunSkillState {
    LiyuPickCard {
        injured: Seat,
    },
    LiyuAfterPick {
        injured: Seat,
        picked: Option<CardId>,
    },
    LiyuSelectDuelTarget {
        injured: Seat,
    },
    LijianStartDuel {
        defender: Seat,
        duel_user: Seat,
    },
    LeijiSelectTarget,
    LeijiAfterJudge {
        target: Seat,
        is_spade: bool,
    },
    LuanwuNextSeat {
        order: FixedVec<Seat, 8>,
        cursor: u8,
    },
    LuanwuSelectTarget {
        order: FixedVec<Seat, 8>,
        cursor: u8,
        responder: Seat,
    },
    LuanwuAwaitSlash {
        order: FixedVec<Seat, 8>,
        cursor: u8,
        responder: Seat,
        victim: Seat,
    },
}

impl QunSkillState {
    #[inline]
    pub const fn skill_id(&self) -> SkillId {
        match self {
            Self::LiyuPickCard { .. }
            | Self::LiyuAfterPick { .. }
            | Self::LiyuSelectDuelTarget { .. } => SkillId::Liyu,
            Self::LijianStartDuel { .. } => SkillId::Lijian,
            Self::LeijiSelectTarget | Self::LeijiAfterJudge { .. } => SkillId::Leiji,
            Self::LuanwuNextSeat { .. }
            | Self::LuanwuSelectTarget { .. }
            | Self::LuanwuAwaitSlash { .. } => SkillId::Luanwu,
        }
    }

    fn hash_into(&self, h: &mut StableHasher) {
        match self {
            Self::LiyuPickCard { injured } => {
                h.write_u8(0);
                h.write_u8(injured.0);
            }
            Self::LiyuAfterPick { injured, picked } => {
                h.write_u8(1);
                h.write_u8(injured.0);
                match picked {
                    Some(c) => {
                        h.write_u8(1);
                        h.write_u8(c.0);
                    }
                    None => h.write_u8(0),
                }
            }
            Self::LiyuSelectDuelTarget { injured } => {
                h.write_u8(2);
                h.write_u8(injured.0);
            }
            Self::LijianStartDuel {
                defender,
                duel_user,
            } => {
                h.write_u8(3);
                h.write_u8(defender.0);
                h.write_u8(duel_user.0);
            }
            Self::LeijiSelectTarget => h.write_u8(4),
            Self::LeijiAfterJudge { target, is_spade } => {
                h.write_u8(5);
                h.write_u8(target.0);
                h.write_bool(*is_spade);
            }
            Self::LuanwuNextSeat { order, cursor } => {
                h.write_u8(6);
                hash_seat_vec(order, h);
                h.write_u8(*cursor);
            }
            Self::LuanwuSelectTarget {
                order,
                cursor,
                responder,
            } => {
                h.write_u8(7);
                hash_seat_vec(order, h);
                h.write_u8(*cursor);
                h.write_u8(responder.0);
            }
            Self::LuanwuAwaitSlash {
                order,
                cursor,
                responder,
                victim,
            } => {
                h.write_u8(8);
                hash_seat_vec(order, h);
                h.write_u8(*cursor);
                h.write_u8(responder.0);
                h.write_u8(victim.0);
            }
        }
    }
}

/// Faction-scoped typed `Copy` state machine payload for `SkillActionFrame` (ADR-0004).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SkillActionState {
    Wei(WeiSkillState),
    ShuCombat(ShuCombatSkillState),
    ShuStrategy(ShuStrategySkillState),
    WuOffense(WuOffenseSkillState),
    WuEconomy(WuEconomySkillState),
    Qun(QunSkillState),
}

impl SkillActionState {
    #[inline]
    pub const fn skill_id(&self) -> SkillId {
        match self {
            Self::Wei(st) => st.skill_id(),
            Self::ShuCombat(st) => st.skill_id(),
            Self::ShuStrategy(st) => st.skill_id(),
            Self::WuOffense(st) => st.skill_id(),
            Self::WuEconomy(st) => st.skill_id(),
            Self::Qun(st) => st.skill_id(),
        }
    }

    fn hash_into(&self, h: &mut StableHasher) {
        match self {
            Self::Wei(st) => {
                h.write_u8(0);
                st.hash_into(h);
            }
            Self::ShuCombat(st) => {
                h.write_u8(1);
                st.hash_into(h);
            }
            Self::ShuStrategy(st) => {
                h.write_u8(2);
                st.hash_into(h);
            }
            Self::WuOffense(st) => {
                h.write_u8(3);
                st.hash_into(h);
            }
            Self::WuEconomy(st) => {
                h.write_u8(4);
                st.hash_into(h);
            }
            Self::Qun(st) => {
                h.write_u8(5);
                st.hash_into(h);
            }
        }
    }
}

/// Typed `Copy` multi-step continuation frame for `General` skills.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct SkillActionFrame {
    pub owner: Seat,
    pub state: SkillActionState,
}

impl SkillActionFrame {
    #[inline]
    pub const fn new(owner: Seat, state: SkillActionState) -> Self {
        Self { owner, state }
    }

    #[inline]
    pub const fn skill_id(&self) -> SkillId {
        self.state.skill_id()
    }
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum DoubleSwordsStage {
    #[default]
    ChooseOption,
    SelectDiscard,
}

/// Continuation frame for `DoubleSwords` opposite-gender choice (discard 1 hand card or attacker draws 1).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct DoubleSwordsFrame {
    pub attacker: Seat,
    pub target: Seat,
    pub stage: DoubleSwordsStage,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum BladeStage {
    #[default]
    AskTrigger,
    SelectSlash,
}

/// Continuation frame for `Blade` (青龙偃月刀) optional follow-up Slash on offset.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct BladeFrame {
    pub user: Seat,
    pub target: Seat,
    pub stage: BladeStage,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum AxeStage {
    #[default]
    AskTrigger,
    SelectDiscard,
}

/// Continuation frame for `Axe` (贯石斧) optional discard-2 force-hit on offset.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct AxeFrame {
    pub user: Seat,
    pub target: Seat,
    pub stage: AxeStage,
}

/// Continuation frame for `IceSword` (寒冰剑) sequential discard of up to 2 target Hand/EquipmentZone cards.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct IceSwordFrame {
    pub chooser: Seat,
    pub target: Seat,
    pub remaining_discards: u8,
}

/// Explicit continuation stack frame (ADR-0004: pure data, `Copy`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Frame {
    Draft(DraftFrame),
    Turn(TurnFrame),
    Phase(PhaseFrame),
    MoveCards(MoveCardsFrame),
    TriggerWindow(TriggerWindowFrame),
    ChooseZoneCard(ChooseZoneCardFrame),
    CleanupBarrier(CleanupBarrierFrame),
    Slash(SlashFrame),
    BasicEffect(BasicEffectFrame),
    Damage(DamageFrame),
    LoseHp(LoseHpFrame),
    Dying(DyingFrame),
    Death(DeathFrame),
    Nullify(NullifyFrame),
    Judge(JudgeFrame),
    Retrial(RetrialFrame),
    DelayedTrick(DelayedTrickFrame),
    EightDiagram(EightDiagramFrame),
    MultiTrick(MultiTrickFrame),
    ChainPropagate(ChainPropagateFrame),
    SingleTrick(SingleTrickFrame),
    Pindian(PindianFrame),
    RequestCard(RequestCardFrame),
    DoubleSwords(DoubleSwordsFrame),
    Blade(BladeFrame),
    Axe(AxeFrame),
    IceSword(IceSwordFrame),
    LordChain(LordChainFrame),
    SkillAction(SkillActionFrame),
}

impl Default for Frame {
    fn default() -> Self {
        Self::Turn(TurnFrame::default())
    }
}

/// Stack entry wrapping a `Frame` with uniform LIFO interruption and boundary flags.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct StackEntry {
    pub frame: Frame,
    pub interrupted: bool,
    pub is_boundary: bool,
}

impl StackEntry {
    pub const fn new(frame: Frame) -> Self {
        Self {
            frame,
            interrupted: false,
            is_boundary: false,
        }
    }

    pub const fn boundary(frame: Frame) -> Self {
        Self {
            frame,
            interrupted: false,
            is_boundary: true,
        }
    }
}

#[repr(u8)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum FrameTag {
    Draft = 0,
    Turn = 1,
    Phase = 2,
    MoveCards = 3,
    TriggerWindow = 4,
    ChooseZoneCard = 5,
    CleanupBarrier = 6,
    Slash = 7,
    BasicEffect = 8,
    Damage = 9,
    LoseHp = 10,
    Dying = 11,
    Death = 12,
    Nullify = 13,
    Judge = 14,
    Retrial = 15,
    DelayedTrick = 16,
    EightDiagram = 17,
    MultiTrick = 18,
    ChainPropagate = 19,
    SingleTrick = 20,
    Pindian = 21,
    RequestCard = 22,
    DoubleSwords = 23,
    Blade = 24,
    Axe = 25,
    IceSword = 26,
    LordChain = 27,
    SkillAction = 28,
}

#[repr(u8)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum BasicEffectTag {
    CleanupOnly = 0,
    Heal = 1,
    DrinkDrunk = 2,
    Draw = 3,
}

#[repr(u8)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum SingleTrickStageTag {
    CardUsing = 0,
    TargetSpecified = 1,
    TargetConfirmed = 2,
    Nullify = 3,
    Resolve = 4,
    DuelAwaitSlash = 5,
    CollateralAwaitSlash = 6,
    FireAttackAwaitShow = 7,
    FireAttackAwaitDiscard = 8,
    FireAttackApplyDamage = 9,
    Cleanup = 10,
}

impl Frame {
    const fn tag(&self) -> FrameTag {
        match self {
            Frame::Draft(_) => FrameTag::Draft,
            Frame::Turn(_) => FrameTag::Turn,
            Frame::Phase(_) => FrameTag::Phase,
            Frame::MoveCards(_) => FrameTag::MoveCards,
            Frame::TriggerWindow(_) => FrameTag::TriggerWindow,
            Frame::ChooseZoneCard(_) => FrameTag::ChooseZoneCard,
            Frame::CleanupBarrier(_) => FrameTag::CleanupBarrier,
            Frame::Slash(_) => FrameTag::Slash,
            Frame::BasicEffect(_) => FrameTag::BasicEffect,
            Frame::Damage(_) => FrameTag::Damage,
            Frame::LoseHp(_) => FrameTag::LoseHp,
            Frame::Dying(_) => FrameTag::Dying,
            Frame::Death(_) => FrameTag::Death,
            Frame::Nullify(_) => FrameTag::Nullify,
            Frame::Judge(_) => FrameTag::Judge,
            Frame::Retrial(_) => FrameTag::Retrial,
            Frame::DelayedTrick(_) => FrameTag::DelayedTrick,
            Frame::EightDiagram(_) => FrameTag::EightDiagram,
            Frame::MultiTrick(_) => FrameTag::MultiTrick,
            Frame::ChainPropagate(_) => FrameTag::ChainPropagate,
            Frame::SingleTrick(_) => FrameTag::SingleTrick,
            Frame::Pindian(_) => FrameTag::Pindian,
            Frame::RequestCard(_) => FrameTag::RequestCard,
            Frame::DoubleSwords(_) => FrameTag::DoubleSwords,
            Frame::Blade(_) => FrameTag::Blade,
            Frame::Axe(_) => FrameTag::Axe,
            Frame::IceSword(_) => FrameTag::IceSword,
            Frame::LordChain(_) => FrameTag::LordChain,
            Frame::SkillAction(_) => FrameTag::SkillAction,
        }
    }
}

impl BasicEffectKind {
    const fn tag(&self) -> BasicEffectTag {
        match self {
            BasicEffectKind::CleanupOnly => BasicEffectTag::CleanupOnly,
            BasicEffectKind::Heal { .. } => BasicEffectTag::Heal,
            BasicEffectKind::DrinkDrunk => BasicEffectTag::DrinkDrunk,
            BasicEffectKind::Draw { .. } => BasicEffectTag::Draw,
        }
    }
}

impl SingleTrickStage {
    const fn tag(&self) -> SingleTrickStageTag {
        match self {
            SingleTrickStage::CardUsing => SingleTrickStageTag::CardUsing,
            SingleTrickStage::TargetSpecified => SingleTrickStageTag::TargetSpecified,
            SingleTrickStage::TargetConfirmed => SingleTrickStageTag::TargetConfirmed,
            SingleTrickStage::Nullify => SingleTrickStageTag::Nullify,
            SingleTrickStage::Resolve => SingleTrickStageTag::Resolve,
            SingleTrickStage::DuelAwaitSlash { .. } => SingleTrickStageTag::DuelAwaitSlash,
            SingleTrickStage::CollateralAwaitSlash => SingleTrickStageTag::CollateralAwaitSlash,
            SingleTrickStage::FireAttackAwaitShow => SingleTrickStageTag::FireAttackAwaitShow,
            SingleTrickStage::FireAttackAwaitDiscard { .. } => {
                SingleTrickStageTag::FireAttackAwaitDiscard
            }
            SingleTrickStage::FireAttackApplyDamage => SingleTrickStageTag::FireAttackApplyDamage,
            SingleTrickStage::Cleanup => SingleTrickStageTag::Cleanup,
        }
    }
}

impl StackEntry {
    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_bool(self.interrupted);
        h.write_bool(self.is_boundary);
        h.write_u8(self.frame.tag() as u8);
        match self.frame {
            Frame::Draft(f) => {
                match f.stage {
                    DraftStage::LordPick => h.write_u8(0),
                    DraftStage::OthersPick { next_seat } => {
                        h.write_u8(1);
                        h.write_u8(next_seat);
                    }
                }
                for g in f.lord_candidates {
                    h.write_u8(g.0);
                }
                h.write_u8(f.lord_general.0);
                for pool in f.other_pools {
                    for g in pool {
                        h.write_u8(g.0);
                    }
                }
                h.write_u8(f.picked_mask);
            }
            Frame::Turn(f) => {
                h.write_u8(f.seat.0);
                match f.stage {
                    TurnStage::Start => h.write_u8(0),
                    TurnStage::RunPhase(p) => {
                        h.write_u8(1);
                        h.write_u8(p as u8);
                    }
                    TurnStage::End => h.write_u8(2),
                }
                h.write_bool(f.turn_end_triggered);
            }
            Frame::Phase(f) => {
                h.write_u8(f.seat.0);
                h.write_u8(f.phase as u8);
                h.write_u8(f.stage as u8);
                h.write_u8(f.draw_count);
                h.write_bool(f.draw_count_checked);
                h.write_u8(f.discard_required);
                h.write_u8(f.judged_cards.len() as u8);
                for &c in f.judged_cards.iter() {
                    h.write_u8(c.0);
                }
            }
            Frame::MoveCards(f) => {
                h.write_u8(f.batch_idx);
                h.write_u8(f.stage as u8);
            }
            Frame::TriggerWindow(f) => {
                h.write_u8(f.timing as u8);
                h.write_u8(f.origin_seat.0);
                h.write_u8(f.stage as u8);
                h.write_u8(f.bucket_idx);
                h.write_u8(f.seat_offset);
                h.write_u16(f.resolved_mask);
                h.write_u8(f.repeat_count);
                match f.move_batch_idx {
                    Some(idx) => {
                        h.write_u8(1);
                        h.write_u8(idx);
                    }
                    None => h.write_u8(0),
                }
                match f.subject_frame_idx {
                    Some(idx) => {
                        h.write_u8(1);
                        h.write_u8(idx);
                    }
                    None => h.write_u8(0),
                }
            }
            Frame::ChooseZoneCard(f) => {
                h.write_u8(f.chooser.0);
                h.write_u8(f.target.0);
                h.write_bool(f.allow_hand);
                h.write_bool(f.allow_equip);
                h.write_bool(f.allow_judge);
                h.write_u8(f.equip_slot_mask);
                hash_zone(f.destination, h);
                h.write_u8(f.move_reason as u8);
                h.write_u8(f.reason as u8);
                h.write_u8(f.stage as u8);
                match f.picked_card {
                    Some(c) => {
                        h.write_u8(1);
                        h.write_u8(c.0);
                    }
                    None => h.write_u8(0),
                }
            }
            Frame::CleanupBarrier(f) => {
                h.write_u8(f.label_id);
                h.write_bool(f.flush_processing);
                match f.return_qianxun_seat {
                    Some(s) => {
                        h.write_u8(1);
                        h.write_u8(s.0);
                    }
                    None => h.write_u8(0),
                }
            }
            Frame::Slash(f) => {
                h.write_u8(f.user.0);
                h.write_u8(f.targets.len() as u8);
                for &t in f.targets.iter() {
                    h.write_u8(t.0);
                }
                h.write_u8(f.target_idx);
                hash_card_play(&f.card_play, h);
                h.write_u8(f.stage as u8);
                h.write_bool(f.drunk_bonus);
                h.write_bool(f.ignore_armor);
                h.write_bool(f.is_followup);
                h.write_u8(f.jink_required);
                h.write_u8(f.jinks_used);
                h.write_bool(f.dodged);
                h.write_bool(f.cancel_current_target);
                h.write_bool(f.offset_checked);
                h.write_bool(f.cannot_jink);
                h.write_bool(f.target_transferred);
            }
            Frame::BasicEffect(f) => {
                h.write_u8(f.actor.0);
                h.write_u8(f.target.0);
                h.write_u8(f.kind.tag() as u8);
                match f.kind {
                    BasicEffectKind::CleanupOnly | BasicEffectKind::DrinkDrunk => {}
                    BasicEffectKind::Heal { amount } => {
                        h.write_u8(amount);
                    }
                    BasicEffectKind::Draw { count } => {
                        h.write_u8(count);
                    }
                }
                h.write_u8(f.cards.len() as u8);
                for &c in f.cards.iter() {
                    h.write_u8(c.0);
                }
                hash_card_play(&f.card_play, h);
                h.write_bool(f.from_hand);
            }
            Frame::Damage(f) => {
                match f.source {
                    Some(s) => {
                        h.write_u8(1);
                        h.write_u8(s.0);
                    }
                    None => h.write_u8(0),
                }
                h.write_u8(f.target.0);
                h.write_u8(f.amount);
                h.write_u8(f.element as u8);
                h.write_u8(f.stage as u8);
                h.write_bool(f.prevented);
                h.write_bool(f.ignore_armor);
                h.write_bool(f.is_chained_propagation);
                h.write_bool(f.was_chained_origin);
                match &f.from_card {
                    Some(cp) => {
                        h.write_u8(1);
                        hash_card_play(cp, h);
                    }
                    None => h.write_u8(0),
                }
            }
            Frame::LoseHp(f) => {
                h.write_u8(f.target.0);
                h.write_u8(f.amount);
                h.write_u8(f.stage as u8);
            }
            Frame::Dying(f) => {
                h.write_u8(f.dying_seat.0);
                match f.damage_source {
                    Some(s) => {
                        h.write_u8(1);
                        h.write_u8(s.0);
                    }
                    None => h.write_u8(0),
                }
                h.write_u8(f.origin_seat.0);
                h.write_u8(f.seat_offset);
                h.write_u8(f.stage as u8);
            }
            Frame::Death(f) => {
                h.write_u8(f.dead_seat.0);
                match f.killer {
                    Some(k) => {
                        h.write_u8(1);
                        h.write_u8(k.0);
                    }
                    None => h.write_u8(0),
                }
                h.write_u8(f.stage as u8);
            }
            Frame::Nullify(f) => {
                h.write_u8(f.trick_kind as u8);
                match f.source_seat {
                    Some(s) => {
                        h.write_u8(1);
                        h.write_u8(s.0);
                    }
                    None => h.write_u8(0),
                }
                match f.target_seat {
                    Some(s) => {
                        h.write_u8(1);
                        h.write_u8(s.0);
                    }
                    None => h.write_u8(0),
                }
                h.write_u8(f.origin_seat.0);
                h.write_u8(f.seat_offset);
                h.write_u8(f.depth);
                h.write_bool(f.currently_effective);
                match f.last_user {
                    Some(s) => {
                        h.write_u8(1);
                        h.write_u8(s.0);
                    }
                    None => h.write_u8(0),
                }
                match f.last_used_card {
                    Some(c) => {
                        h.write_u8(1);
                        h.write_u8(c.0);
                    }
                    None => h.write_u8(0),
                }
                h.write_bool(f.last_from_hand);
                h.write_u8(f.in_flight_cards.len() as u8);
                for &c in f.in_flight_cards.iter() {
                    h.write_u8(c.0);
                }
            }
            Frame::Judge(f) => {
                h.write_u8(f.seat.0);
                h.write_u8(f.stage as u8);
                match f.card_id {
                    Some(c) => {
                        h.write_u8(1);
                        h.write_u8(c.0);
                    }
                    None => h.write_u8(0),
                }
                h.write_u8(f.retried_seats);
                match f.result {
                    Some(r) => {
                        h.write_u8(1);
                        h.write_u8(r.card_id.0);
                        h.write_u8(r.suit as u8);
                        h.write_u8(r.rank.0);
                    }
                    None => h.write_u8(0),
                }
            }
            Frame::Retrial(f) => {
                h.write_u8(f.retrier.0);
                h.write_u8(f.mode as u8);
                h.write_bool(f.black_only);
                h.write_bool(f.allow_equip);
            }
            Frame::DelayedTrick(f) => {
                h.write_u8(f.seat.0);
                h.write_u8(f.card_id.0);
                h.write_u8(f.virtual_as as u8);
                h.write_u8(f.stage as u8);
                h.write_bool(f.nullified);
                h.write_bool(f.before_effect_checked);
                match f.judge_result {
                    Some(r) => {
                        h.write_u8(1);
                        h.write_u8(r.card_id.0);
                        h.write_u8(r.suit as u8);
                        h.write_u8(r.rank.0);
                    }
                    None => h.write_u8(0),
                }
            }
            Frame::EightDiagram(f) => {
                h.write_u8(f.seat.0);
                h.write_u8(f.respond_kind as u8);
                h.write_u8(f.stage as u8);
                match f.judge_result {
                    Some(r) => {
                        h.write_u8(1);
                        h.write_u8(r.card_id.0);
                        h.write_u8(r.suit as u8);
                        h.write_u8(r.rank.0);
                    }
                    None => h.write_u8(0),
                }
            }
            Frame::MultiTrick(f) => {
                h.write_u8(f.user.0);
                hash_card_play(&f.card_play, h);
                h.write_u8(f.targets.len() as u8);
                for &t in f.targets.iter() {
                    h.write_u8(t.0);
                }
                h.write_u8(f.target_idx);
                h.write_u8(f.initial_target_count);
                h.write_u8(f.stage as u8);
                h.write_bool(f.current_target_nullified);
                h.write_bool(f.cancel_current_target);
                h.write_bool(f.before_effect_checked);
                h.write_u8(f.amazing_grace_pool.len() as u8);
                for &c in f.amazing_grace_pool.iter() {
                    h.write_u8(c.0);
                }
            }
            Frame::ChainPropagate(f) => {
                match f.source {
                    Some(s) => {
                        h.write_u8(1);
                        h.write_u8(s.0);
                    }
                    None => h.write_u8(0),
                }
                h.write_u8(f.amount);
                h.write_u8(f.element as u8);
                match &f.from_card {
                    Some(cp) => {
                        h.write_u8(1);
                        hash_card_play(cp, h);
                    }
                    None => h.write_u8(0),
                }
                h.write_u8(f.origin_seat.0);
                h.write_u8(f.seat_offset);
            }
            Frame::SingleTrick(f) => {
                h.write_u8(f.user.0);
                h.write_u8(f.target.0);
                match f.secondary_target {
                    Some(s) => {
                        h.write_u8(1);
                        h.write_u8(s.0);
                    }
                    None => h.write_u8(0),
                }
                hash_card_play(&f.card_play, h);
                h.write_u8(f.stage.tag() as u8);
                match f.stage {
                    SingleTrickStage::CardUsing
                    | SingleTrickStage::TargetSpecified
                    | SingleTrickStage::TargetConfirmed
                    | SingleTrickStage::Nullify
                    | SingleTrickStage::Resolve
                    | SingleTrickStage::CollateralAwaitSlash
                    | SingleTrickStage::FireAttackAwaitShow
                    | SingleTrickStage::FireAttackApplyDamage
                    | SingleTrickStage::Cleanup => {}
                    SingleTrickStage::DuelAwaitSlash {
                        responder,
                        opponent,
                        slashes_responded,
                    } => {
                        h.write_u8(responder.0);
                        h.write_u8(opponent.0);
                        h.write_u8(slashes_responded);
                    }
                    SingleTrickStage::FireAttackAwaitDiscard { shown_suit } => {
                        h.write_u8(shown_suit as u8);
                    }
                }
                h.write_bool(f.nullified);
                h.write_bool(f.skip_nullify);
                h.write_bool(f.before_effect_checked);
                h.write_u8(f.duel_slashes_required_by_target);
                h.write_u8(f.duel_slashes_required_by_user);
            }
            Frame::Pindian(f) => {
                h.write_u8(f.initiator.0);
                h.write_u8(f.target.0);
                match f.initiator_card {
                    Some(c) => {
                        h.write_u8(1);
                        h.write_u8(c.0);
                    }
                    None => h.write_u8(0),
                }
                match f.target_card {
                    Some(c) => {
                        h.write_u8(1);
                        h.write_u8(c.0);
                    }
                    None => h.write_u8(0),
                }
                h.write_u8(f.stage as u8);
            }
            Frame::RequestCard(f) => {
                h.write_u8(f.responder.0);
                h.write_u8(f.card_kind as u8);
                h.write_u8(f.respond_kind as u8);
                match f.source_seat {
                    Some(s) => {
                        h.write_u8(1);
                        h.write_u8(s.0);
                    }
                    None => h.write_u8(0),
                }
                match f.target_seat {
                    Some(s) => {
                        h.write_u8(1);
                        h.write_u8(s.0);
                    }
                    None => h.write_u8(0),
                }
                h.write_bool(f.ignore_armor);
                h.write_bool(f.auto_consume);
                h.write_bool(f.allow_lord_chain);
                h.write_bool(f.lord_chain_tried);
                h.write_u8(f.stage as u8);
            }
            Frame::DoubleSwords(f) => {
                h.write_u8(f.attacker.0);
                h.write_u8(f.target.0);
                h.write_u8(f.stage as u8);
            }
            Frame::Blade(f) => {
                h.write_u8(f.user.0);
                h.write_u8(f.target.0);
                h.write_u8(f.stage as u8);
            }
            Frame::Axe(f) => {
                h.write_u8(f.user.0);
                h.write_u8(f.target.0);
                h.write_u8(f.stage as u8);
            }
            Frame::IceSword(f) => {
                h.write_u8(f.chooser.0);
                h.write_u8(f.target.0);
                h.write_u8(f.remaining_discards);
            }
            Frame::LordChain(f) => {
                h.write_u16(f.skill_id as u16);
                h.write_u8(f.lord.0);
                h.write_u8(f.kingdom as u8);
                h.write_u8(f.card_kind as u8);
                h.write_u8(f.respond_kind as u8);
                match f.source_seat {
                    Some(s) => {
                        h.write_u8(1);
                        h.write_u8(s.0);
                    }
                    None => h.write_u8(0),
                }
                match f.target_seat {
                    Some(s) => {
                        h.write_u8(1);
                        h.write_u8(s.0);
                    }
                    None => h.write_u8(0),
                }
                h.write_u8(f.seat_offset);
                h.write_bool(f.from_play_phase);
                h.write_u8(f.play_targets.len() as u8);
                for &t in f.play_targets.iter() {
                    h.write_u8(t.0);
                }
                h.write_u8(f.stage as u8);
            }
            Frame::SkillAction(f) => {
                h.write_u8(f.owner.0);
                f.state.hash_into(h);
            }
        }
    }
}

#[inline]
fn hash_opt_u8(v: Option<u8>, h: &mut StableHasher) {
    match v {
        Some(x) => {
            h.write_u8(1);
            h.write_u8(x);
        }
        None => h.write_u8(0),
    }
}

#[inline]
fn hash_seat_vec<const N: usize>(seats: &FixedVec<Seat, N>, h: &mut StableHasher) {
    h.write_u8(seats.len() as u8);
    for &s in seats.iter() {
        h.write_u8(s.0);
    }
}

#[inline]
fn hash_card_vec<const N: usize>(cards: &FixedVec<CardId, N>, h: &mut StableHasher) {
    h.write_u8(cards.len() as u8);
    for &c in cards.iter() {
        h.write_u8(c.0);
    }
}

fn hash_card_play(cp: &CardPlay, h: &mut StableHasher) {
    h.write_u8(cp.kind as u8);
    match cp.suit {
        Some(s) => {
            h.write_u8(1);
            h.write_u8(s as u8);
        }
        None => h.write_u8(0),
    }
    h.write_u8(cp.color as u8);
    match cp.rank {
        Some(r) => {
            h.write_u8(1);
            h.write_u8(r.0);
        }
        None => h.write_u8(0),
    }
    match cp.source_skill {
        Some(sk) => {
            h.write_u8(1);
            h.write_u16(sk as u16);
        }
        None => h.write_u8(0),
    }
    h.write_u8(cp.cards.len() as u8);
    for &c in cp.cards.iter() {
        h.write_u8(c.0);
    }
}

/// Compact `Copy` ticket identifying the active `Prompt` owned by the top stack `Frame`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct PendingDecision {
    pub active: bool,
    pub prompt_id: PromptId,
    pub seat: Seat,
}

impl PendingDecision {
    #[inline]
    pub const fn is_active(&self) -> bool {
        self.active
    }

    pub fn hash_into(&self, h: &mut StableHasher) {
        h.write_bool(self.active);
        h.write_u64(self.prompt_id.0);
        h.write_u8(self.seat.0);
    }
}

/// Structured invariant violation error reported by `GameState::verify_invariants`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InvariantError {
    CardCountMismatch {
        expected: usize,
        actual: usize,
    },
    DuplicateCard(CardId),
    MissingCard(CardId),
    ZoneMismatch {
        card_id: CardId,
        table: Zone,
        container: Zone,
    },
    EquipSlotInvalid {
        seat: Seat,
        slot: EquipSlot,
        card_id: CardId,
    },
    StackEmptyWhilePlaying,
    MoveBatchLeak {
        batch_idx: usize,
    },
    InvalidSeatCount(u8),
}

/// Complete, zero-heap, `Copy` POD game state (ADR-0004).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct GameState {
    pub match_id: u64,
    pub config: MatchConfig,
    pub status: MatchStatus,
    pub result: Option<MatchResult>,
    pub frame_seq: u64,
    pub next_prompt_id: u64,
    pub turn_count: u16,
    pub round: u16,
    pub active_turn_seat: Seat,
    pub active_phase: Option<Phase>,
    pub rng: GameRng,
    pub players: [PlayerState; SEAT_COUNT as usize],
    pub zones: CardZones,
    pub stack: FixedVec<StackEntry, CONTINUATION_STACK_CAP>,
    pub move_batches: [MoveBatch; MOVE_BATCH_POOL_CAP],
    pub pending: PendingDecision,
    /// Deterministic blind-pick permutation table for the active `ChooseZoneCard` prompt:
    /// `HiddenHandSlot(i)` maps to `pending_blind_map[i]`.
    pub pending_blind_map: FixedVec<CardId, CARD_COUNT>,
    /// General picks archived in `Seat Order` (populated during two-stage `Drafting`).
    pub draft_picks: [GeneralId; SEAT_COUNT as usize],
    /// Per-seat bitmask (`1 << seat.0`) enabling static `GENERALS[i].skills`.
    /// `0xFF` in real matches (`GameState::new_match`); `0x00` by default in `ScenarioBuilder`
    /// unless a seat is configured via `.seat_general(...)` or `.enable_all_general_skills()`.
    pub general_skills_enabled_mask: u8,
}

impl GameState {
    #[inline]
    pub const fn general_skills_enabled(&self, seat: Seat) -> bool {
        (self.general_skills_enabled_mask & (1u8 << seat.0)) != 0
    }
    /// Construct a deterministic 8-player match initialized with shuffled roles (Lord at Seat 0)
    /// and a two-stage secret general draft (`DraftLord` -> `DraftOther`) before dealing 4 cards
    /// per seat and entering Lord's Turn 1.
    pub fn new_match(config: MatchConfig, seed: u64) -> Self {
        crate::engine::draft::init_new_match(config, seed)
    }

    /// Setup helper for tests and `ScenarioBuilder`: places a specific physical card into `to`
    /// while preserving exact 160-card conservation.
    pub fn force_place_card_for_setup(&mut self, card_id: CardId, to: Zone) {
        if let Zone::EquipmentZone(seat, slot) = to
            && let Some(existing) = self.zones.equip(seat, slot)
            && existing != card_id
        {
            self.zones
                .relocate_card_raw(existing, Zone::DiscardPile, None);
        }
        self.zones.relocate_card_raw(card_id, to, None);
    }

    pub fn force_place_judge_card_for_setup(
        &mut self,
        card_id: CardId,
        seat: Seat,
        virtual_as: CardKind,
    ) {
        self.zones
            .relocate_card_raw(card_id, Zone::JudgeZone(seat), Some(virtual_as));
    }

    pub fn pin_draw_pile_top_for_setup(&mut self, cards_top_first: &[CardId]) {
        for &c in cards_top_first.iter().rev() {
            self.zones.pin_to_draw_pile_top(c);
        }
    }

    pub fn alloc_prompt_id(&mut self) -> PromptId {
        let id = PromptId(self.next_prompt_id);
        self.next_prompt_id += 1;
        id
    }

    pub(crate) fn open_decision(&mut self, seat: Seat) {
        let prompt_id = self.alloc_prompt_id();
        self.pending = PendingDecision {
            active: true,
            prompt_id,
            seat,
        };
    }

    pub(crate) fn clear_decision(&mut self) {
        self.pending = PendingDecision::default();
    }

    pub(crate) fn alloc_move_batch(&mut self, reason: MoveReason, actor: Option<Seat>) -> u8 {
        for (idx, slot) in self.move_batches.iter_mut().enumerate() {
            if !slot.in_use {
                *slot = MoveBatch {
                    in_use: true,
                    reason,
                    actor,
                    to_draw_pile_top: false,
                    entries: FixedVec::new(),
                };
                return idx as u8;
            }
        }
        panic!("MoveBatch pool capacity ({MOVE_BATCH_POOL_CAP}) exceeded");
    }

    pub(crate) fn free_move_batch(&mut self, batch_idx: u8) {
        self.move_batches[usize::from(batch_idx)] = MoveBatch::default();
    }

    /// Cross-platform deterministic 64-bit state hash covering all rules-relevant fields
    /// AND the embedded `ChaCha8Rng` `(seed, stream, word_pos)` cursor.
    pub fn state_hash(&self) -> u64 {
        let mut h = StableHasher::new();
        h.write_u64(self.match_id);
        h.write_u8(self.config.seat_count);
        h.write_u16(self.config.turn_limit);
        h.write_u8(self.status as u8);
        match self.result {
            Some(r) => {
                h.write_u8(1);
                h.write_u8(r as u8);
            }
            None => h.write_u8(0),
        }
        h.write_u64(self.frame_seq);
        h.write_u64(self.next_prompt_id);
        h.write_u16(self.turn_count);
        h.write_u16(self.round);
        h.write_u8(self.active_turn_seat.0);
        match self.active_phase {
            Some(p) => {
                h.write_u8(1);
                h.write_u8(p as u8);
            }
            None => h.write_u8(0),
        }
        // Embedded ChaCha8Rng state & cursor
        h.write_bytes(&self.rng.seed_bytes());
        h.write_u64(self.rng.stream());
        h.write_u128(self.rng.word_pos());

        for player in &self.players {
            player.hash_into(&mut h);
        }
        self.zones.hash_into(&mut h);

        h.write_u16(self.stack.len() as u16);
        for entry in self.stack.iter() {
            entry.hash_into(&mut h);
        }
        for batch in &self.move_batches {
            batch.hash_into(&mut h);
        }
        self.pending.hash_into(&mut h);
        h.write_u16(self.pending_blind_map.len() as u16);
        for &c in self.pending_blind_map.iter() {
            h.write_u8(c.0);
        }
        for &g in &self.draft_picks {
            h.write_u8(g.0);
        }
        h.write_u8(self.general_skills_enabled_mask);
        h.finish()
    }

    /// Enforce global structural invariants:
    /// 1. Exact 160-card conservation across the 7 mutually exclusive zones (no duplicates, no missing, exact sync with `card_zone[160]`).
    /// 2. Valid equipment slot matches.
    /// 3. Continuation stack and move-batch pool consistency.
    pub fn verify_invariants(&self) -> Result<(), InvariantError> {
        if self.config.seat_count != SEAT_COUNT {
            return Err(InvariantError::InvalidSeatCount(self.config.seat_count));
        }

        let mut seen = [false; CARD_COUNT];
        let mut total = 0usize;

        let mut visit = |card_id: CardId, container_zone: Zone| -> Result<(), InvariantError> {
            let idx = card_id.index();
            if idx >= CARD_COUNT {
                return Err(InvariantError::MissingCard(card_id));
            }
            if seen[idx] {
                return Err(InvariantError::DuplicateCard(card_id));
            }
            let table_zone = self.zones.card_zone[idx];
            if table_zone != container_zone {
                return Err(InvariantError::ZoneMismatch {
                    card_id,
                    table: table_zone,
                    container: container_zone,
                });
            }
            seen[idx] = true;
            total += 1;
            Ok(())
        };

        for &c in self.zones.draw_pile.iter() {
            visit(c, Zone::DrawPile)?;
        }
        for &c in self.zones.discard_pile.iter() {
            visit(c, Zone::DiscardPile)?;
        }
        for &c in self.zones.processing_zone.iter() {
            visit(c, Zone::ProcessingZone)?;
        }
        for s in 0..SEAT_COUNT {
            let seat = Seat(s);
            for &c in self.zones.hands[seat.index()].iter() {
                visit(c, Zone::Hand(seat))?;
            }
            for slot in EquipSlot::ALL {
                if let Some(c) = self.zones.equips[seat.index()][slot.index()] {
                    if card_def(c).kind.equip_slot() != Some(slot) {
                        return Err(InvariantError::EquipSlotInvalid {
                            seat,
                            slot,
                            card_id: c,
                        });
                    }
                    visit(c, Zone::EquipmentZone(seat, slot))?;
                }
            }
            for jc in self.zones.judge_zones[seat.index()].iter() {
                visit(jc.card_id, Zone::JudgeZone(seat))?;
            }
        }
        for &c in self.zones.special_pile_cards.iter() {
            let z = self.zones.card_zone[c.index()];
            if !matches!(z, Zone::SpecialPile(_, _)) {
                return Err(InvariantError::ZoneMismatch {
                    card_id: c,
                    table: z,
                    container: Zone::SpecialPile(Seat(0), SpecialPileKind::Qianxun),
                });
            }
            visit(c, z)?;
        }

        if total != CARD_COUNT {
            return Err(InvariantError::CardCountMismatch {
                expected: CARD_COUNT,
                actual: total,
            });
        }
        for (idx, was_seen) in seen.iter().enumerate() {
            if !was_seen {
                return Err(InvariantError::MissingCard(CardId(idx as u8)));
            }
        }

        if matches!(self.status, MatchStatus::Drafting | MatchStatus::Playing)
            && self.stack.is_empty()
        {
            return Err(InvariantError::StackEmptyWhilePlaying);
        }

        // Verify every in-use move batch is referenced by an active MoveCardsFrame on the stack
        for (idx, batch) in self.move_batches.iter().enumerate() {
            if batch.in_use {
                let referenced = self.stack.iter().any(|entry| {
                    matches!(
                        entry.frame,
                        Frame::MoveCards(MoveCardsFrame { batch_idx, .. }) if usize::from(batch_idx) == idx
                    )
                });
                if !referenced {
                    return Err(InvariantError::MoveBatchLeak { batch_idx: idx });
                }
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use core::mem::size_of;

    use super::*;

    fn hash_skill_frame(frame: SkillActionFrame) -> u64 {
        let mut h = StableHasher::new();
        StackEntry::new(Frame::SkillAction(frame)).hash_into(&mut h);
        h.finish()
    }

    #[test]
    fn skill_action_frame_is_compact_copy_pod_smaller_than_legacy_36_bytes() {
        fn assert_copy<T: Copy>() {}
        assert_copy::<SkillActionFrame>();
        assert_copy::<SkillActionState>();
        assert_copy::<GameState>();
        let frame_size = size_of::<SkillActionFrame>();
        let state_size = size_of::<GameState>();
        assert!(
            frame_size < 36,
            "SkillActionFrame must be strictly smaller than legacy 36 bytes (got {frame_size})"
        );
        assert!(
            state_size <= 10_240,
            "GameState must remain <= 10_240 bytes (got {state_size})"
        );
    }

    #[test]
    fn skill_action_state_derives_skill_id_and_hashes_deterministically_without_slack_leaks() {
        let mut pool_clean = FixedVec::<CardId, 8>::new();
        pool_clean.push(CardId(10));
        pool_clean.push(CardId(20));

        // Push extra element then pop so unused backing slot holds stale CardId(99).
        let mut pool_with_slack = FixedVec::<CardId, 8>::new();
        pool_with_slack.push(CardId(10));
        pool_with_slack.push(CardId(20));
        pool_with_slack.push(CardId(99));
        let _ = pool_with_slack.pop();

        let gx_clean = SkillActionFrame::new(
            Seat(1),
            SkillActionState::ShuStrategy(ShuStrategySkillState::Guanxing { pool: pool_clean }),
        );
        let gx_slack = SkillActionFrame::new(
            Seat(1),
            SkillActionState::ShuStrategy(ShuStrategySkillState::Guanxing {
                pool: pool_with_slack,
            }),
        );
        assert_eq!(gx_clean.skill_id(), SkillId::Guanxing);
        assert_eq!(hash_skill_frame(gx_clean), hash_skill_frame(gx_slack));

        // Changing owner changes hash.
        let gx_other_owner = SkillActionFrame::new(Seat(2), gx_clean.state);
        assert_ne!(hash_skill_frame(gx_clean), hash_skill_frame(gx_other_owner));

        // Distinct variants with identical/empty payloads hash distinctly and derive exact SkillId.
        let samples: &[(SkillActionState, SkillId)] = &[
            (
                SkillActionState::Wei(WeiSkillState::YijiDistribute),
                SkillId::Yiji,
            ),
            (
                SkillActionState::Wei(WeiSkillState::TuxiSelectTargets {
                    phase_frame_idx: Some(1),
                }),
                SkillId::Tuxi,
            ),
            (
                SkillActionState::Wei(WeiSkillState::LuoshenStartJudge),
                SkillId::Luoshen,
            ),
            (
                SkillActionState::Wei(WeiSkillState::LuoshenAwaitJudge),
                SkillId::Luoshen,
            ),
            (
                SkillActionState::Wei(WeiSkillState::LuoshenAskContinue),
                SkillId::Luoshen,
            ),
            (
                SkillActionState::Wei(WeiSkillState::LuoshenDone),
                SkillId::Luoshen,
            ),
            (
                SkillActionState::Wei(WeiSkillState::QuhuResolve {
                    target: Seat(2),
                    won: true,
                }),
                SkillId::Quhu,
            ),
            (
                SkillActionState::Wei(WeiSkillState::QuhuResolve {
                    target: Seat(2),
                    won: false,
                }),
                SkillId::Quhu,
            ),
            (
                SkillActionState::Wei(WeiSkillState::JiemingSelectTarget),
                SkillId::Jieming,
            ),
            (
                SkillActionState::Wei(WeiSkillState::FangzhuSelectTarget),
                SkillId::Fangzhu,
            ),
            (
                SkillActionState::Wei(WeiSkillState::QiaobianMoveSelectDest {
                    source: Seat(2),
                    card: CardId(5),
                    kind: QiaobianMoveKind::Equip(EquipSlot::Weapon),
                }),
                SkillId::Qiaobian,
            ),
            (
                SkillActionState::Wei(WeiSkillState::QiaobianMoveSelectDest {
                    source: Seat(2),
                    card: CardId(5),
                    kind: QiaobianMoveKind::Judge(CardKind::Indulgence),
                }),
                SkillId::Qiaobian,
            ),
            (
                SkillActionState::ShuCombat(ShuCombatSkillState::RendeSelectSlashTarget {
                    slash_kind: CardKind::FireSlash,
                }),
                SkillId::Rende,
            ),
            (
                SkillActionState::ShuCombat(ShuCombatSkillState::YijueAwaitShow {
                    target: Seat(3),
                }),
                SkillId::Yijue,
            ),
            (
                SkillActionState::ShuCombat(ShuCombatSkillState::YajiaoSameGive {
                    card: CardId(7),
                }),
                SkillId::Yajiao,
            ),
            (
                SkillActionState::ShuCombat(ShuCombatSkillState::TieqiAwaitDiscard {
                    target: Seat(3),
                    suit: Suit::Heart,
                    slash_frame_idx: Some(2),
                }),
                SkillId::Tieqi,
            ),
            (
                SkillActionState::ShuStrategy(ShuStrategySkillState::JizhiAwaitDiscard {
                    card: CardId(8),
                }),
                SkillId::Jizhi,
            ),
            (
                SkillActionState::ShuStrategy(ShuStrategySkillState::NiepanHeal),
                SkillId::Niepan,
            ),
            (
                SkillActionState::WuOffense(WuOffenseSkillState::FanjianChoice {
                    target: Seat(4),
                    shown_card: CardId(9),
                }),
                SkillId::Fanjian,
            ),
            (
                SkillActionState::WuOffense(WuOffenseSkillState::LiuliSelectDiscard {
                    slash_frame_idx: Some(3),
                    new_target: Seat(5),
                }),
                SkillId::Liuli,
            ),
            (
                SkillActionState::WuEconomy(WuEconomySkillState::LianyingSelectTargets {
                    max_targets: 2,
                }),
                SkillId::Lianying,
            ),
            (
                SkillActionState::WuEconomy(WuEconomySkillState::JieyinHeal { target: Seat(5) }),
                SkillId::Jieyin,
            ),
            (
                SkillActionState::WuEconomy(WuEconomySkillState::HaoshiDraw { draw_count: 4 }),
                SkillId::Haoshi,
            ),
            (
                SkillActionState::WuEconomy(WuEconomySkillState::DimengSwapHands {
                    first: Seat(1),
                    second: Seat(2),
                }),
                SkillId::Dimeng,
            ),
            (
                SkillActionState::WuEconomy(WuEconomySkillState::TianyiAwaitPindian),
                SkillId::Tianyi,
            ),
            (
                SkillActionState::Qun(QunSkillState::LiyuAfterPick {
                    injured: Seat(3),
                    picked: Some(CardId(11)),
                }),
                SkillId::Liyu,
            ),
            (
                SkillActionState::Qun(QunSkillState::LijianStartDuel {
                    defender: Seat(1),
                    duel_user: Seat(2),
                }),
                SkillId::Lijian,
            ),
            (
                SkillActionState::Qun(QunSkillState::LeijiAfterJudge {
                    target: Seat(3),
                    is_spade: true,
                }),
                SkillId::Leiji,
            ),
            (
                SkillActionState::Qun(QunSkillState::LuanwuAwaitSlash {
                    order: FixedVec::new(),
                    cursor: 1,
                    responder: Seat(2),
                    victim: Seat(3),
                }),
                SkillId::Luanwu,
            ),
        ];

        let mut hashes = Vec::with_capacity(samples.len());
        for &(st, expected_id) in samples {
            let frame = SkillActionFrame::new(Seat(0), st);
            assert_eq!(frame.skill_id(), expected_id);
            let h = hash_skill_frame(frame);
            assert!(
                !hashes.contains(&h),
                "hash collision for {:?} ({expected_id:?})",
                st
            );
            hashes.push(h);
        }
    }
}
