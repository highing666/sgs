pub mod deck;
pub mod determinize;
pub mod engine;
pub mod events;
pub mod protocol;
pub mod queries;
pub mod replay;
pub mod rng;
pub mod scenario;
pub mod skills;
pub mod state;
pub mod types;
pub mod view;
pub(crate) mod visibility;

pub use deck::{CardDef, DECK_CARDS, GENERALS, GeneralDef, card_def, general_def};
pub use determinize::{
    HandNegEvidence, MIN_NEG_EVIDENCE_WEIGHT, SeatDeterminizer, SeatHandEvidence, SimPlayerView,
    SimWorld, determinize,
};
#[cfg(feature = "test-hooks")]
pub use engine::{
    ChooseZoneRequest, apply_judge_retrial, armor_blocks_slash, armor_blocks_trick,
    interrupt_to_boundary, push_choose_zone_card, push_damage, push_draw_cards, push_eight_diagram,
    push_judge, push_lose_hp, push_move_cards, push_nullify_window, push_pindian,
    push_respond_slash, push_slash, reshuffle_discard_into_draw_pile,
};
pub use engine::{
    active_armor, active_weapon, apply_action, can_pindian, legal_actions, step_until_decision,
    validate_action,
};
pub use events::{EventSink, GameEvent, NoopSink, RecordingSink, ViewEvent};
pub use protocol::{
    Action, ActionError, ActiveDecisionView, CardAssignment, CardTargetCapOverride, CardView,
    ChooseOptionReason, ChooseZoneReason, CollateralTargetHint, DyingContext, EquipSlotsView,
    EquipZoneCardView, GodView, JudgeCardView, NullifyContext, PlayableCardHint, PlayerView,
    ProcessingCardView, Prompt, PromptKind, PromptOption, PromptOptionKey, RangeBypassRule,
    RespondKind, RespondReason, RespondSkillHint, SeatGodView, SeatPublicView, SelectCardsReason,
    SelectTargetsReason, SkillCardCountRule, SkillOptionHint, SkillSource, SkillWireKind,
    SpecialPileView, StepOutcome, TriggerSkillOption, UsableSkillHint, ViewerScope, ZoneCardPick,
};
pub use queries::draft_other_pool;
pub use replay::{
    CheckpointHash, ENGINE_VERSION, RULESET_ID, RecordedAction, Replay, ReplayError,
    ReplayRecorder, ReplayTrace,
};
pub use rng::{GameRng, StableHasher};
pub use scenario::{CardSpec, ScenarioBuilder, ScenarioRunner};
pub use skills::{
    SkillBucket, SkillId, SkillMeta, Timing, TimingMask, limited_skill_bit, phase_once_skill_bit,
    skill_meta,
};
pub use state::{
    CONTINUATION_STACK_CAP, CardZones, GameState, InvariantError, MOVE_BATCH_MAX_CARDS,
    MOVE_BATCH_POOL_CAP, PlayerState, TianyiState,
};
#[cfg(feature = "test-hooks")]
pub use state::{Frame, JudgeResult, NullifyOutcome, PendingDecision, PindianOutcome, StackEntry};
pub use types::{
    CARD_COUNT, CardCategory, CardColor, CardId, CardKind, CardMask, CardPlay, CardSet,
    DamageElement, EquipSlot, FixedVec, GENERAL_COUNT, Gender, GeneralId, HiddenHandSlot,
    JudgeCard, Kingdom, MatchConfig, MatchResult, MatchStatus, MoveReason, Phase, PromptId, Rank,
    Role, SEAT_COUNT, Seat, SpecialPileKind, Suit, TURN_LIMIT, Zone,
};
pub use view::{
    LeakError, current_prompt, project_event, project_events, project_god_event,
    project_god_events, project_god_view, project_view, verify_events_zero_leakage,
    verify_zero_leakage, verify_zero_leakage_with_events,
};
#[cfg(feature = "test-hooks")]
pub use view::{build_blind_hand_slots, resolve_blind_hand_slot};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seat_validates_eight_player_bounds() {
        assert_eq!(Seat::new(0), Some(Seat(0)));
        assert_eq!(Seat::new(7), Some(Seat(7)));
        assert_eq!(Seat::new(8), None);
    }
}
