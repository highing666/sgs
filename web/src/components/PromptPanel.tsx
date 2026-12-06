import { useEffect, useState } from "react";

import type {
  Action,
  CardAssignment,
  CardId,
  CardView,
  EquipSlot,
  PlayerView,
  Prompt,
  PromptId,
  Seat,
} from "../generated/protocol";
import {
  CARD_KIND_NAMES,
  EQUIP_SLOT_NAMES,
  SUIT_META,
  formatCardBrief,
  formatRank,
} from "../i18n/cards";
import { getGeneralName } from "../i18n/generals";
import {
  CHOOSE_OPTION_REASON_NAMES,
  CHOOSE_ZONE_REASON_NAMES,
  SELECT_CARDS_REASON_NAMES,
  TIMING_NAMES,
  formatOptionKey,
  inferEquipSlotFromCardKind,
} from "../i18n/prompts";
import { SKILL_DICT } from "../i18n/skills";

interface PromptPanelProps {
  view: PlayerView;
  prompt: Prompt;
  selectedCardIds: readonly CardId[];
  cardSelectionMax: number;
  onToggleCard: (cardId: CardId, maxCount: number) => void;
  onSubmitAction: (promptId: PromptId, action: Action) => void;
}

function resolveEquipSlot(
  view: PlayerView,
  targetSeat: Seat,
  card: CardView,
): EquipSlot {
  const equips = view.seats[targetSeat]?.equips;
  if (equips?.weapon?.id === card.id) return "Weapon";
  if (equips?.armor?.id === card.id) return "Armor";
  if (equips?.offensive_horse?.id === card.id) return "OffensiveHorse";
  if (equips?.defensive_horse?.id === card.id) return "DefensiveHorse";
  return inferEquipSlotFromCardKind(card.kind);
}

function moveItem<T>(list: readonly T[], index: number, delta: number): T[] {
  const target = index + delta;
  if (target < 0 || target >= list.length) return [...list];
  const next = [...list];
  const tmp = next[index];
  next[index] = next[target];
  next[target] = tmp;
  return next;
}

export function PromptPanel({
  view,
  prompt,
  selectedCardIds,
  cardSelectionMax,
  onToggleCard,
  onSubmitAction,
}: PromptPanelProps) {
  const [guanxingTop, setGuanxingTop] = useState<CardId[]>([]);
  const [guanxingBottom, setGuanxingBottom] = useState<CardId[]>([]);
  const [distMap, setDistMap] = useState<Record<number, Seat>>({});

  // Auto-reset local prompt draft state whenever prompt_id changes.
  useEffect(() => {
    if (prompt.kind.type === "GuanxingArrange") {
      setGuanxingTop(prompt.kind.cards.map((c) => c.id));
      setGuanxingBottom([]);
    } else if (prompt.kind.type === "DistributeCards") {
      setDistMap({});
    }
  }, [prompt.id, prompt.kind]);

  switch (prompt.kind.type) {
    case "ChooseZoneCard": {
      const kind = prompt.kind;
      const targetName = getGeneralName(view.seats[kind.target]?.general);
      return (
        <div
          data-testid="choose-zone-panel"
          className="w-full space-y-2.5 rounded-xl border border-amber-500/40 bg-stone-950/95 p-3 text-xs"
        >
          <div className="flex items-center justify-between text-amber-300">
            <span className="font-semibold">
              {CHOOSE_ZONE_REASON_NAMES[kind.reason]}
            </span>
            <span className="text-stone-400">
              目标：{kind.target + 1}号位（{targetName}）
            </span>
          </div>

          <div className="flex flex-wrap items-center justify-center gap-2">
            {/* Hidden hand cards: unnumbered, unsemantic face-down blind-pick cards */}
            {kind.allow_hand &&
              kind.hand_slots.map((slot) => (
                <button
                  key={`h-${slot}`}
                  data-testid={`zone-pick-hand-${slot}`}
                  type="button"
                  onClick={() =>
                    onSubmitAction(prompt.id, {
                      type: "PickZoneCard",
                      pick: { zone: "Hand", slot },
                    })
                  }
                  className="flex h-16 w-14 flex-col items-center justify-center rounded-lg border border-stone-500/70 bg-[repeating-linear-gradient(135deg,#292524,#292524_5px,#1c1917_5px,#1c1917_10px)] px-1.5 py-2 text-[11px] font-semibold text-stone-200 shadow hover:-translate-y-0.5 hover:border-amber-400 hover:text-amber-200"
                >
                  <span className="text-amber-400/80">❖</span>
                  <span>暗置手牌</span>
                </button>
              ))}

            {/* Face-up Equipment Zone cards */}
            {kind.allow_equip &&
              kind.equips.map((eq) => {
                const slot = resolveEquipSlot(view, kind.target, eq);
                const sm = SUIT_META[eq.suit];
                return (
                  <button
                    key={`e-${eq.id}`}
                    data-testid={`zone-pick-equip-${slot}`}
                    type="button"
                    onClick={() =>
                      onSubmitAction(prompt.id, {
                        type: "PickZoneCard",
                        pick: { zone: "Equip", slot },
                      })
                    }
                    className="rounded-lg border border-amber-500/45 bg-amber-500/10 px-3 py-2 text-xs text-amber-200 hover:bg-amber-500/25"
                  >
                    <span className="text-stone-400">
                      {EQUIP_SLOT_NAMES[slot]}：
                    </span>
                    <span
                      className={sm.isRed ? "text-rose-300" : "text-stone-100"}
                    >
                      {sm.symbol}
                      {formatRank(eq.rank)}
                    </span>{" "}
                    <span className="font-semibold">
                      【{CARD_KIND_NAMES[eq.kind]}】
                    </span>
                  </button>
                );
              })}

            {/* Face-up Judge Zone cards */}
            {kind.allow_judge &&
              kind.judge_zone.map((jc, idx) => {
                const sm = SUIT_META[jc.card.suit];
                return (
                  <button
                    key={`j-${jc.card.id}`}
                    data-testid={`zone-pick-judge-${idx}`}
                    type="button"
                    onClick={() =>
                      onSubmitAction(prompt.id, {
                        type: "PickZoneCard",
                        pick: { zone: "Judge", index: idx },
                      })
                    }
                    className="rounded-lg border border-purple-500/45 bg-purple-500/15 px-3 py-2 text-xs text-purple-200 hover:bg-purple-500/30"
                  >
                    <span className="text-purple-300">判定区：</span>
                    <span
                      className={sm.isRed ? "text-rose-300" : "text-stone-100"}
                    >
                      {sm.symbol}
                      {formatRank(jc.card.rank)}
                    </span>{" "}
                    <span className="font-semibold">
                      【{CARD_KIND_NAMES[jc.virtual_as]}】
                    </span>
                  </button>
                );
              })}
          </div>
        </div>
      );
    }

    case "GuanxingArrange": {
      const cardMap = new Map(prompt.kind.cards.map((c) => [c.id, c]));

      const renderRow = (
        label: string,
        ids: CardId[],
        isTop: boolean,
      ) => (
        <div className="space-y-1">
          <div className="text-[11px] font-semibold text-stone-300">
            {label}（{ids.length} 张{isTop ? "，从左到右依次摸起" : ""}）
          </div>
          <div className="flex min-h-10 flex-wrap items-center gap-2 rounded-lg border border-stone-800 bg-stone-900/70 p-2">
            {ids.length === 0 ? (
              <span className="text-[11px] text-stone-500">空</span>
            ) : (
              ids.map((cid, idx) => {
                const cv = cardMap.get(cid);
                return (
                  <div
                    key={cid}
                    data-testid={`guanxing-card-${cid}`}
                    className="flex items-center gap-1 rounded-lg border border-amber-500/40 bg-stone-950 px-2 py-1"
                  >
                    <span className="font-semibold text-amber-200">
                      {cv ? formatCardBrief(cv.kind, cv.suit, cv.rank) : cid}
                    </span>
                    <button
                      data-testid={`guanxing-move-left-${cid}`}
                      type="button"
                      disabled={idx === 0}
                      title="左移一位"
                      onClick={() => {
                        if (isTop) {
                          setGuanxingTop((t) => moveItem(t, idx, -1));
                        } else {
                          setGuanxingBottom((b) => moveItem(b, idx, -1));
                        }
                      }}
                      className="rounded border border-stone-700 px-1 text-[10px] text-stone-200 hover:bg-stone-800 disabled:opacity-30"
                    >
                      ←
                    </button>
                    <button
                      data-testid={`guanxing-move-right-${cid}`}
                      type="button"
                      disabled={idx === ids.length - 1}
                      title="右移一位"
                      onClick={() => {
                        if (isTop) {
                          setGuanxingTop((t) => moveItem(t, idx, 1));
                        } else {
                          setGuanxingBottom((b) => moveItem(b, idx, 1));
                        }
                      }}
                      className="rounded border border-stone-700 px-1 text-[10px] text-stone-200 hover:bg-stone-800 disabled:opacity-30"
                    >
                      →
                    </button>
                    {isTop ? (
                      <button
                        data-testid={`guanxing-to-bottom-${cid}`}
                        type="button"
                        onClick={() => {
                          setGuanxingTop((t) => t.filter((x) => x !== cid));
                          setGuanxingBottom((b) => [...b, cid]);
                        }}
                        className="rounded bg-stone-800 px-1.5 text-[10px] text-sky-300 hover:bg-stone-700"
                      >
                        ↓底
                      </button>
                    ) : (
                      <button
                        data-testid={`guanxing-to-top-${cid}`}
                        type="button"
                        onClick={() => {
                          setGuanxingBottom((b) => b.filter((x) => x !== cid));
                          setGuanxingTop((t) => [...t, cid]);
                        }}
                        className="rounded bg-stone-800 px-1.5 text-[10px] text-amber-300 hover:bg-stone-700"
                      >
                        ↑顶
                      </button>
                    )}
                  </div>
                );
              })
            )}
          </div>
        </div>
      );

      return (
        <div
          data-testid="guanxing-panel"
          className="w-full space-y-2 rounded-xl border border-amber-500/40 bg-stone-950/95 p-3 text-xs"
        >
          {renderRow("牌堆顶", guanxingTop, true)}
          {renderRow("牌堆底", guanxingBottom, false)}
          <div className="flex justify-end">
            <button
              data-testid="guanxing-confirm-btn"
              type="button"
              onClick={() =>
                onSubmitAction(prompt.id, {
                  type: "SubmitGuanxing",
                  top: guanxingTop,
                  bottom: guanxingBottom,
                })
              }
              className="rounded-lg bg-amber-500 px-3 py-1.5 font-semibold text-stone-950 hover:bg-amber-400"
            >
              确认观星排列
            </button>
          </div>
        </div>
      );
    }

    case "DistributeCards": {
      const kind = prompt.kind;
      const assignments: CardAssignment[] = kind.cards
        .filter((c) => distMap[c.id] !== undefined)
        .map((c) => ({ card_id: c.id, target: distMap[c.id] }));

      const distinctTargetCount = new Set(assignments.map((a) => a.target))
        .size;
      const countOk =
        assignments.length >= kind.min_assign &&
        assignments.length <= kind.max_assign;
      const targetsOk =
        kind.max_targets === 0 || distinctTargetCount <= kind.max_targets;
      const canSubmit = countOk && targetsOk;

      return (
        <div
          data-testid="distribute-panel"
          className="w-full space-y-2 rounded-xl border border-amber-500/40 bg-stone-950/95 p-3 text-xs"
        >
          <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-stone-300">
            <span>
              已分配 <strong className="text-amber-300">{assignments.length}</strong> 张
              （需 {kind.min_assign}~{kind.max_assign} 张
              {kind.max_targets > 0
                ? `，至多 ${kind.max_targets} 名目标`
                : ""}
              ）
            </span>
            {!targetsOk && (
              <span className="text-rose-300">
                超出最大目标人数上限（{kind.max_targets} 名）
              </span>
            )}
          </div>

          <div className="space-y-1.5">
            {kind.cards.map((c) => (
              <div key={c.id} className="flex flex-wrap items-center gap-1.5">
                <span className="min-w-24 font-semibold text-amber-200">
                  {formatCardBrief(c.kind, c.suit, c.rank)}：
                </span>
                {kind.eligible_targets.map((tgt) => {
                  const selected = distMap[c.id] === tgt;
                  return (
                    <button
                      key={tgt}
                      data-testid={`dist-card-${c.id}-target-${tgt}`}
                      type="button"
                      onClick={() =>
                        setDistMap((prev) => {
                          if (prev[c.id] === tgt) {
                            const next = { ...prev };
                            delete next[c.id];
                            return next;
                          }
                          return { ...prev, [c.id]: tgt };
                        })
                      }
                      className={`rounded px-2 py-0.5 transition ${
                        selected
                          ? "bg-amber-500 font-semibold text-stone-950"
                          : "border border-stone-700 bg-stone-900 text-stone-300 hover:border-amber-400/60"
                      }`}
                    >
                      {tgt + 1}号({getGeneralName(view.seats[tgt]?.general)})
                    </button>
                  );
                })}
              </div>
            ))}
          </div>

          <div className="flex justify-end">
            <button
              data-testid="distribute-confirm-btn"
              type="button"
              disabled={!canSubmit}
              onClick={() =>
                onSubmitAction(prompt.id, {
                  type: "SubmitDistribution",
                  assignments,
                })
              }
              className="rounded-lg bg-amber-500 px-3 py-1.5 font-semibold text-stone-950 hover:bg-amber-400 disabled:cursor-not-allowed disabled:opacity-40"
            >
              确认分配
            </button>
          </div>
        </div>
      );
    }

    case "SelectCards": {
      const kind = prompt.kind;
      // Find selectable cards that live in Processing Zone (e.g. AmazingGrace, JizhiDiscard).
      const handIds = new Set(view.my_hand.map((c) => c.id));
      const externalCards = view.processing_zone
        .map((pc) => pc.card)
        .filter(
          (c) => kind.selectable_cards.includes(c.id) && !handIds.has(c.id),
        );

      if (externalCards.length === 0) {
        return null;
      }

      return (
        <div
          data-testid="select-external-cards-panel"
          className="w-full space-y-2 rounded-xl border border-amber-500/40 bg-stone-950/95 p-3 text-xs"
        >
          <div className="font-semibold text-amber-300">
            {SELECT_CARDS_REASON_NAMES[kind.reason]}
          </div>
          <div className="flex flex-wrap items-center justify-center gap-2">
            {externalCards.map((card) => {
              const selected = selectedCardIds.includes(card.id);
              const sm = SUIT_META[card.suit];
              return (
                <button
                  key={card.id}
                  data-testid={`select-pool-card-${card.id}`}
                  type="button"
                  onClick={() => onToggleCard(card.id, cardSelectionMax)}
                  className={`rounded-lg border px-3 py-2 text-xs transition ${
                    selected
                      ? "border-amber-300 bg-amber-400 font-semibold text-stone-950 ring-2 ring-amber-300"
                      : "border-stone-600 bg-stone-900 text-stone-100 hover:border-amber-400"
                  }`}
                >
                  <span
                    className={
                      selected
                        ? "text-stone-900"
                        : sm.isRed
                          ? "text-rose-400"
                          : "text-stone-200"
                    }
                  >
                    {sm.symbol}
                    {formatRank(card.rank)}
                  </span>{" "}
                  【{CARD_KIND_NAMES[card.kind]}】
                </button>
              );
            })}
          </div>
        </div>
      );
    }

    case "ChooseTriggerSkill": {
      const kind = prompt.kind;
      return (
        <div
          data-testid="trigger-skill-panel"
          className="w-full space-y-2 rounded-xl border border-amber-500/40 bg-stone-950/95 p-3 text-xs"
        >
          <div className="text-center text-[11px] text-stone-400">
            触发时机：{TIMING_NAMES[kind.timing]}
          </div>
          <div className="flex flex-wrap items-center justify-center gap-2">
            {kind.options.map((opt) => {
              const info = SKILL_DICT[opt.skill_id];
              return (
                <button
                  key={opt.skill_id}
                  data-testid={`trigger-skill-${opt.skill_id}`}
                  type="button"
                  title={info.desc}
                  onClick={() =>
                    onSubmitAction(prompt.id, {
                      type: "TriggerSkill",
                      skill_id: opt.skill_id,
                    })
                  }
                  className="rounded-lg bg-amber-500 px-3 py-1.5 text-xs font-semibold text-stone-950 hover:bg-amber-400"
                >
                  {opt.source === "Equipment" ? "[装备] " : ""}
                  发动【{info.name}】
                </button>
              );
            })}
            <button
              data-testid="pass-btn"
              type="button"
              onClick={() => onSubmitAction(prompt.id, { type: "Pass" })}
              className="rounded-lg border border-stone-600 px-3 py-1.5 text-xs text-stone-200 hover:bg-stone-800"
            >
              不发动
            </button>
          </div>
        </div>
      );
    }

    case "ChooseOption": {
      const kind = prompt.kind;
      return (
        <div
          data-testid="choose-option-panel"
          className="w-full space-y-2 rounded-xl border border-amber-500/40 bg-stone-950/95 p-3 text-xs"
        >
          <div className="text-center font-medium text-amber-200">
            {CHOOSE_OPTION_REASON_NAMES[kind.reason]}
          </div>
          <div className="flex flex-wrap items-center justify-center gap-2">
            {kind.options.map((opt) => (
              <button
                key={opt.index}
                data-testid={`prompt-option-${opt.index}`}
                type="button"
                onClick={() =>
                  onSubmitAction(prompt.id, {
                    type: "SelectOption",
                    option_index: opt.index,
                  })
                }
                className="rounded-lg bg-amber-500 px-3 py-1.5 text-xs font-semibold text-stone-950 hover:bg-amber-400"
              >
                {formatOptionKey(opt.key)}
              </button>
            ))}
          </div>
        </div>
      );
    }

    default:
      return null;
  }
}
