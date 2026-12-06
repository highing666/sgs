import type {
  DraftingPublicState,
  ErrorCode,
  MemberId,
  PlayerView,
  PromptId,
  RoomPublicState,
  ServerMessage,
  ViewEvent,
} from "../generated/protocol";
import type { ReplayReadyInfo } from "./useTableStore";

export const SESSION_TOKEN_STORAGE_KEY = "sgs.session_token";
export const NICKNAME_STORAGE_KEY = "sgs.nickname";

export interface ErrorNotice {
  code: ErrorCode;
  reason: string;
}

export interface RoomProtocolState {
  isLoopback: boolean;
  room: RoomPublicState | null;
  myMemberId: MemberId | null;
  myNickname: string | null;
  sessionToken: string | null;
  savedNickname: string;
  supersededNotice: string | null;
  errorNotice: ErrorNotice | null;
}

export type RoomEffect =
  | { type: "WriteStorage"; key: string; value: string }
  | { type: "RemoveStorage"; key: string }
  | { type: "ClearReconnectTimer" }
  | { type: "ResetTable" }
  | {
      type: "ApplyGameFrame";
      matchId: string;
      view: PlayerView;
      events: ViewEvent[];
      drafting: DraftingPublicState | null;
    }
  | { type: "SetReplayReady"; info: ReplayReadyInfo }
  | { type: "SetActionError"; promptId: PromptId | null; reason: string };

export interface RoomTransition {
  state: RoomProtocolState;
  effects: RoomEffect[];
}

export function createInitialRoomProtocolState(
  initial: Partial<Pick<RoomProtocolState, "sessionToken" | "savedNickname">> = {},
): RoomProtocolState {
  return {
    isLoopback: false,
    room: null,
    myMemberId: null,
    myNickname: null,
    sessionToken: initial.sessionToken ?? null,
    savedNickname: initial.savedNickname ?? "",
    supersededNotice: null,
    errorNotice: null,
  };
}

export function applyServerMessage(
  state: RoomProtocolState,
  msg: ServerMessage,
): RoomTransition {
  switch (msg.type) {
    case "Welcome":
      return {
        state: { ...state, isLoopback: msg.is_loopback },
        effects: [],
      };

    case "SessionAssigned":
      return {
        state: {
          ...state,
          myMemberId: msg.member_id,
          myNickname: msg.nickname,
          sessionToken: msg.session_token,
          savedNickname: msg.nickname,
          supersededNotice: null,
          errorNotice: null,
        },
        effects: [
          {
            type: "WriteStorage",
            key: SESSION_TOKEN_STORAGE_KEY,
            value: msg.session_token,
          },
          {
            type: "WriteStorage",
            key: NICKNAME_STORAGE_KEY,
            value: msg.nickname,
          },
        ],
      };

    case "RoomSnapshot": {
      if (
        state.myMemberId &&
        !msg.room.members.some((m) => m.member_id === state.myMemberId)
      ) {
        // Member left or was kicked from the Lobby.
        return {
          state: {
            ...state,
            room: null,
            myMemberId: null,
            myNickname: null,
            sessionToken: null,
          },
          effects: [
            { type: "RemoveStorage", key: SESSION_TOKEN_STORAGE_KEY },
            { type: "ResetTable" },
          ],
        };
      }

      return {
        state: { ...state, room: msg.room },
        effects: msg.room.phase === "Lobby" ? [{ type: "ResetTable" }] : [],
      };
    }

    case "GameFrame":
      return {
        state,
        effects: [
          {
            type: "ApplyGameFrame",
            matchId: msg.match_id,
            view: msg.view,
            events: msg.events,
            drafting: msg.drafting,
          },
        ],
      };

    case "ReplayReady":
      return {
        state,
        effects: [
          {
            type: "SetReplayReady",
            info: {
              matchId: msg.match_id,
              result: msg.result,
              finalStateHashHex: msg.final_state_hash_hex,
              totalActions: msg.total_actions,
            },
          },
        ],
      };

    case "Error":
      if (msg.code === "SessionSuperseded") {
        // CRITICAL: Do NOT wipe localStorage here because the new tab in the
        // same browser shares localStorage and now owns this active SessionToken.
        return {
          state: {
            ...state,
            supersededNotice: msg.reason,
            errorNotice: null,
          },
          effects: [{ type: "ClearReconnectTimer" }],
        };
      }
      if (msg.code === "InvalidSessionToken") {
        return {
          state: {
            ...state,
            sessionToken: null,
            myMemberId: null,
            myNickname: null,
            room: null,
            errorNotice: { code: msg.code, reason: msg.reason },
          },
          effects: [{ type: "RemoveStorage", key: SESSION_TOKEN_STORAGE_KEY }],
        };
      }
      return {
        state: {
          ...state,
          errorNotice: { code: msg.code, reason: msg.reason },
        },
        effects: [],
      };

    case "ActionRejected":
      return {
        state,
        effects: [
          {
            type: "SetActionError",
            promptId: msg.prompt_id,
            reason: msg.reason,
          },
        ],
      };

    case "Pong":
      return { state, effects: [] };
  }
}
