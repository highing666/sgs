import { expect, test } from "@playwright/test";

import {
  makeCard,
  makePlayerView,
  makeSkillHint,
  openMockTable,
  startStaticWebServer,
  type StaticWebServer,
} from "./helpers/mockTable";

/**
 * Focused browser smoke suite for tabletop DOM wiring, 8-Seat ring layout / viewport fit,
 * visual status rendering, and shell overlays.
 *
 * The complete 11-PromptKind interaction state matrix is covered headlessly by
 * `web/src/table/promptSession.test.ts` inside `make check-sandbox`.
 */
test.describe("Tabletop Browser Smoke: Layout, Visual States & Click-Only DOM Wiring", () => {
  let staticServer: StaticWebServer;

  test.beforeAll(async () => {
    staticServer = await startStaticWebServer();
  });

  test.afterAll(async () => {
    await staticServer.stop();
  });

  test("8-seat ring uniform boundingBox & viewport fit, de-AI-ified combat view, ProcessingZone virtual_as, and status visual indicators", async ({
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

    // 1. ALL 8 seat cards have identical uniform dimensions and fit inside the viewport.
    const viewport = page.viewportSize()!;
    const boxes = [];
    for (let s = 0; s < 8; s++) {
      const card = page.getByTestId(`seat-card-${s}`);
      await expect(card).toBeVisible();
      const box = await card.boundingBox();
      expect(box).not.toBeNull();
      expect(box!.x).toBeGreaterThanOrEqual(0);
      expect(box!.y).toBeGreaterThanOrEqual(0);
      expect(box!.x + box!.width).toBeLessThanOrEqual(viewport.width + 1);
      expect(box!.y + box!.height).toBeLessThanOrEqual(viewport.height + 1);
      boxes.push(box!);
    }
    const baseW = Math.round(boxes[0].width);
    const baseH = Math.round(boxes[0].height);
    for (let s = 1; s < 8; s++) {
      expect(Math.round(boxes[s].width)).toBe(baseW);
      expect(Math.round(boxes[s].height)).toBe(baseH);
    }

    // 2. Strictly de-AI-ified combat tabletop; only active_decision.seat is highlighted.
    const tableText = await page.getByTestId("tabletop-view").innerText();
    expect(tableText).not.toMatch(/AI\s*思考中|AI托管|真人|机器人/);
    for (let s = 0; s < 8; s++) {
      await expect(page.getByTestId(`seat-card-${s}`)).toHaveAttribute(
        "data-active-decision",
        s === 2 ? "true" : "false",
      );
    }

    // 3. Processing Zone renders virtual_as distinctly & visual status indicators appear.
    const procZone = page.getByTestId("processing-zone");
    await expect(procZone).toContainText("♥2");
    await expect(procZone).toContainText("视为【杀】");
    await expect(page.getByTestId("seat-chained-1")).toBeVisible();
    await expect(page.getByTestId("seat-drunk-1")).toBeVisible();
    await expect(page.getByTestId("seat-turned-over-2")).toBeVisible();
    await expect(page.getByTestId("seat-skills-sealed-2")).toBeVisible();
    await expect(page.getByTestId("battle-log")).toContainText("第 1 轮开始");
  });

  test("PlayPhase DOM wiring: Collateral 2-step badges, Recast, Equipment Zone skill vs card arbitration, and skill guide modal", async ({
    page,
  }) => {
    const view = makePlayerView(
      {
        viewer_seat: 0,
        my_hand: [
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
                valid_targets: [1, 2],
                secondary_targets: [],
                can_recast: true,
              },
            ],
            usable_skills: [
              makeSkillHint("Spear", {
                source: "Equipment",
                equip_slot: "Weapon",
                wire_kind: "UseCard",
                output_kind: "Slash",
                eligible_cards: [12, 13],
                min_cards: 2,
                max_cards: 2,
                valid_targets: [1],
                min_targets: 1,
                max_targets: 1,
              }),
              makeSkillHint("Zhiheng", {
                eligible_cards: [12, 13, 50],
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

    // 1. Collateral 2-step click wiring & ordered step badges
    await page.getByTestId("hand-card-12").click();
    await page.getByTestId("seat-card-3").click();
    await expect(page.getByTestId("seat-target-step-3")).toContainText("目标1");
    await page.getByTestId("seat-card-4").click();
    await expect(page.getByTestId("seat-target-step-4")).toContainText("目标2");
    await page.getByTestId("confirm-action-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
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

    // 2. IronChain Recast button click wiring
    harness.clearSubmittedActions();
    await page.getByTestId("hand-card-13").click();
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

    // 3. Equipment Zone DOM arbitration: Weapon slot flips from Spear skill to card #50 when Zhiheng activates
    harness.clearSubmittedActions();
    await expect(page.getByTestId("equip-skill-slot-Weapon")).toBeVisible();
    await expect(page.getByTestId("general-skills-bar")).not.toContainText(
      "丈八蛇矛",
    );
    await page.getByTestId("general-skill-Zhiheng").click();
    await expect(page.getByTestId("equip-skill-slot-Weapon")).toHaveCount(0);
    await page.getByTestId("equip-card-50").click();
    await page.getByTestId("confirm-action-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 101,
      action: {
        type: "UseActiveSkill",
        skill_id: "Zhiheng",
        cards: [50],
        targets: [],
        option: null,
      },
    });

    // 4. General skill guide modal renders without AI labels
    await page.getByTestId("general-guide-btn").click();
    const guideModal = page.getByTestId("general-guide-modal");
    await expect(guideModal).toBeVisible();
    await expect(guideModal).toContainText("界孙权");
    expect(await guideModal.innerText()).not.toMatch(/AI|真人|机器人/);
  });

  test("Overlay PromptPanel DOM wiring: RespondCard, blind ChooseZoneCard, GuanxingArrange, DistributeCards, SelectCards pool, TriggerSkill, ChooseOption", async ({
    page,
  }) => {
    // 1. RespondCard with NullifyContext + Kanpo conversion
    const harness = await openMockTable(page, staticServer.baseUrl, {
      view: makePlayerView(
        {
          viewer_seat: 0,
          active_turn_seat: 2,
          my_hand: [makeCard(71, "Slash", "Spade", 8)],
          my_prompt: {
            id: 301,
            seat: 0,
            kind: {
              type: "RespondCard",
              respond_kind: "Use",
              reason: "Nullification",
              required_cards: ["Nullification"],
              selectable_cards: [],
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
        { 0: { general: 15 } },
      ),
    });

    await expect(page.getByTestId("respond-kind-badge")).toContainText("使用");
    await expect(page.getByTestId("nullify-context-card")).toContainText(
      "第 2 层",
    );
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

    // 2. ChooseZoneCard: blind hand cards must not display numbered indices
    harness.clearSubmittedActions();
    harness.pushFrame(
      makePlayerView({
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
            judge_zone: [],
            allow_hand: true,
            allow_equip: true,
            allow_judge: false,
            reason: "Snatch",
          },
        },
      }),
    );

    const blind1 = page.getByTestId("zone-pick-hand-1");
    await expect(blind1).toBeVisible();
    expect(await blind1.innerText()).not.toMatch(/#?\d/);
    await blind1.click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 401,
      action: { type: "PickZoneCard", pick: { zone: "Hand", slot: 1 } },
    });

    // 3. GuanxingArrange DOM buttons (state owned by PromptSession, zero local React state)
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
    await page.getByTestId("guanxing-confirm-btn").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 402,
      action: { type: "SubmitGuanxing", top: [93, 91], bottom: [92] },
    });

    // 4. DistributeCards DOM buttons (state owned by PromptSession)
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

    await expect(page.getByTestId("distribute-confirm-btn")).toBeDisabled();
    await page.getByTestId("dist-card-95-target-1").click();
    await page.getByTestId("dist-card-96-target-3").click();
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

    // 5. SelectCards processing_zone pool + ChooseTriggerSkill + ChooseOption
    harness.clearSubmittedActions();
    harness.pushFrame(
      makePlayerView({
        viewer_seat: 0,
        processing_zone: [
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
            selectable_cards: [111],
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
      action: { type: "ConfirmCards", cards: [111] },
    });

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
            ],
          },
        },
      }),
    );
    await page.getByTestId("trigger-skill-Jianxiong").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 605,
      action: { type: "TriggerSkill", skill_id: "Jianxiong" },
    });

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
    await expect(page.getByTestId("prompt-option-1")).toContainText(
      "失去 1 点体力",
    );
    await page.getByTestId("prompt-option-1").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 606,
      action: { type: "SelectOption", option_index: 1 },
    });
  });

  test("Draft DOM wiring, ActionRejected non-blocking recovery + prompt_id reset, and single global error/superseded shell overlays", async ({
    page,
  }) => {
    // 1. DraftOther view renders revealed Lord + locked_seats and submits PickGeneral
    const harness = await openMockTable(page, staticServer.baseUrl, {
      phase: "Drafting",
      view: makePlayerView({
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
      drafting: {
        is_lord_pick: false,
        lord_general: 17,
        locked_seats: 0b00000011,
      },
    });

    await expect(page.getByTestId("draft-lord-revealed")).toContainText(
      "界孙权",
    );
    await expect(page.getByTestId("draft-seat-lock-0")).toContainText("已锁定");
    await page.getByTestId("draft-candidate-13").click();
    expect(await harness.waitForSubmitAction()).toEqual({
      prompt_id: 502,
      action: { type: "PickGeneral", general_id: 13 },
    });

    // 2. Playing phase: ActionRejected non-blocking recovery & prompt_id auto-reset
    const nonHostRoom = {
      room_id: "room-smoke-test",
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
          seat: 1,
          ai_takeover: false,
        },
        {
          member_id: "m-self",
          nickname: "测试主公",
          online: true,
          is_host: false,
          seat: 0,
          ai_takeover: false,
        },
      ],
    };

    harness.clearSubmittedActions();
    harness.send({ type: "RoomSnapshot", room: nonHostRoom });
    harness.pushFrame(
      makePlayerView({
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
      }),
    );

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
      "目标不合法",
    );

    // Switch target & resubmit without lockup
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

    // New prompt_id auto-resets draft & clears action-error-banner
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

    // 3. Single global error banner over GovernanceDrawer + SessionSuperseded surviving into Finished
    await page.getByTestId("governance-drawer-btn").click();
    await expect(page.getByTestId("governance-drawer")).toBeVisible();
    harness.send({
      type: "Error",
      code: "InvalidPasscode",
      reason: "一次性房主接管口令错误或已使用",
    });
    await expect(page.getByTestId("governance-error-banner")).toHaveCount(0);
    await expect(page.getByTestId("error-banner")).toHaveCount(1);
    await expect(page.getByTestId("error-banner")).toBeVisible();

    await page.getByTestId("close-governance-btn").click();
    harness.send({
      type: "Error",
      code: "SessionSuperseded",
      reason: "该会话已在新标签页或新设备登录，当前连接已断开",
    });
    await expect(page.getByTestId("superseded-banner")).toBeVisible();
    harness.send({
      type: "RoomSnapshot",
      room: { ...nonHostRoom, phase: "Finished" },
    });
    await expect(page.getByTestId("finished-view")).toBeVisible();
    await expect(page.getByTestId("superseded-banner")).toBeVisible();
  });
});
