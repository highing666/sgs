//! Zero-cheating lightweight Heuristic AI for SGS (M3 baseline).
//!
//! Compile-time information isolation: every decision entry point accepts ONLY the acting seat's
//! projected `PlayerView` (or its explicit public draft pool), static `sgs-core` metadata,
//! `AiPreset`, and a deterministic `seed: u64` — NEVER `&GameState`.

mod eval;
mod play;
mod prompts;
mod respond;

use serde::{Deserialize, Serialize};
use sgs_core::{Action, GeneralId, PlayerView, PromptKind, Role};

/// High-level AI strength preset configured in the Lobby.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum AiPreset {
    Fast,
    #[default]
    Standard,
    Master,
}

/// Deterministic role-aware general selection for `DraftLord` / `DraftOther` (including
/// parallel non-Lord drafting in `sgs-server`).
pub fn choose_draft_general(
    my_role: Role,
    candidates: &[GeneralId],
    lord_general: Option<GeneralId>,
    preset: AiPreset,
    seed: u64,
) -> GeneralId {
    candidates
        .iter()
        .copied()
        .max_by(|&a, &b| {
            let sa = eval::draft_general_score(my_role, a, lord_general, preset, seed);
            let sb = eval::draft_general_score(my_role, b, lord_general, preset, seed);
            sa.cmp(&sb).then_with(|| b.0.cmp(&a.0))
        })
        .unwrap_or(GeneralId(0))
}

/// Zero-cheating Heuristic AI decision entry point covering all 11 frozen `PromptKind` variants
/// and all 32 generals.
///
/// Accepts ONLY `&PlayerView` (never `&GameState`), `AiPreset`, and a deterministic `seed`.
pub fn choose_action(view: &PlayerView, preset: AiPreset, seed: u64) -> Action {
    let Some(prompt) = view.my_prompt.as_ref() else {
        return Action::Pass;
    };
    let my_role = view.my_role.unwrap_or(Role::Rebel);

    match &prompt.kind {
        PromptKind::DraftLord { candidates } => Action::PickGeneral {
            general_id: choose_draft_general(Role::Lord, candidates, None, preset, seed),
        },
        PromptKind::DraftOther {
            candidates,
            lord_general,
        } => Action::PickGeneral {
            general_id: choose_draft_general(
                my_role,
                candidates,
                Some(*lord_general),
                preset,
                seed,
            ),
        },
        PromptKind::PlayPhase {
            playable_cards,
            usable_skills,
        } => play::choose_play_phase(view, playable_cards, usable_skills, seed),
        PromptKind::RespondCard {
            respond_kind,
            reason,
            required_cards,
            selectable_cards,
            usable_skills,
            min_count,
            max_count,
            allow_pass,
            nullify_ctx,
            dying_ctx,
            source_seat,
            target_seat,
        } => respond::choose_respond_card(
            view,
            &respond::RespondPromptCtx {
                respond_kind: *respond_kind,
                reason: *reason,
                required_cards,
                selectable_cards,
                usable_skills,
                min_count: *min_count,
                max_count: *max_count,
                allow_pass: *allow_pass,
                nullify_ctx: nullify_ctx.as_ref(),
                dying_ctx: dying_ctx.as_ref(),
                source_seat: *source_seat,
                target_seat: *target_seat,
            },
        ),
        PromptKind::ChooseZoneCard {
            target,
            hand_slots,
            equips,
            judge_zone,
            allow_hand,
            allow_equip,
            allow_judge,
            ..
        } => prompts::choose_zone_card(
            view,
            &prompts::ChooseZonePromptCtx {
                target: *target,
                hand_slots,
                equips,
                judge_zone,
                allow_hand: *allow_hand,
                allow_equip: *allow_equip,
                allow_judge: *allow_judge,
                seed,
            },
        ),
        PromptKind::GuanxingArrange { cards } => prompts::choose_guanxing(view, cards),
        PromptKind::DistributeCards {
            cards,
            eligible_targets,
            min_assign,
            max_assign,
            ..
        } => prompts::choose_distribute_cards(
            view,
            cards,
            eligible_targets,
            *min_assign,
            *max_assign,
        ),
        PromptKind::SelectCards {
            min_count,
            allow_pass,
            selectable_cards,
            reason,
            ..
        } => prompts::choose_select_cards(
            view,
            &prompts::SelectCardsPromptCtx {
                min_count: *min_count,
                allow_pass: *allow_pass,
                selectable_cards,
                reason: *reason,
            },
        ),
        PromptKind::SelectTargets {
            min_count,
            max_count,
            allow_pass,
            eligible_targets,
            reason,
        } => prompts::choose_select_targets(
            view,
            *min_count,
            *max_count,
            *allow_pass,
            eligible_targets,
            *reason,
        ),
        PromptKind::ChooseTriggerSkill { options, .. } => {
            prompts::choose_trigger_skill(view, options)
        }
        PromptKind::ChooseOption { reason, options } => {
            prompts::choose_option(view, *reason, options)
        }
    }
}
