import { create } from "zustand";

import type {
  CardId,
  DraftingPublicState,
  MatchResult,
  PlayerView,
  PromptId,
  Seat,
  SkillId,
  ViewEvent,
} from "../generated/protocol";
import { formatViewEvent } from "../i18n/events";
import { getGeneralName } from "../i18n/generals";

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
  actionError: string | null;

  // Click-only local selection draft (auto-clears whenever `my_prompt?.id` changes).
  lastPromptId: PromptId | null;
  selectedCardIds: CardId[];
  selectedTargets: Seat[];
  activeSkillId: SkillId | null;
  activeSkillOption: number | null;

  applyGameFrame: (
    matchId: string,
    view: PlayerView,
    events: ViewEvent[],
    drafting: DraftingPublicState | null,
  ) => void;
  setReplayReady: (info: ReplayReadyInfo) => void;
  setActionError: (reason: string) => void;
  clearActionError: () => void;
  setSelectedCardIds: (ids: CardId[]) => void;
  toggleSelectedCard: (id: CardId, maxCount: number) => void;
  setSelectedTargets: (targets: Seat[]) => void;
  toggleSelectedTarget: (seat: Seat, maxCount: number) => void;
  toggleActiveSkill: (skillId: SkillId, defaultOption?: number | null) => void;
  setActiveSkillOption: (option: number | null) => void;
  clearSelection: () => void;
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
  actionError: null,
  lastPromptId: null,
  selectedCardIds: [],
  selectedTargets: [],
  activeSkillId: null,
  activeSkillOption: null,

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

    const currentPromptId = view.my_prompt?.id ?? null;
    const promptChanged = currentPromptId !== prev.lastPromptId || isNewMatch;

    set({
      matchId,
      view,
      drafting,
      replayReady: isNewMatch ? null : prev.replayReady,
      battleLog: mergedLog,
      nextLogId: nextId,
      lastPromptId: currentPromptId,
      selectedCardIds: promptChanged ? [] : prev.selectedCardIds,
      selectedTargets: promptChanged ? [] : prev.selectedTargets,
      activeSkillId: promptChanged ? null : prev.activeSkillId,
      activeSkillOption: promptChanged ? null : prev.activeSkillOption,
      actionError: promptChanged ? null : prev.actionError,
    });
  },

  setReplayReady: (info) => set({ replayReady: info }),

  setActionError: (reason) => set({ actionError: reason }),

  clearActionError: () => set({ actionError: null }),

  setSelectedCardIds: (ids) => set({ selectedCardIds: ids }),

  toggleSelectedCard: (id, maxCount) => {
    const prev = get().selectedCardIds;
    if (prev.includes(id)) {
      set({ selectedCardIds: prev.filter((c) => c !== id) });
      return;
    }
    if (maxCount <= 0) {
      return;
    }
    if (maxCount <= 1) {
      set({
        selectedCardIds: [id],
        selectedTargets: get().activeSkillId ? get().selectedTargets : [],
      });
      return;
    }
    if (prev.length < maxCount) {
      set({ selectedCardIds: [...prev, id] });
    }
  },

  setSelectedTargets: (targets) => set({ selectedTargets: targets }),

  toggleSelectedTarget: (seat, maxCount) => {
    const prev = get().selectedTargets;
    if (prev.includes(seat)) {
      set({ selectedTargets: prev.filter((s) => s !== seat) });
      return;
    }
    if (maxCount <= 0) {
      return;
    }
    if (maxCount <= 1) {
      set({ selectedTargets: [seat] });
      return;
    }
    if (prev.length < maxCount) {
      set({ selectedTargets: [...prev, seat] });
    }
  },

  toggleActiveSkill: (skillId, defaultOption = null) => {
    const prev = get().activeSkillId;
    if (prev === skillId) {
      set({
        activeSkillId: null,
        activeSkillOption: null,
        selectedCardIds: [],
        selectedTargets: [],
      });
      return;
    }
    set({
      activeSkillId: skillId,
      activeSkillOption: defaultOption,
      selectedCardIds: [],
      selectedTargets: [],
    });
  },

  setActiveSkillOption: (option) =>
    set({ activeSkillOption: option, selectedCardIds: [], selectedTargets: [] }),

  clearSelection: () =>
    set({
      selectedCardIds: [],
      selectedTargets: [],
      activeSkillId: null,
      activeSkillOption: null,
    }),

  resetTable: () =>
    set({
      matchId: null,
      view: null,
      drafting: null,
      replayReady: null,
      battleLog: [],
      nextLogId: 1,
      actionError: null,
      lastPromptId: null,
      selectedCardIds: [],
      selectedTargets: [],
      activeSkillId: null,
      activeSkillOption: null,
    }),
}));
