import { create, type StoreApi, type UseBoundStore } from "zustand";

import type {
  Action,
  ClientMessage,
  HealthResponse,
  PromptId,
  RoomControl,
  ServerMessage,
} from "../generated/protocol";
import {
  NICKNAME_STORAGE_KEY,
  SESSION_TOKEN_STORAGE_KEY,
  applyServerMessage,
  createInitialRoomProtocolState,
  type ErrorNotice,
  type RoomEffect,
  type RoomProtocolState,
} from "./roomReducer";
import {
  WS_READY_STATE,
  createBrowserRoomTransport,
  type RoomSocket,
  type RoomTransport,
  type TableIngressSink,
  type TimerHandle,
} from "./roomTransport";
import { useTableStore } from "./useTableStore";

export { NICKNAME_STORAGE_KEY, SESSION_TOKEN_STORAGE_KEY };
export type { ErrorNotice, RoomEffect, RoomProtocolState };

export type WsStatus = "disconnected" | "connecting" | "connected" | "error";

export interface RoomStoreState extends RoomProtocolState {
  wsStatus: WsStatus;
  health: HealthResponse | null;
  socket: RoomSocket | null;
  intentionalClose: boolean;
  reconnectAttempt: number;

  fetchHealth: () => Promise<void>;
  connect: () => void;
  disconnect: () => void;
  joinRoom: (nickname: string) => void;
  retakeSession: () => void;
  returnToJoinForm: () => void;
  sendRoomControl: (control: RoomControl) => void;
  leaveRoom: () => void;
  submitAction: (promptId: PromptId, action: Action) => void;
  clearError: () => void;
}

function sendClientMessage(ws: RoomSocket | null, msg: ClientMessage): boolean {
  if (!ws || ws.readyState !== WS_READY_STATE.OPEN) {
    return false;
  }
  ws.send(JSON.stringify(msg));
  return true;
}

function selectProtocolState(state: RoomStoreState): RoomProtocolState {
  return {
    isLoopback: state.isLoopback,
    room: state.room,
    myMemberId: state.myMemberId,
    myNickname: state.myNickname,
    sessionToken: state.sessionToken,
    savedNickname: state.savedNickname,
    supersededNotice: state.supersededNotice,
    errorNotice: state.errorNotice,
  };
}

export function createRoomStore(
  transport: RoomTransport,
): UseBoundStore<StoreApi<RoomStoreState>> {
  let reconnectTimer: TimerHandle | null = null;

  const clearReconnectTimer = () => {
    if (reconnectTimer !== null) {
      transport.timers.clearTimeout(reconnectTimer);
      reconnectTimer = null;
    }
  };

  const runEffect = (effect: RoomEffect) => {
    switch (effect.type) {
      case "WriteStorage":
        transport.storage.setItem(effect.key, effect.value);
        break;
      case "RemoveStorage":
        transport.storage.removeItem(effect.key);
        break;
      case "ClearReconnectTimer":
        clearReconnectTimer();
        break;
      case "ResetTable":
        transport.table.resetTable();
        break;
      case "ApplyGameFrame":
        transport.table.applyGameFrame(
          effect.matchId,
          effect.view,
          effect.events,
          effect.drafting,
        );
        break;
      case "SetReplayReady":
        transport.table.setReplayReady(effect.info);
        break;
      case "SetActionError":
        transport.table.setActionError(effect.promptId, effect.reason);
        break;
    }
  };

  const initialProtocol = createInitialRoomProtocolState({
    sessionToken: transport.storage.getItem(SESSION_TOKEN_STORAGE_KEY),
    savedNickname: transport.storage.getItem(NICKNAME_STORAGE_KEY) ?? "",
  });

  return create<RoomStoreState>((set, get) => ({
    ...initialProtocol,
    wsStatus: "disconnected",
    health: null,
    socket: null,
    intentionalClose: false,
    reconnectAttempt: 0,

    fetchHealth: async () => {
      try {
        const health = await transport.fetchHealth();
        if (health !== null) {
          set({ health });
        }
      } catch {
        set({ health: null });
      }
    },

    connect: () => {
      const existing = get().socket;
      if (
        existing &&
        (existing.readyState === WS_READY_STATE.OPEN ||
          existing.readyState === WS_READY_STATE.CONNECTING)
      ) {
        return;
      }

      clearReconnectTimer();
      set({ wsStatus: "connecting", intentionalClose: false });

      const ws = transport.createSocket(transport.buildWsUrl());

      ws.onopen = () => {
        if (get().socket !== ws) {
          return;
        }
        set({ wsStatus: "connected", reconnectAttempt: 0 });

        const { sessionToken, savedNickname, supersededNotice } = get();
        if (sessionToken && !supersededNotice) {
          sendClientMessage(ws, {
            type: "JoinRoom",
            nickname: savedNickname,
            session_token: sessionToken,
          });
        }
      };

      ws.onmessage = (event) => {
        if (get().socket !== ws || typeof event.data !== "string") {
          return;
        }

        let msg: ServerMessage;
        try {
          msg = JSON.parse(event.data) as ServerMessage;
        } catch {
          return;
        }

        const { state: nextProtocol, effects } = applyServerMessage(
          selectProtocolState(get()),
          msg,
        );
        set(nextProtocol);
        for (const effect of effects) {
          runEffect(effect);
        }
      };

      ws.onerror = () => {
        if (get().socket !== ws) {
          return;
        }
        set({ wsStatus: "error" });
      };

      ws.onclose = () => {
        if (get().socket !== ws) {
          return;
        }
        const { intentionalClose, supersededNotice, reconnectAttempt } = get();
        set({
          socket: null,
          wsStatus: "disconnected",
        });

        if (!intentionalClose && !supersededNotice) {
          const delayMs = Math.min(300 * Math.pow(2, reconnectAttempt), 2000);
          set({ reconnectAttempt: reconnectAttempt + 1 });
          clearReconnectTimer();
          reconnectTimer = transport.timers.setTimeout(() => {
            get().connect();
          }, delayMs);
        }
      };

      set({ socket: ws });
    },

    disconnect: () => {
      clearReconnectTimer();
      const { socket } = get();
      set({ intentionalClose: true, socket: null, wsStatus: "disconnected" });
      if (socket) {
        socket.close();
      }
    },

    joinRoom: (nickname: string) => {
      const trimmed = nickname.trim();
      const { socket } = get();
      set({ errorNotice: null, supersededNotice: null, savedNickname: trimmed });
      if (
        !sendClientMessage(socket, {
          type: "JoinRoom",
          nickname: trimmed,
          session_token: null,
        })
      ) {
        set({
          errorNotice: {
            code: "InvalidMessage",
            reason: "尚未连接到服务器，请稍候重试",
          },
        });
      }
    },

    retakeSession: () => {
      const token =
        transport.storage.getItem(SESSION_TOKEN_STORAGE_KEY) ??
        get().sessionToken;
      set({ supersededNotice: null, errorNotice: null, sessionToken: token });
      get().connect();
    },

    returnToJoinForm: () => {
      set({
        supersededNotice: null,
        errorNotice: null,
        room: null,
        myMemberId: null,
        myNickname: null,
        sessionToken: null,
      });
      get().connect();
    },

    sendRoomControl: (control: RoomControl) => {
      const { socket } = get();
      set({ errorNotice: null });
      if (
        !sendClientMessage(socket, {
          type: "RoomControl",
          control,
        })
      ) {
        set({
          errorNotice: {
            code: "InvalidMessage",
            reason: "当前连接未就绪，无法发送房间指令",
          },
        });
      }
    },

    leaveRoom: () => {
      const { socket } = get();
      sendClientMessage(socket, {
        type: "RoomControl",
        control: { type: "LeaveRoom" },
      });
      transport.storage.removeItem(SESSION_TOKEN_STORAGE_KEY);
      transport.table.resetTable();
      set({
        room: null,
        myMemberId: null,
        myNickname: null,
        sessionToken: null,
        supersededNotice: null,
        errorNotice: null,
      });
    },

    submitAction: (promptId: PromptId, action: Action) => {
      const { socket } = get();
      transport.table.clearActionError();
      if (
        !sendClientMessage(socket, {
          type: "SubmitAction",
          prompt_id: promptId,
          action,
        })
      ) {
        transport.table.setActionError(promptId, "当前连接未就绪，无法提交操作");
      }
    },

    clearError: () => set({ errorNotice: null }),
  }));
}

const tableStoreIngress: TableIngressSink = {
  applyGameFrame: (matchId, view, events, drafting) =>
    useTableStore.getState().applyGameFrame(matchId, view, events, drafting),
  setReplayReady: (info) => useTableStore.getState().setReplayReady(info),
  setActionError: (promptId, reason) =>
    useTableStore.getState().setActionError(promptId, reason),
  clearActionError: () => useTableStore.getState().clearActionError(),
  resetTable: () => useTableStore.getState().resetTable(),
};

export const useRoomStore = createRoomStore(
  createBrowserRoomTransport(tableStoreIngress),
);
