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

pub use deck::{CardDef, DECK_CARDS, GENERALS, GeneralDef, card_def, general_def};
pub use determinize::{HandNegEvidence, MIN_NEG_EVIDENCE_WEIGHT, SeatHandEvidence, determinize};
pub use engine::{
    active_armor, active_weapon, apply_action, apply_judge_retrial, armor_blocks_slash,
    armor_blocks_trick, can_pindian, interrupt_to_boundary, legal_actions, push_choose_zone_card,
    push_choose_zone_card_with_reason, push_damage, push_draw_cards, push_eight_diagram,
    push_judge, push_lose_hp, push_move_cards, push_nullify_window, push_pindian,
    push_respond_slash, push_slash, reshuffle_discard_into_draw_pile, step_until_decision,
    validate_action,
};
pub use events::{EventSink, GameEvent, NoopSink, RecordingSink};
pub use protocol::{
    Action, ActionError, ActiveDecisionView, CardAssignment, CardView, ChooseOptionReason,
    ChooseZoneReason, CollateralTargetHint, DyingContext, EquipSlotsView, GodView, JudgeCardView,
    NullifyContext, PlayableCardHint, PlayerView, ProcessingCardView, Prompt, PromptKind,
    PromptOption, RespondKind, SeatGodView, SeatPublicView, SelectCardsReason, SelectTargetsReason,
    SkillSource, SpecialPileView, StepOutcome, TriggerSkillOption, UsableSkillHint, ViewerScope,
    ZoneCardPick,
};
pub use replay::{
    CheckpointHash, ENGINE_VERSION, RULESET_ID, RecordedAction, Replay, ReplayError,
    ReplayRecorder, ReplayTrace,
};
pub use rng::{GameRng, StableHasher};
pub use scenario::{CardSpec, ScenarioBuilder, ScenarioRunner};
pub use skills::{SkillBucket, SkillId, SkillMeta, Timing, TimingMask, skill_meta};
pub use state::{
    CONTINUATION_STACK_CAP, CardZones, Frame, GameState, InvariantError, JudgeResult,
    MOVE_BATCH_MAX_CARDS, MOVE_BATCH_POOL_CAP, NullifyOutcome, PendingDecision,
    PendingDecisionKind, PindianOutcome, PlayerState, StackEntry,
};
pub use types::{
    CARD_COUNT, CardCategory, CardColor, CardId, CardKind, CardMask, CardPlay, CardSet,
    DamageElement, EquipSlot, FixedVec, GENERAL_COUNT, Gender, GeneralId, HiddenHandSlot,
    JudgeCard, Kingdom, MatchConfig, MatchResult, MatchStatus, MoveReason, Phase, PromptId, Rank,
    Role, SEAT_COUNT, Seat, SpecialPileKind, Suit, TURN_LIMIT, Zone,
};
pub use view::{
    LeakError, build_blind_hand_slots, current_prompt, project_god_view, project_view,
    resolve_blind_hand_slot, verify_zero_leakage,
};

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
