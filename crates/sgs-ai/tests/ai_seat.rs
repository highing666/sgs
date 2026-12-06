use std::collections::HashSet;
use std::time::Duration;

use sgs_ai::{
    AiPreset, AiSeat, EvalContext, HeuristicPrior, PolicyPrior, ScoredCandidate, SearchBudget,
    generate_candidates,
};
use sgs_core::{
    Action, CardKind, CardSpec, GeneralId, Phase, PlayerView, PromptKind, RecordingSink, Role,
    ScenarioBuilder, Seat, SeatDeterminizer, SkillId, Suit, ViewEvent, ViewerScope, apply_action,
    card_def, project_events, project_view, step_until_decision, validate_action,
};

fn assert_send<T: Send>() {}

/// Drive `ScenarioBuilder`'s underlying state while capturing emit-time per-seat `ViewEvent`s.
struct ObservedScenario {
    state: sgs_core::GameState,
    seat_logs: [Vec<ViewEvent>; 8],
}

impl ObservedScenario {
    fn from_runner(runner: sgs_core::ScenarioRunner) -> Self {
        Self {
            state: *runner.state(),
            seat_logs: std::array::from_fn(|_| Vec::new()),
        }
    }

    fn record_events(&mut self, events: &[sgs_core::GameEvent]) {
        for s in 0..8u8 {
            let projected = project_events(&self.state, ViewerScope::Seat(Seat(s)), events);
            self.seat_logs[usize::from(s)].extend(projected);
        }
    }

    fn step_to_prompt(&mut self) -> sgs_core::Prompt {
        let mut sink = RecordingSink::new();
        let outcome = step_until_decision(&mut self.state, &mut sink);
        self.record_events(sink.events());
        match outcome {
            sgs_core::StepOutcome::NeedDecision(p) => p,
            other => panic!("expected NeedDecision, got {other:?}"),
        }
    }

    fn act(&mut self, seat: Seat, action: Action) -> sgs_core::Prompt {
        let prompt = self.step_to_prompt();
        assert_eq!(prompt.seat, seat, "expected prompt for {seat:?}");
        let mut sink = RecordingSink::new();
        apply_action(&mut self.state, action, &mut sink).expect("apply_action");
        self.record_events(sink.events());
        self.step_to_prompt()
    }

    fn pass_until(&mut self, mut pred: impl FnMut(&sgs_core::Prompt) -> bool) -> sgs_core::Prompt {
        loop {
            let prompt = self.step_to_prompt();
            if pred(&prompt) {
                return prompt;
            }
            let mut sink = RecordingSink::new();
            apply_action(&mut self.state, Action::Pass, &mut sink).expect("pass");
            self.record_events(sink.events());
        }
    }
}

#[test]
fn ai_seat_is_send_and_observe_matches_rebuild_from_history_identically() {
    assert_send::<AiSeat>();

    let runner = ScenarioBuilder::new(9101)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_general(Seat(0), GeneralId(0))
        .seat_general(Seat(1), GeneralId(2)) // Guo Jia (masochism)
        .seat_general(Seat(2), GeneralId(10)) // Zhang Fei
        .enable_all_general_skills()
        .seat_equip(
            Seat(0),
            CardSpec::with_suit(CardKind::IceSword, Suit::Spade),
        )
        .seat_hand(
            Seat(0),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
        )
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Peach)])
        .seat_hand(Seat(2), &[CardSpec::kind(CardKind::Peach)])
        .start_at(Seat(0), Phase::Play)
        .build();

    let mut obs = ObservedScenario::from_runner(runner);
    let slash = obs.state.zones.hand(Seat(0))[0];
    let _ = obs.act(
        Seat(0),
        Action::UseCard {
            cards: vec![slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let ice_prompt = obs.pass_until(|p| {
        p.seat == Seat(0) && matches!(p.kind, PromptKind::ChooseTriggerSkill { .. })
    });

    let seat0_events = &obs.seat_logs[0];
    assert!(
        !seat0_events.is_empty(),
        "expected non-empty emit-time ViewEvents"
    );

    // Incremental `observe` AI seat
    let mut incremental = AiSeat::new(Seat(0), AiPreset::Standard);
    for ev in seat0_events {
        incremental.observe(ev);
    }
    assert_eq!(incremental.observed_events(), seat0_events.len());

    // Takeover AI seat rebuilt from history
    let mut rebuilt = AiSeat::new(Seat(0), AiPreset::Standard);
    // Feed a dummy event first to confirm rebuild_from_history resets cleanly!
    rebuilt.observe(&ViewEvent::TurnEnded { seat: Seat(7) });
    rebuilt.rebuild_from_history(seat0_events);
    assert_eq!(rebuilt.observed_events(), seat0_events.len());

    let view = project_view(&obs.state, ViewerScope::Seat(Seat(0)));
    let det = SeatDeterminizer::from_state(&obs.state, Seat(0));
    let budget = SearchBudget::FixedSimulations(32);

    let act_inc = incremental.decide(&view, Some(det), budget, 555);
    let act_reb = rebuilt.decide(&view, Some(det), budget, 555);
    assert_eq!(act_inc, act_reb);
    assert!(validate_action(&obs.state, &ice_prompt, &act_inc).is_ok());
}

#[test]
fn ai_seat_preset_and_search_budget_are_deterministic_and_respected() {
    let mut runner = ScenarioBuilder::new(9102)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_hp(Seat(0), 3, 5)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::ExNihilo),
                CardSpec::kind(CardKind::EightDiagram),
                CardSpec::kind(CardKind::Peach),
                CardSpec::kind(CardKind::Snatch),
                CardSpec::kind(CardKind::Indulgence),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let prompt = runner.expect_prompt(Seat(0));
    let view = project_view(runner.state(), ViewerScope::Seat(Seat(0)));
    let det = SeatDeterminizer::from_state(runner.state(), Seat(0));

    for preset in [AiPreset::Fast, AiPreset::Standard, AiPreset::Master] {
        let mut seat_a = AiSeat::new(Seat(0), preset);
        let mut seat_b = AiSeat::new(Seat(0), preset);

        let a1 = seat_a.decide(&view, Some(det), SearchBudget::FixedSimulations(64), 1234);
        let a2 = seat_b.decide(&view, Some(det), SearchBudget::FixedSimulations(64), 1234);
        assert_eq!(a1, a2, "FixedSimulations must be bit-exact deterministic");
        assert!(validate_action(runner.state(), &prompt, &a1).is_ok());

        // TimeLimit (even Duration::ZERO) must safely produce a legal action without panicking.
        let timed = seat_a.decide(
            &view,
            Some(det),
            SearchBudget::TimeLimit(Duration::from_millis(50)),
            1234,
        );
        assert!(validate_action(runner.state(), &prompt, &timed).is_ok());

        let zero_budget = seat_a.decide(
            &view,
            Some(det),
            SearchBudget::TimeLimit(Duration::ZERO),
            1234,
        );
        assert!(validate_action(runner.state(), &prompt, &zero_budget).is_ok());
    }

    // Master exposes a wider Top-K budget than Fast on rich PlayPhase hands.
    let fast_seat = AiSeat::new(Seat(0), AiPreset::Fast);
    let master_seat = AiSeat::new(Seat(0), AiPreset::Master);
    let fast_k = fast_seat.top_k_candidates(&view, SearchBudget::FixedSimulations(64), 1);
    let master_k = master_seat.top_k_candidates(&view, SearchBudget::FixedSimulations(64), 1);
    assert!(!fast_k.is_empty());
    assert!(master_k.len() >= fast_k.len());
}

#[test]
fn top_k_candidates_and_custom_policy_prior_seam() {
    struct PreferEndPlayPrior;
    impl PolicyPrior for PreferEndPlayPrior {
        fn score_action(&self, _ctx: &EvalContext, _view: &PlayerView, action: &Action) -> i32 {
            match action {
                Action::EndPlayPhase => 999,
                _ => -10,
            }
        }
    }

    let mut runner = ScenarioBuilder::new(9103)
        .seat_role(Seat(0), Role::Lord)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::ExNihilo),
                CardSpec::kind(CardKind::EightDiagram),
                CardSpec::kind(CardKind::Slash),
                CardSpec::kind(CardKind::Snatch),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let prompt = runner.expect_prompt(Seat(0));
    let view = project_view(runner.state(), ViewerScope::Seat(Seat(0)));

    // 1. Direct candidate generation honors top_k cap, deduplication, and legality.
    let ctx = EvalContext::from_view(&view, AiPreset::Standard);
    let cands = generate_candidates(&ctx, &view, 3);
    assert!(cands.len() <= 3 && !cands.is_empty());
    let unique: HashSet<&Action> = cands.iter().collect();
    assert_eq!(unique.len(), cands.len(), "candidates must be deduplicated");
    for act in &cands {
        assert!(
            validate_action(runner.state(), &prompt, act).is_ok(),
            "generated candidate must be legal: {act:?}"
        );
    }

    // 2. HeuristicPrior scores ExNihilo above EndPlayPhase.
    let full_cands = generate_candidates(&ctx, &view, 16);
    let scored: Vec<ScoredCandidate> = HeuristicPrior.score_candidates(&ctx, &view, &full_cands);
    let ex_score = scored
        .iter()
        .find(|sc| matches!(&sc.action, Action::UseCard { cards, .. } if card_def(cards[0]).kind == CardKind::ExNihilo))
        .expect("ExNihilo candidate present")
        .score;
    let end_score = scored
        .iter()
        .find(|sc| sc.action == Action::EndPlayPhase)
        .expect("EndPlayPhase candidate present")
        .score;
    assert!(ex_score > end_score);

    // 3. AiSeat::with_prior delegates selection to the injected PolicyPrior adapter!
    let mut custom_ai =
        AiSeat::with_prior(Seat(0), AiPreset::Standard, Box::new(PreferEndPlayPrior));
    let chosen = custom_ai.decide(&view, None, SearchBudget::FixedSimulations(8), 7);
    assert_eq!(
        chosen,
        Action::EndPlayPhase,
        "AiSeat must delegate candidate scoring to its PolicyPrior"
    );
}

#[test]
fn ice_sword_evaluates_actual_slash_target_not_unrelated_masochism_seat() {
    // Case A: Enemy Guo Jia (masochism) sits at Seat(2), but Rebel Seat(1) with IceSword
    // Slashes non-masochism enemy Zhang Fei at Seat(0) (Lord).
    // AI MUST NOT trigger IceSword because the actual Slash target is NOT masochism!
    let runner_a = ScenarioBuilder::new(9110)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_general(Seat(0), GeneralId(10)) // Lord Zhang Fei (NOT masochism)
        .seat_general(Seat(1), GeneralId(18)) // Rebel Gan Ning
        .seat_general(Seat(2), GeneralId(2)) // Guo Jia (masochism — unrelated seat!)
        .enable_all_general_skills()
        .seat_equip(
            Seat(1),
            CardSpec::with_suit(CardKind::IceSword, Suit::Spade),
        )
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
        )
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Peach)])
        .start_at(Seat(1), Phase::Play)
        .build();
    let mut obs_a = ObservedScenario::from_runner(runner_a);
    let slash_a = obs_a.state.zones.hand(Seat(1))[0];
    let _ = obs_a.act(
        Seat(1),
        Action::UseCard {
            cards: vec![slash_a],
            targets: vec![Seat(0)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let ice_prompt_a = obs_a.pass_until(|p| {
        p.seat == Seat(1) && matches!(p.kind, PromptKind::ChooseTriggerSkill { .. })
    });
    let mut ai_a = AiSeat::new(Seat(1), AiPreset::Standard);
    ai_a.rebuild_from_history(&obs_a.seat_logs[1]);
    let view_a = project_view(&obs_a.state, ViewerScope::Seat(Seat(1)));
    let act_a = ai_a.decide(&view_a, None, SearchBudget::FixedSimulations(16), 11);
    assert!(validate_action(&obs_a.state, &ice_prompt_a, &act_a).is_ok());
    assert_eq!(
        act_a,
        Action::Pass,
        "IceSword must NOT trigger when Slashing non-masochism Lord despite unrelated Guo Jia at Seat(2)"
    );

    // Case B: Rebel Seat(1) with IceSword Slashes masochism Lord Cao Cao at Seat(0) (3 HP, non-lethal) -> MUST trigger IceSword!
    let runner_b = ScenarioBuilder::new(9111)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_general(Seat(0), GeneralId(0)) // Lord Cao Cao (Jianxiong masochism!)
        .seat_general(Seat(1), GeneralId(18))
        .seat_hp(Seat(0), 3, 5)
        .enable_all_general_skills()
        .seat_equip(
            Seat(1),
            CardSpec::with_suit(CardKind::IceSword, Suit::Spade),
        )
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
        )
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Peach),
                CardSpec::kind(CardKind::Slash),
            ],
        )
        .start_at(Seat(1), Phase::Play)
        .build();
    let mut obs_b = ObservedScenario::from_runner(runner_b);
    let slash_b = obs_b.state.zones.hand(Seat(1))[0];
    let _ = obs_b.act(
        Seat(1),
        Action::UseCard {
            cards: vec![slash_b],
            targets: vec![Seat(0)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let ice_prompt_b = obs_b.pass_until(|p| {
        p.seat == Seat(1) && matches!(p.kind, PromptKind::ChooseTriggerSkill { .. })
    });
    let mut ai_b = AiSeat::new(Seat(1), AiPreset::Standard);
    ai_b.rebuild_from_history(&obs_b.seat_logs[1]);
    let view_b = project_view(&obs_b.state, ViewerScope::Seat(Seat(1)));
    let act_b = ai_b.decide(&view_b, None, SearchBudget::FixedSimulations(16), 12);
    assert!(validate_action(&obs_b.state, &ice_prompt_b, &act_b).is_ok());
    assert_eq!(
        act_b,
        Action::TriggerSkill {
            skill_id: SkillId::IceSword
        },
        "IceSword MUST trigger against healthy hostile masochism target (Cao Cao)"
    );

    // Case C: Rebel Seat(1) Slashes 1-HP lethal masochism Lord Cao Cao -> MUST NOT prevent lethal damage!
    let runner_c = ScenarioBuilder::new(9112)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_general(Seat(0), GeneralId(0)) // Lord Cao Cao at 1 HP!
        .seat_general(Seat(1), GeneralId(18))
        .seat_hp(Seat(0), 1, 5)
        .enable_all_general_skills()
        .seat_equip(
            Seat(1),
            CardSpec::with_suit(CardKind::IceSword, Suit::Spade),
        )
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
        )
        .seat_hand(Seat(0), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(1), Phase::Play)
        .build();
    let mut obs_c = ObservedScenario::from_runner(runner_c);
    let slash_c = obs_c.state.zones.hand(Seat(1))[0];
    let _ = obs_c.act(
        Seat(1),
        Action::UseCard {
            cards: vec![slash_c],
            targets: vec![Seat(0)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let ice_prompt_c = obs_c.pass_until(|p| {
        p.seat == Seat(1) && matches!(p.kind, PromptKind::ChooseTriggerSkill { .. })
    });
    let mut ai_c = AiSeat::new(Seat(1), AiPreset::Standard);
    ai_c.rebuild_from_history(&obs_c.seat_logs[1]);
    let view_c = project_view(&obs_c.state, ViewerScope::Seat(Seat(1)));
    let act_c = ai_c.decide(&view_c, None, SearchBudget::FixedSimulations(16), 13);
    assert!(validate_action(&obs_c.state, &ice_prompt_c, &act_c).is_ok());
    assert_eq!(
        act_c,
        Action::Pass,
        "IceSword must NOT prevent lethal damage on a 1-HP hostile target"
    );
}

#[test]
fn retrial_handles_supply_shortage_and_non_judge_phase_skills() {
    // 1. Phase::Judge SupplyShortage: Loyalist Sima Yi (Seat(1)) rescues Lord (Seat(0)) by
    //    retrialing a Heart judge card into a Club card!
    let ss_runner = ScenarioBuilder::new(9120)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Loyalist)
        .seat_general(Seat(1), GeneralId(1)) // Jie Sima Yi (Guicai)
        .enable_all_general_skills()
        .seat_judge(
            Seat(0),
            CardSpec::with_suit(CardKind::SupplyShortage, Suit::Spade),
            Some(CardKind::SupplyShortage),
        )
        .seat_hand(Seat(1), &[CardSpec::with_suit(CardKind::Slash, Suit::Club)])
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Slash, Suit::Heart)])
        .start_at(Seat(0), Phase::Judge)
        .build();
    let mut obs_ss = ObservedScenario::from_runner(ss_runner);
    let club_card = obs_ss.state.zones.hand(Seat(1))[0];
    let trig_ss = obs_ss.pass_until(|p| {
        p.seat == Seat(1) && matches!(p.kind, PromptKind::ChooseTriggerSkill { .. })
    });
    let mut ai_ss = AiSeat::new(Seat(1), AiPreset::Standard);
    ai_ss.rebuild_from_history(&obs_ss.seat_logs[1]);
    let view_trig_ss = project_view(&obs_ss.state, ViewerScope::Seat(Seat(1)));
    let act_trig_ss = ai_ss.decide(&view_trig_ss, None, SearchBudget::FixedSimulations(16), 21);
    assert_eq!(
        act_trig_ss,
        Action::TriggerSkill {
            skill_id: SkillId::Guicai
        },
        "Loyalist Sima Yi should trigger Guicai to rescue Lord from SupplyShortage"
    );
    let sel_ss = obs_ss.act(Seat(1), act_trig_ss);
    assert!(matches!(sel_ss.kind, PromptKind::SelectCards { .. }));
    ai_ss.rebuild_from_history(&obs_ss.seat_logs[1]);
    let view_sel_ss = project_view(&obs_ss.state, ViewerScope::Seat(Seat(1)));
    let act_sel_ss = ai_ss.decide(&view_sel_ss, None, SearchBudget::FixedSimulations(16), 22);
    assert!(validate_action(&obs_ss.state, &sel_ss, &act_sel_ss).is_ok());
    assert_eq!(
        act_sel_ss,
        Action::ConfirmCards {
            cards: vec![club_card]
        },
        "Loyalist Sima Yi must retrial SupplyShortage to Club to save Lord's DrawPhase"
    );
    let _ = trig_ss;

    // 2. Non-Judge-phase EightDiagram (PlayPhase!):
    //    Rebel Sima Yi (Seat(1)) Slashes Lord (Seat(0)) who triggers EightDiagram and flips Heart (Red = dodge!).
    //    Sima Yi MUST trigger Guicai outside Phase::Judge and replace Heart with a Black card to break EightDiagram!
    let ed_runner = ScenarioBuilder::new(9121)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_general(Seat(0), GeneralId(10))
        .seat_general(Seat(1), GeneralId(1)) // Rebel Sima Yi (Guicai)
        .enable_all_general_skills()
        .seat_equip(Seat(0), CardSpec::kind(CardKind::EightDiagram))
        .seat_hand(
            Seat(1),
            &[
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
                CardSpec::with_suit(CardKind::Slash, Suit::Club),
            ],
        )
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Jink, Suit::Heart)])
        .start_at(Seat(1), Phase::Play)
        .build();
    let mut obs_ed = ObservedScenario::from_runner(ed_runner);
    let slash_ed = obs_ed.state.zones.hand(Seat(1))[0];
    let club_retrial = obs_ed.state.zones.hand(Seat(1))[1];
    let _ = obs_ed.act(
        Seat(1),
        Action::UseCard {
            cards: vec![slash_ed],
            targets: vec![Seat(0)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ = obs_ed.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::EightDiagram,
        },
    );
    let trig_ed = obs_ed.pass_until(|p| {
        p.seat == Seat(1) && matches!(p.kind, PromptKind::ChooseTriggerSkill { .. })
    });
    let mut ai_ed = AiSeat::new(Seat(1), AiPreset::Standard);
    ai_ed.rebuild_from_history(&obs_ed.seat_logs[1]);
    let view_trig_ed = project_view(&obs_ed.state, ViewerScope::Seat(Seat(1)));
    assert_eq!(view_trig_ed.active_phase, Some(Phase::Play));
    let act_trig_ed = ai_ed.decide(&view_trig_ed, None, SearchBudget::FixedSimulations(16), 23);
    assert!(validate_action(&obs_ed.state, &trig_ed, &act_trig_ed).is_ok());
    assert_eq!(
        act_trig_ed,
        Action::TriggerSkill {
            skill_id: SkillId::Guicai
        },
        "Rebel Sima Yi must trigger Guicai during non-Judge-phase EightDiagram"
    );
    let sel_ed = obs_ed.act(Seat(1), act_trig_ed);
    ai_ed.rebuild_from_history(&obs_ed.seat_logs[1]);
    let view_sel_ed = project_view(&obs_ed.state, ViewerScope::Seat(Seat(1)));
    let act_sel_ed = ai_ed.decide(&view_sel_ed, None, SearchBudget::FixedSimulations(16), 24);
    assert!(validate_action(&obs_ed.state, &sel_ed, &act_sel_ed).is_ok());
    assert_eq!(
        act_sel_ed,
        Action::ConfirmCards {
            cards: vec![club_retrial]
        },
        "Rebel Sima Yi must retrial Lord's Red EightDiagram to Black"
    );

    // 3. Non-Judge-phase Luoshen (Prepare phase):
    //    Lord Zhen Ji (Seat(0)) triggers Luoshen and flips Spade (Black).
    //    Rebel Sima Yi (Seat(1)) holds a cheap Red Slash and MUST trigger Guicai to stop Luoshen!
    let ls_runner = ScenarioBuilder::new(9122)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_general(Seat(0), GeneralId(4)) // Lord Zhen Ji (Luoshen)
        .seat_general(Seat(1), GeneralId(1)) // Rebel Sima Yi (Guicai)
        .enable_all_general_skills()
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Diamond)],
        )
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Slash, Suit::Spade)])
        .start_at(Seat(0), Phase::Prepare)
        .build();
    let mut obs_ls = ObservedScenario::from_runner(ls_runner);
    let red_card = obs_ls.state.zones.hand(Seat(1))[0];
    let _ = obs_ls.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Luoshen,
        },
    );
    let trig_ls = obs_ls.pass_until(|p| {
        p.seat == Seat(1) && matches!(p.kind, PromptKind::ChooseTriggerSkill { .. })
    });
    let mut ai_ls = AiSeat::new(Seat(1), AiPreset::Standard);
    ai_ls.rebuild_from_history(&obs_ls.seat_logs[1]);
    let view_trig_ls = project_view(&obs_ls.state, ViewerScope::Seat(Seat(1)));
    assert_eq!(view_trig_ls.active_phase, Some(Phase::Prepare));
    let act_trig_ls = ai_ls.decide(&view_trig_ls, None, SearchBudget::FixedSimulations(16), 25);
    assert!(validate_action(&obs_ls.state, &trig_ls, &act_trig_ls).is_ok());
    assert_eq!(
        act_trig_ls,
        Action::TriggerSkill {
            skill_id: SkillId::Guicai
        },
        "Rebel Sima Yi must trigger Guicai during non-Judge-phase Luoshen"
    );
    let sel_ls = obs_ls.act(Seat(1), act_trig_ls);
    ai_ls.rebuild_from_history(&obs_ls.seat_logs[1]);
    let view_sel_ls = project_view(&obs_ls.state, ViewerScope::Seat(Seat(1)));
    let act_sel_ls = ai_ls.decide(&view_sel_ls, None, SearchBudget::FixedSimulations(16), 26);
    assert!(validate_action(&obs_ls.state, &sel_ls, &act_sel_ls).is_ok());
    assert_eq!(
        act_sel_ls,
        Action::ConfirmCards {
            cards: vec![red_card]
        },
        "Rebel Sima Yi must retrial Lord's Black Luoshen to Red"
    );

    // 4. Non-Judge-phase Leiji (PlayPhase):
    //    Rebel Zhang Jiao (Seat(1)) dodges Lord's Slash with Jink, triggers Leiji targeting Lord (Seat(0)),
    //    flips Heart -> Zhang Jiao MUST trigger Guidao and retrial to Spade to deal 2 Thunder damage!
    let lj_runner = ScenarioBuilder::new(9123)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_general(Seat(0), GeneralId(10))
        .seat_general(Seat(1), GeneralId(30)) // Rebel Zhang Jiao (Leiji + Guidao)
        .enable_all_general_skills()
        .seat_hand(Seat(0), &[CardSpec::with_suit(CardKind::Slash, Suit::Club)])
        .seat_hand(
            Seat(1),
            &[
                CardSpec::with_suit(CardKind::Jink, Suit::Diamond),
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
            ],
        )
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Peach, Suit::Heart)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let mut obs_lj = ObservedScenario::from_runner(lj_runner);
    let lord_slash = obs_lj.state.zones.hand(Seat(0))[0];
    let zj_jink = obs_lj.state.zones.hand(Seat(1))[0];
    let zj_spade = obs_lj.state.zones.hand(Seat(1))[1];
    let _ = obs_lj.act(
        Seat(0),
        Action::UseCard {
            cards: vec![lord_slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ = obs_lj.act(
        Seat(1),
        Action::SubmitResponse {
            cards: vec![zj_jink],
            as_card: None,
            skill_id: None,
        },
    );
    let _ = obs_lj.act(
        Seat(1),
        Action::TriggerSkill {
            skill_id: SkillId::Leiji,
        },
    );
    let _ = obs_lj.act(
        Seat(1),
        Action::ConfirmTargets {
            targets: vec![Seat(0)],
        },
    );
    let trig_lj = obs_lj.pass_until(|p| {
        p.seat == Seat(1) && matches!(p.kind, PromptKind::ChooseTriggerSkill { .. })
    });
    let mut ai_lj = AiSeat::new(Seat(1), AiPreset::Standard);
    ai_lj.rebuild_from_history(&obs_lj.seat_logs[1]);
    let view_trig_lj = project_view(&obs_lj.state, ViewerScope::Seat(Seat(1)));
    let act_trig_lj = ai_lj.decide(&view_trig_lj, None, SearchBudget::FixedSimulations(16), 27);
    assert!(validate_action(&obs_lj.state, &trig_lj, &act_trig_lj).is_ok());
    assert_eq!(
        act_trig_lj,
        Action::TriggerSkill {
            skill_id: SkillId::Guidao
        },
        "Rebel Zhang Jiao must trigger Guidao during non-Judge-phase Leiji on Lord"
    );
    let sel_lj = obs_lj.act(Seat(1), act_trig_lj);
    ai_lj.rebuild_from_history(&obs_lj.seat_logs[1]);
    let view_sel_lj = project_view(&obs_lj.state, ViewerScope::Seat(Seat(1)));
    let act_sel_lj = ai_lj.decide(&view_sel_lj, None, SearchBudget::FixedSimulations(16), 28);
    assert!(validate_action(&obs_lj.state, &sel_lj, &act_sel_lj).is_ok());
    assert_eq!(
        act_sel_lj,
        Action::ConfirmCards {
            cards: vec![zj_spade]
        },
        "Rebel Zhang Jiao must retrial Leiji on Lord to Spade for 2 Thunder damage"
    );

    // 5. Phase::Judge SupplyShortage (enemy): Rebel Sima Yi turns Lord's safe Club into non-Club!
    let ss_enemy = ScenarioBuilder::new(9124)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_general(Seat(1), GeneralId(1)) // Rebel Sima Yi (Guicai)
        .enable_all_general_skills()
        .seat_judge(
            Seat(0),
            CardSpec::with_suit(CardKind::SupplyShortage, Suit::Spade),
            Some(CardKind::SupplyShortage),
        )
        .seat_hand(
            Seat(1),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
        )
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Slash, Suit::Club)])
        .start_at(Seat(0), Phase::Judge)
        .build();
    let mut obs_sse = ObservedScenario::from_runner(ss_enemy);
    let spade_card = obs_sse.state.zones.hand(Seat(1))[0];
    let trig_sse = obs_sse.pass_until(|p| {
        p.seat == Seat(1) && matches!(p.kind, PromptKind::ChooseTriggerSkill { .. })
    });
    let mut ai_sse = AiSeat::new(Seat(1), AiPreset::Standard);
    ai_sse.rebuild_from_history(&obs_sse.seat_logs[1]);
    let view_trig_sse = project_view(&obs_sse.state, ViewerScope::Seat(Seat(1)));
    let act_trig_sse = ai_sse.decide(&view_trig_sse, None, SearchBudget::FixedSimulations(16), 29);
    assert!(validate_action(&obs_sse.state, &trig_sse, &act_trig_sse).is_ok());
    assert_eq!(
        act_trig_sse,
        Action::TriggerSkill {
            skill_id: SkillId::Guicai
        }
    );
    let sel_sse = obs_sse.act(Seat(1), act_trig_sse);
    ai_sse.rebuild_from_history(&obs_sse.seat_logs[1]);
    let view_sel_sse = project_view(&obs_sse.state, ViewerScope::Seat(Seat(1)));
    let act_sel_sse = ai_sse.decide(&view_sel_sse, None, SearchBudget::FixedSimulations(16), 30);
    assert!(validate_action(&obs_sse.state, &sel_sse, &act_sel_sse).is_ok());
    assert_eq!(
        act_sel_sse,
        Action::ConfirmCards {
            cards: vec![spade_card]
        },
        "Rebel Sima Yi must retrial Lord's Club SupplyShortage to non-Club"
    );

    // 6. Non-Judge-phase Tieqi: Lord Ma Chao (Seat(0)) Slashes Rebel Seat(1) (0 hand cards,
    //    Heart equip Chitu) and flips Heart; Loyalist Sima Yi (Seat(2)) holds a Spade Slash
    //    and retrials Heart -> Spade so Rebel Seat(1) cannot discard to dodge!
    let tq_runner = ScenarioBuilder::new(9125)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Loyalist)
        .seat_general(Seat(0), GeneralId(12)) // Lord Jie Ma Chao (Tieqi)
        .seat_general(Seat(1), GeneralId(10)) // Rebel target (empty hand + Heart equip)
        .seat_general(Seat(2), GeneralId(1)) // Loyalist Sima Yi (Guicai)
        .enable_all_general_skills()
        .seat_hand(
            Seat(0),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
        )
        .seat_hand(Seat(1), &[])
        .seat_equip(Seat(1), CardSpec::with_suit(CardKind::Chitu, Suit::Heart))
        .seat_hand(
            Seat(2),
            &[CardSpec::with_suit(CardKind::Slash, Suit::Spade)],
        )
        .draw_pile_top(&[CardSpec::with_suit(CardKind::Slash, Suit::Heart)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let mut obs_tq = ObservedScenario::from_runner(tq_runner);
    let mc_slash = obs_tq.state.zones.hand(Seat(0))[0];
    let sy_spade = obs_tq.state.zones.hand(Seat(2))[0];
    let _ = obs_tq.act(
        Seat(0),
        Action::UseCard {
            cards: vec![mc_slash],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let _ = obs_tq.act(
        Seat(0),
        Action::TriggerSkill {
            skill_id: SkillId::Tieqi,
        },
    );
    let trig_tq = obs_tq.pass_until(|p| {
        p.seat == Seat(2) && matches!(p.kind, PromptKind::ChooseTriggerSkill { .. })
    });
    let mut ai_tq = AiSeat::new(Seat(2), AiPreset::Standard);
    ai_tq.rebuild_from_history(&obs_tq.seat_logs[2]);
    let view_trig_tq = project_view(&obs_tq.state, ViewerScope::Seat(Seat(2)));
    let act_trig_tq = ai_tq.decide(&view_trig_tq, None, SearchBudget::FixedSimulations(16), 31);
    assert!(validate_action(&obs_tq.state, &trig_tq, &act_trig_tq).is_ok());
    assert_eq!(
        act_trig_tq,
        Action::TriggerSkill {
            skill_id: SkillId::Guicai
        },
        "Loyalist Sima Yi should trigger Guicai on Lord's Tieqi when enemy only has matching Heart equip"
    );
    let sel_tq = obs_tq.act(Seat(2), act_trig_tq);
    ai_tq.rebuild_from_history(&obs_tq.seat_logs[2]);
    let view_sel_tq = project_view(&obs_tq.state, ViewerScope::Seat(Seat(2)));
    let act_sel_tq = ai_tq.decide(&view_sel_tq, None, SearchBudget::FixedSimulations(16), 32);
    assert!(validate_action(&obs_tq.state, &sel_tq, &act_sel_tq).is_ok());
    assert_eq!(
        act_sel_tq,
        Action::ConfirmCards {
            cards: vec![sy_spade]
        },
        "Loyalist Sima Yi should retrial Tieqi from Heart to Spade to deny enemy equip discard"
    );
}

#[test]
fn equal_score_tie_breaking_hashes_action_identity_deterministically() {
    // Lord holds two identical normal Slashes (Spade & Club) targeting the same enemy (or two identical ExNihilo cards).
    // Both candidates have the EXACT same heuristic score.
    // Old buggy tie-breaker hashed only `score` -> ALWAYS picked card[0] for EVERY seed!
    // Fixed tie-breaker hashes `seed` + full `Action` identity -> varies deterministically across seeds!
    let mut runner = ScenarioBuilder::new(9130)
        .seat_role(Seat(0), Role::Lord)
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::ExNihilo, Suit::Heart),
                CardSpec::with_suit(CardKind::ExNihilo, Suit::Heart),
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let prompt = runner.expect_prompt(Seat(0));
    let view = project_view(runner.state(), ViewerScope::Seat(Seat(0)));

    let mut distinct_choices = HashSet::new();
    for seed in 0..32u64 {
        let mut seat = AiSeat::new(Seat(0), AiPreset::Standard);
        let act = seat.decide(&view, None, SearchBudget::FixedSimulations(16), seed);
        assert!(validate_action(runner.state(), &prompt, &act).is_ok());
        // Determinism check for identical seed
        let mut seat_repeat = AiSeat::new(Seat(0), AiPreset::Standard);
        assert_eq!(
            act,
            seat_repeat.decide(&view, None, SearchBudget::FixedSimulations(16), seed)
        );
        distinct_choices.insert(act);
    }

    assert_eq!(
        distinct_choices.len(),
        2,
        "Equal-score candidates must break ties using candidate action identity across seeds (got {distinct_choices:?})"
    );
}

#[test]
fn skills_sealed_preserves_locked_skills_weimu_and_wushuang_while_sealing_non_locked_skills() {
    // 1. Sealed Jia Xu (GeneralId(31)): Weimu is a Locked Skill (GLOSSARY.md + sgs-core::skill_meta),
    //    so sealed Jia Xu remains immune to Black AOE tricks (SavageAssault) while Red AOE
    //    (ArcheryAttack) still damages him. Verify AI scoring matches sgs-core truth.
    //    Seat(0) is Lord, Seat(1) is sealed Jia Xu (1 HP), Seat(2) wears VineArmor (immune to AOE).
    let mut runner = ScenarioBuilder::new(9140)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_role(Seat(2), Role::Rebel)
        .seat_general(Seat(0), GeneralId(0)) // Jie Cao Cao (Lord, acting seat)
        .seat_general(Seat(1), GeneralId(31)) // Jia Xu (Weimu [Locked])
        .seat_general(Seat(2), GeneralId(10)) // Jie Zhang Fei (wearing VineArmor)
        .enable_all_general_skills()
        .seat_skills_sealed(Seat(1))
        .seat_hp(Seat(1), 1, 3)
        .seat_equip(Seat(2), CardSpec::kind(CardKind::VineArmor))
        .seat_dead(Seat(3))
        .seat_dead(Seat(4))
        .seat_dead(Seat(5))
        .seat_dead(Seat(6))
        .seat_dead(Seat(7))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::with_suit(CardKind::SavageAssault, Suit::Spade), // Black AOE -> skipped by Locked Weimu & VineArmor!
                CardSpec::with_suit(CardKind::ArcheryAttack, Suit::Heart), // Red AOE -> hits sealed Jia Xu!
            ],
        )
        .start_at(Seat(0), Phase::Play)
        .build();
    let _prompt = runner.expect_prompt(Seat(0));
    let view = project_view(runner.state(), ViewerScope::Seat(Seat(0)));
    let ctx = EvalContext::from_view(&view, AiPreset::Standard);
    let hand = &runner.state().zones.hand(Seat(0));
    let black_aoe = hand
        .iter()
        .copied()
        .find(|&id| card_def(id).kind == CardKind::SavageAssault)
        .unwrap();
    let red_aoe = hand
        .iter()
        .copied()
        .find(|&id| card_def(id).kind == CardKind::ArcheryAttack)
        .unwrap();

    let black_score = HeuristicPrior.score_action(
        &ctx,
        &view,
        &Action::UseCard {
            cards: vec![black_aoe],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    let red_score = HeuristicPrior.score_action(
        &ctx,
        &view,
        &Action::UseCard {
            cards: vec![red_aoe],
            targets: vec![],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    assert!(
        black_score < 0,
        "Black SavageAssault skips sealed Jia Xu (Locked Weimu) and only hurts ally; expected negative score, got {black_score}"
    );
    assert!(
        red_score > black_score,
        "Red ArcheryAttack hits sealed Jia Xu while Black SavageAssault does not (red={red_score}, black={black_score})"
    );

    // 2. Sealed Lv Bu (GeneralId(27)): Wushuang is also a Locked Skill, so Duel against sealed Lv Bu
    //    with < 2 Slashes in hand must still be penalized by HeuristicPrior.
    let mut lvbu_runner = ScenarioBuilder::new(9141)
        .seat_role(Seat(0), Role::Lord)
        .seat_role(Seat(1), Role::Rebel)
        .seat_general(Seat(0), GeneralId(0))
        .seat_general(Seat(1), GeneralId(27)) // Jie Lv Bu (Wushuang [Locked])
        .enable_all_general_skills()
        .seat_skills_sealed(Seat(1))
        .seat_hand(
            Seat(0),
            &[
                CardSpec::kind(CardKind::Duel),
                CardSpec::with_suit(CardKind::Slash, Suit::Spade),
            ],
        )
        .seat_hand(Seat(1), &[CardSpec::kind(CardKind::Slash)])
        .start_at(Seat(0), Phase::Play)
        .build();
    let _p = lvbu_runner.expect_prompt(Seat(0));
    let lvbu_view = project_view(lvbu_runner.state(), ViewerScope::Seat(Seat(0)));
    let lvbu_ctx = EvalContext::from_view(&lvbu_view, AiPreset::Standard);
    let duel_card = lvbu_runner
        .state()
        .zones
        .hand(Seat(0))
        .iter()
        .copied()
        .find(|&id| card_def(id).kind == CardKind::Duel)
        .unwrap();
    let duel_score = HeuristicPrior.score_action(
        &lvbu_ctx,
        &lvbu_view,
        &Action::UseCard {
            cards: vec![duel_card],
            targets: vec![Seat(1)],
            as_card: None,
            recast: false,
            skill_id: None,
        },
    );
    assert!(
        duel_score < 0,
        "Duel against sealed Lv Bu with only 1 Slash must still respect Locked Wushuang (got {duel_score})"
    );

    // 3. Sealed Sun Shangxiang (GeneralId(23)): Xiaoji is a NON-locked skill, so sealing suppresses
    //    her equipment-replacement draw bonus (unsealed > 0, sealed < 0).
    let build_ssx = |sealed: bool| {
        let mut b = ScenarioBuilder::new(9142)
            .seat_role(Seat(0), Role::Lord)
            .seat_general(Seat(0), GeneralId(23)) // Sun Shangxiang (Xiaoji [non-locked])
            .enable_all_general_skills()
            .seat_equip(Seat(0), CardSpec::kind(CardKind::ZhugeCrossbow))
            .seat_hand(Seat(0), &[CardSpec::kind(CardKind::ZhugeCrossbow)]);
        if sealed {
            b = b.seat_skills_sealed(Seat(0));
        }
        let mut r = b.start_at(Seat(0), Phase::Play).build();
        let _ = r.expect_prompt(Seat(0));
        let v = project_view(r.state(), ViewerScope::Seat(Seat(0)));
        let c = EvalContext::from_view(&v, AiPreset::Standard);
        let card = r.state().zones.hand(Seat(0))[0];
        HeuristicPrior.score_action(
            &c,
            &v,
            &Action::UseCard {
                cards: vec![card],
                targets: vec![],
                as_card: None,
                recast: false,
                skill_id: None,
            },
        )
    };
    let unsealed_xiaoji = build_ssx(false);
    let sealed_xiaoji = build_ssx(true);
    assert!(
        unsealed_xiaoji > 0 && sealed_xiaoji < 0,
        "Non-locked Xiaoji must trigger equip-swap bonus only when unsealed (unsealed={unsealed_xiaoji}, sealed={sealed_xiaoji})"
    );
}
