import type {
  DraftingPublicState,
  HealthResponse,
  PlayerView,
  PromptId,
  ViewEvent,
} from "../generated/protocol";
import type { ReplayReadyInfo } from "./useTableStore";

export const WS_READY_STATE = {
  CONNECTING: 0,
  OPEN: 1,
  CLOSING: 2,
  CLOSED: 3,
} as const;

export interface RoomSocket {
  readonly readyState: number;
  send(data: string): void;
  close(): void;
  onopen: (() => void) | null;
  onmessage: ((event: { data: unknown }) => void) | null;
  onerror: (() => void) | null;
  onclose: (() => void) | null;
}

export type TimerHandle = ReturnType<typeof setTimeout>;

export interface RoomTimers {
  setTimeout: (fn: () => void, ms: number) => TimerHandle;
  clearTimeout: (handle: TimerHandle) => void;
}

export interface RoomStorage {
  getItem: (key: string) => string | null;
  setItem: (key: string, value: string) => void;
  removeItem: (key: string) => void;
}

export interface TableIngressSink {
  applyGameFrame: (
    matchId: string,
    view: PlayerView,
    events: ViewEvent[],
    drafting: DraftingPublicState | null,
  ) => void;
  setReplayReady: (info: ReplayReadyInfo) => void;
  setActionError: (promptId: PromptId | null, reason: string) => void;
  clearActionError: () => void;
  resetTable: () => void;
}

export type FetchHealthFn = () => Promise<HealthResponse | null>;

export interface RoomTransport {
  createSocket: (url: string) => RoomSocket;
  buildWsUrl: () => string;
  timers: RoomTimers;
  storage: RoomStorage;
  fetchHealth: FetchHealthFn;
  table: TableIngressSink;
}

export function createBrowserRoomTransport(
  table: TableIngressSink,
): RoomTransport {
  return {
    createSocket: (url) => new WebSocket(url) as unknown as RoomSocket,
    buildWsUrl: () => {
      if (typeof window === "undefined") {
        return "ws://localhost/ws";
      }
      const protocol = window.location.protocol === "https:" ? "wss:" : "ws:";
      return `${protocol}//${window.location.host}/ws`;
    },
    timers: {
      setTimeout: (fn, ms) => globalThis.setTimeout(fn, ms),
      clearTimeout: (handle) => globalThis.clearTimeout(handle),
    },
    storage: {
      getItem: (key) => {
        try {
          if (typeof window === "undefined") {
            return null;
          }
          return window.localStorage.getItem(key);
        } catch {
          return null;
        }
      },
      setItem: (key, value) => {
        try {
          if (typeof window !== "undefined") {
            window.localStorage.setItem(key, value);
          }
        } catch {
          // Ignore storage quota/privacy failures.
        }
      },
      removeItem: (key) => {
        try {
          if (typeof window !== "undefined") {
            window.localStorage.removeItem(key);
          }
        } catch {
          // Ignore storage failures.
        }
      },
    },
    fetchHealth: async () => {
      try {
        const resp = await fetch("/api/health");
        if (!resp.ok) {
          return null;
        }
        return (await resp.json()) as HealthResponse;
      } catch {
        return null;
      }
    },
    table,
  };
}
