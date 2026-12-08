use std::fmt;

use sgs_core::{Action, CardKind, EquipSlot, PlayerView, PromptKind, Seat, SkillId, card_def};

/// Semantic matcher for `Action` target seat lists.
#[derive(Clone, Debug)]
#[allow(dead_code)]
pub enum TargetMatcher {
    Any,
    None,
    Exact(Seat),
    OneOf(Vec<Seat>),
    Contains(Seat),
    NotContaining(Seat),
}

impl TargetMatcher {
    pub fn matches(&self, targets: &[Seat]) -> bool {
        match self {
            Self::Any => true,
            Self::None => targets.is_empty(),
            Self::Exact(seat) => targets == [*seat],
            Self::OneOf(seats) => targets.len() == 1 && seats.contains(&targets[0]),
            Self::Contains(seat) => targets.contains(seat),
            Self::NotContaining(seat) => !targets.contains(seat),
        }
    }
}

impl fmt::Display for TargetMatcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Any => write!(f, "*"),
            Self::None => write!(f, "[]"),
            Self::Exact(s) => write!(f, "Seat({})", s.0),
            Self::OneOf(seats) => {
                let ids: Vec<String> = seats.iter().map(|s| format!("Seat({})", s.0)).collect();
                write!(f, "one_of({})", ids.join("|"))
            }
            Self::Contains(s) => write!(f, "contains(Seat({}))", s.0),
            Self::NotContaining(s) => write!(f, "!contains(Seat({}))", s.0),
        }
    }
}

/// Semantic matcher for `ZoneCardPick`.
#[derive(Copy, Clone, Debug)]
#[allow(dead_code)]
pub enum ZoneMatcher {
    Hand,
    Equip(Option<EquipSlot>),
    Judge,
}

/// Strongly-typed semantic predicate over `Action` (never binds brittle raw `CardId`s).
#[derive(Clone, Debug)]
#[allow(dead_code)]
pub enum ActionPredicate {
    AnyOf(Vec<ActionPredicate>),
    AllOf(Vec<ActionPredicate>),
    Not(Box<ActionPredicate>),
    Pass,
    EndPlayPhase,
    UseCardKind {
        kind: CardKind,
        target: TargetMatcher,
    },
    UseAnyDamageCardOn {
        target: TargetMatcher,
    },
    UseAoeCard,
    UseActiveSkill {
        skill: SkillId,
        target: TargetMatcher,
    },
    TriggerSkill(SkillId),
    SubmitResponseKind(Vec<CardKind>),
    PickZone(ZoneMatcher),
    DistributeAnyTo(Seat),
    Never,
}

impl ActionPredicate {
    pub fn matches(&self, action: &Action, _view: &PlayerView) -> bool {
        match self {
            Self::AnyOf(preds) => preds.iter().any(|p| p.matches(action, _view)),
            Self::AllOf(preds) => preds.iter().all(|p| p.matches(action, _view)),
            Self::Not(pred) => !pred.matches(action, _view),
            Self::Pass => matches!(action, Action::Pass),
            Self::EndPlayPhase => matches!(action, Action::EndPlayPhase),
            Self::UseCardKind { kind, target } => match action {
                Action::UseCard {
                    cards,
                    targets,
                    as_card,
                    recast: false,
                    ..
                } => effective_card_kind(cards, *as_card) == Some(*kind) && target.matches(targets),
                _ => false,
            },
            Self::UseAnyDamageCardOn { target } => match action {
                Action::UseCard {
                    cards,
                    targets,
                    as_card,
                    recast: false,
                    ..
                } => {
                    matches!(
                        effective_card_kind(cards, *as_card),
                        Some(
                            CardKind::Slash
                                | CardKind::FireSlash
                                | CardKind::ThunderSlash
                                | CardKind::Duel
                                | CardKind::FireAttack
                        )
                    ) && target.matches(targets)
                }
                _ => false,
            },
            Self::UseAoeCard => match action {
                Action::UseCard {
                    cards,
                    as_card,
                    recast: false,
                    ..
                } => matches!(
                    effective_card_kind(cards, *as_card),
                    Some(CardKind::SavageAssault | CardKind::ArcheryAttack)
                ),
                _ => false,
            },
            Self::UseActiveSkill { skill, target } => match action {
                Action::UseActiveSkill {
                    skill_id, targets, ..
                } => skill_id == skill && target.matches(targets),
                _ => false,
            },
            Self::TriggerSkill(skill) => {
                matches!(action, Action::TriggerSkill { skill_id } if skill_id == skill)
            }
            Self::SubmitResponseKind(kinds) => match action {
                Action::SubmitResponse { cards, as_card, .. } => {
                    effective_card_kind(cards, *as_card).is_some_and(|k| kinds.contains(&k))
                }
                _ => false,
            },
            Self::PickZone(zone) => match (zone, action) {
                (
                    ZoneMatcher::Hand,
                    Action::PickZoneCard {
                        pick: sgs_core::ZoneCardPick::Hand { .. },
                    },
                )
                | (
                    ZoneMatcher::Judge,
                    Action::PickZoneCard {
                        pick: sgs_core::ZoneCardPick::Judge { .. },
                    },
                ) => true,
                (
                    ZoneMatcher::Equip(expected_slot),
                    Action::PickZoneCard {
                        pick: sgs_core::ZoneCardPick::Equip { slot },
                    },
                ) => expected_slot.is_none_or(|s| s == *slot),
                _ => false,
            },
            Self::DistributeAnyTo(seat) => match action {
                Action::SubmitDistribution { assignments } => {
                    assignments.iter().any(|a| a.target == *seat)
                }
                _ => false,
            },
            Self::Never => false,
        }
    }
}

impl fmt::Display for ActionPredicate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AnyOf(preds) => {
                let parts: Vec<String> = preds.iter().map(ToString::to_string).collect();
                write!(f, "({})", parts.join(" OR "))
            }
            Self::AllOf(preds) => {
                let parts: Vec<String> = preds.iter().map(ToString::to_string).collect();
                write!(f, "({})", parts.join(" AND "))
            }
            Self::Not(p) => write!(f, "NOT({p})"),
            Self::Pass => write!(f, "Pass"),
            Self::EndPlayPhase => write!(f, "EndPlayPhase"),
            Self::UseCardKind { kind, target } => write!(f, "UseCard({kind:?} -> {target})"),
            Self::UseAnyDamageCardOn { target } => write!(f, "UseDamageCard(-> {target})"),
            Self::UseAoeCard => write!(f, "UseAoeCard(SavageAssault|ArcheryAttack)"),
            Self::UseActiveSkill { skill, target } => {
                write!(f, "UseActiveSkill({skill:?} -> {target})")
            }
            Self::TriggerSkill(skill) => write!(f, "TriggerSkill({skill:?})"),
            Self::SubmitResponseKind(kinds) => write!(f, "SubmitResponse({kinds:?})"),
            Self::PickZone(zone) => write!(f, "PickZone({zone:?})"),
            Self::DistributeAnyTo(seat) => write!(f, "DistributeAnyTo(Seat({}))", seat.0),
            Self::Never => write!(f, "Never"),
        }
    }
}

fn effective_card_kind(cards: &[sgs_core::CardId], as_card: Option<CardKind>) -> Option<CardKind> {
    as_card.or_else(|| cards.first().map(|&cid| card_def(cid).kind))
}

/// Format an `Action` semantically (showing `CardKind` and `Suit` instead of opaque `CardId`).
pub fn describe_action(action: &Action, view: &PlayerView) -> String {
    match action {
        Action::Pass => "Pass".to_string(),
        Action::EndPlayPhase => "EndPlayPhase".to_string(),
        Action::PickGeneral { general_id } => format!("PickGeneral({general_id:?})"),
        Action::UseCard {
            cards,
            targets,
            as_card,
            recast,
            skill_id,
        } => {
            let kind_str = match effective_card_kind(cards, *as_card) {
                Some(k) => format!("{k:?}"),
                None => "None".to_string(),
            };
            let t_str: Vec<String> = targets.iter().map(|s| format!("Seat({})", s.0)).collect();
            let skill_part = skill_id.map_or(String::new(), |s| format!(" via {s:?}"));
            let recast_part = if *recast { " [recast]" } else { "" };
            format!(
                "UseCard({kind_str}{skill_part}{recast_part} -> [{}])",
                t_str.join(", ")
            )
        }
        Action::UseActiveSkill {
            skill_id,
            cards,
            targets,
            option,
        } => {
            let card_kinds: Vec<String> = cards
                .iter()
                .map(|&c| format!("{:?}", card_def(c).kind))
                .collect();
            let t_str: Vec<String> = targets.iter().map(|s| format!("Seat({})", s.0)).collect();
            format!(
                "UseActiveSkill({skill_id:?}, cards=[{}], targets=[{}], opt={option:?})",
                card_kinds.join(", "),
                t_str.join(", ")
            )
        }
        Action::SubmitResponse {
            cards,
            as_card,
            skill_id,
        } => {
            let kind_str = match effective_card_kind(cards, *as_card) {
                Some(k) => format!("{k:?}"),
                None => "None".to_string(),
            };
            let skill_part = skill_id.map_or(String::new(), |s| format!(" via {s:?}"));
            format!("SubmitResponse({kind_str}{skill_part})")
        }
        Action::PickZoneCard { pick } => format!("PickZoneCard({pick:?})"),
        Action::SubmitGuanxing { top, bottom } => {
            format!("SubmitGuanxing(top={}, bottom={})", top.len(), bottom.len())
        }
        Action::SubmitDistribution { assignments } => {
            let parts: Vec<String> = assignments
                .iter()
                .map(|a| format!("{:?}->Seat({})", card_def(a.card_id).kind, a.target.0))
                .collect();
            format!("SubmitDistribution([{}])", parts.join(", "))
        }
        Action::ConfirmCards { cards } => {
            let kinds: Vec<String> = cards
                .iter()
                .map(|&c| format!("{:?}", card_def(c).kind))
                .collect();
            format!("ConfirmCards([{}])", kinds.join(", "))
        }
        Action::ConfirmTargets { targets } => {
            let t_str: Vec<String> = targets.iter().map(|s| format!("Seat({})", s.0)).collect();
            format!("ConfirmTargets([{}])", t_str.join(", "))
        }
        Action::TriggerSkill { skill_id } => format!("TriggerSkill({skill_id:?})"),
        Action::SelectOption { option_index } => {
            let key = view.my_prompt.as_ref().and_then(|p| match &p.kind {
                PromptKind::ChooseOption { options, .. } => options
                    .iter()
                    .find(|o| o.index == *option_index)
                    .map(|o| o.key),
                _ => None,
            });
            format!("SelectOption(idx={option_index}, key={key:?})")
        }
    }
}
