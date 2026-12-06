//! Deterministic per-seat public observation state updated strictly from `&ViewEvent`.
//!
//! Used by `AiSeat::observe` and `AiSeat::rebuild_from_history` so live observation and
//! mid-match takeover history rebuild produce bit-for-bit identical tactical context
//! without ever touching `&GameState`.

use sgs_core::{CardId, CardKind, Rank, SEAT_COUNT, Seat, SkillId, Suit, ViewEvent};

/// Semantic cause of the currently active `Judge` window (covering both `Phase::Judge`
/// delayed tricks and non-`Judge`-phase skill judges).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum JudgeSource {
    Indulgence,
    SupplyShortage,
    Lightning,
    EightDiagram,
    Luoshen,
    Leiji { owner: Seat },
    Tieqi { attacker: Seat },
    Unknown,
}

/// Snapshot of an in-flight `Judge` window observed from public `ViewEvent`s.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct ActiveJudge {
    pub judge_seat: Seat,
    pub source: JudgeSource,
    pub current_card: CardId,
    pub current_suit: Suit,
    pub current_rank: Rank,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ActiveSlash {
    user: Seat,
    remaining_targets: Vec<Seat>,
}

/// Pure public-event-derived state maintained by each `AiSeat`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ObservedState {
    event_count: usize,
    active_slash: Option<ActiveSlash>,
    pending_judge_source: Option<JudgeSource>,
    active_judge: Option<ActiveJudge>,
    lord_aggression: [u8; SEAT_COUNT as usize],
    lord_support: [u8; SEAT_COUNT as usize],
}

impl ObservedState {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(crate) const fn event_count(&self) -> usize {
        self.event_count
    }

    pub(crate) fn active_slash_target(&self) -> Option<Seat> {
        self.active_slash
            .as_ref()
            .and_then(|s| s.remaining_targets.first().copied())
    }

    pub(crate) const fn active_judge(&self) -> Option<ActiveJudge> {
        self.active_judge
    }

    /// Net public hostility clue toward `Seat::LORD` for `seat`:
    /// positive = attacked/damaged Lord; negative = healed/supported Lord.
    #[inline]
    pub(crate) fn lord_clue(&self, seat: Seat) -> i32 {
        let idx = seat.index();
        i32::from(self.lord_aggression[idx]) - i32::from(self.lord_support[idx])
    }

    pub(crate) fn observe(&mut self, event: &ViewEvent) {
        self.event_count = self.event_count.saturating_add(1);

        match event {
            ViewEvent::CardUsed {
                seat,
                kind,
                targets,
                ..
            } => {
                if kind.is_slash() && !targets.is_empty() {
                    self.active_slash = Some(ActiveSlash {
                        user: *seat,
                        remaining_targets: targets.clone(),
                    });
                } else if *kind == CardKind::Jink {
                    // Advance multi-target Slash queue when the front target dodges.
                    // For single-target Slash, keep the sole target intact so Lv Bu's
                    // Wushuang (2 Jinks required) still knows the target if the 2nd Jink fails.
                    if let Some(slash) = self.active_slash.as_mut()
                        && slash.remaining_targets.len() > 1
                        && slash.remaining_targets.first() == Some(seat)
                    {
                        slash.remaining_targets.remove(0);
                    }
                }

                // Public role clues toward Lord (Seat(0)): targeted actions only (never AOE).
                if *seat != Seat::LORD && targets.len() == 1 && targets[0] == Seat::LORD {
                    let idx = seat.index();
                    if kind.is_slash()
                        || matches!(
                            kind,
                            CardKind::Duel
                                | CardKind::Indulgence
                                | CardKind::SupplyShortage
                                | CardKind::FireAttack
                        )
                    {
                        self.lord_aggression[idx] = self.lord_aggression[idx].saturating_add(1);
                    } else if *kind == CardKind::Peach {
                        self.lord_support[idx] = self.lord_support[idx].saturating_add(2);
                    }
                }
            }
            ViewEvent::DamageDealt {
                source: Some(src),
                target,
                ..
            } => {
                if let Some(slash) = self.active_slash.as_mut()
                    && slash.user == *src
                    && slash.remaining_targets.first() == Some(target)
                {
                    slash.remaining_targets.remove(0);
                    if slash.remaining_targets.is_empty() {
                        self.active_slash = None;
                    }
                }
                if *src != Seat::LORD && *target == Seat::LORD {
                    let idx = src.index();
                    self.lord_aggression[idx] = self.lord_aggression[idx].saturating_add(1);
                }
            }
            ViewEvent::SkillTriggered { seat, skill_id, .. } => match skill_id {
                SkillId::EightDiagram => {
                    self.pending_judge_source = Some(JudgeSource::EightDiagram);
                }
                SkillId::Luoshen => {
                    self.pending_judge_source = Some(JudgeSource::Luoshen);
                }
                SkillId::Leiji => {
                    self.pending_judge_source = Some(JudgeSource::Leiji { owner: *seat });
                }
                SkillId::Tieqi => {
                    self.pending_judge_source = Some(JudgeSource::Tieqi { attacker: *seat });
                }
                SkillId::IceSword => {
                    if let Some(slash) = self.active_slash.as_mut()
                        && slash.user == *seat
                        && !slash.remaining_targets.is_empty()
                    {
                        slash.remaining_targets.remove(0);
                        if slash.remaining_targets.is_empty() {
                            self.active_slash = None;
                        }
                    }
                }
                SkillId::RenwangShield | SkillId::VineArmor => {
                    if let Some(slash) = self.active_slash.as_mut()
                        && slash.remaining_targets.first() == Some(seat)
                    {
                        slash.remaining_targets.remove(0);
                        if slash.remaining_targets.is_empty() {
                            self.active_slash = None;
                        }
                    }
                }
                SkillId::Songwei if *seat != Seat::LORD => {
                    let idx = seat.index();
                    self.lord_support[idx] = self.lord_support[idx].saturating_add(1);
                }
                _ => {}
            },
            ViewEvent::NullifyResolved {
                trick_kind,
                was_nullified,
                ..
            } if !was_nullified => match trick_kind {
                CardKind::Indulgence => {
                    self.pending_judge_source = Some(JudgeSource::Indulgence);
                }
                CardKind::SupplyShortage => {
                    self.pending_judge_source = Some(JudgeSource::SupplyShortage);
                }
                CardKind::Lightning => {
                    self.pending_judge_source = Some(JudgeSource::Lightning);
                }
                _ => {}
            },
            ViewEvent::JudgeStarted {
                seat,
                card_id,
                suit,
                rank,
            } => {
                let source = self
                    .pending_judge_source
                    .take()
                    .unwrap_or(JudgeSource::Unknown);
                self.active_judge = Some(ActiveJudge {
                    judge_seat: *seat,
                    source,
                    current_card: *card_id,
                    current_suit: *suit,
                    current_rank: *rank,
                });
            }
            ViewEvent::JudgeRetried {
                judge_seat,
                new_card,
                new_suit,
                new_rank,
                ..
            } => {
                if let Some(aj) = self.active_judge.as_mut() {
                    aj.judge_seat = *judge_seat;
                    aj.current_card = *new_card;
                    aj.current_suit = *new_suit;
                    aj.current_rank = *new_rank;
                } else {
                    self.active_judge = Some(ActiveJudge {
                        judge_seat: *judge_seat,
                        source: JudgeSource::Unknown,
                        current_card: *new_card,
                        current_suit: *new_suit,
                        current_rank: *new_rank,
                    });
                }
            }
            ViewEvent::JudgeResolved { .. } => {
                self.active_judge = None;
                self.pending_judge_source = None;
            }
            ViewEvent::PhaseEnded { .. } | ViewEvent::TurnEnded { .. } => {
                self.active_slash = None;
                self.active_judge = None;
                self.pending_judge_source = None;
            }
            _ => {}
        }
    }

    pub(crate) fn rebuild_from_history(&mut self, events: &[ViewEvent]) {
        self.reset();
        for ev in events {
            self.observe(ev);
        }
    }
}
