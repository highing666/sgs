import { describe, expect, it, vi } from "vitest";

import type {
  ClientMessage,
  HealthResponse,
  PlayerView,
  RoomControl,
  RoomPublicState,
  ServerMessage,
} from "../generated/protocol";
import {
  NICKNAME_STORAGE_KEY,
  SESSION_TOKEN_STORAGE_KEY,
} from "./roomReducer";
import {
  WS_READY_STATE,
  type RoomSocket,
  type RoomStorage,
  type RoomTimers,
  type RoomTransport,
  type TableIngressSink,
  type TimerHandle,
} from "./roomTransport";
import { createRoomStore } from "./useRoomStore";

class FakeSocket implements RoomSocket {
  readyState: number = WS_READY_STATE.CONNECTING;
  readonly sent: ClientMessage[] = [];
  closed = false;
  onopen: (() => void) | null = null;
  onmessage: ((event: { data: unknown }) => void) | null = null;
  onerror: (() => void) | null = null;
  onclose: (() => void) | null = null;

  constructor(readonly url: string) {}

  send(data: string) {
    this.sent.push(JSON.parse(data) as ClientMessage);
  }

  close() {
    this.closed = true;
    this.readyState = WS_READY_STATE.CLOSED;
  }

  triggerOpen() {
    this.readyState = WS_READY_STATE.OPEN;
    this.onopen?.();
  }

  triggerServerMessage(msg: ServerMessage) {
    this.onmessage?.({ data: JSON.stringify(msg) });
  }

  triggerRawMessage(data: unknown) {
    this.onmessage?.({ data });
  }

  triggerError() {
    this.onerror?.();
  }

  triggerClose() {
    this.readyState = WS_READY_STATE.CLOSED;
    this.onclose?.();
  }
}

interface ScheduledTimer {
  id: number;
  delayMs: number;
  fn: () => void;
  cleared: boolean;
}

function createFakeTransport(opts?: {
  initialStorage?: Record<string, string>;
  healthResponse?: HealthResponse | null;
}) {
  const sockets: FakeSocket[] = [];
  const storageMap = new Map<string, string>(
    Object.entries(opts?.initialStorage ?? {}),
  );

  let nextTimerId = 1;
  const scheduledTimers: ScheduledTimer[] = [];

  const timers: RoomTimers = {
    setTimeout: (fn, ms) => {
      const entry: ScheduledTimer = {
        id: nextTimerId++,
        delayMs: ms,
        fn,
        cleared: false,
      };
      scheduledTimers.push(entry);
      return entry.id as unknown as TimerHandle;
    },
    clearTimeout: (handle) => {
      const id = handle as unknown as number;
      const entry = scheduledTimers.find((t) => t.id === id);
      if (entry) {
        entry.cleared = true;
      }
    },
  };

  const storage: RoomStorage = {
    getItem: (key) => storageMap.get(key) ?? null,
    setItem: (key, value) => {
      storageMap.set(key, value);
    },
    removeItem: (key) => {
      storageMap.delete(key);
    },
  };

  const table: TableIngressSink = {
    applyGameFrame: vi.fn(),
    setReplayReady: vi.fn(),
    setActionError: vi.fn(),
    clearActionError: vi.fn(),
    resetTable: vi.fn(),
  };

  const fetchHealth = vi.fn(async () => opts?.healthResponse ?? null);

  const transport: RoomTransport = {
    createSocket: (url) => {
      const sock = new FakeSocket(url);
      sockets.push(sock);
      return sock;
    },
    buildWsUrl: () => "ws://test.local/ws",
    timers,
    storage,
    fetchHealth,
    table,
  };

  const pendingTimers = () => scheduledTimers.filter((t) => !t.cleared);

  const runNextTimer = () => {
    const next = pendingTimers()[0];
    if (!next) {
      throw new Error("no pending timers to run");
    }
    next.cleared = true;
    next.fn();
    return next.delayMs;
  };

  return {
    transport,
    sockets,
    storageMap,
    scheduledTimers,
    pendingTimers,
    runNextTimer,
    table,
    fetchHealth,
  };
}

function makeRoom(overrides: Partial<RoomPublicState> = {}): RoomPublicState {
  return {
    room_id: "room-test",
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

describe("createRoomStore (injectable transport seam)", () => {
  it("auto-rejoins with stored session token on connect and ignores duplicate connect calls", () => {
    const fake = createFakeTransport({
      initialStorage: {
        [SESSION_TOKEN_STORAGE_KEY]: "tok-saved",
        [NICKNAME_STORAGE_KEY]: "周瑜",
      },
    });
    const store = createRoomStore(fake.transport);

    store.getState().connect();
    store.getState().connect(); // idempotent while CONNECTING
    expect(fake.sockets).toHaveLength(1);
    expect(store.getState().wsStatus).toBe("connecting");

    const ws = fake.sockets[0];
    ws.triggerOpen();
    store.getState().connect(); // idempotent while OPEN
    expect(fake.sockets).toHaveLength(1);
    expect(store.getState().wsStatus).toBe("connected");
    expect(ws.sent).toEqual([
      {
        type: "JoinRoom",
        nickname: "周瑜",
        session_token: "tok-saved",
      },
    ]);
  });

  it("reconnects with capped exponential backoff on unexpected close and stops on intentional disconnect", () => {
    const fake = createFakeTransport();
    const store = createRoomStore(fake.transport);

    store.getState().connect();
    fake.sockets[0].triggerClose();
    expect(store.getState().wsStatus).toBe("disconnected");
    expect(fake.pendingTimers().map((t) => t.delayMs)).toEqual([300]);

    expect(fake.runNextTimer()).toBe(300);
    expect(fake.sockets).toHaveLength(2);
    fake.sockets[1].triggerClose();
    expect(fake.pendingTimers().map((t) => t.delayMs)).toEqual([600]);

    expect(fake.runNextTimer()).toBe(600);
    fake.sockets[2].triggerClose();
    expect(fake.pendingTimers().map((t) => t.delayMs)).toEqual([1200]);

    expect(fake.runNextTimer()).toBe(1200);
    fake.sockets[3].triggerClose();
    expect(fake.pendingTimers().map((t) => t.delayMs)).toEqual([2000]);

    expect(fake.runNextTimer()).toBe(2000);
    fake.sockets[4].triggerClose();
    expect(fake.pendingTimers().map((t) => t.delayMs)).toEqual([2000]);

    // Successful open resets backoff back to 300ms.
    expect(fake.runNextTimer()).toBe(2000);
    fake.sockets[5].triggerOpen();
    expect(store.getState().reconnectAttempt).toBe(0);

    // Intentional disconnect cancels timers and does not reschedule on close.
    store.getState().disconnect();
    expect(fake.sockets[5].closed).toBe(true);
    fake.sockets[5].triggerClose();
    expect(fake.pendingTimers()).toHaveLength(0);
  });

  it("ignores callbacks from stale sockets after reconnect", () => {
    const fake = createFakeTransport();
    const store = createRoomStore(fake.transport);

    store.getState().connect();
    const first = fake.sockets[0];
    store.getState().disconnect();

    store.getState().connect();
    const second = fake.sockets[1];
    second.triggerOpen();

    // Late message / error / close from the old socket must not affect current state.
    first.triggerServerMessage({
      type: "Error",
      code: "InvalidPasscode",
      reason: "stale",
    });
    first.triggerError();
    first.triggerClose();

    expect(store.getState().wsStatus).toBe("connected");
    expect(store.getState().errorNotice).toBeNull();
  });

  it("preserves storage and suppresses reconnect on SessionSuperseded, then supports retakeSession and returnToJoinForm", () => {
    const fake = createFakeTransport();
    const store = createRoomStore(fake.transport);

    store.getState().connect();
    const ws1 = fake.sockets[0];
    ws1.triggerOpen();
    store.getState().joinRoom("  诸葛亮 ");
    expect(ws1.sent).toEqual([
      { type: "JoinRoom", nickname: "诸葛亮", session_token: null },
    ]);

    ws1.triggerServerMessage({
      type: "SessionAssigned",
      room_id: "room-test",
      member_id: "m-1",
      nickname: "诸葛亮",
      session_token: "tok-zgl",
      reconnected: false,
    });
    ws1.triggerServerMessage({
      type: "RoomSnapshot",
      room: makeRoom({ phase: "Playing" }),
    });
    expect(fake.storageMap.get(SESSION_TOKEN_STORAGE_KEY)).toBe("tok-zgl");

    // Supersede arrives before socket closes.
    ws1.triggerServerMessage({
      type: "Error",
      code: "SessionSuperseded",
      reason: "该会话已在新标签页登录",
    });
    ws1.triggerClose();

    // Storage token MUST remain intact for the new tab, and NO reconnect timer is scheduled.
    expect(fake.storageMap.get(SESSION_TOKEN_STORAGE_KEY)).toBe("tok-zgl");
    expect(store.getState().supersededNotice).toBe("该会话已在新标签页登录");
    expect(fake.pendingTimers()).toHaveLength(0);

    // Retake session reconnects and auto-rejoins with the stored token.
    store.getState().retakeSession();
    expect(fake.sockets).toHaveLength(2);
    const ws2 = fake.sockets[1];
    ws2.triggerOpen();
    expect(ws2.sent).toEqual([
      { type: "JoinRoom", nickname: "诸葛亮", session_token: "tok-zgl" },
    ]);

    // Supersede again and choose returnToJoinForm -> clears room/session in store, does NOT wipe shared storage.
    ws2.triggerServerMessage({
      type: "Error",
      code: "SessionSuperseded",
      reason: "再次被顶替",
    });
    ws2.triggerClose();

    store.getState().returnToJoinForm();
    expect(store.getState().room).toBeNull();
    expect(store.getState().myMemberId).toBeNull();
    expect(store.getState().sessionToken).toBeNull();
    expect(store.getState().supersededNotice).toBeNull();
    expect(fake.storageMap.get(SESSION_TOKEN_STORAGE_KEY)).toBe("tok-zgl");
    expect(fake.sockets).toHaveLength(3);
    fake.sockets[2].triggerOpen();
    // No auto-rejoin because local sessionToken was cleared.
    expect(fake.sockets[2].sent).toEqual([]);
  });

  it("dispatches typed RoomControl commands directly and removes the 9 pass-through methods", () => {
    const fake = createFakeTransport();
    const store = createRoomStore(fake.transport);

    // None of the 9 one-line RoomControl pass-through methods may exist on the store.
    const stateObj = store.getState() as unknown as Record<string, unknown>;
    for (const removed of [
      "updateSettings",
      "kickOfflineMember",
      "transferHost",
      "takeoverHost",
      "startMatch",
      "setAiManaged",
      "reclaimSeat",
      "abortMatch",
      "rematch",
    ]) {
      expect(stateObj[removed]).toBeUndefined();
    }

    // Sending control while disconnected sets a clear error notice.
    store.getState().sendRoomControl({ type: "StartMatch" });
    expect(store.getState().errorNotice?.code).toBe("InvalidMessage");

    store.getState().connect();
    const ws = fake.sockets[0];
    ws.triggerOpen();

    const controls: RoomControl[] = [
      {
        type: "UpdateSettings",
        settings: {
          ai_preset: "Master",
          ai_max_think_ms: 3500,
          ai_min_step_delay_ms: 650,
          human_turn_timeout_secs: 60,
        },
      },
      { type: "KickOfflineMember", member_id: "m-2" },
      { type: "TransferHost", target_member_id: "m-2" },
      { type: "TakeoverHost", passcode: "ABCD-1234" },
      { type: "StartMatch" },
      { type: "SetAiManaged", member_id: "m-2", enabled: true },
      { type: "ReclaimSeat" },
      { type: "AbortMatch", confirmed: true },
      { type: "Rematch" },
    ];

    for (const control of controls) {
      store.getState().sendRoomControl(control);
    }

    expect(store.getState().errorNotice).toBeNull();
    expect(ws.sent).toEqual(
      controls.map((control) => ({ type: "RoomControl", control })),
    );
  });

  it("resets table via injected sink on Lobby transition, member kick, and leaveRoom, and routes GameFrame/ReplayReady/ActionRejected/submitAction", () => {
    const fake = createFakeTransport();
    const store = createRoomStore(fake.transport);

    store.getState().connect();
    const ws = fake.sockets[0];
    ws.triggerOpen();

    ws.triggerServerMessage({
      type: "SessionAssigned",
      room_id: "room-test",
      member_id: "m-1",
      nickname: "曹操",
      session_token: "tok-cc",
      reconnected: false,
    });

    // Playing snapshot does not reset table.
    ws.triggerServerMessage({
      type: "RoomSnapshot",
      room: makeRoom({ phase: "Playing" }),
    });
    expect(fake.table.resetTable).not.toHaveBeenCalled();

    // GameFrame, ReplayReady, ActionRejected route through table sink.
    const view = makeMinimalView();
    ws.triggerServerMessage({
      type: "GameFrame",
      match_id: "m-99",
      view,
      events: [],
      drafting: null,
    });
    expect(fake.table.applyGameFrame).toHaveBeenCalledWith(
      "m-99",
      view,
      [],
      null,
    );

    ws.triggerServerMessage({
      type: "ActionRejected",
      prompt_id: 5,
      reason: "卡牌不可用",
    });
    expect(fake.table.setActionError).toHaveBeenCalledWith(5, "卡牌不可用");

    ws.triggerServerMessage({
      type: "ReplayReady",
      match_id: "m-99",
      result: "RebelWin",
      final_state_hash_hex: "0x1234",
      total_actions: 12,
    });
    expect(fake.table.setReplayReady).toHaveBeenCalledWith({
      matchId: "m-99",
      result: "RebelWin",
      finalStateHashHex: "0x1234",
      totalActions: 12,
    });

    // submitAction clears action error and sends SubmitAction.
    store.getState().submitAction(5, { type: "Pass" });
    expect(fake.table.clearActionError).toHaveBeenCalledTimes(1);
    expect(ws.sent[ws.sent.length - 1]).toEqual({
      type: "SubmitAction",
      prompt_id: 5,
      action: { type: "Pass" },
    });

    // Lobby snapshot (e.g. after Rematch or AbortMatch) resets table.
    ws.triggerServerMessage({
      type: "RoomSnapshot",
      room: makeRoom({ phase: "Lobby" }),
    });
    expect(fake.table.resetTable).toHaveBeenCalledTimes(1);

    // leaveRoom sends LeaveRoom, clears storage token, resets table, and clears state.
    store.getState().leaveRoom();
    expect(ws.sent[ws.sent.length - 1]).toEqual({
      type: "RoomControl",
      control: { type: "LeaveRoom" },
    });
    expect(fake.storageMap.has(SESSION_TOKEN_STORAGE_KEY)).toBe(false);
    expect(fake.table.resetTable).toHaveBeenCalledTimes(2);
    expect(store.getState().room).toBeNull();
    expect(store.getState().myMemberId).toBeNull();

    // submitAction when disconnected reports action error via sink.
    store.getState().disconnect();
    store.getState().submitAction(6, { type: "Pass" });
    expect(fake.table.setActionError).toHaveBeenLastCalledWith(
      6,
      "当前连接未就绪，无法提交操作",
    );
  });

  it("loads health response via injected transport", async () => {
    const fake = createFakeTransport({
      healthResponse: {
        status: "ok",
        version: "0.3.0",
        protocol_version: 2,
      },
    });
    const store = createRoomStore(fake.transport);

    await store.getState().fetchHealth();
    expect(store.getState().health).toEqual({
      status: "ok",
      version: "0.3.0",
      protocol_version: 2,
    });
  });
});
