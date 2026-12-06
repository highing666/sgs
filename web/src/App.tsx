import { useEffect, useRef, type ChangeEvent, type ReactNode } from "react";

import { DraftView } from "./components/DraftView";
import { FinishedPanel } from "./components/FinishedPanel";
import { JoinRoomView } from "./components/JoinRoomView";
import { LobbyView } from "./components/LobbyView";
import { ReplayPlayerView } from "./components/ReplayPlayerView";
import { TabletopView } from "./components/TabletopView";
import { useReplayStore } from "./store/useReplayStore";
import { useRoomStore } from "./store/useRoomStore";

export function App() {
  const room = useRoomStore((s) => s.room);
  const myMemberId = useRoomStore((s) => s.myMemberId);
  const supersededNotice = useRoomStore((s) => s.supersededNotice);
  const errorNotice = useRoomStore((s) => s.errorNotice);
  const clearError = useRoomStore((s) => s.clearError);
  const retakeSession = useRoomStore((s) => s.retakeSession);
  const returnToJoinForm = useRoomStore((s) => s.returnToJoinForm);
  const fetchHealth = useRoomStore((s) => s.fetchHealth);
  const connect = useRoomStore((s) => s.connect);
  const disconnect = useRoomStore((s) => s.disconnect);

  const replayOpen = useReplayStore((s) => s.isOpen);
  const replayError = useReplayStore((s) => s.error);
  const clearReplayError = useReplayStore((s) => s.clearError);
  const loadReplayFile = useReplayStore((s) => s.loadFromFile);
  const closeReplay = useReplayStore((s) => s.closeReplay);

  const uploadInputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    void fetchHealth();
    connect();
    return () => {
      disconnect();
    };
  }, [fetchHealth, connect, disconnect]);

  const openReplayUploadPicker = () => {
    uploadInputRef.current?.click();
  };

  const handleUploadReplayFile = (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (file) {
      void loadReplayFile(file);
    }
    e.target.value = "";
  };

  const handleRetakeSession = () => {
    if (replayOpen) {
      closeReplay();
    }
    retakeSession();
  };

  const handleReturnToJoinForm = () => {
    if (replayOpen) {
      closeReplay();
    }
    returnToJoinForm();
  };

  let content: ReactNode = (
    <JoinRoomView onUploadReplayClick={openReplayUploadPicker} />
  );

  if (replayOpen) {
    content = (
      <ReplayPlayerView onUploadReplayClick={openReplayUploadPicker} />
    );
  } else if (room && myMemberId) {
    switch (room.phase) {
      case "Lobby":
        content = <LobbyView onUploadReplayClick={openReplayUploadPicker} />;
        break;
      case "Drafting":
        content = <DraftView />;
        break;
      case "Playing":
        content = <TabletopView />;
        break;
      case "Finished":
        content = <FinishedPanel />;
        break;
    }
  }

  return (
    <>
      <input
        ref={uploadInputRef}
        data-testid="upload-replay-input"
        type="file"
        accept=".json,application/json"
        onChange={handleUploadReplayFile}
        className="hidden"
      />
      {content}
      {(supersededNotice || errorNotice || replayError) && (
        <div className="pointer-events-none fixed inset-x-0 top-3 z-60 flex flex-col items-center gap-2 px-4">
          {supersededNotice && (
            <div
              data-testid="superseded-banner"
              role="alert"
              className="pointer-events-auto flex w-full max-w-2xl flex-wrap items-center justify-between gap-3 rounded-xl border border-amber-500/60 bg-stone-950/95 px-4 py-3 text-sm text-amber-100 shadow-2xl ring-1 ring-amber-400/40"
            >
              <div>
                <p className="font-semibold text-amber-300">
                  连接已被新会话顶替
                </p>
                <p className="mt-0.5 text-xs text-amber-200/90">
                  {supersededNotice}
                </p>
              </div>
              <div className="flex shrink-0 items-center gap-2">
                <button
                  type="button"
                  onClick={handleRetakeSession}
                  className="rounded-lg bg-amber-500 px-3 py-1.5 text-xs font-semibold text-stone-950 transition hover:bg-amber-400"
                >
                  在此标签页重新接管
                </button>
                <button
                  type="button"
                  onClick={handleReturnToJoinForm}
                  className="rounded-lg border border-amber-400/40 px-3 py-1.5 text-xs font-medium text-amber-100 transition hover:bg-amber-500/20"
                >
                  返回入房页
                </button>
              </div>
            </div>
          )}

          {errorNotice && (
            <div
              data-testid="error-banner"
              role="alert"
              className="pointer-events-auto flex w-full max-w-xl items-center justify-between gap-3 rounded-xl border border-rose-500/55 bg-stone-950/95 px-4 py-2.5 text-xs text-rose-200 shadow-2xl ring-1 ring-rose-500/35"
            >
              <span>{errorNotice.reason}</span>
              <button
                type="button"
                onClick={clearError}
                className="shrink-0 text-rose-300 hover:text-white"
              >
                关闭
              </button>
            </div>
          )}

          {replayError && (
            <div
              data-testid="replay-error-banner"
              role="alert"
              className="pointer-events-auto flex w-full max-w-xl items-center justify-between gap-3 rounded-xl border border-rose-500/55 bg-stone-950/95 px-4 py-2.5 text-xs text-rose-200 shadow-2xl ring-1 ring-rose-500/35"
            >
              <span>{replayError}</span>
              <button
                type="button"
                onClick={clearReplayError}
                className="shrink-0 text-rose-300 hover:text-white"
              >
                关闭
              </button>
            </div>
          )}
        </div>
      )}
    </>
  );
}
