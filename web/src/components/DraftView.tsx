import { useState } from "react";

import type { GeneralId } from "../generated/protocol";
import { KINGDOM_META, ROLE_BADGE_CLASSES, ROLE_NAMES } from "../i18n/cards";
import { getGeneralInfo } from "../i18n/generals";
import { SKILL_DICT } from "../i18n/skills";
import { useRoomStore } from "../store/useRoomStore";
import { useTableStore } from "../store/useTableStore";
import {
  buildPickGeneralAction,
  derivePromptViewModel,
} from "../table/promptSession";
import { GovernanceDrawer } from "./GovernanceDrawer";

export function DraftView() {
  const room = useRoomStore((s) => s.room);
  const myMemberId = useRoomStore((s) => s.myMemberId);
  const submitAction = useRoomStore((s) => s.submitAction);
  const view = useTableStore((s) => s.view);
  const drafting = useTableStore((s) => s.drafting);
  const promptSession = useTableStore((s) => s.promptSession);
  const clearActionError = useTableStore((s) => s.clearActionError);

  const [govOpen, setGovOpen] = useState(false);

  if (!room || !view) {
    return (
      <main
        data-testid="draft-view"
        className="flex min-h-screen items-center justify-center bg-stone-950 text-stone-300"
      >
        正在进入选将阶段...
      </main>
    );
  }

  const vm = derivePromptViewModel(view, promptSession);
  const actionError = vm.actionError;
  const selfMember = room.members.find((m) => m.member_id === myMemberId) ?? null;
  const mySeat = view.viewer_seat;
  const myRole = view.my_role;
  const isLordPick = drafting?.is_lord_pick ?? true;
  const lordGeneral = drafting?.lord_general ?? vm.draft?.lordGeneral ?? null;
  const lockedSeats = drafting?.locked_seats ?? 0;

  const candidates: readonly GeneralId[] = vm.draft?.candidates ?? [];
  const stageTitle = isLordPick
    ? "阶段一：主公选将（5 选 1）"
    : "阶段二：非主公并行秘密选将（3 选 1）";

  const lordInfo = getGeneralInfo(lordGeneral);

  const handlePick = (generalId: GeneralId) => {
    const submission = buildPickGeneralAction(view, generalId);
    if (submission) {
      submitAction(submission.promptId, submission.action);
    }
  };

  return (
    <main
      data-testid="draft-view"
      className="min-h-screen bg-gradient-to-b from-stone-950 via-stone-900 to-stone-950 p-6 text-stone-100"
    >
      <div className="mx-auto max-w-6xl space-y-5">
        <header className="flex flex-wrap items-center justify-between gap-4 rounded-2xl border border-amber-500/25 bg-stone-900/95 px-5 py-3.5 shadow-xl">
          <div className="flex flex-wrap items-center gap-3">
            <h1 className="text-lg font-semibold text-amber-300">
              {stageTitle}
            </h1>
            {mySeat !== null && (
              <span className="rounded-full bg-stone-800 px-3 py-0.5 text-xs text-stone-200">
                本席：{mySeat + 1}号位
              </span>
            )}
            {myRole && (
              <span
                data-testid="draft-my-role"
                className={`rounded-full px-3 py-0.5 text-xs font-semibold ring-1 ${ROLE_BADGE_CLASSES[myRole]}`}
              >
                身份：{ROLE_NAMES[myRole]}
              </span>
            )}
          </div>

          <button
            data-testid="governance-drawer-btn"
            type="button"
            onClick={() => setGovOpen(true)}
            className="rounded-lg border border-stone-700 bg-stone-800/80 px-3 py-1.5 text-xs font-medium text-stone-200 hover:border-amber-500/40 hover:text-amber-200"
          >
            房间治理{selfMember?.ai_takeover ? "（已托管）" : ""}
          </button>
        </header>

        {actionError && (
          <div
            data-testid="action-error-banner"
            role="alert"
            className="flex items-center justify-between rounded-xl border border-rose-500/40 bg-rose-500/15 px-4 py-2.5 text-sm text-rose-200"
          >
            <span>{actionError}</span>
            <button
              type="button"
              onClick={clearActionError}
              className="text-xs text-rose-300 hover:text-white"
            >
              关闭
            </button>
          </div>
        )}

        {/* Revealed Lord general + Public locked_seats status bar during Stage 2 */}
        {!isLordPick && (
          <section className="grid grid-cols-1 gap-4 rounded-2xl border border-stone-800 bg-stone-900/90 p-4 lg:grid-cols-12">
            <div
              data-testid="draft-lord-revealed"
              className="rounded-xl border border-amber-500/35 bg-amber-500/10 p-3.5 lg:col-span-5"
            >
              <div className="flex items-center justify-between">
                <span className="text-xs font-medium text-amber-300">
                  明置主公武将（1号位）
                </span>
                {lordInfo && (
                  <span className="text-xs text-amber-200">
                    体力上限 {lordInfo.maxHp + 1}
                  </span>
                )}
              </div>
              {lordInfo ? (
                <div className="mt-1.5">
                  <div className="flex items-center gap-2">
                    <span className="text-lg font-bold text-amber-100">
                      {lordInfo.name}
                    </span>
                    <span
                      className={`rounded px-1.5 py-0.5 text-[11px] ring-1 ${KINGDOM_META[lordInfo.kingdom].badgeClass}`}
                    >
                      {KINGDOM_META[lordInfo.kingdom].name}
                    </span>
                  </div>
                  <p className="mt-1 text-xs text-stone-300">{lordInfo.brief}</p>
                </div>
              ) : (
                <p className="mt-1 text-sm text-stone-400">待明置</p>
              )}
            </div>

            <div
              data-testid="draft-locked-seats"
              className="rounded-xl border border-stone-800 bg-stone-950/70 p-3.5 lg:col-span-7"
            >
              <div className="flex items-center justify-between">
                <span className="text-xs font-medium text-stone-300">
                  各席选将锁定进度（全部锁定后按座次顺序统一亮将）
                </span>
                <span className="text-xs text-stone-400">
                  已锁定{" "}
                  {[0, 1, 2, 3, 4, 5, 6, 7].filter(
                    (s) => (lockedSeats & (1 << s)) !== 0,
                  ).length}{" "}
                  / 8
                </span>
              </div>
              <div className="mt-2.5 grid grid-cols-4 gap-2 sm:grid-cols-8">
                {[0, 1, 2, 3, 4, 5, 6, 7].map((s) => {
                  const locked = (lockedSeats & (1 << s)) !== 0;
                  const isMe = mySeat === s;
                  return (
                    <div
                      key={s}
                      data-testid={`draft-seat-lock-${s}`}
                      className={`rounded-lg border px-2 py-2 text-center text-xs ${
                        locked
                          ? "border-emerald-500/45 bg-emerald-500/15 text-emerald-200"
                          : "border-stone-700 bg-stone-900 text-stone-400"
                      } ${isMe ? "ring-1 ring-amber-400" : ""}`}
                    >
                      <div className="font-semibold">
                        {s + 1}号{s === 0 ? "(主)" : ""}
                      </div>
                      <div className="mt-0.5 text-[11px]">
                        {locked ? "已锁定" : "选将中"}
                      </div>
                    </div>
                  );
                })}
              </div>
            </div>
          </section>
        )}

        {/* Candidate selection grid */}
        {candidates.length > 0 ? (
          <section className="space-y-3">
            <p className="text-sm text-stone-300">
              {vm.draft?.isLord
                ? "请从以下 5 名候选武将中点击选择你的主公武将（主公额外 +1 体力上限）："
                : "请从你的专属 3 名候选武将中点击秘密选择 1 名（他席不可见你的候选池）："}
            </p>
            <div
              className={`grid grid-cols-1 gap-4 ${
                candidates.length === 5 ? "md:grid-cols-5" : "md:grid-cols-3"
              }`}
            >
              {candidates.map((gid) => {
                const info = getGeneralInfo(gid);
                if (!info) return null;
                const km = KINGDOM_META[info.kingdom];
                const hpDisplay = vm.draft?.isLord ? info.maxHp + 1 : info.maxHp;
                return (
                  <button
                    key={gid}
                    data-testid={`draft-candidate-${gid}`}
                    type="button"
                    onClick={() => handlePick(gid)}
                    className={`flex flex-col justify-between rounded-2xl border bg-stone-900/95 p-4 text-left transition hover:-translate-y-0.5 hover:border-amber-400 hover:bg-stone-800/95 ${km.borderClass}`}
                  >
                    <div>
                      <div className="flex items-center justify-between gap-2">
                        <span className="text-lg font-bold text-stone-100">
                          {info.name}
                        </span>
                        <span
                          className={`rounded px-2 py-0.5 text-xs font-medium ring-1 ${km.badgeClass}`}
                        >
                          {km.name} · {hpDisplay}血
                        </span>
                      </div>

                      <div className="mt-3 space-y-2">
                        {info.skills.map((sid) => (
                          <div
                            key={sid}
                            className="rounded-lg bg-stone-950/80 px-2.5 py-2"
                          >
                            <div className="text-xs font-semibold text-amber-300">
                              【{SKILL_DICT[sid].name}】
                            </div>
                            <p className="mt-0.5 text-[11px] leading-relaxed text-stone-300">
                              {SKILL_DICT[sid].desc}
                            </p>
                          </div>
                        ))}
                      </div>
                    </div>

                    <div className="mt-4 rounded-lg bg-amber-500/15 py-1.5 text-center text-xs font-semibold text-amber-300 ring-1 ring-amber-500/35">
                      点击选定
                    </div>
                  </button>
                );
              })}
            </div>
          </section>
        ) : (
          <section
            data-testid="draft-waiting-panel"
            className="rounded-2xl border border-stone-800 bg-stone-900/90 p-10 text-center"
          >
            <p className="text-base font-medium text-amber-200">
              {isLordPick
                ? "等待主公（1号位）完成选将..."
                : "你已完成选将锁定，正在等待其余席位锁定..."}
            </p>
            <p className="mt-2 text-xs text-stone-400">
              全部 8 席选定后将按座次顺序统一亮将并发放 4 张起始手牌。
            </p>
          </section>
        )}
      </div>

      <GovernanceDrawer open={govOpen} onClose={() => setGovOpen(false)} />
    </main>
  );
}
