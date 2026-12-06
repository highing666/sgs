import { describe, expect, it } from "vitest";

import type {
  CardView,
  PlayerView,
  Prompt,
  SeatPublicView,
  UsableSkillHint,
} from "../generated/protocol";
import { useTableStore } from "../store/useTableStore";
import {
  applyActionRejected,
  buildConfirmAction,
  buildEndPlayPhaseAction,
  buildPassAction,
  buildPickGeneralAction,
  buildPickZoneCardAction,
  buildRecastAction,
  buildSelectOptionAction,
  buildTriggerSkillAction,
  clearActionError,
  clearPromptDraft,
  createPromptSessionState,
  derivePromptViewModel,
  guanxingMoveCard,
  selectSkillOption,
  syncPromptSession,
  toggleCard,
  toggleDistributeAssignment,
  toggleSkill,
  toggleTarget,
} from "./promptSession";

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
  overrides: Partial<PlayerView> = {},
  seatOverrides: Record<number, Partial<SeatPublicView>> = {},
): PlayerView {
  const prompt = overrides.my_prompt ?? null;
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
    active_decision: prompt
      ? { seat: prompt.seat, prompt_id: prompt.id, prompt_label: prompt.kind.type }
      : null,
    seats: Array.from({ length: 8 }, (_, idx) =>
      makeSeat(idx, seatOverrides[idx] ?? {}),
    ) as PlayerView["seats"],
    viewer_seat: 0,
    my_role: "Lord",
    my_hand: [],
    my_prompt: null,
    ...overrides,
  };
}

export function makeSkillHint(
  overrides: Partial<UsableSkillHint> = {},
): UsableSkillHint {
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

function startSession(prompt: Prompt | null) {
  return syncPromptSession(createPromptSessionState(), prompt);
}

describe("PromptSession — PlayPhase physical cards, Collateral 2-step, Recast, ActionRejected & prompt_id reset", () => {
  it("handles physical cards: 0-target, single-target, multi-target IronChain + Recast, and EndPlayPhase", () => {
    const view = makeView({
      my_hand: [
        makeCard(10, "Peach", "Heart", 4),
        makeCard(11, "Slash", "Spade", 7),
        makeCard(12, "IronChain", "Spade", 11),
        makeCard(13, "Jink", "Diamond", 2),
      ],
      my_prompt: {
        id: 101,
        seat: 0,
        kind: {
          type: "PlayPhase",
          playable_cards: [
            {
              card_id: 10,
              min_targets: 0,
              max_targets: 0,
              valid_targets: [],
              secondary_targets: [],
              can_recast: false,
            },
            {
              card_id: 11,
              min_targets: 1,
              max_targets: 1,
              valid_targets: [1, 7],
              secondary_targets: [],
              can_recast: false,
            },
            {
              card_id: 12,
              min_targets: 1,
              max_targets: 2,
              valid_targets: [1, 2, 3],
              secondary_targets: [],
              can_recast: true,
            },
          ],
          usable_skills: [],
        },
      },
    });

    let state = startSession(view.my_prompt);
    let vm = derivePromptViewModel(view, state);

    expect([...vm.selectableHandIds]).toEqual([10, 11, 12]);
    expect(vm.selectableHandIds.has(13)).toBe(false);
    expect(vm.canConfirm).toBe(false);
    expect(vm.canRecast).toBe(false);
    expect(vm.canEndPlayPhase).toBe(true);
    expect(buildEndPlayPhaseAction(view)).toEqual({
      promptId: 101,
      action: { type: "EndPlayPhase" },
    });

    // Unplayable card click is ignored
    state = toggleCard(view, state, 13);
    expect(state.selectedCardIds).toEqual([]);

    // 0-target Peach immediately confirms
    state = toggleCard(view, state, 10);
    vm = derivePromptViewModel(view, state);
    expect(vm.canConfirm).toBe(true);
    expect(vm.targetableSeats.size).toBe(0);
    expect(buildConfirmAction(view, state)).toEqual({
      promptId: 101,
      action: {
        type: "UseCard",
        cards: [10],
        targets: [],
        as_card: null,
        recast: false,
        skill_id: null,
      },
    });

    // Switch to IronChain (multi-target + recast)
    state = toggleCard(view, state, 12);
    vm = derivePromptViewModel(view, state);
    expect(vm.canConfirm).toBe(false);
    expect(vm.canRecast).toBe(true);
    expect([...vm.targetableSeats]).toEqual([1, 2, 3]);
    expect(buildRecastAction(view, state)).toEqual({
      promptId: 101,
      action: {
        type: "UseCard",
        cards: [12],
        targets: [],
        as_card: null,
        recast: true,
        skill_id: null,
      },
    });

    // Select 2 targets for IronChain
    state = toggleTarget(view, state, 1);
    state = toggleTarget(view, state, 2);
    vm = derivePromptViewModel(view, state);
    expect(vm.canConfirm).toBe(true);
    expect(buildConfirmAction(view, state)).toEqual({
      promptId: 101,
      action: {
        type: "UseCard",
        cards: [12],
        targets: [1, 2],
        as_card: null,
        recast: false,
        skill_id: null,
      },
    });

    // Switching to another physical card (Slash) resets selectedTargets
    state = toggleCard(view, state, 11);
    expect(state.selectedCardIds).toEqual([11]);
    expect(state.selectedTargets).toEqual([]);
  });

  it("handles Collateral 2-step ordered target selection, step banners, deselection, and holder switch", () => {
    const view = makeView({
      my_hand: [makeCard(20, "Collateral", "Club", 12)],
      my_prompt: {
        id: 102,
        seat: 0,
        kind: {
          type: "PlayPhase",
          playable_cards: [
            {
              card_id: 20,
              min_targets: 2,
              max_targets: 2,
              valid_targets: [1, 3],
              secondary_targets: [
                { weapon_holder: 1, valid_slash_targets: [2] },
                { weapon_holder: 3, valid_slash_targets: [4, 5] },
              ],
              can_recast: false,
            },
          ],
          usable_skills: [],
        },
      },
    });

    let state = startSession(view.my_prompt);
    state = toggleCard(view, state, 20);
    let vm = derivePromptViewModel(view, state);

    // Step 1: only weapon holders [1, 3] are targetable
    expect([...vm.targetableSeats]).toEqual([1, 3]);
    expect(vm.showOrderedTargetBadges).toBe(true);
    expect(vm.canConfirm).toBe(false);
    expect(vm.banner).toContain("第 1 步");

    // Clicking non-holder seat 4 is ignored in step 1
    state = toggleTarget(view, state, 4);
    expect(state.selectedTargets).toEqual([]);

    // Pick holder 3 -> step 2 unlocks holder 3 (for deselect) + victims [4, 5]
    state = toggleTarget(view, state, 3);
    vm = derivePromptViewModel(view, state);
    expect(vm.orderedTargets).toEqual([3]);
    expect([...vm.targetableSeats]).toEqual([3, 4, 5]);
    expect(vm.banner).toContain("第 2 步");
    expect(vm.canConfirm).toBe(false);

    // Pick victim 4 -> ready to confirm [3, 4]
    state = toggleTarget(view, state, 4);
    vm = derivePromptViewModel(view, state);
    expect(vm.orderedTargets).toEqual([3, 4]);
    expect(vm.canConfirm).toBe(true);
    expect(buildConfirmAction(view, state)).toEqual({
      promptId: 102,
      action: {
        type: "UseCard",
        cards: [20],
        targets: [3, 4],
        as_card: null,
        recast: false,
        skill_id: null,
      },
    });

    // Clicking another weapon holder (seat 1) while 2 targets selected switches holder cleanly
    state = toggleTarget(view, state, 1);
    expect(state.selectedTargets).toEqual([1]);
    vm = derivePromptViewModel(view, state);
    expect([...vm.targetableSeats]).toEqual([1, 2]);

    // Clicking holder 1 again resets to empty
    state = toggleTarget(view, state, 1);
    expect(state.selectedTargets).toEqual([]);
  });

  it("recovers cleanly from ActionRejected without locking draft, and auto-resets on prompt_id change", () => {
    const view1 = makeView({
      my_hand: [makeCard(31, "Slash", "Spade", 7)],
      my_prompt: {
        id: 701,
        seat: 0,
        kind: {
          type: "PlayPhase",
          playable_cards: [
            {
              card_id: 31,
              min_targets: 1,
              max_targets: 1,
              valid_targets: [1, 7],
              secondary_targets: [],
              can_recast: false,
            },
          ],
          usable_skills: [],
        },
      },
    });

    let state = startSession(view1.my_prompt);
    state = toggleCard(view1, state, 31);
    state = toggleTarget(view1, state, 1);

    // ActionRejected preserves selection so user can immediately adjust target
    state = applyActionRejected(state, 701, "目标不合法：仁王盾免疫黑色杀");
    expect(state.actionError).toBe("目标不合法：仁王盾免疫黑色杀");
    expect(state.selectedCardIds).toEqual([31]);
    expect(state.selectedTargets).toEqual([1]);

    // Stale ActionRejected with mismatched prompt_id is ignored and does not overwrite current error
    const afterStale = applyActionRejected(state, 700, "过期请求的错误");
    expect(afterStale).toBe(state);
    expect(afterStale.actionError).toBe("目标不合法：仁王盾免疫黑色杀");

    // User switches target to 7 and can confirm immediately
    state = toggleTarget(view1, state, 7);
    expect(state.selectedTargets).toEqual([7]);
    expect(buildConfirmAction(view1, state)).toEqual({
      promptId: 701,
      action: {
        type: "UseCard",
        cards: [31],
        targets: [7],
        as_card: null,
        recast: false,
        skill_id: null,
      },
    });

    // Clear error explicitly
    state = clearActionError(state);
    expect(state.actionError).toBeNull();

    // Clear draft explicitly
    state = clearPromptDraft(state, view1.my_prompt);
    expect(state.selectedCardIds).toEqual([]);
    expect(state.selectedTargets).toEqual([]);

    // Same prompt_id sync preserves draft; new prompt_id auto-resets draft + error
    state = toggleCard(view1, state, 31);
    state = applyActionRejected(state, 701, "err");
    const sameSynced = syncPromptSession(state, view1.my_prompt);
    expect(sameSynced.selectedCardIds).toEqual([31]);
    expect(sameSynced.actionError).toBe("err");

    const nextPrompt: Prompt = { ...view1.my_prompt!, id: 702 };
    const resetSynced = syncPromptSession(state, nextPrompt);
    expect(resetSynced.promptId).toBe(702);
    expect(resetSynced.selectedCardIds).toEqual([]);
    expect(resetSynced.selectedTargets).toEqual([]);
    expect(resetSynced.actionError).toBeNull();
  });
});

describe("PromptSession — PlayPhase skills, structured hints, and Equipment Zone arbitration", () => {
  it("arbitrates Equipment Zone Weapon slot between Spear skill and Zhiheng card input", () => {
    const view = makeView(
      {
        my_hand: [
          makeCard(41, "Jink", "Heart", 5),
          makeCard(42, "Peach", "Diamond", 12),
        ],
        my_prompt: {
          id: 201,
          seat: 0,
          kind: {
            type: "PlayPhase",
            playable_cards: [],
            usable_skills: [
              makeSkillHint({
                skill_id: "Spear",
                source: "Equipment",
                equip_slot: "Weapon",
                wire_kind: "UseCard",
                output_kind: "Slash",
                eligible_cards: [41, 42],
                min_cards: 2,
                max_cards: 2,
                valid_targets: [1, 7],
                min_targets: 1,
                max_targets: 1,
              }),
              makeSkillHint({
                skill_id: "Zhiheng",
                source: "General",
                wire_kind: "UseActiveSkill",
                output_kind: null,
                eligible_cards: [41, 42, 50],
                min_cards: 1,
                max_cards: 3,
                valid_targets: [],
                min_targets: 0,
                max_targets: 0,
              }),
            ],
          },
        },
      },
      {
        0: {
          general: 17,
          equips: {
            weapon: makeCard(50, "Spear", "Spade", 12),
            armor: null,
            offensive_horse: null,
            defensive_horse: null,
          },
        },
      },
    );

    let state = startSession(view.my_prompt);
    let vm = derivePromptViewModel(view, state);

    // Idle: Weapon advertises Spear skill; Spear card #50 is NOT selectable as card input
    expect(vm.usableEquipSkills).toEqual([
      { slot: "Weapon", skillId: "Spear", active: false },
    ]);
    expect(vm.selectableEquipIds.size).toBe(0);
    expect(vm.generalPlaySkills.map((s) => s.skill_id)).toEqual(["Zhiheng"]);

    // Activate Zhiheng: Spear skill binding disappears; Spear card #50 becomes selectable equip card!
    state = toggleSkill(view, state, "Zhiheng");
    vm = derivePromptViewModel(view, state);
    expect(vm.usableEquipSkills).toEqual([]);
    expect([...vm.selectableEquipIds]).toEqual([50]);
    expect([...vm.selectableHandIds]).toEqual([41, 42]);

    state = toggleCard(view, state, 50);
    state = toggleCard(view, state, 41);
    expect(buildConfirmAction(view, state)).toEqual({
      promptId: 201,
      action: {
        type: "UseActiveSkill",
        skill_id: "Zhiheng",
        cards: [50, 41],
        targets: [],
        option: null,
      },
    });

    // Switch directly to Spear: Weapon skill binding is active, 2 hand cards + target 1 confirms UseCard
    state = toggleSkill(view, state, "Spear");
    vm = derivePromptViewModel(view, state);
    expect(vm.usableEquipSkills).toEqual([
      { slot: "Weapon", skillId: "Spear", active: true },
    ]);
    expect(vm.selectableEquipIds.size).toBe(0);
    state = toggleCard(view, state, 41);
    state = toggleCard(view, state, 42);
    state = toggleTarget(view, state, 1);
    expect(buildConfirmAction(view, state)).toEqual({
      promptId: 201,
      action: {
        type: "UseCard",
        cards: [41, 42],
        targets: [1],
        as_card: "Slash",
        recast: false,
        skill_id: "Spear",
      },
    });
  });

  it("evaluates AnyCardDiamond (Wusheng), AllCardsRed / Always / Never (Spear), and Halberd card_target_cap_override", () => {
    const heart = makeCard(10, "Jink", "Heart", 5);
    const diamond = makeCard(11, "Peach", "Diamond", 12);
    const black = makeCard(12, "Slash", "Spade", 7);
    const chitu = makeCard(13, "Chitu", "Heart", 5);

    const view = makeView(
      {
        my_hand: [heart, diamond, black],
        my_prompt: {
          id: 202,
          seat: 0,
          kind: {
            type: "PlayPhase",
            playable_cards: [],
            usable_skills: [
              makeSkillHint({
                skill_id: "Wusheng",
                eligible_cards: [10, 11, 13],
                valid_targets: [1, 2],
                max_targets: 1,
                card_target_cap_override: { card_id: 10, max_targets: 3 },
                range_bypass: "AnyCardDiamond",
                range_bypass_targets: [4],
              }),
              makeSkillHint({
                skill_id: "Spear",
                source: "Equipment",
                equip_slot: "Weapon",
                eligible_cards: [10, 11, 12],
                min_cards: 2,
                max_cards: 2,
                valid_targets: [1],
                range_bypass: "AllCardsRed",
                range_bypass_targets: [4],
              }),
            ],
          },
        },
      },
      {
        0: {
          equips: {
            weapon: makeCard(14, "Spear", "Spade", 12),
            armor: null,
            offensive_horse: chitu,
            defensive_horse: null,
          },
        },
      },
    );

    // Wusheng: Diamond unlocks out-of-range seat 4; switching to Heart prunes seat 4!
    let state = startSession(view.my_prompt);
    state = toggleSkill(view, state, "Wusheng");
    state = toggleCard(view, state, 11); // Diamond
    let vm = derivePromptViewModel(view, state);
    expect([...vm.targetableSeats]).toEqual([1, 2, 4]);
    state = toggleTarget(view, state, 4);
    expect(derivePromptViewModel(view, state).canConfirm).toBe(true);

    // Switch to Heart #10: seat 4 is no longer valid so it gets pruned, while card_target_cap_override unlocks 3 targets
    state = toggleCard(view, state, 10);
    vm = derivePromptViewModel(view, state);
    expect(state.selectedTargets).toEqual([]);
    expect([...vm.targetableSeats]).toEqual([1, 2]);
    state = toggleTarget(view, state, 1);
    state = toggleTarget(view, state, 2);
    expect(derivePromptViewModel(view, state).canConfirm).toBe(true);

    // Switch to equip Chitu #13 (max_targets drops back to 1): extra target is pruned!
    state = toggleCard(view, state, 13);
    expect(state.selectedTargets).toEqual([1]);
    expect(derivePromptViewModel(view, state).canConfirm).toBe(true);

    // Spear AllCardsRed: 2 Red cards unlock seat 4; 1 Red + 1 Black does not
    state = toggleSkill(view, state, "Spear");
    state = toggleCard(view, state, 10);
    state = toggleCard(view, state, 11);
    expect([...derivePromptViewModel(view, state).targetableSeats]).toEqual([
      1, 4,
    ]);
    state = toggleTarget(view, state, 4);
    expect(derivePromptViewModel(view, state).canConfirm).toBe(true);

    // Replace Diamond with Black -> seat 4 loses eligibility and is pruned
    state = toggleCard(view, state, 11);
    state = toggleCard(view, state, 12);
    expect(state.selectedTargets).toEqual([]);
    expect([...derivePromptViewModel(view, state).targetableSeats]).toEqual([1]);

    // Always vs Never on Spear
    const alwaysView = makeView({
      my_hand: [heart, black],
      my_prompt: {
        id: 203,
        seat: 0,
        kind: {
          type: "PlayPhase",
          playable_cards: [],
          usable_skills: [
            makeSkillHint({
              skill_id: "Spear",
              source: "Equipment",
              equip_slot: "Weapon",
              eligible_cards: [10, 12],
              min_cards: 2,
              max_cards: 2,
              valid_targets: [1],
              max_targets: 2,
              range_bypass: "Always",
              range_bypass_targets: [4],
            }),
          ],
        },
      },
    });
    let sAlways = startSession(alwaysView.my_prompt);
    sAlways = toggleSkill(alwaysView, sAlways, "Spear");
    sAlways = toggleCard(alwaysView, sAlways, 10);
    sAlways = toggleCard(alwaysView, sAlways, 12);
    sAlways = toggleTarget(alwaysView, sAlways, 1);
    sAlways = toggleTarget(alwaysView, sAlways, 4);
    expect(derivePromptViewModel(alwaysView, sAlways).canConfirm).toBe(true);
  });

  it("enforces Dimeng TargetHandDiff (diff === 0 blocks cards & prunes excess, unreachable pairs excluded)", () => {
    const c1 = makeCard(61, "Slash", "Spade", 7);
    const c2 = makeCard(62, "Jink", "Heart", 2);
    const view = makeView(
      {
        my_hand: [c1, c2],
        my_prompt: {
          id: 204,
          seat: 0,
          kind: {
            type: "PlayPhase",
            playable_cards: [],
            usable_skills: [
              makeSkillHint({
                skill_id: "Dimeng",
                wire_kind: "UseActiveSkill",
                output_kind: null,
                eligible_cards: [61, 62],
                min_cards: 0,
                max_cards: 2,
                card_count_rule: "TargetHandDiff",
                valid_targets: [1, 2, 3, 4, 5],
                min_targets: 2,
                max_targets: 2,
              }),
            ],
          },
        },
      },
      {
        1: { hand_count: 3 },
        2: { hand_count: 3 },
        3: { hand_count: 1 },
        4: { hand_count: 0 },
        5: { hand_count: 0 },
      },
    );

    let state = startSession(view.my_prompt);
    state = toggleSkill(view, state, "Dimeng");

    // Pick seat 4 (0 hand): seat 5 (sum 0) and seat 1 (diff 3 > budget 2) excluded; seat 3 (diff 1) eligible
    state = toggleTarget(view, state, 4);
    let vm = derivePromptViewModel(view, state);
    expect(vm.targetableSeats.has(3)).toBe(true);
    expect(vm.targetableSeats.has(5)).toBe(false);
    expect(vm.targetableSeats.has(1)).toBe(false);

    // Reset targets, pick seat 1 & seat 2 (diff === 0): cards blocked, confirms with 0 cards
    state = toggleTarget(view, state, 4);
    state = toggleCard(view, state, 61); // pre-selected before targets
    state = toggleTarget(view, state, 1);
    state = toggleTarget(view, state, 2);
    expect(state.selectedCardIds).toEqual([]); // excess pruned automatically!
    vm = derivePromptViewModel(view, state);
    expect(vm.selectableHandIds.size).toBe(0);
    expect(vm.canConfirm).toBe(true);
    expect(vm.banner).toContain("需弃置 0 张牌");

    // Attempting to click hand card 61 when diff === 0 is a no-op
    state = toggleCard(view, state, 61);
    expect(state.selectedCardIds).toEqual([]);
    expect(buildConfirmAction(view, state)).toEqual({
      promptId: 204,
      action: {
        type: "UseActiveSkill",
        skill_id: "Dimeng",
        cards: [],
        targets: [1, 2],
        option: null,
      },
    });
  });

  it("handles Guose per-mode SkillOptionHint, Lijian asymmetric ordered targets, Luanji same_suit, Lianhuan Recast, and Luanwu", () => {
    const d1 = makeCard(70, "Jink", "Diamond", 5);
    const h1 = makeCard(71, "Peach", "Heart", 3);
    const h2 = makeCard(72, "Jink", "Heart", 2);
    const cl = makeCard(73, "Slash", "Club", 9);

    const view = makeView({
      my_hand: [d1, h1, h2, cl],
      my_prompt: {
        id: 205,
        seat: 0,
        kind: {
          type: "PlayPhase",
          playable_cards: [],
          usable_skills: [
            makeSkillHint({
              skill_id: "Guose",
              wire_kind: "UseActiveSkill",
              output_kind: null,
              eligible_cards: [70],
              valid_targets: [1, 2],
              options: [
                { option: 0, eligible_cards: [70], valid_targets: [2] },
                { option: 1, eligible_cards: [70], valid_targets: [1] },
              ],
            }),
            makeSkillHint({
              skill_id: "Lijian",
              wire_kind: "UseActiveSkill",
              output_kind: null,
              eligible_cards: [70],
              valid_targets: [2],
              secondary_valid_targets: [1],
              ordered_targets: true,
              min_targets: 2,
              max_targets: 2,
            }),
            makeSkillHint({
              skill_id: "Luanji",
              output_kind: "ArcheryAttack",
              eligible_cards: [70, 71, 72],
              min_cards: 2,
              max_cards: 2,
              same_suit: true,
              min_targets: 0,
              max_targets: 0,
            }),
            makeSkillHint({
              skill_id: "Lianhuan",
              output_kind: "IronChain",
              eligible_cards: [73],
              valid_targets: [1, 2],
              min_targets: 1,
              max_targets: 2,
              can_recast: true,
            }),
            makeSkillHint({
              skill_id: "Luanwu",
              wire_kind: "UseActiveSkill",
              output_kind: null,
              eligible_cards: [],
              min_cards: 0,
              max_cards: 0,
              valid_targets: [],
              min_targets: 0,
              max_targets: 0,
            }),
          ],
        },
      },
    });

    // Guose: default mode 0 targets [2]; switching to mode 1 targets [1] and clears draft
    let state = startSession(view.my_prompt);
    state = toggleSkill(view, state, "Guose");
    let vm = derivePromptViewModel(view, state);
    expect(vm.activePlaySkillOptions.map((o) => o.option)).toEqual([0, 1]);
    expect([...vm.targetableSeats]).toEqual([2]);

    state = selectSkillOption(view, state, 1);
    vm = derivePromptViewModel(view, state);
    expect([...vm.targetableSeats]).toEqual([1]);
    state = toggleCard(view, state, 70);
    state = toggleTarget(view, state, 1);
    expect(buildConfirmAction(view, state)).toEqual({
      promptId: 205,
      action: {
        type: "UseActiveSkill",
        skill_id: "Guose",
        cards: [70],
        targets: [1],
        option: 1,
      },
    });

    // Lijian asymmetric ordered targets: slot 1 = [2], slot 2 = [1]
    state = toggleSkill(view, state, "Lijian");
    state = toggleCard(view, state, 70);
    expect([...derivePromptViewModel(view, state).targetableSeats]).toEqual([2]);
    state = toggleTarget(view, state, 1); // illegal as slot 1 -> ignored
    expect(state.selectedTargets).toEqual([]);
    state = toggleTarget(view, state, 2);
    expect([...derivePromptViewModel(view, state).targetableSeats]).toEqual([
      2, 1,
    ]);
    state = toggleTarget(view, state, 1);
    expect(derivePromptViewModel(view, state).showOrderedTargetBadges).toBe(
      true,
    );
    expect(buildConfirmAction(view, state)).toEqual({
      promptId: 205,
      action: {
        type: "UseActiveSkill",
        skill_id: "Lijian",
        cards: [70],
        targets: [2, 1],
        option: null,
      },
    });
    // Deselecting slot 1 (seat 2) when slot 2 (seat 1) is NOT legal in slot 1 resets targets to []
    state = toggleTarget(view, state, 2);
    expect(state.selectedTargets).toEqual([]);

    // Luanji same_suit: selecting Heart #71 disables Diamond #70 and enables Heart #72
    state = toggleSkill(view, state, "Luanji");
    state = toggleCard(view, state, 71);
    vm = derivePromptViewModel(view, state);
    expect(vm.selectableHandIds.has(70)).toBe(false);
    expect(vm.selectableHandIds.has(72)).toBe(true);
    state = toggleCard(view, state, 72);
    expect(buildConfirmAction(view, state)).toEqual({
      promptId: 205,
      action: {
        type: "UseCard",
        cards: [71, 72],
        targets: [],
        as_card: "ArcheryAttack",
        recast: false,
        skill_id: "Luanji",
      },
    });

    // Lianhuan Recast
    state = toggleSkill(view, state, "Lianhuan");
    state = toggleCard(view, state, 73);
    expect(derivePromptViewModel(view, state).canRecast).toBe(true);
    expect(buildRecastAction(view, state)).toEqual({
      promptId: 205,
      action: {
        type: "UseCard",
        cards: [73],
        targets: [],
        as_card: "IronChain",
        recast: true,
        skill_id: "Lianhuan",
      },
    });

    // Luanwu 0-card 0-target atomic confirm
    state = toggleSkill(view, state, "Luanwu");
    expect(derivePromptViewModel(view, state).canConfirm).toBe(true);
    expect(buildConfirmAction(view, state)).toEqual({
      promptId: 205,
      action: {
        type: "UseActiveSkill",
        skill_id: "Luanwu",
        cards: [],
        targets: [],
        option: null,
      },
    });
  });
});

describe("PromptSession — RespondCard, SelectCards (Discard / AmazingGrace / Retrial), and SelectTargets", () => {
  it("handles RespondCard Use/Respond/Discard, NullifyContext, DyingContext, Kanpo/Jijiu/Spear conversions, Hand Ban, and Pass", () => {
    // 1. NullifyContext + Kanpo + Pass
    const nullifyView = makeView({
      my_hand: [
        makeCard(71, "Slash", "Spade", 8),
        makeCard(72, "Nullification", "Heart", 13),
      ],
      my_prompt: {
        id: 301,
        seat: 0,
        kind: {
          type: "RespondCard",
          respond_kind: "Use",
          reason: "Nullification",
          required_cards: ["Nullification"],
          selectable_cards: [72],
          usable_skills: [
            {
              skill_id: "Kanpo",
              source: "General",
              equip_slot: null,
              output_kind: "Nullification",
              card_count: 1,
              eligible_cards: [71],
            },
          ],
          min_count: 1,
          max_count: 1,
          allow_pass: true,
          nullify_ctx: {
            trick_kind: "ExNihilo",
            target_seat: 2,
            depth: 2,
            currently_effective: false,
          },
          dying_ctx: null,
          source_seat: 2,
          target_seat: 2,
        },
      },
    });

    let state = startSession(nullifyView.my_prompt);
    let vm = derivePromptViewModel(nullifyView, state);
    expect(vm.respondKind).toBe("Use");
    expect(vm.nullifyCtx?.depth).toBe(2);
    expect([...vm.selectableHandIds]).toEqual([72]);
    expect(vm.canPass).toBe(true);
    expect(buildPassAction(nullifyView, state)).toEqual({
      promptId: 301,
      action: { type: "Pass" },
    });

    // Activate Kanpo -> Black Slash #71 becomes selectable, #72 is not
    state = toggleSkill(nullifyView, state, "Kanpo");
    vm = derivePromptViewModel(nullifyView, state);
    expect([...vm.selectableHandIds]).toEqual([71]);
    state = toggleCard(nullifyView, state, 71);
    expect(buildConfirmAction(nullifyView, state)).toEqual({
      promptId: 301,
      action: {
        type: "SubmitResponse",
        cards: [71],
        as_card: "Nullification",
        skill_id: "Kanpo",
      },
    });

    // 2. DyingContext + Jijiu Red Equip under Hand Ban (hand cards excluded, equip allowed!)
    const dyingView = makeView(
      {
        my_hand: [
          makeCard(73, "Alcohol", "Spade", 9),
          makeCard(74, "Peach", "Heart", 4),
        ],
        my_prompt: {
          id: 302,
          seat: 0,
          kind: {
            type: "RespondCard",
            respond_kind: "Use",
            reason: "Dying",
            required_cards: ["Peach", "Alcohol"],
            selectable_cards: [], // Hand Ban excludes hand Peach
            usable_skills: [
              {
                skill_id: "Jijiu",
                source: "General",
                equip_slot: null,
                output_kind: "Peach",
                card_count: 1,
                eligible_cards: [75], // only Red Equip Chitu
              },
            ],
            min_count: 1,
            max_count: 1,
            allow_pass: true,
            nullify_ctx: null,
            dying_ctx: {
              dying_seat: 4,
              peaches_needed: 2,
              allow_alcohol: false,
            },
            source_seat: 3,
            target_seat: 4,
          },
        },
      },
      {
        0: {
          hand_cards_banned: true,
          equips: {
            weapon: null,
            armor: null,
            offensive_horse: makeCard(75, "Chitu", "Heart", 5),
            defensive_horse: null,
          },
        },
      },
    );

    state = startSession(dyingView.my_prompt);
    vm = derivePromptViewModel(dyingView, state);
    expect(vm.selectableHandIds.size).toBe(0);
    expect(vm.dyingCtx?.allow_alcohol).toBe(false);

    state = toggleSkill(dyingView, state, "Jijiu");
    vm = derivePromptViewModel(dyingView, state);
    expect(vm.selectableHandIds.size).toBe(0);
    expect([...vm.selectableEquipIds]).toEqual([75]);
    state = toggleCard(dyingView, state, 75);
    expect(buildConfirmAction(dyingView, state)).toEqual({
      promptId: 302,
      action: {
        type: "SubmitResponse",
        cards: [75],
        as_card: "Peach",
        skill_id: "Jijiu",
      },
    });

    // 3. Respond mode + 2-card Equipment Spear conversion
    const spearView = makeView(
      {
        my_hand: [
          makeCard(76, "Jink", "Diamond", 2),
          makeCard(77, "Peach", "Heart", 7),
        ],
        my_prompt: {
          id: 303,
          seat: 0,
          kind: {
            type: "RespondCard",
            respond_kind: "Respond",
            reason: "Duel",
            required_cards: ["Slash"],
            selectable_cards: [],
            usable_skills: [
              {
                skill_id: "Spear",
                source: "Equipment",
                equip_slot: "Weapon",
                output_kind: "Slash",
                card_count: 2,
                eligible_cards: [76, 77],
              },
            ],
            min_count: 1,
            max_count: 1,
            allow_pass: false,
            nullify_ctx: null,
            dying_ctx: null,
            source_seat: 1,
            target_seat: 0,
          },
        },
      },
      {
        0: {
          equips: {
            weapon: makeCard(78, "Spear", "Spade", 12),
            armor: null,
            offensive_horse: null,
            defensive_horse: null,
          },
        },
      },
    );

    state = startSession(spearView.my_prompt);
    vm = derivePromptViewModel(spearView, state);
    expect(vm.usableEquipSkills).toEqual([
      { slot: "Weapon", skillId: "Spear", active: false },
    ]);
    expect(vm.canPass).toBe(false);
    expect(buildPassAction(spearView, state)).toBeNull();

    state = toggleSkill(spearView, state, "Spear");
    state = toggleCard(spearView, state, 76);
    expect(derivePromptViewModel(spearView, state).canConfirm).toBe(false);
    state = toggleCard(spearView, state, 77);
    expect(buildConfirmAction(spearView, state)).toEqual({
      promptId: 303,
      action: {
        type: "SubmitResponse",
        cards: [76, 77],
        as_card: "Slash",
        skill_id: "Spear",
      },
    });

    // 4. Discard mode physical response
    const discardRespondView = makeView({
      my_hand: [makeCard(79, "Slash", "Spade", 5)],
      my_prompt: {
        id: 304,
        seat: 0,
        kind: {
          type: "RespondCard",
          respond_kind: "Discard",
          reason: "Duel",
          required_cards: ["Slash"],
          selectable_cards: [79],
          usable_skills: [],
          min_count: 1,
          max_count: 1,
          allow_pass: false,
          nullify_ctx: null,
          dying_ctx: null,
          source_seat: 1,
          target_seat: 0,
        },
      },
    });
    state = startSession(discardRespondView.my_prompt);
    state = toggleCard(discardRespondView, state, 79);
    expect(buildConfirmAction(discardRespondView, state)).toEqual({
      promptId: 304,
      action: {
        type: "SubmitResponse",
        cards: [79],
        as_card: null,
        skill_id: null,
      },
    });
  });

  it("handles SelectCards across DiscardPhase (hand min/max), AmazingGrace (processing pool), and Retrial (equip + pass)", () => {
    // 1. DiscardPhase min=2, max=2
    const discardView = makeView({
      active_phase: "Discard",
      my_hand: [
        makeCard(101, "Slash", "Spade", 7),
        makeCard(102, "Jink", "Diamond", 2),
        makeCard(103, "Peach", "Heart", 9),
      ],
      my_prompt: {
        id: 601,
        seat: 0,
        kind: {
          type: "SelectCards",
          min_count: 2,
          max_count: 2,
          allow_pass: false,
          selectable_cards: [101, 102, 103],
          reason: "DiscardPhase",
          is_combinatorial: false,
        },
      },
    });

    let state = startSession(discardView.my_prompt);
    expect(derivePromptViewModel(discardView, state).canConfirm).toBe(false);
    expect(
      derivePromptViewModel(discardView, state).selectCardsCountLabel,
    ).toBe("2");
    state = toggleCard(discardView, state, 101);
    expect(derivePromptViewModel(discardView, state).canConfirm).toBe(false);
    state = toggleCard(discardView, state, 102);
    // 3rd card cannot exceed max_count=2
    state = toggleCard(discardView, state, 103);
    expect(state.selectedCardIds).toEqual([101, 102]);
    expect(buildConfirmAction(discardView, state)).toEqual({
      promptId: 601,
      action: { type: "ConfirmCards", cards: [101, 102] },
    });

    // 2. AmazingGrace external processing_zone cards
    const agView = makeView({
      my_hand: [],
      processing_zone: [
        { card: makeCard(110, "Peach", "Heart", 12), virtual_as: null },
        { card: makeCard(111, "ExNihilo", "Heart", 8), virtual_as: null },
      ],
      my_prompt: {
        id: 602,
        seat: 0,
        kind: {
          type: "SelectCards",
          min_count: 1,
          max_count: 1,
          allow_pass: false,
          selectable_cards: [110, 111],
          reason: "AmazingGrace",
          is_combinatorial: false,
        },
      },
    });
    state = startSession(agView.my_prompt);
    expect(
      derivePromptViewModel(agView, state).externalSelectableCards.map(
        (c) => c.id,
      ),
    ).toEqual([110, 111]);
    state = toggleCard(agView, state, 111);
    expect(buildConfirmAction(agView, state)).toEqual({
      promptId: 602,
      action: { type: "ConfirmCards", cards: [111] },
    });

    // 3. Retrial from Equipment Zone + Pass
    const retrialView = makeView(
      {
        my_hand: [],
        my_prompt: {
          id: 603,
          seat: 0,
          kind: {
            type: "SelectCards",
            min_count: 1,
            max_count: 1,
            allow_pass: true,
            selectable_cards: [115],
            reason: "Retrial",
            is_combinatorial: false,
          },
        },
      },
      {
        0: {
          equips: {
            weapon: null,
            armor: makeCard(115, "EightDiagram", "Spade", 2),
            offensive_horse: null,
            defensive_horse: null,
          },
        },
      },
    );
    state = startSession(retrialView.my_prompt);
    const vm = derivePromptViewModel(retrialView, state);
    expect([...vm.selectableEquipIds]).toEqual([115]);
    expect(vm.canPass).toBe(true);
    expect(buildPassAction(retrialView, state)).toEqual({
      promptId: 603,
      action: { type: "Pass" },
    });
    state = toggleCard(retrialView, state, 115);
    expect(buildConfirmAction(retrialView, state)).toEqual({
      promptId: 603,
      action: { type: "ConfirmCards", cards: [115] },
    });
  });

  it("handles SelectTargets min/max bounds, ineligible seats, ConfirmTargets, and Pass", () => {
    const view = makeView({
      my_prompt: {
        id: 604,
        seat: 0,
        kind: {
          type: "SelectTargets",
          min_count: 1,
          max_count: 2,
          allow_pass: true,
          eligible_targets: [1, 3, 5],
          reason: "Tuxi",
        },
      },
    });

    let state = startSession(view.my_prompt);
    let vm = derivePromptViewModel(view, state);
    expect([...vm.targetableSeats]).toEqual([1, 3, 5]);
    expect(vm.selectTargetsCountLabel).toBe("1~2");
    expect(vm.canConfirm).toBe(false);
    expect(vm.canPass).toBe(true);

    // Ineligible seat ignored
    state = toggleTarget(view, state, 2);
    expect(state.selectedTargets).toEqual([]);

    state = toggleTarget(view, state, 1);
    state = toggleTarget(view, state, 5);
    // Max 2 blocks 3rd target
    state = toggleTarget(view, state, 3);
    expect(state.selectedTargets).toEqual([1, 5]);
    expect(buildConfirmAction(view, state)).toEqual({
      promptId: 604,
      action: { type: "ConfirmTargets", targets: [1, 5] },
    });
    expect(buildPassAction(view, state)).toEqual({
      promptId: 604,
      action: { type: "Pass" },
    });
  });
});

describe("PromptSession — GuanxingArrange, DistributeCards, ChooseZoneCard, ChooseTriggerSkill, ChooseOption, and Draft", () => {
  it("owns GuanxingArrange top/bottom ordering, swaps, SubmitGuanxing, and prompt_id reset", () => {
    const view1 = makeView({
      my_prompt: {
        id: 402,
        seat: 0,
        kind: {
          type: "GuanxingArrange",
          cards: [
            makeCard(91, "Slash", "Spade", 10),
            makeCard(92, "Peach", "Heart", 3),
            makeCard(93, "ExNihilo", "Heart", 7),
          ],
        },
      },
    });

    let state = startSession(view1.my_prompt);
    let vm = derivePromptViewModel(view1, state);
    expect(vm.guanxing?.top).toEqual([91, 92, 93]);
    expect(vm.guanxing?.bottom).toEqual([]);
    expect(vm.canConfirm).toBe(true);

    // Move 92 to bottom -> top = [91, 93], bottom = [92]
    state = guanxingMoveCard(view1, state, 92, "toBottom");
    // Move 93 left in top -> top = [93, 91]
    state = guanxingMoveCard(view1, state, 93, "left");
    // Move 91 to bottom -> top = [93], bottom = [92, 91]
    state = guanxingMoveCard(view1, state, 91, "toBottom");
    // Move 91 left in bottom -> bottom = [91, 92]
    state = guanxingMoveCard(view1, state, 91, "left");
    // Move 91 right then left -> stays [91, 92]; boundary moves are safe no-ops
    state = guanxingMoveCard(view1, state, 91, "right");
    state = guanxingMoveCard(view1, state, 91, "left");
    state = guanxingMoveCard(view1, state, 91, "left");

    expect(buildConfirmAction(view1, state)).toEqual({
      promptId: 402,
      action: {
        type: "SubmitGuanxing",
        top: [93],
        bottom: [91, 92],
      },
    });

    // Move 92 back to top -> top = [93, 92], bottom = [91]
    state = guanxingMoveCard(view1, state, 92, "toTop");
    expect(derivePromptViewModel(view1, state).guanxing?.top).toEqual([93, 92]);
    expect(derivePromptViewModel(view1, state).guanxing?.bottom).toEqual([91]);

    // New prompt_id resets Guanxing draft to new prompt's cards in top
    const nextPrompt: Prompt = {
      id: 403,
      seat: 0,
      kind: {
        type: "GuanxingArrange",
        cards: [makeCard(94, "Jink", "Diamond", 2)],
      },
    };
    state = syncPromptSession(state, nextPrompt);
    expect(state.guanxingTop).toEqual([94]);
    expect(state.guanxingBottom).toEqual([]);
  });

  it("owns DistributeCards per-target assignments, target caps (max_targets > 0 and 0 = unlimited), and SubmitDistribution", () => {
    const view = makeView({
      my_prompt: {
        id: 404,
        seat: 0,
        kind: {
          type: "DistributeCards",
          cards: [
            makeCard(95, "Peach", "Heart", 6),
            makeCard(96, "Jink", "Diamond", 8),
            makeCard(97, "Slash", "Club", 4),
          ],
          eligible_targets: [1, 3, 5],
          max_targets: 2,
          min_assign: 1,
          max_assign: 3,
        },
      },
    });

    let state = startSession(view.my_prompt);
    let vm = derivePromptViewModel(view, state);
    expect(vm.canConfirm).toBe(false);
    expect(vm.distribute?.assignedCount).toBe(0);
    expect(vm.distribute?.targetsExceeded).toBe(false);

    // Assign 95 -> 1, 96 -> 3: valid (2 cards, 2 distinct targets <= max_targets 2)
    state = toggleDistributeAssignment(view, state, 95, 1);
    state = toggleDistributeAssignment(view, state, 96, 3);
    vm = derivePromptViewModel(view, state);
    expect(vm.canConfirm).toBe(true);
    expect(vm.distribute?.targetsExceeded).toBe(false);

    // Assign 97 -> 5: 3 distinct targets > max_targets 2 -> blocks confirm & flags targetsExceeded!
    state = toggleDistributeAssignment(view, state, 97, 5);
    vm = derivePromptViewModel(view, state);
    expect(vm.distribute?.targetsExceeded).toBe(true);
    expect(vm.canConfirm).toBe(false);
    expect(buildConfirmAction(view, state)).toBeNull();

    // Toggle 97 -> 5 off -> returns to valid 2 targets; confirm emits ordered assignments
    state = toggleDistributeAssignment(view, state, 97, 5);
    expect(buildConfirmAction(view, state)).toEqual({
      promptId: 404,
      action: {
        type: "SubmitDistribution",
        assignments: [
          { card_id: 95, target: 1 },
          { card_id: 96, target: 3 },
        ],
      },
    });

    // Ineligible target click is ignored
    state = toggleDistributeAssignment(view, state, 97, 2);
    expect(state.distributeAssignments[97]).toBeUndefined();

    // max_targets === 0 means unlimited distinct targets
    const unlimitedView = makeView({
      my_prompt: {
        id: 405,
        seat: 0,
        kind: {
          type: "DistributeCards",
          cards: [
            makeCard(95, "Peach", "Heart", 6),
            makeCard(96, "Jink", "Diamond", 8),
            makeCard(97, "Slash", "Club", 4),
          ],
          eligible_targets: [1, 3, 5],
          max_targets: 0,
          min_assign: 3,
          max_assign: 3,
        },
      },
    });
    let s2 = startSession(unlimitedView.my_prompt);
    s2 = toggleDistributeAssignment(unlimitedView, s2, 95, 1);
    s2 = toggleDistributeAssignment(unlimitedView, s2, 96, 3);
    s2 = toggleDistributeAssignment(unlimitedView, s2, 97, 5);
    expect(derivePromptViewModel(unlimitedView, s2).canConfirm).toBe(true);
  });

  it("handles ChooseZoneCard (blind hand slot, EquipZoneCardView.slot, judge index) with legality guards", () => {
    const view = makeView({
      my_prompt: {
        id: 401,
        seat: 0,
        kind: {
          type: "ChooseZoneCard",
          target: 2,
          hand_slots: [0, 1],
          equips: [
            { slot: "Armor", card: makeCard(81, "EightDiagram", "Spade", 2) },
          ],
          judge_zone: [
            {
              card: makeCard(82, "Indulgence", "Heart", 6),
              virtual_as: "Indulgence",
            },
          ],
          allow_hand: true,
          allow_equip: true,
          allow_judge: true,
          reason: "Snatch",
        },
      },
    });

    expect(buildPickZoneCardAction(view, { zone: "Hand", slot: 1 })).toEqual({
      promptId: 401,
      action: { type: "PickZoneCard", pick: { zone: "Hand", slot: 1 } },
    });
    expect(
      buildPickZoneCardAction(view, { zone: "Equip", slot: "Armor" }),
    ).toEqual({
      promptId: 401,
      action: { type: "PickZoneCard", pick: { zone: "Equip", slot: "Armor" } },
    });
    expect(
      buildPickZoneCardAction(view, { zone: "Equip", slot: "Weapon" }),
    ).toBeNull();
    expect(buildPickZoneCardAction(view, { zone: "Judge", index: 0 })).toEqual({
      promptId: 401,
      action: { type: "PickZoneCard", pick: { zone: "Judge", index: 0 } },
    });
    expect(
      buildPickZoneCardAction(view, { zone: "Judge", index: 1 }),
    ).toBeNull();
  });

  it("handles ChooseTriggerSkill (TriggerSkill + Pass), ChooseOption (SelectOption), and DraftLord / DraftOther (PickGeneral)", () => {
    // 1. ChooseTriggerSkill
    const triggerView = makeView({
      my_prompt: {
        id: 605,
        seat: 0,
        kind: {
          type: "ChooseTriggerSkill",
          timing: "Damaged",
          options: [
            { skill_id: "Jianxiong", source: "General", equip_slot: null },
            {
              skill_id: "EightDiagram",
              source: "Equipment",
              equip_slot: "Armor",
            },
          ],
        },
      },
    });
    expect(buildTriggerSkillAction(triggerView, "Jianxiong")).toEqual({
      promptId: 605,
      action: { type: "TriggerSkill", skill_id: "Jianxiong" },
    });
    expect(buildTriggerSkillAction(triggerView, "Wusheng")).toBeNull();
    expect(
      buildPassAction(triggerView, startSession(triggerView.my_prompt)),
    ).toEqual({
      promptId: 605,
      action: { type: "Pass" },
    });

    // 2. ChooseOption
    const optionView = makeView({
      my_prompt: {
        id: 606,
        seat: 0,
        kind: {
          type: "ChooseOption",
          reason: "FanjianChoice",
          options: [
            { index: 0, key: "ShowAndDiscardSuit" },
            { index: 1, key: "LoseHp" },
          ],
        },
      },
    });
    expect(buildSelectOptionAction(optionView, 1)).toEqual({
      promptId: 606,
      action: { type: "SelectOption", option_index: 1 },
    });
    expect(buildSelectOptionAction(optionView, 9)).toBeNull();

    // 3. DraftLord & DraftOther
    const draftLordView = makeView({
      status: "Drafting",
      active_phase: null,
      my_prompt: {
        id: 501,
        seat: 0,
        kind: {
          type: "DraftLord",
          candidates: [0, 8, 17, 13, 28],
        },
      },
    });
    const lordVm = derivePromptViewModel(
      draftLordView,
      startSession(draftLordView.my_prompt),
    );
    expect(lordVm.draft).toEqual({
      isLord: true,
      candidates: [0, 8, 17, 13, 28],
      lordGeneral: null,
    });
    expect(buildPickGeneralAction(draftLordView, 17)).toEqual({
      promptId: 501,
      action: { type: "PickGeneral", general_id: 17 },
    });
    expect(buildPickGeneralAction(draftLordView, 99)).toBeNull();

    const draftOtherView = makeView({
      status: "Drafting",
      viewer_seat: 2,
      active_phase: null,
      my_prompt: {
        id: 502,
        seat: 2,
        kind: {
          type: "DraftOther",
          candidates: [9, 13, 24],
          lord_general: 17,
        },
      },
    });
    const otherVm = derivePromptViewModel(
      draftOtherView,
      startSession(draftOtherView.my_prompt),
    );
    expect(otherVm.draft).toEqual({
      isLord: false,
      candidates: [9, 13, 24],
      lordGeneral: 17,
    });
    expect(buildPickGeneralAction(draftOtherView, 13)).toEqual({
      promptId: 502,
      action: { type: "PickGeneral", general_id: 13 },
    });

    // 4. Null prompt waiting banner
    const waitingView = makeView({
      active_decision: { seat: 2, prompt_id: 99, prompt_label: "PlayPhase" },
      my_prompt: null,
    });
    expect(
      derivePromptViewModel(waitingView, startSession(null)).banner,
    ).toContain("当前等待 3号位");
  });
});

describe("useTableStore delegation to PromptSession", () => {
  it("delegates GuanxingArrange, DistributeCards, ActionRejected recovery, and prompt_id resets to PromptSession", () => {
    const store = useTableStore.getState();
    store.resetTable();

    const guanxingView = makeView({
      my_prompt: {
        id: 801,
        seat: 0,
        kind: {
          type: "GuanxingArrange",
          cards: [
            makeCard(1, "Slash", "Spade", 7),
            makeCard(2, "Peach", "Heart", 3),
          ],
        },
      },
    });
    useTableStore.getState().applyGameFrame("m-1", guanxingView, [], null);
    expect(useTableStore.getState().promptSession.guanxingTop).toEqual([1, 2]);

    useTableStore.getState().guanxingMoveCard(1, "toBottom");
    expect(useTableStore.getState().promptSession.guanxingTop).toEqual([2]);
    expect(useTableStore.getState().promptSession.guanxingBottom).toEqual([1]);

    // ActionRejected preserves Guanxing draft
    useTableStore.getState().setActionError(801, "服务端校验失败");
    expect(useTableStore.getState().promptSession.actionError).toBe(
      "服务端校验失败",
    );
    expect(useTableStore.getState().promptSession.guanxingBottom).toEqual([1]);

    // New prompt_id transitions to DistributeCards and auto-resets draft + error
    const distView = makeView({
      my_prompt: {
        id: 802,
        seat: 0,
        kind: {
          type: "DistributeCards",
          cards: [makeCard(5, "Jink", "Diamond", 2)],
          eligible_targets: [1, 2],
          max_targets: 1,
          min_assign: 1,
          max_assign: 1,
        },
      },
    });
    useTableStore.getState().applyGameFrame("m-1", distView, [], null);
    expect(useTableStore.getState().promptSession.promptId).toBe(802);
    expect(useTableStore.getState().promptSession.actionError).toBeNull();
    expect(useTableStore.getState().promptSession.guanxingTop).toEqual([]);

    // Stale ActionRejected for old prompt 801 must be ignored without polluting prompt 802!
    useTableStore.getState().setActionError(801, "过期的观星错误");
    expect(useTableStore.getState().promptSession.actionError).toBeNull();

    // Matching ActionRejected for current prompt 802 sets error, and a late stale 801 must not overwrite it.
    useTableStore.getState().setActionError(802, "当前分配校验失败");
    expect(useTableStore.getState().promptSession.actionError).toBe(
      "当前分配校验失败",
    );
    useTableStore.getState().setActionError(801, "另一个过期错误");
    expect(useTableStore.getState().promptSession.actionError).toBe(
      "当前分配校验失败",
    );

    useTableStore.getState().toggleDistributeAssignment(5, 2);
    expect(
      useTableStore.getState().promptSession.distributeAssignments,
    ).toEqual({ 5: 2 });

    useTableStore.getState().resetTable();
  });
});
