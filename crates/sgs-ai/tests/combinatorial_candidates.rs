use std::collections::HashSet;

use sgs_ai::{
    AiPreset, AiSeat, CandidateBreadth, EvalContext, SearchBudget, generate_candidates_with_breadth,
};
use sgs_core::{
    Action, CardColor, CardId, CardKind, CardSpec, GENERALS, GeneralId, Phase, Rank, Role,
    ScenarioBuilder, Seat, SkillId, Suit, ViewerScope, card_def, project_view, validate_action,
};

fn general_by_code(code: &str) -> GeneralId {
    GENERALS
        .iter()
        .find(|g| g.code == code)
        .unwrap_or_else(|| panic!("unknown general code {code}"))
        .id
}

fn assert_all_legal_and_unique(
    state: &sgs_core::GameState,
    prompt: &sgs_core::Prompt,
    actions: &[Action],
    label: &str,
) {
    assert!(
        !actions.is_empty(),
        "{label}: expected non-empty candidates"
    );
    let unique: HashSet<&Action> = actions.iter().collect();
    assert_eq!(
        unique.len(),
        actions.len(),
        "{label}: duplicate candidates found: {actions:?}"
    );
    for act in actions {
        validate_action(state, prompt, act).unwrap_or_else(|err| {
            panic!(
                "{label}: illegal candidate {act:?} for {:?}: {err:?}",
                prompt.kind
            )
        });
    }
}

#[test]
fn zhiheng_root_exposes_diverse_tactical_anchors_and_tree_narrows_to_top_1_to_3() {
    // Jie Sun Quan (Seat(0), Lord, wounded 3/5) with rich hand (Peach, Nullification, Jink,
    // Slash, Lightning, IronChain) + wounded SilverLion + Blade in Equipment Zone.
    // exhaust Slash quota so PlayPhase spotlights Zhiheng combinatorial anchors + EndPlayPhase.
    let mut runner = ScenarioBuilder::new(9301)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GeneralId(17)) // Jie Sun Quan (Zhiheng)
        .seat_hp(Seat(0), 3, 5)
        .enable_all_general_skills()
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Peach, Suit::Heart),
                CardSpec::with_suit(CardKind::Nullification, Suit::Spade),
                CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::Lightning, Suit::Spade),
                CardSpec::with_suit(CardKind::Slash, Suit::Club),
            ],
        )
        .seat_equip(
            Seat(0),
            CardSpec::with_suit(CardKind::SilverLion, Suit::Club),
        )
        .seat_equip(Seat(0), CardSpec::with_suit(CardKind::Blade, Suit::Spade))
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = runner.expect_prompt(Seat(0));
    runner.state_mut().players[0].slash_used_in_play = 1;
    let prompt = sgs_core::current_prompt(runner.state()).unwrap();
    let view = project_view(runner.state(), ViewerScope::Seat(Seat(0)));

    let hand_ids: HashSet<CardId> = view.my_hand.iter().map(|c| c.id).collect();
    let core_ids: HashSet<CardId> = view
        .my_hand
        .iter()
        .filter(|c| matches!(c.kind, CardKind::Peach | CardKind::Nullification))
        .map(|c| c.id)
        .collect();

    // 1. Root Top-K via AiSeat::top_k_candidates (Master preset exposes K up to 16+)
    let seat = AiSeat::new(Seat(0), AiPreset::Master);
    let root_scored = seat.top_k_candidates(&view, SearchBudget::FixedSimulations(64), 42);
    let root_actions: Vec<Action> = root_scored.iter().map(|c| c.action.clone()).collect();
    assert_all_legal_and_unique(runner.state(), &prompt, &root_actions, "Zhiheng Root");

    // Determinism check for identical seed
    let root_scored_repeat = seat.top_k_candidates(&view, SearchBudget::FixedSimulations(64), 42);
    assert_eq!(root_scored, root_scored_repeat);

    let zhiheng_sets: Vec<&[CardId]> = root_actions
        .iter()
        .filter_map(|a| match a {
            Action::UseActiveSkill {
                skill_id: SkillId::Zhiheng,
                cards,
                ..
            } => Some(cards.as_slice()),
            _ => None,
        })
        .collect();

    assert!(
        zhiheng_sets.len() >= 8,
        "expected >= 8 distinct Zhiheng anchors at Root, got {}: {zhiheng_sets:?}",
        zhiheng_sets.len()
    );
    assert!(
        root_actions.contains(&Action::EndPlayPhase),
        "Root PlayPhase must preserve EndPlayPhase fallback"
    );

    // Must include empty-hand full swap (all hand cards -> +1 bonus draw)
    assert!(
        zhiheng_sets.iter().any(|cards| {
            let set: HashSet<CardId> = cards.iter().copied().collect();
            hand_ids.is_subset(&set) && set.len() == hand_ids.len()
        }),
        "Zhiheng anchors must include exact full-hand swap for +1 bonus draw: {zhiheng_sets:?}"
    );

    // Must include "keep core Peach/Nullification and swap rest of hand"
    assert!(
        zhiheng_sets.iter().any(|cards| {
            let set: HashSet<CardId> = cards.iter().copied().collect();
            !set.is_empty()
                && core_ids.is_disjoint(&set)
                && hand_ids.difference(&core_ids).all(|id| set.contains(id))
        }),
        "Zhiheng anchors must include keep-core (Peach/Nullification) swap-rest anchor: {zhiheng_sets:?}"
    );

    // Must include graduated weakest 1..m tiers (at least 3 distinct cardinalities)
    let cardinalities: HashSet<usize> = zhiheng_sets.iter().map(|c| c.len()).collect();
    assert!(
        cardinalities.len() >= 4,
        "Zhiheng anchors should span graduated discard tiers, got cardinalities {cardinalities:?}"
    );

    // 2. Tree depth narrowing via generate_candidates_with_breadth(Tree(3))
    let ctx = EvalContext::from_view(&view, AiPreset::Master);
    let tree_actions = generate_candidates_with_breadth(&ctx, &view, CandidateBreadth::Tree(3));
    assert_all_legal_and_unique(runner.state(), &prompt, &tree_actions, "Zhiheng Tree(3)");
    assert!(
        (1..=3).contains(&tree_actions.len()),
        "Tree(3) must narrow to 1..=3 candidates, got {}",
        tree_actions.len()
    );
    let tree_1 = generate_candidates_with_breadth(&ctx, &view, CandidateBreadth::Tree(1));
    assert_eq!(tree_1.len(), 1);
    assert!(validate_action(runner.state(), &prompt, &tree_1[0]).is_ok());
    let _ = card_def;
}

#[test]
fn guanxing_root_rigs_lifo_judge_zone_and_next_seat_with_top_8_to_12_splits() {
    // Part A: Zhuge Liang (Lord Seat(0)) has SupplyShortage (bottom) + Indulgence (top, LIFO first!),
    // and hostile Rebel at next seat Seat(1) has Indulgence in Judge Zone.
    // 5 cards on draw pile: Heart Peach, Club ExNihilo, Spade Lightning (rank 2..9), Diamond Jink, Spade Slash.
    let mut runner = ScenarioBuilder::new(9302)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_role(Seat(3), Role::Loyalist)
        .seat_dead(Seat(2))
        .seat_dead(Seat(3)) // Both Loyalists dead -> Lord knows Seat(1) is strictly hostile!
        .seat_general(Seat(0), GeneralId(13)) // Zhuge Liang (Guanxing)
        .enable_all_general_skills()
        .seat_judge(
            Seat(0),
            CardSpec::with_suit(CardKind::SupplyShortage, Suit::Spade),
            Some(CardKind::SupplyShortage),
        )
        .seat_judge(
            Seat(0),
            CardSpec::with_suit(CardKind::Indulgence, Suit::Heart),
            Some(CardKind::Indulgence),
        )
        .seat_judge(
            Seat(1),
            CardSpec::kind(CardKind::Indulgence),
            Some(CardKind::Indulgence),
        )
        .draw_pile_top(&[
            CardSpec::with_suit(CardKind::Slash, Suit::Spade),
            CardSpec::with_suit(CardKind::Peach, Suit::Heart),
            CardSpec::with_suit(CardKind::Dismantlement, Suit::Club),
            CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
            CardSpec::with_suit(CardKind::Lightning, Suit::Spade),
        ])
        .start_at(Seat(0), Phase::Prepare)
        .build();
    runner.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Guanxing,
        },
    );
    let prompt = runner.expect_prompt(Seat(0));
    let view = project_view(runner.state(), ViewerScope::Seat(Seat(0)));

    let seat = AiSeat::new(Seat(0), AiPreset::Standard);
    let root_scored = seat.top_k_candidates(&view, SearchBudget::FixedSimulations(64), 7);
    let root_actions: Vec<Action> = root_scored.iter().map(|c| c.action.clone()).collect();
    assert_all_legal_and_unique(runner.state(), &prompt, &root_actions, "Guanxing Root");
    assert!(
        (8..=12).contains(&root_actions.len()),
        "expected 8..=12 Guanxing root candidates, got {}",
        root_actions.len()
    );

    // Top-ranked candidate MUST respect Judge Zone LIFO:
    // top[0] = Heart (passes Indulgence first!), top[1] = Club (passes SupplyShortage second!).
    match &root_actions[0] {
        Action::SubmitGuanxing { top, .. } => {
            assert!(top.len() >= 2, "expected LIFO judge rig on top: {top:?}");
            assert_eq!(
                card_def(top[0]).suit,
                Suit::Heart,
                "LIFO top judge is Indulgence -> top[0] must be Heart"
            );
            assert_eq!(
                card_def(top[1]).suit,
                Suit::Club,
                "LIFO second judge is SupplyShortage -> top[1] must be Club"
            );
        }
        other => panic!("expected SubmitGuanxing, got {other:?}"),
    }

    // Diverse top-length splits (including bury-all or varying top counts)
    let top_lens: HashSet<usize> = root_actions
        .iter()
        .filter_map(|a| match a {
            Action::SubmitGuanxing { top, .. } => Some(top.len()),
            _ => None,
        })
        .collect();
    assert!(
        top_lens.len() >= 4,
        "expected diverse top/bottom split sizes in Guanxing Root, got {top_lens:?}"
    );

    // Tree depth narrowing to 1..=3
    let ctx = EvalContext::from_view(&view, AiPreset::Standard);
    let tree_actions = generate_candidates_with_breadth(&ctx, &view, CandidateBreadth::Tree(3));
    assert_all_legal_and_unique(runner.state(), &prompt, &tree_actions, "Guanxing Tree(3)");
    assert!((1..=3).contains(&tree_actions.len()));
    assert_eq!(tree_actions[0], root_actions[0]);
}

#[test]
fn discard_phase_root_exposes_top_6_to_8_diverse_sets_and_tree_narrows() {
    // Jie Daqiao (Seat(0), HP 3/3 -> must discard 3 of 6 cards; empty Armor slot!).
    let mut runner = ScenarioBuilder::new(9303)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GeneralId(21)) // Jie Daqiao (Guose -> Diamond)
        .seat_hp(Seat(0), 3, 3)
        .enable_all_general_skills()
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Peach, Suit::Heart),
                CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
                CardSpec::with_suit(CardKind::Slash, Suit::Diamond),
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::EightDiagram, Suit::Spade),
                CardSpec::with_suit(CardKind::Duel, Suit::Club),
            ],
        )
        .start_at(Seat(0), Phase::Discard)
        .build();
    let prompt = runner.expect_prompt(Seat(0));
    let view = project_view(runner.state(), ViewerScope::Seat(Seat(0)));

    let seat = AiSeat::new(Seat(0), AiPreset::Standard);
    let root_scored = seat.top_k_candidates(&view, SearchBudget::FixedSimulations(64), 9);
    let root_actions: Vec<Action> = root_scored.iter().map(|c| c.action.clone()).collect();
    assert_all_legal_and_unique(runner.state(), &prompt, &root_actions, "DiscardPhase Root");
    assert!(
        (6..=8).contains(&root_actions.len()),
        "expected 6..=8 DiscardPhase root candidates, got {}",
        root_actions.len()
    );

    // Every candidate discards exactly 3 cards, and top candidate preserves Peach & Diamond cards.
    for act in &root_actions {
        match act {
            Action::ConfirmCards { cards } => assert_eq!(cards.len(), 3),
            other => panic!("expected ConfirmCards, got {other:?}"),
        }
    }

    // Must include a conservative set (keeps Peach & Jink) and an offensive set (keeps Duel or both Slashes).
    let kept_sets: Vec<Vec<CardKind>> = root_actions
        .iter()
        .map(|a| {
            let Action::ConfirmCards { cards } = a else {
                unreachable!()
            };
            view.my_hand
                .iter()
                .filter(|c| !cards.contains(&c.id))
                .map(|c| c.kind)
                .collect()
        })
        .collect();
    assert!(
        kept_sets
            .iter()
            .any(|k| k.contains(&CardKind::Peach) && k.contains(&CardKind::Jink)),
        "expected conservative keep set in DiscardPhase Root: {kept_sets:?}"
    );
    assert!(
        kept_sets.iter().any(|k| k.contains(&CardKind::Duel)
            || k.iter().filter(|&&x| x == CardKind::Slash).count() >= 2),
        "expected offensive keep set in DiscardPhase Root: {kept_sets:?}"
    );

    // Tree(2) narrows to 1..=2
    let ctx = EvalContext::from_view(&view, AiPreset::Standard);
    let tree_actions = generate_candidates_with_breadth(&ctx, &view, CandidateBreadth::Tree(2));
    assert_all_legal_and_unique(
        runner.state(),
        &prompt,
        &tree_actions,
        "DiscardPhase Tree(2)",
    );
    assert!((1..=2).contains(&tree_actions.len()));
    assert_eq!(tree_actions[0], root_actions[0]);
}

#[test]
fn rende_root_exposes_top_12_ally_and_bundle_anchors_and_tree_narrows() {
    // Loyalist Jie Liu Bei (Seat(1), HP 3/4, 5 hand cards -> 2 overflow) with Lord Seat(0) (Zhang Fei)
    // and alive seats Seat(2), Seat(3) (exhaust Slash quota so PlayPhase spotlights Rende!).
    let mut runner = ScenarioBuilder::new(9304)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_role(Seat(3), Role::Rebel)
        .seat_general(Seat(0), GeneralId(10)) // Lord Zhang Fei (burst ally!)
        .seat_general(Seat(1), GeneralId(8)) // Loyalist Jie Liu Bei (Rende)
        .seat_general(Seat(2), GeneralId(14)) // Huang Yueying
        .seat_hp(Seat(1), 3, 4)
        .enable_all_general_skills()
        .seat_hand(
            Seat(1),
            &[
                CardSpec::with_suit(CardKind::Peach, Suit::Heart),
                CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::Slash, Suit::Club),
                CardSpec::with_suit(CardKind::Jink, Suit::Heart),
            ],
        )
        .start_at(Seat(1), Phase::Play)
        .build();
    let _ = runner.expect_prompt(Seat(1));
    runner.state_mut().players[1].slash_used_in_play = 1;
    let prompt = sgs_core::current_prompt(runner.state()).unwrap();
    let view = project_view(runner.state(), ViewerScope::Seat(Seat(1)));

    let seat = AiSeat::new(Seat(1), AiPreset::Master);
    let root_scored = seat.top_k_candidates(&view, SearchBudget::FixedSimulations(64), 11);
    let root_actions: Vec<Action> = root_scored.iter().map(|c| c.action.clone()).collect();
    assert_all_legal_and_unique(runner.state(), &prompt, &root_actions, "Rende Root");

    let rende_acts: Vec<(&[CardId], Seat)> = root_actions
        .iter()
        .filter_map(|a| match a {
            Action::UseActiveSkill {
                skill_id: SkillId::Rende,
                cards,
                targets,
                ..
            } => Some((cards.as_slice(), targets[0])),
            _ => None,
        })
        .collect();

    assert!(
        (8..=14).contains(&rende_acts.len()),
        "expected 8..=14 Rende root candidates, got {}",
        rende_acts.len()
    );

    // Covers multiple targets (2-3 allies/least-hostile candidates) including Lord Seat(0)
    let distinct_targets: HashSet<Seat> = rende_acts.iter().map(|&(_, t)| t).collect();
    assert!(
        distinct_targets.contains(&Seat(0)) && distinct_targets.len() >= 2,
        "expected Rende to cover >= 2 targets including Lord Seat(0), got {distinct_targets:?}"
    );

    // Covers exact 2-card virtual-basic trigger, 1-card gift, and full-hand distribution
    assert!(
        rende_acts
            .iter()
            .any(|&(cards, t)| t == Seat(0) && cards.len() == 2),
        "expected exact 2-card Rende gift to Lord Seat(0)"
    );
    assert!(
        rende_acts.iter().any(|&(cards, _)| cards.len() == 1),
        "expected 1-card Rende gift anchor"
    );
    assert!(
        rende_acts
            .iter()
            .any(|&(cards, _)| cards.len() == view.my_hand.len()),
        "expected full-hand Rende distribution anchor"
    );

    // Tree(3) narrows cleanly
    let ctx = EvalContext::from_view(&view, AiPreset::Master);
    let tree_actions = generate_candidates_with_breadth(&ctx, &view, CandidateBreadth::Tree(3));
    assert_all_legal_and_unique(runner.state(), &prompt, &tree_actions, "Rende Tree(3)");
    assert!((1..=3).contains(&tree_actions.len()));
}

#[test]
fn dimeng_and_haoshi_root_expose_diverse_tactical_anchors_and_tree_narrows() {
    // Part A: 【缔盟】 Loyalist Lu Su (Seat(1)) with Lord Seat(0) at 0 hand and enemies at 2, 3, 4, 1 hand.
    // Exhaust Slash quota so PlayPhase spotlights Dimeng + EndPlayPhase.
    let mut dm = ScenarioBuilder::new(9305)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_role(Seat(3), Role::Rebel)
        .seat_role(Seat(4), Role::Rebel)
        .seat_role(Seat(5), Role::Rebel)
        .seat_role(Seat(6), Role::Rebel)
        .seat_role(Seat(7), Role::Renegade)
        .seat_dead(Seat(2)) // Seat(1) is the sole surviving Loyalist -> knows Seats 3..7 are all hostile!
        .seat_general(Seat(1), GeneralId(24)) // Lu Su (Dimeng)
        .enable_all_general_skills()
        .seat_hand(Seat(0), &[]) // Ally Lord has 0 hand!
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .seat_equip(Seat(1), CardSpec::kind(CardKind::Blade))
        .seat_hand(
            Seat(3),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
            ],
        ) // diff = 4 with Lord!
        .seat_hand(
            Seat(4),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
            ],
        ) // diff = 3 with Lord
        .seat_hand(
            Seat(5),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
            ],
        ) // diff = 2 with Lord
        .seat_hand(Seat(6), &[CardSpec::kind(CardKind::Slash)]) // diff = 1 with Lord
        .start_at(Seat(1), Phase::Play)
        .build();
    let _ = dm.expect_prompt(Seat(1));
    dm.state_mut().players[1].slash_used_in_play = 1;
    let dm_prompt = sgs_core::current_prompt(dm.state()).unwrap();
    let dm_view = project_view(dm.state(), ViewerScope::Seat(Seat(1)));

    let dm_seat = AiSeat::new(Seat(1), AiPreset::Master);
    let dm_scored = dm_seat.top_k_candidates(&dm_view, SearchBudget::FixedSimulations(64), 13);
    let dm_actions: Vec<Action> = dm_scored.iter().map(|c| c.action.clone()).collect();
    assert_all_legal_and_unique(dm.state(), &dm_prompt, &dm_actions, "Dimeng Root");

    let dm_pairs: Vec<(&[CardId], &[Seat])> = dm_actions
        .iter()
        .filter_map(|a| match a {
            Action::UseActiveSkill {
                skill_id: SkillId::Dimeng,
                cards,
                targets,
                ..
            } => Some((cards.as_slice(), targets.as_slice())),
            _ => None,
        })
        .collect();
    assert!(
        dm_pairs.len() >= 8,
        "expected >= 8 Dimeng root candidates, got {}",
        dm_pairs.len()
    );
    let distinct_target_pairs: HashSet<(Seat, Seat)> = dm_pairs
        .iter()
        .map(|&(_, tgts)| (tgts[0], tgts[1]))
        .collect();
    assert!(
        distinct_target_pairs.len() >= 4,
        "expected >= 4 distinct Dimeng target pairs, got {distinct_target_pairs:?}"
    );
    // Must include the high-swing diff=4 swap (Lord Seat(0) <-> Rebel Seat(3))
    assert!(
        dm_pairs.iter().any(|&(cards, tgts)| cards.len() == 4
            && tgts.contains(&Seat(0))
            && tgts.contains(&Seat(3))),
        "Dimeng must include legal diff=4 high-swing swap (Lord <-> Seat(3))"
    );

    let dm_ctx = EvalContext::from_view(&dm_view, AiPreset::Master);
    let dm_tree = generate_candidates_with_breadth(&dm_ctx, &dm_view, CandidateBreadth::Tree(3));
    assert_all_legal_and_unique(dm.state(), &dm_prompt, &dm_tree, "Dimeng Tree(3)");
    assert!((1..=3).contains(&dm_tree.len()));

    // Part B: 【好施】 Friendly lowest-hand target (Loyalist Lu Su -> Lord Seat(0) has 0 hand)
    // vs Hostile lowest-hand target (Rebel Lu Su -> Lord Seat(0) has 0 hand).
    let run_haoshi = |lusu_role: Role, seed: u64| {
        let mut hs = ScenarioBuilder::new(seed)
            .seat_role(Seat(0), Role::Lord)
            .seat_role(Seat(1), lusu_role)
            .seat_general(Seat(1), GeneralId(24)) // Lu Su (Haoshi)
            .enable_all_general_skills()
            .seat_hand(Seat(0), &[]) // sole lowest-hand target (0 cards)
            .seat_hand(
                Seat(1),
                &[
                    CardSpec::kind(CardKind::Peach),
                    CardSpec::kind(CardKind::Nullification),
                ],
            )
            .seat_hand(
                Seat(2),
                &[
                    CardSpec::kind(CardKind::Slash),
                    CardSpec::kind(CardKind::Slash),
                ],
            )
            .seat_hand(
                Seat(3),
                &[
                    CardSpec::kind(CardKind::Slash),
                    CardSpec::kind(CardKind::Slash),
                ],
            )
            .seat_hand(
                Seat(4),
                &[
                    CardSpec::kind(CardKind::Slash),
                    CardSpec::kind(CardKind::Slash),
                ],
            )
            .seat_hand(
                Seat(5),
                &[
                    CardSpec::kind(CardKind::Slash),
                    CardSpec::kind(CardKind::Slash),
                ],
            )
            .seat_hand(
                Seat(6),
                &[
                    CardSpec::kind(CardKind::Slash),
                    CardSpec::kind(CardKind::Slash),
                ],
            )
            .seat_hand(
                Seat(7),
                &[
                    CardSpec::kind(CardKind::Slash),
                    CardSpec::kind(CardKind::Slash),
                ],
            )
            .draw_pile_top(&[
                CardSpec::kind(CardKind::ExNihilo),
                CardSpec::kind(CardKind::Lightning),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
            ])
            .start_at(Seat(1), Phase::Draw)
            .build();
        hs.act(
            Seat(1),
            Action::TriggerSkill {
                skill_id: SkillId::Haoshi,
            },
        );
        let hs_prompt = hs.expect_prompt(Seat(1));
        assert!(matches!(
            hs_prompt.kind,
            sgs_core::PromptKind::DistributeCards { .. }
        ));
        let hs_view = project_view(hs.state(), ViewerScope::Seat(Seat(1)));
        let seat = AiSeat::new(Seat(1), AiPreset::Standard);
        let root_scored = seat.top_k_candidates(&hs_view, SearchBudget::FixedSimulations(64), 15);
        let root_actions: Vec<Action> = root_scored.iter().map(|c| c.action.clone()).collect();
        assert_all_legal_and_unique(hs.state(), &hs_prompt, &root_actions, "Haoshi Root");
        assert!(
            root_actions.len() >= 6,
            "expected >= 6 Haoshi root candidates for 6-choose-3 hand, got {}",
            root_actions.len()
        );
        let ctx = EvalContext::from_view(&hs_view, AiPreset::Standard);
        let tree_actions =
            generate_candidates_with_breadth(&ctx, &hs_view, CandidateBreadth::Tree(2));
        assert_all_legal_and_unique(hs.state(), &hs_prompt, &tree_actions, "Haoshi Tree(2)");
        assert!((1..=2).contains(&tree_actions.len()));
        root_actions
    };

    let ally_hs = run_haoshi(Role::Loyalist, 9306);
    let enemy_hs = run_haoshi(Role::Rebel, 9307);

    // Friendly Haoshi top pick gives Peach/Nullification/ExNihilo (best half) to Lord;
    // Hostile Haoshi top pick avoids giving Peach (worst half) to enemy Lord!
    let top_kinds = |act: &Action| -> Vec<CardKind> {
        match act {
            Action::SubmitDistribution { assignments } => assignments
                .iter()
                .map(|a| card_def(a.card_id).kind)
                .collect(),
            other => panic!("expected SubmitDistribution, got {other:?}"),
        }
    };
    let ally_top = top_kinds(&ally_hs[0]);
    let enemy_top = top_kinds(&enemy_hs[0]);
    assert!(
        ally_top.contains(&CardKind::Peach),
        "Loyalist Haoshi should give best-half (including Peach) to ally Lord, got {ally_top:?}"
    );
    assert!(
        !enemy_top.contains(&CardKind::Peach),
        "Rebel Haoshi must give worst-half (excluding Peach) to enemy Lord, got {enemy_top:?}"
    );
}

#[test]
fn yiji_root_exposes_top_8_all_keep_single_and_two_target_splits_and_tree_narrows() {
    let mut runner = ScenarioBuilder::new(9308)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Loyalist)
        .seat_general(Seat(0), GeneralId(17)) // Wounded Lord Sun Quan
        .seat_general(Seat(1), GeneralId(2)) // Loyalist Jie Guo Jia (Yiji)
        .seat_general(Seat(3), GeneralId(10)) // Burst Zhang Fei
        .seat_hp(Seat(0), 2, 5)
        .enable_all_general_skills()
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Slash)])
        .draw_pile_top(&[
            CardSpec::kind(CardKind::Peach),
            CardSpec::kind(CardKind::Slash),
        ])
        .start_at(Seat(2), Phase::Play)
        .build();
    let slash = runner.state().zones.hand(Seat(2))[0];
    runner.act(
        Seat(2),
        Action::UseCard {
            cards: vec![slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(Seat(1), Action::Pass); // take damage -> Yiji trigger
    runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Yiji,
        },
    );
    let prompt = runner.expect_prompt(Seat(1));
    let view = project_view(runner.state(), ViewerScope::Seat(Seat(1)));

    let seat = AiSeat::new(Seat(1), AiPreset::Standard);
    let root_scored = seat.top_k_candidates(&view, SearchBudget::FixedSimulations(64), 17);
    let root_actions: Vec<Action> = root_scored.iter().map(|c| c.action.clone()).collect();
    assert_all_legal_and_unique(runner.state(), &prompt, &root_actions, "Yiji Root");
    assert!(
        (8..=12).contains(&root_actions.len()),
        "expected 8..=12 Yiji root candidates, got {}",
        root_actions.len()
    );

    // Must contain: keep-all, all-2-to-ally, 1-card partial gift, and 2-target split!
    let mut has_keep_all = false;
    let mut has_all_to_lord = false;
    let mut has_single = false;
    let mut has_two_target_split = false;
    for act in &root_actions {
        if let Action::SubmitDistribution { assignments } = act {
            if assignments.is_empty() {
                has_keep_all = true;
            }
            if assignments.len() == 1 {
                has_single = true;
            }
            if assignments.len() == 2 && assignments.iter().all(|a| a.target == Seat(0)) {
                has_all_to_lord = true;
            }
            let targets: HashSet<Seat> = assignments.iter().map(|a| a.target).collect();
            if assignments.len() == 2 && targets.len() == 2 {
                has_two_target_split = true;
            }
        }
    }
    assert!(has_keep_all, "Yiji must include keep-all fallback");
    assert!(
        has_all_to_lord,
        "Yiji must include all-to-most-needy ally Lord"
    );
    assert!(has_single, "Yiji must include 1-card partial distribution");
    assert!(
        has_two_target_split,
        "Yiji must include 2-target offensive/defensive split"
    );

    let ctx = EvalContext::from_view(&view, AiPreset::Standard);
    let tree_actions = generate_candidates_with_breadth(&ctx, &view, CandidateBreadth::Tree(3));
    assert_all_legal_and_unique(runner.state(), &prompt, &tree_actions, "Yiji Tree(3)");
    assert!((1..=3).contains(&tree_actions.len()));
}

#[test]
fn spear_play_and_respond_expose_red_black_and_colorless_pairs_and_luanji_spans_suits() {
    // Part A: 【丈八蛇矛】 PlayPhase (Lord Seat(0) equipped with Spear, holding 2 Red + 2 Black cards,
    // with known hostile Seat(1) wearing RenwangShield AND hostile Seat(2) without armor).
    let mut sp_play = ScenarioBuilder::new(9311)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Loyalist)
        .seat_role(Seat(4), Role::Loyalist)
        .seat_dead(Seat(3))
        .seat_dead(Seat(4)) // Lord knows Seat(1) & Seat(2) are hostile!
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Spear))
        .seat_equip(Seat(1), CardSpec::kind(CardKind::RenwangShield))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Jink, Suit::Heart),
                CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
                CardSpec::with_suit(CardKind::Nullification, Suit::Spade),
                CardSpec::with_suit(CardKind::Nullification, Suit::Club),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let sp_prompt = sp_play.expect_prompt(Seat(0));
    let sp_view = project_view(sp_play.state(), ViewerScope::Seat(Seat(0)));
    let sp_seat = AiSeat::new(Seat(0), AiPreset::Master);
    let sp_scored = sp_seat.top_k_candidates(&sp_view, SearchBudget::FixedSimulations(64), 19);
    let sp_actions: Vec<Action> = sp_scored.iter().map(|c| c.action.clone()).collect();
    assert_all_legal_and_unique(sp_play.state(), &sp_prompt, &sp_actions, "Spear PlayPhase");

    let mut seen_colors: HashSet<CardColor> = HashSet::new();
    for act in &sp_actions {
        if let Action::UseCard {
            cards,
            skill_id: Some(SkillId::Spear),
            ..
        } = act
        {
            assert_eq!(cards.len(), 2);
            let c0 = card_def(cards[0]).suit.color();
            let c1 = card_def(cards[1]).suit.color();
            let vcolor = match (c0, c1) {
                (CardColor::Red, CardColor::Red) => CardColor::Red,
                (CardColor::Black, CardColor::Black) => CardColor::Black,
                _ => CardColor::Colorless,
            };
            seen_colors.insert(vcolor);
        }
    }
    assert!(
        seen_colors.contains(&CardColor::Red)
            && seen_colors.contains(&CardColor::Black)
            && seen_colors.contains(&CardColor::Colorless),
        "Spear PlayPhase must explicitly include Red+Red, Black+Black, and Colorless pairs, got {seen_colors:?}"
    );

    // Part B: 【丈八蛇矛】 RespondCard (responding Slash to Duel with 2 Red + 2 Black cards)
    let mut sp_resp = ScenarioBuilder::new(9312)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_equip(Seat(1), CardSpec::kind(CardKind::Spear))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Duel)])
        .seat_hand(
            Seat(1),
            &[
                CardSpec::with_suit(CardKind::Jink, Suit::Heart),
                CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
                CardSpec::with_suit(CardKind::Nullification, Suit::Spade),
                CardSpec::with_suit(CardKind::Nullification, Suit::Club),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let duel_id = sp_resp.state().zones.hand(Seat(0))[0];
    sp_resp.act(
        Seat(0),
        Action::UseCard {
            cards: vec![duel_id],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let resp_prompt = sp_resp.pass_until(|p| {
        p.seat == Seat(1)
            && matches!(
                p.kind,
                sgs_core::PromptKind::RespondCard {
                    nullify_ctx: None,
                    ..
                }
            )
    });
    let resp_view = project_view(sp_resp.state(), ViewerScope::Seat(Seat(1)));
    let resp_seat = AiSeat::new(Seat(1), AiPreset::Standard);
    let resp_scored =
        resp_seat.top_k_candidates(&resp_view, SearchBudget::FixedSimulations(64), 21);
    let resp_actions: Vec<Action> = resp_scored.iter().map(|c| c.action.clone()).collect();
    assert_all_legal_and_unique(
        sp_resp.state(),
        &resp_prompt,
        &resp_actions,
        "Spear RespondCard",
    );
    let mut resp_colors: HashSet<CardColor> = HashSet::new();
    for act in &resp_actions {
        if let Action::SubmitResponse {
            cards,
            skill_id: Some(SkillId::Spear),
            ..
        } = act
        {
            assert_eq!(cards.len(), 2);
            let c0 = card_def(cards[0]).suit.color();
            let c1 = card_def(cards[1]).suit.color();
            let vcolor = match (c0, c1) {
                (CardColor::Red, CardColor::Red) => CardColor::Red,
                (CardColor::Black, CardColor::Black) => CardColor::Black,
                _ => CardColor::Colorless,
            };
            resp_colors.insert(vcolor);
        }
    }
    assert!(
        resp_colors.contains(&CardColor::Red)
            && resp_colors.contains(&CardColor::Black)
            && resp_colors.contains(&CardColor::Colorless),
        "Spear RespondCard must include Red, Black, and Colorless pairs, got {resp_colors:?}"
    );

    // Part C: 【乱击】 Yuan Shao with same-suit pairs across 3 suits (Spade, Heart, Diamond)
    // and enemy Jia Xu (Locked Weimu -> immune to Black Luanji, hit by Red Luanji!).
    let mut lj = ScenarioBuilder::new(9313)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Loyalist)
        .seat_role(Seat(4), Role::Loyalist)
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_general(Seat(0), GeneralId(29)) // Lord Yuan Shao (Luanji)
        .seat_general(Seat(1), GeneralId(31)) // Rebel Jia Xu (Weimu)
        .seat_general(Seat(2), GeneralId(10)) // Rebel Zhang Fei
        .enable_all_general_skills()
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::Jink, Suit::Heart),
                CardSpec::with_suit(CardKind::Jink, Suit::Heart),
                CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
                CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = lj.expect_prompt(Seat(0));
    lj.state_mut().players[0].slash_used_in_play = 1;
    let lj_prompt = sgs_core::current_prompt(lj.state()).unwrap();
    let lj_view = project_view(lj.state(), ViewerScope::Seat(Seat(0)));
    let lj_seat = AiSeat::new(Seat(0), AiPreset::Standard);
    let lj_scored = lj_seat.top_k_candidates(&lj_view, SearchBudget::FixedSimulations(64), 23);
    let lj_actions: Vec<Action> = lj_scored.iter().map(|c| c.action.clone()).collect();
    assert_all_legal_and_unique(lj.state(), &lj_prompt, &lj_actions, "Luanji Root");

    let luanji_suits: HashSet<Suit> = lj_actions
        .iter()
        .filter_map(|a| match a {
            Action::UseCard {
                cards,
                skill_id: Some(SkillId::Luanji),
                ..
            } => {
                assert_eq!(cards.len(), 2);
                let s0 = card_def(cards[0]).suit;
                assert_eq!(s0, card_def(cards[1]).suit, "Luanji pair must be same suit");
                Some(s0)
            }
            _ => None,
        })
        .collect();
    assert!(
        luanji_suits.len() >= 3,
        "Luanji must expose same-suit pairs across all legal suits, got {luanji_suits:?}"
    );
}

#[test]
fn jieyin_qiaobian_and_lijian_expose_value_ranked_top_k_candidates() {
    // Part A: 【结姻】 Loyalist Sun Shangxiang (Seat(1), HP 2/3) with 2 wounded male seats
    // (ally Lord Seat(0) + Seat(2)) and 4 hand cards.
    let mut jy = ScenarioBuilder::new(9314)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Rebel)
        .seat_general(Seat(0), GeneralId(0)) // Male Lord
        .seat_general(Seat(1), GeneralId(23)) // Sun Shangxiang (Jieyin)
        .seat_general(Seat(2), GeneralId(10)) // Male Zhang Fei
        .seat_hp(Seat(0), 2, 5)
        .seat_hp(Seat(1), 2, 3)
        .seat_hp(Seat(2), 2, 4)
        .enable_all_general_skills()
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .start_at(Seat(1), Phase::Play)
        .build();
    let _ = jy.expect_prompt(Seat(1));
    jy.state_mut().players[1].slash_used_in_play = 1;
    let jy_prompt = sgs_core::current_prompt(jy.state()).unwrap();
    let jy_view = project_view(jy.state(), ViewerScope::Seat(Seat(1)));
    let jy_seat = AiSeat::new(Seat(1), AiPreset::Standard);
    let jy_scored = jy_seat.top_k_candidates(&jy_view, SearchBudget::FixedSimulations(64), 25);
    let jy_actions: Vec<Action> = jy_scored.iter().map(|c| c.action.clone()).collect();
    assert_all_legal_and_unique(jy.state(), &jy_prompt, &jy_actions, "Jieyin Root");
    let jy_count = jy_actions
        .iter()
        .filter(|a| {
            matches!(
                a,
                Action::UseActiveSkill {
                    skill_id: SkillId::Jieyin,
                    ..
                }
            )
        })
        .count();
    assert!(
        jy_count >= 4,
        "Jieyin Root must expose >= 4 diverse (target, pair) anchors, got {jy_count}"
    );
    // Top Jieyin action should heal ally Lord Seat(0), not enemy Seat(2)!
    let top_jy = jy_actions
        .iter()
        .find(|a| {
            matches!(
                a,
                Action::UseActiveSkill {
                    skill_id: SkillId::Jieyin,
                    ..
                }
            )
        })
        .expect("Jieyin candidate present");
    match top_jy {
        Action::UseActiveSkill { targets, .. } => assert_eq!(targets, &vec![Seat(0)]),
        _ => unreachable!(),
    }

    // Part B: 【巧变】 Zhang He (Lord Seat(0)) skipping Phase::Draw -> QiaobianSkip + QiaobianDraw (multi-target pairs + singles)
    let mut qb = ScenarioBuilder::new(9315)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_role(Seat(4), Role::Loyalist)
        .seat_role(Seat(5), Role::Loyalist)
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_general(Seat(0), GeneralId(7)) // Zhang He (Qiaobian)
        .enable_all_general_skills()
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Lightning),
                CardSpec::kind(CardKind::Peach),
            ],
        )
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Peach)])
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Peach)])
        .seat_hand(Seat(3), &[CardSpec::kind(CardKind::Peach)])
        .start_at(Seat(0), Phase::Draw)
        .build();
    qb.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Qiaobian,
        },
    );
    let qb_skip_prompt = qb.expect_prompt(Seat(0));
    let qb_skip_view = project_view(qb.state(), ViewerScope::Seat(Seat(0)));
    let qb_seat = AiSeat::new(Seat(0), AiPreset::Standard);
    let qb_skip_scored =
        qb_seat.top_k_candidates(&qb_skip_view, SearchBudget::FixedSimulations(64), 27);
    let qb_skip_actions: Vec<Action> = qb_skip_scored.iter().map(|c| c.action.clone()).collect();
    assert_all_legal_and_unique(
        qb.state(),
        &qb_skip_prompt,
        &qb_skip_actions,
        "QiaobianSkip",
    );
    assert!(qb_skip_actions.len() >= 4 && qb_skip_actions.contains(&Action::Pass));

    // Apply cheapest discard to enter QiaobianDraw target selection!
    let discard_choice = qb_skip_actions
        .iter()
        .find(|a| matches!(a, Action::ConfirmCards { .. }))
        .unwrap()
        .clone();
    qb.act(Seat(0), discard_choice);
    let qb_draw_prompt = qb.expect_prompt(Seat(0));
    let qb_draw_view = project_view(qb.state(), ViewerScope::Seat(Seat(0)));
    let qb_draw_scored =
        qb_seat.top_k_candidates(&qb_draw_view, SearchBudget::FixedSimulations(64), 29);
    let qb_draw_actions: Vec<Action> = qb_draw_scored.iter().map(|c| c.action.clone()).collect();
    assert_all_legal_and_unique(
        qb.state(),
        &qb_draw_prompt,
        &qb_draw_actions,
        "QiaobianDraw",
    );
    assert!(
        qb_draw_actions.len() >= 4,
        "QiaobianDraw must expose >= 4 diverse target pairs/singles, got {}",
        qb_draw_actions.len()
    );

    // Part C: 【离间】 Diao Chan (Lord Seat(0)) with 3 hostile males (Seats 1, 2, 3) -> ordered pairs [t1, t2]
    // including BOTH directions (a, b) and (b, a) and respecting Kongcheng Zhuge Liang (0 hand) as t2 only!
    let mut lj = ScenarioBuilder::new(9316)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_role(Seat(4), Role::Loyalist)
        .seat_role(Seat(5), Role::Loyalist)
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_general(Seat(0), GeneralId(28)) // Diao Chan (Lijian)
        .seat_general(Seat(1), GeneralId(10)) // Male Zhang Fei
        .seat_general(Seat(2), GeneralId(27)) // Male Lv Bu (Wushuang)
        .seat_general(Seat(3), GeneralId(13)) // Male Zhuge Liang (Kongcheng 0 hand -> t2 only!)
        .enable_all_general_skills()
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Blade))
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(
            Seat(2),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .seat_hand(Seat(3), &[]) // Kongcheng empty hand!
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = lj.expect_prompt(Seat(0));
    lj.state_mut().players[0].slash_used_in_play = 1;
    let lj_prompt = sgs_core::current_prompt(lj.state()).unwrap();
    let lj_view = project_view(lj.state(), ViewerScope::Seat(Seat(0)));
    let lj_seat = AiSeat::new(Seat(0), AiPreset::Master);
    let lj_scored = lj_seat.top_k_candidates(&lj_view, SearchBudget::FixedSimulations(64), 31);
    let lj_actions: Vec<Action> = lj_scored.iter().map(|c| c.action.clone()).collect();
    assert_all_legal_and_unique(lj.state(), &lj_prompt, &lj_actions, "Lijian Root");

    let lijian_pairs: Vec<(Seat, Seat)> = lj_actions
        .iter()
        .filter_map(|a| match a {
            Action::UseActiveSkill {
                skill_id: SkillId::Lijian,
                targets,
                ..
            } => Some((targets[0], targets[1])),
            _ => None,
        })
        .collect();
    assert!(
        lijian_pairs.len() >= 4,
        "Lijian must expose >= 4 ordered target/cost anchors, got {}",
        lijian_pairs.len()
    );
    // Both directions (Seat(1), Seat(2)) and (Seat(2), Seat(1)) must be present!
    assert!(
        lijian_pairs.contains(&(Seat(1), Seat(2))) && lijian_pairs.contains(&(Seat(2), Seat(1))),
        "Lijian must expose both ordered directions for hostile male pair: {lijian_pairs:?}"
    );
    // Kongcheng empty-hand Seat(3) must NEVER be t1 (defender), only t2 (duel user)!
    assert!(
        lijian_pairs.iter().all(|&(t1, _)| t1 != Seat(3)),
        "Lijian must respect Kongcheng exclusion for t1: {lijian_pairs:?}"
    );
}

#[test]
fn iron_chain_lianhuan_and_axe_force_hit_expose_diverse_top_k_and_tree_narrows() {
    // Part A: 【铁索连环】 Loyalist Seat(1) with chained ally Lord Seat(0), unchained enemies
    // Seat(2), Seat(3), Seat(4) (2nd Loyalist Seat(5) dead -> Seat(1) knows Seats 2..4 are hostile),
    // holding IronChain (plus no FireSlash, so Recast still ranks above chaining enemies, yet
    // Root exposes Recast + 1-ally unchain + 2-enemy chain + mixed [enemy, ally]!).
    let mut ic = ScenarioBuilder::new(9317)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_role(Seat(4), Role::Rebel)
        .seat_role(Seat(5), Role::Loyalist)
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::IronChain, Suit::Club)],
        )
        .start_at(Seat(1), Phase::Play)
        .build();
    let _ = ic.expect_prompt(Seat(1));
    ic.state_mut().players[0].chained = true; // Lord ally is chained!
    let ic_prompt = sgs_core::current_prompt(ic.state()).unwrap();
    let ic_view = project_view(ic.state(), ViewerScope::Seat(Seat(1)));
    let ic_seat = AiSeat::new(Seat(1), AiPreset::Standard);
    let ic_scored = ic_seat.top_k_candidates(&ic_view, SearchBudget::FixedSimulations(64), 33);
    let ic_actions: Vec<Action> = ic_scored.iter().map(|c| c.action.clone()).collect();
    assert_all_legal_and_unique(ic.state(), &ic_prompt, &ic_actions, "IronChain Root");

    let has_recast = ic_actions
        .iter()
        .any(|a| matches!(a, Action::UseCard { recast: true, .. }));
    let has_unchain_ally = ic_actions
        .iter()
        .any(|a| matches!(a, Action::UseCard { recast: false, targets, .. } if targets == &vec![Seat(0)]));
    let has_two_enemy_chain = ic_actions.iter().any(|a| {
        matches!(a, Action::UseCard { recast: false, targets, .. } if targets.len() == 2 && !targets.contains(&Seat(0)))
    });
    let has_mixed_pair = ic_actions.iter().any(|a| {
        matches!(a, Action::UseCard { recast: false, targets, .. } if targets.len() == 2 && targets.contains(&Seat(0)))
    });
    assert!(
        has_recast,
        "IronChain Root must include Recast: {ic_actions:?}"
    );
    assert!(
        has_unchain_ally,
        "IronChain Root must include 1-ally unchain: {ic_actions:?}"
    );
    assert!(
        has_two_enemy_chain,
        "IronChain Root must include 2-enemy chain pair: {ic_actions:?}"
    );
    assert!(
        has_mixed_pair,
        "IronChain Root must include mixed [enemy chain + ally unchain] pair: {ic_actions:?}"
    );

    // Part B: 【贯石斧】 (`SelectCardsReason::AxeForceHit`) with 3 hand cards + 2 non-weapon equips
    // (including wounded SilverLion + DefensiveHorse!) -> must expose hand+hand, hand+equip, equip+equip + Pass!
    let mut axe = ScenarioBuilder::new(9318)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_hp(Seat(0), 3, 5) // wounded so SilverLion discard heals!
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Axe))
        .seat_equip(Seat(0), CardSpec::kind(CardKind::SilverLion))
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Dilu))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Peach),
            ],
        )
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let slash_id = axe.state().zones.hand(Seat(0))[0];
    let jink_id = axe.state().zones.hand(Seat(1))[0];
    axe.act(
        Seat(0),
        Action::UseCard {
            cards: vec![slash_id],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    axe.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![jink_id],
            as_card: None,
            skill_id: None,
        },
    );
    axe.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Axe,
        },
    );
    let axe_prompt = axe.expect_prompt(Seat(0));
    let axe_view = project_view(axe.state(), ViewerScope::Seat(Seat(0)));
    let axe_hand: HashSet<CardId> = axe_view.my_hand.iter().map(|c| c.id).collect();
    let axe_seat = AiSeat::new(Seat(0), AiPreset::Standard);
    let axe_scored = axe_seat.top_k_candidates(&axe_view, SearchBudget::FixedSimulations(64), 35);
    let axe_actions: Vec<Action> = axe_scored.iter().map(|c| c.action.clone()).collect();
    assert_all_legal_and_unique(axe.state(), &axe_prompt, &axe_actions, "AxeForceHit Root");
    assert!(
        axe_actions.len() >= 6 && axe_actions.contains(&Action::Pass),
        "AxeForceHit Root must expose >= 6 candidates including Pass, got {}",
        axe_actions.len()
    );

    let mut has_hh = false;
    let mut has_he = false;
    let mut has_ee = false;
    for act in &axe_actions {
        if let Action::ConfirmCards { cards } = act {
            assert_eq!(cards.len(), 2);
            let h_cnt = cards.iter().filter(|id| axe_hand.contains(id)).count();
            match h_cnt {
                2 => has_hh = true,
                1 => has_he = true,
                0 => has_ee = true,
                _ => {}
            }
        }
    }
    assert!(
        has_hh && has_he && has_ee,
        "AxeForceHit must expose hand+hand, hand+equip, and equip+equip pairs (hh={has_hh}, he={has_he}, ee={has_ee})"
    );

    // Tree(3) narrows AxeForceHit to 1..=3 preserving Pass
    let axe_ctx = EvalContext::from_view(&axe_view, AiPreset::Standard);
    let axe_tree = generate_candidates_with_breadth(&axe_ctx, &axe_view, CandidateBreadth::Tree(3));
    assert_all_legal_and_unique(axe.state(), &axe_prompt, &axe_tree, "AxeForceHit Tree(3)");
    assert!((1..=3).contains(&axe_tree.len()));
    assert!(axe_tree.contains(&Action::Pass));
}

#[test]
fn qiaobian_move_stages_and_glossary_semantics_are_deterministic_and_100_percent_legal() {
    // 1. Qiaobian Phase::Play skip -> QiaobianMoveSource -> QiaobianMove -> QiaobianMoveDest
    let mut qbm = ScenarioBuilder::new(9319)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_general(Seat(1), GeneralId(7)) // Loyalist Zhang He (Qiaobian)
        .enable_all_general_skills()
        .seat_judge(
            Seat(0),
            CardSpec::with_suit(CardKind::Indulgence, Suit::Heart),
            Some(CardKind::Indulgence),
        )
        .seat_equip(Seat(2), CardSpec::kind(CardKind::EightDiagram))
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .start_at(Seat(1), Phase::Play)
        .build();
    qbm.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Qiaobian,
        },
    );
    let discard_card = qbm.state().zones.hand(Seat(1))[0];
    qbm.act(
        Seat(1),
        Action::ConfirmCards {
            cards: vec![discard_card],
        },
    );
    // Stage: QiaobianMoveSource
    let src_prompt = qbm.expect_prompt(Seat(1));
    let src_view = project_view(qbm.state(), ViewerScope::Seat(Seat(1)));
    let seat = AiSeat::new(Seat(1), AiPreset::Standard);
    let src_scored = seat.top_k_candidates(&src_view, SearchBudget::FixedSimulations(32), 41);
    let src_actions: Vec<Action> = src_scored.iter().map(|c| c.action.clone()).collect();
    assert_all_legal_and_unique(qbm.state(), &src_prompt, &src_actions, "QiaobianMoveSource");
    assert!(src_actions.len() >= 3 && src_actions.contains(&Action::Pass));
    // Top source should be ally Lord Seat(0) who has Indulgence in Judge Zone!
    assert_eq!(
        src_actions[0],
        Action::ConfirmTargets {
            targets: vec![Seat(0)]
        }
    );
    qbm.act(Seat(1), src_actions[0].clone());

    // Stage: QiaobianMove (ChooseZoneCard)
    let pick_prompt = qbm.expect_prompt(Seat(1));
    let pick_view = project_view(qbm.state(), ViewerScope::Seat(Seat(1)));
    let pick_scored = seat.top_k_candidates(&pick_view, SearchBudget::FixedSimulations(32), 42);
    let pick_actions: Vec<Action> = pick_scored.iter().map(|c| c.action.clone()).collect();
    assert_all_legal_and_unique(qbm.state(), &pick_prompt, &pick_actions, "QiaobianMove");
    qbm.act(Seat(1), pick_actions[0].clone());

    // Stage: QiaobianMoveDest
    let dst_prompt = qbm.expect_prompt(Seat(1));
    let dst_view = project_view(qbm.state(), ViewerScope::Seat(Seat(1)));
    let dst_scored = seat.top_k_candidates(&dst_view, SearchBudget::FixedSimulations(32), 43);
    let dst_actions: Vec<Action> = dst_scored.iter().map(|c| c.action.clone()).collect();
    assert_all_legal_and_unique(qbm.state(), &dst_prompt, &dst_actions, "QiaobianMoveDest");
    assert!(dst_actions.len() >= 2);
    let dst_tree = seat.top_k_candidates_with_breadth(&dst_view, CandidateBreadth::Tree(2), 43);
    assert!((1..=2).contains(&dst_tree.len()));
    assert_eq!(
        dst_tree,
        seat.top_k_candidates_with_breadth(&dst_view, CandidateBreadth::Tree(2), 43)
    );

    // 2. Skill Seal suppresses non-locked combinatorial general skills (Luanji) while preserving
    //    Equipment Virtual Card conversions (Spear Red/Black/Colorless)!
    let mut sealed = ScenarioBuilder::new(9320)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Loyalist)
        .seat_role(Seat(4), Role::Loyalist)
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_general(Seat(0), GeneralId(29)) // Yuan Shao (Luanji [non-locked])
        .enable_all_general_skills()
        .seat_skills_sealed(Seat(0))
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Spear))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Jink, Suit::Heart),
                CardSpec::with_suit(CardKind::Jink, Suit::Heart),
                CardSpec::with_suit(CardKind::Nullification, Suit::Spade),
                CardSpec::with_suit(CardKind::Nullification, Suit::Spade),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let sealed_prompt = sealed.expect_prompt(Seat(0));
    let sealed_view = project_view(sealed.state(), ViewerScope::Seat(Seat(0)));
    let sealed_seat = AiSeat::new(Seat(0), AiPreset::Master);
    let sealed_scored =
        sealed_seat.top_k_candidates(&sealed_view, SearchBudget::FixedSimulations(64), 45);
    let sealed_actions: Vec<Action> = sealed_scored.iter().map(|c| c.action.clone()).collect();
    assert_all_legal_and_unique(sealed.state(), &sealed_prompt, &sealed_actions, "SkillSeal");
    assert!(
        sealed_actions.iter().all(|a| !matches!(
            a,
            Action::UseCard {
                skill_id: Some(SkillId::Luanji),
                ..
            }
        )),
        "Skill Seal must suppress non-locked Luanji"
    );
    assert!(
        sealed_actions.iter().any(|a| matches!(
            a,
            Action::UseCard {
                skill_id: Some(SkillId::Spear),
                ..
            }
        )),
        "Skill Seal must preserve Equipment Skill Spear"
    );

    // 3. Hand Ban suppresses Hand-based Virtual Card conversions (Spear / Lianhuan / Luanji)
    //    while keeping Zhiheng Equipment discard legal!
    let mut hb = ScenarioBuilder::new(9321)
        .seat_role(Seat(0), Role::Lord)
        .seat_general(Seat(0), GeneralId(17)) // Jie Sun Quan (Zhiheng)
        .enable_all_general_skills()
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Spear))
        .seat_equip(Seat(0), CardSpec::kind(CardKind::EightDiagram))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::Jink, Suit::Heart),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = hb.expect_prompt(Seat(0));
    hb.state_mut().players[0].hand_cards_banned_until_turn_end = true;
    let hb_prompt = sgs_core::current_prompt(hb.state()).unwrap();
    let hb_view = project_view(hb.state(), ViewerScope::Seat(Seat(0)));
    let hb_seat = AiSeat::new(Seat(0), AiPreset::Standard);
    let hb_scored = hb_seat.top_k_candidates(&hb_view, SearchBudget::FixedSimulations(32), 47);
    let hb_actions: Vec<Action> = hb_scored.iter().map(|c| c.action.clone()).collect();
    assert_all_legal_and_unique(hb.state(), &hb_prompt, &hb_actions, "HandBan");
    assert!(
        hb_actions.iter().all(|a| !matches!(
            a,
            Action::UseCard {
                skill_id: Some(SkillId::Spear),
                ..
            }
        )),
        "Hand Ban must suppress Hand-only Spear Virtual Card conversion"
    );
}

#[test]
fn qiaobian_trigger_scores_positively_in_draw_and_play_and_move_dest_targets_correctly() {
    // 1. Phase::Draw trigger: Zhang He (Seat(1), Loyalist) with expendable card in hand,
    //    and >= 2 hostile seats holding cards -> TriggerSkill(Qiaobian) MUST outscore Pass!
    let mut draw_runner = ScenarioBuilder::new(9330)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_general(Seat(1), GeneralId(7)) // zhanghe (Qiaobian)
        .enable_all_general_skills()
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Slash)])
        .seat_hand(Seat(3), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(1), Phase::Draw)
        .build();
    let draw_prompt = draw_runner.expect_prompt(Seat(1));
    assert!(matches!(
        draw_prompt.kind,
        sgs_core::PromptKind::ChooseTriggerSkill { .. }
    ));
    let draw_view = project_view(draw_runner.state(), ViewerScope::Seat(Seat(1)));
    let mut ai_draw = AiSeat::new(Seat(1), AiPreset::Standard);
    // Inform AI that Seat(2) and Seat(3) attacked Lord -> both are strongly hostile!
    ai_draw.observe(&sgs_core::ViewEvent::CardUsed {
        seat: Seat(2),
        kind: CardKind::Slash,
        cards: vec![CardId(1)],
        targets: vec![Seat::LORD],
    });
    ai_draw.observe(&sgs_core::ViewEvent::CardUsed {
        seat: Seat(3),
        kind: CardKind::Slash,
        cards: vec![CardId(2)],
        targets: vec![Seat::LORD],
    });
    let draw_scored = ai_draw.top_k_candidates(&draw_view, SearchBudget::FixedSimulations(32), 77);
    let qb_score = draw_scored
        .iter()
        .find(|c| {
            c.action
                == Action::TriggerSkill {
                    skill_id: SkillId::Qiaobian,
                }
        })
        .expect("Qiaobian trigger must be generated")
        .score;
    let pass_score = draw_scored
        .iter()
        .find(|c| c.action == Action::Pass)
        .expect("Pass must be generated")
        .score;
    assert!(
        qb_score > pass_score,
        "Qiaobian Draw-phase trigger with >=2 hostile hand-holders must beat Pass: qb={qb_score}, pass={pass_score}"
    );

    // 2. Phase::Play trigger + QiaobianMoveDest for JudgeZone (Indulgence on Lord) vs EquipmentZone (Armor on Rebel):
    //    Part A: Lord Seat(0) has Indulgence in JudgeZone -> Zhang He (Loyalist, Seat(1)) MUST
    //    score TriggerSkill(Qiaobian) > Pass, AND when moving Lord's Indulgence at QiaobianMoveDest,
    //    MUST place it onto a hostile seat (NOT onto an ally/self)!
    let mut judge_runner = ScenarioBuilder::new(9331)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Rebel)
        .seat_general(Seat(1), GeneralId(7)) // zhanghe (Qiaobian)
        .enable_all_general_skills()
        .seat_judge(Seat(0), CardSpec::kind(CardKind::Indulgence), None)
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(1), Phase::Play)
        .build();
    let play_prompt = judge_runner.expect_prompt(Seat(1));
    assert!(matches!(
        play_prompt.kind,
        sgs_core::PromptKind::ChooseTriggerSkill { .. }
    ));
    let play_view = project_view(judge_runner.state(), ViewerScope::Seat(Seat(1)));
    let mut ai_play = AiSeat::new(Seat(1), AiPreset::Standard);
    // Make Seat(2) clearly the most hostile enemy and Seat(3) a proven ally (Loyalist who healed Lord).
    ai_play.observe(&sgs_core::ViewEvent::CardUsed {
        seat: Seat(2),
        kind: CardKind::Slash,
        cards: vec![CardId(1)],
        targets: vec![Seat::LORD],
    });
    ai_play.observe(&sgs_core::ViewEvent::CardUsed {
        seat: Seat(3),
        kind: CardKind::Peach,
        cards: vec![CardId(2)],
        targets: vec![Seat::LORD],
    });
    let play_scored = ai_play.top_k_candidates(&play_view, SearchBudget::FixedSimulations(32), 78);
    assert_eq!(
        play_scored[0].action,
        Action::TriggerSkill {
            skill_id: SkillId::Qiaobian
        },
        "Qiaobian Play-phase trigger when Lord has Indulgence must rank #1, got {:?}",
        play_scored
    );

    // Step through TriggerSkill(Qiaobian) -> QiaobianSkip -> QiaobianMoveSource(Seat(0)) ->
    // ChooseZoneCard(Judge(0)) -> QiaobianMoveDest!
    judge_runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Qiaobian,
        },
    );
    let skip_prompt = judge_runner.expect_prompt(Seat(1));
    let skip_card = match skip_prompt.kind {
        sgs_core::PromptKind::SelectCards {
            selectable_cards, ..
        } => selectable_cards[0],
        other => panic!("expected QiaobianSkip SelectCards, got {other:?}"),
    };
    judge_runner.act(
        Seat(1),
        Action::ConfirmCards {
            cards: vec![skip_card],
        },
    );
    let _src_prompt = judge_runner.expect_prompt(Seat(1));
    judge_runner.act(
        Seat(1),
        Action::ConfirmTargets {
            targets: vec![Seat(0)],
        },
    );
    let _pick_prompt = judge_runner.expect_prompt(Seat(1));
    judge_runner.act(
        Seat(1),
        Action::PickZoneCard {
            pick: sgs_core::ZoneCardPick::Judge { index: 0 },
        },
    );
    let dest_prompt = judge_runner.expect_prompt(Seat(1));
    let dest_view = project_view(judge_runner.state(), ViewerScope::Seat(Seat(1)));
    let dest_scored = ai_play.top_k_candidates(&dest_view, SearchBudget::FixedSimulations(32), 79);
    assert_all_legal_and_unique(
        judge_runner.state(),
        &dest_prompt,
        &dest_scored
            .iter()
            .map(|c| c.action.clone())
            .collect::<Vec<_>>(),
        "QiaobianMoveDest Judge",
    );
    assert_eq!(
        dest_scored[0].action,
        Action::ConfirmTargets {
            targets: vec![Seat(2)]
        },
        "QiaobianMoveDest moving Lord's Indulgence MUST target hostile Seat(2), NOT an ally! got {:?}",
        dest_scored
    );

    // Part B: Moving enemy Seat(2)'s EightDiagram armor -> QiaobianMoveDest MUST target an allied/self seat (Lord Seat(0) or self Seat(1))!
    let mut equip_runner = ScenarioBuilder::new(9332)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Rebel)
        .seat_general(Seat(1), GeneralId(7)) // zhanghe
        .enable_all_general_skills()
        .seat_equip(Seat(2), CardSpec::kind(CardKind::EightDiagram))
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(1), Phase::Play)
        .build();
    let _ = equip_runner.expect_prompt(Seat(1));
    equip_runner.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Qiaobian,
        },
    );
    let skip_p2 = equip_runner.expect_prompt(Seat(1));
    let skip_c2 = match skip_p2.kind {
        sgs_core::PromptKind::SelectCards {
            selectable_cards, ..
        } => selectable_cards[0],
        other => panic!("expected QiaobianSkip SelectCards, got {other:?}"),
    };
    equip_runner.act(
        Seat(1),
        Action::ConfirmCards {
            cards: vec![skip_c2],
        },
    );
    let _ = equip_runner.expect_prompt(Seat(1));
    equip_runner.act(
        Seat(1),
        Action::ConfirmTargets {
            targets: vec![Seat(2)],
        },
    );
    let _ = equip_runner.expect_prompt(Seat(1));
    equip_runner.act(
        Seat(1),
        Action::PickZoneCard {
            pick: sgs_core::ZoneCardPick::Equip {
                slot: sgs_core::EquipSlot::Armor,
            },
        },
    );
    let eq_dest_prompt = equip_runner.expect_prompt(Seat(1));
    let eq_dest_view = project_view(equip_runner.state(), ViewerScope::Seat(Seat(1)));
    let eq_dest_scored =
        ai_play.top_k_candidates(&eq_dest_view, SearchBudget::FixedSimulations(32), 80);
    assert_all_legal_and_unique(
        equip_runner.state(),
        &eq_dest_prompt,
        &eq_dest_scored
            .iter()
            .map(|c| c.action.clone())
            .collect::<Vec<_>>(),
        "QiaobianMoveDest Equip",
    );
    assert!(
        matches!(
            &eq_dest_scored[0].action,
            Action::ConfirmTargets { targets } if targets.len() == 1 && (targets[0] == Seat(0) || targets[0] == Seat(1))
        ),
        "QiaobianMoveDest moving enemy EightDiagram MUST target Lord(0) or self(1), got {:?}",
        eq_dest_scored[0]
    );
}

#[test]
fn quhu_play_phase_includes_neutral_range_covering_targets_low_rank_jieming_and_1hp_guard() {
    let xunyu = general_by_code("xunyu");

    // Part A: Rebel xunyu at Seat(3) (3/3 HP) holding Q(12) + 2(2).
    // No non-Lord roles are revealed, so Seat(1) and Seat(7) are neutral (hostility == 0),
    // yet their attack range covers enemy Lord Seat(0) (hostility > 0).
    // Quhu must emit Seat(1)/Seat(7) with positive prior score (not just Seat(0) via hostility > 0).
    let mut runner_a = ScenarioBuilder::new(9340)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(3), Role::Rebel)
        .seat_general(Seat(3), xunyu)
        .enable_all_general_skills()
        .seat_hp(Seat(0), 4, 5)
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(3), 3, 3)
        .seat_hp(Seat(7), 4, 4)
        .seat_hand(
            Seat(3),
            &[
                CardSpec::exact(CardKind::Jink, Suit::Heart, Rank(12)),
                CardSpec::exact(CardKind::Jink, Suit::Diamond, Rank(2)),
            ],
        )
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Jink)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .seat_hand(Seat(7), &[CardSpec::kind(CardKind::Jink)])
        .start_at(Seat(3), Phase::Play)
        .build();
    let prompt_a = runner_a.expect_prompt(Seat(3));
    let view_a = project_view(runner_a.state(), ViewerScope::Seat(Seat(3)));
    let ai_a = AiSeat::new(Seat(3), AiPreset::Standard);
    let scored_a = ai_a.top_k_candidates(&view_a, SearchBudget::FixedSimulations(64), 101);
    let actions_a: Vec<Action> = scored_a.iter().map(|c| c.action.clone()).collect();
    assert_all_legal_and_unique(runner_a.state(), &prompt_a, &actions_a, "Quhu Part A");

    let quhu_seat1 = scored_a.iter().find(|c| {
        c.action
            == Action::UseActiveSkill {
                skill_id: SkillId::Quhu,
                cards: Vec::new(),
                targets: vec![Seat(1)],
                option: None,
            }
    });
    let quhu_seat7 = scored_a.iter().find(|c| {
        c.action
            == Action::UseActiveSkill {
                skill_id: SkillId::Quhu,
                cards: Vec::new(),
                targets: vec![Seat(7)],
                option: None,
            }
    });
    assert!(
        quhu_seat1.is_some_and(|c| c.score > 0) || quhu_seat7.is_some_and(|c| c.score > 0),
        "Rebel xunyu holding Q must include neutral Seat(1) or Seat(7) covering enemy Lord with positive score; got {:?}",
        scored_a
    );

    // Part B: Loyalist xunyu at Seat(2) (3/3 HP) holding only low ranks (3, 2; max_rank < 9),
    // while Lord Seat(0) has 0/5 cards (huge Jieming refill headroom).
    // Quhu must still be emitted with positive score for safe self-damage -> Jieming refill.
    let mut runner_b = ScenarioBuilder::new(9341)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_general(Seat(2), xunyu)
        .enable_all_general_skills()
        .seat_hp(Seat(0), 5, 5)
        .seat_hp(Seat(2), 3, 3)
        .seat_hp(Seat(4), 4, 4)
        .seat_hand(Seat(0), &[])
        .seat_hand(
            Seat(2),
            &[
                CardSpec::exact(CardKind::Jink, Suit::Diamond, Rank(3)),
                CardSpec::exact(CardKind::Jink, Suit::Heart, Rank(2)),
            ],
        )
        .seat_hand(
            Seat(4),
            &[
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .start_at(Seat(2), Phase::Play)
        .build();
    let prompt_b = runner_b.expect_prompt(Seat(2));
    let view_b = project_view(runner_b.state(), ViewerScope::Seat(Seat(2)));
    let ai_b = AiSeat::new(Seat(2), AiPreset::Standard);
    let scored_b = ai_b.top_k_candidates(&view_b, SearchBudget::FixedSimulations(64), 102);
    let actions_b: Vec<Action> = scored_b.iter().map(|c| c.action.clone()).collect();
    assert_all_legal_and_unique(runner_b.state(), &prompt_b, &actions_b, "Quhu Part B");

    let best_quhu_b = scored_b
        .iter()
        .filter(|c| {
            matches!(
                c.action,
                Action::UseActiveSkill {
                    skill_id: SkillId::Quhu,
                    ..
                }
            )
        })
        .max_by_key(|c| c.score);
    assert!(
        best_quhu_b.is_some_and(|c| c.score > 0),
        "Healthy Loyalist xunyu with low ranks and 0-card Lord must score Quhu -> Jieming positively; got {:?}",
        scored_b
    );

    // Part C: 1-HP xunyu without Peach/Alcohol recovery holding mid/low ranks (7, 2)
    // must NOT score Quhu above EndPlayPhase (0).
    let mut runner_c = ScenarioBuilder::new(9342)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(3), Role::Rebel)
        .seat_general(Seat(3), xunyu)
        .enable_all_general_skills()
        .seat_hp(Seat(3), 1, 3)
        .seat_hp(Seat(1), 4, 4)
        .seat_hand(
            Seat(3),
            &[
                CardSpec::exact(CardKind::Jink, Suit::Diamond, Rank(7)),
                CardSpec::exact(CardKind::Jink, Suit::Heart, Rank(2)),
            ],
        )
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .start_at(Seat(3), Phase::Play)
        .build();
    let prompt_c = runner_c.expect_prompt(Seat(3));
    let view_c = project_view(runner_c.state(), ViewerScope::Seat(Seat(3)));
    let ai_c = AiSeat::new(Seat(3), AiPreset::Standard);
    let scored_c = ai_c.top_k_candidates(&view_c, SearchBudget::FixedSimulations(64), 103);
    let actions_c: Vec<Action> = scored_c.iter().map(|c| c.action.clone()).collect();
    assert_all_legal_and_unique(runner_c.state(), &prompt_c, &actions_c, "Quhu Part C");

    assert_eq!(
        scored_c[0].action,
        Action::EndPlayPhase,
        "1-HP xunyu without Peach/Alcohol holding low/mid ranks must prefer EndPlayPhase over suicidal Quhu; got {:?}",
        scored_c
    );

    // Part D: 1-HP xunyu holding [Peach(Heart, Q=12), Jink(Diamond, 2)] must NOT double-count
    // the single Peach as both Q-rank Pindian ammo and post-Pindian dying recovery against a
    // multi-card opponent: Peach heal (not suicidal Quhu) must top the prior, and Quhu must score <= 0.
    let mut runner_d = ScenarioBuilder::new(9343)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(3), Role::Rebel)
        .seat_general(Seat(3), xunyu)
        .enable_all_general_skills()
        .seat_hp(Seat(3), 1, 3)
        .seat_hp(Seat(1), 4, 4)
        .seat_hand(
            Seat(3),
            &[
                CardSpec::exact(CardKind::Peach, Suit::Heart, Rank(12)),
                CardSpec::exact(CardKind::Jink, Suit::Diamond, Rank(2)),
            ],
        )
        .seat_hand(
            Seat(1),
            &[
                CardSpec::kind(CardKind::Jink),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .start_at(Seat(3), Phase::Play)
        .build();
    let prompt_d = runner_d.expect_prompt(Seat(3));
    let view_d = project_view(runner_d.state(), ViewerScope::Seat(Seat(3)));
    let ai_d = AiSeat::new(Seat(3), AiPreset::Standard);
    let scored_d = ai_d.top_k_candidates(&view_d, SearchBudget::FixedSimulations(64), 104);
    assert_all_legal_and_unique(
        runner_d.state(),
        &prompt_d,
        &scored_d
            .iter()
            .map(|c| c.action.clone())
            .collect::<Vec<_>>(),
        "Quhu Part D",
    );
    assert!(
        scored_d
            .iter()
            .filter(|c| matches!(
                c.action,
                Action::UseActiveSkill {
                    skill_id: SkillId::Quhu,
                    ..
                }
            ))
            .all(|c| c.score <= 0),
        "1-HP xunyu with only [Peach(Q), Jink(2)] must not double-count Peach as both Pindian ammo and save; got {:?}",
        scored_d
    );
}

#[test]
fn pindian_tree_candidates_preserve_win_and_lose_anchors_and_quhu_damage_scores_victims() {
    let xunyu = general_by_code("xunyu");

    // Part A: xunyu holding 4 cards [Q(12), 10, 6, 2] enters SelectCardsReason::Pindian.
    // Even under CandidateBreadth::Tree(3), SO-ISMCTS must see BOTH the high-rank win card (Q)
    // and the low-rank lose/Jieming card (2).
    let mut runner_a = ScenarioBuilder::new(9345)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_general(Seat(2), xunyu)
        .enable_all_general_skills()
        .seat_hp(Seat(0), 5, 5)
        .seat_hp(Seat(2), 3, 3)
        .seat_hp(Seat(4), 4, 4)
        .seat_hand(Seat(0), &[])
        .seat_hand(
            Seat(2),
            &[
                CardSpec::exact(CardKind::Jink, Suit::Heart, Rank(12)),
                CardSpec::exact(CardKind::Jink, Suit::Diamond, Rank(10)),
                CardSpec::exact(CardKind::Jink, Suit::Diamond, Rank(6)),
                CardSpec::exact(CardKind::Jink, Suit::Diamond, Rank(2)),
            ],
        )
        .seat_hand(
            Seat(4),
            &[
                CardSpec::exact(CardKind::Jink, Suit::Diamond, Rank(8)),
                CardSpec::exact(CardKind::Jink, Suit::Diamond, Rank(9)),
            ],
        )
        .start_at(Seat(2), Phase::Play)
        .build();
    let _ = runner_a.expect_prompt(Seat(2));
    runner_a.act(
        Seat(2),
        Action::UseActiveSkill {
            skill_id: SkillId::Quhu,
            cards: Vec::new(),
            targets: vec![Seat(4)],
            option: None,
        },
    );
    let pindian_prompt_a = runner_a.expect_prompt(Seat(2));
    let view_a = project_view(runner_a.state(), ViewerScope::Seat(Seat(2)));
    let ctx_a = EvalContext::from_view(&view_a, AiPreset::Standard);
    let tree_a = generate_candidates_with_breadth(&ctx_a, &view_a, CandidateBreadth::Tree(3));
    assert_all_legal_and_unique(
        runner_a.state(),
        &pindian_prompt_a,
        &tree_a,
        "Pindian Tree(3)",
    );

    let q_id = view_a
        .my_hand
        .iter()
        .find(|c| c.rank == Rank(12))
        .unwrap()
        .id;
    let two_id = view_a
        .my_hand
        .iter()
        .find(|c| c.rank == Rank(2))
        .unwrap()
        .id;
    assert!(
        tree_a.contains(&Action::ConfirmCards { cards: vec![q_id] })
            && tree_a.contains(&Action::ConfirmCards {
                cards: vec![two_id]
            }),
        "Pindian Tree(3) must preserve both high-rank win (Q) and low-rank lose (2) anchors; got {:?}",
        tree_a
    );

    // Part B: Healthy Loyalist xunyu holding ONLY low ranks [7, 5, 2] with a 0-card Lord ally
    // enters Pindian -> prior / Tree(1) must prefer throwing lowest rank (2) to trigger Jieming.
    let mut runner_b = ScenarioBuilder::new(9346)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_general(Seat(2), xunyu)
        .enable_all_general_skills()
        .seat_hp(Seat(0), 5, 5)
        .seat_hp(Seat(2), 3, 3)
        .seat_hp(Seat(4), 4, 4)
        .seat_hand(Seat(0), &[])
        .seat_hand(
            Seat(2),
            &[
                CardSpec::exact(CardKind::Jink, Suit::Diamond, Rank(7)),
                CardSpec::exact(CardKind::Jink, Suit::Diamond, Rank(5)),
                CardSpec::exact(CardKind::Jink, Suit::Diamond, Rank(2)),
            ],
        )
        .seat_hand(
            Seat(4),
            &[
                CardSpec::exact(CardKind::Jink, Suit::Diamond, Rank(8)),
                CardSpec::exact(CardKind::Jink, Suit::Diamond, Rank(9)),
            ],
        )
        .start_at(Seat(2), Phase::Play)
        .build();
    let _ = runner_b.expect_prompt(Seat(2));
    runner_b.act(
        Seat(2),
        Action::UseActiveSkill {
            skill_id: SkillId::Quhu,
            cards: Vec::new(),
            targets: vec![Seat(4)],
            option: None,
        },
    );
    let _ = runner_b.expect_prompt(Seat(2));
    let view_b = project_view(runner_b.state(), ViewerScope::Seat(Seat(2)));
    let two_b = view_b
        .my_hand
        .iter()
        .find(|c| c.rank == Rank(2))
        .unwrap()
        .id;
    let ai_b = AiSeat::new(Seat(2), AiPreset::Standard);
    let scored_b = ai_b.top_k_candidates(&view_b, SearchBudget::FixedSimulations(64), 104);
    assert_eq!(
        scored_b[0].action,
        Action::ConfirmCards { cards: vec![two_b] },
        "Low-rank Jieming Pindian prior must prefer lowest-rank card (2) over (7); got {:?}",
        scored_b
    );

    // Part C: QuhuDamage victim selection — when no hostile seat is in pindian_target's range,
    // healthy Loyalist xunyu (with Jieming refill headroom) must choose self over a 1-HP Lord ally!
    let mut runner_c = ScenarioBuilder::new(9347)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_general(Seat(2), xunyu)
        .enable_all_general_skills()
        .seat_hp(Seat(0), 1, 5)
        .seat_hp(Seat(1), 4, 4)
        .seat_hp(Seat(2), 3, 3)
        .seat_hand(Seat(0), &[])
        .seat_hand(
            Seat(1),
            &[CardSpec::exact(CardKind::Jink, Suit::Diamond, Rank(2))],
        )
        .seat_hand(
            Seat(2),
            &[CardSpec::exact(CardKind::Jink, Suit::Heart, Rank(13))],
        )
        .start_at(Seat(2), Phase::Play)
        .build();
    let _ = runner_c.expect_prompt(Seat(2));
    runner_c.act(
        Seat(2),
        Action::UseActiveSkill {
            skill_id: SkillId::Quhu,
            cards: Vec::new(),
            targets: vec![Seat(1)],
            option: None,
        },
    );
    let p_c1 = runner_c.expect_prompt(Seat(2));
    let k_id = match p_c1.kind {
        sgs_core::PromptKind::SelectCards {
            selectable_cards, ..
        } => selectable_cards[0],
        other => panic!("expected Pindian SelectCards for Seat(2), got {other:?}"),
    };
    runner_c.act(Seat(2), Action::ConfirmCards { cards: vec![k_id] });
    let p_c2 = runner_c.expect_prompt(Seat(1));
    let opp_id = match p_c2.kind {
        sgs_core::PromptKind::SelectCards {
            selectable_cards, ..
        } => selectable_cards[0],
        other => panic!("expected Pindian SelectCards for Seat(1), got {other:?}"),
    };
    runner_c.act(
        Seat(1),
        Action::ConfirmCards {
            cards: vec![opp_id],
        },
    );
    let victim_prompt = runner_c.expect_prompt(Seat(2));
    let view_c = project_view(runner_c.state(), ViewerScope::Seat(Seat(2)));
    let ai_c = AiSeat::new(Seat(2), AiPreset::Standard);
    let scored_c = ai_c.top_k_candidates(&view_c, SearchBudget::FixedSimulations(64), 105);
    assert_all_legal_and_unique(
        runner_c.state(),
        &victim_prompt,
        &scored_c
            .iter()
            .map(|c| c.action.clone())
            .collect::<Vec<_>>(),
        "QuhuDamage fallback",
    );
    assert_eq!(
        scored_c[0].action,
        Action::ConfirmTargets {
            targets: vec![Seat(2)]
        },
        "QuhuDamage with only 1-HP Lord(0) and healthy Jieming self(2) in range must pick self(2), never kill 1-HP Lord; got {:?}",
        scored_c
    );
}
