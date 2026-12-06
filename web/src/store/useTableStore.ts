import { create } from "zustand";

import type {
  CardId,
  DraftingPublicState,
  MatchResult,
  PlayerView,
  Seat,
  SkillId,
  ViewEvent,
} from "../generated/protocol";
import { formatViewEvent } from "../i18n/events";
import { getGeneralName } from "../i18n/generals";
import {
  applyActionRejected,
  clearActionError as clearSessionActionError,
  clearPromptDraft as clearSessionDraft,
  createPromptSessionState,
  guanxingMoveCard as moveGuanxingCard,
  selectSkillOption as selectSessionSkillOption,
  syncPromptSession,
  toggleCard as toggleSessionCard,
  toggleDistributeAssignment as toggleSessionDistribute,
  toggleSkill as toggleSessionSkill,
  toggleTarget as toggleSessionTarget,
  type GuanxingMoveDirection,
  type PromptSessionState,
} from "../table/promptSession";

export interface BattleLogEntry {
  id: number;
  text: string;
}

export interface ReplayReadyInfo {
  matchId: string;
  result: MatchResult;
  finalStateHashHex: string;
  totalActions: number;
}

interface TableStoreState {
  matchId: string | null;
  view: PlayerView | null;
  drafting: DraftingPublicState | null;
  replayReady: ReplayReadyInfo | null;
  battleLog: BattleLogEntry[];
  nextLogId: number;
  promptSession: PromptSessionState;

  applyGameFrame: (
    matchId: string,
    view: PlayerView,
    events: ViewEvent[],
    drafting: DraftingPublicState | null,
  ) => void;
  setReplayReady: (info: ReplayReadyInfo) => void;
  setActionError: (reason: string) => void;
  clearActionError: () => void;
  toggleCard: (cardId: CardId) => void;
  toggleTarget: (seat: Seat) => void;
  toggleSkill: (skillId: SkillId) => void;
  selectSkillOption: (option: number) => void;
  guanxingMoveCard: (cardId: CardId, direction: GuanxingMoveDirection) => void;
  toggleDistributeAssignment: (cardId: CardId, target: Seat) => void;
  clearPromptDraft: () => void;
  resetTable: () => void;
}

const MAX_LOG_ENTRIES = 400;

export function formatSeatLabel(view: PlayerView | null, seat: Seat): string {
  const num = `${seat + 1}号位`;
  if (!view) {
    return num;
  }
  const sv = view.seats[seat];
  if (sv && sv.general !== null) {
    return `${num}(${getGeneralName(sv.general)})`;
  }
  return num;
}

export const useTableStore = create<TableStoreState>((set, get) => ({
  matchId: null,
  view: null,
  drafting: null,
  replayReady: null,
  battleLog: [],
  nextLogId: 1,
  promptSession: createPromptSessionState(),

  applyGameFrame: (matchId, view, events, drafting) => {
    const prev = get();
    const isNewMatch = prev.matchId !== matchId;
    const baseLog = isNewMatch ? [] : prev.battleLog;
    let nextId = isNewMatch ? 1 : prev.nextLogId;

    const appended: BattleLogEntry[] = [];
    const seatLabel = (s: Seat) => formatSeatLabel(view, s);
    for (const ev of events) {
      const text = formatViewEvent(ev, seatLabel);
      if (text) {
        appended.push({ id: nextId++, text });
      }
    }

    const mergedLog =
      appended.length > 0
        ? [...baseLog, ...appended].slice(-MAX_LOG_ENTRIES)
        : baseLog;

    set({
      matchId,
      view,
      drafting,
      replayReady: isNewMatch ? null : prev.replayReady,
      battleLog: mergedLog,
      nextLogId: nextId,
      promptSession: syncPromptSession(
        prev.promptSession,
        view.my_prompt,
        isNewMatch,
      ),
    });
  },

  setReplayReady: (info) => set({ replayReady: info }),

  setActionError: (reason) => {
    const { view, promptSession } = get();
    set({
      promptSession: applyActionRejected(
        promptSession,
        view?.my_prompt?.id ?? null,
        reason,
      ),
    });
  },

  clearActionError: () =>
    set((s) => ({
      promptSession: clearSessionActionError(s.promptSession),
    })),

  toggleCard: (cardId) => {
    const { view, promptSession } = get();
    if (!view) return;
    set({ promptSession: toggleSessionCard(view, promptSession, cardId) });
  },

  toggleTarget: (seat) => {
    const { view, promptSession } = get();
    if (!view) return;
    set({ promptSession: toggleSessionTarget(view, promptSession, seat) });
  },

  toggleSkill: (skillId) => {
    const { view, promptSession } = get();
    if (!view) return;
    set({ promptSession: toggleSessionSkill(view, promptSession, skillId) });
  },

  selectSkillOption: (option) => {
    const { view, promptSession } = get();
    if (!view) return;
    set({
      promptSession: selectSessionSkillOption(view, promptSession, option),
    });
  },

  guanxingMoveCard: (cardId, direction) => {
    const { view, promptSession } = get();
    if (!view) return;
    set({
      promptSession: moveGuanxingCard(view, promptSession, cardId, direction),
    });
  },

  toggleDistributeAssignment: (cardId, target) => {
    const { view, promptSession } = get();
    if (!view) return;
    set({
      promptSession: toggleSessionDistribute(
        view,
        promptSession,
        cardId,
        target,
      ),
    });
  },

  clearPromptDraft: () => {
    const { view, promptSession } = get();
    set({
      promptSession: clearSessionDraft(promptSession, view?.my_prompt ?? null),
    });
  },

  resetTable: () =>
    set({
      matchId: null,
      view: null,
      drafting: null,
      replayReady: null,
      battleLog: [],
      nextLogId: 1,
      promptSession: createPromptSessionState(),
    }),
}));
