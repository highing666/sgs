import { describe, expect, it } from "vitest";

import type {
  CardView,
  PlayerView,
  SeatPublicView,
  UsableSkillHint,
} from "../generated/protocol";
import {
  buildActionForSkillHint,
  canConfirmSkillHint,
  canRecastSkillHint,
  getCardSelectionMaxForSkillHint,
  getEffectiveMaxTargets,
  getEligibleTargetsForSkillHint,
  isCardSelectableForSkillHint,
} from "./playSkillHint";

function makeCard(
  id: number,
  kind: CardView["kind"],
  suit: CardView["suit"],
  rank = 7,
): CardView {
  const color = suit === "Heart" || suit === "Diamond" ? "Red" : "Black";
  return { id, kind, suit, color, rank };
}

function makeSeat(
  seat: number,
  overrides: Partial<SeatPublicView> = {},
): SeatPublicView {
  return {
    seat,
    role: seat === 0 ? "Lord" : null,
    general: 0,
    kingdom: "Wei",
    gender: "Male",
    hp: 4,
    max_hp: 4,
    alive: true,
    hand_count: 2,
    equips: {
      weapon: null,
      armor: null,
      offensive_horse: null,
      defensive_horse: null,
    },
    judge_zone: [],
    special_piles: [],
    chained: false,
    turned_over: false,
    drunk: false,
    skills_sealed: false,
    hand_cards_banned: false,
    max_hand_size: 4,
    distance_from_me: seat === 0 ? 0 : 1,
    in_my_attack_range: seat !== 0,
    ...overrides,
  };
}

function makeView(
  myHand: CardView[],
  seatOverrides: Record<number, Partial<SeatPublicView>> = {},
): PlayerView {
  return {
    match_id: 1,
    frame_seq: 1,
    turn_count: 1,
    round: 1,
    status: "Playing",
    result: null,
    active_turn_seat: 0,
    active_phase: "Play",
    draw_pile_count: 100,
    discard_pile_count: 0,
    discard_pile_top: [],
    processing_zone: [],
    active_decision: { seat: 0, prompt_id: 1, prompt_label: "PlayPhase" },
    seats: Array.from({ length: 8 }, (_, idx) =>
      makeSeat(idx, seatOverrides[idx] ?? {}),
    ) as PlayerView["seats"],
    viewer_seat: 0,
    my_role: "Lord",
    my_hand: myHand,
    my_prompt: null,
  };
}

function makeHint(overrides: Partial<UsableSkillHint> = {}): UsableSkillHint {
  return {
    skill_id: "Wusheng",
    source: "General",
    equip_slot: null,
    wire_kind: "UseCard",
    output_kind: "Slash",
    eligible_cards: [],
    min_cards: 1,
    max_cards: 1,
    card_count_rule: "Fixed",
    same_suit: false,
    valid_targets: [],
    secondary_valid_targets: [],
    min_targets: 1,
    max_targets: 1,
    card_target_cap_override: null,
    ordered_targets: false,
    can_recast: false,
    range_bypass: "Never",
    range_bypass_targets: [],
    options: [],
    ...overrides,
  };
}

describe("playSkillHint structured-hint evaluator", () => {
  it("evaluates AnyCardDiamond range bypass for Wusheng (Diamond unlocks out-of-range, Heart does not)", () => {
    const heart = makeCard(10, "Jink", "Heart", 5);
    const diamond = makeCard(11, "Peach", "Diamond", 12);
    const view = makeView([heart, diamond]);
    const hint = makeHint({
      skill_id: "Wusheng",
      eligible_cards: [10, 11],
      valid_targets: [1],
      range_bypass: "AnyCardDiamond",
      range_bypass_targets: [4],
    });

    // Heart card -> only in-range target 1
    expect([
      ...getEligibleTargetsForSkillHint(hint, view, 0, [10], [], null),
    ]).toEqual([1]);
    expect(canConfirmSkillHint(hint, view, 0, [10], [4], null)).toBe(false);
    expect(canConfirmSkillHint(hint, view, 0, [10], [1], null)).toBe(true);

    // Diamond card -> unlocks range_bypass_targets [4]
    expect([
      ...getEligibleTargetsForSkillHint(hint, view, 0, [11], [], null),
    ]).toEqual([1, 4]);
    expect(canConfirmSkillHint(hint, view, 0, [11], [4], null)).toBe(true);
  });

  it("evaluates AllCardsRed and Always range bypass for Spear (Zhaxiang vs Tianyi Won vs Not Won)", () => {
    const red1 = makeCard(20, "Jink", "Heart", 4);
    const red2 = makeCard(21, "Peach", "Diamond", 12);
    const black1 = makeCard(22, "Slash", "Spade", 7);
    const view = makeView([red1, red2, black1]);

    // Zhaxiang active -> AllCardsRed
    const zhaxiangHint = makeHint({
      skill_id: "Spear",
      source: "Equipment",
      equip_slot: "Weapon",
      eligible_cards: [20, 21, 22],
      min_cards: 2,
      max_cards: 2,
      valid_targets: [1],
      range_bypass: "AllCardsRed",
      range_bypass_targets: [4],
    });
    expect([
      ...getEligibleTargetsForSkillHint(zhaxiangHint, view, 0, [20, 21], [], null),
    ]).toEqual([1, 4]);
    expect(canConfirmSkillHint(zhaxiangHint, view, 0, [20, 21], [4], null)).toBe(
      true,
    );
    expect([
      ...getEligibleTargetsForSkillHint(zhaxiangHint, view, 0, [20, 22], [], null),
    ]).toEqual([1]);
    expect(canConfirmSkillHint(zhaxiangHint, view, 0, [20, 22], [4], null)).toBe(
      false,
    );

    // Tianyi NOT won -> Never
    const noBypassHint = makeHint({
      ...zhaxiangHint,
      range_bypass: "Never",
      range_bypass_targets: [],
    });
    expect([
      ...getEligibleTargetsForSkillHint(noBypassHint, view, 0, [20, 21], [], null),
    ]).toEqual([1]);

    // Tianyi Won -> Always
    const alwaysHint = makeHint({
      ...zhaxiangHint,
      range_bypass: "Always",
      range_bypass_targets: [4],
      max_targets: 2,
    });
    expect([
      ...getEligibleTargetsForSkillHint(alwaysHint, view, 0, [20, 22], [], null),
    ]).toEqual([1, 4]);
    expect(canConfirmSkillHint(alwaysHint, view, 0, [20, 22], [1, 4], null)).toBe(
      true,
    );
  });

  it("applies card_target_cap_override for Halberd + Wusheng sole Hand card vs Red Equip", () => {
    const soleHand = makeCard(30, "Jink", "Heart", 5);
    const chitu = makeCard(31, "Chitu", "Heart", 5);
    const view = makeView([soleHand], {
      0: {
        equips: {
          weapon: makeCard(32, "Halberd", "Diamond", 12),
          armor: null,
          offensive_horse: chitu,
          defensive_horse: null,
        },
      },
    });
    const hint = makeHint({
      skill_id: "Wusheng",
      eligible_cards: [30, 31],
      valid_targets: [1, 2, 3],
      max_targets: 1,
      card_target_cap_override: { card_id: 30, max_targets: 3 },
    });

    expect(getEffectiveMaxTargets(hint, [30])).toBe(3);
    expect(getEffectiveMaxTargets(hint, [31])).toBe(1);
    expect(canConfirmSkillHint(hint, view, 0, [30], [1, 2, 3], null)).toBe(true);
    expect(canConfirmSkillHint(hint, view, 0, [31], [1, 2], null)).toBe(false);
    expect(canConfirmSkillHint(hint, view, 0, [31], [1], null)).toBe(true);
  });

  it("enforces TargetHandDiff for Dimeng (diff === 0 blocks cards; unreachable pairs excluded)", () => {
    const c1 = makeCard(40, "Slash", "Spade", 7);
    const c2 = makeCard(41, "Jink", "Heart", 2);
    const view = makeView([c1, c2], {
      1: { hand_count: 3 },
      2: { hand_count: 3 },
      3: { hand_count: 1 },
      4: { hand_count: 0 },
      5: { hand_count: 0 },
    });
    const hint = makeHint({
      skill_id: "Dimeng",
      wire_kind: "UseActiveSkill",
      output_kind: null,
      eligible_cards: [40, 41],
      min_cards: 0,
      max_cards: 2,
      card_count_rule: "TargetHandDiff",
      valid_targets: [1, 2, 3, 4, 5],
      min_targets: 2,
      max_targets: 2,
    });

    // diff === 0 (seat 1 & seat 2 both have 3 cards): card selection blocked, 0 cards confirms
    expect(getCardSelectionMaxForSkillHint(hint, view, [1, 2])).toBe(0);
    expect(isCardSelectableForSkillHint(hint, c1, view, 0, [], [1, 2], null)).toBe(
      false,
    );
    expect(canConfirmSkillHint(hint, view, 0, [], [1, 2], null)).toBe(true);
    expect(canConfirmSkillHint(hint, view, 0, [40], [1, 2], null)).toBe(false);

    // seat 4 (0 hand) cannot pair with seat 5 (0 hand), nor seat 1 (diff 3 > budget 2)
    const after4 = getEligibleTargetsForSkillHint(hint, view, 0, [], [4], null);
    expect(after4.has(4)).toBe(true);
    expect(after4.has(3)).toBe(true); // diff = 1 <= 2, sum = 1 > 0
    expect(after4.has(5)).toBe(false); // sum = 0
    expect(after4.has(1)).toBe(false); // diff = 3 > 2
  });

  it("enforces asymmetric ordered targets for Lijian (slot 1 vs slot 2)", () => {
    const c1 = makeCard(50, "Slash", "Spade", 7);
    const view = makeView([c1]);
    const hint = makeHint({
      skill_id: "Lijian",
      wire_kind: "UseActiveSkill",
      output_kind: null,
      eligible_cards: [50],
      valid_targets: [2], // non-Kongcheng male
      secondary_valid_targets: [1], // Kongcheng Zhuge Liang can only be slot 2!
      ordered_targets: true,
      min_targets: 2,
      max_targets: 2,
    });

    // Before selecting slot 1: ONLY slot 1 (seat 2) is targetable
    expect([
      ...getEligibleTargetsForSkillHint(hint, view, 0, [50], [], null),
    ]).toEqual([2]);
    // After selecting slot 1 (seat 2): slot 1 (for deselect) + slot 2 (seat 1) are targetable
    expect([
      ...getEligibleTargetsForSkillHint(hint, view, 0, [50], [2], null),
    ]).toEqual([2, 1]);
    expect(canConfirmSkillHint(hint, view, 0, [50], [2, 1], null)).toBe(true);
    expect(canConfirmSkillHint(hint, view, 0, [50], [1, 2], null)).toBe(false);
  });

  it("evaluates per-mode SkillOptionHint for Guose, same_suit for Luanji, and can_recast for Lianhuan", () => {
    const d1 = makeCard(60, "Jink", "Diamond", 5);
    const h1 = makeCard(61, "Peach", "Heart", 3);
    const h2 = makeCard(62, "Jink", "Heart", 2);
    const cl = makeCard(63, "Slash", "Club", 9);
    const view = makeView([d1, h1, h2, cl]);

    // Guose: mode 0 has empty hand card (under Hand Ban -> only mode 1 in options)
    const guoseHint = makeHint({
      skill_id: "Guose",
      wire_kind: "UseActiveSkill",
      output_kind: null,
      eligible_cards: [60],
      valid_targets: [1],
      options: [{ option: 1, eligible_cards: [60], valid_targets: [1] }],
    });
    expect(buildActionForSkillHint(guoseHint, [60], [1], null)).toEqual({
      type: "UseActiveSkill",
      skill_id: "Guose",
      cards: [60],
      targets: [1],
      option: 1,
    });

    // Luanji same_suit
    const luanjiHint = makeHint({
      skill_id: "Luanji",
      output_kind: "ArcheryAttack",
      eligible_cards: [60, 61, 62],
      min_cards: 2,
      max_cards: 2,
      same_suit: true,
      min_targets: 0,
      max_targets: 0,
    });
    expect(isCardSelectableForSkillHint(luanjiHint, d1, view, 0, [61], [], null)).toBe(
      false,
    );
    expect(isCardSelectableForSkillHint(luanjiHint, h2, view, 0, [61], [], null)).toBe(
      true,
    );
    expect(canConfirmSkillHint(luanjiHint, view, 0, [61, 62], [], null)).toBe(
      true,
    );

    // Lianhuan can_recast
    const lianhuanHint = makeHint({
      skill_id: "Lianhuan",
      output_kind: "IronChain",
      eligible_cards: [63],
      valid_targets: [1, 2],
      min_targets: 1,
      max_targets: 2,
      can_recast: true,
    });
    expect(canRecastSkillHint(lianhuanHint, [63], null)).toBe(true);
    expect(buildActionForSkillHint(lianhuanHint, [63], [], null, true)).toEqual({
      type: "UseCard",
      cards: [63],
      targets: [],
      as_card: "IronChain",
      recast: true,
      skill_id: "Lianhuan",
    });
  });
});
