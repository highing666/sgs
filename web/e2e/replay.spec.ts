import fs from "node:fs";
import path from "node:path";

import { expect, test } from "@playwright/test";

import { startSgsServer, type RunningSgsServer } from "./helpers/server";

test.describe("M3-5 Replay Player Full-Stack E2E", () => {
  let server: RunningSgsServer;

  test.beforeEach(async () => {
    server = await startSgsServer({
      fixedSeed: 20260711,
      aiMinStepDelayMs: 0,
      aiMaxThinkMs: 10,
    });
  });

  test.afterEach(async () => {
    await server.stop();
  });

  test("complete match -> open replay -> verify hash badge -> God vs Seat view diff -> controls & log jump -> download & lossless re-upload", async ({
    browser,
  }) => {
    const context = await browser.newContext({
      viewport: { width: 1440, height: 900 },
      acceptDownloads: true,
    });
    const page = await context.newPage();

    const consoleErrors: string[] = [];
    page.on("pageerror", (err) => consoleErrors.push(`pageerror: ${err.message}`));
    page.on("console", (msg) => {
      if (msg.type() === "error") {
        consoleErrors.push(`console.error: ${msg.text()}`);
      }
    });

    try {
      // 1. Join Lobby as host and start a real 8-player match.
      await page.goto(server.baseUrl);
      await expect(page.getByTestId("join-form")).toBeVisible();
      await page.getByTestId("nickname-input").fill("曹操");
      await page.getByTestId("join-submit").click();
      await expect(page.getByTestId("lobby-view")).toBeVisible();

      await page.getByTestId("start-match-btn").click();
      await expect(page.getByTestId("draft-view")).toBeVisible();

      // Complete human draft pick until Playing tabletop appears.
      const draftDeadline = Date.now() + 15_000;
      while (Date.now() < draftDeadline) {
        if (await page.getByTestId("tabletop-view").isVisible()) {
          break;
        }
        const cand = page.locator('[data-testid^="draft-candidate-"]').first();
        if (await cand.isVisible()) {
          await cand.click();
        }
        await page.waitForTimeout(100);
      }
      await expect(page.getByTestId("tabletop-view")).toBeVisible({
        timeout: 10_000,
      });

      // Switch host to AI takeover to drive the real 8-player match cleanly to Finished.
      await page.getByTestId("governance-drawer-btn").click();
      await expect(page.getByTestId("governance-drawer")).toBeVisible();
      await page.getByTestId("toggle-ai-managed-曹操").click();
      await expect(page.getByTestId("finished-view")).toBeVisible({
        timeout: 30_000,
      });
      await expect(page.getByTestId("replay-ready-banner")).toBeVisible();

      // 2. Click one-click "查看本局复盘" on FinishedPanel.
      await expect(page.getByTestId("download-replay-btn")).toBeVisible();
      await page.getByTestId("open-replay-btn").click();
      await expect(page.getByTestId("replay-player-view")).toBeVisible({
        timeout: 15_000,
      });

      // 3. Verify state_hash deterministic verification badge & final hash hex format.
      const hashBadge = page.getByTestId("replay-hash-badge");
      await expect(hashBadge).toBeVisible();
      await expect(hashBadge).toContainText("哈希校验通过");
      const finalHashHex = await hashBadge.getAttribute("data-final-hash");
      expect(finalHashHex).toMatch(/^0x[0-9a-f]{16}$/);

      // 4. Default God View: all 8 uniform SeatCards visible, all 8 real roles revealed, all 8 hands visible.
      for (let s = 0; s < 8; s++) {
        await expect(page.getByTestId(`seat-card-${s}`)).toBeVisible();
        const roleText = await page.getByTestId(`seat-role-${s}`).innerText();
        expect(roleText.trim()).not.toBe("暗");
      }
      await expect(page.getByTestId("god-all-hands")).toBeVisible();
      for (let s = 0; s < 8; s++) {
        await expect(page.getByTestId(`god-seat-hand-${s}`)).toBeVisible();
      }

      // 5. Switch to single-seat view (Seat 1) and verify role & hand visibility difference!
      await page.getByTestId("view-mode-seat-1").click();
      await expect(page.getByTestId("god-all-hands")).toHaveCount(0);
      await expect(page.getByTestId("replay-seat-hand")).toBeVisible();

      // At the opening Playing frame, alive non-lord seats other than Seat 1 must have hidden ("暗") roles.
      let hiddenRoleCount = 0;
      for (const other of [2, 3, 4, 5, 6, 7]) {
        const roleText = (
          await page.getByTestId(`seat-role-${other}`).innerText()
        ).trim();
        if (roleText === "暗") {
          hiddenRoleCount += 1;
        }
      }
      expect(hiddenRoleCount).toBeGreaterThanOrEqual(5);

      // Switch back to God View -> all 8 roles & hands reappear.
      await page.getByTestId("view-mode-god").click();
      await expect(page.getByTestId("god-all-hands")).toBeVisible();
      for (let s = 0; s < 8; s++) {
        const roleText = (
          await page.getByTestId(`seat-role-${s}`).innerText()
        ).trim();
        expect(roleText).not.toBe("暗");
      }

      // 6. Test playback controls: First, Next, Prev, Last, Slider, Autoplay/Pause.
      const counter = page.getByTestId("replay-frame-counter");
      const totalFramesAttr = await counter.getAttribute("data-total-frames");
      const totalFrames = Number(totalFramesAttr);
      expect(totalFrames).toBeGreaterThan(10);

      await page.getByTestId("replay-first-btn").click();
      await expect(counter).toHaveAttribute("data-frame-idx", "0");

      await page.getByTestId("replay-next-btn").click();
      await expect(counter).toHaveAttribute("data-frame-idx", "1");

      await page.getByTestId("replay-prev-btn").click();
      await expect(counter).toHaveAttribute("data-frame-idx", "0");

      await page.getByTestId("replay-last-btn").click();
      await expect(counter).toHaveAttribute(
        "data-frame-idx",
        String(totalFrames - 1),
      );

      // Scrub timeline range slider to mid-match frame and verify frame counter updates.
      const sliderTarget = Math.max(2, Math.floor(totalFrames / 2));
      const slider = page.getByTestId("replay-timeline-slider");
      await slider.fill(String(sliderTarget));
      await expect(counter).toHaveAttribute(
        "data-frame-idx",
        String(sliderTarget),
      );

      // Autoplay from frame 0 advances automatically and pauses cleanly.
      await page.getByTestId("replay-first-btn").click();
      await expect(counter).toHaveAttribute("data-frame-idx", "0");
      await page.getByTestId("replay-play-pause-btn").click();
      await expect
        .poll(async () => Number(await counter.getAttribute("data-frame-idx")), {
          timeout: 5_000,
        })
        .toBeGreaterThan(0);
      await page.getByTestId("replay-play-pause-btn").click();

      // 7. Click a right battle-log entry to jump directly to its exact frame!
      const logEntries = page.locator('[data-testid^="replay-log-entry-"]');
      const logCount = await logEntries.count();
      expect(logCount).toBeGreaterThan(3);
      const targetLogEntry = logEntries.nth(Math.min(5, logCount - 1));
      const targetFrameIdx = await targetLogEntry.getAttribute("data-frame-idx");
      expect(targetFrameIdx).not.toBeNull();
      await targetLogEntry.click();
      await expect(counter).toHaveAttribute("data-frame-idx", targetFrameIdx!);

      // 8. Download Replay JSON from Replay Player and verify file contents.
      const [download] = await Promise.all([
        page.waitForEvent("download"),
        page.getByTestId("replay-download-btn").click(),
      ]);
      const downloadedPath = path.join(
        server.replaysDir,
        `downloaded-${download.suggestedFilename()}`,
      );
      await download.saveAs(downloadedPath);
      const downloadedRaw = fs.readFileSync(downloadedPath, "utf8");
      expect(downloadedRaw).toContain('"final_state_hash"');
      expect(downloadedRaw).toContain('"actions"');

      // 9. Return to FinishedPanel -> Rematch to Lobby -> Re-upload downloaded Replay JSON!
      await page.getByTestId("close-replay-btn").click();
      await expect(page.getByTestId("finished-view")).toBeVisible();
      await page.getByTestId("rematch-btn").click();
      await expect(page.getByTestId("lobby-view")).toBeVisible();

      await page
        .getByTestId("upload-replay-input")
        .setInputFiles(downloadedPath);
      await expect(page.getByTestId("replay-player-view")).toBeVisible({
        timeout: 15_000,
      });

      // Verify lossless 64-bit hash & total frame count reproduction after re-upload!
      await expect(page.getByTestId("replay-hash-badge")).toContainText(
        "哈希校验通过",
      );
      await expect(page.getByTestId("replay-hash-badge")).toHaveAttribute(
        "data-final-hash",
        finalHashHex!,
      );
      await expect(page.getByTestId("replay-frame-counter")).toHaveAttribute(
        "data-total-frames",
        String(totalFrames),
      );

      expect(consoleErrors).toEqual([]);
    } finally {
      await context.close();
    }
  });
});
