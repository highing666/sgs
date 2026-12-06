import {
  KINGDOM_META,
  MATCH_RESULT_NAMES,
  ROLE_BADGE_CLASSES,
  ROLE_NAMES,
} from "../i18n/cards";
import { getGeneralInfo } from "../i18n/generals";
import { useReplayStore } from "../store/useReplayStore";
import { useRoomStore } from "../store/useRoomStore";
import { useTableStore } from "../store/useTableStore";

export function FinishedPanel() {
  const room = useRoomStore((s) => s.room);
  const myMemberId = useRoomStore((s) => s.myMemberId);
  const rematch = useRoomStore((s) => s.rematch);
  const view = useTableStore((s) => s.view);
  const replayReady = useTableStore((s) => s.replayReady);
  const loadByMatchId = useReplayStore((s) => s.loadByMatchId);
  const replayLoading = useReplayStore((s) => s.loading);
  const replayError = useReplayStore((s) => s.error);
  const clearReplayError = useReplayStore((s) => s.clearError);

  if (!room || !view) {
    return null;
  }

  const isHost = myMemberId !== null && room.host_member_id === myMemberId;
  const resultLabel = view.result
    ? MATCH_RESULT_NAMES[view.result]
    : "对局已结束";

  return (
    <main
      data-testid="finished-view"
      className="min-h-screen bg-gradient-to-b from-stone-950 via-stone-900 to-stone-950 p-6 text-stone-100"
    >
      <div className="mx-auto max-w-5xl space-y-6">
        <header className="flex flex-wrap items-center justify-between gap-4 rounded-2xl border border-amber-500/35 bg-stone-900/95 px-6 py-5 shadow-xl">
          <div>
            <p className="text-xs font-medium text-amber-300">
              对局终结 · 全员身份揭晓
            </p>
            <h1
              data-testid="finished-result-title"
              className="mt-1 text-2xl font-bold text-amber-100"
            >
              {resultLabel}
            </h1>
            <p className="mt-1 text-xs text-stone-400">
              共进行 {view.round} 轮 · {view.turn_count} 回合
            </p>
          </div>

          <div className="flex flex-wrap items-center gap-3">
            {replayReady && (
              <>
                <button
                  data-testid="open-replay-btn"
                  type="button"
                  disabled={replayLoading}
                  onClick={() => void loadByMatchId(replayReady.matchId)}
                  className="rounded-xl border border-emerald-400/50 bg-emerald-500/20 px-4 py-2.5 text-sm font-semibold text-emerald-100 transition hover:bg-emerald-500/30 disabled:opacity-50"
                >
                  {replayLoading ? "加载复盘中..." : "查看本局复盘"}
                </button>
                <a
                  data-testid="download-replay-btn"
                  href={`/api/replay/${encodeURIComponent(replayReady.matchId)}/download`}
                  download={`${replayReady.matchId}.json`}
                  className="rounded-xl border border-stone-600 bg-stone-800 px-4 py-2.5 text-sm font-medium text-stone-200 transition hover:border-amber-400/50 hover:text-amber-200"
                >
                  下载复盘 JSON
                </a>
              </>
            )}
            {isHost ? (
              <button
                data-testid="rematch-btn"
                type="button"
                onClick={rematch}
                className="rounded-xl bg-amber-500 px-5 py-2.5 text-sm font-semibold text-stone-950 transition hover:bg-amber-400"
              >
                再来一局
              </button>
            ) : (
              <span className="rounded-lg border border-stone-700 bg-stone-800 px-3.5 py-2 text-xs text-stone-300">
                等待房主点击「再来一局」返回房间...
              </span>
            )}
          </div>
        </header>

        {replayError && (
          <div
            data-testid="replay-error-banner"
            role="alert"
            className="flex items-center justify-between gap-4 rounded-xl border border-rose-500/40 bg-rose-500/10 px-4 py-3 text-sm text-rose-200"
          >
            <span>{replayError}</span>
            <button
              type="button"
              onClick={clearReplayError}
              className="text-xs text-rose-300 hover:text-rose-100"
            >
              关闭
            </button>
          </div>
        )}

        {replayReady && (
          <section
            data-testid="replay-ready-banner"
            className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-emerald-500/35 bg-emerald-500/10 px-5 py-3.5 text-xs text-emerald-200"
          >
            <div>
              <span className="font-semibold text-emerald-100">
                Replay 已自动归档落盘：
              </span>
              <span className="ml-2 font-mono">{replayReady.matchId}.json</span>
            </div>
            <div className="flex items-center gap-4 font-mono text-[11px] text-emerald-200/90">
              <span>总动作数：{replayReady.totalActions}</span>
              <span>终局哈希：{replayReady.finalStateHashHex}</span>
            </div>
          </section>
        )}

        <section className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-4">
          {view.seats.map((sv) => {
            const info = getGeneralInfo(sv.general);
            const km = sv.kingdom ? KINGDOM_META[sv.kingdom] : null;
            const isMe = view.viewer_seat === sv.seat;
            return (
              <div
                key={sv.seat}
                data-testid={`finished-seat-${sv.seat}`}
                className={`rounded-2xl border p-4 ${
                  sv.alive
                    ? "border-stone-700 bg-stone-900/95"
                    : "border-stone-800 bg-stone-950/75 opacity-75"
                } ${isMe ? "ring-1 ring-amber-400" : ""}`}
              >
                <div className="flex items-center justify-between gap-2">
                  <span className="font-mono text-xs text-stone-400">
                    {sv.seat + 1}号位{isMe ? "（我）" : ""}
                  </span>
                  {sv.role && (
                    <span
                      data-testid={`finished-role-${sv.seat}`}
                      className={`rounded-full px-2.5 py-0.5 text-xs font-semibold ring-1 ${ROLE_BADGE_CLASSES[sv.role]}`}
                    >
                      {ROLE_NAMES[sv.role]}
                    </span>
                  )}
                </div>

                <div className="mt-2 flex items-center gap-2">
                  <span className="text-base font-bold text-stone-100">
                    {info ? info.name : "未知武将"}
                  </span>
                  {km && (
                    <span
                      className={`rounded px-1.5 py-0.5 text-[11px] ring-1 ${km.badgeClass}`}
                    >
                      {km.name}
                    </span>
                  )}
                </div>

                <div className="mt-2 flex items-center justify-between text-xs text-stone-400">
                  <span>
                    体力：{sv.hp} / {sv.max_hp}
                  </span>
                  <span
                    className={
                      sv.alive ? "text-emerald-300" : "text-stone-500"
                    }
                  >
                    {sv.alive ? "存活" : "阵亡"}
                  </span>
                </div>
              </div>
            );
          })}
        </section>
      </div>
    </main>
  );
}
