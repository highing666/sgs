import { describe, expect, it } from "vitest";

import type {
  PlayerView,
  RoomPublicState,
  ServerMessage,
} from "../generated/protocol";
import {
  NICKNAME_STORAGE_KEY,
  SESSION_TOKEN_STORAGE_KEY,
  applyServerMessage,
  createInitialRoomProtocolState,
  type RoomProtocolState,
} from "./roomReducer";

function makeRoom(overrides: Partial<RoomPublicState> = {}): RoomPublicState {
  return {
    room_id: "room-1",
    phase: "Lobby",
    host_member_id: "m-1",
    max_humans: 8,
    settings: {
      ai_preset: "Standard",
      ai_max_think_ms: 2000,
      ai_min_step_delay_ms: 500,
      human_turn_timeout_secs: null,
    },
    members: [
      {
        member_id: "m-1",
        nickname: "曹操",
        online: true,
        is_host: true,
        seat: null,
        ai_takeover: false,
      },
    ],
    ...overrides,
  };
}

function makeMinimalView(): PlayerView {
  return {
    match_id: 1,
    frame_seq: 1,
    turn_count: 1,
    round: 1,
    status: "Playing",
    result: null,
    viewer_seat: 0,
    active_turn_seat: 0,
    active_phase: "Play",
    draw_pile_count: 100,
    discard_pile_count: 0,
    discard_pile_top: [],
    processing_zone: [],
    seats: [] as unknown as PlayerView["seats"],
    my_hand: [],
    my_role: "Lord",
    active_decision: null,
    my_prompt: null,
  };
}

describe("applyServerMessage", () => {
  it("records loopback flag on Welcome without side effects", () => {
    const initial = createInitialRoomProtocolState();
    const { state, effects } = applyServerMessage(initial, {
      type: "Welcome",
      protocol_version: 1,
      server_version: "0.1.0",
      is_loopback: true,
    });

    expect(state.isLoopback).toBe(true);
    expect(effects).toEqual([]);
  });

  it("persists session token and nickname on SessionAssigned and clears notices", () => {
    const initial: RoomProtocolState = {
      ...createInitialRoomProtocolState(),
      supersededNotice: "old notice",
      errorNotice: { code: "NicknameTaken", reason: "dup" },
    };

    const { state, effects } = applyServerMessage(initial, {
      type: "SessionAssigned",
      room_id: "room-1",
      member_id: "m-1",
      nickname: "曹操",
      session_token: "tok-abc",
      reconnected: false,
    });

    expect(state.myMemberId).toBe("m-1");
    expect(state.myNickname).toBe("曹操");
    expect(state.sessionToken).toBe("tok-abc");
    expect(state.savedNickname).toBe("曹操");
    expect(state.supersededNotice).toBeNull();
    expect(state.errorNotice).toBeNull();
    expect(effects).toEqual([
      { type: "WriteStorage", key: SESSION_TOKEN_STORAGE_KEY, value: "tok-abc" },
      { type: "WriteStorage", key: NICKNAME_STORAGE_KEY, value: "曹操" },
    ]);
  });

  it("resets table when RoomSnapshot enters Lobby, and preserves table during Playing", () => {
    const base: RoomProtocolState = {
      ...createInitialRoomProtocolState(),
      myMemberId: "m-1",
      myNickname: "曹操",
      sessionToken: "tok-abc",
    };

    const playingSnap = makeRoom({ phase: "Playing" });
    const resPlaying = applyServerMessage(base, {
      type: "RoomSnapshot",
      room: playingSnap,
    });
    expect(resPlaying.state.room).toEqual(playingSnap);
    expect(resPlaying.effects).toEqual([]);

    const lobbySnap = makeRoom({ phase: "Lobby" });
    const resLobby = applyServerMessage(resPlaying.state, {
      type: "RoomSnapshot",
      room: lobbySnap,
    });
    expect(resLobby.state.room).toEqual(lobbySnap);
    expect(resLobby.effects).toEqual([{ type: "ResetTable" }]);
  });

  it("clears session, removes stored token, and resets table when member is absent from RoomSnapshot (kicked/left)", () => {
    const base: RoomProtocolState = {
      ...createInitialRoomProtocolState(),
      myMemberId: "m-2",
      myNickname: "刘备",
      sessionToken: "tok-liubei",
      room: makeRoom(),
    };

    const { state, effects } = applyServerMessage(base, {
      type: "RoomSnapshot",
      room: makeRoom(), // only contains m-1
    });

    expect(state.room).toBeNull();
    expect(state.myMemberId).toBeNull();
    expect(state.myNickname).toBeNull();
    expect(state.sessionToken).toBeNull();
    expect(effects).toEqual([
      { type: "RemoveStorage", key: SESSION_TOKEN_STORAGE_KEY },
      { type: "ResetTable" },
    ]);
  });

  it("handles SessionSuperseded without wiping localStorage and clears reconnect timer", () => {
    const base: RoomProtocolState = {
      ...createInitialRoomProtocolState(),
      myMemberId: "m-1",
      sessionToken: "tok-shared",
      room: makeRoom({ phase: "Playing" }),
      errorNotice: { code: "InvalidPasscode", reason: "old" },
    };

    const { state, effects } = applyServerMessage(base, {
      type: "Error",
      code: "SessionSuperseded",
      reason: "该会话已在新标签页登录",
    });

    expect(state.supersededNotice).toBe("该会话已在新标签页登录");
    expect(state.errorNotice).toBeNull();
    expect(state.sessionToken).toBe("tok-shared");
    expect(state.room).toEqual(base.room);
    expect(effects).toEqual([{ type: "ClearReconnectTimer" }]);
  });

  it("clears stored token and room state on InvalidSessionToken", () => {
    const base: RoomProtocolState = {
      ...createInitialRoomProtocolState(),
      myMemberId: "m-1",
      myNickname: "曹操",
      sessionToken: "tok-stale",
      room: makeRoom(),
    };

    const { state, effects } = applyServerMessage(base, {
      type: "Error",
      code: "InvalidSessionToken",
      reason: "凭证已失效",
    });

    expect(state.sessionToken).toBeNull();
    expect(state.myMemberId).toBeNull();
    expect(state.myNickname).toBeNull();
    expect(state.room).toBeNull();
    expect(state.errorNotice).toEqual({
      code: "InvalidSessionToken",
      reason: "凭证已失效",
    });
    expect(effects).toEqual([
      { type: "RemoveStorage", key: SESSION_TOKEN_STORAGE_KEY },
    ]);
  });

  it("records generic errors without altering session or emitting effects", () => {
    const base: RoomProtocolState = {
      ...createInitialRoomProtocolState(),
      myMemberId: "m-1",
      sessionToken: "tok-1",
    };

    const { state, effects } = applyServerMessage(base, {
      type: "Error",
      code: "InvalidPasscode",
      reason: "口令错误",
    });

    expect(state.errorNotice).toEqual({
      code: "InvalidPasscode",
      reason: "口令错误",
    });
    expect(state.sessionToken).toBe("tok-1");
    expect(effects).toEqual([]);
  });

  it("emits table ingress effects for GameFrame, ReplayReady, and ActionRejected, and no-ops on Pong", () => {
    const base = createInitialRoomProtocolState();
    const view = makeMinimalView();

    const gf = applyServerMessage(base, {
      type: "GameFrame",
      match_id: "match-42",
      view,
      events: [{ type: "RoundStarted", round: 1 }],
      drafting: null,
    });
    expect(gf.state).toBe(base);
    expect(gf.effects).toEqual([
      {
        type: "ApplyGameFrame",
        matchId: "match-42",
        view,
        events: [{ type: "RoundStarted", round: 1 }],
        drafting: null,
      },
    ]);

    const rr = applyServerMessage(base, {
      type: "ReplayReady",
      match_id: "match-42",
      result: "LordLoyalistWin",
      final_state_hash_hex: "0xdeadbeef",
      total_actions: 88,
    });
    expect(rr.effects).toEqual([
      {
        type: "SetReplayReady",
        info: {
          matchId: "match-42",
          result: "LordLoyalistWin",
          finalStateHashHex: "0xdeadbeef",
          totalActions: 88,
        },
      },
    ]);

    const ar = applyServerMessage(base, {
      type: "ActionRejected",
      prompt_id: 7,
      reason: "目标不合法",
    });
    expect(ar.effects).toEqual([
      { type: "SetActionError", promptId: 7, reason: "目标不合法" },
    ]);

    const pong: ServerMessage = { type: "Pong", seq: 3 };
    const pg = applyServerMessage(base, pong);
    expect(pg.state).toBe(base);
    expect(pg.effects).toEqual([]);
  });
});
