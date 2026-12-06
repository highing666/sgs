import { useEffect, useRef, useState } from "react";

import type {
  CardAssignment,
  CardId,
  CardView,
  PlayableCardHint,
  Prompt,
  Seat,
} from "../generated/protocol";
import {
  CARD_KIND_NAMES,
  EQUIP_SLOT_NAMES,
  PHASE_NAMES,
  SUIT_META,
  formatCardBrief,
  formatRank,
} from "../i18n/cards";
import { getGeneralName } from "../i18n/generals";
import { SKILL_DICT } from "../i18n/skills";
import { useRoomStore } from "../store/useRoomStore";
import { useTableStore } from "../store/useTableStore";
import { GovernanceDrawer } from "./GovernanceDrawer";
import { SeatCard } from "./SeatCard";

function seatAtOffset(viewerSeat: Seat, offset: number): Seat {
  return (viewerSeat + offset) % 8;
}

function describePromptBanner(prompt: Prompt): string {
  switch (prompt.kind.type) {
    case "PlayPhase":
      return "出牌阶段：请点击手牌选择使用、重铸，或点击结束出牌阶段";
    case "RespondCard": {
      const verb =
        prompt.kind.respond_kind === "Use"
          ? "使用"
          : prompt.kind.respond_kind === "Respond"
            ? "打出"
            : "弃置";
      const cardsText = prompt.kind.required_cards
        .map((c) => `【${CARD_KIND_NAMES[c]}】`)
        .join(" / ");
      if (prompt.kind.dying_ctx) {
        const d = prompt.kind.dying_ctx;
        return `濒死求救：${d.dying_seat + 1}号位需要 ${d.peaches_needed} 个【桃】${d.allow_alcohol ? "（可用【酒】自救）" : ""}`;
      }
      if (prompt.kind.nullify_ctx) {
        const n = prompt.kind.nullify_ctx;
        return `无懈可击窗口：【${CARD_KIND_NAMES[n.trick_kind]}】（第 ${n.depth} 层，当前${n.currently_effective ? "生效" : "已被抵消"}）`;
      }
      return `请${verb} ${prompt.kind.min_count}~${prompt.kind.max_count} 张 ${cardsText || "牌"}`;
    }
    case "SelectCards":
      return `请选择 ${prompt.kind.min_count}~${prompt.kind.max_count} 张手牌`;
    case "SelectTargets":
      return `请点击选择 ${prompt.kind.min_count}~${prompt.kind.max_count} 名目标角色`;
    case "ChooseZoneCard":
      return `请从 ${prompt.kind.target + 1}号位 选取一张牌`;
    case "ChooseTriggerSkill":
      return "是否发动以下触发技能？";
    case "ChooseOption":
      return "请选择一项操作";
    case "GuanxingArrange":
      return "观星：点击调整牌堆顶 / 牌堆底顺序后确认";
    case "DistributeCards":
      return `分配牌：请为至少 ${prompt.kind.min_assign} 张牌指派目标`;
    case "DraftLord":
    case "DraftOther":
      return "选将阶段";
  }
}

export function TabletopView() {
  const room = useRoomStore((s) => s.room);
  const myMemberId = useRoomStore((s) => s.myMemberId);
  const submitAction = useRoomStore((s) => s.submitAction);
  const view = useTableStore((s) => s.view);
  const battleLog = useTableStore((s) => s.battleLog);
  const actionError = useTableStore((s) => s.actionError);
  const clearActionError = useTableStore((s) => s.clearActionError);
  const selectedCardIds = useTableStore((s) => s.selectedCardIds);
  const toggleSelectedCard = useTableStore((s) => s.toggleSelectedCard);
  const selectedTargets = useTableStore((s) => s.selectedTargets);
  const toggleSelectedTarget = useTableStore((s) => s.toggleSelectedTarget);
  const setSelectedTargets = useTableStore((s) => s.setSelectedTargets);
  const clearSelection = useTableStore((s) => s.clearSelection);

  const [govOpen, setGovOpen] = useState(false);
  const [guanxingTop, setGuanxingTop] = useState<CardId[]>([]);
  const [guanxingBottom, setGuanxingBottom] = useState<CardId[]>([]);
  const [distMap, setDistMap] = useState<Record<number, Seat>>({});
  const logEndRef = useRef<HTMLDivElement | null>(null);

  const myPrompt = view?.my_prompt ?? null;

  useEffect(() => {
    logEndRef.current?.scrollIntoView({ behavior: "auto" });
  }, [battleLog.length]);

  useEffect(() => {
    if (myPrompt?.kind.type === "GuanxingArrange") {
      setGuanxingTop(myPrompt.kind.cards.map((c) => c.id));
      setGuanxingBottom([]);
    }
    if (myPrompt?.kind.type === "DistributeCards") {
      setDistMap({});
    }
  }, [myPrompt?.id, myPrompt?.kind]);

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

  const viewerSeat: Seat = view.viewer_seat ?? 0;
  const selfMember = room.members.find((m) => m.member_id === myMemberId) ?? null;

  // Classic 8-seat ring rotated so viewer is always at bottom (offset 0).
  const topSeats = [
    seatAtOffset(viewerSeat, 5),
    seatAtOffset(viewerSeat, 4),
    seatAtOffset(viewerSeat, 3),
  ];
  const leftSeats = [seatAtOffset(viewerSeat, 6), seatAtOffset(viewerSeat, 7)];
  const rightSeats = [seatAtOffset(viewerSeat, 2), seatAtOffset(viewerSeat, 1)];

  // Determine playable hint & targetable seats for current prompt.
  const playHints: PlayableCardHint[] =
    myPrompt?.kind.type === "PlayPhase" ? myPrompt.kind.playable_cards : [];
  const selectedPlayHint: PlayableCardHint | null =
    myPrompt?.kind.type === "PlayPhase" && selectedCardIds.length === 1
      ? (playHints.find((h) => h.card_id === selectedCardIds[0]) ?? null)
      : null;

  let targetableSeats = new Set<Seat>();
  let maxTargetCount = 0;
  let isCollateralTwoStep = false;

  if (selectedPlayHint) {
    if (selectedPlayHint.secondary_targets.length > 0) {
      isCollateralTwoStep = true;
      maxTargetCount = 2;
      if (selectedTargets.length === 0) {
        targetableSeats = new Set(
          selectedPlayHint.secondary_targets.map((c) => c.weapon_holder),
        );
      } else if (selectedTargets.length === 1) {
        const holder = selectedTargets[0];
        const entry = selectedPlayHint.secondary_targets.find(
          (c) => c.weapon_holder === holder,
        );
        targetableSeats = new Set(entry?.valid_slash_targets ?? []);
      }
    } else {
      maxTargetCount = selectedPlayHint.max_targets;
      targetableSeats = new Set(selectedPlayHint.valid_targets);
    }
  } else if (myPrompt?.kind.type === "SelectTargets") {
    maxTargetCount = myPrompt.kind.max_count;
    targetableSeats = new Set(myPrompt.kind.eligible_targets);
  }

  const handleClickSeatTarget = (seat: Seat) => {
    if (isCollateralTwoStep) {
      if (selectedTargets.length === 0) {
        setSelectedTargets([seat]);
      } else if (selectedTargets.length === 1) {
        if (selectedTargets[0] === seat) {
          setSelectedTargets([]);
        } else {
          setSelectedTargets([selectedTargets[0], seat]);
        }
      } else {
        setSelectedTargets([seat]);
      }
      return;
    }
    toggleSelectedTarget(seat, maxTargetCount);
  };

  const renderSeatCard = (seat: Seat) => {
    const sv = view.seats[seat];
    return (
      <SeatCard
        key={seat}
        seatView={sv}
        isViewer={seat === viewerSeat}
        isActiveDecision={view.active_decision?.seat === seat}
        isActiveTurn={view.active_turn_seat === seat}
        isTargetable={targetableSeats.has(seat)}
        isSelectedTarget={selectedTargets.includes(seat)}
        onClickTarget={
          targetableSeats.has(seat) ? handleClickSeatTarget : undefined
        }
      />
    );
  };

  // Card selectability for PlayPhase / RespondCard / SelectCards
  const isCardSelectable = (card: CardView): boolean => {
    if (!myPrompt) return false;
    if (myPrompt.kind.type === "PlayPhase") {
      return playHints.some((h) => h.card_id === card.id);
    }
    if (myPrompt.kind.type === "RespondCard") {
      if (myPrompt.kind.required_cards.length === 0) return true;
      return myPrompt.kind.required_cards.includes(card.kind);
    }
    if (myPrompt.kind.type === "SelectCards") {
      return myPrompt.kind.selectable_cards.includes(card.id);
    }
    return false;
  };

  const cardSelectionMax = (): number => {
    if (!myPrompt) return 0;
    if (myPrompt.kind.type === "PlayPhase") return 1;
    if (myPrompt.kind.type === "RespondCard") return myPrompt.kind.max_count;
    if (myPrompt.kind.type === "SelectCards") return myPrompt.kind.max_count;
    return 0;
  };

  const canConfirmPlayUse =
    selectedPlayHint !== null &&
    (isCollateralTwoStep
      ? selectedTargets.length === 2
      : selectedTargets.length >= selectedPlayHint.min_targets &&
        selectedTargets.length <= selectedPlayHint.max_targets);

  const handleConfirmPlayUse = () => {
    if (!myPrompt || !selectedPlayHint) return;
    submitAction(myPrompt.id, {
      type: "UseCard",
      cards: [selectedPlayHint.card_id],
      targets: selectedTargets,
      as_card: null,
      recast: false,
      skill_id: null,
    });
  };

  const handleRecast = () => {
    if (!myPrompt || !selectedPlayHint?.can_recast) return;
    submitAction(myPrompt.id, {
      type: "UseCard",
      cards: [selectedPlayHint.card_id],
      targets: [],
      as_card: null,
      recast: true,
      skill_id: null,
    });
  };

  const handleSubmitResponse = () => {
    if (!myPrompt || myPrompt.kind.type !== "RespondCard") return;
    submitAction(myPrompt.id, {
      type: "SubmitResponse",
      cards: selectedCardIds,
      as_card: null,
      skill_id: null,
    });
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
                onClick={() => useRoomStore.getState().reclaimSeat()}
                className="rounded-lg bg-amber-500 px-2.5 py-1 text-xs font-semibold text-stone-950 hover:bg-amber-400"
              >
                接回本席控制权
              </button>
            )}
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

        {actionError && (
          <div
            data-testid="action-error-banner"
            role="alert"
            className="flex items-center justify-between border-b border-rose-500/40 bg-rose-500/15 px-4 py-1.5 text-xs text-rose-200"
          >
            <span>{actionError}</span>
            <button
              type="button"
              onClick={clearActionError}
              className="text-rose-300 hover:text-white"
            >
              关闭
            </button>
          </div>
        )}

        {/* 8-seat classic ring tabletop */}
        <div className="flex min-h-0 flex-1 flex-col justify-between gap-2 p-3">
          {/* Top 3 seats */}
          <div className="flex items-center justify-center gap-4">
            {topSeats.map(renderSeatCard)}
          </div>

          {/* Middle row: Left 2 + Center Arena + Right 2 */}
          <div className="flex min-h-0 flex-1 items-center justify-between gap-3">
            <div className="flex flex-col justify-center gap-3">
              {leftSeats.map(renderSeatCard)}
            </div>

            {/* Center: Processing Zone + Deck/Discard + Prompt Banner */}
            <div className="flex min-w-0 flex-1 flex-col items-center justify-center gap-3 rounded-2xl border border-stone-800/90 bg-stone-900/55 p-4">
              <div className="flex items-center gap-4 text-xs text-stone-300">
                <div className="rounded-lg border border-stone-700 bg-stone-950 px-3 py-1.5">
                  摸牌堆{" "}
                  <span className="font-mono font-bold text-amber-300">
                    {view.draw_pile_count}
                  </span>
                </div>
                <div className="rounded-lg border border-stone-700 bg-stone-950 px-3 py-1.5">
                  弃牌堆{" "}
                  <span className="font-mono font-bold text-stone-200">
                    {view.discard_pile_count}
                  </span>
                  {view.discard_pile_top.length > 0 && (
                    <span className="ml-2 text-stone-400">
                      顶：
                      {formatCardBrief(
                        view.discard_pile_top[view.discard_pile_top.length - 1]
                          .kind,
                        view.discard_pile_top[view.discard_pile_top.length - 1]
                          .suit,
                        view.discard_pile_top[view.discard_pile_top.length - 1]
                          .rank,
                      )}
                    </span>
                  )}
                </div>
              </div>

              {/* Processing Zone */}
              <div
                data-testid="processing-zone"
                className="flex min-h-20 w-full flex-wrap items-center justify-center gap-2 rounded-xl border border-stone-800 bg-stone-950/60 p-2.5"
              >
                {view.processing_zone.length === 0 ? (
                  <span className="text-xs text-stone-500">处理区空闲</span>
                ) : (
                  view.processing_zone.map((pc) => {
                    const sm = SUIT_META[pc.card.suit];
                    return (
                      <div
                        key={pc.card.id}
                        className="rounded-lg border border-amber-500/40 bg-stone-900 px-2.5 py-1.5 text-xs"
                      >
                        <span
                          className={
                            sm.isRed ? "text-rose-400" : "text-stone-200"
                          }
                        >
                          {sm.symbol}
                          {formatRank(pc.card.rank)}
                        </span>{" "}
                        <span className="font-semibold text-amber-200">
                          {CARD_KIND_NAMES[pc.virtual_as ?? pc.card.kind]}
                        </span>
                      </div>
                    );
                  })
                )}
              </div>

              {/* Active decision / prompt status bar (strictly de-AI'd) */}
              <div
                data-testid="prompt-banner"
                className="w-full rounded-xl border border-stone-800 bg-stone-950/80 px-3 py-2 text-center text-xs text-stone-200"
              >
                {myPrompt ? (
                  <span className="font-medium text-amber-300">
                    {describePromptBanner(myPrompt)}
                  </span>
                ) : view.active_decision ? (
                  <span>
                    当前等待 {view.active_decision.seat + 1}号位（
                    {getGeneralName(
                      view.seats[view.active_decision.seat]?.general,
                    )}
                    ）决策
                  </span>
                ) : (
                  <span className="text-stone-400">结算推进中...</span>
                )}
              </div>

              {/* Specialized click-only prompt overlay panels (ChooseZoneCard / Trigger / Option / Guanxing / Distribute) */}
              {myPrompt?.kind.type === "ChooseZoneCard" && (
                <div className="flex flex-wrap items-center justify-center gap-2 rounded-xl border border-amber-500/40 bg-stone-950 p-3">
                  {myPrompt.kind.allow_hand &&
                    myPrompt.kind.hand_slots.map((slot, i) => (
                      <button
                        key={`h-${slot}`}
                        type="button"
                        onClick={() =>
                          submitAction(myPrompt.id, {
                            type: "PickZoneCard",
                            pick: { zone: "Hand", slot },
                          })
                        }
                        className="rounded-lg border border-stone-600 bg-stone-800 px-3 py-2 text-xs hover:border-amber-400"
                      >
                        暗置手牌 #{i + 1}
                      </button>
                    ))}
                  {myPrompt.kind.allow_equip &&
                    myPrompt.kind.equips.map((eq) => {
                      const slot =
                        view.seats[myPrompt.kind.type === "ChooseZoneCard" ? myPrompt.kind.target : 0]
                          ?.equips.weapon?.id === eq.id
                          ? "Weapon"
                          : view.seats[myPrompt.kind.type === "ChooseZoneCard" ? myPrompt.kind.target : 0]
                                ?.equips.armor?.id === eq.id
                            ? "Armor"
                            : view.seats[myPrompt.kind.type === "ChooseZoneCard" ? myPrompt.kind.target : 0]
                                  ?.equips.offensive_horse?.id === eq.id
                              ? "OffensiveHorse"
                              : "DefensiveHorse";
                      return (
                        <button
                          key={`e-${eq.id}`}
                          type="button"
                          onClick={() =>
                            submitAction(myPrompt.id, {
                              type: "PickZoneCard",
                              pick: { zone: "Equip", slot },
                            })
                          }
                          className="rounded-lg border border-amber-500/40 bg-amber-500/10 px-3 py-2 text-xs text-amber-200 hover:bg-amber-500/20"
                        >
                          {EQUIP_SLOT_NAMES[slot]}：
                          {CARD_KIND_NAMES[eq.kind]}
                        </button>
                      );
                    })}
                  {myPrompt.kind.allow_judge &&
                    myPrompt.kind.judge_zone.map((jc, idx) => (
                      <button
                        key={`j-${jc.card.id}`}
                        type="button"
                        onClick={() =>
                          submitAction(myPrompt.id, {
                            type: "PickZoneCard",
                            pick: { zone: "Judge", index: idx },
                          })
                        }
                        className="rounded-lg border border-purple-500/40 bg-purple-500/15 px-3 py-2 text-xs text-purple-200 hover:bg-purple-500/25"
                      >
                        判定区：{CARD_KIND_NAMES[jc.virtual_as]}
                      </button>
                    ))}
                </div>
              )}

              {myPrompt?.kind.type === "ChooseTriggerSkill" && (
                <div className="flex flex-wrap items-center justify-center gap-2">
                  {myPrompt.kind.options.map((opt) => (
                    <button
                      key={opt.skill_id}
                      type="button"
                      onClick={() =>
                        submitAction(myPrompt.id, {
                          type: "TriggerSkill",
                          skill_id: opt.skill_id,
                        })
                      }
                      className="rounded-lg bg-amber-500 px-3 py-1.5 text-xs font-semibold text-stone-950 hover:bg-amber-400"
                    >
                      发动【{SKILL_DICT[opt.skill_id].name}】
                    </button>
                  ))}
                  <button
                    data-testid="pass-btn"
                    type="button"
                    onClick={() =>
                      submitAction(myPrompt.id, { type: "Pass" })
                    }
                    className="rounded-lg border border-stone-600 px-3 py-1.5 text-xs text-stone-200 hover:bg-stone-800"
                  >
                    不发动
                  </button>
                </div>
              )}

              {myPrompt?.kind.type === "ChooseOption" && (
                <div className="flex flex-wrap items-center justify-center gap-2">
                  {myPrompt.kind.options.map((opt) => (
                    <button
                      key={opt.index}
                      type="button"
                      onClick={() =>
                        submitAction(myPrompt.id, {
                          type: "SelectOption",
                          option_index: opt.index,
                        })
                      }
                      className="rounded-lg bg-amber-500 px-3 py-1.5 text-xs font-semibold text-stone-950 hover:bg-amber-400"
                    >
                      {opt.key}
                    </button>
                  ))}
                </div>
              )}

              {myPrompt?.kind.type === "GuanxingArrange" && (
                <div className="w-full space-y-2 rounded-xl border border-amber-500/40 bg-stone-950 p-3 text-xs">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="text-amber-300">牌堆顶：</span>
                    {guanxingTop.map((cid) => {
                      const cv = myPrompt.kind.type === "GuanxingArrange"
                        ? myPrompt.kind.cards.find((c) => c.id === cid)
                        : undefined;
                      return (
                        <button
                          key={cid}
                          type="button"
                          onClick={() => {
                            setGuanxingTop((t) => t.filter((x) => x !== cid));
                            setGuanxingBottom((b) => [...b, cid]);
                          }}
                          className="rounded border border-amber-500/40 bg-stone-900 px-2 py-1"
                        >
                          {cv ? formatCardBrief(cv.kind, cv.suit, cv.rank) : cid}{" "}
                          ↓底
                        </button>
                      );
                    })}
                  </div>
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="text-stone-400">牌堆底：</span>
                    {guanxingBottom.map((cid) => {
                      const cv = myPrompt.kind.type === "GuanxingArrange"
                        ? myPrompt.kind.cards.find((c) => c.id === cid)
                        : undefined;
                      return (
                        <button
                          key={cid}
                          type="button"
                          onClick={() => {
                            setGuanxingBottom((b) => b.filter((x) => x !== cid));
                            setGuanxingTop((t) => [...t, cid]);
                          }}
                          className="rounded border border-stone-700 bg-stone-900 px-2 py-1"
                        >
                          {cv ? formatCardBrief(cv.kind, cv.suit, cv.rank) : cid}{" "}
                          ↑顶
                        </button>
                      );
                    })}
                  </div>
                  <button
                    type="button"
                    onClick={() =>
                      submitAction(myPrompt.id, {
                        type: "SubmitGuanxing",
                        top: guanxingTop,
                        bottom: guanxingBottom,
                      })
                    }
                    className="rounded-lg bg-amber-500 px-3 py-1 font-semibold text-stone-950"
                  >
                    确认观星排列
                  </button>
                </div>
              )}

              {myPrompt?.kind.type === "DistributeCards" && (
                <div className="w-full space-y-2 rounded-xl border border-amber-500/40 bg-stone-950 p-3 text-xs">
                  {myPrompt.kind.cards.map((c) => (
                    <div key={c.id} className="flex flex-wrap items-center gap-1.5">
                      <span className="font-semibold text-amber-200">
                        {formatCardBrief(c.kind, c.suit, c.rank)}：
                      </span>
                      {myPrompt.kind.type === "DistributeCards" &&
                        myPrompt.kind.eligible_targets.map((tgt) => (
                          <button
                            key={tgt}
                            type="button"
                            onClick={() =>
                              setDistMap((m) => ({ ...m, [c.id]: tgt }))
                            }
                            className={`rounded px-2 py-0.5 ${
                              distMap[c.id] === tgt
                                ? "bg-amber-500 font-semibold text-stone-950"
                                : "border border-stone-700 bg-stone-900 text-stone-300"
                            }`}
                          >
                            {tgt + 1}号位
                          </button>
                        ))}
                    </div>
                  ))}
                  <button
                    type="button"
                    onClick={() => {
                      const assignments: CardAssignment[] = Object.entries(
                        distMap,
                      ).map(([cid, target]) => ({
                        card_id: Number(cid),
                        target,
                      }));
                      submitAction(myPrompt.id, {
                        type: "SubmitDistribution",
                        assignments,
                      });
                    }}
                    className="rounded-lg bg-amber-500 px-3 py-1 font-semibold text-stone-950"
                  >
                    确认分配
                  </button>
                </div>
              )}
            </div>

            <div className="flex flex-col justify-center gap-3">
              {rightSeats.map(renderSeatCard)}
            </div>
          </div>

          {/* Bottom self row: Self SeatCard + Hand cards + Click-only Action Bar */}
          <div className="flex items-end gap-3 rounded-2xl border border-stone-800 bg-stone-900/95 p-3">
            {renderSeatCard(viewerSeat)}

            <div className="flex min-w-0 flex-1 flex-col gap-2">
              {/* Click-only Action Controls Bar */}
              <div
                data-testid="action-bar"
                className="flex flex-wrap items-center justify-between gap-2 border-b border-stone-800 pb-2 text-xs"
              >
                <div className="flex flex-wrap items-center gap-2">
                  {myPrompt?.kind.type === "PlayPhase" && (
                    <>
                      <button
                        data-testid="confirm-action-btn"
                        type="button"
                        disabled={!canConfirmPlayUse}
                        onClick={handleConfirmPlayUse}
                        className="rounded-lg bg-amber-500 px-3 py-1.5 font-semibold text-stone-950 hover:bg-amber-400 disabled:cursor-not-allowed disabled:opacity-40"
                      >
                        确认使用
                      </button>
                      {selectedPlayHint?.can_recast && (
                        <button
                          data-testid="recast-btn"
                          type="button"
                          onClick={handleRecast}
                          className="rounded-lg border border-sky-500/50 bg-sky-500/15 px-3 py-1.5 font-medium text-sky-200 hover:bg-sky-500/25"
                        >
                          重铸【铁索连环】
                        </button>
                      )}
                      {selectedCardIds.length > 0 && (
                        <button
                          type="button"
                          onClick={clearSelection}
                          className="rounded-lg border border-stone-700 px-2.5 py-1.5 text-stone-300 hover:bg-stone-800"
                        >
                          取消选择
                        </button>
                      )}
                      <button
                        data-testid="end-play-phase-btn"
                        type="button"
                        onClick={() =>
                          submitAction(myPrompt.id, { type: "EndPlayPhase" })
                        }
                        className="rounded-lg border border-rose-500/40 bg-rose-500/15 px-3 py-1.5 font-medium text-rose-200 hover:bg-rose-500/25"
                      >
                        结束出牌阶段
                      </button>
                    </>
                  )}

                  {myPrompt?.kind.type === "RespondCard" && (
                    <>
                      <button
                        data-testid="submit-response-btn"
                        type="button"
                        disabled={
                          selectedCardIds.length < myPrompt.kind.min_count ||
                          selectedCardIds.length > myPrompt.kind.max_count
                        }
                        onClick={handleSubmitResponse}
                        className="rounded-lg bg-amber-500 px-3 py-1.5 font-semibold text-stone-950 hover:bg-amber-400 disabled:opacity-40"
                      >
                        确认响应
                      </button>
                      {myPrompt.kind.allow_pass && (
                        <button
                          data-testid="pass-btn"
                          type="button"
                          onClick={() =>
                            submitAction(myPrompt.id, { type: "Pass" })
                          }
                          className="rounded-lg border border-stone-600 px-3 py-1.5 text-stone-200 hover:bg-stone-800"
                        >
                          取消 / 放弃
                        </button>
                      )}
                    </>
                  )}

                  {myPrompt?.kind.type === "SelectCards" && (
                    <>
                      <button
                        data-testid="confirm-cards-btn"
                        type="button"
                        disabled={
                          selectedCardIds.length < myPrompt.kind.min_count ||
                          selectedCardIds.length > myPrompt.kind.max_count
                        }
                        onClick={() =>
                          submitAction(myPrompt.id, {
                            type: "ConfirmCards",
                            cards: selectedCardIds,
                          })
                        }
                        className="rounded-lg bg-amber-500 px-3 py-1.5 font-semibold text-stone-950 hover:bg-amber-400 disabled:opacity-40"
                      >
                        确认选牌 ({selectedCardIds.length}/
                        {myPrompt.kind.min_count})
                      </button>
                      {myPrompt.kind.allow_pass && (
                        <button
                          data-testid="pass-btn"
                          type="button"
                          onClick={() =>
                            submitAction(myPrompt.id, { type: "Pass" })
                          }
                          className="rounded-lg border border-stone-600 px-3 py-1.5 text-stone-200 hover:bg-stone-800"
                        >
                          放弃
                        </button>
                      )}
                    </>
                  )}

                  {myPrompt?.kind.type === "SelectTargets" && (
                    <>
                      <button
                        data-testid="confirm-targets-btn"
                        type="button"
                        disabled={
                          selectedTargets.length < myPrompt.kind.min_count ||
                          selectedTargets.length > myPrompt.kind.max_count
                        }
                        onClick={() =>
                          submitAction(myPrompt.id, {
                            type: "ConfirmTargets",
                            targets: selectedTargets,
                          })
                        }
                        className="rounded-lg bg-amber-500 px-3 py-1.5 font-semibold text-stone-950 hover:bg-amber-400 disabled:opacity-40"
                      >
                        确认目标 ({selectedTargets.length}/
                        {myPrompt.kind.min_count})
                      </button>
                      {myPrompt.kind.allow_pass && (
                        <button
                          data-testid="pass-btn"
                          type="button"
                          onClick={() =>
                            submitAction(myPrompt.id, { type: "Pass" })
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
                      {view.seats[viewerSeat]?.alive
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
                    const selectable = isCardSelectable(card);
                    const selected = selectedCardIds.includes(card.id);
                    const sm = SUIT_META[card.suit];
                    return (
                      <button
                        key={card.id}
                        data-testid={`hand-card-${card.id}`}
                        type="button"
                        disabled={!selectable}
                        onClick={() =>
                          toggleSelectedCard(card.id, cardSelectionMax())
                        }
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
          </div>
        </div>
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
        <div className="flex-1 space-y-1.5 overflow-y-auto p-3 text-xs leading-relaxed text-stone-300">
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
          <div ref={logEndRef} />
        </div>
      </aside>

      <GovernanceDrawer open={govOpen} onClose={() => setGovOpen(false)} />
    </div>
  );
}
