import type { Seat, SeatPublicView } from "../generated/protocol";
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

interface SeatCardProps {
  seatView: SeatPublicView;
  isViewer: boolean;
  isActiveDecision: boolean;
  isActiveTurn: boolean;
  isTargetable: boolean;
  isSelectedTarget: boolean;
  onClickTarget?: (seat: Seat) => void;
}

/**
 * Uniform identical-size, identical-structure seat card used across all 8 seats.
 * Strictly de-AI'd: NEVER displays AI/Human badges or AI thinking banners.
 */
export function SeatCard({
  seatView,
  isViewer,
  isActiveDecision,
  isActiveTurn,
  isTargetable,
  isSelectedTarget,
  onClickTarget,
}: SeatCardProps) {
  const genInfo = getGeneralInfo(seatView.general);
  const km = seatView.kingdom ? KINGDOM_META[seatView.kingdom] : null;

  const equips = [
    { key: "W", label: "武", card: seatView.equips.weapon },
    { key: "A", label: "防", card: seatView.equips.armor },
    { key: "O", label: "-1", card: seatView.equips.offensive_horse },
    { key: "D", label: "+1", card: seatView.equips.defensive_horse },
  ];

  const canClick = isTargetable && onClickTarget !== undefined;

  return (
    <div
      data-testid={`seat-card-${seatView.seat}`}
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
      className={`relative flex h-40 w-48 flex-col justify-between overflow-hidden rounded-xl border p-2.5 text-xs transition select-none ${
        !seatView.alive
          ? "border-stone-800 bg-stone-950/80 opacity-60 grayscale"
          : isSelectedTarget
            ? "border-rose-400 bg-rose-950/45 ring-2 ring-rose-400"
            : isTargetable
              ? "cursor-pointer border-amber-400 bg-stone-900 ring-2 ring-amber-400/70 hover:bg-stone-800"
              : isActiveDecision
                ? "border-amber-400 bg-stone-900/95 ring-2 ring-amber-400/80 shadow-lg shadow-amber-500/15"
                : isActiveTurn
                  ? "border-amber-500/50 bg-stone-900/95"
                  : km
                    ? `${km.borderClass} bg-stone-900/90`
                    : "border-stone-800 bg-stone-900/90"
      } ${
        seatView.chained
          ? "outline-2 outline-dashed outline-cyan-400/70 -outline-offset-2"
          : ""
      }`}
    >
      {/* Turned Over visual diagonal card-back overlay */}
      {seatView.turned_over && seatView.alive && (
        <div
          data-testid={`seat-turned-over-${seatView.seat}`}
          className="pointer-events-none absolute inset-0 z-10 flex items-center justify-center bg-[repeating-linear-gradient(45deg,rgba(12,10,9,0.55),rgba(12,10,9,0.55)_6px,rgba(41,37,36,0.55)_6px,rgba(41,37,36,0.55)_12px)]"
        >
          <span className="rounded bg-stone-950/90 px-2 py-0.5 text-[11px] font-semibold text-amber-300 ring-1 ring-amber-500/50">
            翻面
          </span>
        </div>
      )}

      {/* Header row: seat number, general name, kingdom, visible Role */}
      <div className="flex items-start justify-between gap-1">
        <div className="min-w-0">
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
          <div className="truncate text-sm font-bold text-stone-100">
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
        <div className="flex items-center gap-0.5" title={`体力 ${seatView.hp}/${seatView.max_hp}`}>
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
          {seatView.chained && (
            <span className="rounded bg-cyan-500/20 px-1 text-[10px] text-cyan-300">
              横置
            </span>
          )}
          {seatView.drunk && (
            <span className="rounded bg-amber-500/25 px-1 text-[10px] text-amber-200">
              酒
            </span>
          )}
          {seatView.skills_sealed && (
            <span className="rounded bg-rose-500/25 px-1 text-[10px] text-rose-300">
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

      {/* Equipment 4-slot compact strip */}
      <div className="grid grid-cols-2 gap-1 text-[10px]">
        {equips.map((slot) => (
          <div
            key={slot.key}
            className={`truncate rounded px-1 py-0.5 ${
              slot.card
                ? "bg-stone-800/95 text-amber-200"
                : "bg-stone-950/60 text-stone-600"
            }`}
          >
            <span className="mr-0.5 text-stone-500">{slot.label}</span>
            {slot.card
              ? `${SUIT_META[slot.card.suit].symbol}${formatRank(slot.card.rank)}${CARD_KIND_NAMES[slot.card.kind]}`
              : "—"}
          </div>
        ))}
      </div>

      {/* Footer row: hand count, judge zone, special piles, distance / attack range */}
      <div className="flex items-center justify-between gap-1 border-t border-stone-800/80 pt-1 text-[10px] text-stone-300">
        <div className="flex items-center gap-1.5">
          <span>手牌 {seatView.hand_count}</span>
          {seatView.judge_zone.length > 0 && (
            <span className="text-purple-300">
              判:{seatView.judge_zone.map((j) => CARD_KIND_NAMES[j.virtual_as][0]).join("")}
            </span>
          )}
          {seatView.special_piles.map((sp) => (
            <span key={sp.kind} className="text-sky-300">
              {SPECIAL_PILE_NAMES[sp.kind]}:{sp.count}
            </span>
          ))}
        </div>

        <div className="flex items-center gap-1">
          {seatView.distance_from_me !== null && (
            <span
              className={
                seatView.in_my_attack_range ? "text-amber-300" : "text-stone-400"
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
