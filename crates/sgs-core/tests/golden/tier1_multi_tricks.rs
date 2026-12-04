use sgs_core::view::project_view;
use sgs_core::{
    Action, ActionError, CardId, CardKind, CardSpec, DamageElement, GameEvent, MoveReason, Phase,
    PromptKind, RespondKind, Role, ScenarioBuilder, Seat, SelectCardsReason, SkillId, StepOutcome,
    ViewerScope, Zone, card_def, legal_actions, push_damage, push_lose_hp,
};

fn find_hand_card(runner: &sgs_core::ScenarioRunner, seat: Seat, kind: CardKind) -> CardId {
    runner
        .state()
        .zones
        .hand(seat)
        .iter()
        .copied()
        .find(|&c| card_def(c).kind == kind)
        .unwrap_or_else(|| panic!("expected {kind:?} in {seat:?}'s hand"))
}

fn pass_nullify_for_target(runner: &mut sgs_core::ScenarioRunner, target: Seat) {
    loop {
        let is_target_nullify = matches!(
            runner.step(),
            StepOutcome::NeedDecision(p)
                if matches!(
                    p.kind,
                    PromptKind::RespondCard {
                        nullify_ctx: Some(ref ctx),
                        ..
                    } if ctx.target_seat == Some(target)
                )
        );
        if !is_target_nullify {
            break;
        }
        runner.apply(Action::Pass).expect("pass nullify");
    }
}

#[test]
fn t1_multi_01_savage_assault_seat_order_independent_nullify_respond_and_death() {
    // Alive seats: 0 (Lord, user), 1 (Loyalist, nullified by Seat 0), 2 (Rebel, responds with FireSlash),
    // 3 (Rebel, 1 HP, passes -> takes 1 Normal damage -> dies -> Lord draws 3).
    let mut runner = ScenarioBuilder::new(2501)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hp(Seat(3), 1, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::SavageAssault),
                CardSpec::kind(CardKind::Nullification),
            ],
        )
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::FireSlash)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let sa_card = find_hand_card(&runner, Seat(0), CardKind::SavageAssault);
    let nullify_card = find_hand_card(&runner, Seat(0), CardKind::Nullification);
    let fire_slash = find_hand_card(&runner, Seat(2), CardKind::FireSlash);

    // Seat 0 uses SavageAssault in PlayPhase
    let play_prompt = runner.expect_prompt(Seat(0));
    let PromptKind::PlayPhase { playable_cards, .. } = &play_prompt.kind else {
        panic!("expected PlayPhase");
    };
    let sa_hint = playable_cards
        .iter()
        .find(|h| h.card_id == sa_card)
        .expect("SavageAssault must be playable");
    assert_eq!(sa_hint.min_targets, 0);
    assert_eq!(sa_hint.max_targets, 0);
    assert!(!sa_hint.can_recast);

    runner
        .apply(Action::UseCard {
            cards: vec![sa_card],
            targets: Vec::new(),
            as_card: None,
            recast: false,
            skill_id: None,
        })
        .expect("use SavageAssault");

    // Target 1: Seat(1) -> Nullify window opens starting from active_turn_seat Seat(0).
    // Seat(0) nullifies ONLY Seat(1)!
    let p_nul1 = runner.expect_prompt(Seat(0));
    match p_nul1.kind {
        PromptKind::RespondCard {
            nullify_ctx: Some(ref ctx),
            ..
        } => {
            assert_eq!(ctx.trick_kind, CardKind::SavageAssault);
            assert_eq!(ctx.target_seat, Some(Seat(1)));
            assert_eq!(ctx.depth, 0);
            assert!(ctx.currently_effective);
        }
        other => panic!("expected Nullify prompt for Seat 1, got {other:?}"),
    }
    runner
        .apply(Action::SubmitResponse {
            cards: vec![nullify_card],
            as_card: None,
            skill_id: None,
        })
        .expect("Seat 0 nullifies Seat 1");
    pass_nullify_for_target(&mut runner, Seat(1));

    // Seat(1) was nullified -> skipped! Next prompt MUST be Nullify window for Seat(2) (independent!).
    let p_nul2 = runner.expect_prompt(Seat(0));
    match p_nul2.kind {
        PromptKind::RespondCard {
            nullify_ctx: Some(ref ctx),
            ..
        } => {
            assert_eq!(ctx.trick_kind, CardKind::SavageAssault);
            assert_eq!(ctx.target_seat, Some(Seat(2)));
            assert_eq!(ctx.depth, 0);
            assert!(ctx.currently_effective);
        }
        other => panic!("expected Nullify prompt for Seat 2, got {other:?}"),
    }
    pass_nullify_for_target(&mut runner, Seat(2));

    // Target 2: Seat(2) must Respond with Slash (FireSlash accepted!)
    let p_resp2 = runner.expect_prompt(Seat(2));
    match p_resp2.kind {
        PromptKind::RespondCard {
            respond_kind,
            ref required_cards,
            allow_pass,
            source_seat,
            target_seat,
            ..
        } => {
            assert_eq!(respond_kind, RespondKind::Respond);
            assert!(required_cards.contains(&CardKind::Slash));
            assert!(required_cards.contains(&CardKind::FireSlash));
            assert!(required_cards.contains(&CardKind::ThunderSlash));
            assert!(allow_pass);
            assert_eq!(source_seat, Some(Seat(0)));
            assert_eq!(target_seat, Some(Seat(2)));
        }
        other => panic!("expected RespondCard Slash for Seat 2, got {other:?}"),
    }
    runner
        .apply(Action::SubmitResponse {
            cards: vec![fire_slash],
            as_card: None,
            skill_id: None,
        })
        .expect("Seat 2 responds with FireSlash");

    // Target 3: Seat(3) -> pass nullify window -> Seat(3) passes Slash -> takes 1 Normal damage -> Dying -> dies!
    pass_nullify_for_target(&mut runner, Seat(3));
    let p_resp3 = runner.expect_prompt(Seat(3));
    assert!(matches!(
        p_resp3.kind,
        PromptKind::RespondCard {
            respond_kind: RespondKind::Respond,
            ..
        }
    ));
    runner.apply(Action::Pass).expect("Seat 3 passes Slash");

    // Seat 3 is at 0 HP -> Dying window -> all pass -> Seat 3 dies (Rebel), Seat 0 draws 3!
    // (Seat 2 is still alive Rebel so match continues!)
    runner.all_pass_current_window();

    // Back to Seat 0's PlayPhase!
    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));

    // Verify end states
    assert_eq!(
        runner.state().players[1].hp,
        runner.state().players[1].max_hp
    );
    assert_eq!(
        runner.state().players[2].hp,
        runner.state().players[2].max_hp
    );
    assert!(!runner.state().players[3].alive);
    assert_eq!(runner.state().zones.hand(Seat(0)).len(), 3); // killed Rebel -> drew 3
    assert_eq!(runner.state().zones.zone_of(sa_card), Zone::DiscardPile);
    assert_eq!(runner.state().zones.zone_of(fire_slash), Zone::DiscardPile);
    assert!(runner.state().zones.processing_zone.is_empty());

    // Event checks: CardResponded (not CardUsed) for Seat 2's FireSlash, DamageDealt Normal for Seat 3
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::CardResponded {
            seat: Seat(2),
            kind: CardKind::FireSlash,
            ..
        }
    )));
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::DamageDealt {
            source: Some(Seat(0)),
            target: Seat(3),
            amount: 1,
            element: DamageElement::Normal,
        }
    )));
}

#[test]
fn t1_multi_02_archery_attack_seat_order_jink_respond_and_single_target_nullify() {
    // Alive seats: 0 (Lord, user), 1 (Loyalist, responds Jink), 2 (Rebel, nullified), 3 (Rebel, passes -> 1 damage).
    let mut runner = ScenarioBuilder::new(2502)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::ArcheryAttack)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Jink)])
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Nullification)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let aa_card = find_hand_card(&runner, Seat(0), CardKind::ArcheryAttack);
    let jink_card = find_hand_card(&runner, Seat(1), CardKind::Jink);
    let nul_card = find_hand_card(&runner, Seat(2), CardKind::Nullification);

    let hp1_before = runner.state().players[1].hp;
    let hp2_before = runner.state().players[2].hp;
    let hp3_before = runner.state().players[3].hp;

    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![aa_card],
            targets: Vec::new(),
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );

    // Target 1: Seat(1) -> pass nullify -> Seat(1) responds with Jink
    pass_nullify_for_target(&mut runner, Seat(1));
    let p1 = runner.expect_prompt(Seat(1));
    match p1.kind {
        PromptKind::RespondCard {
            respond_kind,
            ref required_cards,
            ..
        } => {
            assert_eq!(respond_kind, RespondKind::Respond);
            assert_eq!(required_cards, &[CardKind::Jink]);
        }
        other => panic!("expected RespondCard Jink for Seat 1, got {other:?}"),
    }
    runner
        .apply(Action::SubmitResponse {
            cards: vec![jink_card],
            as_card: None,
            skill_id: None,
        })
        .expect("Seat 1 responds Jink");

    // Target 2: Seat(2) -> Seat 0 & 1 pass nullify, Seat 2 nullifies self!
    runner.act(Seat(0), Action::Pass);
    runner.act(Seat(1), Action::Pass);
    runner.act(
        Seat(2),
        Action::SubmitResponse {
            cards: vec![nul_card],
            as_card: None,
            skill_id: None,
        },
    );
    pass_nullify_for_target(&mut runner, Seat(2));

    // Target 3: Seat(3) -> pass nullify -> Seat(3) passes Jink -> takes 1 Normal damage
    pass_nullify_for_target(&mut runner, Seat(3));
    runner.act(Seat(3), Action::Pass);

    // Back to Seat(0) PlayPhase
    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));

    assert_eq!(runner.state().players[1].hp, hp1_before);
    assert_eq!(runner.state().players[2].hp, hp2_before);
    assert_eq!(runner.state().players[3].hp, hp3_before - 1);
    assert_eq!(runner.state().zones.zone_of(aa_card), Zone::DiscardPile);
    assert_eq!(runner.state().zones.zone_of(jink_card), Zone::DiscardPile);
    assert!(runner.state().zones.processing_zone.is_empty());
}

#[test]
fn t1_multi_03_peach_garden_seat_order_wounded_heal_full_hp_unaffected_and_single_nullify() {
    // Alive seats: 2 (active turn, wounded 2/4), 3 (full 4/4), 5 (wounded 1/4, nullified), 0 (wounded 3/5).
    // Resolution order MUST be Seat Order starting from user: 2 -> 3 -> 5 -> 0.
    let mut runner = ScenarioBuilder::new(2503)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_role(Seat(3), Role::Rebel)
        .seat_role(Seat(5), Role::Rebel)
        .seat_dead(Seat(1))
        .seat_dead(Seat(4))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hp(Seat(0), 3, 5)
        .seat_hp(Seat(2), 2, 4)
        .seat_hp(Seat(3), 4, 4)
        .seat_hp(Seat(5), 1, 4)
        .seat_hand(
            Seat(2),
            &[
                CardSpec::kind(CardKind::PeachGarden),
                CardSpec::kind(CardKind::Nullification),
            ],
        )
        .start_at(Seat(2), Phase::Play)
        .build();

    let pg_card = find_hand_card(&runner, Seat(2), CardKind::PeachGarden);
    let nul_card = find_hand_card(&runner, Seat(2), CardKind::Nullification);

    runner.act(
        Seat(2),
        Action::UseCard {
            cards: vec![pg_card],
            targets: Vec::new(),
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );

    // Target 1: Seat(2) (user!) -> pass nullify -> heals 2 -> 3
    let p_nul_2 = runner.expect_prompt(Seat(2));
    assert!(matches!(
        p_nul_2.kind,
        PromptKind::RespondCard {
            nullify_ctx: Some(ref ctx),
            ..
        } if ctx.trick_kind == CardKind::PeachGarden && ctx.target_seat == Some(Seat(2))
    ));
    pass_nullify_for_target(&mut runner, Seat(2));

    // Target 2: Seat(3) (full HP 4/4) -> nullify opens, all pass -> unaffected (no HpRecovered!)
    let p_nul_3 = runner.expect_prompt(Seat(2));
    assert!(matches!(
        p_nul_3.kind,
        PromptKind::RespondCard {
            nullify_ctx: Some(ref ctx),
            ..
        } if ctx.trick_kind == CardKind::PeachGarden && ctx.target_seat == Some(Seat(3))
    ));
    assert_eq!(runner.state().players[2].hp, 3);
    pass_nullify_for_target(&mut runner, Seat(3));

    // Target 3: Seat(5) (wounded 1/4) -> Seat(2) nullifies ONLY Seat(5)!
    let p_nul_5 = runner.expect_prompt(Seat(2));
    assert!(matches!(
        p_nul_5.kind,
        PromptKind::RespondCard {
            nullify_ctx: Some(ref ctx),
            ..
        } if ctx.trick_kind == CardKind::PeachGarden && ctx.target_seat == Some(Seat(5))
    ));
    runner
        .apply(Action::SubmitResponse {
            cards: vec![nul_card],
            as_card: None,
            skill_id: None,
        })
        .expect("Seat 2 nullifies Seat 5");
    pass_nullify_for_target(&mut runner, Seat(5));

    // Target 4: Seat(0) (wounded 3/5) -> independent nullify, all pass -> heals 3 -> 4!
    let p_nul_0 = runner.expect_prompt(Seat(2));
    assert!(matches!(
        p_nul_0.kind,
        PromptKind::RespondCard {
            nullify_ctx: Some(ref ctx),
            ..
        } if ctx.trick_kind == CardKind::PeachGarden && ctx.target_seat == Some(Seat(0))
    ));
    pass_nullify_for_target(&mut runner, Seat(0));

    // Back to Seat(2) PlayPhase
    let back = runner.expect_prompt(Seat(2));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));

    assert_eq!(runner.state().players[2].hp, 3);
    assert_eq!(runner.state().players[3].hp, 4);
    assert_eq!(runner.state().players[5].hp, 1); // nullified!
    assert_eq!(runner.state().players[0].hp, 4);
    assert_eq!(runner.state().zones.zone_of(pg_card), Zone::DiscardPile);
    assert!(runner.state().zones.processing_zone.is_empty());

    let recovered: Vec<(Seat, u8)> = runner
        .events()
        .iter()
        .filter_map(|e| match *e {
            GameEvent::HpRecovered { seat, amount } => Some((seat, amount)),
            _ => None,
        })
        .collect();
    assert_eq!(recovered, vec![(Seat(2), 1), (Seat(0), 1)]);
}

#[test]
fn t1_multi_04_amazing_grace_public_pool_seat_order_nullify_and_cleanup_unclaimed() {
    // 4 alive seats (0, 1, 2, 3): reveals 4 cards publicly in ProcessingZone.
    // Seat 0 picks 1, Seat 1 is nullified (skips pick), Seat 2 picks 1, Seat 3 picks 1.
    // 1 unclaimed card + AmazingGrace card both move cleanly to DiscardPile.
    let mut runner = ScenarioBuilder::new(2504)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::AmazingGrace),
                CardSpec::kind(CardKind::Nullification),
            ],
        )
        .draw_pile_top(&[
            CardSpec::kind(CardKind::Peach),
            CardSpec::kind(CardKind::Jink),
            CardSpec::kind(CardKind::Slash),
            CardSpec::kind(CardKind::Alcohol),
        ])
        .start_at(Seat(0), Phase::Play)
        .build();

    let ag_card = find_hand_card(&runner, Seat(0), CardKind::AmazingGrace);
    let nul_card = find_hand_card(&runner, Seat(0), CardKind::Nullification);
    let pool: [CardId; 4] = [
        runner.state().zones.draw_pile.as_slice()[0],
        runner.state().zones.draw_pile.as_slice()[1],
        runner.state().zones.draw_pile.as_slice()[2],
        runner.state().zones.draw_pile.as_slice()[3],
    ];

    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![ag_card],
            targets: Vec::new(),
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );

    // Target 1: Seat(0) -> pass nullify
    pass_nullify_for_target(&mut runner, Seat(0));

    // All 4 pool cards MUST be publicly visible in ProcessingZone for every seat & PublicObserver!
    for scope in [
        ViewerScope::Seat(Seat(0)),
        ViewerScope::Seat(Seat(2)),
        ViewerScope::PublicObserver,
    ] {
        let view = project_view(runner.state(), scope);
        let proc_ids: Vec<CardId> = view.processing_zone.iter().map(|p| p.card.id).collect();
        for &c in &pool {
            assert!(
                proc_ids.contains(&c),
                "revealed AmazingGrace card {c:?} must be public in PlayerView for {scope:?}"
            );
        }
    }

    // Seat(0) picks pool[2]; verify AmazingGrace trick card itself is NOT selectable and Pass is rejected!
    let p0 = runner.expect_prompt(Seat(0));
    match &p0.kind {
        PromptKind::SelectCards {
            min_count,
            max_count,
            allow_pass,
            selectable_cards,
            reason,
            ..
        } => {
            assert_eq!(*min_count, 1);
            assert_eq!(*max_count, 1);
            assert!(!*allow_pass);
            assert_eq!(*reason, SelectCardsReason::AmazingGrace);
            assert_eq!(selectable_cards.len(), 4);
            assert!(!selectable_cards.contains(&ag_card));
            for &c in &pool {
                assert!(selectable_cards.contains(&c));
            }
        }
        other => panic!("expected SelectCards AmazingGrace for Seat 0, got {other:?}"),
    }
    assert_eq!(runner.apply(Action::Pass), Err(ActionError::PassNotAllowed));
    assert!(matches!(
        runner.apply(Action::ConfirmCards {
            cards: vec![ag_card],
        }),
        Err(ActionError::InvalidCardSelection(_))
    ));
    runner
        .apply(Action::ConfirmCards {
            cards: vec![pool[2]],
        })
        .expect("Seat 0 picks pool[2]");

    // Target 2: Seat(1) -> Seat(0) nullifies Seat(1)! Seat(1) must NOT pick!
    runner.act(
        Seat(0),
        Action::SubmitResponse {
            cards: vec![nul_card],
            as_card: None,
            skill_id: None,
        },
    );
    pass_nullify_for_target(&mut runner, Seat(1));

    // Target 3: Seat(2) -> pass nullify -> 3 cards still remain ([pool[0], pool[1], pool[3]]) -> picks pool[0]
    pass_nullify_for_target(&mut runner, Seat(2));
    let p2 = runner.expect_prompt(Seat(2));
    let PromptKind::SelectCards {
        selectable_cards, ..
    } = &p2.kind
    else {
        panic!("expected SelectCards for Seat 2");
    };
    assert_eq!(selectable_cards.len(), 3);
    assert!(!selectable_cards.contains(&pool[2]));
    runner
        .apply(Action::ConfirmCards {
            cards: vec![pool[0]],
        })
        .expect("Seat 2 picks pool[0]");

    // Target 4: Seat(3) -> pass nullify -> 2 cards remain ([pool[1], pool[3]]) -> picks pool[3]
    pass_nullify_for_target(&mut runner, Seat(3));
    runner
        .apply(Action::ConfirmCards {
            cards: vec![pool[3]],
        })
        .expect("Seat 3 picks pool[3]");

    // Back to Seat(0) PlayPhase!
    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));

    // Verify exact final zones: picked cards in respective hands, unclaimed pool[1] & ag_card in DiscardPile!
    assert_eq!(runner.state().zones.zone_of(pool[2]), Zone::Hand(Seat(0)));
    assert!(runner.state().zones.hand(Seat(1)).is_empty());
    assert_eq!(runner.state().zones.zone_of(pool[0]), Zone::Hand(Seat(2)));
    assert_eq!(runner.state().zones.zone_of(pool[3]), Zone::Hand(Seat(3)));
    assert_eq!(runner.state().zones.zone_of(pool[1]), Zone::DiscardPile);
    assert_eq!(runner.state().zones.zone_of(ag_card), Zone::DiscardPile);
    assert!(runner.state().zones.processing_zone.is_empty());
}

#[test]
fn t1_multi_05_amazing_grace_lifo_cleanup_on_mid_trick_death_and_short_deck_safety() {
    // Part A: Active turn seat (Seat 1, Rebel) dies mid-AmazingGrace -> LIFO Cleanup discards all remaining pool cards.
    let mut runner = ScenarioBuilder::new(2505)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hp(Seat(1), 1, 4)
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::AmazingGrace)])
        .start_at(Seat(1), Phase::Play)
        .build();

    let ag_card = find_hand_card(&runner, Seat(1), CardKind::AmazingGrace);
    let pool: [CardId; 3] = [
        runner.state().zones.draw_pile.as_slice()[0],
        runner.state().zones.draw_pile.as_slice()[1],
        runner.state().zones.draw_pile.as_slice()[2],
    ];

    runner.act(
        Seat(1),
        Action::UseCard {
            cards: vec![ag_card],
            targets: Vec::new(),
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    pass_nullify_for_target(&mut runner, Seat(1));

    // Seat 1 is prompted to pick from AmazingGrace pool; inject active-turn-seat death mid-trick!
    let _ = runner.expect_prompt(Seat(1));
    runner.state_mut().pending = Default::default();
    push_lose_hp(runner.state_mut(), Seat(1), 1);
    runner.all_pass_current_window();

    // Seat 1 died -> turn cascades LIFO to Seat 2's PlayPhase, flushing ALL 3 pool cards + ag_card!
    let next_p = runner.expect_prompt(Seat(2));
    assert!(matches!(next_p.kind, PromptKind::PlayPhase { .. }));
    assert!(!runner.state().players[1].alive);
    assert!(runner.state().zones.processing_zone.is_empty());
    assert_eq!(runner.state().zones.zone_of(ag_card), Zone::DiscardPile);
    for &c in &pool {
        assert_eq!(runner.state().zones.zone_of(c), Zone::DiscardPile);
    }

    // Part B: Empty/short deck safety (only 1 card left in DrawPile & 0 in DiscardPile for 3 alive seats)
    let mut runner_short = ScenarioBuilder::new(2506)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Rebel)
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::AmazingGrace)])
        .move_draw_pile_tail_to_hand(1, Seat(7))
        .start_at(Seat(0), Phase::Play)
        .build();

    let ag2 = find_hand_card(&runner_short, Seat(0), CardKind::AmazingGrace);
    let only_card = runner_short.state().zones.draw_pile.as_slice()[0];

    runner_short.act(
        Seat(0),
        Action::UseCard {
            cards: vec![ag2],
            targets: Vec::new(),
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    pass_nullify_for_target(&mut runner_short, Seat(0));
    runner_short.act(
        Seat(0),
        Action::ConfirmCards {
            cards: vec![only_card],
        },
    );
    // Remaining seats 1 and 2 have empty pool -> safely skip without panic!
    pass_nullify_for_target(&mut runner_short, Seat(1));
    pass_nullify_for_target(&mut runner_short, Seat(2));

    let back2 = runner_short.expect_prompt(Seat(0));
    assert!(matches!(back2.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner_short.state().zones.zone_of(only_card),
        Zone::Hand(Seat(0))
    );
    assert_eq!(runner_short.state().zones.zone_of(ag2), Zone::DiscardPile);
    assert!(runner_short.events().iter().any(|e| matches!(
        e,
        GameEvent::DrawSkippedEmptyDeck {
            requested: 3,
            actual: 1,
            ..
        }
    )));
}

#[test]
fn t1_multi_06_iron_chain_use_1_or_2_targets_seat_order_nullify_toggle_and_validation() {
    let mut runner = ScenarioBuilder::new(2507)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(5), Role::Rebel)
        .seat_dead(Seat(2))
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_chained(Seat(1))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::IronChain),
                CardSpec::kind(CardKind::IronChain),
                CardSpec::kind(CardKind::IronChain),
            ],
        )
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Nullification)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let ic1 = runner.state().zones.hand(Seat(0))[0];
    let ic2 = runner.state().zones.hand(Seat(0))[1];
    let ic3 = runner.state().zones.hand(Seat(0))[2];
    let nul = find_hand_card(&runner, Seat(1), CardKind::Nullification);

    let play_p = runner.expect_prompt(Seat(0));
    let PromptKind::PlayPhase { playable_cards, .. } = &play_p.kind else {
        panic!("expected PlayPhase");
    };
    let ic_hint = playable_cards
        .iter()
        .find(|h| h.card_id == ic1)
        .expect("IronChain playable");
    assert_eq!(ic_hint.min_targets, 1);
    assert_eq!(ic_hint.max_targets, 2);
    assert!(ic_hint.can_recast);
    assert_eq!(ic_hint.valid_targets, vec![Seat(0), Seat(1), Seat(5)]);

    // legal_actions must enumerate 1-target, 2-target, AND recast actions for IronChain!
    let mut actions = Vec::new();
    legal_actions(runner.state(), &play_p, &mut actions);
    assert!(actions.iter().any(|a| matches!(
        a,
        Action::UseCard { cards, targets, recast: true, .. }
            if cards == &[ic1] && targets.is_empty()
    )));
    assert!(actions.iter().any(|a| matches!(
        a,
        Action::UseCard { cards, targets, recast: false, .. }
            if cards == &[ic1] && targets == &[Seat(0)]
    )));
    assert!(actions.iter().any(|a| matches!(
        a,
        Action::UseCard { cards, targets, recast: false, .. }
            if cards == &[ic1] && targets == &[Seat(1), Seat(5)]
    )));

    // Validation rejections: 0 targets (non-recast), 3 targets, duplicate targets, dead target
    assert!(matches!(
        runner.apply(Action::UseCard {
            cards: vec![ic1],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        }),
        Err(ActionError::InvalidTargetSelection(_))
    ));
    assert!(matches!(
        runner.apply(Action::UseCard {
            cards: vec![ic1],
            targets: vec![Seat(0), Seat(1), Seat(5)],
            as_card: None,
            recast: false,
            skill_id: None,
        }),
        Err(ActionError::InvalidTargetSelection(_))
    ));
    assert!(matches!(
        runner.apply(Action::UseCard {
            cards: vec![ic1],
            targets: vec![Seat(1), Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        }),
        Err(ActionError::InvalidTargetSelection(_))
    ));
    assert!(matches!(
        runner.apply(Action::UseCard {
            cards: vec![ic1],
            targets: vec![Seat(2)],
            as_card: None,
            recast: false,
            skill_id: None,
        }),
        Err(ActionError::InvalidTargetSelection(_))
    ));

    // Use ic1 on [Seat(5), Seat(1)] (out of order) -> MUST resolve in Seat Order: Seat(1) then Seat(5)!
    runner
        .apply(Action::UseCard {
            cards: vec![ic1],
            targets: vec![Seat(5), Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        })
        .expect("use IronChain on 2 targets");

    // Target 1: Seat(1) -> Seat(0) passes, Seat(1) nullifies self so Seat(1) remains chained!
    let p_nul1 = runner.expect_prompt(Seat(0));
    assert!(matches!(
        p_nul1.kind,
        PromptKind::RespondCard {
            nullify_ctx: Some(ref ctx),
            ..
        } if ctx.trick_kind == CardKind::IronChain && ctx.target_seat == Some(Seat(1))
    ));
    runner.apply(Action::Pass).expect("Seat 0 pass");
    runner.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![nul],
            as_card: None,
            skill_id: None,
        },
    );
    pass_nullify_for_target(&mut runner, Seat(1));

    // Target 2: Seat(5) -> independent nullify -> all pass -> Seat(5) becomes chained!
    pass_nullify_for_target(&mut runner, Seat(5));

    let _ = runner.expect_prompt(Seat(0));
    assert!(runner.state().players[1].chained); // nullified -> stayed chained!
    assert!(runner.state().players[5].chained); // toggled false -> true!
    assert_eq!(runner.state().zones.zone_of(ic1), Zone::DiscardPile);

    // Use ic2 on single target [Seat(0)] (self): false -> true
    runner
        .apply(Action::UseCard {
            cards: vec![ic2],
            targets: vec![Seat(0)],
            as_card: None,
            recast: false,
            skill_id: None,
        })
        .expect("use IronChain on self");
    pass_nullify_for_target(&mut runner, Seat(0));
    let _ = runner.expect_prompt(Seat(0));
    assert!(runner.state().players[0].chained);

    // Use ic3 on single target [Seat(0)] again: true -> false
    runner
        .apply(Action::UseCard {
            cards: vec![ic3],
            targets: vec![Seat(0)],
            as_card: None,
            recast: false,
            skill_id: None,
        })
        .expect("unchain self with IronChain");
    pass_nullify_for_target(&mut runner, Seat(0));
    let _ = runner.expect_prompt(Seat(0));
    assert!(!runner.state().players[0].chained);

    let chain_events: Vec<(Seat, bool)> = runner
        .events()
        .iter()
        .filter_map(|e| match *e {
            GameEvent::PlayerChainedChanged { seat, chained } => Some((seat, chained)),
            _ => None,
        })
        .collect();
    assert_eq!(
        chain_events,
        vec![(Seat(5), true), (Seat(0), true), (Seat(0), false)]
    );
}

#[test]
fn t1_multi_07_iron_chain_recast_bypasses_nullify_draws_1_and_reshuffles_when_empty() {
    // Part A: Recast with Nullification in opponent's hand -> NO Nullify prompt, draws top card!
    let mut runner = ScenarioBuilder::new(2508)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_dead(Seat(2))
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::IronChain),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Nullification)])
        .draw_pile_top(&[CardSpec::kind(CardKind::Peach)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let ic_card = find_hand_card(&runner, Seat(0), CardKind::IronChain);
    let slash_card = find_hand_card(&runner, Seat(0), CardKind::Slash);
    let top_draw = runner.state().zones.draw_pile.as_slice()[0];

    let _ = runner.expect_prompt(Seat(0));

    // Reject recast with targets or recast on non-IronChain
    assert!(matches!(
        runner.apply(Action::UseCard {
            cards: vec![ic_card],
            targets: vec![Seat(1)],
            as_card: None,
            recast: true,
            skill_id: None,
        }),
        Err(ActionError::InvalidTargetSelection(_))
    ));
    assert!(matches!(
        runner.apply(Action::UseCard {
            cards: vec![slash_card],
            targets: vec![],
            as_card: None,
            recast: true,
            skill_id: None,
        }),
        Err(ActionError::InvalidCardSelection(_))
    ));

    // Execute Recast -> immediately returns to Seat 0's PlayPhase with ZERO nullify prompts!
    runner
        .apply(Action::UseCard {
            cards: vec![ic_card],
            targets: vec![],
            as_card: None,
            recast: true,
            skill_id: None,
        })
        .expect("recast IronChain");

    let next_p = runner.expect_prompt(Seat(0));
    assert!(matches!(next_p.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(runner.state().zones.zone_of(ic_card), Zone::DiscardPile);
    assert_eq!(runner.state().zones.zone_of(top_draw), Zone::Hand(Seat(0)));
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::CardRecast {
            seat: Seat(0),
            card_id,
        } if *card_id == ic_card
    )));
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::CardsMoved {
            from: Zone::Hand(Seat(0)),
            to: Zone::DiscardPile,
            reason: MoveReason::Recast,
            ..
        }
    )));
    // Negative assertions: NO CardUsed and NO NullifyResolved!
    assert!(
        !runner
            .events()
            .iter()
            .any(|e| matches!(e, GameEvent::CardUsed { .. }))
    );
    assert!(
        !runner
            .events()
            .iter()
            .any(|e| matches!(e, GameEvent::NullifyResolved { .. }))
    );

    // Part B: Empty DrawPile & DiscardPile -> Recasting IronChain discards it FIRST then reshuffles & draws it back!
    let mut runner_empty = ScenarioBuilder::new(2509)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_dead(Seat(2))
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::IronChain)])
        .move_draw_pile_tail_to_hand(0, Seat(7))
        .start_at(Seat(0), Phase::Play)
        .build();

    let ic_only = find_hand_card(&runner_empty, Seat(0), CardKind::IronChain);
    assert!(runner_empty.state().zones.draw_pile.is_empty());
    assert!(runner_empty.state().zones.discard_pile.is_empty());

    runner_empty.act(
        Seat(0),
        Action::UseCard {
            cards: vec![ic_only],
            targets: vec![],
            as_card: None,
            recast: true,
            skill_id: None,
        },
    );
    let back = runner_empty.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        runner_empty.state().zones.zone_of(ic_only),
        Zone::Hand(Seat(0))
    );
    assert!(
        runner_empty
            .events()
            .iter()
            .any(|e| matches!(e, GameEvent::DeckReshuffled { card_count: 1 }))
    );
}

#[test]
fn t1_chain_01_elemental_damage_unchains_origin_first_and_propagates_from_active_turn_seat() {
    // Active turn seat = Seat(2). Chained seats: Seat(1), Seat(3), Seat(5).
    // Seat(2) deals 1 Fire damage to Seat(5) (origin, with HookDamagedDrawOne).
    // Expected order:
    // 1. Seat(5) unchains BEFORE DamageDealt(5) -> Damaged trigger draws 1 card for Seat(5)
    // 2. Chain propagates from active_turn_seat Seat(2) in Seat Order: Seat(3) THEN Seat(1)!
    let mut runner = ScenarioBuilder::new(2510)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_role(Seat(5), Role::Rebel)
        .seat_dead(Seat(4))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_chained(Seat(1))
        .seat_chained(Seat(3))
        .seat_chained(Seat(5))
        .seat_extra_skill(Seat(5), SkillId::HookDamagedDrawOne)
        .start_at(Seat(2), Phase::Play)
        .build();

    let _ = runner.expect_prompt(Seat(2));
    runner.state_mut().pending = Default::default();
    push_damage(
        runner.state_mut(),
        Some(Seat(2)),
        Seat(5),
        1,
        DamageElement::Fire,
        false,
        None,
    );

    let back = runner.expect_prompt(Seat(2));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));

    // All three chained seats unchained and took 1 Fire damage
    assert!(!runner.state().players[5].chained);
    assert!(!runner.state().players[3].chained);
    assert!(!runner.state().players[1].chained);
    assert_eq!(
        runner.state().players[5].hp,
        runner.state().players[5].max_hp - 1
    );
    assert_eq!(
        runner.state().players[3].hp,
        runner.state().players[3].max_hp - 1
    );
    assert_eq!(
        runner.state().players[1].hp,
        runner.state().players[1].max_hp - 1
    );
    assert_eq!(runner.state().zones.hand(Seat(5)).len(), 1);

    // Exact event sequence checks:
    // PlayerChainedChanged(5, false) < DamageDealt(5) < SkillTriggered(5, HookDamagedDrawOne)
    //   < PlayerChainedChanged(3, false) < DamageDealt(3)
    //   < PlayerChainedChanged(1, false) < DamageDealt(1)
    let pos_unchain_5 = runner
        .events()
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::PlayerChainedChanged {
                    seat: Seat(5),
                    chained: false
                }
            )
        })
        .expect("Seat 5 unchained");
    let pos_dmg_5 = runner
        .events()
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::DamageDealt {
                    source: Some(Seat(2)),
                    target: Seat(5),
                    amount: 1,
                    element: DamageElement::Fire
                }
            )
        })
        .expect("Seat 5 damaged");
    let pos_hurt_5 = runner
        .events()
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::SkillTriggered {
                    seat: Seat(5),
                    skill_id: SkillId::HookDamagedDrawOne,
                    ..
                }
            )
        })
        .expect("Seat 5 hurt trigger");
    let pos_unchain_3 = runner
        .events()
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::PlayerChainedChanged {
                    seat: Seat(3),
                    chained: false
                }
            )
        })
        .expect("Seat 3 unchained");
    let pos_dmg_3 = runner
        .events()
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::DamageDealt {
                    source: Some(Seat(2)),
                    target: Seat(3),
                    amount: 1,
                    element: DamageElement::Fire
                }
            )
        })
        .expect("Seat 3 damaged");
    let pos_unchain_1 = runner
        .events()
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::PlayerChainedChanged {
                    seat: Seat(1),
                    chained: false
                }
            )
        })
        .expect("Seat 1 unchained");
    let pos_dmg_1 = runner
        .events()
        .iter()
        .position(|e| {
            matches!(
                e,
                GameEvent::DamageDealt {
                    source: Some(Seat(2)),
                    target: Seat(1),
                    amount: 1,
                    element: DamageElement::Fire
                }
            )
        })
        .expect("Seat 1 damaged");

    assert!(pos_unchain_5 < pos_dmg_5);
    assert!(pos_dmg_5 < pos_hurt_5);
    assert!(pos_hurt_5 < pos_unchain_3);
    assert!(pos_unchain_3 < pos_dmg_3);
    assert!(pos_dmg_3 < pos_unchain_1);
    assert!(pos_unchain_1 < pos_dmg_1);
}

#[test]
fn t1_chain_02_propagates_final_settled_amount_and_independent_per_target_modification() {
    // Part A: Alcohol + FireSlash on chained Seat(1) -> settled amount = 2 -> chained Seat(2) takes 2!
    let mut runner_a = ScenarioBuilder::new(2511)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_chained(Seat(1))
        .seat_chained(Seat(2))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Alcohol),
                CardSpec::kind(CardKind::FireSlash),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let alc = find_hand_card(&runner_a, Seat(0), CardKind::Alcohol);
    let fslash = find_hand_card(&runner_a, Seat(0), CardKind::FireSlash);
    let hp1 = runner_a.state().players[1].hp;
    let hp2 = runner_a.state().players[2].hp;

    runner_a.act(
        Seat(0),
        Action::UseCard {
            cards: vec![alc],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner_a.act(
        Seat(0),
        Action::UseCard {
            cards: vec![fslash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    // Seat(1) passes Jink
    runner_a.act(Seat(1), Action::Pass);

    let _ = runner_a.expect_prompt(Seat(0));
    assert_eq!(runner_a.state().players[1].hp, hp1 - 2);
    assert_eq!(runner_a.state().players[2].hp, hp2 - 2);
    assert!(!runner_a.state().players[1].chained);
    assert!(!runner_a.state().players[2].chained);

    // Part B: Origin Seat(1) settles at 1 Fire damage.
    // Propagated Seat(2) has HookDamageModifyPlusOne (+1 like VineArmor) -> Seat(2) takes 2 independently.
    // Propagated Seat(3) has NO modifier -> Seat(3) STILL takes 1 (the origin's settled amount, NOT 2)!
    let mut runner_b = ScenarioBuilder::new(2512)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_chained(Seat(1))
        .seat_chained(Seat(2))
        .seat_chained(Seat(3))
        .seat_extra_skill(Seat(2), SkillId::HookDamageModifyPlusOne)
        .start_at(Seat(0), Phase::Play)
        .build();

    let b_hp1 = runner_b.state().players[1].hp;
    let b_hp2 = runner_b.state().players[2].hp;
    let b_hp3 = runner_b.state().players[3].hp;

    let _ = runner_b.expect_prompt(Seat(0));
    runner_b.state_mut().pending = Default::default();
    push_damage(
        runner_b.state_mut(),
        Some(Seat(0)),
        Seat(1),
        1,
        DamageElement::Fire,
        true, // even if origin had ignore_armor=true, propagated targets run their own DamageModify!
        None,
    );

    let _ = runner_b.expect_prompt(Seat(0));
    assert_eq!(runner_b.state().players[1].hp, b_hp1 - 1);
    assert_eq!(runner_b.state().players[2].hp, b_hp2 - 2);
    assert_eq!(runner_b.state().players[3].hp, b_hp3 - 1);
}

#[test]
fn t1_chain_03_origin_dies_before_conduction_chain_still_propagates_with_source_attribution() {
    // Seat(1) (chained Rebel, 1 HP) takes 1 Thunder damage from Seat(0) (Lord) and dies!
    // Even though origin Seat(1) died before conduction, chained Seat(2) and Seat(3) STILL take 1 Thunder damage
    // attributed to source=Some(Seat(0)).
    let mut runner = ScenarioBuilder::new(2513)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hp(Seat(1), 1, 4)
        .seat_hp(Seat(2), 3, 4)
        .seat_hp(Seat(3), 3, 4)
        .seat_chained(Seat(1))
        .seat_chained(Seat(2))
        .seat_chained(Seat(3))
        .start_at(Seat(0), Phase::Play)
        .build();

    let _ = runner.expect_prompt(Seat(0));
    runner.state_mut().pending = Default::default();
    push_damage(
        runner.state_mut(),
        Some(Seat(0)),
        Seat(1),
        1,
        DamageElement::Thunder,
        false,
        None,
    );

    // Seat(1) enters Dying -> all pass -> Seat(1) dies (Lord draws 3) -> chain propagates to Seat(2) and Seat(3)!
    runner.all_pass_current_window();

    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));

    assert!(!runner.state().players[1].alive);
    assert_eq!(runner.state().zones.hand(Seat(0)).len(), 3); // Rebel kill reward for Seat 1
    assert_eq!(runner.state().players[2].hp, 2);
    assert_eq!(runner.state().players[3].hp, 2);
    assert!(!runner.state().players[2].chained);
    assert!(!runner.state().players[3].chained);

    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::DamageDealt {
            source: Some(Seat(0)),
            target: Seat(2),
            amount: 1,
            element: DamageElement::Thunder,
        }
    )));
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::DamageDealt {
            source: Some(Seat(0)),
            target: Seat(3),
            amount: 1,
            element: DamageElement::Thunder,
        }
    )));
}

#[test]
fn t1_chain_04_newly_chained_mid_conduction_included_if_unreached_skipped_if_already_passed() {
    // Active turn seat = Seat(0).
    // Initially chained: Seat(1) (origin, 3 HP) and Seat(2) (1 HP -> enters Dying during propagation!).
    // Initially unchained: Seat(0) (offset 0, already passed before Seat 2) and Seat(4) (offset 4, unreached!).
    // While Seat(2) is in Dying mid-conduction, both Seat(0) and Seat(4) become chained.
    // Expected: Seat(4) IS included in this propagation chain; Seat(0) (already passed) is NOT hit!
    let mut runner = ScenarioBuilder::new(2514)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(4), Role::Rebel)
        .seat_dead(Seat(3))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hp(Seat(0), 4, 5)
        .seat_hp(Seat(1), 3, 4)
        .seat_hp(Seat(2), 1, 4)
        .seat_hp(Seat(4), 3, 4)
        .seat_chained(Seat(1))
        .seat_chained(Seat(2))
        .start_at(Seat(0), Phase::Play)
        .build();

    let _ = runner.expect_prompt(Seat(0));
    runner.state_mut().pending = Default::default();
    push_damage(
        runner.state_mut(),
        Some(Seat(0)),
        Seat(1),
        1,
        DamageElement::Fire,
        false,
        None,
    );

    // Seat(1) takes 1 Fire damage -> propagation reaches Seat(2) -> Seat(2) drops to 0 HP -> Dying prompt!
    let dying_p = runner.expect_prompt(Seat(0));
    assert!(matches!(
        dying_p.kind,
        PromptKind::RespondCard {
            dying_ctx: Some(ref d),
            ..
        } if d.dying_seat == Seat(2)
    ));

    // Mid-conduction: chain Seat(0) (already passed at offset 0!) and Seat(4) (not yet reached at offset 4!)
    runner.state_mut().players[0].chained = true;
    runner.state_mut().players[4].chained = true;

    // All pass Dying for Seat(2) -> Seat(2) dies -> propagation continues to Seat(4), NOT Seat(0)!
    runner.all_pass_current_window();

    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));

    // Seat(4) took 1 Fire damage and unchained!
    assert_eq!(runner.state().players[4].hp, 2);
    assert!(!runner.state().players[4].chained);
    // Seat(0) was already passed -> took 0 damage and remains chained!
    assert_eq!(runner.state().players[0].hp, 4);
    assert!(runner.state().players[0].chained);
}

#[test]
fn t1_chain_05_negative_boundaries_normal_damage_lose_hp_and_prevented_elemental_never_conduct() {
    let mut runner = ScenarioBuilder::new(2515)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_chained(Seat(1))
        .seat_chained(Seat(2))
        .seat_chained(Seat(3))
        .seat_extra_skill(Seat(3), SkillId::HookBeforeDamagePrevent)
        .start_at(Seat(0), Phase::Play)
        .build();

    let hp1_start = runner.state().players[1].hp;
    let hp2_start = runner.state().players[2].hp;
    let hp3_start = runner.state().players[3].hp;

    // 1. Normal Damage on chained Seat(1): NO unchain, NO conduction!
    let _ = runner.expect_prompt(Seat(0));
    runner.state_mut().pending = Default::default();
    push_damage(
        runner.state_mut(),
        Some(Seat(0)),
        Seat(1),
        1,
        DamageElement::Normal,
        false,
        None,
    );
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, hp1_start - 1);
    assert_eq!(runner.state().players[2].hp, hp2_start);
    assert!(runner.state().players[1].chained);
    assert!(runner.state().players[2].chained);

    // 2. LoseHp on chained Seat(1): NO unchain, NO conduction!
    runner.state_mut().pending = Default::default();
    push_lose_hp(runner.state_mut(), Seat(1), 1);
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, hp1_start - 2);
    assert_eq!(runner.state().players[2].hp, hp2_start);
    assert!(runner.state().players[1].chained);
    assert!(runner.state().players[2].chained);

    // 3. Prevented Fire Damage on chained Seat(3) (HookBeforeDamagePrevent): NO unchain, NO conduction!
    runner.state_mut().pending = Default::default();
    push_damage(
        runner.state_mut(),
        Some(Seat(0)),
        Seat(3),
        1,
        DamageElement::Fire,
        false,
        None,
    );
    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[3].hp, hp3_start);
    assert_eq!(runner.state().players[2].hp, hp2_start);
    assert!(runner.state().players[3].chained);
    assert!(runner.state().players[1].chained);
    assert!(runner.state().players[2].chained);
    assert!(
        !runner
            .events()
            .iter()
            .any(|e| matches!(e, GameEvent::PlayerChainedChanged { .. }))
    );
}

#[test]
fn t1_chain_06_dead_source_keeps_attribution_and_peach_garden_playable_at_full_hp() {
    // Part A: Non-active-turn source Seat(1) (chained, 1 HP) deals 1 Thunder damage to chained Seat(2)
    // during Seat(0)'s turn. Propagation hits Seat(1) FIRST (Seat Order from Seat 0) -> Seat(1) dies!
    // Propagation STILL continues to Seat(3) keeping source = Some(Seat(1))!
    let mut runner = ScenarioBuilder::new(2516)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hp(Seat(1), 1, 4)
        .seat_hp(Seat(2), 3, 4)
        .seat_hp(Seat(3), 3, 4)
        .seat_chained(Seat(1))
        .seat_chained(Seat(2))
        .seat_chained(Seat(3))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::PeachGarden)])
        .start_at(Seat(0), Phase::Play)
        .build();

    // Verify PeachGarden is playable even when Seat 0 is at full HP (and all full HP case below)
    let pg_card = find_hand_card(&runner, Seat(0), CardKind::PeachGarden);
    let play_p = runner.expect_prompt(Seat(0));
    let PromptKind::PlayPhase { playable_cards, .. } = &play_p.kind else {
        panic!("expected PlayPhase");
    };
    assert!(playable_cards.iter().any(|h| h.card_id == pg_card));

    runner.state_mut().pending = Default::default();
    push_damage(
        runner.state_mut(),
        Some(Seat(1)),
        Seat(2),
        1,
        DamageElement::Thunder,
        false,
        None,
    );

    // Seat(2) takes 1 Thunder -> propagation hits Seat(1) (1 HP) -> Dying -> all pass -> Seat(1) dies!
    // Then propagation STILL hits Seat(3) with source = Some(Seat(1))!
    runner.all_pass_current_window();
    let back = runner.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));

    assert!(!runner.state().players[1].alive);
    assert_eq!(runner.state().players[2].hp, 2);
    assert_eq!(runner.state().players[3].hp, 2);
    assert!(!runner.state().players[3].chained);
    assert!(runner.events().iter().any(|e| matches!(
        e,
        GameEvent::DamageDealt {
            source: Some(Seat(1)),
            target: Seat(3),
            amount: 1,
            element: DamageElement::Thunder,
        }
    )));

    // Part B: PeachGarden playable even when EVERY alive seat is at full HP!
    let mut runner_full = ScenarioBuilder::new(2517)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_dead(Seat(2))
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::PeachGarden)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let pg2 = find_hand_card(&runner_full, Seat(0), CardKind::PeachGarden);
    runner_full.act(
        Seat(0),
        Action::UseCard {
            cards: vec![pg2],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    pass_nullify_for_target(&mut runner_full, Seat(0));
    pass_nullify_for_target(&mut runner_full, Seat(1));
    let _ = runner_full.expect_prompt(Seat(0));
    assert_eq!(runner_full.state().zones.zone_of(pg2), Zone::DiscardPile);
    assert!(
        !runner_full
            .events()
            .iter()
            .any(|e| matches!(e, GameEvent::HpRecovered { .. }))
    );
}

#[test]
fn t1_chain_07_real_silver_lion_clamps_origin_and_vine_armor_adds_independently_plus_aoe_blocks() {
    // Iconic OL §3.2 #2 scenario with real equipment from #26:
    // Seat(0) drinks Alcohol + FireSlash on chained Seat(1) wearing SilverLion:
    // - 2 Fire damage clamped to 1 by SilverLion on Seat(1)
    // - Conducts 1 Fire damage to chained Seat(2) wearing VineArmor -> VineArmor independently adds +1 -> 2 Fire damage!
    // - Conducts 1 Fire damage to chained Seat(3) (no armor) -> 1 Fire damage!
    let mut runner = ScenarioBuilder::new(2518)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_role(Seat(3), Role::Rebel)
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_chained(Seat(1))
        .seat_chained(Seat(2))
        .seat_chained(Seat(3))
        .seat_equip(Seat(1), CardSpec::kind(CardKind::SilverLion))
        .seat_equip(Seat(2), CardSpec::kind(CardKind::VineArmor))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Alcohol),
                CardSpec::kind(CardKind::FireSlash),
                CardSpec::kind(CardKind::SavageAssault),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let alc = find_hand_card(&runner, Seat(0), CardKind::Alcohol);
    let fslash = find_hand_card(&runner, Seat(0), CardKind::FireSlash);
    let sa = find_hand_card(&runner, Seat(0), CardKind::SavageAssault);
    let hp1 = runner.state().players[1].hp;
    let hp2 = runner.state().players[2].hp;
    let hp3 = runner.state().players[3].hp;

    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![alc],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    runner.act(
        Seat(0),
        Action::UseCard {
            cards: vec![fslash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    // Seat(1) passes Jink
    runner.act(Seat(1), Action::Pass);

    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, hp1 - 1); // SilverLion clamped 2 -> 1!
    assert_eq!(runner.state().players[2].hp, hp2 - 2); // Conducted 1 + VineArmor +1 = 2!
    assert_eq!(runner.state().players[3].hp, hp3 - 1); // Conducted 1 (independent of Seat 2's VineArmor)!

    // Now Seat(0) uses SavageAssault: Seat(2) wearing VineArmor automatically blocks it without a Respond prompt!
    runner
        .apply(Action::UseCard {
            cards: vec![sa],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        })
        .expect("use SavageAssault");
    // Seat(1): pass nullify, pass Slash -> takes 1 damage
    pass_nullify_for_target(&mut runner, Seat(1));
    runner.act(Seat(1), Action::Pass);
    // Seat(2): pass nullify -> VineArmor auto-blocks SavageAssault (NO Respond prompt for Seat 2!)
    pass_nullify_for_target(&mut runner, Seat(2));
    // Seat(3): pass nullify, pass Slash -> takes 1 damage
    pass_nullify_for_target(&mut runner, Seat(3));
    runner.act(Seat(3), Action::Pass);

    let _ = runner.expect_prompt(Seat(0));
    assert_eq!(runner.state().players[1].hp, hp1 - 2);
    assert_eq!(runner.state().players[2].hp, hp2 - 2); // blocked by VineArmor!
    assert_eq!(runner.state().players[3].hp, hp3 - 2);
}
