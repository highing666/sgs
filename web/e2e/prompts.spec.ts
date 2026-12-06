import { expect, test } from "@playwright/test";

import {
  makeCard,
  makePlayerView,
  makeSkillHint,
  openMockTable,
  startStaticWebServer,
  type StaticWebServer,
} from "./helpers/mockTable";

test.describe("M3-4 Tabletop Visual Spec & All 11 PromptKind Click-Only Contracts", () => {
  let staticServer: StaticWebServer;

  test.beforeAll(async () => {
    staticServer = await startStaticWebServer();
  });

  test.afterAll(async () => {
    await staticServer.stop();
  });

  test("8-seat uniform dimensions, de-AI-ified combat view, ProcessingZone virtual_as, and Chained/TurnedOver/Drunk/SkillSeal visual states", async ({
    page,
  }) => {
    const view = makePlayerView(
      {
        viewer_seat: 0,
        active_turn_seat: 2,
        active_decision: {
          seat: 2,
          prompt_id: 99,
          prompt_label: "PlayPhase",
        },
        processing_zone: [
          {
            card: makeCard(10, "Jink", "Heart", 2),
            virtual_as: "Slash",
          },
        ],
        my_prompt: null,
        my_hand: [makeCard(1, "Slash", "Spade", 7)],
      },
      {
        0: {
          equips: {
            weapon: makeCard(20, "Spear", "Spade", 12),
            armor: makeCard(21, "EightDiagram", "Spade", 2),
            offensive_horse: makeCard(22, "Chitu", "Heart", 5),
            defensive_horse: makeCard(23, "Dilu", "Club", 5),
          },
          special_piles: [
            { kind: "Qianxun", count: 2, visible_cards: null },
          ],
        },
        1: {
          chained: true,
          drunk: true,
          distance_from_me: 1,
          in_my_attack_range: true,
          judge_zone: [
            {
              card: makeCard(30, "Indulgence", "Heart", 6),
              virtual_as: "Indulgence",
            },
          ],
        },
        2: {
          turned_over: true,
          skills_sealed: true,
          distance_from_me: 2,
          in_my_attack_range: true,
        },
      },
    );

    await openMockTable(page, staticServer.baseUrl, {
      view,
      events: [
        { type: "RoundStarted", round: 1 },
        { type: "TurnStarted", seat: 2, turn_count: 3 },
      ],
    });

    await expect(page.getByTestId("tabletop-view")).toBeVisible();

    // 1. ALL 8 seat cards (including viewer self seat 0) must have identical uniform dimensions.
    const boxes = [];
    for (let s = 0; s < 8; s++) {
      const card = page.getByTestId(`seat-card-${s}`);
      await expect(card).toBeVisible();
      const box = await card.boundingBox();
      expect(box).not.toBeNull();
      boxes.push(box!);
    }
    const baseW = Math.round(boxes[0].width);
    const baseH = Math.round(boxes[0].height);
    for (let s = 1; s < 8; s++) {
      expect(Math.round(boxes[s].width)).toBe(baseW);
      expect(Math.round(boxes[s].height)).toBe(baseH);
    }

    // 2. Completely de-AI-ified combat tabletop; only active_decision.seat is highlighted.
    const tableText = await page.getByTestId("tabletop-view").innerText();
    expect(tableText).not.toMatch(/AI\s*思考中|AI托管|真人|机器人/);
    for (let s = 0; s < 8; s++) {
      const expected = s === 2 ? "true" : "false";
      await expect(page.getByTestId(`seat-card-${s}`)).toHaveAttribute(
        "data-active-decision",
        expected,
      );
    }

    // 3. Processing Zone renders virtual_as virtual card name distinctly.
    const procZone = page.getByTestId("processing-zone");
    await expect(procZone).toContainText("♥2");
    await expect(procZone).toContainText("视为【杀】");

    // 4. Visual-first status indicators: Chained, Turned Over, Drunk, Skill Seal.
    await expect(page.getByTestId("seat-card-1")).toHaveAttribute(
      "data-chained",
      "true",
    );
    await expect(page.getByTestId("seat-chained-1")).toBeVisible();
    await expect(page.getByTestId("seat-drunk-1")).toBeVisible();

    await expect(page.getByTestId("seat-card-2")).toHaveAttribute(
      "data-turned-over",
      "true",
    );
    await expect(page.getByTestId("seat-turned-over-2")).toBeVisible();
    await expect(page.getByTestId("seat-skills-sealed-2")).toBeVisible();

    // 5. Right persistent Chinese battle log & special pile / judge zone / distance info.
    await expect(page.getByTestId("battle-log")).toContainText("第 1 轮开始");
    await expect(page.getByTestId("seat-card-0")).toContainText("谦逊:2");
    await expect(page.getByTestId("seat-card-1")).toContainText("距1");
  });

  test("PlayPhase: single/multi-target, Collateral 2-step ordered targets, IronChain Recast, and EndPlayPhase", async ({
    page,
  }) => {
    const view = makePlayerView({
      viewer_seat: 0,
      my_hand: [
        makeCard(11, "Slash", "Spade", 7),
        makeCard(12, "Collateral", "Club", 12),
        makeCard(13, "IronChain", "Spade", 11),
      ],
      my_prompt: {
        id: 101,
        seat: 0,
        kind: {
          type: "PlayPhase",
          playable_cards: [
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
              min_targets: 2,
              max_targets: 2,
              valid_targets: [1, 3],
              secondary_targets: [
                { weapon_holder: 1, valid_slash_targets: [2] },
                { weapon_holder: 3, valid_slash_targets: [4] },
              ],
              can_recast: false,
            },
            {
              card_id: 13,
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

    const harness = await openMockTable(page, staticServer.baseUrl, { view });

    // 1. Collateral 2-step ordered target selection: holder 3 first -> victim 4 second.
    await page.getByTestId("hand-card-12").click();
    await page.getByTestId("seat-card-3").click();
    await expect(page.getByTestId("seat-target-step-3")).toContainText("目标1");
    await page.getByTestId("seat-card-4").click();
    await expect(page.getByTestId("seat-target-step-4")).toContainText("目标2");
    await page.getByTestId("confirm-action-btn").click();

    const colAction = await harness.waitForSubmitAction();
    expect(colAction).toEqual({
      prompt_id: 101,
      action: {
        type: "UseCard",
        cards: [12],
        targets: [3, 4],
        as_card: null,
        recast: false,
        skill_id: null,
      },
    });

    // 2. IronChain multi-target (2 targets).
    harness.clearSubmittedActions();
    await page.getByTestId("hand-card-13").click();
    await page.getByTestId("seat-card-1").click();
    await page.getByTestId("seat-card-2").click();
    await page.getByTestId("confirm-action-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 101,
      action: {
        type: "UseCard",
        cards: [13],
        targets: [1, 2],
        as_card: null,
        recast: false,
        skill_id: null,
      },
    });

    // 3. IronChain direct click Recast.
    harness.clearSubmittedActions();
    await page.getByTestId("recast-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 101,
      action: {
        type: "UseCard",
        cards: [13],
        targets: [],
        as_card: null,
        recast: true,
        skill_id: null,
      },
    });

    // 4. EndPlayPhase.
    harness.clearSubmittedActions();
    await page.getByTestId("end-play-phase-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 101,
      action: { type: "EndPlayPhase" },
    });
  });

  test("PlayPhase: Equipment-slot Spear trigger separated from General active/conversion skills (Wusheng, Zhiheng, Guose, Lijian, Luanwu)", async ({
    page,
  }) => {
    const view = makePlayerView(
      {
        viewer_seat: 0,
        my_hand: [
          makeCard(41, "Jink", "Heart", 5),
          makeCard(42, "Peach", "Diamond", 12),
          makeCard(43, "Alcohol", "Club", 3),
        ],
        my_prompt: {
          id: 201,
          seat: 0,
          kind: {
            type: "PlayPhase",
            playable_cards: [],
            usable_skills: [
              makeSkillHint("Spear", {
                source: "Equipment",
                equip_slot: "Weapon",
                wire_kind: "UseCard",
                output_kind: "Slash",
                eligible_cards: [41, 42, 43],
                min_cards: 2,
                max_cards: 2,
                valid_targets: [1, 7],
                min_targets: 1,
                max_targets: 1,
              }),
              makeSkillHint("Wusheng", {
                wire_kind: "UseCard",
                output_kind: "Slash",
                eligible_cards: [41, 42, 52],
                min_cards: 1,
                max_cards: 1,
                valid_targets: [1, 7],
                min_targets: 1,
                max_targets: 1,
                range_bypass: "AnyCardDiamond",
                range_bypass_targets: [2, 3, 4, 5, 6],
              }),
              makeSkillHint("Lianhuan", {
                wire_kind: "UseCard",
                output_kind: "IronChain",
                eligible_cards: [43],
                min_cards: 1,
                max_cards: 1,
                valid_targets: [0, 1, 2, 3, 4, 5, 6, 7],
                min_targets: 1,
                max_targets: 2,
                can_recast: true,
              }),
              makeSkillHint("Zhiheng", {
                eligible_cards: [41, 42, 43, 50, 51, 52],
                min_cards: 1,
                max_cards: 6,
              }),
              makeSkillHint("Guose", {
                eligible_cards: [42],
                min_cards: 1,
                max_cards: 1,
                valid_targets: [1, 2, 3, 4, 5, 6, 7],
                min_targets: 1,
                max_targets: 1,
                options: [
                  {
                    option: 0,
                    eligible_cards: [42],
                    valid_targets: [2, 3, 4, 5, 6, 7],
                  },
                  {
                    option: 1,
                    eligible_cards: [42],
                    valid_targets: [1],
                  },
                ],
              }),
              makeSkillHint("Lijian", {
                eligible_cards: [41, 42, 43, 50, 51, 52],
                min_cards: 1,
                max_cards: 1,
                valid_targets: [1, 2, 3, 4, 5],
                secondary_valid_targets: [1, 2, 3, 4, 5],
                min_targets: 2,
                max_targets: 2,
                ordered_targets: true,
              }),
              makeSkillHint("Luanwu"),
            ],
          },
        },
      },
      {
        0: {
          general: 9,
          equips: {
            weapon: makeCard(50, "Spear", "Spade", 12),
            armor: makeCard(51, "SilverLion", "Club", 1),
            offensive_horse: makeCard(52, "Chitu", "Heart", 5),
            defensive_horse: null,
          },
        },
        1: {
          in_my_attack_range: true,
          judge_zone: [
            {
              card: makeCard(60, "Indulgence", "Diamond", 6),
              virtual_as: "Indulgence",
            },
          ],
        },
        2: {
          gender: "Male",
        },
        3: {
          gender: "Male",
        },
      },
    );

    const harness = await openMockTable(page, staticServer.baseUrl, { view });

    // Equipment skill Spear MUST be on the Equipment Zone Weapon slot, NOT in general-skills-bar!
    const spearSlot = page.getByTestId("equip-skill-slot-Weapon");
    await expect(spearSlot).toBeVisible();
    await expect(spearSlot).toHaveAttribute("data-skill-id", "Spear");
    await expect(page.getByTestId("general-skills-bar")).not.toContainText(
      "丈八蛇矛",
    );

    // 1. Trigger Equipment Spear directly from Weapon slot: select 2 hand cards + target seat 1.
    await spearSlot.click();
    await page.getByTestId("hand-card-41").click();
    await page.getByTestId("hand-card-43").click();
    await page.getByTestId("seat-card-1").click();
    await page.getByTestId("confirm-action-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 201,
      action: {
        type: "UseCard",
        cards: [41, 43],
        targets: [1],
        as_card: "Slash",
        recast: false,
        skill_id: "Spear",
      },
    });

    // 2. General conversion skill Wusheng using Red Equipment card (Chitu #52) -> Slash.
    harness.clearSubmittedActions();
    await page.getByTestId("general-skill-Wusheng").click();
    await page.getByTestId("equip-card-52").click();
    await page.getByTestId("seat-card-1").click();
    await page.getByTestId("confirm-action-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 201,
      action: {
        type: "UseCard",
        cards: [52],
        targets: [1],
        as_card: "Slash",
        recast: false,
        skill_id: "Wusheng",
      },
    });

    // 3. General conversion skill Lianhuan (Club hand card #43) -> IronChain Recast.
    harness.clearSubmittedActions();
    await page.getByTestId("general-skill-Lianhuan").click();
    await page.getByTestId("hand-card-43").click();
    await page.getByTestId("recast-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 201,
      action: {
        type: "UseCard",
        cards: [43],
        targets: [],
        as_card: "IronChain",
        recast: true,
        skill_id: "Lianhuan",
      },
    });

    // 4. General active skill Zhiheng: hand card #41 + equip card #51, 0 targets.
    harness.clearSubmittedActions();
    await page.getByTestId("general-skill-Zhiheng").click();
    await page.getByTestId("hand-card-41").click();
    await page.getByTestId("equip-card-51").click();
    await page.getByTestId("confirm-action-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 201,
      action: {
        type: "UseActiveSkill",
        skill_id: "Zhiheng",
        cards: [41, 51],
        targets: [],
        option: null,
      },
    });

    // 5. General active skill Guose with mode option 1 (discard Indulgence on seat 1).
    harness.clearSubmittedActions();
    await page.getByTestId("general-skill-Guose").click();
    await page.getByTestId("skill-option-1").click();
    await page.getByTestId("hand-card-42").click();
    await page.getByTestId("seat-card-1").click();
    await page.getByTestId("confirm-action-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 201,
      action: {
        type: "UseActiveSkill",
        skill_id: "Guose",
        cards: [42],
        targets: [1],
        option: 1,
      },
    });

    // 6. General active skill Lijian: 1 card + 2 ordered male targets.
    harness.clearSubmittedActions();
    await page.getByTestId("general-skill-Lijian").click();
    await page.getByTestId("hand-card-41").click();
    await page.getByTestId("seat-card-2").click();
    await page.getByTestId("seat-card-3").click();
    await page.getByTestId("confirm-action-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 201,
      action: {
        type: "UseActiveSkill",
        skill_id: "Lijian",
        cards: [41],
        targets: [2, 3],
        option: null,
      },
    });

    // 7. General active skill Luanwu: 0 cards + 0 targets atomic submit.
    harness.clearSubmittedActions();
    await page.getByTestId("general-skill-Luanwu").click();
    await page.getByTestId("confirm-action-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 201,
      action: {
        type: "UseActiveSkill",
        skill_id: "Luanwu",
        cards: [],
        targets: [],
        option: null,
      },
    });

    // 8. General skill guide modal opens & displays seated generals' Chinese descriptions without AI badges.
    await page.getByTestId("general-guide-btn").click();
    const guideModal = page.getByTestId("general-guide-modal");
    await expect(guideModal).toBeVisible();
    await expect(guideModal).toContainText("界关羽");
    await expect(guideModal).toContainText("武圣");
    expect(await guideModal.innerText()).not.toMatch(/AI|真人|机器人/);
  });

  test("RespondCard: Use/Respond/Discard distinction, NullifyContext, DyingContext (alcohol gating), Equipment Spear & General conversions (Kanpo, Jijiu)", async ({
    page,
  }) => {
    // 1. NullifyContext + Use mode + Wolong Zhuge Kanpo conversion + Pass
    const nullifyView = makePlayerView(
      {
        viewer_seat: 0,
        active_turn_seat: 2,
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
      },
      {
        0: { general: 15 }, // 卧龙诸葛 (Kanpo)
      },
    );

    const harness = await openMockTable(page, staticServer.baseUrl, {
      view: nullifyView,
    });

    await expect(page.getByTestId("respond-kind-badge")).toContainText("使用");
    const nullifyCard = page.getByTestId("nullify-context-card");
    await expect(nullifyCard).toBeVisible();
    await expect(nullifyCard).toContainText("无中生有");
    await expect(nullifyCard).toContainText("3号位");
    await expect(nullifyCard).toContainText("第 2 层");
    await expect(nullifyCard).toContainText("已被抵消");

    // Use Kanpo conversion (Black Slash #71 -> Nullification)
    await page.getByTestId("general-skill-Kanpo").click();
    await page.getByTestId("hand-card-71").click();
    await page.getByTestId("submit-response-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 301,
      action: {
        type: "SubmitResponse",
        cards: [71],
        as_card: "Nullification",
        skill_id: "Kanpo",
      },
    });

    // Pass on Nullification window
    harness.clearSubmittedActions();
    await page.getByTestId("pass-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 301,
      action: { type: "Pass" },
    });

    // 2. DyingContext (allow_alcohol: false -> Alcohol disabled; Huatuo Jijiu red equip -> Peach)
    harness.clearSubmittedActions();
    harness.pushFrame(
      makePlayerView(
        {
          viewer_seat: 0,
          active_turn_seat: 3,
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
              selectable_cards: [74],
              usable_skills: [
                {
                  skill_id: "Jijiu",
                  source: "General",
                  equip_slot: null,
                  output_kind: "Peach",
                  card_count: 1,
                  eligible_cards: [74, 75],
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
            general: 26, // 华佗 (Jijiu outside own turn)
            equips: {
              weapon: null,
              armor: null,
              offensive_horse: makeCard(75, "Chitu", "Heart", 5),
              defensive_horse: null,
            },
          },
        },
      ),
    );

    const dyingCard = page.getByTestId("dying-context-card");
    await expect(dyingCard).toBeVisible();
    await expect(dyingCard).toContainText("5号位");
    await expect(dyingCard).toContainText("2");
    await expect(dyingCard).toContainText("不可用【酒】");
    await expect(page.getByTestId("hand-card-73")).toBeDisabled();

    // Activate Jijiu and use Red equip card Chitu #75 as Peach
    await page.getByTestId("general-skill-Jijiu").click();
    await page.getByTestId("equip-card-75").click();
    await page.getByTestId("submit-response-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 302,
      action: {
        type: "SubmitResponse",
        cards: [75],
        as_card: "Peach",
        skill_id: "Jijiu",
      },
    });

    // 3. RespondCard (Respond mode) with Equipment-slot Spear (2 hand cards -> Slash)
    harness.clearSubmittedActions();
    harness.pushFrame(
      makePlayerView(
        {
          viewer_seat: 0,
          active_turn_seat: 1,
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
              allow_pass: true,
              nullify_ctx: null,
              dying_ctx: null,
              source_seat: 1,
              target_seat: 0,
            },
          },
        },
        {
          0: {
            general: 0,
            equips: {
              weapon: makeCard(78, "Spear", "Spade", 12),
              armor: null,
              offensive_horse: null,
              defensive_horse: null,
            },
          },
        },
      ),
    );

    await expect(page.getByTestId("respond-kind-badge")).toContainText("打出");
    await expect(page.getByTestId("equip-skill-slot-Weapon")).toBeVisible();
    await page.getByTestId("equip-skill-slot-Weapon").click();
    await page.getByTestId("hand-card-76").click();
    await page.getByTestId("hand-card-77").click();
    await page.getByTestId("submit-response-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 303,
      action: {
        type: "SubmitResponse",
        cards: [76, 77],
        as_card: "Slash",
        skill_id: "Spear",
      },
    });

    // 4. RespondCard (Discard mode) displays 弃置 and offers no Use/Respond conversion skills
    harness.clearSubmittedActions();
    harness.pushFrame(
      makePlayerView(
        {
          viewer_seat: 0,
          active_turn_seat: 1,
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
        },
        {
          0: {
            general: 9,
            equips: {
              weapon: makeCard(80, "Spear", "Spade", 12),
              armor: null,
              offensive_horse: null,
              defensive_horse: null,
            },
          },
        },
      ),
    );

    await expect(page.getByTestId("respond-kind-badge")).toContainText("弃置");
    await expect(page.getByTestId("equip-skill-slot-Weapon")).toHaveCount(0);
    await expect(page.getByTestId("pass-btn")).toHaveCount(0);
    await page.getByTestId("hand-card-79").click();
    await page.getByTestId("submit-response-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 304,
      action: {
        type: "SubmitResponse",
        cards: [79],
        as_card: null,
        skill_id: null,
      },
    });
  });

  test("ChooseZoneCard (unnumbered blind HiddenHandSlot + Equip + Judge), GuanxingArrange (click reorder + top/bottom), and DistributeCards (mapping + constraints)", async ({
    page,
  }) => {
    // 1. ChooseZoneCard
    const zoneView = makePlayerView(
      {
        viewer_seat: 0,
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
      },
      {
        2: {
          hand_count: 2,
          equips: {
            weapon: null,
            armor: makeCard(81, "EightDiagram", "Spade", 2),
            offensive_horse: null,
            defensive_horse: null,
          },
          judge_zone: [
            {
              card: makeCard(82, "Indulgence", "Heart", 6),
              virtual_as: "Indulgence",
            },
          ],
        },
      },
    );

    const harness = await openMockTable(page, staticServer.baseUrl, {
      view: zoneView,
    });

    // Blind hand cards must NOT display numbered/semantic indices (#1, #2, etc.)
    const blind0 = page.getByTestId("zone-pick-hand-0");
    const blind1 = page.getByTestId("zone-pick-hand-1");
    await expect(blind0).toBeVisible();
    await expect(blind1).toBeVisible();
    expect(await blind0.innerText()).not.toMatch(/#?\d/);
    expect(await blind1.innerText()).not.toMatch(/#?\d/);

    await blind1.click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 401,
      action: {
        type: "PickZoneCard",
        pick: { zone: "Hand", slot: 1 },
      },
    });

    harness.clearSubmittedActions();
    await page.getByTestId("zone-pick-equip-Armor").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 401,
      action: {
        type: "PickZoneCard",
        pick: { zone: "Equip", slot: "Armor" },
      },
    });

    harness.clearSubmittedActions();
    await page.getByTestId("zone-pick-judge-0").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 401,
      action: {
        type: "PickZoneCard",
        pick: { zone: "Judge", index: 0 },
      },
    });

    // 2. GuanxingArrange: initial top = [91, 92, 93], bottom = [].
    // Move 92 to bottom -> top = [91, 93], bottom = [92].
    // Move 93 left in top -> top = [93, 91].
    // Move 91 to bottom -> top = [93], bottom = [92, 91].
    // Move 91 left in bottom -> bottom = [91, 92].
    harness.clearSubmittedActions();
    harness.pushFrame(
      makePlayerView({
        viewer_seat: 0,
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
      }),
    );

    await page.getByTestId("guanxing-to-bottom-92").click();
    await page.getByTestId("guanxing-move-left-93").click();
    await page.getByTestId("guanxing-to-bottom-91").click();
    await page.getByTestId("guanxing-move-left-91").click();
    await page.getByTestId("guanxing-confirm-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 402,
      action: {
        type: "SubmitGuanxing",
        top: [93],
        bottom: [91, 92],
      },
    });

    // 3. DistributeCards: 2 cards, min_assign=1, max_assign=2, max_targets=2, eligible=[1, 3]
    harness.clearSubmittedActions();
    harness.pushFrame(
      makePlayerView({
        viewer_seat: 0,
        my_prompt: {
          id: 403,
          seat: 0,
          kind: {
            type: "DistributeCards",
            cards: [
              makeCard(95, "Peach", "Heart", 6),
              makeCard(96, "Jink", "Diamond", 8),
            ],
            eligible_targets: [1, 3],
            max_targets: 2,
            min_assign: 1,
            max_assign: 2,
          },
        },
      }),
    );

    // Before assigning min_assign=1 card, confirm button must be disabled.
    await expect(page.getByTestId("distribute-confirm-btn")).toBeDisabled();
    await page.getByTestId("dist-card-95-target-1").click();
    await page.getByTestId("dist-card-96-target-3").click();
    await expect(page.getByTestId("distribute-confirm-btn")).toBeEnabled();
    await page.getByTestId("distribute-confirm-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 403,
      action: {
        type: "SubmitDistribution",
        assignments: [
          { card_id: 95, target: 1 },
          { card_id: 96, target: 3 },
        ],
      },
    });
  });

  test("DraftLord & DraftOther emit exact PickGeneral payloads and display revealed Lord & locked_seats", async ({
    page,
  }) => {
    const draftLordView = makePlayerView({
      status: "Drafting",
      viewer_seat: 0,
      my_role: "Lord",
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

    const harness = await openMockTable(page, staticServer.baseUrl, {
      phase: "Drafting",
      view: draftLordView,
      drafting: {
        is_lord_pick: true,
        lord_general: null,
        locked_seats: 0,
      },
    });

    await expect(page.getByTestId("draft-view")).toBeVisible();
    await page.getByTestId("draft-candidate-17").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 501,
      action: {
        type: "PickGeneral",
        general_id: 17,
      },
    });

    // Stage 2: DraftOther with revealed Lord (界孙权 #17) & locked_seats bitmask
    harness.clearSubmittedActions();
    harness.pushFrame(
      makePlayerView({
        status: "Drafting",
        viewer_seat: 2,
        my_role: "Rebel",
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
      }),
      {
        phase: "Drafting",
        drafting: {
          is_lord_pick: false,
          lord_general: 17,
          locked_seats: 0b00000011,
        },
      },
    );

    await expect(page.getByTestId("draft-lord-revealed")).toContainText(
      "界孙权",
    );
    await expect(page.getByTestId("draft-seat-lock-0")).toContainText("已锁定");
    await expect(page.getByTestId("draft-seat-lock-1")).toContainText("已锁定");
    await expect(page.getByTestId("draft-seat-lock-2")).toContainText("选将中");

    await page.getByTestId("draft-candidate-13").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 502,
      action: {
        type: "PickGeneral",
        general_id: 13,
      },
    });
  });

  test("SelectCards (DiscardPhase, AmazingGrace processing pool, Retrial equip+pass), SelectTargets, ChooseTriggerSkill, and ChooseOption", async ({
    page,
  }) => {
    // 1. SelectCards: DiscardPhase (2 hand cards)
    const discardView = makePlayerView({
      viewer_seat: 0,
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

    const harness = await openMockTable(page, staticServer.baseUrl, {
      view: discardView,
    });

    await expect(page.getByTestId("confirm-cards-btn")).toBeDisabled();
    await page.getByTestId("hand-card-101").click();
    await page.getByTestId("hand-card-102").click();
    await expect(page.getByTestId("confirm-cards-btn")).toBeEnabled();
    await page.getByTestId("confirm-cards-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 601,
      action: {
        type: "ConfirmCards",
        cards: [101, 102],
      },
    });

    // 2. SelectCards: AmazingGrace (cards live in processing_zone, NOT my_hand)
    harness.clearSubmittedActions();
    harness.pushFrame(
      makePlayerView({
        viewer_seat: 0,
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
      }),
    );

    await page.getByTestId("select-pool-card-111").click();
    await page.getByTestId("confirm-cards-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 602,
      action: {
        type: "ConfirmCards",
        cards: [111],
      },
    });

    // 3. SelectCards: Retrial (selectable equip card + allow_pass)
    harness.clearSubmittedActions();
    harness.pushFrame(
      makePlayerView(
        {
          viewer_seat: 0,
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
      ),
    );

    await page.getByTestId("equip-card-115").click();
    await page.getByTestId("confirm-cards-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 603,
      action: {
        type: "ConfirmCards",
        cards: [115],
      },
    });

    harness.clearSubmittedActions();
    await page.getByTestId("pass-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 603,
      action: { type: "Pass" },
    });

    // 4. SelectTargets (click seats on ring + ConfirmTargets + Pass)
    harness.clearSubmittedActions();
    harness.pushFrame(
      makePlayerView({
        viewer_seat: 0,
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
      }),
    );

    await expect(page.getByTestId("confirm-targets-btn")).toBeDisabled();
    await page.getByTestId("seat-card-1").click();
    await page.getByTestId("seat-card-5").click();
    await page.getByTestId("confirm-targets-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 604,
      action: {
        type: "ConfirmTargets",
        targets: [1, 5],
      },
    });

    harness.clearSubmittedActions();
    await page.getByTestId("pass-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 604,
      action: { type: "Pass" },
    });

    // 5. ChooseTriggerSkill (TriggerSkill + Pass)
    harness.clearSubmittedActions();
    harness.pushFrame(
      makePlayerView({
        viewer_seat: 0,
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
      }),
    );

    await expect(page.getByTestId("trigger-skill-panel")).toContainText(
      "受到伤害后",
    );
    await page.getByTestId("trigger-skill-Jianxiong").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 605,
      action: {
        type: "TriggerSkill",
        skill_id: "Jianxiong",
      },
    });

    harness.clearSubmittedActions();
    await page.getByTestId("pass-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 605,
      action: { type: "Pass" },
    });

    // 6. ChooseOption (localized Chinese option labels -> SelectOption)
    harness.clearSubmittedActions();
    harness.pushFrame(
      makePlayerView({
        viewer_seat: 0,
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
      }),
    );

    await expect(page.getByTestId("prompt-option-0")).toContainText(
      "展示手牌并弃置同花色所有牌",
    );
    await expect(page.getByTestId("prompt-option-1")).toContainText(
      "失去 1 点体力",
    );
    await page.getByTestId("prompt-option-1").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 606,
      action: {
        type: "SelectOption",
        option_index: 1,
      },
    });
  });

  test("ActionRejected shows non-blocking feedback without locking UI, and prompt_id change auto-resets draft selection", async ({
    page,
  }) => {
    const view1 = makePlayerView({
      viewer_seat: 0,
      my_hand: [makeCard(121, "Slash", "Spade", 7)],
      my_prompt: {
        id: 701,
        seat: 0,
        kind: {
          type: "PlayPhase",
          playable_cards: [
            {
              card_id: 121,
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

    const harness = await openMockTable(page, staticServer.baseUrl, {
      view: view1,
    });

    // Select card + target and submit -> server rejects
    await page.getByTestId("hand-card-121").click();
    await page.getByTestId("seat-card-1").click();
    await page.getByTestId("confirm-action-btn").click();
    await harness.waitForSubmitAction();

    harness.send({
      type: "ActionRejected",
      prompt_id: 701,
      reason: "目标不合法：仁王盾免疫黑色杀",
    });

    await expect(page.getByTestId("action-error-banner")).toContainText(
      "目标不合法：仁王盾免疫黑色杀",
    );

    // UI must NOT lock up: user can switch target to seat 7 and submit again immediately.
    harness.clearSubmittedActions();
    await page.getByTestId("seat-card-7").click();
    await page.getByTestId("confirm-action-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 701,
      action: {
        type: "UseCard",
        cards: [121],
        targets: [7],
        as_card: null,
        recast: false,
        skill_id: null,
      },
    });

    // Receive new GameFrame with a new prompt_id (702) -> draft selections & error auto-reset!
    harness.pushFrame(
      makePlayerView({
        viewer_seat: 0,
        my_hand: [makeCard(121, "Slash", "Spade", 7)],
        my_prompt: {
          id: 702,
          seat: 0,
          kind: {
            type: "PlayPhase",
            playable_cards: [
              {
                card_id: 121,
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
      }),
    );

    await expect(page.getByTestId("action-error-banner")).toHaveCount(0);
    await expect(page.getByTestId("confirm-action-btn")).toBeDisabled();
    await expect(page.getByTestId("cancel-selection-btn")).toHaveCount(0);
  });

  test("Spec-1: mid-match SessionSuperseded banner and GovernanceDrawer error feedback render during Playing & Finished", async ({
    page,
  }) => {
    const view = makePlayerView({
      viewer_seat: 1,
      my_hand: [makeCard(201, "Slash", "Spade", 7)],
      my_prompt: null,
    });
    const nonHostRoom = {
      room_id: "room-contract-test",
      phase: "Playing" as const,
      host_member_id: "m-other-host",
      max_humans: 8,
      settings: {
        ai_preset: "Standard" as const,
        ai_max_think_ms: 500,
        ai_min_step_delay_ms: 0,
        human_turn_timeout_secs: null,
      },
      members: [
        {
          member_id: "m-other-host",
          nickname: "原房主",
          online: true,
          is_host: true,
          seat: 0,
          ai_takeover: false,
        },
        {
          member_id: "m-self",
          nickname: "测试主公",
          online: true,
          is_host: false,
          seat: 1,
          ai_takeover: false,
        },
      ],
    };

    const harness = await openMockTable(page, staticServer.baseUrl, {
      phase: "Playing",
      room: nonHostRoom,
      view,
    });

    await expect(page.getByTestId("tabletop-view")).toBeVisible();

    // 1. Open GovernanceDrawer and submit a bad takeover passcode -> server returns InvalidPasscode.
    await page.getByTestId("governance-drawer-btn").click();
    await expect(page.getByTestId("governance-drawer")).toBeVisible();
    await page.getByTestId("gov-passcode-input").fill("BAD-CODE");
    await page.getByTestId("gov-passcode-takeover-btn").click();

    harness.send({
      type: "Error",
      code: "InvalidPasscode",
      reason: "一次性房主接管口令错误或已使用",
    });

    await expect(page.getByTestId("governance-error-banner")).toHaveCount(0);
    await expect(page.getByTestId("error-banner")).toHaveCount(1);
    await expect(page.getByTestId("error-banner")).toBeVisible();
    await expect(page.getByTestId("error-banner")).toContainText("口令错误");

    // Closing drawer still shows the single global error banner until dismissed.
    await page.getByTestId("close-governance-btn").click();
    await expect(page.getByTestId("error-banner")).toHaveCount(1);
    await expect(page.getByTestId("error-banner")).toContainText("口令错误");

    // 2. Mid-match SessionSuperseded shows visible banner with retake action (not silent freeze).
    harness.send({
      type: "Error",
      code: "SessionSuperseded",
      reason: "该会话已在新标签页或新设备登录，当前连接已断开",
    });
    await expect(page.getByTestId("superseded-banner")).toBeVisible();
    await expect(page.getByTestId("superseded-banner")).toContainText(
      "该会话已在新标签页",
    );

    // 3. Remains visible if room transitions to Finished.
    harness.send({
      type: "RoomSnapshot",
      room: { ...nonHostRoom, phase: "Finished" },
    });
    await expect(page.getByTestId("finished-view")).toBeVisible();
    await expect(page.getByTestId("superseded-banner")).toBeVisible();
  });

  test("Spec-2: equipped Spear is selectable as Weapon card input when Zhiheng is active (does not hijack into Spear)", async ({
    page,
  }) => {
    const view = makePlayerView(
      {
        viewer_seat: 0,
        my_hand: [
          makeCard(41, "Jink", "Heart", 5),
          makeCard(42, "Peach", "Diamond", 12),
        ],
        my_prompt: {
          id: 801,
          seat: 0,
          kind: {
            type: "PlayPhase",
            playable_cards: [],
            usable_skills: [
              makeSkillHint("Spear", {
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
              makeSkillHint("Zhiheng", {
                eligible_cards: [41, 42, 50],
                min_cards: 1,
                max_cards: 3,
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

    const harness = await openMockTable(page, staticServer.baseUrl, { view });

    // While idle, Weapon slot advertises Spear equipment skill trigger.
    await expect(page.getByTestId("equip-skill-slot-Weapon")).toBeVisible();

    // Activate Zhiheng -> Weapon slot MUST switch to card-selection mode for Spear card #50!
    await page.getByTestId("general-skill-Zhiheng").click();
    await expect(page.getByTestId("equip-skill-slot-Weapon")).toHaveCount(0);
    await expect(page.getByTestId("equip-card-50")).toBeVisible();

    // Select equipped Spear (#50) + hand card (#41) and confirm Zhiheng.
    await page.getByTestId("equip-card-50").click();
    await expect(page.getByTestId("equip-card-50")).toHaveAttribute(
      "data-selected",
      "true",
    );
    await page.getByTestId("hand-card-41").click();
    await page.getByTestId("confirm-action-btn").click();

    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 801,
      action: {
        type: "UseActiveSkill",
        skill_id: "Zhiheng",
        cards: [50, 41],
        targets: [],
        option: null,
      },
    });
  });

  test("Spec-5: Dimeng with diff === 0 blocks card selection, and Spear allows out-of-range targets under Tianyi / Zhaxiang Red Slash", async ({
    page,
  }) => {
    // Part A: Dimeng diff === 0 (seat 1 & seat 2 both have hand_count = 3).
    const dimengView = makePlayerView(
      {
        viewer_seat: 0,
        my_hand: [
          makeCard(61, "Slash", "Spade", 7),
          makeCard(62, "Jink", "Heart", 2),
        ],
        my_prompt: {
          id: 901,
          seat: 0,
          kind: {
            type: "PlayPhase",
            playable_cards: [],
            usable_skills: [
              makeSkillHint("Dimeng", {
                eligible_cards: [61, 62],
                min_cards: 0,
                max_cards: 2,
                card_count_rule: "TargetHandDiff",
                valid_targets: [1, 2, 3, 4, 5, 6, 7],
                min_targets: 2,
                max_targets: 2,
              }),
            ],
          },
        },
      },
      {
        0: { general: 24 },
        1: { hand_count: 3 },
        2: { hand_count: 3 },
      },
    );

    const harness = await openMockTable(page, staticServer.baseUrl, {
      view: dimengView,
    });

    await page.getByTestId("general-skill-Dimeng").click();
    await page.getByTestId("seat-card-1").click();
    await page.getByTestId("seat-card-2").click();
    await expect(page.getByTestId("confirm-action-btn")).toBeEnabled();

    // Attempting to select a card when diff === 0 must NOT select any card.
    await page.getByTestId("hand-card-61").click({ force: true });
    await expect(page.getByTestId("hand-card-61")).toHaveAttribute(
      "data-selected",
      "false",
    );
    await expect(page.getByTestId("confirm-action-btn")).toBeEnabled();
    await page.getByTestId("confirm-action-btn").click();

    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 901,
      action: {
        type: "UseActiveSkill",
        skill_id: "Dimeng",
        cards: [],
        targets: [1, 2],
        option: null,
      },
    });

    // Part B1: Taishici (general 25, Tianyi) with Spear targeting out-of-range seat 4.
    harness.clearSubmittedActions();
    harness.pushFrame(
      makePlayerView(
        {
          viewer_seat: 0,
          my_hand: [
            makeCard(71, "Jink", "Heart", 5),
            makeCard(72, "Peach", "Spade", 9),
          ],
          my_prompt: {
            id: 902,
            seat: 0,
            kind: {
              type: "PlayPhase",
              playable_cards: [],
              usable_skills: [
                makeSkillHint("Spear", {
                  source: "Equipment",
                  equip_slot: "Weapon",
                  wire_kind: "UseCard",
                  output_kind: "Slash",
                  eligible_cards: [71, 72],
                  min_cards: 2,
                  max_cards: 2,
                  valid_targets: [1, 7],
                  min_targets: 1,
                  max_targets: 2,
                  range_bypass: "Always",
                  range_bypass_targets: [2, 3, 4, 5, 6],
                }),
              ],
            },
          },
        },
        {
          0: {
            general: 25, // Taishici (Tianyi)
            equips: {
              weapon: makeCard(80, "Spear", "Spade", 12),
              armor: null,
              offensive_horse: null,
              defensive_horse: null,
            },
          },
          4: { distance_from_me: 4, in_my_attack_range: false },
        },
      ),
    );

    await page.getByTestId("equip-skill-slot-Weapon").click();
    await page.getByTestId("hand-card-71").click();
    await page.getByTestId("hand-card-72").click();
    await page.getByTestId("seat-card-4").click();
    await page.getByTestId("confirm-action-btn").click();

    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 902,
      action: {
        type: "UseCard",
        cards: [71, 72],
        targets: [4],
        as_card: "Slash",
        recast: false,
        skill_id: "Spear",
      },
    });

    // Part B2: JieHuanggai (general 19, Zhaxiang) with Spear + 2 Red cards targeting out-of-range seat 4.
    harness.clearSubmittedActions();
    harness.pushFrame(
      makePlayerView(
        {
          viewer_seat: 0,
          my_hand: [
            makeCard(81, "Jink", "Heart", 4),
            makeCard(82, "Peach", "Diamond", 12),
          ],
          my_prompt: {
            id: 903,
            seat: 0,
            kind: {
              type: "PlayPhase",
              playable_cards: [],
              usable_skills: [
                makeSkillHint("Spear", {
                  source: "Equipment",
                  equip_slot: "Weapon",
                  wire_kind: "UseCard",
                  output_kind: "Slash",
                  eligible_cards: [81, 82],
                  min_cards: 2,
                  max_cards: 2,
                  valid_targets: [1, 7],
                  min_targets: 1,
                  max_targets: 1,
                  range_bypass: "AllCardsRed",
                  range_bypass_targets: [2, 3, 4, 5, 6],
                }),
              ],
            },
          },
        },
        {
          0: {
            general: 19, // JieHuanggai (Zhaxiang)
            equips: {
              weapon: makeCard(85, "Spear", "Spade", 12),
              armor: null,
              offensive_horse: null,
              defensive_horse: null,
            },
          },
          4: { distance_from_me: 4, in_my_attack_range: false },
        },
      ),
    );

    await page.getByTestId("equip-skill-slot-Weapon").click();
    await page.getByTestId("hand-card-81").click();
    await page.getByTestId("hand-card-82").click();
    await page.getByTestId("seat-card-4").click();
    await page.getByTestId("confirm-action-btn").click();

    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 903,
      action: {
        type: "UseCard",
        cards: [81, 82],
        targets: [4],
        as_card: "Slash",
        recast: false,
        skill_id: "Spear",
      },
    });
  });
});
