import { useEffect, useRef, useState } from "react";

import type { Seat } from "../generated/protocol";
import {
  CARD_KIND_NAMES,
  PHASE_NAMES,
  SUIT_META,
  formatRank,
} from "../i18n/cards";
import { getGeneralInfo, getGeneralName } from "../i18n/generals";
import { RESPOND_KIND_META } from "../i18n/prompts";
import { SKILL_DICT } from "../i18n/skills";
import { useRoomStore } from "../store/useRoomStore";
import { useTableStore } from "../store/useTableStore";
import {
  buildConfirmAction,
  buildEndPlayPhaseAction,
  buildPassAction,
  buildRecastAction,
  derivePromptViewModel,
  type PromptSubmission,
} from "../table/promptSession";
import { GovernanceDrawer } from "./GovernanceDrawer";
import { PromptPanel } from "./PromptPanel";
import { SeatCard } from "./SeatCard";
import { TabletopRingArena } from "./TabletopRingArena";

export function TabletopView() {
  const room = useRoomStore((s) => s.room);
  const myMemberId = useRoomStore((s) => s.myMemberId);
  const submitAction = useRoomStore((s) => s.submitAction);
  const matchId = useTableStore((s) => s.matchId);
  const view = useTableStore((s) => s.view);
  const battleLog = useTableStore((s) => s.battleLog);
  const promptSession = useTableStore((s) => s.promptSession);
  const clearActionError = useTableStore((s) => s.clearActionError);
  const toggleCard = useTableStore((s) => s.toggleCard);
  const toggleTarget = useTableStore((s) => s.toggleTarget);
  const toggleSkill = useTableStore((s) => s.toggleSkill);
  const selectSkillOption = useTableStore((s) => s.selectSkillOption);
  const guanxingMoveCard = useTableStore((s) => s.guanxingMoveCard);
  const toggleDistributeAssignment = useTableStore(
    (s) => s.toggleDistributeAssignment,
  );
  const clearPromptDraft = useTableStore((s) => s.clearPromptDraft);

  const [govOpen, setGovOpen] = useState(false);
  const [skillsGuideOpen, setSkillsGuideOpen] = useState(false);
  const logContainerRef = useRef<HTMLDivElement | null>(null);
  const hasTable = Boolean(room && view);
  const latestLogId = battleLog[battleLog.length - 1]?.id ?? null;

  useEffect(() => {
    const el = logContainerRef.current;
    if (el) {
      el.scrollTop = el.scrollHeight;
    }
  }, [hasTable, matchId, latestLogId]);

  if (!room || !view) {
    return (
      <main
        data-testid="tabletop-view"
        className="flex min-h-screen items-center justify-center bg-stone-950 text-stone-300"
      >
        正在同步牌桌状态...
      </main>
    );
  }

  const vm = derivePromptViewModel(view, promptSession);
  const myPrompt = view.my_prompt;
  const selfMember =
    room.members.find((m) => m.member_id === myMemberId) ?? null;

  const submit = (submission: PromptSubmission | null) => {
    if (submission) {
      submitAction(submission.promptId, submission.action);
    }
  };

  const renderSeatCard = (seat: Seat) => {
    const sv = view.seats[seat];
    const isViewer = seat === vm.viewerSeat;
    const selectedIdx = vm.orderedTargets.indexOf(seat);
    return (
      <SeatCard
        key={seat}
        seatView={sv}
        isViewer={isViewer}
        isActiveDecision={view.active_decision?.seat === seat}
        isActiveTurn={view.active_turn_seat === seat}
        isTargetable={vm.targetableSeats.has(seat)}
        isSelectedTarget={selectedIdx !== -1}
        targetStepNumber={
          vm.showOrderedTargetBadges && selectedIdx !== -1
            ? selectedIdx + 1
            : undefined
        }
        onClickTarget={vm.targetableSeats.has(seat) ? toggleTarget : undefined}
        usableEquipSkills={isViewer ? vm.usableEquipSkills : undefined}
        onClickEquipSkill={isViewer ? toggleSkill : undefined}
        selectableEquipCardIds={isViewer ? vm.selectableEquipIds : undefined}
        selectedCardIds={isViewer ? vm.selectedCardIds : undefined}
        onClickEquipCard={isViewer ? toggleCard : undefined}
      />
    );
  };

  return (
    <div
      data-testid="tabletop-view"
      className="flex h-screen w-screen overflow-hidden bg-stone-950 text-stone-100"
    >
      {/* Left main arena: 8-seat classic ring + bottom hand/action bar */}
      <div className="flex min-w-0 flex-1 flex-col">
        {/* Compact top header bar (strictly de-AI'd) */}
        <header className="flex items-center justify-between border-b border-stone-800 bg-stone-900/95 px-4 py-2 text-xs">
          <div className="flex items-center gap-3">
            <span className="font-semibold text-amber-300">
              三国杀 · 8 人军争
            </span>
            <span className="rounded bg-stone-800 px-2 py-0.5 text-stone-200">
              第 {view.round} 轮 · 第 {view.turn_count} 回合
            </span>
            {view.active_phase && (
              <span className="rounded bg-amber-500/15 px-2 py-0.5 text-amber-300">
                {view.active_turn_seat + 1}号位 ·{" "}
                {PHASE_NAMES[view.active_phase]}
              </span>
            )}
          </div>

          <div className="flex items-center gap-2">
            {selfMember?.ai_takeover && (
              <button
                data-testid="topbar-reclaim-btn"
                type="button"
                onClick={() =>
                  useRoomStore
                    .getState()
                    .sendRoomControl({ type: "ReclaimSeat" })
                }
                className="rounded-lg bg-amber-500 px-2.5 py-1 text-xs font-semibold text-stone-950 hover:bg-amber-400"
              >
                接回本席控制权
              </button>
            )}
            <button
              data-testid="general-guide-btn"
              type="button"
              onClick={() => setSkillsGuideOpen((v) => !v)}
              className="rounded-lg border border-stone-700 bg-stone-800 px-3 py-1 text-xs font-medium text-stone-200 hover:border-amber-500/40 hover:text-amber-200"
            >
              武将技能
            </button>
            <button
              data-testid="governance-drawer-btn"
              type="button"
              onClick={() => setGovOpen(true)}
              className="rounded-lg border border-stone-700 bg-stone-800 px-3 py-1 text-xs font-medium text-stone-200 hover:border-amber-500/40 hover:text-amber-200"
            >
              房间治理
            </button>
          </div>
        </header>

        {vm.actionError && (
          <div
            data-testid="action-error-banner"
            role="alert"
            className="flex items-center justify-between border-b border-rose-500/40 bg-rose-500/15 px-4 py-1.5 text-xs text-rose-200"
          >
            <span>{vm.actionError}</span>
            <button
              type="button"
              onClick={clearActionError}
              className="text-rose-300 hover:text-white"
            >
              关闭
            </button>
          </div>
        )}

        {/* Shared 8-seat classic ring tabletop */}
        <TabletopRingArena
          anchorSeat={vm.viewerSeat}
          renderSeatCard={renderSeatCard}
          drawPileCount={view.draw_pile_count}
          discardPileCount={view.discard_pile_count}
          discardTopCard={
            view.discard_pile_top.length > 0
              ? view.discard_pile_top[view.discard_pile_top.length - 1]
              : null
          }
          processingZone={view.processing_zone}
          centerFooter={
            <>
              {/* Active decision / prompt status bar (strictly de-AI'd) */}
              <div
                data-testid="prompt-banner"
                className="w-full rounded-xl border border-stone-800 bg-stone-950/80 px-3 py-2 text-center text-xs text-stone-200"
              >
                {myPrompt ? (
                  <div className="flex flex-wrap items-center justify-center gap-2">
                    {vm.respondKind && (
                      <span
                        data-testid="respond-kind-badge"
                        className={`rounded border px-1.5 py-0.5 text-[11px] font-bold ${
                          RESPOND_KIND_META[vm.respondKind].badgeClass
                        }`}
                      >
                        {RESPOND_KIND_META[vm.respondKind].verb}
                      </span>
                    )}
                    <span className="font-medium text-amber-300">
                      {vm.banner}
                    </span>
                  </div>
                ) : (
                  <span
                    className={
                      view.active_decision ? undefined : "text-stone-400"
                    }
                  >
                    {vm.banner}
                  </span>
                )}
              </div>

              {/* RespondCard rich context cards: NullifyContext & DyingContext */}
              {vm.nullifyCtx && (
                <div
                  data-testid="nullify-context-card"
                  className="flex w-full flex-wrap items-center justify-center gap-2 rounded-xl border border-purple-500/50 bg-purple-950/35 px-3 py-2 text-xs text-purple-100"
                >
                  <span className="rounded bg-purple-500/30 px-1.5 py-0.5 font-semibold text-purple-200">
                    无懈可击嵌套 · 第 {vm.nullifyCtx.depth} 层
                  </span>
                  <span>
                    目标锦囊：
                    <strong className="text-amber-200">
                      【{CARD_KIND_NAMES[vm.nullifyCtx.trick_kind]}】
                    </strong>
                  </span>
                  {vm.nullifyCtx.target_seat !== null && (
                    <span>
                      目标席位：
                      <strong className="text-stone-100">
                        {vm.nullifyCtx.target_seat + 1}号位（
                        {getGeneralName(
                          view.seats[vm.nullifyCtx.target_seat]?.general,
                        )}
                        ）
                      </strong>
                    </span>
                  )}
                  <span
                    className={`rounded px-1.5 py-0.5 font-semibold ${
                      vm.nullifyCtx.currently_effective
                        ? "bg-emerald-500/25 text-emerald-200"
                        : "bg-rose-500/25 text-rose-200"
                    }`}
                  >
                    当前状态：
                    {vm.nullifyCtx.currently_effective ? "生效中" : "已被抵消"}
                  </span>
                </div>
              )}

              {vm.dyingCtx && (
                <div
                  data-testid="dying-context-card"
                  className="flex w-full flex-wrap items-center justify-center gap-2 rounded-xl border border-rose-500/55 bg-rose-950/35 px-3 py-2 text-xs text-rose-100"
                >
                  <span className="rounded bg-rose-500/30 px-1.5 py-0.5 font-semibold text-rose-200">
                    濒死求救
                  </span>
                  <span>
                    濒死角色：
                    <strong className="text-amber-200">
                      {vm.dyingCtx.dying_seat + 1}号位（
                      {getGeneralName(
                        view.seats[vm.dyingCtx.dying_seat]?.general,
                      )}
                      ）
                    </strong>
                  </span>
                  <span>
                    还需{" "}
                    <strong className="font-mono text-amber-300">
                      {vm.dyingCtx.peaches_needed}
                    </strong>{" "}
                    个【桃】
                  </span>
                  <span
                    className={`rounded px-1.5 py-0.5 font-semibold ${
                      vm.dyingCtx.allow_alcohol
                        ? "bg-amber-500/25 text-amber-200"
                        : "bg-stone-800 text-stone-300"
                    }`}
                  >
                    {vm.dyingCtx.allow_alcohol
                      ? "允许用【酒】自救"
                      : "不可用【酒】"}
                  </span>
                </div>
              )}

              {/* Specialized click-only prompt overlay panels */}
              {myPrompt && (
                <PromptPanel
                  view={view}
                  prompt={myPrompt}
                  session={promptSession}
                  vm={vm}
                  onToggleCard={toggleCard}
                  onGuanxingMove={guanxingMoveCard}
                  onToggleDistribute={toggleDistributeAssignment}
                  onSubmitAction={submitAction}
                />
              )}
            </>
          }
          bottomPanel={
            <div className="flex min-w-0 flex-1 flex-col gap-2">
              {/* Click-only Action Controls Bar */}
              <div
                data-testid="action-bar"
                className="flex flex-wrap items-center justify-between gap-2 border-b border-stone-800 pb-2 text-xs"
              >
                <div className="flex flex-wrap items-center gap-2">
                  {vm.promptType === "PlayPhase" && (
                    <>
                      {/* General Active / Conversion Skills (strictly separated from Equipment Zone slots) */}
                      {vm.generalPlaySkills.length > 0 && (
                        <div
                          data-testid="general-skills-bar"
                          className="flex flex-wrap items-center gap-1.5 border-r border-stone-700 pr-2"
                        >
                          {vm.generalPlaySkills.map((hint) => {
                            const info = SKILL_DICT[hint.skill_id];
                            const active = vm.activeSkillId === hint.skill_id;
                            return (
                              <button
                                key={hint.skill_id}
                                data-testid={`general-skill-${hint.skill_id}`}
                                type="button"
                                title={`【${info.name}】${info.desc}`}
                                onClick={() => toggleSkill(hint.skill_id)}
                                className={`rounded-lg border px-2.5 py-1 font-semibold transition ${
                                  active
                                    ? "border-amber-300 bg-amber-400 text-stone-950"
                                    : "border-emerald-500/50 bg-emerald-500/15 text-emerald-200 hover:bg-emerald-500/25"
                                }`}
                              >
                                {info.name}
                              </button>
                            );
                          })}
                        </div>
                      )}

                      {/* Skill mode options (e.g. Guose mode 0 / mode 1) */}
                      {vm.activePlaySkillOptions.length > 0 && (
                        <div className="flex items-center gap-1">
                          {vm.activePlaySkillOptions.map((opt) => (
                            <button
                              key={opt.option}
                              data-testid={`skill-option-${opt.option}`}
                              type="button"
                              onClick={() => selectSkillOption(opt.option)}
                              className={`rounded-lg border px-2 py-1 text-[11px] font-medium ${
                                opt.selected
                                  ? "border-sky-300 bg-sky-400 text-stone-950"
                                  : "border-stone-700 bg-stone-800 text-stone-300 hover:border-sky-400/50"
                              }`}
                            >
                              {opt.label}
                            </button>
                          ))}
                        </div>
                      )}

                      <button
                        data-testid="confirm-action-btn"
                        type="button"
                        disabled={!vm.canConfirm}
                        onClick={() =>
                          submit(buildConfirmAction(view, promptSession))
                        }
                        className="rounded-lg bg-amber-500 px-3 py-1.5 font-semibold text-stone-950 hover:bg-amber-400 disabled:cursor-not-allowed disabled:opacity-40"
                      >
                        {vm.confirmLabel}
                      </button>
                      {vm.canRecast && (
                        <button
                          data-testid="recast-btn"
                          type="button"
                          onClick={() =>
                            submit(buildRecastAction(view, promptSession))
                          }
                          className="rounded-lg border border-sky-500/50 bg-sky-500/15 px-3 py-1.5 font-medium text-sky-200 hover:bg-sky-500/25"
                        >
                          重铸【铁索连环】
                        </button>
                      )}
                      {vm.hasDraftSelection && (
                        <button
                          data-testid="cancel-selection-btn"
                          type="button"
                          onClick={clearPromptDraft}
                          className="rounded-lg border border-stone-700 px-2.5 py-1.5 text-stone-300 hover:bg-stone-800"
                        >
                          取消选择
                        </button>
                      )}
                      {vm.canEndPlayPhase && (
                        <button
                          data-testid="end-play-phase-btn"
                          type="button"
                          onClick={() => submit(buildEndPlayPhaseAction(view))}
                          className="rounded-lg border border-rose-500/40 bg-rose-500/15 px-3 py-1.5 font-medium text-rose-200 hover:bg-rose-500/25"
                        >
                          结束出牌阶段
                        </button>
                      )}
                    </>
                  )}

                  {vm.promptType === "RespondCard" && (
                    <>
                      {vm.generalRespondSkills.length > 0 && (
                        <div
                          data-testid="general-skills-bar"
                          className="flex flex-wrap items-center gap-1.5 border-r border-stone-700 pr-2"
                        >
                          {vm.generalRespondSkills.map((cand) => {
                            const info = SKILL_DICT[cand.skill_id];
                            const active = vm.activeSkillId === cand.skill_id;
                            return (
                              <button
                                key={cand.skill_id}
                                data-testid={`general-skill-${cand.skill_id}`}
                                type="button"
                                title={`【${info.name}】${info.desc}`}
                                onClick={() => toggleSkill(cand.skill_id)}
                                className={`rounded-lg border px-2.5 py-1 font-semibold transition ${
                                  active
                                    ? "border-amber-300 bg-amber-400 text-stone-950"
                                    : "border-emerald-500/50 bg-emerald-500/15 text-emerald-200 hover:bg-emerald-500/25"
                                }`}
                              >
                                {info.name}
                              </button>
                            );
                          })}
                        </div>
                      )}
                      <button
                        data-testid="submit-response-btn"
                        type="button"
                        disabled={!vm.canConfirm}
                        onClick={() =>
                          submit(buildConfirmAction(view, promptSession))
                        }
                        className="rounded-lg bg-amber-500 px-3 py-1.5 font-semibold text-stone-950 hover:bg-amber-400 disabled:cursor-not-allowed disabled:opacity-40"
                      >
                        {vm.confirmLabel}
                      </button>
                      {vm.hasDraftSelection && (
                        <button
                          data-testid="cancel-selection-btn"
                          type="button"
                          onClick={clearPromptDraft}
                          className="rounded-lg border border-stone-700 px-2.5 py-1.5 text-stone-300 hover:bg-stone-800"
                        >
                          取消选择
                        </button>
                      )}
                      {vm.canPass && (
                        <button
                          data-testid="pass-btn"
                          type="button"
                          onClick={() =>
                            submit(buildPassAction(view, promptSession))
                          }
                          className="rounded-lg border border-stone-600 px-3 py-1.5 text-stone-200 hover:bg-stone-800"
                        >
                          取消 / 放弃
                        </button>
                      )}
                    </>
                  )}

                  {vm.promptType === "SelectCards" && (
                    <>
                      <button
                        data-testid="confirm-cards-btn"
                        type="button"
                        disabled={!vm.canConfirm}
                        onClick={() =>
                          submit(buildConfirmAction(view, promptSession))
                        }
                        className="rounded-lg bg-amber-500 px-3 py-1.5 font-semibold text-stone-950 hover:bg-amber-400 disabled:opacity-40"
                      >
                        {vm.confirmLabel}
                      </button>
                      {vm.canPass && (
                        <button
                          data-testid="pass-btn"
                          type="button"
                          onClick={() =>
                            submit(buildPassAction(view, promptSession))
                          }
                          className="rounded-lg border border-stone-600 px-3 py-1.5 text-stone-200 hover:bg-stone-800"
                        >
                          放弃
                        </button>
                      )}
                    </>
                  )}

                  {vm.promptType === "SelectTargets" && (
                    <>
                      <button
                        data-testid="confirm-targets-btn"
                        type="button"
                        disabled={!vm.canConfirm}
                        onClick={() =>
                          submit(buildConfirmAction(view, promptSession))
                        }
                        className="rounded-lg bg-amber-500 px-3 py-1.5 font-semibold text-stone-950 hover:bg-amber-400 disabled:opacity-40"
                      >
                        {vm.confirmLabel}
                      </button>
                      {vm.canPass && (
                        <button
                          data-testid="pass-btn"
                          type="button"
                          onClick={() =>
                            submit(buildPassAction(view, promptSession))
                          }
                          className="rounded-lg border border-stone-600 px-3 py-1.5 text-stone-200 hover:bg-stone-800"
                        >
                          放弃
                        </button>
                      )}
                    </>
                  )}

                  {!myPrompt && (
                    <span className="text-stone-400">
                      {view.seats[vm.viewerSeat]?.alive
                        ? "当前无需本席操作"
                        : "本席已阵亡，对局结束后将揭晓全部身份"}
                    </span>
                  )}
                </div>

                <span className="text-stone-400">
                  手牌 {view.my_hand.length} 张
                </span>
              </div>

              {/* Hand cards strip */}
              <div
                data-testid="my-hand"
                className="flex min-h-24 items-end gap-2 overflow-x-auto pb-1"
              >
                {view.my_hand.length === 0 ? (
                  <span className="text-xs text-stone-500">当前无手牌</span>
                ) : (
                  view.my_hand.map((card) => {
                    const selectable = vm.selectableHandIds.has(card.id);
                    const selected = vm.selectedCardIds.includes(card.id);
                    const sm = SUIT_META[card.suit];
                    return (
                      <button
                        key={card.id}
                        data-testid={`hand-card-${card.id}`}
                        data-selected={selected ? "true" : "false"}
                        type="button"
                        disabled={!selectable}
                        onClick={() => toggleCard(card.id)}
                        className={`flex h-24 w-20 shrink-0 flex-col justify-between rounded-xl border p-2 text-left transition ${
                          selected
                            ? "-translate-y-2 border-amber-400 bg-amber-500/20 ring-2 ring-amber-400"
                            : selectable
                              ? "border-stone-600 bg-stone-950 hover:-translate-y-1 hover:border-amber-400/70"
                              : "cursor-not-allowed border-stone-800 bg-stone-950/60 opacity-50"
                        }`}
                      >
                        <div
                          className={`text-xs font-bold ${
                            sm.isRed ? "text-rose-400" : "text-stone-200"
                          }`}
                        >
                          {sm.symbol}
                          {formatRank(card.rank)}
                        </div>
                        <div className="text-center text-xs font-semibold text-stone-100">
                          {CARD_KIND_NAMES[card.kind]}
                        </div>
                        <div className="text-right font-mono text-[10px] text-stone-500">
                          #{card.id}
                        </div>
                      </button>
                    );
                  })
                )}
              </div>
            </div>
          }
        />
      </div>

      {/* Right persistent scrollable Chinese battle log */}
      <aside
        data-testid="battle-log"
        className="flex w-72 shrink-0 flex-col border-l border-stone-800 bg-stone-900/95"
      >
        <div className="border-b border-stone-800 px-4 py-2.5">
          <h2 className="text-xs font-semibold tracking-wide text-amber-300">
            实时中文战报
          </h2>
        </div>
        <div
          ref={logContainerRef}
          className="flex-1 space-y-1.5 overflow-y-auto p-3 text-xs leading-relaxed text-stone-300"
        >
          {battleLog.length === 0 ? (
            <p className="text-stone-500">对局已开始，等待首条战报...</p>
          ) : (
            battleLog.map((entry) => (
              <div
                key={entry.id}
                className="rounded bg-stone-950/60 px-2 py-1"
              >
                {entry.text}
              </div>
            ))
          )}
        </div>
      </aside>

      <GovernanceDrawer open={govOpen} onClose={() => setGovOpen(false)} />

      {/* Non-blocking seated generals skill guide modal */}
      {skillsGuideOpen && (
        <div
          data-testid="general-guide-modal"
          className="fixed inset-0 z-40 flex items-center justify-center bg-black/60 p-6 backdrop-blur-xs"
          onClick={() => setSkillsGuideOpen(false)}
        >
          <div
            className="max-h-[80vh] w-full max-w-3xl overflow-y-auto rounded-2xl border border-stone-700 bg-stone-900 p-5 text-stone-100 shadow-2xl"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="flex items-center justify-between border-b border-stone-800 pb-3">
              <h2 className="text-sm font-semibold text-amber-300">
                本局场上武将技能说明
              </h2>
              <button
                type="button"
                onClick={() => setSkillsGuideOpen(false)}
                className="rounded-lg border border-stone-700 px-2.5 py-1 text-xs text-stone-300 hover:bg-stone-800"
              >
                关闭
              </button>
            </div>
            <div className="mt-3 grid grid-cols-2 gap-3 text-xs">
              {view.seats.map((sv) => {
                const info = getGeneralInfo(sv.general);
                return (
                  <div
                    key={sv.seat}
                    className="rounded-xl border border-stone-800 bg-stone-950/80 p-3"
                  >
                    <div className="flex items-center justify-between">
                      <span className="font-bold text-amber-200">
                        {sv.seat + 1}号位 · {info ? info.name : "未亮将"}
                      </span>
                      <span className="text-stone-400">
                        体力 {sv.hp}/{sv.max_hp}
                      </span>
                    </div>
                    {info && (
                      <div className="mt-2 space-y-1.5">
                        {info.skills.map((sid) => (
                          <div key={sid}>
                            <span className="font-semibold text-amber-300">
                              【{SKILL_DICT[sid].name}】
                            </span>
                            <span className="text-stone-300">
                              {SKILL_DICT[sid].desc}
                            </span>
                          </div>
                        ))}
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
