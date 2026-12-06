import { useState } from "react";

import { useRoomStore } from "../store/useRoomStore";

interface GovernanceDrawerProps {
  open: boolean;
  onClose: () => void;
}

export function GovernanceDrawer({ open, onClose }: GovernanceDrawerProps) {
  const room = useRoomStore((s) => s.room);
  const myMemberId = useRoomStore((s) => s.myMemberId);
  const isLoopback = useRoomStore((s) => s.isLoopback);
  const errorNotice = useRoomStore((s) => s.errorNotice);
  const clearError = useRoomStore((s) => s.clearError);
  const setAiManaged = useRoomStore((s) => s.setAiManaged);
  const reclaimSeat = useRoomStore((s) => s.reclaimSeat);
  const transferHost = useRoomStore((s) => s.transferHost);
  const takeoverHost = useRoomStore((s) => s.takeoverHost);
  const abortMatch = useRoomStore((s) => s.abortMatch);

  const [abortPendingConfirm, setAbortPendingConfirm] = useState(false);
  const [passcode, setPasscode] = useState("");

  if (!open || !room) {
    return null;
  }

  const isHost = myMemberId !== null && room.host_member_id === myMemberId;
  const selfMember = room.members.find((m) => m.member_id === myMemberId) ?? null;

  return (
    <div
      data-testid="governance-drawer-backdrop"
      className="fixed inset-0 z-50 flex justify-end bg-black/60 backdrop-blur-xs"
      onClick={onClose}
    >
      <aside
        data-testid="governance-drawer"
        className="flex h-full w-full max-w-md flex-col border-l border-stone-700 bg-stone-900 p-5 text-stone-100 shadow-2xl"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-center justify-between border-b border-stone-800 pb-3">
          <div>
            <h2 className="text-base font-semibold text-amber-300">房间治理</h2>
            <p className="text-xs text-stone-400">
              席位离线状态、托管切换与房主对局控制均收纳于此
            </p>
          </div>
          <button
            data-testid="close-governance-btn"
            type="button"
            onClick={onClose}
            className="rounded-lg border border-stone-700 px-2.5 py-1 text-xs text-stone-300 hover:bg-stone-800"
          >
            关闭
          </button>
        </div>

        <div className="mt-4 flex-1 space-y-5 overflow-y-auto pr-1">
          {errorNotice && (
            <div
              data-testid="governance-error-banner"
              role="alert"
              className="flex items-start justify-between gap-2 rounded-xl border border-rose-500/45 bg-rose-500/15 px-3.5 py-2.5 text-xs text-rose-200"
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

          {selfMember?.ai_takeover && (
            <div className="rounded-xl border border-amber-500/50 bg-amber-500/15 p-3.5">
              <p className="text-xs text-amber-100">
                你的席位当前已切换为 AI 托管状态，可随时一键接回控制权。
              </p>
              <button
                data-testid="reclaim-seat-btn"
                type="button"
                onClick={() => reclaimSeat()}
                className="mt-2.5 w-full rounded-lg bg-amber-500 px-3 py-1.5 text-xs font-semibold text-stone-950 hover:bg-amber-400"
              >
                接回本席控制权
              </button>
            </div>
          )}

          <section>
            <h3 className="text-xs font-semibold uppercase tracking-wider text-stone-400">
              房内真人成员（{room.members.length} 人）
            </h3>
            <ul className="mt-2.5 space-y-2">
              {room.members.map((member) => {
                const isSelf = member.member_id === myMemberId;
                return (
                  <li
                    key={member.member_id}
                    data-testid={`gov-member-${member.nickname}`}
                    className="flex items-center justify-between gap-2 rounded-xl border border-stone-800 bg-stone-950/75 px-3 py-2.5"
                  >
                    <div className="min-w-0">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span
                          className={`h-2 w-2 rounded-full ${
                            member.online ? "bg-emerald-400" : "bg-stone-600"
                          }`}
                        />
                        <span className="truncate text-sm font-medium">
                          {member.nickname}
                        </span>
                        {member.seat !== null && (
                          <span className="rounded bg-stone-800 px-1.5 py-0.5 text-[11px] text-stone-300">
                            {member.seat + 1}号位
                          </span>
                        )}
                        {member.is_host && (
                          <span className="rounded-full bg-amber-500/20 px-2 py-0.5 text-[11px] text-amber-300">
                            房主
                          </span>
                        )}
                        <span className="text-[11px] text-stone-400">
                          {member.online ? "在线" : "离线"}
                        </span>
                        {member.ai_takeover && (
                          <span className="rounded bg-sky-500/20 px-1.5 py-0.5 text-[11px] text-sky-300">
                            托管中
                          </span>
                        )}
                      </div>
                    </div>

                    <div className="flex shrink-0 items-center gap-1.5">
                      {isHost &&
                        (room.phase === "Drafting" ||
                          room.phase === "Playing") && (
                          <button
                            data-testid={`toggle-ai-managed-${member.nickname}`}
                            type="button"
                            onClick={() =>
                              setAiManaged(
                                member.member_id,
                                !member.ai_takeover,
                              )
                            }
                            className={`rounded-lg border px-2.5 py-1 text-xs font-medium transition ${
                              member.ai_takeover
                                ? "border-emerald-500/40 bg-emerald-500/15 text-emerald-200 hover:bg-emerald-500/25"
                                : "border-sky-500/40 bg-sky-500/15 text-sky-200 hover:bg-sky-500/25"
                            }`}
                          >
                            {member.ai_takeover ? "取消托管" : "切换 AI 托管"}
                          </button>
                        )}
                      {isHost && !isSelf && member.online && (
                        <button
                          type="button"
                          onClick={() => transferHost(member.member_id)}
                          className="rounded-lg border border-stone-700 px-2 py-1 text-xs text-stone-300 hover:bg-stone-800"
                        >
                          转房主
                        </button>
                      )}
                    </div>
                  </li>
                );
              })}
            </ul>
          </section>

          {isHost &&
            (room.phase === "Drafting" || room.phase === "Playing") && (
              <section className="rounded-xl border border-rose-500/30 bg-rose-500/10 p-4">
                <h3 className="text-sm font-semibold text-rose-200">
                  中止当前对局
                </h3>
                <p className="mt-1 text-xs text-rose-200/80">
                  中止后将立即结束本局并返回等待开局页面（需二次确认）。
                </p>
                {!abortPendingConfirm ? (
                  <button
                    data-testid="abort-match-btn"
                    type="button"
                    onClick={() => setAbortPendingConfirm(true)}
                    className="mt-3 w-full rounded-lg border border-rose-500/50 bg-rose-600/25 px-3 py-2 text-xs font-semibold text-rose-100 hover:bg-rose-600/40"
                  >
                    中止对局并返回房间
                  </button>
                ) : (
                  <div className="mt-3 flex gap-2">
                    <button
                      data-testid="abort-match-confirm-btn"
                      type="button"
                      onClick={() => {
                        setAbortPendingConfirm(false);
                        abortMatch(true);
                        onClose();
                      }}
                      className="flex-1 rounded-lg bg-rose-600 px-3 py-2 text-xs font-semibold text-white hover:bg-rose-500"
                    >
                      确认中止对局
                    </button>
                    <button
                      type="button"
                      onClick={() => setAbortPendingConfirm(false)}
                      className="rounded-lg border border-stone-700 px-3 py-2 text-xs text-stone-300 hover:bg-stone-800"
                    >
                      取消
                    </button>
                  </div>
                )}
              </section>
            )}

          {!isHost && (
            <section className="rounded-xl border border-stone-800 bg-stone-950/60 p-4">
              <h3 className="text-xs font-semibold text-stone-300">
                房主防锁死接管
              </h3>
              {isLoopback && (
                <button
                  type="button"
                  onClick={() => takeoverHost(null)}
                  className="mt-2 w-full rounded-lg border border-amber-500/40 bg-amber-500/15 px-3 py-1.5 text-xs text-amber-200 hover:bg-amber-500/25"
                >
                  本机免口令接管房主
                </button>
              )}
              <div className="mt-2 flex gap-2">
                <input
                  data-testid="gov-passcode-input"
                  type="text"
                  value={passcode}
                  onChange={(e) => setPasscode(e.target.value)}
                  placeholder="一次性接管口令"
                  className="min-w-0 flex-1 rounded-lg border border-stone-700 bg-stone-900 px-2.5 py-1.5 font-mono text-xs text-stone-100"
                />
                <button
                  data-testid="gov-passcode-takeover-btn"
                  type="button"
                  onClick={() => takeoverHost(passcode.trim())}
                  className="rounded-lg bg-stone-700 px-3 py-1.5 text-xs font-medium text-stone-100 hover:bg-stone-600"
                >
                  接管
                </button>
              </div>
            </section>
          )}
        </div>
      </aside>
    </div>
  );
}
