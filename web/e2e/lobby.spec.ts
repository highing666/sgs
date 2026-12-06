import { expect, test, type Page } from "@playwright/test";

import { startSgsServer, type RunningSgsServer } from "./helpers/server";

async function joinAs(page: Page, baseUrl: string, nickname: string) {
  await page.goto(baseUrl);
  await expect(page.getByTestId("join-form")).toBeVisible();
  await page.getByTestId("nickname-input").fill(nickname);
  await page.getByTestId("join-submit").click();
  await expect(page.getByTestId("lobby-view")).toBeVisible();
}

test.describe("M3-2 Lobby, Session Reconnect/Takeover, and Host Anti-Lockout", () => {
  let server: RunningSgsServer;

  test.beforeEach(async () => {
    server = await startSgsServer();
  });

  test.afterEach(async () => {
    await server.stop();
  });

  test("two independent browsers join, reject duplicate nickname, and sync host settings", async ({
    browser,
  }) => {
    const ctxA = await browser.newContext();
    const ctxB = await browser.newContext();
    const pageA = await ctxA.newPage();
    const pageB = await ctxB.newPage();

    try {
      await joinAs(pageA, server.baseUrl, "曹操");
      const rowA = pageA.getByTestId("member-row-曹操");
      await expect(rowA).toBeVisible();
      await expect(rowA).toContainText("房主");
      await expect(rowA).toContainText("在线");

      // Duplicate nickname is rejected with a clear Chinese error message.
      await pageB.goto(server.baseUrl);
      await pageB.getByTestId("nickname-input").fill("曹操");
      await pageB.getByTestId("join-submit").click();
      await expect(pageB.getByTestId("error-banner")).toContainText("已被占用");

      // Unique nickname succeeds and both clients see each other.
      await pageB.getByTestId("nickname-input").fill("刘备");
      await pageB.getByTestId("join-submit").click();
      await expect(pageB.getByTestId("lobby-view")).toBeVisible();

      await expect(pageA.getByTestId("member-row-刘备")).toContainText("在线");
      await expect(pageB.getByTestId("member-row-曹操")).toContainText("房主");

      // Host updates room settings and guest observes real-time sync.
      await pageA.getByTestId("setting-ai-preset").selectOption("Master");
      await pageA.getByTestId("setting-ai-max-think").fill("3500");
      await pageA.getByTestId("setting-ai-step-delay").fill("650");
      await pageA.getByTestId("setting-human-timeout-enabled").check();
      await pageA.getByTestId("setting-human-timeout-secs").fill("60");
      await pageA.getByTestId("save-settings-btn").click();

      await expect(pageB.getByTestId("setting-ai-preset")).toHaveValue("Master");
      await expect(pageB.getByTestId("setting-ai-max-think")).toHaveValue("3500");
      await expect(pageB.getByTestId("setting-ai-step-delay")).toHaveValue("650");
      await expect(
        pageB.getByTestId("setting-human-timeout-enabled"),
      ).toBeChecked();
      await expect(pageB.getByTestId("setting-human-timeout-secs")).toHaveValue(
        "60",
      );
    } finally {
      await ctxA.close();
      await ctxB.close();
    }
  });

  test("page reload preserves SessionToken in localStorage and auto-reconnects", async ({
    browser,
  }) => {
    const ctxA = await browser.newContext();
    const ctxB = await browser.newContext();
    const pageA = await ctxA.newPage();
    const pageB = await ctxB.newPage();

    try {
      await joinAs(pageA, server.baseUrl, "周瑜");
      await joinAs(pageB, server.baseUrl, "孙权");

      const tokenBefore = await pageA.evaluate(() =>
        window.localStorage.getItem("sgs.session_token"),
      );
      expect(tokenBefore).toBeTruthy();
      expect(tokenBefore!.length).toBeGreaterThanOrEqual(32);

      // Reload pageA and assert automatic Lobby restoration without re-entering nickname.
      await pageA.reload();
      await expect(pageA.getByTestId("lobby-view")).toBeVisible();
      await expect(pageA.getByTestId("member-row-周瑜")).toContainText("房主");
      await expect(pageA.getByTestId("member-row-周瑜")).toContainText("在线");
      await expect(pageB.getByTestId("member-row-周瑜")).toContainText("在线");

      const tokenAfter = await pageA.evaluate(() =>
        window.localStorage.getItem("sgs.session_token"),
      );
      expect(tokenAfter).toBe(tokenBefore);
    } finally {
      await ctxA.close();
      await ctxB.close();
    }
  });

  test("same-token new tab takes over session and gracefully disconnects old tab", async ({
    browser,
  }) => {
    const ctx = await browser.newContext();
    const tab1 = await ctx.newPage();

    try {
      await joinAs(tab1, server.baseUrl, "诸葛亮");
      const tokenBefore = await tab1.evaluate(() =>
        window.localStorage.getItem("sgs.session_token"),
      );
      expect(tokenBefore).toBeTruthy();

      // Open a second tab in the same BrowserContext (shares localStorage SessionToken).
      const tab2 = await ctx.newPage();
      await tab2.goto(server.baseUrl);

      await expect(tab2.getByTestId("lobby-view")).toBeVisible();
      await expect(tab2.getByTestId("member-row-诸葛亮")).toContainText("在线");

      // Old tab shows clear takeover banner and does NOT fight back or wipe localStorage.
      await expect(tab1.getByTestId("superseded-banner")).toBeVisible();
      await expect(tab1.getByTestId("superseded-banner")).toContainText(
        "新标签页",
      );

      // Wait briefly to confirm no reconnect oscillation occurs.
      await tab2.waitForTimeout(800);
      await expect(tab2.getByTestId("lobby-view")).toBeVisible();
      await expect(tab2.getByTestId("member-row-诸葛亮")).toContainText("在线");
      await expect(tab2.getByTestId("superseded-banner")).toBeHidden();
      const tokenAfter = await tab2.evaluate(() =>
        window.localStorage.getItem("sgs.session_token"),
      );
      expect(tokenAfter).toBe(tokenBefore);
    } finally {
      await ctx.close();
    }
  });

  test("host transfer, kick offline member, and one-time startup passcode takeover", async ({
    browser,
  }) => {
    const ctxA = await browser.newContext();
    const ctxB = await browser.newContext();
    const ctxC = await browser.newContext();
    const pageA = await ctxA.newPage();
    const pageB = await ctxB.newPage();
    const pageC = await ctxC.newPage();

    try {
      await joinAs(pageA, server.baseUrl, "司马懿");
      await joinAs(pageB, server.baseUrl, "郭嘉");
      await joinAs(pageC, server.baseUrl, "张辽");

      // Host A transfers host to B.
      await pageA
        .getByTestId("member-row-郭嘉")
        .getByTestId("transfer-host-btn")
        .click();
      await expect(pageA.getByTestId("member-row-郭嘉")).toContainText("房主");
      await expect(pageB.getByTestId("member-row-郭嘉")).toContainText("房主");

      // C disconnects -> B kicks offline C.
      await ctxC.close();
      await expect(pageB.getByTestId("member-row-张辽")).toContainText("离线");
      await pageB
        .getByTestId("member-row-张辽")
        .getByTestId("kick-member-btn")
        .click();
      await expect(pageB.getByTestId("member-row-张辽")).toHaveCount(0);
      await expect(pageA.getByTestId("member-row-张辽")).toHaveCount(0);

      // Non-host A fails with invalid passcode.
      await pageA.getByTestId("passcode-input").fill("BAD0-0000");
      await pageA.getByTestId("passcode-takeover-btn").click();
      await expect(pageA.getByTestId("error-banner")).toContainText("口令错误");

      // Non-host A succeeds with the real startup one-time passcode.
      await pageA.getByTestId("passcode-input").fill(server.adminPasscode);
      await pageA.getByTestId("passcode-takeover-btn").click();
      await expect(pageA.getByTestId("member-row-司马懿")).toContainText("房主");
      await expect(pageB.getByTestId("member-row-司马懿")).toContainText("房主");

      // Reusing the consumed one-time passcode from B is rejected.
      await pageB.getByTestId("passcode-input").fill(server.adminPasscode);
      await pageB.getByTestId("passcode-takeover-btn").click();
      await expect(pageB.getByTestId("error-banner")).toContainText("已使用");
    } finally {
      await ctxA.close();
      await ctxB.close();
      await ctxC.close().catch(() => {});
    }
  });

  test("localhost loopback takeover and host leave auto-succession", async ({
    browser,
  }) => {
    const ctxA = await browser.newContext();
    const ctxB = await browser.newContext();
    const pageA = await ctxA.newPage();
    const pageB = await ctxB.newPage();

    try {
      await joinAs(pageA, server.baseUrl, "吕布");
      await joinAs(pageB, server.baseUrl, "貂蝉");

      // Non-host B on 127.0.0.1 loopback can take over host without passcode.
      await expect(pageB.getByTestId("localhost-takeover-btn")).toBeVisible();
      await pageB.getByTestId("localhost-takeover-btn").click();
      await expect(pageA.getByTestId("member-row-貂蝉")).toContainText("房主");
      await expect(pageB.getByTestId("member-row-貂蝉")).toContainText("房主");

      // Host B clicks Leave Room -> returns to join form & host auto-succeeds to A.
      await pageB.getByTestId("leave-room-btn").click();
      await expect(pageB.getByTestId("join-form")).toBeVisible();
      await expect(pageA.getByTestId("member-row-吕布")).toContainText("房主");
      await expect(pageA.getByTestId("member-row-貂蝉")).toHaveCount(0);
    } finally {
      await ctxA.close();
      await ctxB.close();
    }
  });
});
