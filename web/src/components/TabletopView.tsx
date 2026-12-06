import { useEffect, useRef, useState } from "react";

import type {
  CardId,
  CardView,
  PlayableCardHint,
  Prompt,
  Seat,
  SkillId,
} from "../generated/protocol";
import {
  CARD_KIND_NAMES,
  PHASE_NAMES,
  SUIT_META,
  formatCardBrief,
  formatRank,
} from "../i18n/cards";
import { getGeneralInfo, getGeneralName } from "../i18n/generals";
import {
  CHOOSE_OPTION_REASON_NAMES,
  CHOOSE_ZONE_REASON_NAMES,
  RESPOND_KIND_META,
  SELECT_CARDS_REASON_NAMES,
  SELECT_TARGETS_REASON_NAMES,
} from "../i18n/prompts";
import { SKILL_DICT } from "../i18n/skills";
import { useRoomStore } from "../store/useRoomStore";
import { useTableStore } from "../store/useTableStore";
import {
  buildPlaySkillAction,
  canConfirmPlaySkill,
  getDimengRequiredCardCount,
  getEligibleTargetsForPlaySkill,
  getPlaySkillSpec,
  getRespondConversionCandidates,
  getViewerEquipCards,
  isCardEligibleForPlaySkill,
  isCardEligibleForRespondConversion,
} from "../table/skillSpecs";
import { GovernanceDrawer } from "./GovernanceDrawer";
import { PromptPanel } from "./PromptPanel";
import { SeatCard, type EquipSlotSkillBinding } from "./SeatCard";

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
      return `${SELECT_CARDS_REASON_NAMES[prompt.kind.reason]}（选 ${prompt.kind.min_count}~${prompt.kind.max_count} 张${prompt.kind.allow_pass ? "，可放弃" : ""}）`;
    case "SelectTargets":
      return `${SELECT_TARGETS_REASON_NAMES[prompt.kind.reason]}（选 ${prompt.kind.min_count}~${prompt.kind.max_count} 名${prompt.kind.allow_pass ? "，可放弃" : ""}）`;
    case "ChooseZoneCard":
      return `${CHOOSE_ZONE_REASON_NAMES[prompt.kind.reason]}（目标：${prompt.kind.target + 1}号位）`;
    case "ChooseTriggerSkill":
      return "是否发动以下触发技能？";
    case "ChooseOption":
      return CHOOSE_OPTION_REASON_NAMES[prompt.kind.reason];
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
  const activeSkillId = useTableStore((s) => s.activeSkillId);
  const activeSkillOption = useTableStore((s) => s.activeSkillOption);
  const toggleActiveSkill = useTableStore((s) => s.toggleActiveSkill);
  const setActiveSkillOption = useTableStore((s) => s.setActiveSkillOption);
  const clearSelection = useTableStore((s) => s.clearSelection);

  const [govOpen, setGovOpen] = useState(false);
  const [skillsGuideOpen, setSkillsGuideOpen] = useState(false);
  const logContainerRef = useRef<HTMLDivElement | null>(null);

  const myPrompt = view?.my_prompt ?? null;

  useEffect(() => {
    const el = logContainerRef.current;
    if (el) {
      el.scrollTop = el.scrollHeight;
    }
  }, [battleLog.length]);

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

  // Determine playable hints, equipment vs general skills, and targetable seats.
  const playHints: PlayableCardHint[] =
    myPrompt?.kind.type === "PlayPhase" ? myPrompt.kind.playable_cards : [];
  const playUsableSkills =
    myPrompt?.kind.type === "PlayPhase" ? myPrompt.kind.usable_skills : [];

  const equipmentPlaySkills = playUsableSkills.filter(
    (s) => s.source === "Equipment" && s.equip_slot !== null,
  );
  const generalPlaySkills = playUsableSkills.filter(
    (s) => s.source === "General",
  );

  const activePlaySkillSpec =
    myPrompt?.kind.type === "PlayPhase" && activeSkillId !== null
      ? getPlaySkillSpec(activeSkillId)
      : null;

  const selectedPlayHint: PlayableCardHint | null =
    myPrompt?.kind.type === "PlayPhase" &&
    activeSkillId === null &&
    selectedCardIds.length === 1
      ? (playHints.find((h) => h.card_id === selectedCardIds[0]) ?? null)
      : null;

  // RespondCard conversion candidates (Equipment Spear + General conversions)
  const respondConversions =
    myPrompt?.kind.type === "RespondCard"
      ? getRespondConversionCandidates(view, viewerSeat, myPrompt.kind)
      : [];
  const equipmentRespondConversions = respondConversions.filter(
    (c) => c.source === "Equipment" && c.equipSlot !== null,
  );
  const generalRespondConversions = respondConversions.filter(
    (c) => c.source === "General",
  );
  const activeRespondConversion =
    myPrompt?.kind.type === "RespondCard" && activeSkillId !== null
      ? (respondConversions.find((c) => c.skillId === activeSkillId) ?? null)
      : null;

  const usableEquipSkills: EquipSlotSkillBinding[] =
    myPrompt?.kind.type === "PlayPhase"
      ? equipmentPlaySkills
          .filter((s) => s.equip_slot !== null)
          .map((s) => ({
            slot: s.equip_slot!,
            skillId: s.skill_id,
            active: activeSkillId === s.skill_id,
          }))
      : myPrompt?.kind.type === "RespondCard"
        ? equipmentRespondConversions
            .filter((c) => c.equipSlot !== null)
            .map((c) => ({
              slot: c.equipSlot!,
              skillId: c.skillId,
              active: activeSkillId === c.skillId,
            }))
        : [];

  const selectableEquipCardIds = new Set<CardId>();
  if (myPrompt?.kind.type === "PlayPhase" && activeSkillId !== null) {
    for (const eqCard of getViewerEquipCards(view, viewerSeat)) {
      if (
        isCardEligibleForPlaySkill(
          activeSkillId,
          eqCard,
          false,
          view,
          viewerSeat,
          selectedCardIds,
        )
      ) {
        selectableEquipCardIds.add(eqCard.id);
      }
    }
  } else if (
    myPrompt?.kind.type === "RespondCard" &&
    activeRespondConversion !== null
  ) {
    for (const eqCard of getViewerEquipCards(view, viewerSeat)) {
      if (
        isCardEligibleForRespondConversion(
          activeRespondConversion,
          eqCard,
          false,
        )
      ) {
        selectableEquipCardIds.add(eqCard.id);
      }
    }
  } else if (myPrompt?.kind.type === "SelectCards") {
    for (const eqCard of getViewerEquipCards(view, viewerSeat)) {
      if (myPrompt.kind.selectable_cards.includes(eqCard.id)) {
        selectableEquipCardIds.add(eqCard.id);
      }
    }
  }

  let targetableSeats = new Set<Seat>();
  let maxTargetCount = 0;
  let isCollateralTwoStep = false;
  let showOrderedTargetBadges = false;

  if (myPrompt?.kind.type === "PlayPhase" && activeSkillId !== null && activePlaySkillSpec) {
    maxTargetCount = activePlaySkillSpec.maxTargets;
    showOrderedTargetBadges = Boolean(activePlaySkillSpec.orderedTargets);
    targetableSeats = getEligibleTargetsForPlaySkill(
      activeSkillId,
      view,
      viewerSeat,
      selectedCardIds,
      activeSkillOption,
    );
  } else if (selectedPlayHint) {
    if (selectedPlayHint.secondary_targets.length > 0) {
      isCollateralTwoStep = true;
      showOrderedTargetBadges = true;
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
        targetableSeats = new Set([
          holder,
          ...(entry?.valid_slash_targets ?? []),
        ]);
      } else {
        targetableSeats = new Set([
          ...selectedPlayHint.secondary_targets.map((c) => c.weapon_holder),
          selectedTargets[1],
        ]);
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
      } else if (selectedTargets[1] === seat) {
        setSelectedTargets([selectedTargets[0]]);
      } else if (selectedTargets[0] === seat) {
        setSelectedTargets([]);
      } else {
        setSelectedTargets([seat]);
      }
      return;
    }
    toggleSelectedTarget(seat, maxTargetCount);
  };

  const handleTogglePlaySkill = (skillId: SkillId) => {
    const spec = getPlaySkillSpec(skillId);
    const defaultOpt = spec?.options ? spec.options[0].value : null;
    toggleActiveSkill(skillId, defaultOpt);
  };

  // Card selectability for PlayPhase / RespondCard / SelectCards
  const isCardSelectable = (card: CardView): boolean => {
    if (!myPrompt) return false;
    if (myPrompt.kind.type === "PlayPhase") {
      if (activeSkillId !== null) {
        return isCardEligibleForPlaySkill(
          activeSkillId,
          card,
          true,
          view,
          viewerSeat,
          selectedCardIds,
        );
      }
      return playHints.some((h) => h.card_id === card.id);
    }
    if (myPrompt.kind.type === "RespondCard") {
      if (activeRespondConversion !== null) {
        return isCardEligibleForRespondConversion(
          activeRespondConversion,
          card,
          true,
        );
      }
      if (
        myPrompt.kind.dying_ctx &&
        !myPrompt.kind.dying_ctx.allow_alcohol &&
        card.kind === "Alcohol"
      ) {
        return false;
      }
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
    if (myPrompt.kind.type === "PlayPhase") {
      if (activeSkillId !== null && activePlaySkillSpec) {
        if (activeSkillId === "Dimeng") {
          return getDimengRequiredCardCount(view, selectedTargets) ?? 99;
        }
        return activePlaySkillSpec.maxCards;
      }
      return 1;
    }
    if (myPrompt.kind.type === "RespondCard") {
      if (activeRespondConversion !== null) {
        return activeRespondConversion.cardCount;
      }
      return myPrompt.kind.max_count;
    }
    if (myPrompt.kind.type === "SelectCards") return myPrompt.kind.max_count;
    return 0;
  };

  const renderSeatCard = (seat: Seat) => {
    const sv = view.seats[seat];
    const isViewer = seat === viewerSeat;
    const selectedIdx = selectedTargets.indexOf(seat);
    return (
      <SeatCard
        key={seat}
        seatView={sv}
        isViewer={isViewer}
        isActiveDecision={view.active_decision?.seat === seat}
        isActiveTurn={view.active_turn_seat === seat}
        isTargetable={targetableSeats.has(seat)}
        isSelectedTarget={selectedIdx !== -1}
        targetStepNumber={
          showOrderedTargetBadges && selectedIdx !== -1
            ? selectedIdx + 1
            : undefined
        }
        onClickTarget={
          targetableSeats.has(seat) ? handleClickSeatTarget : undefined
        }
        usableEquipSkills={isViewer ? usableEquipSkills : undefined}
        onClickEquipSkill={
          isViewer
            ? (skillId) => handleTogglePlaySkill(skillId)
            : undefined
        }
        selectableEquipCardIds={isViewer ? selectableEquipCardIds : undefined}
        selectedCardIds={isViewer ? selectedCardIds : undefined}
        onClickEquipCard={
          isViewer
            ? (cardId) => toggleSelectedCard(cardId, cardSelectionMax())
            : undefined
        }
      />
    );
  };

  const canConfirmPlayUse =
    activeSkillId !== null && activePlaySkillSpec !== null
      ? canConfirmPlaySkill(
          activeSkillId,
          view,
          selectedCardIds,
          selectedTargets,
        )
      : selectedPlayHint !== null &&
        (isCollateralTwoStep
          ? selectedTargets.length === 2
          : selectedTargets.length >= selectedPlayHint.min_targets &&
            selectedTargets.length <= selectedPlayHint.max_targets);

  const canRecastPlay =
    Boolean(selectedPlayHint?.can_recast) ||
    (activeSkillId === "Lianhuan" && selectedCardIds.length === 1);

  const handleConfirmPlayUse = () => {
    if (!myPrompt) return;
    if (activeSkillId !== null && activePlaySkillSpec !== null) {
      submitAction(
        myPrompt.id,
        buildPlaySkillAction(
          activeSkillId,
          selectedCardIds,
          selectedTargets,
          activeSkillOption,
          false,
        ),
      );
      return;
    }
    if (!selectedPlayHint) return;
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
    if (!myPrompt) return;
    if (activeSkillId === "Lianhuan" && selectedCardIds.length === 1) {
      submitAction(
        myPrompt.id,
        buildPlaySkillAction(
          "Lianhuan",
          selectedCardIds,
          [],
          activeSkillOption,
          true,
        ),
      );
      return;
    }
    if (!selectedPlayHint?.can_recast) return;
    submitAction(myPrompt.id, {
      type: "UseCard",
      cards: [selectedPlayHint.card_id],
      targets: [],
      as_card: null,
      recast: true,
      skill_id: null,
    });
  };

  const canConfirmRespond =
    myPrompt?.kind.type === "RespondCard" &&
    (activeRespondConversion !== null
      ? selectedCardIds.length === activeRespondConversion.cardCount
      : selectedCardIds.length >= myPrompt.kind.min_count &&
        selectedCardIds.length <= myPrompt.kind.max_count);

  const handleSubmitResponse = () => {
    if (!myPrompt || myPrompt.kind.type !== "RespondCard") return;
    if (activeRespondConversion !== null) {
      submitAction(myPrompt.id, {
        type: "SubmitResponse",
        cards: selectedCardIds,
        as_card: activeRespondConversion.outputKind,
        skill_id: activeRespondConversion.skillId,
      });
      return;
    }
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
            <div className="flex max-h-full min-w-0 flex-1 flex-col items-center justify-center gap-2.5 overflow-y-auto rounded-2xl border border-stone-800/90 bg-stone-900/55 p-3">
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
                    const isVirtual =
                      pc.virtual_as !== null && pc.virtual_as !== pc.card.kind;
                    return (
                      <div
                        key={pc.card.id}
                        data-testid={`processing-card-${pc.card.id}`}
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
                        {isVirtual && pc.virtual_as ? (
                          <>
                            <span className="text-stone-400">
                              【{CARD_KIND_NAMES[pc.card.kind]}】
                            </span>{" "}
                            <span className="font-semibold text-amber-300">
                              视为【{CARD_KIND_NAMES[pc.virtual_as]}】
                            </span>
                          </>
                        ) : (
                          <span className="font-semibold text-amber-200">
                            【{CARD_KIND_NAMES[pc.virtual_as ?? pc.card.kind]}】
                          </span>
                        )}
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
                  <div className="flex flex-wrap items-center justify-center gap-2">
                    {myPrompt.kind.type === "RespondCard" && (
                      <span
                        data-testid="respond-kind-badge"
                        className={`rounded border px-1.5 py-0.5 text-[11px] font-bold ${
                          RESPOND_KIND_META[myPrompt.kind.respond_kind]
                            .badgeClass
                        }`}
                      >
                        {RESPOND_KIND_META[myPrompt.kind.respond_kind].verb}
                      </span>
                    )}
                    <span className="font-medium text-amber-300">
                      {activePlaySkillSpec
                        ? activeSkillId === "Dimeng" &&
                          selectedTargets.length === 2
                          ? `缔盟：已选 ${selectedTargets[0] + 1}号位 与 ${selectedTargets[1] + 1}号位，需弃置 ${getDimengRequiredCardCount(view, selectedTargets) ?? 0} 张牌（已选 ${selectedCardIds.length} 张）`
                          : activePlaySkillSpec.instruction
                        : activeRespondConversion
                          ? activeRespondConversion.instruction
                          : isCollateralTwoStep
                            ? selectedTargets.length === 0
                              ? "借刀杀人（第 1 步）：请点击一名装备武器的角色"
                              : selectedTargets.length === 1
                                ? `借刀杀人（第 2 步）：请点击 ${selectedTargets[0] + 1}号位 要出【杀】攻击的目标`
                                : `借刀杀人：已指定 ${selectedTargets[0] + 1}号位 → ${selectedTargets[1] + 1}号位，点击确认使用`
                            : describePromptBanner(myPrompt)}
                    </span>
                  </div>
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

              {/* RespondCard rich context cards: NullifyContext & DyingContext */}
              {myPrompt?.kind.type === "RespondCard" &&
                myPrompt.kind.nullify_ctx && (
                  <div
                    data-testid="nullify-context-card"
                    className="flex w-full flex-wrap items-center justify-center gap-2 rounded-xl border border-purple-500/50 bg-purple-950/35 px-3 py-2 text-xs text-purple-100"
                  >
                    <span className="rounded bg-purple-500/30 px-1.5 py-0.5 font-semibold text-purple-200">
                      无懈可击嵌套 · 第 {myPrompt.kind.nullify_ctx.depth} 层
                    </span>
                    <span>
                      目标锦囊：
                      <strong className="text-amber-200">
                        【
                        {CARD_KIND_NAMES[myPrompt.kind.nullify_ctx.trick_kind]}】
                      </strong>
                    </span>
                    {myPrompt.kind.nullify_ctx.target_seat !== null && (
                      <span>
                        目标席位：
                        <strong className="text-stone-100">
                          {myPrompt.kind.nullify_ctx.target_seat + 1}号位（
                          {getGeneralName(
                            view.seats[myPrompt.kind.nullify_ctx.target_seat]
                              ?.general,
                          )}
                          ）
                        </strong>
                      </span>
                    )}
                    <span
                      className={`rounded px-1.5 py-0.5 font-semibold ${
                        myPrompt.kind.nullify_ctx.currently_effective
                          ? "bg-emerald-500/25 text-emerald-200"
                          : "bg-rose-500/25 text-rose-200"
                      }`}
                    >
                      当前状态：
                      {myPrompt.kind.nullify_ctx.currently_effective
                        ? "生效中"
                        : "已被抵消"}
                    </span>
                  </div>
                )}

              {myPrompt?.kind.type === "RespondCard" &&
                myPrompt.kind.dying_ctx && (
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
                        {myPrompt.kind.dying_ctx.dying_seat + 1}号位（
                        {getGeneralName(
                          view.seats[myPrompt.kind.dying_ctx.dying_seat]
                            ?.general,
                        )}
                        ）
                      </strong>
                    </span>
                    <span>
                      还需{" "}
                      <strong className="font-mono text-amber-300">
                        {myPrompt.kind.dying_ctx.peaches_needed}
                      </strong>{" "}
                      个【桃】
                    </span>
                    <span
                      className={`rounded px-1.5 py-0.5 font-semibold ${
                        myPrompt.kind.dying_ctx.allow_alcohol
                          ? "bg-amber-500/25 text-amber-200"
                          : "bg-stone-800 text-stone-300"
                      }`}
                    >
                      {myPrompt.kind.dying_ctx.allow_alcohol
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
                  selectedCardIds={selectedCardIds}
                  cardSelectionMax={cardSelectionMax()}
                  onToggleCard={toggleSelectedCard}
                  onSubmitAction={submitAction}
                />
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
                      {/* General Active / Conversion Skills (strictly separated from Equipment Zone slots) */}
                      {generalPlaySkills.length > 0 && (
                        <div
                          data-testid="general-skills-bar"
                          className="flex flex-wrap items-center gap-1.5 border-r border-stone-700 pr-2"
                        >
                          {generalPlaySkills.map((hint) => {
                            const info = SKILL_DICT[hint.skill_id];
                            const active = activeSkillId === hint.skill_id;
                            return (
                              <button
                                key={hint.skill_id}
                                data-testid={`general-skill-${hint.skill_id}`}
                                type="button"
                                title={`【${info.name}】${info.desc}`}
                                onClick={() =>
                                  handleTogglePlaySkill(hint.skill_id)
                                }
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
                      {activePlaySkillSpec?.options && (
                        <div className="flex items-center gap-1">
                          {activePlaySkillSpec.options.map((opt) => (
                            <button
                              key={opt.value}
                              data-testid={`skill-option-${opt.value}`}
                              type="button"
                              onClick={() => setActiveSkillOption(opt.value)}
                              className={`rounded-lg border px-2 py-1 text-[11px] font-medium ${
                                (activeSkillOption ?? 0) === opt.value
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
                        disabled={!canConfirmPlayUse}
                        onClick={handleConfirmPlayUse}
                        className="rounded-lg bg-amber-500 px-3 py-1.5 font-semibold text-stone-950 hover:bg-amber-400 disabled:cursor-not-allowed disabled:opacity-40"
                      >
                        {activeSkillId
                          ? `发动【${SKILL_DICT[activeSkillId].name}】`
                          : "确认使用"}
                      </button>
                      {canRecastPlay && (
                        <button
                          data-testid="recast-btn"
                          type="button"
                          onClick={handleRecast}
                          className="rounded-lg border border-sky-500/50 bg-sky-500/15 px-3 py-1.5 font-medium text-sky-200 hover:bg-sky-500/25"
                        >
                          重铸【铁索连环】
                        </button>
                      )}
                      {(selectedCardIds.length > 0 ||
                        selectedTargets.length > 0 ||
                        activeSkillId !== null) && (
                        <button
                          data-testid="cancel-selection-btn"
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
                      {generalRespondConversions.length > 0 && (
                        <div
                          data-testid="general-skills-bar"
                          className="flex flex-wrap items-center gap-1.5 border-r border-stone-700 pr-2"
                        >
                          {generalRespondConversions.map((cand) => {
                            const info = SKILL_DICT[cand.skillId];
                            const active = activeSkillId === cand.skillId;
                            return (
                              <button
                                key={cand.skillId}
                                data-testid={`general-skill-${cand.skillId}`}
                                type="button"
                                title={`【${info.name}】${info.desc}`}
                                onClick={() => toggleActiveSkill(cand.skillId)}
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
                        disabled={!canConfirmRespond}
                        onClick={handleSubmitResponse}
                        className="rounded-lg bg-amber-500 px-3 py-1.5 font-semibold text-stone-950 hover:bg-amber-400 disabled:cursor-not-allowed disabled:opacity-40"
                      >
                        {activeRespondConversion
                          ? `发动【${SKILL_DICT[activeRespondConversion.skillId].name}】`
                          : `确认${RESPOND_KIND_META[myPrompt.kind.respond_kind].verb}`}
                      </button>
                      {(selectedCardIds.length > 0 ||
                        activeSkillId !== null) && (
                        <button
                          data-testid="cancel-selection-btn"
                          type="button"
                          onClick={clearSelection}
                          className="rounded-lg border border-stone-700 px-2.5 py-1.5 text-stone-300 hover:bg-stone-800"
                        >
                          取消选择
                        </button>
                      )}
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
                        {myPrompt.kind.min_count === myPrompt.kind.max_count
                          ? myPrompt.kind.min_count
                          : `${myPrompt.kind.min_count}~${myPrompt.kind.max_count}`}
                        )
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
                        {myPrompt.kind.min_count === myPrompt.kind.max_count
                          ? myPrompt.kind.min_count
                          : `${myPrompt.kind.min_count}~${myPrompt.kind.max_count}`}
                        )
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
