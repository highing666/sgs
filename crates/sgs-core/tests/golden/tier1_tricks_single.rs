use sgs_core::scenario::{CardSpec, ScenarioBuilder};
use sgs_core::{
    Action, CardId, CardKind, ChooseZoneReason, DamageElement, EquipSlot, GameEvent,
    HiddenHandSlot, MoveReason, Phase, PindianOutcome, PromptKind, Rank, RespondKind, Seat,
    SelectCardsReason, SkillId, Suit, Timing, ViewerScope, Zone, ZoneCardPick, can_pindian,
    card_def, legal_actions, project_view, push_pindian,
};

fn use_card(card_id: CardId, targets: Vec<Seat>) -> Action {
    Action::UseCard {
        cards: vec![card_id],
        targets,
        as_card: None,
        recast: false,
        skill_id: None,
    }
}

fn respond_card(card_id: CardId) -> Action {
    Action::SubmitResponse {
        cards: vec![card_id],
        as_card: None,
        skill_id: None,
    }
}

fn pass_nullify_for(runner: &mut sgs_core::ScenarioRunner, trick_kind: CardKind) {
    let _ = runner.pass_until(|p| {
        !matches!(
            &p.kind,
            PromptKind::RespondCard {
                nullify_ctx: Some(ctx),
                ..
            } if ctx.trick_kind == trick_kind
        )
    });
}

#[test]
fn t1_tricks_01_ex_nihilo_draws_two_and_respects_nullification() {
    // Branch A: ExNihilo resolves (all Pass Nullify) -> user draws 2 pinned cards, ExNihilo in DiscardPile.
    let mut r = ScenarioBuilder::new(2401)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::ExNihilo)])
        .draw_pile_top(&[
            CardSpec::kind(CardKind::Peach),
            CardSpec::kind(CardKind::Jink),
        ])
        .start_at(Seat(0), Phase::Play)
        .build();

    let ex = r.state().zones.hand(Seat(0))[0];
    let top0 = r.state().zones.draw_pile.as_slice()[0];
    let top1 = r.state().zones.draw_pile.as_slice()[1];

    let prompt = r.expect_prompt(Seat(0));
    let mut actions = Vec::new();
    legal_actions(r.state(), &prompt, &mut actions);
    assert!(
        actions.contains(&use_card(ex, vec![])),
        "expected ExNihilo in actions={actions:?}, prompt={prompt:?}"
    );

    // Using ExNihilo on another seat must be rejected
    assert!(r.apply(use_card(ex, vec![Seat(1)])).is_err());

    r.apply(use_card(ex, vec![])).unwrap();
    // ExNihilo is now in ProcessingZone while Nullify window runs
    let p_nul = r.expect_prompt(Seat(0));
    assert_eq!(r.state().zones.zone_of(ex), Zone::ProcessingZone);
    match &p_nul.kind {
        PromptKind::RespondCard {
            nullify_ctx: Some(ctx),
            ..
        } => {
            assert_eq!(ctx.trick_kind, CardKind::ExNihilo);
            assert_eq!(ctx.target_seat, Some(Seat(0)));
        }
        other => panic!("expected Nullify prompt for ExNihilo, got {other:?}"),
    }

    pass_nullify_for(&mut r, CardKind::ExNihilo);
    let back = r.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(r.state().zones.zone_of(ex), Zone::DiscardPile);
    assert_eq!(r.state().zones.hand(Seat(0)), &[top0, top1]);

    // Branch B: ExNihilo nullified -> draws 0, ExNihilo & Nullification both in DiscardPile.
    let mut r_nul = ScenarioBuilder::new(2402)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::ExNihilo)])
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Nullification)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let ex2 = r_nul.state().zones.hand(Seat(0))[0];
    let nul2 = r_nul.state().zones.hand(Seat(2))[0];

    r_nul.act(Seat(0), use_card(ex2, vec![Seat(0)]));
    r_nul.act(Seat(0), Action::Pass);
    r_nul.act(Seat(1), Action::Pass);
    r_nul.act(Seat(2), respond_card(nul2));
    pass_nullify_for(&mut r_nul, CardKind::ExNihilo);

    let back2 = r_nul.expect_prompt(Seat(0));
    assert!(matches!(back2.kind, PromptKind::PlayPhase { .. }));
    assert!(r_nul.state().zones.hand(Seat(0)).is_empty());
    assert_eq!(r_nul.state().zones.zone_of(ex2), Zone::DiscardPile);
    assert_eq!(r_nul.state().zones.zone_of(nul2), Zone::DiscardPile);
}

#[test]
fn t1_tricks_02_dismantlement_blind_hand_equip_judge_and_nullify() {
    // Seat(0) dismantles Seat(4) at distance 4 (no distance limit): hand (blind), equip, judge.
    let mut r = ScenarioBuilder::new(2403)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Dismantlement),
                CardSpec::kind(CardKind::Dismantlement),
                CardSpec::kind(CardKind::Dismantlement),
            ],
        )
        .seat_hand(
            Seat(4),
            &[
                CardSpec::kind(CardKind::Peach),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_equip(Seat(4), CardSpec::kind(CardKind::Blade))
        .seat_judge(Seat(4), CardSpec::kind(CardKind::Indulgence), None)
        .start_at(Seat(0), Phase::Play)
        .build();

    let dis1 = r.state().zones.hand(Seat(0))[0];
    let dis2 = r.state().zones.hand(Seat(0))[1];
    let dis3 = r.state().zones.hand(Seat(0))[2];
    let tgt_hand_before: Vec<CardId> = r.state().zones.hand(Seat(4)).to_vec();
    let blade = r.state().zones.equip(Seat(4), EquipSlot::Weapon).unwrap();
    let ind = r.state().zones.judge_zone(Seat(4))[0].card_id;

    let p0 = r.expect_prompt(Seat(0));
    // Self and empty-area Seat(1) must be rejected; Seat(4) at dist 4 is legal
    assert!(r.apply(use_card(dis1, vec![Seat(0)])).is_err());
    assert!(r.apply(use_card(dis1, vec![Seat(1)])).is_err());
    let mut actions = Vec::new();
    legal_actions(r.state(), &p0, &mut actions);
    assert!(actions.contains(&use_card(dis1, vec![Seat(4)])));
    assert!(!actions.contains(&use_card(dis1, vec![Seat(1)])));

    // 1. Dismantle blind Hand card via HiddenHandSlot
    r.apply(use_card(dis1, vec![Seat(4)])).unwrap();
    pass_nullify_for(&mut r, CardKind::Dismantlement);

    let pick_prompt = r.expect_prompt(Seat(0));
    let view0 = project_view(r.state(), ViewerScope::Seat(Seat(0)));
    assert_eq!(view0.seats[4].hand_count, 2);
    match &pick_prompt.kind {
        PromptKind::ChooseZoneCard {
            target,
            hand_slots,
            equips,
            judge_zone,
            allow_hand,
            allow_equip,
            allow_judge,
            reason,
        } => {
            assert_eq!(*target, Seat(4));
            assert_eq!(*reason, ChooseZoneReason::Dismantlement);
            assert!(*allow_hand && *allow_equip && *allow_judge);
            assert_eq!(hand_slots, &[HiddenHandSlot(0), HiddenHandSlot(1)]);
            assert_eq!(equips.len(), 1);
            assert_eq!(equips[0].id, blade);
            assert_eq!(judge_zone.len(), 1);
            assert_eq!(judge_zone[0].card.id, ind);
        }
        other => panic!("expected ChooseZoneCard, got {other:?}"),
    }
    r.apply(Action::PickZoneCard {
        pick: ZoneCardPick::Hand {
            slot: HiddenHandSlot(0),
        },
    })
    .unwrap();
    let _ = r.expect_prompt(Seat(0));
    assert_eq!(r.state().zones.hand(Seat(4)).len(), 1);
    let discarded_hand_card = tgt_hand_before
        .iter()
        .copied()
        .find(|c| !r.state().zones.hand(Seat(4)).contains(c))
        .expect("one hand card discarded");
    assert_eq!(
        r.state().zones.zone_of(discarded_hand_card),
        Zone::DiscardPile
    );
    assert_eq!(r.state().zones.zone_of(dis1), Zone::DiscardPile);

    // 2. Dismantle Equip (Weapon)
    r.apply(use_card(dis2, vec![Seat(4)])).unwrap();
    pass_nullify_for(&mut r, CardKind::Dismantlement);
    r.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Equip {
                slot: EquipSlot::Weapon,
            },
        },
    );
    let _ = r.expect_prompt(Seat(0));
    assert!(r.state().zones.equip(Seat(4), EquipSlot::Weapon).is_none());
    assert_eq!(r.state().zones.zone_of(blade), Zone::DiscardPile);
    assert_eq!(r.state().zones.zone_of(dis2), Zone::DiscardPile);

    // 3. Dismantle JudgeZone card
    r.apply(use_card(dis3, vec![Seat(4)])).unwrap();
    pass_nullify_for(&mut r, CardKind::Dismantlement);
    r.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Judge { index: 0 },
        },
    );
    let _ = r.expect_prompt(Seat(0));
    assert!(r.state().zones.judge_zone(Seat(4)).is_empty());
    assert_eq!(r.state().zones.zone_of(ind), Zone::DiscardPile);
    assert_eq!(r.state().zones.zone_of(dis3), Zone::DiscardPile);

    // 4. Nullified Dismantlement does NOT discard target's card
    let mut r_nul = ScenarioBuilder::new(2404)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Dismantlement)])
        .seat_hand(Seat(4), &[CardSpec::kind(CardKind::Peach)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Nullification)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let dis_n = r_nul.state().zones.hand(Seat(0))[0];
    let peach_4 = r_nul.state().zones.hand(Seat(4))[0];
    let nul_1 = r_nul.state().zones.hand(Seat(1))[0];
    r_nul.act(Seat(0), use_card(dis_n, vec![Seat(4)]));
    r_nul.act(Seat(0), Action::Pass);
    r_nul.act(Seat(1), respond_card(nul_1));
    pass_nullify_for(&mut r_nul, CardKind::Dismantlement);
    let _ = r_nul.expect_prompt(Seat(0));
    assert_eq!(r_nul.state().zones.zone_of(peach_4), Zone::Hand(Seat(4)));
    assert_eq!(r_nul.state().zones.zone_of(dis_n), Zone::DiscardPile);
}

#[test]
fn t1_tricks_03_snatch_distance_one_horses_blind_hand_equip_judge_and_nullify() {
    // Verify distance 1 with DefensiveHorse (+1) blocking Seat(1) and OffensiveHorse (-1) reaching Seat(2).
    let mut r = ScenarioBuilder::new(2405)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Snatch),
                CardSpec::kind(CardKind::Snatch),
                CardSpec::kind(CardKind::Snatch),
            ],
        )
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Chitu)) // -1 horse: Seat(0) -> Seat(2) = 1
        .seat_equip(Seat(1), CardSpec::kind(CardKind::Jueying)) // +1 horse: Seat(0) -> Seat(1) = 1 - 1 + 1 = 1 (still 1!)
        .seat_hand(
            Seat(2),
            &[
                CardSpec::kind(CardKind::Peach),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .seat_equip(Seat(2), CardSpec::kind(CardKind::QinggangSword))
        .seat_judge(Seat(2), CardSpec::kind(CardKind::SupplyShortage), None)
        .seat_hand(Seat(3), &[CardSpec::kind(CardKind::Jink)]) // dist 3 - 1 = 2 -> OUT OF RANGE!
        .start_at(Seat(0), Phase::Play)
        .build();

    let sn1 = r.state().zones.hand(Seat(0))[0];
    let sn2 = r.state().zones.hand(Seat(0))[1];
    let sn3 = r.state().zones.hand(Seat(0))[2];
    let tgt2_hand: Vec<CardId> = r.state().zones.hand(Seat(2)).to_vec();
    let sword = r.state().zones.equip(Seat(2), EquipSlot::Weapon).unwrap();
    let supply = r.state().zones.judge_zone(Seat(2))[0].card_id;

    let _ = r.expect_prompt(Seat(0));
    // Seat(3) is at distance 2 (even with Chitu -1) -> MUST be rejected!
    assert!(r.apply(use_card(sn1, vec![Seat(3)])).is_err());

    // 1. Snatch blind Hand card from Seat(2) (dist 1 thanks to Chitu -1)
    r.apply(use_card(sn1, vec![Seat(2)])).unwrap();
    pass_nullify_for(&mut r, CardKind::Snatch);

    let p_pick = r.expect_prompt(Seat(0));
    match &p_pick.kind {
        PromptKind::ChooseZoneCard {
            target,
            hand_slots,
            reason,
            ..
        } => {
            assert_eq!(*target, Seat(2));
            assert_eq!(*reason, ChooseZoneReason::Snatch);
            assert_eq!(hand_slots, &[HiddenHandSlot(0), HiddenHandSlot(1)]);
        }
        other => panic!("expected ChooseZoneCard for Snatch, got {other:?}"),
    }
    r.apply(Action::PickZoneCard {
        pick: ZoneCardPick::Hand {
            slot: HiddenHandSlot(1),
        },
    })
    .unwrap();
    let _ = r.expect_prompt(Seat(0));
    let stolen = tgt2_hand
        .iter()
        .copied()
        .find(|c| r.state().zones.zone_of(*c) == Zone::Hand(Seat(0)))
        .expect("one of Seat(2)'s hand cards obtained into Seat(0) Hand");
    assert_eq!(r.state().zones.hand(Seat(2)).len(), 1);
    assert_eq!(r.state().zones.zone_of(stolen), Zone::Hand(Seat(0)));
    assert_eq!(r.state().zones.zone_of(sn1), Zone::DiscardPile);
    assert!(r.events().iter().any(|e| matches!(
        e,
        sgs_core::GameEvent::CardsMoved {
            cards,
            from: Zone::Hand(Seat(2)),
            to: Zone::Hand(Seat(0)),
            reason: MoveReason::Obtain,
        } if cards == &[stolen]
    )));

    // 2. Snatch Equip from Seat(2) -> moves into Seat(0) Hand
    r.apply(use_card(sn2, vec![Seat(2)])).unwrap();
    pass_nullify_for(&mut r, CardKind::Snatch);
    r.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Equip {
                slot: EquipSlot::Weapon,
            },
        },
    );
    let _ = r.expect_prompt(Seat(0));
    assert_eq!(r.state().zones.zone_of(sword), Zone::Hand(Seat(0)));
    assert_eq!(r.state().zones.zone_of(sn2), Zone::DiscardPile);

    // 3. Snatch JudgeZone from Seat(2) -> moves into Seat(0) Hand
    r.apply(use_card(sn3, vec![Seat(2)])).unwrap();
    pass_nullify_for(&mut r, CardKind::Snatch);
    r.act(
        Seat(0),
        Action::PickZoneCard {
            pick: ZoneCardPick::Judge { index: 0 },
        },
    );
    let _ = r.expect_prompt(Seat(0));
    assert_eq!(r.state().zones.zone_of(supply), Zone::Hand(Seat(0)));
    assert!(r.state().zones.judge_zone(Seat(2)).is_empty());
    assert_eq!(r.state().zones.zone_of(sn3), Zone::DiscardPile);

    // 4. Without OffensiveHorse, DefensiveHorse (+1) on Seat(1) blocks Snatch (dist 2),
    //    and Nullification cancels Snatch on Seat(7) (dist 1).
    let mut r_dist = ScenarioBuilder::new(2406)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Snatch)])
        .seat_equip(Seat(1), CardSpec::kind(CardKind::Jueying))
        .seat_hand(Seat(7), &[CardSpec::kind(CardKind::Peach)])
        .seat_hand(Seat(7), &[CardSpec::kind(CardKind::Nullification)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let sn_d = r_dist.state().zones.hand(Seat(0))[0];
    let nul_7 = r_dist.state().zones.hand(Seat(7))[1];
    let _ = r_dist.expect_prompt(Seat(0));
    assert!(r_dist.apply(use_card(sn_d, vec![Seat(1)])).is_err());
    r_dist.apply(use_card(sn_d, vec![Seat(7)])).unwrap();
    for s in 0..7 {
        r_dist.act(Seat(s), Action::Pass);
    }
    r_dist.act(Seat(7), respond_card(nul_7));
    pass_nullify_for(&mut r_dist, CardKind::Snatch);
    let _ = r_dist.expect_prompt(Seat(0));
    assert!(r_dist.state().zones.hand(Seat(0)).is_empty());
    assert_eq!(r_dist.state().zones.hand(Seat(7)).len(), 1);
    assert_eq!(r_dist.state().zones.zone_of(sn_d), Zone::DiscardPile);
}

#[test]
fn t1_tricks_04_duel_alternating_slash_responses_damage_source_and_nullify() {
    // Branch A: multi-round Duel where target responds Normal + Thunder Slash, user responds Fire Slash
    // then passes -> USER takes 1 Normal damage sourced from TARGET!
    let mut r = ScenarioBuilder::new(2407)
        .seat_hp(Seat(0), 4, 4)
        .seat_hp(Seat(4), 4, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Duel),
                CardSpec::kind(CardKind::FireSlash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .seat_hand(
            Seat(4),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::ThunderSlash),
                CardSpec::kind(CardKind::Jink),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let duel = r.state().zones.hand(Seat(0))[0];
    let u_fslash = r.state().zones.hand(Seat(0))[1];
    let t_slash = r.state().zones.hand(Seat(4))[0];
    let t_tslash = r.state().zones.hand(Seat(4))[1];
    let t_jink = r.state().zones.hand(Seat(4))[2];

    let _ = r.expect_prompt(Seat(0));
    assert!(r.apply(use_card(duel, vec![Seat(0)])).is_err());

    r.apply(use_card(duel, vec![Seat(4)])).unwrap();
    pass_nullify_for(&mut r, CardKind::Duel);

    // Round 1: Target Seat(4) must respond first with RespondKind::Respond
    let p_t1 = r.expect_prompt(Seat(4));
    match &p_t1.kind {
        PromptKind::RespondCard {
            respond_kind,
            required_cards,
            allow_pass,
            ..
        } => {
            assert_eq!(*respond_kind, RespondKind::Respond);
            assert!(required_cards.contains(&CardKind::Slash));
            assert!(required_cards.contains(&CardKind::FireSlash));
            assert!(required_cards.contains(&CardKind::ThunderSlash));
            assert!(*allow_pass);
        }
        other => panic!("expected RespondCard for Duel, got {other:?}"),
    }
    // Jink must be rejected
    assert!(r.apply(respond_card(t_jink)).is_err());
    r.apply(respond_card(t_slash)).unwrap();

    // Round 2: User Seat(0) responds with FireSlash
    r.act(Seat(0), respond_card(u_fslash));
    // Round 3: Target Seat(4) responds with ThunderSlash
    r.act(Seat(4), respond_card(t_tslash));
    // Round 4: User Seat(0) passes -> takes 1 Normal damage from Seat(4)!
    r.act(Seat(0), Action::Pass);

    let back = r.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(r.state().players[0].hp, 3);
    assert_eq!(r.state().players[4].hp, 4);
    assert!(r.events().iter().any(|e| matches!(
        e,
        GameEvent::DamageDealt {
            source: Some(Seat(4)),
            target: Seat(0),
            amount: 1,
            element: DamageElement::Normal,
        }
    )));
    for c in [duel, u_fslash, t_slash, t_tslash] {
        assert_eq!(r.state().zones.zone_of(c), Zone::DiscardPile);
    }

    // Branch B: Target passes immediately -> Target takes 1 Normal damage from User.
    let mut r_b = ScenarioBuilder::new(2408)
        .seat_hp(Seat(0), 4, 4)
        .seat_hp(Seat(3), 4, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Duel)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let duel_b = r_b.state().zones.hand(Seat(0))[0];
    r_b.act(Seat(0), use_card(duel_b, vec![Seat(3)]));
    pass_nullify_for(&mut r_b, CardKind::Duel);
    r_b.act(Seat(3), Action::Pass);
    let _ = r_b.expect_prompt(Seat(0));
    assert_eq!(r_b.state().players[3].hp, 3);
    assert!(r_b.events().iter().any(|e| matches!(
        e,
        GameEvent::DamageDealt {
            source: Some(Seat(0)),
            target: Seat(3),
            amount: 1,
            element: DamageElement::Normal,
        }
    )));
    assert_eq!(r_b.state().zones.zone_of(duel_b), Zone::DiscardPile);

    // Branch C: Nullified Duel -> no damage, no Slash prompt.
    let mut r_c = ScenarioBuilder::new(2409)
        .seat_hp(Seat(3), 4, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Duel)])
        .seat_hand(Seat(3), &[CardSpec::kind(CardKind::Nullification)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let duel_c = r_c.state().zones.hand(Seat(0))[0];
    let nul_c = r_c.state().zones.hand(Seat(3))[0];
    r_c.act(Seat(0), use_card(duel_c, vec![Seat(3)]));
    for s in 0..3 {
        r_c.act(Seat(s), Action::Pass);
    }
    r_c.act(Seat(3), respond_card(nul_c));
    pass_nullify_for(&mut r_c, CardKind::Duel);
    let back_c = r_c.expect_prompt(Seat(0));
    assert!(matches!(back_c.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(r_c.state().players[3].hp, 4);
    assert_eq!(r_c.state().zones.zone_of(duel_c), Zone::DiscardPile);
}

#[test]
fn t1_tricks_05_collateral_two_target_validation_slash_branch_weapon_transfer_and_nullify() {
    let mut r = ScenarioBuilder::new(2410)
        .seat_hp(Seat(3), 4, 4)
        .seat_equip(Seat(0), CardSpec::kind(CardKind::Blade))
        .seat_equip(Seat(1), CardSpec::kind(CardKind::QinggangSword)) // range 2
        .seat_equip(Seat(2), CardSpec::kind(CardKind::ZhugeCrossbow)) // range 1
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Collateral),
                CardSpec::kind(CardKind::Collateral),
            ],
        )
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::FireSlash)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let col1 = r.state().zones.hand(Seat(0))[0];
    let col2 = r.state().zones.hand(Seat(0))[1];
    let sword1 = r.state().zones.equip(Seat(1), EquipSlot::Weapon).unwrap();
    let crossbow2 = r.state().zones.equip(Seat(2), EquipSlot::Weapon).unwrap();
    let fslash2 = r.state().zones.hand(Seat(2))[0];

    let p0 = r.expect_prompt(Seat(0));
    let mut actions = Vec::new();
    legal_actions(r.state(), &p0, &mut actions);
    assert!(actions.contains(&use_card(col1, vec![Seat(2), Seat(3)])));
    assert!(actions.contains(&use_card(col1, vec![Seat(1), Seat(0)])));
    assert!(!actions.contains(&use_card(col1, vec![Seat(2), Seat(4)])));
    assert!(!actions.contains(&use_card(col1, vec![Seat(0), Seat(1)])));

    // Validation rejections: wrong target count, self as armed, unarmed Seat(5), victim out of range
    assert!(r.apply(use_card(col1, vec![Seat(2)])).is_err());
    assert!(r.apply(use_card(col1, vec![Seat(0), Seat(1)])).is_err());
    assert!(r.apply(use_card(col1, vec![Seat(5), Seat(6)])).is_err());
    assert!(r.apply(use_card(col1, vec![Seat(2), Seat(4)])).is_err());

    // Branch A: Seat(0) uses Collateral(Seat(2), Seat(3)) -> Seat(2) Uses FireSlash on Seat(3)!
    r.apply(use_card(col1, vec![Seat(2), Seat(3)])).unwrap();
    let p_nul = r.expect_prompt(Seat(0));
    match &p_nul.kind {
        PromptKind::RespondCard {
            nullify_ctx: Some(ctx),
            ..
        } => {
            assert_eq!(ctx.trick_kind, CardKind::Collateral);
            assert_eq!(ctx.target_seat, Some(Seat(2)));
        }
        other => {
            panic!("expected Nullify prompt for Collateral targeting armed Seat(2), got {other:?}")
        }
    }
    pass_nullify_for(&mut r, CardKind::Collateral);

    // Seat(2) gets RespondKind::Use Slash prompt targeting Seat(3)
    let p_col = r.expect_prompt(Seat(2));
    match &p_col.kind {
        PromptKind::RespondCard {
            respond_kind,
            required_cards,
            allow_pass,
            target_seat,
            ..
        } => {
            assert_eq!(*respond_kind, RespondKind::Use);
            assert!(required_cards.contains(&CardKind::FireSlash));
            assert!(*allow_pass);
            assert_eq!(*target_seat, Some(Seat(3)));
        }
        other => panic!("expected RespondCard(Use Slash) for Collateral, got {other:?}"),
    }
    r.apply(respond_card(fslash2)).unwrap();

    // Enters full SlashFrame -> Seat(3) asked for Jink -> passes -> takes 1 Fire damage from Seat(2)!
    r.act(Seat(3), Action::Pass);

    let _ = r.expect_prompt(Seat(0));
    assert_eq!(r.state().players[3].hp, 3);
    assert_eq!(r.state().players[2].slash_used_in_play, 0);
    assert_eq!(
        r.state().zones.equip(Seat(2), EquipSlot::Weapon),
        Some(crossbow2)
    );
    assert_eq!(r.state().zones.zone_of(fslash2), Zone::DiscardPile);
    assert_eq!(r.state().zones.zone_of(col1), Zone::DiscardPile);
    assert!(r.events().iter().any(|e| matches!(
        e,
        GameEvent::DamageDealt {
            source: Some(Seat(2)),
            target: Seat(3),
            amount: 1,
            element: DamageElement::Fire,
        }
    )));

    // Branch B: Seat(0) uses Collateral(Seat(1), Seat(0)) -> Seat(1) Passes -> weapon handed to Seat(0)!
    r.apply(use_card(col2, vec![Seat(1), Seat(0)])).unwrap();
    pass_nullify_for(&mut r, CardKind::Collateral);
    r.act(Seat(1), Action::Pass);

    let _ = r.expect_prompt(Seat(0));
    assert!(r.state().zones.equip(Seat(1), EquipSlot::Weapon).is_none());
    assert_eq!(r.state().zones.zone_of(sword1), Zone::Hand(Seat(0)));
    assert_eq!(r.state().zones.zone_of(col2), Zone::DiscardPile);

    // Branch C: Nullified Collateral -> armed seat keeps weapon, no Slash prompt.
    let mut r_nul = ScenarioBuilder::new(2411)
        .seat_equip(Seat(1), CardSpec::kind(CardKind::Blade))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Collateral)])
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Nullification)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let col_n = r_nul.state().zones.hand(Seat(0))[0];
    let blade_1 = r_nul
        .state()
        .zones
        .equip(Seat(1), EquipSlot::Weapon)
        .unwrap();
    let nul_1 = r_nul.state().zones.hand(Seat(1))[0];

    r_nul.act(Seat(0), use_card(col_n, vec![Seat(1), Seat(2)]));
    r_nul.act(Seat(0), Action::Pass);
    r_nul.act(Seat(1), respond_card(nul_1));
    pass_nullify_for(&mut r_nul, CardKind::Collateral);

    let back_n = r_nul.expect_prompt(Seat(0));
    assert!(matches!(back_n.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        r_nul.state().zones.equip(Seat(1), EquipSlot::Weapon),
        Some(blade_1)
    );
    assert_eq!(r_nul.state().zones.zone_of(col_n), Zone::DiscardPile);

    // Branch D: Edge case - armed seat loses weapon before Collateral resolves, then Passes safely.
    let mut r_lost = ScenarioBuilder::new(2412)
        .seat_equip(Seat(1), CardSpec::kind(CardKind::Blade))
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Collateral)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let col_l = r_lost.state().zones.hand(Seat(0))[0];
    let blade_l = r_lost
        .state()
        .zones
        .equip(Seat(1), EquipSlot::Weapon)
        .unwrap();
    r_lost.act(Seat(0), use_card(col_l, vec![Seat(1), Seat(2)]));
    // Simulate weapon disappearing during Nullify window
    let _ = r_lost.expect_prompt(Seat(0));
    r_lost
        .state_mut()
        .force_place_card_for_setup(blade_l, Zone::DiscardPile);
    pass_nullify_for(&mut r_lost, CardKind::Collateral);
    r_lost.act(Seat(1), Action::Pass);
    let back_l = r_lost.expect_prompt(Seat(0));
    assert!(matches!(back_l.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(r_lost.state().zones.zone_of(blade_l), Zone::DiscardPile);
    assert_eq!(r_lost.state().zones.zone_of(col_l), Zone::DiscardPile);
}

#[test]
fn t1_tricks_06_fire_attack_show_same_suit_discard_fire_damage_self_target_and_nullify() {
    // Branch A: Seat(0) FireAttacks Seat(3); Seat(3) shows Heart card (stays in hand);
    // Seat(0) cannot discard Spade card, discards Heart card -> 1 Fire Damage from Seat(0) to Seat(3).
    let mut r = ScenarioBuilder::new(2413)
        .seat_hp(Seat(0), 4, 4)
        .seat_hp(Seat(3), 4, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::FireAttack),
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::Peach, Suit::Heart),
                CardSpec::kind(CardKind::FireAttack),
            ],
        )
        .seat_hand(Seat(3), &[CardSpec::with_suit(CardKind::Jink, Suit::Heart)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let fa1 = r.state().zones.hand(Seat(0))[0];
    let spade_u = r.state().zones.hand(Seat(0))[1];
    let heart_u = r.state().zones.hand(Seat(0))[2];
    let fa2 = r.state().zones.hand(Seat(0))[3];
    let heart_t = r.state().zones.hand(Seat(3))[0];

    let _ = r.expect_prompt(Seat(0));
    // Empty-hand Seat(2) must be rejected
    assert!(r.apply(use_card(fa1, vec![Seat(2)])).is_err());

    r.apply(use_card(fa1, vec![Seat(3)])).unwrap();
    pass_nullify_for(&mut r, CardKind::FireAttack);

    // Target Seat(3) must reveal 1 hand card (allow_pass = false)
    let p_show = r.expect_prompt(Seat(3));
    match &p_show.kind {
        PromptKind::SelectCards {
            min_count,
            max_count,
            allow_pass,
            selectable_cards,
            reason,
            ..
        } => {
            assert_eq!((*min_count, *max_count), (1, 1));
            assert!(!*allow_pass);
            assert_eq!(selectable_cards, &[heart_t]);
            assert_eq!(*reason, SelectCardsReason::FireAttackShow);
        }
        other => panic!("expected SelectCards(FireAttackShow), got {other:?}"),
    }
    assert!(r.apply(Action::Pass).is_err());
    r.apply(Action::ConfirmCards {
        cards: vec![heart_t],
    })
    .unwrap();

    // Shown card stays in Seat(3)'s Hand and emits CardShown!
    assert_eq!(r.state().zones.zone_of(heart_t), Zone::Hand(Seat(3)));
    assert!(r.events().iter().any(|e| matches!(
        e,
        GameEvent::CardShown {
            seat: Seat(3),
            card_id,
            suit: Suit::Heart,
            rank,
        } if *card_id == heart_t && *rank == card_def(heart_t).rank
    )));

    // User Seat(0) may discard 1 Heart hand card (Spade card rejected!)
    let p_disc = r.expect_prompt(Seat(0));
    match &p_disc.kind {
        PromptKind::SelectCards {
            min_count,
            max_count,
            allow_pass,
            selectable_cards,
            reason,
            ..
        } => {
            assert_eq!((*min_count, *max_count), (1, 1));
            assert!(*allow_pass);
            assert!(selectable_cards.contains(&heart_u));
            assert!(!selectable_cards.contains(&spade_u));
            assert_eq!(*reason, SelectCardsReason::FireAttackDiscard);
        }
        other => panic!("expected SelectCards(FireAttackDiscard), got {other:?}"),
    }
    assert!(
        r.apply(Action::ConfirmCards {
            cards: vec![spade_u],
        })
        .is_err()
    );
    r.apply(Action::ConfirmCards {
        cards: vec![heart_u],
    })
    .unwrap();

    let _ = r.expect_prompt(Seat(0));
    assert_eq!(r.state().players[3].hp, 3);
    assert_eq!(r.state().zones.zone_of(heart_u), Zone::DiscardPile);
    assert_eq!(r.state().zones.zone_of(heart_t), Zone::Hand(Seat(3)));
    assert_eq!(r.state().zones.zone_of(fa1), Zone::DiscardPile);
    assert!(r.events().iter().any(|e| matches!(
        e,
        GameEvent::DamageDealt {
            source: Some(Seat(0)),
            target: Seat(3),
            amount: 1,
            element: DamageElement::Fire,
        }
    )));

    // Branch B: Seat(0) uses second FireAttack on Seat(3) and Passes at discard -> 0 damage.
    r.apply(use_card(fa2, vec![Seat(3)])).unwrap();
    pass_nullify_for(&mut r, CardKind::FireAttack);
    r.act(
        Seat(3),
        Action::ConfirmCards {
            cards: vec![heart_t],
        },
    );
    r.act(Seat(0), Action::Pass);
    let _ = r.expect_prompt(Seat(0));
    assert_eq!(r.state().players[3].hp, 3);
    assert_eq!(r.state().zones.zone_of(spade_u), Zone::Hand(Seat(0)));
    assert_eq!(r.state().zones.zone_of(fa2), Zone::DiscardPile);

    // Branch C: Self-targeting FireAttack with 1 other Heart card -> reveals and discards it -> 1 Fire Damage to self!
    let mut r_self = ScenarioBuilder::new(2414)
        .seat_hp(Seat(0), 4, 4)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::FireAttack),
                CardSpec::with_suit(CardKind::Peach, Suit::Heart),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let fa_s = r_self.state().zones.hand(Seat(0))[0];
    let heart_s = r_self.state().zones.hand(Seat(0))[1];
    r_self.act(Seat(0), use_card(fa_s, vec![Seat(0)]));
    pass_nullify_for(&mut r_self, CardKind::FireAttack);
    r_self.act(
        Seat(0),
        Action::ConfirmCards {
            cards: vec![heart_s],
        },
    );
    r_self.act(
        Seat(0),
        Action::ConfirmCards {
            cards: vec![heart_s],
        },
    );
    let _ = r_self.expect_prompt(Seat(0));
    assert_eq!(r_self.state().players[0].hp, 3);
    assert_eq!(r_self.state().zones.zone_of(heart_s), Zone::DiscardPile);
    assert_eq!(r_self.state().zones.zone_of(fa_s), Zone::DiscardPile);
    assert!(r_self.events().iter().any(|e| matches!(
        e,
        GameEvent::DamageDealt {
            source: Some(Seat(0)),
            target: Seat(0),
            amount: 1,
            element: DamageElement::Fire,
        }
    )));

    // Branch D: Self-targeting FireAttack as last hand card -> fizzles cleanly with 0 damage.
    let mut r_last = ScenarioBuilder::new(2415)
        .seat_hp(Seat(0), 4, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::FireAttack)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let fa_last = r_last.state().zones.hand(Seat(0))[0];
    r_last.act(Seat(0), use_card(fa_last, vec![Seat(0)]));
    pass_nullify_for(&mut r_last, CardKind::FireAttack);
    let back_last = r_last.expect_prompt(Seat(0));
    assert!(matches!(back_last.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(r_last.state().players[0].hp, 4);
    assert_eq!(r_last.state().zones.zone_of(fa_last), Zone::DiscardPile);

    // Branch E: Nullified FireAttack -> no reveal, no damage.
    let mut r_nul = ScenarioBuilder::new(2416)
        .seat_hp(Seat(3), 4, 4)
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::FireAttack)])
        .seat_hand(
            Seat(3),
            &[
                CardSpec::with_suit(CardKind::Jink, Suit::Heart),
                CardSpec::kind(CardKind::Nullification),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let fa_n = r_nul.state().zones.hand(Seat(0))[0];
    let nul_n = r_nul.state().zones.hand(Seat(3))[1];
    r_nul.act(Seat(0), use_card(fa_n, vec![Seat(3)]));
    for s in 0..3 {
        r_nul.act(Seat(s), Action::Pass);
    }
    r_nul.act(Seat(3), respond_card(nul_n));
    pass_nullify_for(&mut r_nul, CardKind::FireAttack);
    let back_n = r_nul.expect_prompt(Seat(0));
    assert!(matches!(back_n.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(r_nul.state().players[3].hp, 4);
    assert_eq!(r_nul.state().zones.zone_of(fa_n), Zone::DiscardPile);
}

#[test]
fn t1_tricks_07_pindian_secret_selection_strict_rank_comparison_tie_loss_and_no_discard_timing() {
    // Branch A: Initiator wins (K(13) > A(1)), secret selection leaks nothing to target or observer,
    // and cards move with MoveReason::Pindian (never MoveReason::Discard).
    let mut r = ScenarioBuilder::new(2417)
        .seat_dead(Seat(6))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::exact(CardKind::Jink, Suit::Heart, Rank::KING),
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
            ],
        )
        .seat_hand(
            Seat(2),
            &[
                CardSpec::exact(CardKind::Duel, Suit::Spade, Rank::ACE),
                CardSpec::with_suit(CardKind::Slash, Suit::Club),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();

    let _ = r.expect_prompt(Seat(0));
    // Precondition checks
    assert!(!can_pindian(r.state(), Seat(0), Seat(0)));
    assert!(!can_pindian(r.state(), Seat(0), Seat(5))); // Seat(5) has 0 hand cards
    assert!(!can_pindian(r.state(), Seat(0), Seat(6))); // Seat(6) is dead
    assert!(can_pindian(r.state(), Seat(0), Seat(2)));
    assert!(!push_pindian(r.state_mut(), Seat(0), Seat(5)));

    let heart_k = r.state().zones.hand(Seat(0))[0];
    let spade_a = r.state().zones.hand(Seat(2))[0];

    r.state_mut().pending = Default::default();
    let _ = r.take_events();
    assert!(push_pindian(r.state_mut(), Seat(0), Seat(2)));

    // Step 1: Initiator secretly selects 1 hand card (allow_pass = false)
    let p_init = r.expect_prompt(Seat(0));
    match &p_init.kind {
        PromptKind::SelectCards {
            min_count,
            max_count,
            allow_pass,
            reason,
            ..
        } => {
            assert_eq!((*min_count, *max_count), (1, 1));
            assert!(!*allow_pass);
            assert_eq!(*reason, SelectCardsReason::Pindian);
        }
        other => panic!("expected SelectCards(Pindian) for initiator, got {other:?}"),
    }
    assert!(r.apply(Action::Pass).is_err());
    r.apply(Action::ConfirmCards {
        cards: vec![heart_k],
    })
    .unwrap();

    // Step 2: Target selects 1 hand card -> MUST NOT see initiator's chosen card anywhere!
    let p_tgt = r.expect_prompt(Seat(2));
    let view2 = project_view(r.state(), ViewerScope::Seat(Seat(2)));
    let view_obs = project_view(r.state(), ViewerScope::PublicObserver);
    assert!(
        view2.processing_zone.is_empty(),
        "initiator's Pindian card must NOT leak into ProcessingZone before target picks"
    );
    assert!(view_obs.processing_zone.is_empty());
    assert_eq!(view2.seats[0].hand_count, 2);
    assert_eq!(r.state().zones.zone_of(heart_k), Zone::Hand(Seat(0)));
    assert!(r.events().is_empty());
    match &p_tgt.kind {
        PromptKind::SelectCards {
            allow_pass,
            selectable_cards,
            reason,
            ..
        } => {
            assert!(!*allow_pass);
            assert_eq!(*reason, SelectCardsReason::Pindian);
            assert!(!selectable_cards.contains(&heart_k));
        }
        other => panic!("expected SelectCards(Pindian) for target, got {other:?}"),
    }
    r.apply(Action::ConfirmCards {
        cards: vec![spade_a],
    })
    .unwrap();

    let back = r.expect_prompt(Seat(0));
    assert!(matches!(back.kind, PromptKind::PlayPhase { .. }));
    assert_eq!(
        r.state().last_pindian_result,
        Some(PindianOutcome {
            initiator: Seat(0),
            target: Seat(2),
            initiator_card: heart_k,
            initiator_rank: Rank::KING,
            target_card: spade_a,
            target_rank: Rank::ACE,
            initiator_won: true,
        })
    );
    assert_eq!(r.state().zones.zone_of(heart_k), Zone::DiscardPile);
    assert_eq!(r.state().zones.zone_of(spade_a), Zone::DiscardPile);

    // Verify PindianResult event emitted, LostHand moves happened with MoveReason::Pindian,
    // and EXPLICIT NEGATIVE ASSERTION that MoveReason::Discard NEVER fired!
    assert!(r.events().iter().any(|e| matches!(
        e,
        GameEvent::PindianResult {
            initiator: Seat(0),
            target: Seat(2),
            initiator_card,
            initiator_rank: Rank::KING,
            target_card,
            target_rank: Rank::ACE,
            initiator_won: true,
        } if *initiator_card == heart_k && *target_card == spade_a
    )));
    assert!(r.events().iter().any(|e| matches!(
        e,
        GameEvent::CardsMoved {
            cards,
            from: Zone::Hand(Seat(0)),
            to: Zone::ProcessingZone,
            reason: MoveReason::Pindian,
        } if cards == &[heart_k]
    )));
    assert!(r.events().iter().any(|e| matches!(
        e,
        GameEvent::CardsMoved {
            cards,
            from: Zone::Hand(Seat(2)),
            to: Zone::ProcessingZone,
            reason: MoveReason::Pindian,
        } if cards == &[spade_a]
    )));
    assert!(
        !r.events().iter().any(|e| matches!(
            e,
            GameEvent::CardsMoved {
                reason: MoveReason::Discard,
                ..
            }
        )),
        "Pindian MUST NOT trigger MoveReason::Discard"
    );

    // Branch B: Tie (same rank 7 vs 7) -> initiator LOSES! Also verify BeforeCardsMove timing fires.
    let mut r_tie = ScenarioBuilder::new(2418)
        .seat_hand(
            Seat(0),
            &[CardSpec::exact(CardKind::Slash, Suit::Spade, Rank::SEVEN)],
        )
        .seat_hand(
            Seat(2),
            &[CardSpec::exact(CardKind::Slash, Suit::Club, Rank::SEVEN)],
        )
        .seat_extra_skill(Seat(4), SkillId::HookInterceptBeforeMove)
        .start_at(Seat(0), Phase::Play)
        .build();

    let _ = r_tie.expect_prompt(Seat(0));
    let s7 = r_tie.state().zones.hand(Seat(0))[0];
    let c7 = r_tie.state().zones.hand(Seat(2))[0];
    r_tie.state_mut().pending = Default::default();
    let _ = r_tie.take_events();
    assert!(push_pindian(r_tie.state_mut(), Seat(0), Seat(2)));
    r_tie.act(Seat(0), Action::ConfirmCards { cards: vec![s7] });
    r_tie.act(Seat(2), Action::ConfirmCards { cards: vec![c7] });
    let _ = r_tie.expect_prompt(Seat(0));

    let tie_res = r_tie.state().last_pindian_result.expect("pindian result");
    assert!(!tie_res.initiator_won, "tie must count as initiator loss");
    assert_eq!(tie_res.initiator_rank, Rank::SEVEN);
    assert_eq!(tie_res.target_rank, Rank::SEVEN);
    assert!(r_tie.events().iter().any(|e| matches!(
        e,
        GameEvent::SkillTriggered {
            seat: Seat(4),
            skill_id: SkillId::HookInterceptBeforeMove,
            timing: Timing::BeforeCardsMove,
        }
    )));
    assert!(
        !r_tie.events().iter().any(|e| matches!(
            e,
            GameEvent::CardsMoved {
                reason: MoveReason::Discard,
                ..
            }
        )),
        "Pindian MUST NOT trigger MoveReason::Discard"
    );

    // Branch C: Strictly lower rank (A(1) < 2(2)) -> initiator loses.
    let mut r_lose = ScenarioBuilder::new(2419)
        .seat_hand(
            Seat(0),
            &[CardSpec::exact(CardKind::Duel, Suit::Spade, Rank::ACE)],
        )
        .seat_hand(
            Seat(2),
            &[CardSpec::exact(CardKind::Slash, Suit::Club, Rank::TWO)],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let _ = r_lose.expect_prompt(Seat(0));
    let a1 = r_lose.state().zones.hand(Seat(0))[0];
    let c2 = r_lose.state().zones.hand(Seat(2))[0];
    r_lose.state_mut().pending = Default::default();
    assert!(push_pindian(r_lose.state_mut(), Seat(0), Seat(2)));
    r_lose.act(Seat(0), Action::ConfirmCards { cards: vec![a1] });
    r_lose.act(Seat(2), Action::ConfirmCards { cards: vec![c2] });
    let _ = r_lose.expect_prompt(Seat(0));
    let lose_res = r_lose.state().last_pindian_result.expect("pindian result");
    assert!(!lose_res.initiator_won);
    assert_eq!(r_lose.state().zones.zone_of(a1), Zone::DiscardPile);
    assert_eq!(r_lose.state().zones.zone_of(c2), Zone::DiscardPile);
}

#[test]
fn t1_tricks_08_duel_active_turn_self_death_flushes_processing_zone_and_rewards_killer() {
    // Seat(1) (Rebel, 1 HP) uses Duel on Seat(2) (Loyalist) who responds Slash; Seat(1) passes,
    // dies during own turn -> Duel card is reliably flushed from ProcessingZone to DiscardPile
    // via LIFO cascade cleanup, Seat(2) draws 3 cards (Rebel kill reward), and turn advances to Seat(2)!
    let mut r = ScenarioBuilder::new(2420)
        .seat_role(Seat(1), sgs_core::Role::Rebel)
        .seat_role(Seat(2), sgs_core::Role::Loyalist)
        .seat_hp(Seat(1), 1, 4)
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Duel)])
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(1), Phase::Play)
        .build();

    let duel = r.state().zones.hand(Seat(1))[0];
    let slash2 = r.state().zones.hand(Seat(2))[0];

    r.act(Seat(1), use_card(duel, vec![Seat(2)]));
    pass_nullify_for(&mut r, CardKind::Duel);
    r.act(Seat(2), respond_card(slash2));
    r.act(Seat(1), Action::Pass);

    // Dying rescue window: all 8 alive seats pass -> Seat(1) dies!
    let _ = r.pass_until(|p| matches!(p.kind, PromptKind::PlayPhase { .. }));

    assert!(!r.state().players[1].alive);
    assert_eq!(r.state().zones.zone_of(duel), Zone::DiscardPile);
    assert_eq!(r.state().zones.zone_of(slash2), Zone::DiscardPile);
    assert!(r.state().zones.processing_zone.is_empty());
    // Seat(2) drew 3 (kill Rebel reward) + 2 (Phase::Draw of Seat(2)'s turn) = 5 cards!
    assert_eq!(r.state().zones.hand(Seat(2)).len(), 5);
    assert_eq!(r.state().active_turn_seat, Seat(2));
    assert!(r.events().iter().any(|e| matches!(
        e,
        GameEvent::CascadeCleanupExecuted { frame_label } if frame_label == "single_trick"
    )));
}
