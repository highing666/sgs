import React from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { App } from "./App";
import { GovernanceDrawer } from "./components/GovernanceDrawer";
import type { RoomPublicState } from "./generated/protocol";
import { useReplayStore } from "./store/useReplayStore";
import { useRoomStore } from "./store/useRoomStore";
import { useTableStore } from "./store/useTableStore";

function countTestId(html: string, testId: string): number {
  const matches = html.match(new RegExp(`data-testid="${testId}"`, "g"));
  return matches ? matches.length : 0;
}

function makeRoom(phase: RoomPublicState["phase"]): RoomPublicState {
  return {
    room_id: "room-shell-test",
    phase,
    host_member_id: "m-1",
    max_humans: 8,
    settings: {
      ai_preset: "Standard",
      ai_max_think_ms: 2500,
      ai_min_step_delay_ms: 500,
      human_turn_timeout_secs: null,
    },
    members: [
      {
        member_id: "m-1",
        nickname: "曹操",
        online: true,
        is_host: true,
        seat: phase === "Lobby" ? null : 0,
        ai_takeover: false,
      },
    ],
  };
}

function resetAllStores() {
  useRoomStore.setState({
    wsStatus: "connected",
    health: null,
    isLoopback: true,
    room: null,
    myMemberId: null,
    myNickname: null,
    sessionToken: null,
    savedNickname: "",
    supersededNotice: null,
    errorNotice: null,
    socket: null,
    intentionalClose: false,
    reconnectAttempt: 0,
  });
  useReplayStore.setState({
    isOpen: false,
    loading: false,
    frameLoading: false,
    error: null,
    meta: null,
    sourceMatchId: null,
    uploadedRawJson: null,
    currentFrameIdx: 0,
    viewMode: "god",
    currentFrame: null,
    frameCache: {},
    isPlaying: false,
    playbackSpeedMs: 600,
  });
  useTableStore.getState().resetTable();
}

describe("App shell unified overlays and replay upload", () => {
  beforeEach(() => {
    vi.spyOn(React, "useSyncExternalStore").mockImplementation(
      (_subscribe, getSnapshot) => getSnapshot(),
    );
  });

  afterEach(() => {
    vi.restoreAllMocks();
    resetAllStores();
  });

  it("keeps SessionSuperseded and error banners visible while ReplayPlayerView is open", () => {
    resetAllStores();
    useRoomStore.setState({
      room: makeRoom("Finished"),
      myMemberId: "m-1",
      supersededNotice: "该会话已在新标签页登录",
      errorNotice: { code: "InvalidPasscode", reason: "口令错误" },
    });
    useReplayStore.setState({
      isOpen: true,
      error: "复盘解析失败",
    });

    const html = renderToStaticMarkup(<App />);

    expect(countTestId(html, "replay-player-view")).toBe(1);
    expect(countTestId(html, "superseded-banner")).toBe(1);
    expect(countTestId(html, "error-banner")).toBe(1);
    expect(countTestId(html, "replay-error-banner")).toBe(1);
    expect(countTestId(html, "upload-replay-input")).toBe(1);
    expect(html).toContain("该会话已在新标签页登录");
    expect(html).toContain("口令错误");
    expect(html).toContain("复盘解析失败");
  });

  it("never renders a duplicate error banner inside GovernanceDrawer", () => {
    resetAllStores();
    useRoomStore.setState({
      room: makeRoom("Playing"),
      myMemberId: "m-1",
      errorNotice: { code: "InvalidPasscode", reason: "口令错误" },
    });

    const drawerHtml = renderToStaticMarkup(
      <GovernanceDrawer open={true} onClose={() => {}} />,
    );
    expect(countTestId(drawerHtml, "governance-error-banner")).toBe(0);
    expect(countTestId(drawerHtml, "error-banner")).toBe(0);

    const appHtml = renderToStaticMarkup(<App />);
    expect(countTestId(appHtml, "error-banner")).toBe(1);
    expect(appHtml).toContain("口令错误");
  });

  it("renders notices and local replay file input exactly once in JoinRoomView and LobbyView", () => {
    resetAllStores();
    useRoomStore.setState({
      supersededNotice: "被顶替",
      errorNotice: { code: "NicknameTaken", reason: "昵称已被占用" },
    });
    useReplayStore.setState({ error: "坏文件" });

    // JoinRoomView
    const joinHtml = renderToStaticMarkup(<App />);
    expect(countTestId(joinHtml, "join-form")).toBe(1);
    expect(countTestId(joinHtml, "superseded-banner")).toBe(1);
    expect(countTestId(joinHtml, "error-banner")).toBe(1);
    expect(countTestId(joinHtml, "replay-error-banner")).toBe(1);
    expect(countTestId(joinHtml, "upload-replay-input")).toBe(1);
    expect(countTestId(joinHtml, "join-upload-replay-input")).toBe(0);
    expect(countTestId(joinHtml, "join-upload-replay-btn")).toBe(1);

    // LobbyView
    useRoomStore.setState({
      room: makeRoom("Lobby"),
      myMemberId: "m-1",
    });
    const lobbyHtml = renderToStaticMarkup(<App />);
    expect(countTestId(lobbyHtml, "lobby-view")).toBe(1);
    expect(countTestId(lobbyHtml, "superseded-banner")).toBe(1);
    expect(countTestId(lobbyHtml, "error-banner")).toBe(1);
    expect(countTestId(lobbyHtml, "replay-error-banner")).toBe(1);
    expect(countTestId(lobbyHtml, "upload-replay-input")).toBe(1);
    expect(countTestId(lobbyHtml, "lobby-upload-replay-input")).toBe(0);
    expect(countTestId(lobbyHtml, "lobby-upload-replay-btn")).toBe(1);
  });

  it("renders replay-error-banner and upload-replay-input once in FinishedPanel and loaded ReplayPlayerView", () => {
    resetAllStores();
    useRoomStore.setState({
      room: makeRoom("Finished"),
      myMemberId: "m-1",
    });
    useTableStore.setState({
      view: {
        match_id: 1,
        frame_seq: 1,
        turn_count: 5,
        round: 2,
        status: "Finished",
        result: "LordLoyalistWin",
        viewer_seat: 0,
        active_turn_seat: 0,
        active_phase: null,
        draw_pile_count: 50,
        discard_pile_count: 50,
        discard_pile_top: [],
        processing_zone: [],
        seats: [] as unknown as NonNullable<
          ReturnType<typeof useTableStore.getState>["view"]
        >["seats"],
        my_hand: [],
        my_role: "Lord",
        active_decision: null,
        my_prompt: null,
      },
    });
    useReplayStore.setState({ error: "复盘不存在" });

    const finishedHtml = renderToStaticMarkup(<App />);
    expect(countTestId(finishedHtml, "finished-view")).toBe(1);
    expect(countTestId(finishedHtml, "replay-error-banner")).toBe(1);
    expect(countTestId(finishedHtml, "upload-replay-input")).toBe(1);

    useReplayStore.setState({
      isOpen: true,
      meta: {
        replay_id: "r-1",
        summary: {
          match_id: "m-1",
          engine_version: "0.1.0",
          ruleset_id: "standard-8p",
          initial_seed_hex: "0x1",
          result: "LordLoyalistWin",
          total_actions: 10,
          total_rounds: 2,
          total_turns: 5,
          draft_picks: [0, 1, 2, 3, 4, 5, 6, 7],
          roles: [
            "Lord",
            "Loyalist",
            "Loyalist",
            "Rebel",
            "Rebel",
            "Rebel",
            "Rebel",
            "Renegade",
          ],
        },
        total_frames: 11,
        hash_verified: true,
        final_state_hash: "0xabcd",
        events_index: [],
      },
    });

    const replayHtml = renderToStaticMarkup(<App />);
    expect(countTestId(replayHtml, "replay-player-view")).toBe(1);
    expect(countTestId(replayHtml, "replay-error-banner")).toBe(1);
    expect(countTestId(replayHtml, "upload-replay-input")).toBe(1);
    expect(countTestId(replayHtml, "replay-upload-input")).toBe(0);
    expect(countTestId(replayHtml, "replay-upload-btn")).toBe(1);
  });
});
