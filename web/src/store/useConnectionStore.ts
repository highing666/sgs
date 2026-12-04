import { create } from "zustand";

import type {
  ClientMessage,
  HealthResponse,
  ServerMessage,
} from "../generated/protocol";

export type WsStatus = "disconnected" | "connecting" | "connected" | "error";

interface ConnectionState {
  status: WsStatus;
  health: HealthResponse | null;
  lastMessage: ServerMessage | null;
  pingSeq: number;
  socket: WebSocket | null;
  fetchHealth: () => Promise<void>;
  connect: () => void;
  sendPing: () => void;
  disconnect: () => void;
}

function buildWsUrl(): string {
  const protocol = window.location.protocol === "https:" ? "wss:" : "ws:";
  return `${protocol}//${window.location.host}/ws`;
}

export const useConnectionStore = create<ConnectionState>((set, get) => ({
  status: "disconnected",
  health: null,
  lastMessage: null,
  pingSeq: 0,
  socket: null,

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

    set({ status: "connecting" });
    const ws = new WebSocket(buildWsUrl());

    ws.onopen = () => {
      if (get().socket !== ws) {
        return;
      }
      set({ status: "connected" });
    };

    ws.onmessage = (event) => {
      if (get().socket !== ws || typeof event.data !== "string") {
        return;
      }
      try {
        const msg = JSON.parse(event.data) as ServerMessage;
        set({ lastMessage: msg });
      } catch {
        // Ignore malformed payloads in M0 smoke client.
      }
    };

    ws.onerror = () => {
      if (get().socket !== ws) {
        return;
      }
      set({ status: "error" });
    };

    ws.onclose = () => {
      if (get().socket !== ws) {
        return;
      }
      set((state) => ({
        status: state.status === "error" ? "error" : "disconnected",
        socket: null,
      }));
    };

    set({ socket: ws });
  },

  sendPing: () => {
    const { socket, pingSeq } = get();
    if (!socket || socket.readyState !== WebSocket.OPEN) {
      return;
    }
    const nextSeq = pingSeq + 1;
    const msg: ClientMessage = { type: "Ping", seq: nextSeq };
    socket.send(JSON.stringify(msg));
    set({ pingSeq: nextSeq });
  },

  disconnect: () => {
    const { socket } = get();
    if (socket) {
      socket.close();
    }
    set({ socket: null, status: "disconnected" });
  },
}));
