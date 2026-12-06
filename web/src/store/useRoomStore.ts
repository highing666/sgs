import { create } from "zustand";

import type {
  Action,
  ClientMessage,
  ErrorCode,
  HealthResponse,
  MemberId,
  PromptId,
  RoomControl,
  RoomPublicState,
  RoomSettings,
  ServerMessage,
} from "../generated/protocol";
import { useTableStore } from "./useTableStore";

export type WsStatus = "disconnected" | "connecting" | "connected" | "error";

export const SESSION_TOKEN_STORAGE_KEY = "sgs.session_token";
export const NICKNAME_STORAGE_KEY = "sgs.nickname";

export interface ErrorNotice {
  code: ErrorCode;
  reason: string;
}

interface RoomStoreState {
  wsStatus: WsStatus;
  health: HealthResponse | null;
  isLoopback: boolean;
  room: RoomPublicState | null;
  myMemberId: MemberId | null;
  myNickname: string | null;
  sessionToken: string | null;
  savedNickname: string;
  supersededNotice: string | null;
  errorNotice: ErrorNotice | null;
  socket: WebSocket | null;
  intentionalClose: boolean;
  reconnectAttempt: number;

  fetchHealth: () => Promise<void>;
  connect: () => void;
  disconnect: () => void;
  joinRoom: (nickname: string) => void;
  retakeSession: () => void;
  returnToJoinForm: () => void;
  sendRoomControl: (control: RoomControl) => void;
  updateSettings: (settings: RoomSettings) => void;
  kickOfflineMember: (memberId: MemberId) => void;
  transferHost: (targetMemberId: MemberId) => void;
  takeoverHost: (passcode: string | null) => void;
  leaveRoom: () => void;
  startMatch: () => void;
  setAiManaged: (memberId: MemberId, enabled: boolean) => void;
  reclaimSeat: () => void;
  abortMatch: (confirmed: boolean) => void;
  rematch: () => void;
  submitAction: (promptId: PromptId, action: Action) => void;
  clearError: () => void;
}

let reconnectTimer: ReturnType<typeof setTimeout> | null = null;

function clearReconnectTimer() {
  if (reconnectTimer !== null) {
    clearTimeout(reconnectTimer);
    reconnectTimer = null;
  }
}

function readStorage(key: string): string | null {
  try {
    return window.localStorage.getItem(key);
  } catch {
    return null;
  }
}

function writeStorage(key: string, value: string) {
  try {
    window.localStorage.setItem(key, value);
  } catch {
    // Ignore storage quota/privacy failures.
  }
}

function removeStorage(key: string) {
  try {
    window.localStorage.removeItem(key);
  } catch {
    // Ignore storage failures.
  }
}

function buildWsUrl(): string {
  const protocol = window.location.protocol === "https:" ? "wss:" : "ws:";
  return `${protocol}//${window.location.host}/ws`;
}

function sendClientMessage(ws: WebSocket | null, msg: ClientMessage): boolean {
  if (!ws || ws.readyState !== WebSocket.OPEN) {
    return false;
  }
  ws.send(JSON.stringify(msg));
  return true;
}

export const useRoomStore = create<RoomStoreState>((set, get) => ({
  wsStatus: "disconnected",
  health: null,
  isLoopback: false,
  room: null,
  myMemberId: null,
  myNickname: null,
  sessionToken: readStorage(SESSION_TOKEN_STORAGE_KEY),
  savedNickname: readStorage(NICKNAME_STORAGE_KEY) ?? "",
  supersededNotice: null,
  errorNotice: null,
  socket: null,
  intentionalClose: false,
  reconnectAttempt: 0,

  fetchHealth: async () => {
    try {
      const resp = await fetch("/api/health");
      if (!resp.ok) {
        return;
      }
      const health = (await resp.json()) as HealthResponse;
      set({ health });
    } catch {
      set({ health: null });
    }
  },

  connect: () => {
    const existing = get().socket;
    if (
      existing &&
      (existing.readyState === WebSocket.OPEN ||
        existing.readyState === WebSocket.CONNECTING)
    ) {
      return;
    }

    clearReconnectTimer();
    set({ wsStatus: "connecting", intentionalClose: false });

    const ws = new WebSocket(buildWsUrl());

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

      switch (msg.type) {
        case "Welcome":
          set({ isLoopback: msg.is_loopback });
          break;

        case "SessionAssigned":
          writeStorage(SESSION_TOKEN_STORAGE_KEY, msg.session_token);
          writeStorage(NICKNAME_STORAGE_KEY, msg.nickname);
          set({
            myMemberId: msg.member_id,
            myNickname: msg.nickname,
            sessionToken: msg.session_token,
            savedNickname: msg.nickname,
            supersededNotice: null,
            errorNotice: null,
          });
          break;

        case "RoomSnapshot": {
          const { myMemberId } = get();
          if (
            myMemberId &&
            !msg.room.members.some((m) => m.member_id === myMemberId)
          ) {
            // Member left or was kicked from the Lobby.
            removeStorage(SESSION_TOKEN_STORAGE_KEY);
            useTableStore.getState().resetTable();
            set({
              room: null,
              myMemberId: null,
              myNickname: null,
              sessionToken: null,
            });
          } else {
            if (msg.room.phase === "Lobby") {
              useTableStore.getState().resetTable();
            }
            set({ room: msg.room });
          }
          break;
        }

        case "GameFrame":
          useTableStore
            .getState()
            .applyGameFrame(msg.match_id, msg.view, msg.events, msg.drafting);
          break;

        case "ReplayReady":
          useTableStore.getState().setReplayReady({
            matchId: msg.match_id,
            result: msg.result,
            finalStateHashHex: msg.final_state_hash_hex,
            totalActions: msg.total_actions,
          });
          break;

        case "Error":
          if (msg.code === "SessionSuperseded") {
            // CRITICAL: Do NOT wipe localStorage here because the new tab in the
            // same browser shares localStorage and now owns this active SessionToken.
            clearReconnectTimer();
            set({
              supersededNotice: msg.reason,
              errorNotice: null,
            });
          } else if (msg.code === "InvalidSessionToken") {
            removeStorage(SESSION_TOKEN_STORAGE_KEY);
            set({
              sessionToken: null,
              myMemberId: null,
              myNickname: null,
              room: null,
              errorNotice: { code: msg.code, reason: msg.reason },
            });
          } else {
            set({
              errorNotice: { code: msg.code, reason: msg.reason },
            });
          }
          break;

        case "ActionRejected":
          useTableStore.getState().setActionError(msg.reason);
          set({
            errorNotice: { code: "InvalidPhase", reason: msg.reason },
          });
          break;

        case "Pong":
          break;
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
        reconnectTimer = setTimeout(() => {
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
    const token = readStorage(SESSION_TOKEN_STORAGE_KEY) ?? get().sessionToken;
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

  updateSettings: (settings: RoomSettings) => {
    get().sendRoomControl({ type: "UpdateSettings", settings });
  },

  kickOfflineMember: (memberId: MemberId) => {
    get().sendRoomControl({ type: "KickOfflineMember", member_id: memberId });
  },

  transferHost: (targetMemberId: MemberId) => {
    get().sendRoomControl({
      type: "TransferHost",
      target_member_id: targetMemberId,
    });
  },

  takeoverHost: (passcode: string | null) => {
    get().sendRoomControl({ type: "TakeoverHost", passcode });
  },

  leaveRoom: () => {
    const { socket } = get();
    sendClientMessage(socket, {
      type: "RoomControl",
      control: { type: "LeaveRoom" },
    });
    removeStorage(SESSION_TOKEN_STORAGE_KEY);
    useTableStore.getState().resetTable();
    set({
      room: null,
      myMemberId: null,
      myNickname: null,
      sessionToken: null,
      supersededNotice: null,
      errorNotice: null,
    });
  },

  startMatch: () => {
    get().sendRoomControl({ type: "StartMatch" });
  },

  setAiManaged: (memberId: MemberId, enabled: boolean) => {
    get().sendRoomControl({
      type: "SetAiManaged",
      member_id: memberId,
      enabled,
    });
  },

  reclaimSeat: () => {
    get().sendRoomControl({ type: "ReclaimSeat" });
  },

  abortMatch: (confirmed: boolean) => {
    get().sendRoomControl({ type: "AbortMatch", confirmed });
  },

  rematch: () => {
    get().sendRoomControl({ type: "Rematch" });
  },

  submitAction: (promptId: PromptId, action: Action) => {
    const { socket } = get();
    useTableStore.getState().clearActionError();
    if (
      !sendClientMessage(socket, {
        type: "SubmitAction",
        prompt_id: promptId,
        action,
      })
    ) {
      useTableStore.getState().setActionError("当前连接未就绪，无法提交操作");
    }
  },

  clearError: () => set({ errorNotice: null }),
}));
