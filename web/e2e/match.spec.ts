import fs from "node:fs";
import path from "node:path";

import { expect, test, type Page } from "@playwright/test";

import type { ServerMessage, ViewEvent, Zone } from "../src/generated/protocol";
import { startSgsServer, type RunningSgsServer } from "./helpers/server";

interface WsAuditCollector {
  label: string;
  gameFrameCount: number;
  violations: string[];
}

function isHiddenZone(zone: Zone): boolean {
  if (zone === "DrawPile") return true;
  if (typeof zone === "object" && "Hand" in zone) return true;
  if (
    typeof zone === "object" &&
    "SpecialPile" in zone &&
    zone.SpecialPile[1] === "Qianxun"
  ) {
    return true;
  }
  return false;
}

function touchesViewerPrivateZone(zone: Zone, viewerSeat: number): boolean {
  if (typeof zone === "object" && "Hand" in zone && zone.Hand === viewerSeat) {
    return true;
  }
  if (
    typeof zone === "object" &&
    "SpecialPile" in zone &&
    zone.SpecialPile[0] === viewerSeat &&
    zone.SpecialPile[1] === "Qianxun"
  ) {
    return true;
  }
  return false;
}

function attachWsZeroLeakageAudit(page: Page, label: string): WsAuditCollector {
  const collector: WsAuditCollector = {
    label,
    gameFrameCount: 0,
    violations: [],
  };

  page.on("websocket", (ws) => {
    ws.on("framereceived", (frame) => {
      if (typeof frame.payload !== "string") {
        return;
      }
      const raw = frame.payload;
      let msg: ServerMessage;
      try {
        msg = JSON.parse(raw) as ServerMessage;
      } catch {
        return;
      }

      if (msg.type !== "GameFrame") {
        return;
      }

      collector.gameFrameCount += 1;

      // 1. Zero AI markers and zero draw-pile contents in any GameFrame wire payload.
      for (const forbidden of [
        '"is_ai"',
        '"ai_takeover"',
        '"ai_thinking"',
        '"draw_pile":',
      ]) {
        if (raw.includes(forbidden)) {
          collector.violations.push(
            `[${label}] GameFrame leaked forbidden key ${forbidden}`,
          );
        }
      }

      const { view, events, drafting } = msg;
      const viewerSeat = view.viewer_seat;
      if (viewerSeat === null) {
        return;
      }
      const viewerAlive = view.seats[viewerSeat]?.alive ?? false;

      if (view.status !== "Finished") {
        // 2. Zero unrevealed Role leakage for alive non-lord other seats.
        for (const sv of view.seats) {
          if (sv.seat !== viewerSeat && sv.seat !== 0 && sv.alive && sv.role !== null) {
            collector.violations.push(
              `[${label}] Leaked hidden Role ${sv.role} of alive seat ${sv.seat} to viewer ${viewerSeat}`,
            );
          }
        }

        // 3. Zero unrevealed General leakage during Drafting.
        if (view.status === "Drafting") {
          for (const sv of view.seats) {
            const isRevealedLord =
              sv.seat === 0 && drafting !== null && !drafting.is_lord_pick;
            if (sv.seat !== viewerSeat && !isRevealedLord && sv.general !== null) {
              collector.violations.push(
                `[${label}] Leaked unrevealed General ${sv.general} of seat ${sv.seat} during Drafting`,
              );
            }
          }
        }

        // 4. Dead pre-finish viewers receive public-only view & zero hidden CardIds.
        if (!viewerAlive) {
          if (view.my_hand.length > 0) {
            collector.violations.push(
              `[${label}] Dead pre-finish viewer ${viewerSeat} received non-empty my_hand`,
            );
          }
          if (view.my_prompt !== null) {
            collector.violations.push(
              `[${label}] Dead pre-finish viewer ${viewerSeat} received my_prompt`,
            );
          }
        }

        // 5. Zero hidden CardId leakage in projected ViewEvents.
        for (const ev of events as ViewEvent[]) {
          if (ev.type === "CardsMoved") {
            const bothHidden = isHiddenZone(ev.from) && isHiddenZone(ev.to);
            const maySeePrivate =
              viewerAlive &&
              (touchesViewerPrivateZone(ev.from, viewerSeat) ||
                touchesViewerPrivateZone(ev.to, viewerSeat));
            if (bothHidden && !maySeePrivate && ev.cards !== null) {
              collector.violations.push(
                `[${label}] Leaked hidden CardsMoved CardIds ${JSON.stringify(ev.cards)} to viewer ${viewerSeat}`,
              );
            }
          } else if (ev.type === "CardMoveSkipped") {
            const bothHidden =
              isHiddenZone(ev.expected_from) && isHiddenZone(ev.actual_zone);
            const maySeePrivate =
              viewerAlive &&
              (touchesViewerPrivateZone(ev.expected_from, viewerSeat) ||
                touchesViewerPrivateZone(ev.actual_zone, viewerSeat));
            if (bothHidden && !maySeePrivate && ev.card_id !== null) {
              collector.violations.push(
                `[${label}] Leaked hidden CardMoveSkipped CardId ${ev.card_id} to viewer ${viewerSeat}`,
              );
            }
          }
        }
      }
    });
  });

  return collector;
}

async function joinAs(page: Page, baseUrl: string, nickname: string) {
  await page.goto(baseUrl);
  await expect(page.getByTestId("join-form")).toBeVisible();
  await page.getByTestId("nickname-input").fill(nickname);
  await page.getByTestId("join-submit").click();
  await expect(page.getByTestId("lobby-view")).toBeVisible();
}

test.describe("M3-3 Full Match Lifecycle, Parallel Draft, Reconnect, Governance AI Takeover & Zero-Leakage", () => {
  let server: RunningSgsServer;

  test.beforeEach(async () => {
    server = await startSgsServer({
      fixedSeed: 20260707,
      aiMinStepDelayMs: 0,
      aiMaxThinkMs: 10,
    });
  });

  test.afterEach(async () => {
    await server.stop();
  });

  test("full 8-player match flow with parallel draft, mid-game reload, AI takeover, replay persistence, rematch, and zero WS leakage", async ({
    browser,
  }) => {
    const ctxA = await browser.newContext({
      viewport: { width: 1440, height: 900 },
    });
    const ctxB = await browser.newContext({
      viewport: { width: 1440, height: 900 },
    });
    const ctxC = await browser.newContext({
      viewport: { width: 1440, height: 900 },
    });
    const pageA = await ctxA.newPage();
    const pageB = await ctxB.newPage();
    const pageC = await ctxC.newPage();

    const auditA = attachWsZeroLeakageAudit(pageA, "曹操");
    const auditB = attachWsZeroLeakageAudit(pageB, "刘备");
    const auditC = attachWsZeroLeakageAudit(pageC, "孙权");

    try {
      // 1. Join Lobby with 3 independent human BrowserContexts.
      await joinAs(pageA, server.baseUrl, "曹操");
      await joinAs(pageB, server.baseUrl, "刘备");
      await joinAs(pageC, server.baseUrl, "孙权");

      // Host starts the 8-player match.
      await expect(pageA.getByTestId("start-match-btn")).toBeVisible();
      await pageA.getByTestId("start-match-btn").click();

      const pages = [pageA, pageB, pageC];
      for (const p of pages) {
        await expect(p.getByTestId("draft-view")).toBeVisible();
      }

      // 2. Two-phase parallel drafting: click any available candidate on each page until all enter Playing.
      const draftDeadline = Date.now() + 15_000;
      let sawOthersPickLockedBar = false;
      while (Date.now() < draftDeadline) {
        const allPlaying = await Promise.all(
          pages.map((p) => p.getByTestId("tabletop-view").isVisible()),
        );
        if (allPlaying.every(Boolean)) {
          break;
        }

        for (const p of pages) {
          if (await p.getByTestId("draft-locked-seats").isVisible()) {
            sawOthersPickLockedBar = true;
          }
          const firstCandidate = p.locator('[data-testid^="draft-candidate-"]').first();
          if (await firstCandidate.isVisible()) {
            await firstCandidate.click();
          }
        }
        await pageA.waitForTimeout(150);
      }

      expect(sawOthersPickLockedBar).toBe(true);
      for (const p of pages) {
        await expect(p.getByTestId("tabletop-view")).toBeVisible({
          timeout: 10_000,
        });
      }

      // Verify 8 uniform seat cards + right persistent Chinese battle log + de-AI'd table.
      for (let s = 0; s < 8; s++) {
        await expect(pageA.getByTestId(`seat-card-${s}`)).toBeVisible();
      }
      await expect(pageA.getByTestId("battle-log")).toBeVisible();
      const tableText = await pageA.getByTestId("tabletop-view").innerText();
      expect(tableText).not.toContain("AI 思考中");
      expect(tableText).not.toContain("机器人");

      // 3. Mid-game refresh reconnect on pageB restores its seat & tabletop seamlessly.
      await pageB.reload();
      await expect(pageB.getByTestId("tabletop-view")).toBeVisible({
        timeout: 10_000,
      });
      await expect(pageB.getByTestId("my-hand")).toBeVisible();
      for (let s = 0; s < 8; s++) {
        await expect(pageB.getByTestId(`seat-card-${s}`)).toBeVisible();
      }

      // 4. Host opens Governance Drawer and switches all 3 humans to AI takeover to drive match to Finished.
      await pageA.getByTestId("governance-drawer-btn").click();
      await expect(pageA.getByTestId("governance-drawer")).toBeVisible();

      for (const nick of ["曹操", "刘备", "孙权"]) {
        const toggleBtn = pageA.getByTestId(`toggle-ai-managed-${nick}`);
        await expect(toggleBtn).toBeVisible();
        await toggleBtn.click();
      }
      const closeGovBtn = pageA.getByTestId("close-governance-btn");
      if (await closeGovBtn.isVisible()) {
        await closeGovBtn.click({ timeout: 1_000 }).catch(() => {
          // With 0ms AI step delay, toggling the last human may immediately finish
          // the match and unmount TabletopView/GovernanceDrawer.
        });
      }

      // Wait for all 3 pages to reach Finished with full 8-seat role reveal & ReplayReady banner.
      for (const p of pages) {
        await expect(p.getByTestId("finished-view")).toBeVisible({
          timeout: 30_000,
        });
        await expect(p.getByTestId("replay-ready-banner")).toBeVisible();
        for (let s = 0; s < 8; s++) {
          await expect(p.getByTestId(`finished-role-${s}`)).toBeVisible();
        }
      }

      // Verify Replay JSON file was atomically persisted in --replays-dir.
      const replayFiles = fs
        .readdirSync(server.replaysDir)
        .filter((f) => f.endsWith(".json"));
      expect(replayFiles.length).toBeGreaterThanOrEqual(1);
      const replayContent = fs.readFileSync(
        path.join(server.replaysDir, replayFiles[0]),
        "utf8",
      );
      expect(replayContent).toContain('"final_state_hash"');
      expect(replayContent).toContain('"actions"');

      // 5. Host clicks one-click Rematch -> all 3 online humans return to Lobby.
      await pageA.getByTestId("rematch-btn").click();
      for (const p of pages) {
        await expect(p.getByTestId("lobby-view")).toBeVisible({
          timeout: 10_000,
        });
        await expect(p.getByTestId("member-row-曹操")).toBeVisible();
        await expect(p.getByTestId("member-row-刘备")).toBeVisible();
        await expect(p.getByTestId("member-row-孙权")).toBeVisible();
      }

      // 6. Assert zero WS leakage across every frame on every browser page!
      for (const audit of [auditA, auditB, auditC]) {
        expect(
          audit.gameFrameCount,
          `${audit.label} should have observed live GameFrames over WS`,
        ).toBeGreaterThan(5);
        expect(
          audit.violations,
          `${audit.label} zero-leakage WS audit violations`,
        ).toEqual([]);
      }
    } finally {
      await ctxA.close();
      await ctxB.close();
      await ctxC.close();
    }
  });
});
