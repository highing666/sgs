use sgs_core::engine::{apply_action, step_until_decision};
use sgs_core::view::{
    build_blind_hand_slots, project_god_view, project_view, resolve_blind_hand_slot,
    verify_zero_leakage,
};
use sgs_core::{
    Action, CardId, GameState, HiddenHandSlot, MatchConfig, MatchResult, MatchStatus, NoopSink,
    PromptKind, Role, SEAT_COUNT, Seat, SpecialPileKind, StepOutcome, ViewerScope, Zone,
};

fn new_post_draft_match(seed: u64) -> GameState {
    let mut state = GameState::new_match(MatchConfig::standard_eight_player(), seed);
    let mut sink = NoopSink;
    while state.status == MatchStatus::Drafting {
        let prompt = match step_until_decision(&mut state, &mut sink) {
            StepOutcome::NeedDecision(p) => p,
            other => panic!("expected draft prompt, got {other:?}"),
        };
        let general_id = match prompt.kind {
            PromptKind::DraftLord { candidates } | PromptKind::DraftOther { candidates, .. } => {
                candidates[0]
            }
            other => panic!("unexpected prompt during draft: {other:?}"),
        };
        apply_action(&mut state, Action::PickGeneral { general_id }, &mut sink)
            .expect("draft pick");
    }
    state
}

#[test]
fn project_view_enforces_strict_zero_leakage_across_all_8_seats_and_dead_observer() {
    let mut state = new_post_draft_match(99);

    // Put a card into seat 2's hidden SpecialPile (Qianxun)
    let hidden_sp_card = state.zones.draw_pile.as_slice()[0];
    state.force_place_card_for_setup(
        hidden_sp_card,
        Zone::SpecialPile(Seat(2), SpecialPileKind::Qianxun),
    );

    // Mark seat 3 dead (role revealed upon death)
    state.players[3].alive = false;
    state.players[3].role_revealed = true;

    assert!(verify_zero_leakage(&state).is_ok());

    for s in 0..SEAT_COUNT {
        let viewer = Seat(s);
        let view = project_view(&state, ViewerScope::Seat(viewer));

        // Draw pile count matches, no draw pile array exists on PlayerView
        assert_eq!(view.draw_pile_count as usize, state.zones.draw_pile.len());

        // Check role visibility rules
        for target_idx in 0..usize::from(SEAT_COUNT) {
            let target = Seat(target_idx as u8);
            let sv = &view.seats[target_idx];
            let expected_visible =
                target == Seat::LORD || target == viewer || !state.players[target_idx].alive;
            if expected_visible {
                assert_eq!(sv.role, Some(state.players[target_idx].role));
            } else {
                assert_eq!(
                    sv.role, None,
                    "viewer {viewer:?} leaked hidden role of {target:?}"
                );
            }

            // Hidden special pile must not expose card IDs to other seats
            if target == Seat(2) {
                let qx = sv
                    .special_piles
                    .iter()
                    .find(|p| p.kind == SpecialPileKind::Qianxun)
                    .expect("Qianxun pile present");
                assert_eq!(qx.count, 1);
                if viewer == Seat(2) {
                    assert!(qx.visible_cards.is_some());
                } else {
                    assert!(
                        qx.visible_cards.is_none(),
                        "hidden special pile leaked to {viewer:?}"
                    );
                }
            }
        }

        // Dead viewer before Finished sees empty my_hand and no my_prompt
        if !state.players[viewer.index()].alive {
            assert!(view.my_hand.is_empty());
            assert!(view.my_prompt.is_none());
        } else {
            let hand_ids: Vec<CardId> = view.my_hand.iter().map(|c| c.id).collect();
            assert_eq!(hand_ids, state.zones.hand(viewer));
        }
    }

    // PublicObserver sees no private hand, no prompt, no hidden roles
    let pub_view = project_view(&state, ViewerScope::PublicObserver);
    assert_eq!(pub_view.viewer_seat, None);
    assert_eq!(pub_view.my_role, None);
    assert!(pub_view.my_hand.is_empty());
    assert!(pub_view.my_prompt.is_none());
    assert_eq!(pub_view.seats[0].role, Some(Role::Lord));
    assert_eq!(pub_view.seats[1].role, None);
    assert_eq!(pub_view.seats[3].role, Some(state.players[3].role));

    // When Finished, all roles are revealed and GodView matches state_hash
    state.status = MatchStatus::Finished;
    state.result = Some(MatchResult::LordLoyalistWin);
    let fin_view = project_view(&state, ViewerScope::Seat(Seat(3)));
    for i in 0..usize::from(SEAT_COUNT) {
        assert_eq!(fin_view.seats[i].role, Some(state.players[i].role));
    }

    let god = project_god_view(&state);
    assert_eq!(god.state_hash, state.state_hash());
    assert_eq!(god.draw_pile.len(), state.zones.draw_pile.len());
    for i in 0..usize::from(SEAT_COUNT) {
        assert_eq!(god.seats[i].role, state.players[i].role);
        assert_eq!(
            god.seats[i].hand.len(),
            state.zones.hand(Seat(i as u8)).len()
        );
    }
}

#[test]
fn hidden_hand_slot_blind_pick_is_deterministic_bijection_and_rejects_invalid_slots() {
    let mut state_a = new_post_draft_match(777);
    let mut state_b = state_a;

    let slots_a = build_blind_hand_slots(&mut state_a, Seat(2));
    let slots_b = build_blind_hand_slots(&mut state_b, Seat(2));

    let hand_len = state_a.zones.hand(Seat(2)).len();
    assert_eq!(slots_a.len(), hand_len);
    assert_eq!(slots_a, slots_b);

    let mut resolved_a = Vec::new();
    let mut resolved_b = Vec::new();
    for slot in &slots_a {
        let ca = resolve_blind_hand_slot(&state_a, *slot).expect("valid slot");
        let cb = resolve_blind_hand_slot(&state_b, *slot).expect("valid slot");
        assert_eq!(ca, cb);
        resolved_a.push(ca);
        resolved_b.push(cb);
    }

    // Bijection onto Seat(2)'s actual hand
    let mut expected_hand = state_a.zones.hand(Seat(2)).to_vec();
    expected_hand.sort();
    let mut actual_sorted = resolved_a.clone();
    actual_sorted.sort();
    assert_eq!(actual_sorted, expected_hand);

    // Out-of-range slot fails cleanly
    assert_eq!(
        resolve_blind_hand_slot(&state_a, HiddenHandSlot(hand_len as u8)),
        None
    );
    assert_eq!(resolve_blind_hand_slot(&state_a, HiddenHandSlot(255)), None);
}
