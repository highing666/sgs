import { create } from "zustand";

import type {
  ApiErrorResponse,
  ReplayFrameResponse,
  ReplayLoadRequest,
  ReplayLoadResponse,
  Seat,
} from "../generated/protocol";

export type ReplayViewMode = "god" | Seat;

function viewModeToQuery(mode: ReplayViewMode): string {
  return mode === "god" ? "god" : `seat:${mode}`;
}

function frameCacheKey(
  replayId: string,
  frameIdx: number,
  mode: ReplayViewMode,
): string {
  return `${replayId}:${frameIdx}:${viewModeToQuery(mode)}`;
}

async function parseErrorReason(res: Response): Promise<string> {
  try {
    const body = (await res.json()) as Partial<ApiErrorResponse>;
    if (typeof body.reason === "string" && body.reason.length > 0) {
      return body.reason;
    }
  } catch {
    // fallback to HTTP status
  }
  return `请求失败（HTTP ${res.status}）`;
}

let frameRequestSeq = 0;
let autoplayTimer: number | null = null;

function clearAutoplayTimer() {
  if (autoplayTimer !== null) {
    window.clearTimeout(autoplayTimer);
    autoplayTimer = null;
  }
}

interface ReplayStoreState {
  isOpen: boolean;
  loading: boolean;
  frameLoading: boolean;
  error: string | null;
  meta: ReplayLoadResponse | null;
  sourceMatchId: string | null;
  uploadedRawJson: string | null;
  currentFrameIdx: number;
  viewMode: ReplayViewMode;
  currentFrame: ReplayFrameResponse | null;
  frameCache: Record<string, ReplayFrameResponse>;
  isPlaying: boolean;
  playbackSpeedMs: number;

  loadByMatchId: (matchId: string) => Promise<void>;
  loadFromRawJson: (rawJson: string) => Promise<void>;
  loadFromFile: (file: File) => Promise<void>;
  setFrame: (idx: number) => Promise<void>;
  setViewMode: (mode: ReplayViewMode) => Promise<void>;
  togglePlay: () => void;
  pause: () => void;
  setPlaybackSpeedMs: (ms: number) => void;
  closeReplay: () => void;
  clearError: () => void;
}

export const useReplayStore = create<ReplayStoreState>((set, get) => {
  const fetchFrame = async (
    replayId: string,
    idx: number,
    mode: ReplayViewMode,
  ): Promise<boolean> => {
    const cacheKey = frameCacheKey(replayId, idx, mode);
    const cached = get().frameCache[cacheKey];
    if (cached) {
      set({
        currentFrameIdx: idx,
        viewMode: mode,
        currentFrame: cached,
        frameLoading: false,
        error: null,
      });
      return true;
    }

    const seq = ++frameRequestSeq;
    set({ currentFrameIdx: idx, viewMode: mode, frameLoading: true });

    try {
      const q = encodeURIComponent(viewModeToQuery(mode));
      const res = await fetch(
        `/api/replay/${encodeURIComponent(replayId)}/frame/${idx}?view=${q}`,
      );
      if (!res.ok) {
        const reason = await parseErrorReason(res);
        if (seq === frameRequestSeq) {
          set({ error: reason, frameLoading: false, isPlaying: false });
          clearAutoplayTimer();
        }
        return false;
      }
      const data = (await res.json()) as ReplayFrameResponse;
      if (seq !== frameRequestSeq) {
        return false;
      }
      set((state) => ({
        currentFrameIdx: idx,
        viewMode: mode,
        currentFrame: data,
        frameLoading: false,
        error: null,
        frameCache: {
          ...state.frameCache,
          [cacheKey]: data,
        },
      }));
      return true;
    } catch (err) {
      if (seq === frameRequestSeq) {
        set({
          error:
            err instanceof Error ? `拉取复盘帧失败：${err.message}` : "网络异常",
          frameLoading: false,
          isPlaying: false,
        });
        clearAutoplayTimer();
      }
      return false;
    }
  };

  const scheduleNextAutoplayStep = () => {
    clearAutoplayTimer();
    const state = get();
    if (!state.isPlaying || !state.meta) {
      return;
    }
    if (state.currentFrameIdx >= state.meta.total_frames - 1) {
      set({ isPlaying: false });
      return;
    }
    autoplayTimer = window.setTimeout(async () => {
      autoplayTimer = null;
      const latest = get();
      if (!latest.isPlaying || !latest.meta) {
        return;
      }
      const nextIdx = latest.currentFrameIdx + 1;
      if (nextIdx >= latest.meta.total_frames) {
        set({ isPlaying: false });
        return;
      }
      const ok = await fetchFrame(latest.meta.replay_id, nextIdx, latest.viewMode);
      if (ok && get().isPlaying) {
        if (nextIdx >= (get().meta?.total_frames ?? 0) - 1) {
          set({ isPlaying: false });
        } else {
          scheduleNextAutoplayStep();
        }
      }
    }, state.playbackSpeedMs);
  };

  const loadReplay = async (
    payload: ReplayLoadRequest,
    sourceMatchId: string | null,
    uploadedRawJson: string | null,
  ) => {
    clearAutoplayTimer();
    frameRequestSeq += 1;
    set({
      loading: true,
      error: null,
      isPlaying: false,
    });

    try {
      const res = await fetch("/api/replay/load", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload),
      });
      if (!res.ok) {
        const reason = await parseErrorReason(res);
        set({ loading: false, error: reason });
        return;
      }
      const meta = (await res.json()) as ReplayLoadResponse;
      // Start at the first Playing frame (where all 8 generals & starting hands exist) if available.
      const openingIdx =
        meta.events_index.length > 0 ? meta.events_index[0].frame_idx : 0;

      set({
        isOpen: true,
        loading: false,
        error: null,
        meta,
        sourceMatchId: sourceMatchId ?? meta.summary.match_id,
        uploadedRawJson,
        currentFrameIdx: openingIdx,
        viewMode: "god",
        currentFrame: null,
        frameCache: {},
        isPlaying: false,
      });

      await fetchFrame(meta.replay_id, openingIdx, "god");
    } catch (err) {
      set({
        loading: false,
        error:
          err instanceof Error ? `加载复盘失败：${err.message}` : "网络异常",
      });
    }
  };

  return {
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

    loadByMatchId: async (matchId: string) => {
      await loadReplay({ match_id: matchId }, matchId, null);
    },

    loadFromRawJson: async (rawJson: string) => {
      await loadReplay({ replay_json: rawJson }, null, rawJson);
    },

    loadFromFile: async (file: File) => {
      try {
        // Read exact raw UTF-8 text without JSON.parse to preserve 64-bit u64 hashes losslessly.
        const rawText = await file.text();
        await loadReplay({ replay_json: rawText }, null, rawText);
      } catch (err) {
        set({
          error:
            err instanceof Error
              ? `读取本地复盘文件失败：${err.message}`
              : "读取文件失败",
        });
      }
    },

    setFrame: async (idx: number) => {
      const state = get();
      if (!state.meta) return;
      const clamped = Math.max(0, Math.min(idx, state.meta.total_frames - 1));
      clearAutoplayTimer();
      set({ isPlaying: false });
      await fetchFrame(state.meta.replay_id, clamped, state.viewMode);
    },

    setViewMode: async (mode: ReplayViewMode) => {
      const state = get();
      if (!state.meta) return;
      await fetchFrame(state.meta.replay_id, state.currentFrameIdx, mode);
    },

    togglePlay: () => {
      const state = get();
      if (!state.meta) return;
      if (state.isPlaying) {
        clearAutoplayTimer();
        set({ isPlaying: false });
        return;
      }
      if (state.currentFrameIdx >= state.meta.total_frames - 1) {
        // Restart from frame 0 if currently at the very last frame.
        set({ isPlaying: true });
        void fetchFrame(state.meta.replay_id, 0, state.viewMode).then((ok) => {
          if (ok && get().isPlaying) {
            scheduleNextAutoplayStep();
          }
        });
        return;
      }
      set({ isPlaying: true });
      scheduleNextAutoplayStep();
    },

    pause: () => {
      clearAutoplayTimer();
      set({ isPlaying: false });
    },

    setPlaybackSpeedMs: (ms: number) => {
      set({ playbackSpeedMs: ms });
      if (get().isPlaying) {
        scheduleNextAutoplayStep();
      }
    },

    closeReplay: () => {
      clearAutoplayTimer();
      frameRequestSeq += 1;
      set({
        isOpen: false,
        isPlaying: false,
        error: null,
      });
    },

    clearError: () => set({ error: null }),
  };
});
