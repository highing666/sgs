use core::mem::size_of;

use sgs_core::queries::{
    alive_seats_in_order, attack_range, countable_hand_size, distance, in_attack_range,
    max_hand_size, slash_limit, virtual_card_color,
};
use sgs_core::{
    CardColor, CardId, CardKind, DECK_CARDS, EquipSlot, EventSink, GameEvent, GameState,
    MatchConfig, NoopSink, Phase, RecordingSink, Seat, Suit, Zone,
};

fn find_card(kind: CardKind, suit: Option<Suit>) -> CardId {
    DECK_CARDS
        .iter()
        .find(|c| c.kind == kind && suit.is_none_or(|s| c.suit == s))
        .expect("card exists in 160-card deck")
        .id
}

#[test]
fn game_state_is_copy_compact_and_hash_is_deterministic_and_sensitive() {
    fn assert_copy<T: Copy>() {}
    assert_copy::<GameState>();
    assert_eq!(size_of::<NoopSink>(), 0);
    assert!(
        size_of::<GameState>() <= 10_240,
        "GameState should remain compact Copy POD, got {} bytes",
        size_of::<GameState>()
    );

    let state_a = GameState::new_match(MatchConfig::standard_eight_player(), 12345);
    let state_b = GameState::new_match(MatchConfig::standard_eight_player(), 12345);
    let state_diff_seed = GameState::new_match(MatchConfig::standard_eight_player(), 12346);

    assert!(state_a.verify_invariants().is_ok());
    assert_eq!(state_a.state_hash(), state_b.state_hash());
    assert_ne!(state_a.state_hash(), state_diff_seed.state_hash());

    // Copy clone preserves exact hash, mutating RNG cursor changes hash
    let mut state_rng_moved = state_a;
    let _ = state_rng_moved.rng.next_u64();
    assert_ne!(state_a.state_hash(), state_rng_moved.state_hash());

    // Mutating rule state changes hash
    let mut state_hp_changed = state_a;
    state_hp_changed.players[1].hp -= 1;
    assert_ne!(state_a.state_hash(), state_hp_changed.state_hash());

    // Real matches enable all 8 seats' general skills; mutating mask changes hash
    assert_eq!(state_a.general_skills_enabled_mask, 0xFF);
    let mut state_mask_changed = state_a;
    state_mask_changed.general_skills_enabled_mask = 0x01;
    assert_ne!(state_a.state_hash(), state_mask_changed.state_hash());

    // ScenarioBuilder defaults to 0x00, seat_general enables that seat's bit,
    // enable_all_general_skills / disable_general_skills toggle bits cleanly.
    let runner_default = sgs_core::ScenarioBuilder::new(901).build();
    assert_eq!(runner_default.state().general_skills_enabled_mask, 0x00);

    let runner_one = sgs_core::ScenarioBuilder::new(902)
        .seat_general(Seat(2), sgs_core::GeneralId(0))
        .build();
    assert_eq!(runner_one.state().general_skills_enabled_mask, 1 << 2);

    let runner_all_minus_one = sgs_core::ScenarioBuilder::new(903)
        .enable_all_general_skills()
        .disable_general_skills(Seat(3))
        .build();
    assert_eq!(
        runner_all_minus_one.state().general_skills_enabled_mask,
        0xFF ^ (1 << 3)
    );
}

#[test]
fn event_sink_noop_and_recording_work() {
    const { assert!(!NoopSink::ENABLED) };
    const { assert!(RecordingSink::ENABLED) };

    let mut noop = NoopSink;
    noop.emit(GameEvent::PhaseStarted {
        seat: Seat(0),
        phase: Phase::Prepare,
    });
    noop.emit_with(|| panic!("NoopSink::emit_with must never evaluate payload closure"));

    let mut rec = RecordingSink::default();
    rec.emit(GameEvent::PhaseStarted {
        seat: Seat(0),
        phase: Phase::Prepare,
    });
    rec.emit_with(|| GameEvent::PhaseEnded {
        seat: Seat(0),
        phase: Phase::Prepare,
    });
    assert_eq!(rec.events().len(), 2);
}

#[test]
fn pure_uncached_queries_compute_distance_attack_range_hand_limit_and_virtual_color() {
    let mut state = GameState::new_match(MatchConfig::standard_eight_player(), 7);

    // Alive seats 0..8: circular distance between 0 and 7 is 1, 0 and 4 is 4
    assert_eq!(alive_seats_in_order(&state, Seat(0)).len(), 8);
    assert_eq!(distance(&state, Seat(0), Seat(1)), Some(1));
    assert_eq!(distance(&state, Seat(0), Seat(7)), Some(1));
    assert_eq!(distance(&state, Seat(0), Seat(4)), Some(4));
    assert_eq!(distance(&state, Seat(0), Seat(0)), Some(0));

    // Kill seat 1: distance from 0 to 2 shrinks from 2 to 1 immediately (uncached!)
    state.players[1].alive = false;
    assert_eq!(distance(&state, Seat(0), Seat(2)), Some(1));
    assert_eq!(distance(&state, Seat(0), Seat(1)), None);

    // Equip DefensiveHorse (+1) on seat 2: distance 0 -> 2 becomes 2
    let jing = find_card(CardKind::Jueying, None);
    state.force_place_card_for_setup(
        jing,
        Zone::EquipmentZone(Seat(2), EquipSlot::DefensiveHorse),
    );
    assert_eq!(distance(&state, Seat(0), Seat(2)), Some(2));
    assert!(!in_attack_range(&state, Seat(0), Seat(2)));

    // Equip OffensiveHorse (-1) on seat 0: distance 0 -> 2 drops back to 1 (min 1)
    let chitu = find_card(CardKind::Chitu, None);
    state.force_place_card_for_setup(
        chitu,
        Zone::EquipmentZone(Seat(0), EquipSlot::OffensiveHorse),
    );
    assert_eq!(distance(&state, Seat(0), Seat(2)), Some(1));
    assert!(in_attack_range(&state, Seat(0), Seat(2)));

    // Equip KylinBow (range 5) on seat 0
    assert_eq!(attack_range(&state, Seat(0)), 1);
    let kylin = find_card(CardKind::KylinBow, None);
    state.force_place_card_for_setup(kylin, Zone::EquipmentZone(Seat(0), EquipSlot::Weapon));
    assert_eq!(attack_range(&state, Seat(0)), 5);
    assert!(in_attack_range(&state, Seat(0), Seat(4)));

    // ZhugeCrossbow gives unlimited slash limit
    assert_eq!(slash_limit(&state, Seat(0)), Some(1));
    let crossbow = find_card(CardKind::ZhugeCrossbow, None);
    state.force_place_card_for_setup(crossbow, Zone::EquipmentZone(Seat(0), EquipSlot::Weapon));
    assert_eq!(slash_limit(&state, Seat(0)), None);

    // Hand limit and exempt cards
    state.players[0].hp = 3;
    state.players[0].hand_limit_turn_delta = 1;
    assert_eq!(max_hand_size(&state, Seat(0)), 4);
    let slash_a = find_card(CardKind::Slash, Some(Suit::Spade));
    let slash_b = find_card(CardKind::Slash, Some(Suit::Heart));
    state.force_place_card_for_setup(slash_a, Zone::Hand(Seat(0)));
    state.force_place_card_for_setup(slash_b, Zone::Hand(Seat(0)));
    let base_count = countable_hand_size(&state, Seat(0));
    state.players[0].exempt_from_hand_limit.insert(slash_a);
    assert_eq!(countable_hand_size(&state, Seat(0)), base_count - 1);

    // Virtual card color (Spear rules: 2 red -> Red, 2 black -> Black, red+black -> Colorless)
    let red1 = find_card(CardKind::Peach, Some(Suit::Heart));
    let red2 = find_card(CardKind::Jink, Some(Suit::Diamond));
    let blk1 = find_card(CardKind::Slash, Some(Suit::Spade));
    let blk2 = find_card(CardKind::Slash, Some(Suit::Club));
    assert_eq!(virtual_card_color(&[]), CardColor::Colorless);
    assert_eq!(virtual_card_color(&[red1, red2]), CardColor::Red);
    assert_eq!(virtual_card_color(&[blk1, blk2]), CardColor::Black);
    assert_eq!(virtual_card_color(&[red1, blk1]), CardColor::Colorless);
}
