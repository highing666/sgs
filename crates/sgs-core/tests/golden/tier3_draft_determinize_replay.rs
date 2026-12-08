use std::collections::HashSet;

use rand_chacha::ChaCha8Rng;
use rand_core::SeedableRng;
use sgs_core::determinize::{HandNegEvidence, SeatHandEvidence, determinize};
use sgs_core::engine::{
    ChooseZoneRequest, apply_action, legal_actions, push_choose_zone_card, step_until_decision,
    validate_action,
};
use sgs_core::replay::{
    CheckpointHash, ENGINE_VERSION, RULESET_ID, Replay, ReplayError, ReplayRecorder,
};
use sgs_core::scenario::{CardSpec, ScenarioBuilder};
use sgs_core::{
    Action, ActionError, CardId, CardKind, GameEvent, GameState, GeneralId, HiddenHandSlot,
    MatchConfig, MatchResult, MatchStatus, MoveReason, NoopSink, Phase, PromptId, PromptKind,
    RecordingSink, Role, SEAT_COUNT, Seat, SkillId, SpecialPileKind, StepOutcome, Suit,
    ViewerScope, Zone, ZoneCardPick, card_def, current_prompt, general_def, project_view,
    resolve_blind_hand_slot, verify_zero_leakage,
};

#[test]
fn t3_09_new_match_two_stage_draft_determinism_pools_zero_leakage_and_opening_deal() {
    let config = MatchConfig::standard_eight_player();
    let mut state_a = GameState::new_match(config, 2201);
    let state_b = GameState::new_match(config, 2201);
    let state_other_seed = GameState::new_match(config, 2202);

    // 1. Deterministic bit-exact initial state & role distribution (1 Lord, 2 Loyalists, 4 Rebels, 1 Renegade)
    assert_eq!(state_a.state_hash(), state_b.state_hash());
    assert_ne!(state_a.state_hash(), state_other_seed.state_hash());
    assert_eq!(state_a.status, MatchStatus::Drafting);
    assert_eq!(state_a.general_skills_enabled_mask, 0xFF);
    assert!(state_a.verify_invariants().is_ok());
    assert!(verify_zero_leakage(&state_a).is_ok());

    assert_eq!(state_a.players[0].role, Role::Lord);
    assert!(state_a.players[0].role_revealed);
    let mut role_counts = [0u8; 4];
    for p in &state_a.players {
        match p.role {
            Role::Lord => role_counts[0] += 1,
            Role::Loyalist => role_counts[1] += 1,
            Role::Rebel => role_counts[2] += 1,
            Role::Renegade => role_counts[3] += 1,
        }
    }
    assert_eq!(role_counts, [1, 2, 4, 1]);
    for p in state_a.players.iter().skip(1) {
        assert!(!p.role_revealed);
    }

    // All 160 cards start in DrawPile before draft completes
    assert_eq!(state_a.zones.draw_pile().len(), 160);

    let mut sink = RecordingSink::new();

    // 2. Stage 1: DraftLord (Seat 0 picks 1 from 5: 3 Lord generals + 2 non-Lord generals)
    let lord_prompt = match step_until_decision(&mut state_a, &mut sink) {
        StepOutcome::NeedDecision(p) => p,
        other => panic!("expected DraftLord prompt, got {other:?}"),
    };
    assert_eq!(lord_prompt.seat, Seat::LORD);
    let lord_candidates = match &lord_prompt.kind {
        PromptKind::DraftLord { candidates } => candidates.clone(),
        other => panic!("expected DraftLord, got {other:?}"),
    };
    assert_eq!(lord_candidates.len(), 5);
    let lord_pool_set: HashSet<GeneralId> = lord_candidates.iter().copied().collect();
    assert_eq!(lord_pool_set.len(), 5);
    let lord_general_count = lord_candidates
        .iter()
        .filter(|&&g| general_def(g).is_lord_general)
        .count();
    assert_eq!(
        lord_general_count, 3,
        "DraftLord pool must contain 3 Lord generals + 2 non-Lord generals"
    );

    // Zero leakage during DraftLord: other seats cannot see Lord's prompt or candidates
    assert!(verify_zero_leakage(&state_a).is_ok());
    let view_s0 = project_view(&state_a, ViewerScope::Seat(Seat(0)));
    assert!(matches!(
        view_s0.my_prompt.as_ref().map(|p| &p.kind),
        Some(PromptKind::DraftLord { .. })
    ));
    let view_s1 = project_view(&state_a, ViewerScope::Seat(Seat(1)));
    assert!(view_s1.my_prompt.is_none());
    assert_eq!(view_s1.seats[0].general, None);
    assert_eq!(view_s1.seats[0].hp, 0);
    assert_eq!(view_s1.seats[0].max_hp, 0);

    // Reject general not in Lord's candidate pool
    let invalid_general = (0..32u8)
        .map(GeneralId)
        .find(|g| !lord_candidates.contains(g))
        .unwrap();
    assert!(matches!(
        validate_action(
            &state_a,
            &lord_prompt,
            &Action::PickGeneral {
                general_id: invalid_general
            }
        ),
        Err(ActionError::InvalidCardSelection(_))
    ));

    let mut legal = Vec::new();
    legal_actions(&state_a, &lord_prompt, &mut legal);
    assert_eq!(legal.len(), 5);

    let chosen_lord = lord_candidates[0];
    let lord_base_hp = general_def(chosen_lord).max_hp;
    apply_action(
        &mut state_a,
        Action::PickGeneral {
            general_id: chosen_lord,
        },
        &mut sink,
    )
    .expect("valid Lord pick");
    assert!(state_a.verify_invariants().is_ok());
    assert!(verify_zero_leakage(&state_a).is_ok());

    // Lord general is immediately revealed with +1 max_hp and +1 initial hp
    assert_eq!(state_a.players[0].general, chosen_lord);
    assert!(state_a.players[0].general_revealed);
    assert_eq!(state_a.players[0].max_hp, lord_base_hp + 1);
    assert_eq!(state_a.players[0].hp, lord_base_hp + 1);

    // 3. Stage 2: DraftOther (Seats 1..=7 sequentially in Seat Order, 3 distinct non-overlapping candidates each)
    let mut all_other_candidates: HashSet<GeneralId> = HashSet::new();
    let mut picked_generals = vec![chosen_lord];

    for seat_idx in 1..SEAT_COUNT {
        let prompt = match step_until_decision(&mut state_a, &mut sink) {
            StepOutcome::NeedDecision(p) => p,
            other => panic!("expected DraftOther for Seat({seat_idx}), got {other:?}"),
        };
        assert_eq!(prompt.seat, Seat(seat_idx));
        let (candidates, seen_lord) = match &prompt.kind {
            PromptKind::DraftOther {
                candidates,
                lord_general,
            } => (candidates.clone(), *lord_general),
            other => panic!("expected DraftOther, got {other:?}"),
        };
        assert_eq!(seen_lord, chosen_lord);
        assert_eq!(candidates.len(), 3);
        for &g in &candidates {
            assert_ne!(g, chosen_lord, "Lord general must not appear in DraftOther");
            assert!(
                all_other_candidates.insert(g),
                "DraftOther pools across the 7 seats must be non-overlapping; duplicate {g:?}"
            );
        }

        // Zero leakage during DraftOther:
        // - Active seat sees Lord's general + own prompt, NEVER previous seats' hidden picks or HP
        assert!(verify_zero_leakage(&state_a).is_ok());
        let viewer_view = project_view(&state_a, ViewerScope::Seat(Seat(seat_idx)));
        assert_eq!(viewer_view.seats[0].general, Some(chosen_lord));
        assert_eq!(viewer_view.seats[0].max_hp, lord_base_hp + 1);
        for prev in 1..seat_idx {
            assert_eq!(
                viewer_view.seats[usize::from(prev)].general,
                None,
                "previous hidden pick of Seat({prev}) leaked to Seat({seat_idx})"
            );
            assert_eq!(
                viewer_view.seats[usize::from(prev)].hp,
                0,
                "previous hidden pick HP of Seat({prev}) leaked to Seat({seat_idx})"
            );
            assert_eq!(
                viewer_view.seats[usize::from(prev)].max_hp,
                0,
                "previous hidden pick max_hp of Seat({prev}) leaked to Seat({seat_idx})"
            );
        }
        // - Other seats do not receive this seat's DraftOther prompt
        let lord_view = project_view(&state_a, ViewerScope::Seat(Seat::LORD));
        assert!(lord_view.my_prompt.is_none());

        let mut other_legal = Vec::new();
        legal_actions(&state_a, &prompt, &mut other_legal);
        assert_eq!(other_legal.len(), 3);

        let chosen = candidates[0];
        picked_generals.push(chosen);
        apply_action(
            &mut state_a,
            Action::PickGeneral { general_id: chosen },
            &mut sink,
        )
        .expect("valid DraftOther pick");
        assert!(state_a.verify_invariants().is_ok());
        assert!(verify_zero_leakage(&state_a).is_ok());
    }

    assert_eq!(all_other_candidates.len(), 21);

    // Immediately after Seat 7 picks: all 8 generals revealed, 4 cards dealt each, DrawPile = 128
    assert_eq!(state_a.status, MatchStatus::Playing);
    assert_eq!(state_a.turn_count, 0);
    for s in 0..SEAT_COUNT {
        assert!(state_a.players[usize::from(s)].general_revealed);
        assert_eq!(state_a.zones.hand(Seat(s)).len(), 4);
    }
    assert_eq!(state_a.zones.draw_pile().len(), 128);

    // 4. Stepping now enters Lord's Turn 1 PlayPhase (Prepare -> Judge -> Draw 2 -> Play)
    let first_play = match step_until_decision(&mut state_a, &mut sink) {
        StepOutcome::NeedDecision(p) => p,
        other => panic!("expected Lord Turn 1 PlayPhase, got {other:?}"),
    };
    assert_eq!(first_play.seat, Seat::LORD);
    assert!(matches!(first_play.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(state_a.status, MatchStatus::Playing);
    assert_eq!(state_a.turn_count, 1);
    assert_eq!(state_a.round, 1);

    // All 8 generals revealed & distinct & recorded in draft_picks
    let distinct_picks: HashSet<GeneralId> = picked_generals.iter().copied().collect();
    assert_eq!(distinct_picks.len(), 8);
    assert_eq!(state_a.draft_picks.as_slice(), picked_generals.as_slice());
    for s in 0..usize::from(SEAT_COUNT) {
        let p = &state_a.players[s];
        let def = general_def(picked_generals[s]);
        assert_eq!(p.general, picked_generals[s]);
        assert!(p.general_revealed);
        assert_eq!(p.kingdom, def.kingdom);
        assert_eq!(p.gender, def.gender);
        let expected_max = if s == 0 { def.max_hp + 1 } else { def.max_hp };
        assert_eq!(p.max_hp, expected_max);
        assert_eq!(p.hp, expected_max);
    }

    // Opening deal: every non-Lord seat has 4 cards; Lord has 4 + 2 (Turn 1 Draw phase) = 6 cards; DrawPile = 160 - 34 = 126
    assert_eq!(state_a.zones.hand(Seat::LORD).len(), 6);
    for s in 1..SEAT_COUNT {
        assert_eq!(state_a.zones.hand(Seat(s)).len(), 4);
    }
    assert_eq!(state_a.zones.draw_pile().len(), 126);
    assert!(state_a.verify_invariants().is_ok());
    assert!(verify_zero_leakage(&state_a).is_ok());

    // Verify opening deal events occurred in Seat Order before TurnStarted
    let turn_started_pos = sink
        .events()
        .iter()
        .position(|e| matches!(e, GameEvent::TurnStarted { seat: Seat(0), .. }))
        .expect("TurnStarted for Lord");
    let dealt_seats: Vec<Seat> = sink.events()[..turn_started_pos]
        .iter()
        .filter_map(|e| match e {
            GameEvent::CardsMoved {
                cards,
                to: sgs_core::Zone::Hand(seat),
                ..
            } if cards.len() == 4 => Some(*seat),
            _ => None,
        })
        .collect();
    assert_eq!(
        dealt_seats,
        vec![
            Seat(0),
            Seat(1),
            Seat(2),
            Seat(3),
            Seat(4),
            Seat(5),
            Seat(6),
            Seat(7),
        ]
    );
}

#[test]
fn t3_10_determinize_preserves_viewer_projection_and_160_card_invariants_across_all_seats() {
    let mut runner = ScenarioBuilder::new(2210)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_role(Seat(3), Role::Rebel)
        .seat_role(Seat(4), Role::Rebel)
        .seat_role(Seat(5), Role::Rebel)
        .seat_role(Seat(6), Role::Rebel)
        .seat_role(Seat(7), Role::Renegade)
        .seat_dead(Seat(3))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Peach),
            ],
        )
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Alcohol),
                CardSpec::kind(CardKind::Nullification),
            ],
        )
        .seat_hand(
            Seat(2),
            &[
                CardSpec::kind(CardKind::Peach),
                CardSpec::kind(CardKind::Duel),
                CardSpec::kind(CardKind::ExNihilo),
            ],
        )
        .seat_hand(
            Seat(4),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_hand(Seat(5), &[CardSpec::kind(CardKind::Snatch)])
        .seat_hand(
            Seat(6),
            &[
                CardSpec::kind(CardKind::IronChain),
                CardSpec::kind(CardKind::FireAttack),
            ],
        )
        .seat_hand(
            Seat(7),
            &[
                CardSpec::kind(CardKind::Peach),
                CardSpec::kind(CardKind::Nullification),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_equip(Seat(0), CardSpec::kind(CardKind::EightDiagram))
        .seat_equip(Seat(1), CardSpec::kind(CardKind::ZhugeCrossbow))
        .seat_judge(Seat(2), CardSpec::kind(CardKind::Indulgence), None)
        .seat_special_pile(
            Seat(2),
            SpecialPileKind::Qianxun,
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_special_pile(
            Seat(4),
            SpecialPileKind::PublicPile,
            &[CardSpec::kind(CardKind::Dismantlement)],
        )
        .discard_pile(&[
            CardSpec::kind(CardKind::Lightning),
            CardSpec::kind(CardKind::Axe),
        ])
        .start_at(Seat(0), Phase::Play)
        .build();

    let _ = runner.expect_prompt(Seat(0));
    let truth = *runner.state();
    assert!(truth.verify_invariants().is_ok());

    // Sampled role permutation swaps hidden roles relative to truth, and intentionally tries
    // a bogus role on dead Seat(3) & Lord Seat(0) to prove known roles are never overwritten.
    let sampled_roles = [
        Role::Rebel,    // Lord at Seat(0) is known -> must remain Role::Lord
        Role::Renegade, // hidden
        Role::Rebel,    // hidden
        Role::Loyalist, // dead Seat(3) is revealed Rebel -> must remain Role::Rebel
        Role::Loyalist, // hidden
        Role::Loyalist, // hidden
        Role::Rebel,    // hidden
        Role::Rebel,    // hidden
    ];

    let mut sim_rng = ChaCha8Rng::seed_from_u64(99001);

    for s in 0..SEAT_COUNT {
        let viewer = Seat(s);
        let det = determinize(
            &truth,
            viewer,
            sampled_roles,
            &HandNegEvidence::default(),
            &mut sim_rng,
        );

        // 1. Exact PlayerView equality before and after determinize
        let view_truth = project_view(&truth, ViewerScope::Seat(viewer));
        let view_det = project_view(&det, ViewerScope::Seat(viewer));
        assert_eq!(
            view_det, view_truth,
            "PlayerView diverged after determinize for viewer {viewer:?}"
        );

        // 2. 160-card conservation, valid stack, and zero leakage
        assert!(det.verify_invariants().is_ok());
        assert!(verify_zero_leakage(&det).is_ok());

        // 3. Embedded RNG cursor/seed must be isolated from truth
        assert_ne!(det.rng, truth.rng);

        // 4. Known roles fixed; hidden roles applied from sampled_roles
        assert_eq!(det.players[0].role, Role::Lord);
        assert_eq!(det.players[3].role, Role::Rebel);
        assert_eq!(
            det.players[viewer.index()].role,
            truth.players[viewer.index()].role
        );
        for other in 1..usize::from(SEAT_COUNT) {
            if other != 3 && other != viewer.index() {
                assert_eq!(det.players[other].role, sampled_roles[other]);
            }
        }

        // 5. Public zones & viewer's own known zones preserved exactly
        assert_eq!(det.zones.discard_pile(), truth.zones.discard_pile());
        assert_eq!(det.zones.processing_zone(), truth.zones.processing_zone());
        for s in 0..SEAT_COUNT {
            let seat = Seat(s);
            for slot in sgs_core::EquipSlot::ALL {
                assert_eq!(det.zones.equip(seat, slot), truth.zones.equip(seat, slot));
            }
            assert_eq!(det.zones.judge_zone(seat), truth.zones.judge_zone(seat));
        }
        let pub_pile_truth: Vec<CardId> = truth
            .zones
            .special_pile_iter(Seat(4), SpecialPileKind::PublicPile)
            .collect();
        let pub_pile_det: Vec<CardId> = det
            .zones
            .special_pile_iter(Seat(4), SpecialPileKind::PublicPile)
            .collect();
        assert_eq!(pub_pile_det, pub_pile_truth);

        if truth.players[viewer.index()].alive {
            assert_eq!(det.zones.hand(viewer), truth.zones.hand(viewer));
        }
        let qx_truth: Vec<CardId> = truth
            .zones
            .special_pile_iter(Seat(2), SpecialPileKind::Qianxun)
            .collect();
        let qx_det: Vec<CardId> = det
            .zones
            .special_pile_iter(Seat(2), SpecialPileKind::Qianxun)
            .collect();
        assert_eq!(qx_det.len(), qx_truth.len());
        if viewer == Seat(2) {
            assert_eq!(qx_det, qx_truth);
        }

        // 6. Unknown cards genuinely redistributed (draw pile order differs from truth)
        assert_ne!(det.zones.draw_pile(), truth.zones.draw_pile());
    }

    // 7. Determinize during active ChooseZoneCard blind-pick keeps pending_blind_map consistent
    let mut blind_truth = truth;
    blind_truth.pending = Default::default();
    push_choose_zone_card(
        &mut blind_truth,
        ChooseZoneRequest {
            allow_hand: true,
            allow_equip: true,
            allow_judge: false,
            ..ChooseZoneRequest::new(Seat(0), Seat(1), Zone::Hand(Seat(0)), MoveReason::Obtain)
        },
    );
    let mut noop = NoopSink;
    let prompt = match step_until_decision(&mut blind_truth, &mut noop) {
        StepOutcome::NeedDecision(p) => p,
        other => panic!("expected ChooseZoneCard, got {other:?}"),
    };
    assert!(matches!(prompt.kind, PromptKind::ChooseZoneCard { .. }));

    let mut det_blind = determinize(
        &blind_truth,
        Seat(0),
        sampled_roles,
        &HandNegEvidence::default(),
        &mut sim_rng,
    );
    assert_eq!(
        project_view(&det_blind, ViewerScope::Seat(Seat(0))),
        project_view(&blind_truth, ViewerScope::Seat(Seat(0)))
    );
    assert!(det_blind.verify_invariants().is_ok());

    // Every HiddenHandSlot must map into det_blind's redistributed Seat(1) hand
    let det_hand_1 = det_blind.zones.hand(Seat(1)).to_vec();
    for i in 0..det_hand_1.len() {
        let resolved = resolve_blind_hand_slot(&det_blind, HiddenHandSlot(i as u8))
            .expect("valid blind slot after determinize");
        assert!(
            det_hand_1.contains(&resolved),
            "pending_blind_map contained stale card {resolved:?} not in det_blind Seat(1) hand"
        );
    }
    apply_action(
        &mut det_blind,
        Action::PickZoneCard {
            pick: ZoneCardPick::Hand {
                slot: HiddenHandSlot(0),
            },
        },
        &mut noop,
    )
    .expect("blind pick succeeds on determinized state");
    let _ = step_until_decision(&mut det_blind, &mut noop);
    assert!(det_blind.verify_invariants().is_ok());
    assert_eq!(
        det_blind.zones.hand(Seat(0)).len(),
        truth.zones.hand(Seat(0)).len() + 1
    );
    assert_eq!(
        det_blind.zones.hand(Seat(1)).len(),
        truth.zones.hand(Seat(1)).len() - 1
    );
}

#[test]
fn t3_11_determinize_negative_evidence_weights_shift_hidden_hand_distribution() {
    let mut runner = ScenarioBuilder::new(2211)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Peach),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Alcohol),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = runner.expect_prompt(Seat(0));
    let truth = *runner.state();
    let roles = core::array::from_fn(|i| truth.players[i].role);

    let neutral = HandNegEvidence::default();
    let mut downweighted = HandNegEvidence::default();
    downweighted.seats[1].jink = 0.05;
    downweighted.seats[1].peach = 0.05;

    let mut rng_neutral = ChaCha8Rng::seed_from_u64(4242);
    let mut rng_weighted = ChaCha8Rng::seed_from_u64(4242);

    let samples = 400usize;
    let mut neutral_jinks = 0usize;
    let mut neutral_peaches = 0usize;
    let mut weighted_jinks = 0usize;
    let mut weighted_peaches = 0usize;

    let view_truth = project_view(&truth, ViewerScope::Seat(Seat(0)));

    for _ in 0..samples {
        let det_n = determinize(&truth, Seat(0), roles, &neutral, &mut rng_neutral);
        let det_w = determinize(&truth, Seat(0), roles, &downweighted, &mut rng_weighted);

        assert!(det_n.verify_invariants().is_ok());
        assert!(det_w.verify_invariants().is_ok());
        assert_eq!(project_view(&det_n, ViewerScope::Seat(Seat(0))), view_truth);
        assert_eq!(project_view(&det_w, ViewerScope::Seat(Seat(0))), view_truth);

        for &c in det_n.zones.hand(Seat(1)) {
            match card_def(c).kind {
                CardKind::Jink => neutral_jinks += 1,
                CardKind::Peach => neutral_peaches += 1,
                _ => {}
            }
        }
        for &c in det_w.zones.hand(Seat(1)) {
            match card_def(c).kind {
                CardKind::Jink => weighted_jinks += 1,
                CardKind::Peach => weighted_peaches += 1,
                _ => {}
            }
        }
    }

    assert!(
        weighted_jinks * 4 < neutral_jinks,
        "expected negative evidence to sharply reduce Jink probability (neutral={neutral_jinks}, weighted={weighted_jinks})"
    );
    assert!(
        weighted_peaches * 4 < neutral_peaches,
        "expected negative evidence to sharply reduce Peach probability (neutral={neutral_peaches}, weighted={weighted_peaches})"
    );

    // Hard-zero weight eliminates Jinks when non-Jinks exist in unknown pool
    let mut zero_jink = HandNegEvidence::default();
    zero_jink.seats[1].jink = 0.0;
    let mut rng_zero = ChaCha8Rng::seed_from_u64(7777);
    for _ in 0..50 {
        let det = determinize(&truth, Seat(0), roles, &zero_jink, &mut rng_zero);
        assert!(det.verify_invariants().is_ok());
        assert!(
            det.zones
                .hand(Seat(1))
                .iter()
                .all(|&c| card_def(c).kind != CardKind::Jink),
            "hard-zero jink weight should exclude Jink when plenty of other cards exist"
        );
    }

    // Verify linear regression decay formula on draw & reset on empty hand
    let mut ev = SeatHandEvidence::neutral();
    ev.jink = 0.2;
    ev.decay_on_draw(2, 2); // (2 * 0.2 + 2 * 1.0) / 4 = 0.6
    assert!((ev.jink - 0.6).abs() < 1e-5, "got {}", ev.jink);
    ev.reset();
    assert_eq!(ev, SeatHandEvidence::neutral());
}

fn record_full_match(
    config: MatchConfig,
    seed: u64,
    checkpoint_interval: Option<u32>,
) -> (GameState, Replay) {
    let mut state = GameState::new_match(config, seed);
    let mut recorder = ReplayRecorder::new(config, seed, checkpoint_interval);
    let mut sink = NoopSink;
    let mut legal = Vec::new();

    loop {
        match step_until_decision(&mut state, &mut sink) {
            StepOutcome::NeedDecision(prompt) => {
                legal_actions(&state, &prompt, &mut legal);
                assert!(
                    !legal.is_empty(),
                    "legal_actions must not be empty for prompt {:?}",
                    prompt.kind
                );
                let action = legal[0].clone();
                apply_action(&mut state, action.clone(), &mut sink).expect("legal action succeeds");
                recorder.record_action(&prompt, &action, &state);
            }
            StepOutcome::Finished(result) => {
                let replay = recorder.finish(&state, result);
                return (state, replay);
            }
        }
    }
}

#[test]
fn t3_12_replay_json_roundtrip_verifies_bit_exact_state_hash_and_checkpoints() {
    let config = MatchConfig::standard_eight_player();
    let (final_state, replay) = record_full_match(config, 2212, Some(25));

    let expected_result = final_state
        .result
        .expect("finished match must carry a MatchResult");
    assert_eq!(replay.engine_version, ENGINE_VERSION);
    assert_eq!(replay.ruleset_id, RULESET_ID);
    assert_eq!(replay.initial_seed, 2212);
    assert_eq!(replay.result, expected_result);
    assert_eq!(replay.final_state_hash, final_state.state_hash());
    assert_eq!(replay.draft_picks, final_state.draft_picks);
    assert!(
        !replay.checkpoint_hashes.is_empty(),
        "expected periodic checkpoints across full match"
    );

    // JSON round-trip
    let json = replay.to_json().expect("replay serializes to JSON");
    let decoded = Replay::from_json(&json).expect("replay deserializes from JSON");
    assert_eq!(decoded, replay);

    // Detached bit-exact verification
    let trace = decoded
        .verify_and_replay()
        .expect("clean replay passes bit-exact verification");
    assert_eq!(trace.final_state_hash, final_state.state_hash());
    assert_eq!(trace.total_steps, replay.actions.len());
    assert_eq!(trace.result, expected_result);
    assert_eq!(trace.draft_picks, final_state.draft_picks);

    // Replay with RecordingSink produces MatchFinished event and identical hash
    let mut rec_sink = RecordingSink::new();
    let trace_with_sink = decoded
        .verify_and_replay_with_sink(&mut rec_sink)
        .expect("replay with sink succeeds");
    assert_eq!(trace_with_sink, trace);
    assert!(rec_sink.events().iter().any(|e| matches!(
        e,
        GameEvent::MatchFinished { result } if *result == expected_result
    )));
}

#[test]
fn t3_13_replay_rejects_tampering_version_mismatch_and_malformed_json() {
    let config = MatchConfig {
        seat_count: SEAT_COUNT,
        turn_limit: 8,
    };
    let (_final_state, base) = record_full_match(config, 2213, Some(5));
    assert!(base.verify_and_replay().is_ok());

    // 1. Tampered final_state_hash
    let mut bad_hash = base.clone();
    bad_hash.final_state_hash ^= 1;
    assert!(matches!(
        bad_hash.verify_and_replay(),
        Err(ReplayError::HashMismatch { .. })
    ));

    // 2. Tampered checkpoint hash
    let mut bad_cp = base.clone();
    bad_cp.checkpoint_hashes[0].state_hash ^= 1;
    assert!(matches!(
        bad_cp.verify_and_replay(),
        Err(ReplayError::CheckpointHashMismatch { .. })
    ));

    // 3. Out-of-range checkpoint step_index
    let mut bad_cp_range = base.clone();
    bad_cp_range.checkpoint_hashes.push(CheckpointHash {
        step_index: (base.actions.len() as u32) + 10,
        state_hash: 0,
    });
    assert!(matches!(
        bad_cp_range.verify_and_replay(),
        Err(ReplayError::CheckpointOutOfRange { .. })
    ));

    // 4. Incompatible engine_version
    let mut bad_ver = base.clone();
    bad_ver.engine_version = "0.0.0-incompatible".to_owned();
    assert!(matches!(
        bad_ver.verify_and_replay(),
        Err(ReplayError::VersionMismatch { .. })
    ));

    // 5. Incompatible ruleset_id
    let mut bad_ruleset = base.clone();
    bad_ruleset.ruleset_id = "other-ruleset-v99".to_owned();
    assert!(matches!(
        bad_ruleset.verify_and_replay(),
        Err(ReplayError::RulesetMismatch { .. })
    ));

    // 6. Tampered draft_picks
    let mut bad_draft = base.clone();
    bad_draft.draft_picks[0] = GeneralId((bad_draft.draft_picks[0].0 + 1) % 32);
    assert!(matches!(
        bad_draft.verify_and_replay(),
        Err(ReplayError::DraftPicksMismatch { .. })
    ));

    // 7. Tampered result
    let mut bad_result = base.clone();
    bad_result.result = if base.result == MatchResult::RebelWin {
        MatchResult::RenegadeWin
    } else {
        MatchResult::RebelWin
    };
    assert!(matches!(
        bad_result.verify_and_replay(),
        Err(ReplayError::UnexpectedResult { .. })
    ));

    // 8. Tampered prompt_id
    let mut bad_prompt_id = base.clone();
    bad_prompt_id.actions[0].prompt_id = PromptId(99_999);
    assert!(matches!(
        bad_prompt_id.verify_and_replay(),
        Err(ReplayError::PromptIdMismatch { step: 0, .. })
    ));

    // 9. Tampered seat
    let mut bad_seat = base.clone();
    bad_seat.actions[0].seat = Seat(5);
    assert!(matches!(
        bad_seat.verify_and_replay(),
        Err(ReplayError::SeatMismatch { step: 0, .. })
    ));

    // 10. Illegal action
    let mut bad_action = base.clone();
    bad_action.actions[0].action = Action::EndPlayPhase;
    assert!(matches!(
        bad_action.verify_and_replay(),
        Err(ReplayError::ActionFailed {
            step: 0,
            error: ActionError::WrongActionForPrompt
        })
    ));

    // 11. Truncated actions -> NotFinished
    let mut truncated = base.clone();
    truncated.actions.pop();
    truncated.checkpoint_hashes.clear();
    assert_eq!(truncated.verify_and_replay(), Err(ReplayError::NotFinished));

    // 12. Extra trailing action -> MatchAlreadyFinished
    let mut trailing = base.clone();
    let extra = trailing.actions.last().unwrap().clone();
    trailing.actions.push(extra);
    assert!(matches!(
        trailing.verify_and_replay(),
        Err(ReplayError::ActionFailed {
            error: ActionError::MatchAlreadyFinished,
            ..
        })
    ));

    // 13. Malformed JSON
    assert!(matches!(
        Replay::from_json("{not valid json"),
        Err(ReplayError::JsonError(_))
    ));
}

#[test]
fn t3_14_determinize_mid_pindian_remaps_hidden_initiator_card_without_leak_or_corruption() {
    let mut runner = ScenarioBuilder::new(2214)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Peach),
            ],
        )
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Alcohol),
                CardSpec::kind(CardKind::Duel),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let _ = runner.expect_prompt(Seat(0));
    runner.state_mut().pending = Default::default();
    assert!(sgs_core::push_pindian(runner.state_mut(), Seat(0), Seat(1)));

    let init_card = runner.state().zones.hand(Seat(0))[0];
    let target_card = runner.state().zones.hand(Seat(1))[0];
    runner.act(
        Seat(0),
        Action::ConfirmCards {
            cards: vec![init_card],
        },
    );
    // Now mid-Pindian at PickTarget awaiting Seat(1)!
    let target_prompt = runner.expect_prompt(Seat(1));
    assert!(matches!(
        target_prompt.kind,
        PromptKind::SelectCards {
            reason: sgs_core::SelectCardsReason::Pindian,
            ..
        }
    ));

    let base_state = *runner.state();
    let base_view_s1 = project_view(&base_state, ViewerScope::Seat(Seat(1)));
    let sampled_roles = [
        Role::Lord,
        Role::Rebel,
        Role::Loyalist,
        Role::Rebel,
        Role::Loyalist,
        Role::Rebel,
        Role::Renegade,
        Role::Rebel,
    ];
    let neutral = HandNegEvidence::neutral();
    let mut distinct_remapped = HashSet::new();

    for seed in 0..16u64 {
        let mut sim_rng = ChaCha8Rng::seed_from_u64(9000 + seed);
        let mut det = determinize(&base_state, Seat(1), sampled_roles, &neutral, &mut sim_rng);

        assert_eq!(
            project_view(&det, ViewerScope::Seat(Seat(1))),
            base_view_s1,
            "viewer projection must match on mid-Pindian determinize"
        );
        assert!(det.verify_invariants().is_ok());

        let remapped_init = det
            .stack
            .iter()
            .rev()
            .find_map(|entry| match entry.frame {
                sgs_core::Frame::Pindian(pf) => pf.initiator_card,
                _ => None,
            })
            .expect("PindianFrame must retain an initiator_card");
        assert_eq!(
            det.zones.zone_of(remapped_init),
            sgs_core::Zone::Hand(Seat(0)),
            "remapped initiator_card {remapped_init:?} must reside in det's Hand(Seat(0))"
        );
        assert!(det.zones.hand(Seat(0)).contains(&remapped_init));
        distinct_remapped.insert(remapped_init);

        // Stepping determinized world through PickTarget -> RevealMove -> Compare -> Cleanup must succeed cleanly!
        let mut sink = RecordingSink::new();
        apply_action(
            &mut det,
            Action::ConfirmCards {
                cards: vec![target_card],
            },
            &mut sink,
        )
        .expect("target pick must succeed on determinized state");
        let after = step_until_decision(&mut det, &mut sink);
        assert!(matches!(after, StepOutcome::NeedDecision(_)));
        assert!(sink.events().iter().any(|e| matches!(
            e,
            sgs_core::GameEvent::PindianResult {
                initiator_card,
                target_card: tc,
                ..
            } if *initiator_card == remapped_init && *tc == target_card
        )));
        assert_eq!(
            det.zones.zone_of(remapped_init),
            sgs_core::Zone::DiscardPile
        );
        assert_eq!(det.zones.zone_of(target_card), sgs_core::Zone::DiscardPile);
        assert!(det.verify_invariants().is_ok());
    }

    assert!(
        distinct_remapped.len() > 1,
        "determinize must sample initiator_card from redistributed hand rather than leaking the real card"
    );

    // From initiator's own perspective (viewer == Seat(0)), own chosen initiator_card is preserved!
    let mut sim_rng = ChaCha8Rng::seed_from_u64(9999);
    let det_self = determinize(&base_state, Seat(0), sampled_roles, &neutral, &mut sim_rng);
    let kept_init = det_self
        .stack
        .iter()
        .rev()
        .find_map(|entry| match entry.frame {
            sgs_core::Frame::Pindian(pf) => pf.initiator_card,
            _ => None,
        });
    assert_eq!(kept_init, Some(init_card));
}

fn build_mid_guanxing_state(seed: u64) -> (GameState, Vec<CardId>) {
    const GEN_ZHUGELIANG: GeneralId = GeneralId(13);
    let mut runner = ScenarioBuilder::new(seed)
        .seat_general(Seat(0), GEN_ZHUGELIANG)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Peach),
                CardSpec::kind(CardKind::Alcohol),
                CardSpec::kind(CardKind::Duel),
            ],
        )
        .seat_hand(
            Seat(2),
            &[
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Nullification),
                CardSpec::kind(CardKind::Dismantlement),
                CardSpec::kind(CardKind::Snatch),
            ],
        )
        .draw_pile_top(&[
            CardSpec::with_suit(CardKind::Slash, Suit::Spade),
            CardSpec::with_suit(CardKind::Slash, Suit::Club),
            CardSpec::with_suit(CardKind::Peach, Suit::Heart),
            CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
            CardSpec::with_suit(CardKind::ExNihilo, Suit::Heart),
        ])
        .start_at(Seat(0), Phase::Prepare)
        .build();

    let real_pool: Vec<CardId> = runner.state().zones.draw_pile()[..5].to_vec();

    let _ = runner.expect_prompt(Seat(0));
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Guanxing,
        },
    );
    let gx_prompt = runner.expect_prompt(Seat(0));
    match &gx_prompt.kind {
        PromptKind::GuanxingArrange { cards } => {
            let ids: Vec<CardId> = cards.iter().map(|c| c.id).collect();
            assert_eq!(ids, real_pool);
        }
        other => panic!("expected GuanxingArrange prompt, got {other:?}"),
    }

    (*runner.state(), real_pool)
}

#[test]
fn t3_15_determinize_mid_guanxing_from_owner_pins_revealed_draw_pile_and_preserves_cards() {
    let (base_state, real_pool) = build_mid_guanxing_state(2215);
    assert!(verify_zero_leakage(&base_state).is_ok());

    let base_view_owner = project_view(&base_state, ViewerScope::Seat(Seat(0)));
    let sampled_roles = [
        Role::Lord,
        Role::Rebel,
        Role::Loyalist,
        Role::Rebel,
        Role::Loyalist,
        Role::Rebel,
        Role::Renegade,
        Role::Rebel,
    ];
    let neutral = HandNegEvidence::neutral();
    let mut distinct_rival_hands = HashSet::new();

    for seed in 0..16u64 {
        let mut sim_rng = ChaCha8Rng::seed_from_u64(9500 + seed);
        let mut det = determinize(&base_state, Seat(0), sampled_roles, &neutral, &mut sim_rng);

        assert_eq!(
            project_view(&det, ViewerScope::Seat(Seat(0))),
            base_view_owner,
            "Zhuge Liang's PlayerView must be preserved on mid-Guanxing determinize"
        );
        assert!(
            verify_zero_leakage(&det).is_ok(),
            "determinized mid-Guanxing state must pass verify_zero_leakage for every viewer: {:?}",
            verify_zero_leakage(&det)
        );
        assert!(det.verify_invariants().is_ok());

        // All revealed Guanxing cards stay pinned at the exact top of DrawPile and never enter any Hand.
        assert_eq!(
            &det.zones.draw_pile()[..real_pool.len()],
            real_pool.as_slice(),
            "revealed Guanxing cards must remain pinned at top of DrawPile"
        );
        for &c in &real_pool {
            assert_eq!(det.zones.zone_of(c), Zone::DrawPile);
        }
        for s in 0..SEAT_COUNT {
            let hand = det.zones.hand(Seat(s));
            for &c in &real_pool {
                assert!(
                    !hand.contains(&c),
                    "revealed Guanxing card {c:?} leaked into Seat({s})'s hand"
                );
            }
        }
        distinct_rival_hands.insert(det.zones.hand(Seat(1)).to_vec());

        // Applying Action::SubmitGuanxing preserves every single card in exact top/bottom order.
        let prompt = current_prompt(&det).expect("active GuanxingArrange prompt");
        let top = vec![real_pool[4], real_pool[2], real_pool[3]];
        let bottom = vec![real_pool[0], real_pool[1]];
        let action = Action::SubmitGuanxing {
            top: top.clone(),
            bottom: bottom.clone(),
        };
        validate_action(&det, &prompt, &action)
            .expect("SubmitGuanxing must validate on determinized owner state");

        let draw_len_before = det.zones.draw_pile().len();
        let mut sink = RecordingSink::new();
        apply_action(&mut det, action, &mut sink)
            .expect("SubmitGuanxing must apply on determinized owner state");

        assert_eq!(
            det.zones.draw_pile().len(),
            draw_len_before,
            "SubmitGuanxing must not drop any DrawPile cards"
        );
        assert_eq!(&det.zones.draw_pile()[..top.len()], top.as_slice());
        assert_eq!(
            &det.zones.draw_pile()[draw_len_before - bottom.len()..],
            bottom.as_slice()
        );
        assert!(det.verify_invariants().is_ok());

        // Stepping through Draw phase draws top[0] and top[1] into Zhuge Liang's hand cleanly.
        let outcome = step_until_decision(&mut det, &mut sink);
        assert!(matches!(outcome, StepOutcome::NeedDecision(_)));
        assert!(det.zones.hand(Seat(0)).contains(&top[0]));
        assert!(det.zones.hand(Seat(0)).contains(&top[1]));
        assert!(det.verify_invariants().is_ok());
        assert!(verify_zero_leakage(&det).is_ok());
    }

    assert!(
        distinct_rival_hands.len() > 1,
        "non-pinned hidden zones must still be resampled across seeds"
    );
}

#[test]
fn t3_16_determinize_mid_guanxing_from_rival_resamples_draw_pile_and_refreshes_pool() {
    let (base_state, real_pool) = build_mid_guanxing_state(2216);
    assert!(verify_zero_leakage(&base_state).is_ok());

    let base_view_rival = project_view(&base_state, ViewerScope::Seat(Seat(1)));
    let sampled_roles = [
        Role::Lord,
        Role::Rebel,
        Role::Loyalist,
        Role::Rebel,
        Role::Loyalist,
        Role::Rebel,
        Role::Renegade,
        Role::Rebel,
    ];
    let neutral = HandNegEvidence::neutral();
    let mut distinct_pools = HashSet::new();
    let mut real_card_left_top = false;

    for seed in 0..16u64 {
        let mut sim_rng = ChaCha8Rng::seed_from_u64(9600 + seed);
        let mut det = determinize(&base_state, Seat(1), sampled_roles, &neutral, &mut sim_rng);

        assert_eq!(
            project_view(&det, ViewerScope::Seat(Seat(1))),
            base_view_rival,
            "rival PlayerView must be preserved on mid-Guanxing determinize"
        );
        assert!(
            verify_zero_leakage(&det).is_ok(),
            "rival-determinized mid-Guanxing state must pass verify_zero_leakage: {:?}",
            verify_zero_leakage(&det)
        );
        assert!(det.verify_invariants().is_ok());

        let det_prompt = current_prompt(&det).expect("active GuanxingArrange prompt");
        assert_eq!(det_prompt.seat, Seat(0));
        let resampled_pool: Vec<CardId> = match &det_prompt.kind {
            PromptKind::GuanxingArrange { cards } => cards.iter().map(|c| c.id).collect(),
            other => panic!("expected GuanxingArrange prompt, got {other:?}"),
        };
        assert_eq!(resampled_pool.len(), real_pool.len());
        assert_eq!(
            &det.zones.draw_pile()[..resampled_pool.len()],
            resampled_pool.as_slice(),
            "Guanxing continuation pool must refresh to match resampled top of DrawPile"
        );
        for &c in &resampled_pool {
            assert_eq!(det.zones.zone_of(c), Zone::DrawPile);
        }
        if resampled_pool != real_pool {
            real_card_left_top = true;
        }
        distinct_pools.insert(resampled_pool.clone());

        // Applying Action::SubmitGuanxing with the refreshed pool must preserve every card.
        let top = vec![resampled_pool[4], resampled_pool[2]];
        let bottom = vec![resampled_pool[0], resampled_pool[1], resampled_pool[3]];
        let action = Action::SubmitGuanxing {
            top: top.clone(),
            bottom: bottom.clone(),
        };
        validate_action(&det, &det_prompt, &action)
            .expect("SubmitGuanxing must validate with refreshed pool on rival determinized state");

        let draw_len_before = det.zones.draw_pile().len();
        let mut sink = RecordingSink::new();
        apply_action(&mut det, action, &mut sink)
            .expect("SubmitGuanxing must apply cleanly on rival determinized state");

        assert_eq!(
            det.zones.draw_pile().len(),
            draw_len_before,
            "SubmitGuanxing must not drop any DrawPile cards"
        );
        assert_eq!(&det.zones.draw_pile()[..top.len()], top.as_slice());
        assert_eq!(
            &det.zones.draw_pile()[draw_len_before - bottom.len()..],
            bottom.as_slice()
        );
        assert!(det.verify_invariants().is_ok());

        let outcome = step_until_decision(&mut det, &mut sink);
        assert!(matches!(outcome, StepOutcome::NeedDecision(_)));
        assert!(det.zones.hand(Seat(0)).contains(&top[0]));
        assert!(det.zones.hand(Seat(0)).contains(&top[1]));
        assert!(det.verify_invariants().is_ok());
        assert!(verify_zero_leakage(&det).is_ok());
    }

    assert!(
        distinct_pools.len() > 1,
        "rival determinize must resample Guanxing DrawPile cards rather than pinning real cards"
    );
    assert!(
        real_card_left_top,
        "real top DrawPile cards must participate in hidden-zone resampling for rivals"
    );
}

#[test]
fn t3_16_seat_determinizer_is_copy_send_sync_redacted_and_preserves_view_and_invariants_across_all_seats()
 {
    fn assert_copy_send_sync<T: Copy + Send + Sync>() {}
    assert_copy_send_sync::<sgs_core::SeatDeterminizer>();
    assert_copy_send_sync::<sgs_core::SimWorld>();
    assert_copy_send_sync::<sgs_core::SimPlayerView>();

    let mut runner = ScenarioBuilder::new(2216)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_role(Seat(3), Role::Rebel)
        .seat_role(Seat(4), Role::Rebel)
        .seat_role(Seat(5), Role::Rebel)
        .seat_role(Seat(6), Role::Rebel)
        .seat_role(Seat(7), Role::Renegade)
        .seat_dead(Seat(3))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Peach),
            ],
        )
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Nullification),
            ],
        )
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::ExNihilo)])
        .seat_hand(Seat(4), &[CardSpec::kind(CardKind::Duel)])
        .seat_hand(Seat(5), &[CardSpec::kind(CardKind::Snatch)])
        .seat_hand(Seat(6), &[CardSpec::kind(CardKind::IronChain)])
        .seat_hand(Seat(7), &[CardSpec::kind(CardKind::Alcohol)])
        .seat_equip(Seat(0), CardSpec::kind(CardKind::EightDiagram))
        .seat_judge(Seat(2), CardSpec::kind(CardKind::Indulgence), None)
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = runner.expect_prompt(Seat(0));
    let truth = *runner.state();
    assert!(truth.verify_invariants().is_ok());

    let sampled_roles = [
        Role::Rebel,    // Lord at Seat(0) is known -> must remain Lord
        Role::Renegade, // hidden
        Role::Rebel,    // hidden
        Role::Loyalist, // dead Seat(3) is revealed Rebel -> must remain Rebel
        Role::Loyalist, // hidden
        Role::Loyalist, // hidden
        Role::Rebel,    // hidden
        Role::Rebel,    // hidden
    ];

    let mut rng = sgs_core::GameRng::from_u64_seed(99016);
    for s in 0..SEAT_COUNT {
        let viewer = Seat(s);
        let det = sgs_core::SeatDeterminizer::from_state(&truth, viewer);
        assert_eq!(det.viewer_seat(), viewer);

        // Copy value semantics allow reusing the same handle across parallel/repeated samples.
        let det_copy = det;
        assert_eq!(det_copy.viewer_seat(), viewer);

        // Redacted Debug MUST NEVER expose underlying GameState fields (zones, players, draw_pile, rng).
        let debug_str = format!("{det:?}");
        assert!(
            debug_str.contains("SeatDeterminizer"),
            "Debug should identify type: {debug_str}"
        );
        assert!(
            debug_str.contains(&format!("{viewer:?}")),
            "Debug should include viewer seat: {debug_str}"
        );
        for forbidden in ["zones", "players", "draw_pile", "rng", "stack", "seed"] {
            assert!(
                !debug_str.contains(forbidden),
                "SeatDeterminizer Debug leaked internal field `{forbidden}`: {debug_str}"
            );
        }

        let mut sampled: sgs_core::SimWorld =
            det.sample(sampled_roles, &HandNegEvidence::default(), &mut rng);

        // Redacted Debug on SimWorld MUST NEVER expose underlying truth/raw internals.
        let world_debug = format!("{sampled:?}");
        assert!(
            world_debug.contains("SimWorld"),
            "Debug should identify SimWorld: {world_debug}"
        );
        for forbidden in ["zones", "players", "draw_pile", "rng", "stack", "seed"] {
            assert!(
                !world_debug.contains(forbidden),
                "SimWorld Debug leaked internal field `{forbidden}`: {world_debug}"
            );
        }

        assert_eq!(
            sampled.project_view(ViewerScope::Seat(viewer)),
            project_view(&truth, ViewerScope::Seat(viewer)),
            "PlayerView diverged after SeatDeterminizer::sample for {viewer:?}"
        );
        assert!(
            sampled.verify_invariants().is_ok(),
            "invariants violated for {viewer:?}"
        );
        assert!(
            sampled.verify_zero_leakage().is_ok(),
            "zero-leakage violated for {viewer:?}"
        );
        assert_ne!(sampled.state_hash(), truth.state_hash());

        // Read-only SimWorld accessors match sampled world state.
        assert_eq!(sampled.status(), truth.status);
        assert_eq!(sampled.result(), truth.result);
        assert_eq!(sampled.round(), truth.round);
        assert_eq!(sampled.turn_count(), truth.turn_count);
        assert_eq!(sampled.active_turn_seat(), truth.active_turn_seat);
        assert_eq!(sampled.active_phase(), truth.active_phase);
        assert_eq!(sampled.alive_count(), 7);
        assert_eq!(sampled.draw_pile_len(), truth.zones.draw_pile().len());
        assert_eq!(sampled.discard_pile_len(), truth.zones.discard_pile().len());

        let lord_view: sgs_core::SimPlayerView = sampled.player(Seat(0));
        assert_eq!(lord_view.seat, Seat(0));
        assert_eq!(lord_view.role, Role::Lord);
        assert!(lord_view.alive);
        assert_eq!(
            sampled.equip(Seat(0), sgs_core::EquipSlot::Armor),
            truth.zones.equip(Seat(0), sgs_core::EquipSlot::Armor)
        );
        assert_eq!(sampled.judge_zone(Seat(2)).len(), 1);
        assert_eq!(sampled.distance(Seat(0), Seat(1)), Some(1));
        assert_eq!(sampled.attack_range(Seat(0)), 1);
        assert!(sampled.in_attack_range(Seat(0), Seat(1)));
        assert_eq!(sampled.player(Seat(3)).role, Role::Rebel);
        assert!(!sampled.player(Seat(3)).alive);

        // Validate and step a legal action through SimWorld's NoopSink rollout seam.
        let prompt = sampled.current_prompt().expect("active PlayPhase prompt");
        assert!(
            sampled
                .validate_action(&prompt, &Action::EndPlayPhase)
                .is_ok()
        );
        sampled
            .apply_action(Action::EndPlayPhase)
            .expect("EndPlayPhase applies cleanly on SimWorld");
        let _ = sampled.step_until_decision();
        assert!(sampled.verify_invariants().is_ok());
    }
}
