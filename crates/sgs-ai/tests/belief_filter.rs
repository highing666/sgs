use sgs_ai::{
    AiPreset, AiSeat, BeliefState, BeliefUpdater, EvalWeights, NoopBeliefUpdater,
    PublicBoardShadow, ROLE_PERM_COUNT, ROLE_PERMS, SearchBudget, role_prior_multipliers,
    sample_uniform_roles,
};
use sgs_core::{
    Action, CardId, CardKind, CardSpec, DamageElement, EquipSlot, GameRng, GeneralId, MatchConfig,
    MoveReason, Phase, PromptKind, Rank, RecordingSink, RespondReason, Role, SEAT_COUNT,
    ScenarioBuilder, Seat, SkillId, SpecialPileKind, StepOutcome, Suit, Timing, ViewEvent,
    ViewerScope, Zone, apply_action, limited_skill_bit, project_events, project_view,
    step_until_decision,
};

#[test]
fn role_perms_are_105_exact_unique_legal_multisets() {
    assert_eq!(ROLE_PERM_COUNT, 105);
    assert_eq!(ROLE_PERMS.len(), 105);

    let mut seen = std::collections::HashSet::new();
    for perm in ROLE_PERMS {
        assert!(seen.insert(perm), "duplicate role permutation: {perm:?}");
        let mut loy = 0usize;
        let mut reb = 0usize;
        let mut ren = 0usize;
        for role in perm {
            match role {
                Role::Loyalist => loy += 1,
                Role::Rebel => reb += 1,
                Role::Renegade => ren += 1,
                Role::Lord => panic!("non-Lord permutation must never contain Role::Lord"),
            }
        }
        assert_eq!((loy, reb, ren), (2, 4, 1));
    }
}

#[test]
fn priors_clamp_strictly_within_0_7_to_1_5_and_player_died_tightens_quotas() {
    let generals = [
        GeneralId(0),  // Seat 0 Lord: jie_caocao
        GeneralId(10), // Seat 1 (dist 1): jie_zhangfei (strong Rebel near Lord)
        GeneralId(2),  // Seat 2: jie_guojia (Wei Loyalist affinity)
        GeneralId(17), // Seat 3: jie_sunquan
        GeneralId(24), // Seat 4: lusu
        GeneralId(26), // Seat 5: huatuo
        GeneralId(11), // Seat 6: jie_zhaoyun
        GeneralId(19), // Seat 7 (dist 1): jie_huanggai
    ];
    let max_hps = [5, 4, 3, 4, 3, 3, 4, 4];

    // Verify per-seat raw prior multipliers respect [0.7, 1.5].
    let weights = EvalWeights::default();
    for s in 1..SEAT_COUNT {
        let m = role_prior_multipliers(
            Seat(s),
            generals[usize::from(s)],
            Some(generals[0]),
            weights.prior_clamp_min,
            weights.prior_clamp_max,
        );
        for v in m {
            assert!(
                (0.70 - 1e-6..=1.50 + 1e-6).contains(&v),
                "prior multiplier out of [0.7, 1.5]: {v}"
            );
        }
    }

    let mut ai = AiSeat::new(Seat(1), AiPreset::Standard);
    // Before GeneralsRevealed: exact uniform marginals for Seat(1) knowing it is Rebel (2 Loy, 3 Reb, 1 Ren left).
    let pre = ai.role_marginals(Role::Rebel);
    assert!((pre[0][0] - 1.0).abs() < 1e-12);
    assert!((pre[1][2] - 1.0).abs() < 1e-12);
    assert!((pre[2][1] - 2.0 / 6.0).abs() < 1e-12);
    assert!((pre[2][2] - 3.0 / 6.0).abs() < 1e-12);
    assert!((pre[2][3] - 1.0 / 6.0).abs() < 1e-12);

    // Reveal generals -> prior shifts away from exact uniform, while keeping my_role mask only on read!
    ai.observe(&ViewEvent::GeneralsRevealed { generals, max_hps });
    let as_rebel = ai.role_marginals(Role::Rebel);
    let as_loyalist = ai.role_marginals(Role::Loyalist);
    assert!((as_rebel[1][2] - 1.0).abs() < 1e-12);
    assert!((as_loyalist[1][1] - 1.0).abs() < 1e-12);
    for (s, row) in as_rebel.iter().enumerate() {
        let sum: f64 = row.iter().sum();
        assert!(
            (sum - 1.0).abs() < 1e-9,
            "marginals must sum to 1 for seat {s}"
        );
    }
    // Wei Guo Jia (Seat 2) with Lord Cao Cao should have higher Loyalist marginal than uniform 2/6!
    assert!(
        as_rebel[2][1] > 2.0 / 6.0,
        "Wei Guo Jia under Lord Cao Cao should get positive Loyalist prior, got {}",
        as_rebel[2][1]
    );

    // Hard deduction: 4 Rebels die -> ALL surviving unknown seats must have EXACT 0.0 Rebel probability!
    let mut lord_ai = AiSeat::new(Seat::LORD, AiPreset::Standard);
    lord_ai.observe(&ViewEvent::GeneralsRevealed { generals, max_hps });
    for dead_rebel in [Seat(1), Seat(3), Seat(4), Seat(7)] {
        lord_ai.observe(&ViewEvent::PlayerDied {
            seat: dead_rebel,
            killer: Some(Seat::LORD),
            role: Role::Rebel,
        });
    }
    let after = lord_ai.role_marginals(Role::Lord);
    for dead_rebel in [Seat(1), Seat(3), Seat(4), Seat(7)] {
        assert!((after[dead_rebel.index()][2] - 1.0).abs() < 1e-12);
    }
    for survivor in [Seat(2), Seat(5), Seat(6)] {
        assert_eq!(
            after[survivor.index()][2],
            0.0,
            "with 4 Rebels dead, surviving seat {survivor:?} must have exact 0.0 Rebel probability"
        );
        let loy_plus_ren = after[survivor.index()][1] + after[survivor.index()][3];
        assert!((loy_plus_ren - 1.0).abs() < 1e-9);
    }

    // Sampling roles respects dead roles, my_role, and exact 8-player role quotas!
    let mut rng = GameRng::from_u64_seed(42);
    for _ in 0..32 {
        let sampled = lord_ai.sample_roles(Role::Lord, &mut rng);
        assert_eq!(sampled[0], Role::Lord);
        for dead_rebel in [Seat(1), Seat(3), Seat(4), Seat(7)] {
            assert_eq!(sampled[dead_rebel.index()], Role::Rebel);
        }
        let mut counts = [0usize; 4];
        for r in sampled {
            counts[match r {
                Role::Lord => 0,
                Role::Loyalist => 1,
                Role::Rebel => 2,
                Role::Renegade => 3,
            }] += 1;
        }
        assert_eq!(counts, [1, 2, 4, 1]);
    }

    // Uniform sampler helper for NoBeliefSearch also obeys quotas + revealed roles.
    let mut revealed = [None; 8];
    revealed[0] = Some(Role::Lord);
    revealed[1] = Some(Role::Rebel);
    let uniform = sample_uniform_roles(Seat(2), Role::Loyalist, revealed, &mut rng);
    assert_eq!(uniform[0], Role::Lord);
    assert_eq!(uniform[1], Role::Rebel);
    assert_eq!(uniform[2], Role::Loyalist);
}

#[test]
fn inverse_planning_couples_non_lord_attacks_and_converges_on_death() {
    let mut ai = AiSeat::new(Seat::LORD, AiPreset::Standard);
    // Give every seat 4 cards in hand so board state is realistic.
    for s in 0..SEAT_COUNT {
        ai.observe(&ViewEvent::CardsMoved {
            card_count: 4,
            cards: None,
            from: Zone::DrawPile,
            to: Zone::Hand(Seat(s)),
            reason: MoveReason::Draw,
        });
    }

    let baseline = ai.role_marginals(Role::Lord);
    // Seat(3) aggressively Slashes and Duels Seat(5) (neither is Lord!).
    ai.observe(&ViewEvent::CardUsed {
        seat: Seat(3),
        kind: CardKind::Slash,
        cards: vec![CardId(0)],
        targets: vec![Seat(5)],
    });
    ai.observe(&ViewEvent::CardUsed {
        seat: Seat(3),
        kind: CardKind::Duel,
        cards: vec![CardId(1)],
        targets: vec![Seat(5)],
    });

    // Now Seat(5) dies and reveals Role::Rebel -> Seat(3) must immediately converge toward Loyalist/Renegade!
    let mut ai_rebel_dead = AiSeat::new(Seat::LORD, AiPreset::Standard);
    let mut ai_loyalist_dead = AiSeat::new(Seat::LORD, AiPreset::Standard);
    let mut history = Vec::new();
    for s in 0..SEAT_COUNT {
        history.push(ViewEvent::CardsMoved {
            card_count: 4,
            cards: None,
            from: Zone::DrawPile,
            to: Zone::Hand(Seat(s)),
            reason: MoveReason::Draw,
        });
    }
    history.push(ViewEvent::CardUsed {
        seat: Seat(3),
        kind: CardKind::Slash,
        cards: vec![CardId(0)],
        targets: vec![Seat(5)],
    });
    history.push(ViewEvent::CardUsed {
        seat: Seat(3),
        kind: CardKind::Duel,
        cards: vec![CardId(1)],
        targets: vec![Seat(5)],
    });

    ai_rebel_dead.rebuild_from_history(&history);
    ai_rebel_dead.observe(&ViewEvent::PlayerDied {
        seat: Seat(5),
        killer: Some(Seat(3)),
        role: Role::Rebel,
    });
    let m_after_rebel_dead = ai_rebel_dead.role_marginals(Role::Lord);
    // Compare Seat(3)'s Loyalist probability against an uninvolved surviving seat Seat(2).
    assert!(
        m_after_rebel_dead[3][1] > m_after_rebel_dead[2][1] + 0.10,
        "when Seat(3) attacked Seat(5) and Seat(5) died Rebel, Seat(3) Loyalist prob ({:.3}) must exceed neutral Seat(2) ({:.3})",
        m_after_rebel_dead[3][1],
        m_after_rebel_dead[2][1]
    );
    assert!(
        m_after_rebel_dead[3][2] < m_after_rebel_dead[2][2] - 0.10,
        "Seat(3) Rebel prob ({:.3}) must drop below neutral Seat(2) ({:.3})",
        m_after_rebel_dead[3][2],
        m_after_rebel_dead[2][2]
    );

    // Symmetric check: if Seat(5) dies revealing Loyalist, Seat(3) must converge strongly toward Rebel!
    ai_loyalist_dead.rebuild_from_history(&history);
    ai_loyalist_dead.observe(&ViewEvent::PlayerDied {
        seat: Seat(5),
        killer: Some(Seat(3)),
        role: Role::Loyalist,
    });
    let m_after_loy_dead = ai_loyalist_dead.role_marginals(Role::Lord);
    assert!(
        m_after_loy_dead[3][2] > m_after_loy_dead[2][2] + 0.10,
        "when Seat(3) attacked Seat(5) and Seat(5) died Loyalist, Seat(3) Rebel prob ({:.3}) must exceed neutral Seat(2) ({:.3})",
        m_after_loy_dead[3][2],
        m_after_loy_dead[2][2]
    );
    assert!(baseline[3][2] > 0.0);
}

#[test]
fn inverse_planning_clamps_single_event_and_handles_pass_with_zero_vs_nonzero_hand() {
    // 1. Single attack on Lord raises Rebel probability, but anti-deception epsilon + max_log_likelihood_step
    //    MUST prevent single-event lock-in (> 0.95)!
    let mut ai = AiSeat::new(Seat::LORD, AiPreset::Standard);
    let before = ai.role_marginals(Role::Lord);
    ai.observe(&ViewEvent::CardUsed {
        seat: Seat(1),
        kind: CardKind::Slash,
        cards: vec![CardId(0)],
        targets: vec![Seat::LORD],
    });
    let after_one = ai.role_marginals(Role::Lord);
    assert!(
        after_one[1][2] > before[1][2] + 0.05,
        "attacking Lord must raise Rebel probability (before={:.3}, after={:.3})",
        before[1][2],
        after_one[1][2]
    );
    assert!(
        after_one[1][2] < 0.92 && after_one[1][1] > 0.04,
        "single-event anti-deception floor + LL clamp must prevent lock-in (reb={:.3}, loy={:.3})",
        after_one[1][2],
        after_one[1][1]
    );

    // 2. ResponsePassed on dying Lord with hand_count == 0 -> ZERO false blame (bit-exact unchanged)!
    let mut ai_empty = AiSeat::new(Seat::LORD, AiPreset::Standard);
    // Damage Lord down to 0 HP (dying) while Seat(2) has 0 cards in hand.
    ai_empty.observe(&ViewEvent::DamageDealt {
        source: Some(Seat(1)),
        target: Seat::LORD,
        amount: 5,
        element: DamageElement::Normal,
    });
    let pre_pass_empty = ai_empty.role_marginals(Role::Lord);
    ai_empty.observe(&ViewEvent::ResponsePassed {
        seat: Seat(2),
        reason: RespondReason::Dying,
        target_seat: Some(Seat::LORD),
        trick_kind: None,
    });
    let post_pass_empty = ai_empty.role_marginals(Role::Lord);
    assert_eq!(
        pre_pass_empty, post_pass_empty,
        "passing dying Peach with hand_count == 0 must emit exact zero false blame"
    );

    // 3. ResponsePassed on dying Lord with 6 cards in hand -> penalizes Loyalist & raises Rebel!
    let mut ai_full = AiSeat::new(Seat::LORD, AiPreset::Standard);
    ai_full.observe(&ViewEvent::CardsMoved {
        card_count: 6,
        cards: None,
        from: Zone::DrawPile,
        to: Zone::Hand(Seat(2)),
        reason: MoveReason::Draw,
    });
    ai_full.observe(&ViewEvent::DamageDealt {
        source: Some(Seat(1)),
        target: Seat::LORD,
        amount: 5,
        element: DamageElement::Normal,
    });
    let pre_pass_full = ai_full.role_marginals(Role::Lord);
    ai_full.observe(&ViewEvent::ResponsePassed {
        seat: Seat(2),
        reason: RespondReason::Dying,
        target_seat: Some(Seat::LORD),
        trick_kind: None,
    });
    let post_pass_full = ai_full.role_marginals(Role::Lord);
    assert!(
        post_pass_full[2][2] > pre_pass_full[2][2] + 0.03,
        "refusing dying Peach for Lord with 6 cards must raise Rebel prob (pre={:.3}, post={:.3})",
        pre_pass_full[2][2],
        post_pass_full[2][2]
    );
    assert!(
        post_pass_full[2][1] < pre_pass_full[2][1] - 0.02,
        "refusing dying Peach for Lord with 6 cards must lower Loyalist prob (pre={:.3}, post={:.3})",
        pre_pass_full[2][1],
        post_pass_full[2][1]
    );

    // 4. ResponsePassed on Songwei (Lord Skill requiring no cards in hand) still penalizes Loyalist even at 0 hand!
    let mut ai_sw = AiSeat::new(Seat::LORD, AiPreset::Standard);
    let pre_sw = ai_sw.role_marginals(Role::Lord);
    ai_sw.observe(&ViewEvent::ResponsePassed {
        seat: Seat(2),
        reason: RespondReason::Songwei,
        target_seat: Some(Seat::LORD),
        trick_kind: None,
    });
    let post_sw = ai_sw.role_marginals(Role::Lord);
    assert!(
        post_sw[2][1] < pre_sw[2][1] - 0.03,
        "refusing Songwei Lord Skill must lower Loyalist prob (pre={:.3}, post={:.3})",
        pre_sw[2][1],
        post_sw[2][1]
    );
}

#[test]
fn inverse_planning_covers_key_targeted_support_skills_and_retrial() {
    // 1. Rende: Seat(2) gives 2 cards to Lord -> Loyalist rises!
    let mut ai = AiSeat::new(Seat::LORD, AiPreset::Standard);
    ai.observe(&ViewEvent::CardsMoved {
        card_count: 4,
        cards: None,
        from: Zone::DrawPile,
        to: Zone::Hand(Seat(2)),
        reason: MoveReason::Draw,
    });
    let pre = ai.role_marginals(Role::Lord);
    ai.observe(&ViewEvent::SkillTriggered {
        seat: Seat(2),
        skill_id: SkillId::Rende,
        timing: Timing::PhasePlayStart,
    });
    ai.observe(&ViewEvent::CardsMoved {
        card_count: 2,
        cards: None,
        from: Zone::Hand(Seat(2)),
        to: Zone::Hand(Seat::LORD),
        reason: MoveReason::Obtain,
    });
    let post = ai.role_marginals(Role::Lord);
    assert!(
        post[2][1] > pre[2][1] + 0.08,
        "Rende cards to Lord must raise Loyalist prob (pre={:.3}, post={:.3})",
        pre[2][1],
        post[2][1]
    );

    // 2. Retrial: Seat(2) retrials Lord's Indulgence from Spade to Heart -> Loyalist rises!
    let mut ai_ret = AiSeat::new(Seat::LORD, AiPreset::Standard);
    let pre_ret = ai_ret.role_marginals(Role::Lord);
    ai_ret.observe(&ViewEvent::NullifyResolved {
        trick_kind: CardKind::Indulgence,
        target_seat: Some(Seat::LORD),
        depth: 0,
        was_nullified: false,
    });
    ai_ret.observe(&ViewEvent::JudgeStarted {
        seat: Seat::LORD,
        card_id: CardId(0),
        suit: Suit::Spade,
        rank: Rank::SEVEN,
    });
    ai_ret.observe(&ViewEvent::JudgeRetried {
        judge_seat: Seat::LORD,
        retrier: Seat(2),
        old_card: CardId(0),
        new_card: CardId(1),
        new_suit: Suit::Heart,
        new_rank: Rank::KING,
    });
    let post_ret = ai_ret.role_marginals(Role::Lord);
    assert!(
        post_ret[2][1] > pre_ret[2][1] + 0.08,
        "Retrialing Lord's Indulgence to Heart must raise Loyalist prob (pre={:.3}, post={:.3})",
        pre_ret[2][1],
        post_ret[2][1]
    );

    // 3. Lijian: Seat(4) forces Seat(2) to Duel Lord -> Seat(4) Rebel rises, Seat(2) NOT falsely blamed!
    let mut ai_lj = AiSeat::new(Seat::LORD, AiPreset::Standard);
    let pre_lj = ai_lj.role_marginals(Role::Lord);
    ai_lj.observe(&ViewEvent::SkillTriggered {
        seat: Seat(4),
        skill_id: SkillId::Lijian,
        timing: Timing::PhasePlayStart,
    });
    ai_lj.observe(&ViewEvent::CardUsed {
        seat: Seat(2),
        kind: CardKind::Duel,
        cards: vec![],
        targets: vec![Seat::LORD],
    });
    let post_lj = ai_lj.role_marginals(Role::Lord);
    assert!(
        post_lj[4][2] > pre_lj[4][2] + 0.04,
        "Lijian targeting Lord must raise Diao Chan's Rebel prob (pre={:.3}, post={:.3})",
        pre_lj[4][2],
        post_lj[4][2]
    );
    assert!(
        post_lj[2][2] <= pre_lj[2][2] + 0.02,
        "Lijian-forced Duel user Seat(2) must not be falsely blamed as Rebel (pre={:.3}, post={:.3})",
        pre_lj[2][2],
        post_lj[2][2]
    );

    // 4. Fangzhu: Seat(1) flips face-up Lord -> Rebel rises!
    let mut ai_fz = AiSeat::new(Seat::LORD, AiPreset::Standard);
    let pre_fz = ai_fz.role_marginals(Role::Lord);
    ai_fz.observe(&ViewEvent::SkillTriggered {
        seat: Seat(1),
        skill_id: SkillId::Fangzhu,
        timing: Timing::Damaged,
    });
    ai_fz.observe(&ViewEvent::PlayerTurnedOverChanged {
        seat: Seat::LORD,
        turned_over: true,
    });
    let post_fz = ai_fz.role_marginals(Role::Lord);
    assert!(
        post_fz[1][2] > pre_fz[1][2] + 0.06,
        "Fangzhu flipping face-up Lord must raise Rebel prob (pre={:.3}, post={:.3})",
        pre_fz[1][2],
        post_fz[1][2]
    );

    // 5. Dimeng: Seat(4) swaps 0-card Lord with 5-card Seat(3) -> Seat(4) Loyalist rises!
    let mut ai_dm = AiSeat::new(Seat::LORD, AiPreset::Standard);
    ai_dm.observe(&ViewEvent::CardsMoved {
        card_count: 5,
        cards: None,
        from: Zone::DrawPile,
        to: Zone::Hand(Seat(3)),
        reason: MoveReason::Draw,
    });
    let pre_dm = ai_dm.role_marginals(Role::Lord);
    ai_dm.observe(&ViewEvent::SkillTriggered {
        seat: Seat(4),
        skill_id: SkillId::Dimeng,
        timing: Timing::PhasePlayStart,
    });
    ai_dm.observe(&ViewEvent::CardsMoved {
        card_count: 5,
        cards: None,
        from: Zone::Hand(Seat(3)),
        to: Zone::Hand(Seat::LORD),
        reason: MoveReason::Rule,
    });
    let post_dm = ai_dm.role_marginals(Role::Lord);
    assert!(
        post_dm[4][1] > pre_dm[4][1] + 0.08,
        "Dimeng feeding 5 cards to 0-card Lord must raise Lu Su's Loyalist prob (pre={:.3}, post={:.3})",
        pre_dm[4][1],
        post_dm[4][1]
    );

    // 6. Jieyin: Seat(2) heals wounded Lord -> Loyalist rises!
    let mut ai_jy = AiSeat::new(Seat::LORD, AiPreset::Standard);
    ai_jy.observe(&ViewEvent::DamageDealt {
        source: Some(Seat(1)),
        target: Seat::LORD,
        amount: 2,
        element: DamageElement::Normal,
    });
    let pre_jy = ai_jy.role_marginals(Role::Lord);
    ai_jy.observe(&ViewEvent::SkillTriggered {
        seat: Seat(2),
        skill_id: SkillId::Jieyin,
        timing: Timing::PhasePlayStart,
    });
    ai_jy.observe(&ViewEvent::HpRecovered {
        seat: Seat::LORD,
        amount: 1,
    });
    let post_jy = ai_jy.role_marginals(Role::Lord);
    assert!(
        post_jy[2][1] > pre_jy[2][1] + 0.05,
        "Jieyin healing wounded Lord must raise Loyalist prob (pre={:.3}, post={:.3})",
        pre_jy[2][1],
        post_jy[2][1]
    );

    // 7. Guose mode 1: Seat(2) removes Indulgence from Lord's JudgeZone -> Loyalist rises!
    let mut ai_gs = AiSeat::new(Seat::LORD, AiPreset::Standard);
    ai_gs.observe(&ViewEvent::CardUsed {
        seat: Seat(1),
        kind: CardKind::Indulgence,
        cards: vec![CardId(10)],
        targets: vec![Seat::LORD],
    });
    ai_gs.observe(&ViewEvent::CardsMoved {
        card_count: 1,
        cards: Some(vec![CardId(10)]),
        from: Zone::ProcessingZone,
        to: Zone::JudgeZone(Seat::LORD),
        reason: MoveReason::Use,
    });
    let pre_gs = ai_gs.role_marginals(Role::Lord);
    ai_gs.observe(&ViewEvent::SkillTriggered {
        seat: Seat(2),
        skill_id: SkillId::Guose,
        timing: Timing::PhasePlayStart,
    });
    ai_gs.observe(&ViewEvent::CardsMoved {
        card_count: 1,
        cards: Some(vec![CardId(10)]),
        from: Zone::JudgeZone(Seat::LORD),
        to: Zone::DiscardPile,
        reason: MoveReason::Discard,
    });
    let post_gs = ai_gs.role_marginals(Role::Lord);
    assert!(
        post_gs[2][1] > pre_gs[2][1] + 0.05,
        "Guose removing Lord's Indulgence must raise Loyalist prob (pre={:.3}, post={:.3})",
        pre_gs[2][1],
        post_gs[2][1]
    );

    // 8. Fankui: Seat(2) takes a card from Lord -> Rebel rises!
    let mut ai_fk = AiSeat::new(Seat::LORD, AiPreset::Standard);
    ai_fk.observe(&ViewEvent::CardsMoved {
        card_count: 3,
        cards: None,
        from: Zone::DrawPile,
        to: Zone::Hand(Seat::LORD),
        reason: MoveReason::Draw,
    });
    let pre_fk = ai_fk.role_marginals(Role::Lord);
    ai_fk.observe(&ViewEvent::SkillTriggered {
        seat: Seat(2),
        skill_id: SkillId::Fankui,
        timing: Timing::Damaged,
    });
    ai_fk.observe(&ViewEvent::CardsMoved {
        card_count: 1,
        cards: None,
        from: Zone::Hand(Seat::LORD),
        to: Zone::Hand(Seat(2)),
        reason: MoveReason::Obtain,
    });
    let post_fk = ai_fk.role_marginals(Role::Lord);
    assert!(
        post_fk[2][2] > pre_fk[2][2] + 0.02,
        "Fankui taking card from Lord must raise Rebel prob (pre={:.3}, post={:.3})",
        pre_fk[2][2],
        post_fk[2][2]
    );

    // 9. Qixi / Dismantlement JudgeZone disambiguation: dismantling Lord's Indulgence raises Loyalist,
    //    whereas dismantling Lord's Hand raises Rebel!
    let mut ai_qx = AiSeat::new(Seat::LORD, AiPreset::Standard);
    ai_qx.observe(&ViewEvent::CardUsed {
        seat: Seat(1),
        kind: CardKind::Indulgence,
        cards: vec![CardId(12)],
        targets: vec![Seat::LORD],
    });
    ai_qx.observe(&ViewEvent::CardsMoved {
        card_count: 1,
        cards: Some(vec![CardId(12)]),
        from: Zone::ProcessingZone,
        to: Zone::JudgeZone(Seat::LORD),
        reason: MoveReason::Use,
    });
    let pre_qx = ai_qx.role_marginals(Role::Lord);
    ai_qx.observe(&ViewEvent::SkillTriggered {
        seat: Seat(2),
        skill_id: SkillId::Qixi,
        timing: Timing::CardUsing,
    });
    ai_qx.observe(&ViewEvent::CardUsed {
        seat: Seat(2),
        kind: CardKind::Dismantlement,
        cards: vec![CardId(13)],
        targets: vec![Seat::LORD],
    });
    ai_qx.observe(&ViewEvent::CardsMoved {
        card_count: 1,
        cards: Some(vec![CardId(12)]),
        from: Zone::JudgeZone(Seat::LORD),
        to: Zone::DiscardPile,
        reason: MoveReason::Discard,
    });
    let post_qx = ai_qx.role_marginals(Role::Lord);
    assert!(
        post_qx[2][1] > pre_qx[2][1] + 0.05,
        "Qixi dismantling Lord's Indulgence must raise Loyalist prob (pre={:.3}, post={:.3})",
        pre_qx[2][1],
        post_qx[2][1]
    );
}

#[test]
fn public_board_shadow_tracks_all_public_zones_flags_and_keeps_public_belief_role_agnostic() {
    let mut lord_ai = AiSeat::new(Seat::LORD, AiPreset::Standard);
    let mut seat2_ai = AiSeat::new(Seat(2), AiPreset::Standard);

    let events = vec![
        ViewEvent::GeneralsRevealed {
            generals: [
                GeneralId(0),
                GeneralId(16), // Pang Tong (Niepan)
                GeneralId(22), // Jie Lu Xun (Qianxun)
                GeneralId(17),
                GeneralId(18),
                GeneralId(19),
                GeneralId(20),
                GeneralId(21),
            ],
            max_hps: [5, 3, 3, 4, 4, 4, 3, 3],
        },
        ViewEvent::CardsMoved {
            card_count: 1,
            cards: Some(vec![CardId(100)]),
            from: Zone::Hand(Seat(1)),
            to: Zone::EquipmentZone(Seat(1), EquipSlot::Armor),
            reason: MoveReason::Equip,
        },
        ViewEvent::CardsMoved {
            card_count: 2,
            cards: None,
            from: Zone::Hand(Seat(2)),
            to: Zone::SpecialPile(Seat(2), SpecialPileKind::Qianxun),
            reason: MoveReason::PutSpecial,
        },
        ViewEvent::PlayerChainedChanged {
            seat: Seat(1),
            chained: true,
        },
        ViewEvent::PlayerTurnedOverChanged {
            seat: Seat(2),
            turned_over: true,
        },
        ViewEvent::SkillTriggered {
            seat: Seat(1),
            skill_id: SkillId::Niepan,
            timing: Timing::Dying,
        },
        ViewEvent::CardUsed {
            seat: Seat(1),
            kind: CardKind::Slash,
            cards: vec![CardId(0)],
            targets: vec![Seat::LORD],
        },
    ];

    for ev in &events {
        lord_ai.observe(ev);
        seat2_ai.observe(ev);
    }

    // Pure public_belief MUST be bit-identical across all seats (my_role is NEVER baked in!).
    assert_eq!(lord_ai.public_belief(), seat2_ai.public_belief());

    // Verify all PublicBoardShadow fields.
    let s1 = lord_ai.board_shadow().seat(Seat(1));
    assert_eq!(s1.general, Some(GeneralId(16)));
    assert_eq!(s1.max_hp, 3);
    assert_eq!(s1.equip(EquipSlot::Armor), Some(CardId(100)));
    assert!(s1.chained);
    assert_ne!(
        s1.limited_used_mask & limited_skill_bit(SkillId::Niepan).unwrap(),
        0
    );

    let s2 = lord_ai.board_shadow().seat(Seat(2));
    assert_eq!(s2.special_pile_count(SpecialPileKind::Qianxun), 2);
    assert!(s2.turned_over);
}

#[test]
fn hand_neg_evidence_decays_regresses_on_draw_clamps_floor_and_resets_at_zero_hand() {
    let mut ai = AiSeat::new(Seat::LORD, AiPreset::Standard);
    let target = Seat(3);

    // Give target 2 cards in hand.
    ai.observe(&ViewEvent::CardsMoved {
        card_count: 2,
        cards: None,
        from: Zone::DrawPile,
        to: Zone::Hand(target),
        reason: MoveReason::Draw,
    });
    assert_eq!(ai.board_shadow().seat(target).hand_count, 2);
    assert_eq!(ai.hand_evidence().seats[target.index()].jink, 1.0);

    // 1. Missed Jink on Slash -> jink decays to 0.15; second miss clamps strictly at 0.05 floor!
    ai.observe(&ViewEvent::ResponsePassed {
        seat: target,
        reason: RespondReason::Slash,
        target_seat: Some(target),
        trick_kind: None,
    });
    assert!(
        (ai.hand_evidence().seats[target.index()].jink - 0.15).abs() < 1e-5,
        "expected jink = 0.15 after first miss, got {}",
        ai.hand_evidence().seats[target.index()].jink
    );
    ai.observe(&ViewEvent::ResponsePassed {
        seat: target,
        reason: RespondReason::Slash,
        target_seat: Some(target),
        trick_kind: None,
    });
    assert!(
        (ai.hand_evidence().seats[target.index()].jink - 0.05).abs() < 1e-5,
        "jink must clamp strictly to 0.05 floor, got {}",
        ai.hand_evidence().seats[target.index()].jink
    );

    // 2. Unknown draw linear regression: n=2, w_old=0.05, d=2 -> (2*0.05 + 2*1.0) / 4 = 0.525!
    ai.observe(&ViewEvent::CardsMoved {
        card_count: 2,
        cards: None,
        from: Zone::DrawPile,
        to: Zone::Hand(target),
        reason: MoveReason::Draw,
    });
    assert_eq!(ai.board_shadow().seat(target).hand_count, 4);
    assert!(
        (ai.hand_evidence().seats[target.index()].jink - 0.525).abs() < 1e-5,
        "expected linear draw regression w_new = 0.525, got {}",
        ai.hand_evidence().seats[target.index()].jink
    );

    // 3. Missed Peach (dying self), Nullification (Indulgence on self), empty Play phase,
    //    FireAttack color miss (Red), and low-rank Pindian loss (high_point).
    ai.observe(&ViewEvent::ResponsePassed {
        seat: target,
        reason: RespondReason::Dying,
        target_seat: Some(target),
        trick_kind: None,
    });
    assert!((ai.hand_evidence().seats[target.index()].peach - 0.05).abs() < 1e-5);

    ai.observe(&ViewEvent::ResponsePassed {
        seat: target,
        reason: RespondReason::Nullification,
        target_seat: Some(target),
        trick_kind: Some(CardKind::Indulgence),
    });
    assert!((ai.hand_evidence().seats[target.index()].nullify - 0.25).abs() < 1e-5);

    ai.observe(&ViewEvent::TurnStarted {
        seat: target,
        turn_count: 2,
    });
    ai.observe(&ViewEvent::PhaseStarted {
        seat: target,
        phase: Phase::Play,
    });
    ai.observe(&ViewEvent::PhaseEnded {
        seat: target,
        phase: Phase::Play,
    });
    assert!((ai.hand_evidence().seats[target.index()].offense - 0.40).abs() < 1e-5);

    // FireAttack: target attacks Seat(4) who shows Heart, then Play phase ends without damage -> red decays!
    ai.observe(&ViewEvent::PhaseStarted {
        seat: target,
        phase: Phase::Play,
    });
    ai.observe(&ViewEvent::CardUsed {
        seat: target,
        kind: CardKind::FireAttack,
        cards: vec![CardId(20)],
        targets: vec![Seat(4)],
    });
    ai.observe(&ViewEvent::CardShown {
        seat: Seat(4),
        card_id: CardId(21),
        suit: Suit::Heart,
        rank: Rank::FIVE,
    });
    ai.observe(&ViewEvent::PhaseEnded {
        seat: target,
        phase: Phase::Play,
    });
    assert!((ai.hand_evidence().seats[target.index()].red - 0.35).abs() < 1e-5);

    // Pindian loss with low rank (Rank 4 < 10) -> high_point decays!
    ai.observe(&ViewEvent::PindianResult {
        initiator: Seat(4),
        target,
        initiator_card: CardId(30),
        initiator_rank: Rank::KING,
        target_card: CardId(31),
        target_rank: Rank::FOUR,
        initiator_won: true,
    });
    assert!((ai.hand_evidence().seats[target.index()].high_point - 0.45).abs() < 1e-5);

    // 4. Hand count reaches 0 -> ALL 7 multipliers reset immediately to exact 1.0!
    let rem = ai.board_shadow().seat(target).hand_count as u16;
    ai.observe(&ViewEvent::CardsMoved {
        card_count: rem,
        cards: None,
        from: Zone::Hand(target),
        to: Zone::DiscardPile,
        reason: MoveReason::Discard,
    });
    assert_eq!(ai.board_shadow().seat(target).hand_count, 0);
    let ev = ai.hand_evidence().seats[target.index()];
    assert_eq!(ev, sgs_core::SeatHandEvidence::neutral());
}

#[test]
fn observe_and_rebuild_from_history_are_bit_identical_across_real_match_events() {
    let mut state = sgs_core::GameState::new_match(MatchConfig::standard_eight_player(), 4401);
    let mut incremental_seats: [AiSeat; 8] =
        std::array::from_fn(|s| AiSeat::new(Seat(s as u8), AiPreset::Standard));
    let mut seat_logs: [Vec<ViewEvent>; 8] = std::array::from_fn(|_| Vec::new());

    // Drive through Drafting + ~35 real game decisions using AiSeat::decide and emit-time ViewEvents.
    let mut decisions = 0usize;
    let mut last_views: [Option<sgs_core::PlayerView>; 8] = std::array::from_fn(|_| None);
    while decisions < 45 {
        let mut sink = RecordingSink::new();
        let outcome = step_until_decision(&mut state, &mut sink);
        for s in 0..8usize {
            let projected = project_events(&state, ViewerScope::Seat(Seat(s as u8)), sink.events());
            for ev in &projected {
                incremental_seats[s].observe(ev);
            }
            seat_logs[s].extend(projected);
        }
        let prompt = match outcome {
            StepOutcome::NeedDecision(p) => p,
            StepOutcome::Finished(_) => break,
        };
        let seat_idx = prompt.seat.index();
        let view = project_view(&state, ViewerScope::Seat(prompt.seat));
        let action = incremental_seats[seat_idx].decide(
            &view,
            None,
            SearchBudget::FixedSimulations(16),
            7000 + decisions as u64,
        );
        last_views[seat_idx] = Some(view);

        let mut act_sink = RecordingSink::new();
        apply_action(&mut state, action, &mut act_sink).expect("AI action must be legal");
        for s in 0..8usize {
            let projected =
                project_events(&state, ViewerScope::Seat(Seat(s as u8)), act_sink.events());
            for ev in &projected {
                incremental_seats[s].observe(ev);
            }
            seat_logs[s].extend(projected);
        }
        decisions += 1;
    }

    assert!(
        decisions >= 12,
        "expected real match progression beyond draft"
    );

    // Cold-start takeover rebuild for every seat must be 100% bit-identical to incremental observe!
    for s in 0..8usize {
        let seat = Seat(s as u8);
        let true_role = state.players[s].role;
        let mut rebuilt = AiSeat::new(seat, AiPreset::Standard);
        // Dirty rebuilt first to prove rebuild_from_history resets cleanly.
        rebuilt.observe(&ViewEvent::PlayerDied {
            seat: Seat(7),
            killer: Some(Seat(0)),
            role: Role::Rebel,
        });
        rebuilt.rebuild_from_history(&seat_logs[s]);

        assert_eq!(
            incremental_seats[s].observed_events(),
            rebuilt.observed_events(),
            "event_count mismatch on seat {s}"
        );
        assert_eq!(
            incremental_seats[s].board_shadow(),
            rebuilt.board_shadow(),
            "PublicBoardShadow mismatch on seat {s}"
        );
        assert_eq!(
            incremental_seats[s].role_marginals(true_role),
            rebuilt.role_marginals(true_role),
            "bit-exact role_marginals mismatch on seat {s}"
        );
        assert_eq!(
            incremental_seats[s].hand_evidence(),
            rebuilt.hand_evidence(),
            "bit-exact hand_evidence mismatch on seat {s}"
        );
        if let Some(view) = &last_views[s] {
            let inc_cands =
                incremental_seats[s].top_k_candidates(view, SearchBudget::FixedSimulations(16), 99);
            let reb_cands = rebuilt.top_k_candidates(view, SearchBudget::FixedSimulations(16), 99);
            assert_eq!(
                inc_cands, reb_cands,
                "candidate scores must be bit-identical between observe and rebuild_from_history"
            );
        }
    }
}

#[test]
fn custom_belief_updater_seam_and_eval_context_hostility_integration() {
    struct PinSeat1LoyalistUpdater {
        seen_events: usize,
    }

    impl BeliefUpdater for PinSeat1LoyalistUpdater {
        fn on_event(
            &mut self,
            _shadow: &PublicBoardShadow,
            _event: &ViewEvent,
            belief: &mut BeliefState,
            _weights: &EvalWeights,
        ) {
            self.seen_events += 1;
            for (pi, w) in belief.public_belief.iter_mut().enumerate() {
                *w = if ROLE_PERMS[pi][0] == Role::Loyalist {
                    1.0
                } else {
                    0.0
                };
            }
            let _ = belief.normalize();
        }

        fn reset(&mut self) {
            self.seen_events = 0;
        }
    }

    // 1. Custom BeliefUpdater plugs cleanly into AiSeat and drives EvalContext hostility!
    let mut custom_ai = AiSeat::with_belief_updater(
        Seat::LORD,
        AiPreset::Standard,
        Box::new(PinSeat1LoyalistUpdater { seen_events: 0 }),
    );
    custom_ai.observe(&ViewEvent::TurnStarted {
        seat: Seat::LORD,
        turn_count: 1,
    });
    let m = custom_ai.role_marginals(Role::Lord);
    assert!(
        (m[1][1] - 1.0).abs() < 1e-12,
        "custom updater pinned Seat(1) as Loyalist"
    );

    // 2. Lord holding Slash chooses between Seat(1) (pinned Loyalist) and Seat(7) (unknown/likely enemy)
    //    -> MUST target Seat(7) because EvalContext hostility consumes inferred Role marginals!
    let mut runner = ScenarioBuilder::new(4402)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel) // hidden from Lord!
        .seat_role(Seat(7), Role::Loyalist) // hidden from Lord!
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let prompt = runner.expect_prompt(Seat(0));
    assert!(matches!(prompt.kind, PromptKind::PlayPhase { .. }));
    let view = project_view(runner.state(), ViewerScope::Seat(Seat::LORD));

    let chosen = custom_ai.decide(&view, None, SearchBudget::FixedSimulations(16), 17);
    match chosen {
        Action::UseCard { targets, .. } => {
            assert_eq!(
                targets,
                vec![Seat(7)],
                "Lord must avoid Slashing Seat(1) pinned as Loyalist by BeliefUpdater"
            );
        }
        other => panic!("expected UseCard Slash on Seat(7), got {other:?}"),
    }

    // 3. NoopBeliefUpdater leaves uniform beliefs untouched across events.
    let mut noop_ai =
        AiSeat::with_belief_updater(Seat::LORD, AiPreset::Standard, Box::new(NoopBeliefUpdater));
    let before = noop_ai.role_marginals(Role::Lord);
    noop_ai.observe(&ViewEvent::CardUsed {
        seat: Seat(1),
        kind: CardKind::Slash,
        cards: vec![CardId(0)],
        targets: vec![Seat::LORD],
    });
    assert_eq!(before, noop_ai.role_marginals(Role::Lord));
}

#[test]
fn positive_nullification_and_counter_nullification_update_role_posteriors_with_chain_polarity() {
    let mut ai = AiSeat::new(Seat::LORD, AiPreset::Standard);
    // Start Lord's Judge phase with an Indulgence in JudgeZone moving into ProcessingZone.
    ai.observe(&ViewEvent::TurnStarted {
        seat: Seat::LORD,
        turn_count: 1,
    });
    ai.observe(&ViewEvent::CardUsed {
        seat: Seat(3),
        kind: CardKind::Indulgence,
        cards: vec![CardId(1)],
        targets: vec![Seat::LORD],
    });
    ai.observe(&ViewEvent::CardsMoved {
        card_count: 1,
        cards: Some(vec![CardId(1)]),
        from: Zone::Hand(Seat(3)),
        to: Zone::JudgeZone(Seat::LORD),
        reason: MoveReason::Use,
    });
    // Give seats cards so holding probabilities are non-zero.
    for s in 0..SEAT_COUNT {
        ai.observe(&ViewEvent::CardsMoved {
            card_count: 4,
            cards: None,
            from: Zone::DrawPile,
            to: Zone::Hand(Seat(s)),
            reason: MoveReason::Draw,
        });
    }

    ai.observe(&ViewEvent::PhaseStarted {
        seat: Seat::LORD,
        phase: Phase::Judge,
    });
    ai.observe(&ViewEvent::CardsMoved {
        card_count: 1,
        cards: Some(vec![CardId(1)]),
        from: Zone::JudgeZone(Seat::LORD),
        to: Zone::ProcessingZone,
        reason: MoveReason::Judge,
    });

    let before_first = ai.role_marginals(Role::Lord);
    let seat2_loy_before = before_first[2][1];
    let seat4_reb_before = before_first[4][2];

    // 1. Seat(2) uses Nullification to CANCEL Indulgence on Lord (currently_effective = true):
    //    helps Lord -> Seat(2) Loyalist probability MUST increase!
    ai.observe(&ViewEvent::CardUsed {
        seat: Seat(2),
        kind: CardKind::Nullification,
        cards: vec![CardId(10)],
        targets: vec![],
    });
    let after_first = ai.role_marginals(Role::Lord);
    assert!(
        after_first[2][1] > seat2_loy_before + 0.05,
        "positive Nullification saving Lord from Indulgence must raise Seat(2) Loyalist prob: before={seat2_loy_before:.4}, after={:.4}",
        after_first[2][1]
    );

    // 2. Now Indulgence is ALREADY nullified (currently_effective = false).
    //    Seat(5) passes counter-nullification: passing means letting Lord STAY saved!
    //    Seat(5) must NOT lose Loyalist probability (in fact Loyalist prob should increase or hold,
    //    and Lord passing on their own already-nullified Indulgence must NOT decay Lord's ev.nullify!).
    let seat5_loy_before_pass = after_first[5][1];
    let lord_nullify_before = ai.hand_evidence().seats[0].nullify;
    ai.observe(&ViewEvent::ResponsePassed {
        seat: Seat::LORD,
        reason: RespondReason::Nullification,
        target_seat: Some(Seat::LORD),
        trick_kind: Some(CardKind::Indulgence),
    });
    assert!(
        (ai.hand_evidence().seats[0].nullify - lord_nullify_before).abs() < 1e-6,
        "Lord passing counter-nullification on already-nullified Indulgence must NOT decay ev.nullify: before={lord_nullify_before}, after={}",
        ai.hand_evidence().seats[0].nullify
    );
    ai.observe(&ViewEvent::ResponsePassed {
        seat: Seat(5),
        reason: RespondReason::Nullification,
        target_seat: Some(Seat::LORD),
        trick_kind: Some(CardKind::Indulgence),
    });
    let after_counter_pass = ai.role_marginals(Role::Lord);
    assert!(
        after_counter_pass[5][1] >= seat5_loy_before_pass,
        "passing counter-nullification on already-nullified Lord Indulgence must NOT penalize Seat(5) Loyalist prob: before={seat5_loy_before_pass:.4}, after={:.4}",
        after_counter_pass[5][1]
    );

    // 3. Seat(4) plays counter-Nullification (currently_effective = false -> re-enables Indulgence on Lord!):
    //    harms Lord -> Seat(4) Rebel probability MUST increase!
    ai.observe(&ViewEvent::CardUsed {
        seat: Seat(4),
        kind: CardKind::Nullification,
        cards: vec![CardId(11)],
        targets: vec![],
    });
    let after_counter = ai.role_marginals(Role::Lord);
    assert!(
        after_counter[4][2] > seat4_reb_before + 0.05,
        "counter-Nullification re-enabling Indulgence on Lord must raise Seat(4) Rebel prob: before={seat4_reb_before:.4}, after={:.4}",
        after_counter[4][2]
    );
}

#[test]
fn positive_card_responded_for_hujia_and_jijiang_raises_loyalist_probability() {
    // 1. Hujia (Wei Lord Cao Cao requests Jink; Seat(2) responds with Jink)
    let mut ai_hujia = AiSeat::new(Seat::LORD, AiPreset::Standard);
    let before_hujia = ai_hujia.role_marginals(Role::Lord)[2][1];
    ai_hujia.observe(&ViewEvent::SkillTriggered {
        seat: Seat::LORD,
        skill_id: SkillId::Hujia,
        timing: Timing::CardUsing,
    });
    ai_hujia.observe(&ViewEvent::CardResponded {
        seat: Seat(2),
        kind: CardKind::Jink,
        cards: vec![CardId(20)],
    });
    let after_hujia = ai_hujia.role_marginals(Role::Lord)[2][1];
    assert!(
        after_hujia > before_hujia + 0.05,
        "responding Jink to Lord's Hujia must raise Seat(2) Loyalist prob: before={before_hujia:.4}, after={after_hujia:.4}"
    );

    // 2. Jijiang (Shu Lord Liu Bei requests Slash; Seat(3) responds with Slash)
    let mut ai_jijiang = AiSeat::new(Seat::LORD, AiPreset::Standard);
    let before_jijiang = ai_jijiang.role_marginals(Role::Lord)[3][1];
    ai_jijiang.observe(&ViewEvent::SkillTriggered {
        seat: Seat::LORD,
        skill_id: SkillId::Jijiang,
        timing: Timing::PhasePlayStart,
    });
    ai_jijiang.observe(&ViewEvent::CardResponded {
        seat: Seat(3),
        kind: CardKind::Slash,
        cards: vec![CardId(21)],
    });
    let after_jijiang = ai_jijiang.role_marginals(Role::Lord)[3][1];
    assert!(
        after_jijiang > before_jijiang + 0.04,
        "responding Slash to Lord's Jijiang must raise Seat(3) Loyalist prob: before={before_jijiang:.4}, after={after_jijiang:.4}"
    );
}

#[test]
fn snatch_on_lord_judge_zone_raises_loyalist_prob_while_hand_snatch_lowers_it() {
    // Case A: Seat(1) uses Snatch on Lord who has Indulgence in JudgeZone, and steals the JudgeZone card!
    let mut ai_help = AiSeat::new(Seat::LORD, AiPreset::Standard);
    ai_help.observe(&ViewEvent::CardsMoved {
        card_count: 1,
        cards: Some(vec![CardId(30)]),
        from: Zone::DrawPile,
        to: Zone::JudgeZone(Seat::LORD),
        reason: MoveReason::Use,
    });
    let before_help = ai_help.role_marginals(Role::Lord)[1][1];
    ai_help.observe(&ViewEvent::CardUsed {
        seat: Seat(1),
        kind: CardKind::Snatch,
        cards: vec![CardId(31)],
        targets: vec![Seat::LORD],
    });
    ai_help.observe(&ViewEvent::CardsMoved {
        card_count: 1,
        cards: Some(vec![CardId(30)]),
        from: Zone::JudgeZone(Seat::LORD),
        to: Zone::Hand(Seat(1)),
        reason: MoveReason::Rule,
    });
    let after_help = ai_help.role_marginals(Role::Lord)[1][1];
    assert!(
        after_help > before_help + 0.05,
        "Snatch removing Lord's JudgeZone delayed trick must raise Seat(1) Loyalist prob: before={before_help:.4}, after={after_help:.4}"
    );

    // Case B: Seat(1) uses Snatch on Lord who has Indulgence in JudgeZone, but steals from Lord's Hand instead!
    let mut ai_harm = AiSeat::new(Seat::LORD, AiPreset::Standard);
    ai_harm.observe(&ViewEvent::CardsMoved {
        card_count: 2,
        cards: None,
        from: Zone::DrawPile,
        to: Zone::Hand(Seat::LORD),
        reason: MoveReason::Draw,
    });
    ai_harm.observe(&ViewEvent::CardsMoved {
        card_count: 1,
        cards: Some(vec![CardId(30)]),
        from: Zone::DrawPile,
        to: Zone::JudgeZone(Seat::LORD),
        reason: MoveReason::Use,
    });
    let before_harm = ai_harm.role_marginals(Role::Lord)[1][1];
    ai_harm.observe(&ViewEvent::CardUsed {
        seat: Seat(1),
        kind: CardKind::Snatch,
        cards: vec![CardId(31)],
        targets: vec![Seat::LORD],
    });
    ai_harm.observe(&ViewEvent::CardsMoved {
        card_count: 1,
        cards: None,
        from: Zone::Hand(Seat::LORD),
        to: Zone::Hand(Seat(1)),
        reason: MoveReason::Rule,
    });
    let after_harm = ai_harm.role_marginals(Role::Lord)[1][1];
    assert!(
        after_harm < before_harm - 0.02,
        "Snatch stealing from Lord's Hand despite JudgeZone card must lower Seat(1) Loyalist prob: before={before_harm:.4}, after={after_harm:.4}"
    );
}

#[test]
fn loyalist_inverse_planning_in_phase_b_rewards_attacking_renegade() {
    // All 4 Rebels are dead (Seats 4, 5, 6, 7). Alive: Lord(0), unknown Seats 1, 2, 3 (2 Loyalists + 1 Renegade).
    // Now Seat(1) Slashes Seat(3), and Seat(3) dies and reveals Role::Renegade? Even BEFORE death:
    // Suppose Seat(1) is KNOWN to be attacking Seat(3), while Seat(2) is already dead Loyalist?
    // Even cleaner: 1 Loyalist (Seat 2) is dead, 4 Rebels (Seats 4..=7) are dead.
    // Surviving non-Lord seats: Seat(1) and Seat(3) — EXACTLY ONE is Loyalist and ONE is Renegade (50/50)!
    // Seat(1) attacks Seat(3) (with Seat(0) Lord also in attack range, or vs Pass).
    // Wait: if Seat(1) attacks Seat(3) when Lord(0) is in range (Seat 1 is distance 1 from Lord 0 and Seat 3 via horse/weapon?):
    // Under pi1 (Seat 1 = Loyalist, Seat 3 = Renegade): attacking Seat 3 MUST beat Pass!
    // Under pi2 (Seat 1 = Renegade, Seat 3 = Loyalist): attacking Seat 3 ALSO beats Pass,
    // wait — compare Seat(1) attacking Seat(3) when ONLY Seat(1) is Loyalist vs Renegade:
    // Actually: if Lord is at dist 1 from Seat 1, and Seat 3 is at dist 1 from Seat 1 (no horse, 3 alive seats: 0, 1, 3 -> dist(1,0)=1, dist(1,3)=1!):
    // - If Seat 1 is Loyalist & Seat 3 is Renegade:
    //   * Slash Seat 3 -> eff_d_lord_team - d_renegade > 0 (POSITIVE!)
    //   * Slash Lord 0 -> VERY NEGATIVE
    //   * Pass -> 0
    //   So P(Slash Seat 3 | Seat 1 = Loyalist) is HIGH!
    // - If Seat 1 is Renegade & Seat 3 is Loyalist (Phase B: 1v2 vs Lord+Loyalist):
    //   * Slash Seat 3 -> d_renegade - eff_d_lord_team > 0
    //   * Slash Lord 0 -> d_renegade - (eff_d_lord_team_with_lord_survival_bonus) >> Slash Seat 3!
    //   So a Renegade prefers Slashing Lord(0) (higher survival weight!), whereas a Loyalist ONLY slashes Seat(3)!
    // With the old bug (`eff_d_lord_team - d_rebel` when `alive_rebels == 0`), Loyalist scored Slash Seat 3 = -card_cost < Pass (0),
    // which made Loyalist LESS likely to Slash Seat 3 than Pass!
    let mut ai = AiSeat::new(Seat::LORD, AiPreset::Standard);
    for dead_rebel in [Seat(4), Seat(5), Seat(6), Seat(7)] {
        ai.observe(&ViewEvent::PlayerDied {
            seat: dead_rebel,
            killer: Some(Seat::LORD),
            role: Role::Rebel,
        });
    }
    ai.observe(&ViewEvent::PlayerDied {
        seat: Seat(2),
        killer: Some(Seat(4)),
        role: Role::Loyalist,
    });
    // Now Seat(1) and Seat(3) are 50% Loyalist / 50% Renegade.
    let before = ai.role_marginals(Role::Lord);
    assert!((before[1][1] - 0.5).abs() < 1e-9);
    assert!((before[3][3] - 0.5).abs() < 1e-9);

    // Seat(1) Slashes Seat(3) (while Seat(0) Lord is right next to Seat(1) at dist 1!).
    ai.observe(&ViewEvent::CardUsed {
        seat: Seat(1),
        kind: CardKind::Slash,
        cards: vec![CardId(40)],
        targets: vec![Seat(3)],
    });
    let after = ai.role_marginals(Role::Lord);
    assert!(
        after[1][1] > 0.55,
        "in Phase B (alive_rebels == 0), Seat(1) Slashing Seat(3) instead of Lord(0) must raise P(Seat(1)=Loyalist), got {:.4}",
        after[1][1]
    );
}
