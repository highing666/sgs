import type {
  CardId,
  EquipSlot,
  Seat,
  SeatPublicView,
  SkillId,
} from "../generated/protocol";
import {
  CARD_KIND_NAMES,
  KINGDOM_META,
  ROLE_BADGE_CLASSES,
  ROLE_NAMES,
  SPECIAL_PILE_NAMES,
  SUIT_META,
  formatRank,
} from "../i18n/cards";
import { getGeneralInfo } from "../i18n/generals";
import { SKILL_DICT } from "../i18n/skills";
import type { EquipSlotSkillBinding } from "../table/promptSession";

export type { EquipSlotSkillBinding };

export interface SeatCardProps {
  seatView: SeatPublicView;
  isViewer: boolean;
  isActiveDecision: boolean;
  isActiveTurn: boolean;
  isTargetable: boolean;
  isSelectedTarget: boolean;
  /** Optional 1-based step index when selected as an ordered target (e.g. Collateral / Lijian). */
  targetStepNumber?: number;
  onClickTarget?: (seat: Seat) => void;
  /** Equipment active/conversion skills bound directly to this seat's Equipment Zone slots. */
  usableEquipSkills?: readonly EquipSlotSkillBinding[];
  onClickEquipSkill?: (skillId: SkillId, slot: EquipSlot) => void;
  /** Equipment cards currently selectable as card inputs (e.g. Wusheng, Qixi, Zhiheng, Retrial, AxeForceHit). */
  selectableEquipCardIds?: ReadonlySet<CardId>;
  selectedCardIds?: readonly CardId[];
  onClickEquipCard?: (cardId: CardId) => void;
}

const EQUIP_SLOTS: readonly {
  slot: EquipSlot;
  key: "weapon" | "armor" | "offensive_horse" | "defensive_horse";
  shortLabel: string;
}[] = [
  { slot: "Weapon", key: "weapon", shortLabel: "武" },
  { slot: "Armor", key: "armor", shortLabel: "防" },
  { slot: "OffensiveHorse", key: "offensive_horse", shortLabel: "-1" },
  { slot: "DefensiveHorse", key: "defensive_horse", shortLabel: "+1" },
];

/**
 * Uniform identical-size, identical-structure seat card used across all 8 seats
 * (and reusable in M3-5 Replay Player for both GodView and PlayerView).
 * Strictly de-AI'd: NEVER displays AI/Human badges or AI thinking banners.
 */
export function SeatCard({
  seatView,
  isViewer,
  isActiveDecision,
  isActiveTurn,
  isTargetable,
  isSelectedTarget,
  targetStepNumber,
  onClickTarget,
  usableEquipSkills,
  onClickEquipSkill,
  selectableEquipCardIds,
  selectedCardIds,
  onClickEquipCard,
}: SeatCardProps) {
  const genInfo = getGeneralInfo(seatView.general);
  const km = seatView.kingdom ? KINGDOM_META[seatView.kingdom] : null;
  const canClick = isTargetable && onClickTarget !== undefined;

  const generalTooltip = genInfo
    ? `${genInfo.name}（${KINGDOM_META[genInfo.kingdom].name} · ${genInfo.maxHp}血）\n${genInfo.skills
        .map((sid) => `【${SKILL_DICT[sid].name}】${SKILL_DICT[sid].desc}`)
        .join("\n")}`
    : "未亮将";

  return (
    <div
      data-testid={`seat-card-${seatView.seat}`}
      data-active-decision={isActiveDecision ? "true" : "false"}
      data-chained={seatView.chained ? "true" : "false"}
      data-turned-over={seatView.turned_over ? "true" : "false"}
      data-drunk={seatView.drunk ? "true" : "false"}
      data-skills-sealed={seatView.skills_sealed ? "true" : "false"}
      role={canClick ? "button" : undefined}
      tabIndex={canClick ? 0 : undefined}
      onClick={() => {
        if (canClick) {
          onClickTarget(seatView.seat);
        }
      }}
      onKeyDown={(e) => {
        if (canClick && (e.key === "Enter" || e.key === " ")) {
          e.preventDefault();
          onClickTarget(seatView.seat);
        }
      }}
      className={`relative flex h-40 w-48 shrink-0 flex-col justify-between overflow-hidden rounded-xl border p-2 text-xs transition select-none ${
        !seatView.alive
          ? "border-stone-800 bg-stone-950/80 opacity-60 grayscale"
          : isSelectedTarget
            ? "border-rose-400 bg-rose-950/45 ring-2 ring-rose-400"
            : isTargetable
              ? "cursor-pointer border-amber-400 bg-stone-900 ring-2 ring-amber-400/70 hover:bg-stone-800"
              : isActiveDecision
                ? "border-amber-400 bg-stone-900/95 ring-2 ring-amber-400/85 shadow-lg shadow-amber-500/20"
                : isActiveTurn
                  ? "border-amber-500/50 bg-stone-900/95"
                  : seatView.drunk
                    ? "border-amber-500/60 bg-amber-950/25"
                    : km
                      ? `${km.borderClass} bg-stone-900/90`
                      : "border-stone-800 bg-stone-900/90"
      } ${
        seatView.chained
          ? "outline-2 outline-dashed outline-cyan-400/80 -outline-offset-2"
          : ""
      }`}
    >
      {/* Chained (横置状态): visual horizontal iron-chain ribbon across top edge */}
      {seatView.chained && seatView.alive && (
        <div
          data-testid={`seat-chained-${seatView.seat}`}
          className="pointer-events-none absolute inset-x-0 top-1/2 z-10 flex -translate-y-1/2 items-center justify-center"
        >
          <div className="h-1.5 w-full bg-[repeating-linear-gradient(90deg,rgba(34,211,238,0.65),rgba(34,211,238,0.65)_6px,rgba(8,51,68,0.75)_6px,rgba(8,51,68,0.75)_10px)] opacity-75" />
          <span className="absolute rounded border border-cyan-400/70 bg-stone-950/90 px-1.5 py-0.2 text-[10px] font-semibold tracking-wider text-cyan-200 shadow">
            ⛓ 横置
          </span>
        </div>
      )}

      {/* Turned Over (翻面状态): dark diagonal-striped face-down card-back overlay */}
      {seatView.turned_over && seatView.alive && (
        <div
          data-testid={`seat-turned-over-${seatView.seat}`}
          className="pointer-events-none absolute inset-0 z-10 flex items-center justify-center bg-[repeating-linear-gradient(45deg,rgba(12,10,9,0.62),rgba(12,10,9,0.62)_6px,rgba(41,37,36,0.62)_6px,rgba(41,37,36,0.62)_12px)]"
        >
          <span className="rounded border border-amber-500/60 bg-stone-950/95 px-2 py-0.5 text-[11px] font-semibold tracking-wider text-amber-300 shadow">
            翻面
          </span>
        </div>
      )}

      {/* Ordered target step badge (e.g. Collateral / Lijian) */}
      {isSelectedTarget && targetStepNumber !== undefined && (
        <span
          data-testid={`seat-target-step-${seatView.seat}`}
          className="pointer-events-none absolute top-1 right-1 z-20 rounded-full bg-rose-500 px-1.5 py-0.2 text-[10px] font-bold text-white shadow"
        >
          目标{targetStepNumber}
        </span>
      )}

      {/* Header row: seat number, general name, kingdom, visible Role */}
      <div className="flex items-start justify-between gap-1">
        <div className="min-w-0" title={generalTooltip}>
          <div className="flex items-center gap-1">
            <span className="font-mono text-[10px] text-stone-400">
              {seatView.seat + 1}号{isViewer ? "(我)" : ""}
            </span>
            {km && (
              <span
                className={`rounded px-1 text-[10px] ring-1 ${km.badgeClass}`}
              >
                {km.name}
              </span>
            )}
          </div>
          <div className="truncate text-sm leading-tight font-bold text-stone-100">
            {genInfo ? genInfo.name : "未亮将"}
          </div>
        </div>

        <span
          data-testid={`seat-role-${seatView.seat}`}
          className={`shrink-0 rounded-full px-1.5 py-0.5 text-[10px] font-semibold ring-1 ${
            seatView.role
              ? ROLE_BADGE_CLASSES[seatView.role]
              : "bg-stone-800 text-stone-400 ring-stone-700"
          }`}
        >
          {seatView.role ? ROLE_NAMES[seatView.role] : "暗"}
        </span>
      </div>

      {/* HP & Statuses row */}
      <div className="flex items-center justify-between gap-1">
        <div
          className="flex items-center gap-0.5"
          title={`体力 ${seatView.hp}/${seatView.max_hp}`}
        >
          {Array.from({ length: Math.max(seatView.max_hp, 0) }).map((_, i) => (
            <span
              key={i}
              className={`h-2.5 w-2.5 rounded-full ${
                i < seatView.hp
                  ? seatView.hp <= 1
                    ? "bg-rose-500"
                    : "bg-emerald-400"
                  : "bg-stone-700"
              }`}
            />
          ))}
          <span className="ml-1 font-mono text-[10px] text-stone-300">
            {seatView.hp}/{seatView.max_hp}
          </span>
        </div>

        <div className="flex items-center gap-1">
          {seatView.drunk && (
            <span
              data-testid={`seat-drunk-${seatView.seat}`}
              className="rounded border border-amber-400/50 bg-amber-500/25 px-1 text-[10px] font-semibold text-amber-200"
            >
              酒
            </span>
          )}
          {seatView.skills_sealed && (
            <span
              data-testid={`seat-skills-sealed-${seatView.seat}`}
              className="rounded border border-rose-400/50 bg-rose-500/25 px-1 text-[10px] font-semibold text-rose-200"
            >
              封技
            </span>
          )}
          {!seatView.alive && (
            <span className="rounded bg-stone-800 px-1 text-[10px] text-stone-300">
              阵亡
            </span>
          )}
        </div>
      </div>

      {/* Equipment Zone 4-slot strip (with direct Equipment Active Skill & Equip Card hooks) */}
      <div
        data-testid={`seat-equips-${seatView.seat}`}
        className="grid grid-cols-2 gap-1 text-[10px]"
      >
        {EQUIP_SLOTS.map(({ slot, key, shortLabel }) => {
          const card = seatView.equips[key];
          const skillBinding = usableEquipSkills?.find((b) => b.slot === slot);
          const isCardSelectable =
            card !== null &&
            selectableEquipCardIds !== undefined &&
            selectableEquipCardIds.has(card.id) &&
            onClickEquipCard !== undefined;
          const isCardSelected =
            card !== null && (selectedCardIds?.includes(card.id) ?? false);

          const labelText = card
            ? `${SUIT_META[card.suit].symbol}${formatRank(card.rank)}${CARD_KIND_NAMES[card.kind]}`
            : "—";

          if (isCardSelectable && card && !skillBinding?.active) {
            return (
              <button
                key={slot}
                type="button"
                data-testid={`equip-card-${card.id}`}
                data-selected={isCardSelected ? "true" : "false"}
                onClick={(e) => {
                  e.stopPropagation();
                  onClickEquipCard(card.id);
                }}
                className={`truncate rounded px-1 py-0.5 text-left transition ${
                  isCardSelected
                    ? "bg-amber-400 font-semibold text-stone-950 ring-2 ring-amber-300"
                    : "bg-sky-500/20 text-sky-200 ring-1 ring-sky-400 hover:bg-sky-500/35"
                }`}
              >
                <span className="mr-0.5 opacity-75">{shortLabel}</span>
                {labelText}
              </button>
            );
          }

          if (skillBinding && onClickEquipSkill) {
            const skillInfo = SKILL_DICT[skillBinding.skillId];
            return (
              <button
                key={slot}
                type="button"
                data-testid={`equip-skill-slot-${slot}`}
                data-skill-id={skillBinding.skillId}
                data-active={skillBinding.active ? "true" : "false"}
                title={`点击发动装备技【${skillInfo.name}】：${skillInfo.desc}`}
                onClick={(e) => {
                  e.stopPropagation();
                  onClickEquipSkill(skillBinding.skillId, slot);
                }}
                className={`truncate rounded px-1 py-0.5 text-left font-semibold transition ${
                  skillBinding.active
                    ? "bg-amber-400 text-stone-950 ring-2 ring-amber-300"
                    : "bg-amber-500/25 text-amber-200 ring-1 ring-amber-400 hover:bg-amber-500/40"
                }`}
              >
                <span className="mr-0.5 opacity-80">{shortLabel}</span>
                {labelText}
              </button>
            );
          }

          return (
            <div
              key={slot}
              data-testid={`seat-${seatView.seat}-equip-${slot}`}
              className={`truncate rounded px-1 py-0.5 ${
                card
                  ? "bg-stone-800/95 text-amber-200"
                  : "bg-stone-950/60 text-stone-600"
              }`}
              title={card ? `${CARD_KIND_NAMES[card.kind]}` : undefined}
            >
              <span className="mr-0.5 text-stone-500">{shortLabel}</span>
              {labelText}
            </div>
          );
        })}
      </div>

      {/* Footer row: hand count, judge zone, special piles, distance / attack range */}
      <div className="flex items-center justify-between gap-1 border-t border-stone-800/80 pt-1 text-[10px] text-stone-300">
        <div className="flex min-w-0 items-center gap-1.5 overflow-hidden">
          <span className="shrink-0">手牌 {seatView.hand_count}</span>
          {seatView.judge_zone.length > 0 && (
            <span
              data-testid={`seat-judge-${seatView.seat}`}
              className="truncate text-purple-300"
              title={seatView.judge_zone
                .map((j) => CARD_KIND_NAMES[j.virtual_as])
                .join("、")}
            >
              判:
              {seatView.judge_zone
                .map((j) => CARD_KIND_NAMES[j.virtual_as][0])
                .join("")}
            </span>
          )}
          {seatView.special_piles.map((sp) => (
            <span
              key={sp.kind}
              data-testid={`seat-special-${seatView.seat}-${sp.kind}`}
              className="shrink-0 text-sky-300"
            >
              {SPECIAL_PILE_NAMES[sp.kind]}:{sp.count}
            </span>
          ))}
        </div>

        <div className="flex shrink-0 items-center gap-1">
          {seatView.distance_from_me !== null && (
            <span
              data-testid={`seat-distance-${seatView.seat}`}
              className={
                seatView.in_my_attack_range ? "text-amber-300" : "text-stone-400"
              }
              title={
                seatView.in_my_attack_range
                  ? `距离 ${seatView.distance_from_me}（在攻击范围内）`
                  : `距离 ${seatView.distance_from_me}`
              }
            >
              距{seatView.distance_from_me}
              {seatView.in_my_attack_range ? "⚔" : ""}
            </span>
          )}
        </div>
      </div>
    </div>
  );
}
