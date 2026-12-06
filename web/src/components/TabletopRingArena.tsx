import type { ReactNode } from "react";

import type {
  CardView,
  ProcessingCardView,
  Seat,
} from "../generated/protocol";
import {
  CARD_KIND_NAMES,
  SUIT_META,
  formatCardBrief,
  formatRank,
} from "../i18n/cards";

function seatAtOffset(anchorSeat: Seat, offset: number): Seat {
  return (anchorSeat + offset) % 8;
}

export interface TabletopRingArenaProps {
  /** Anchor seat placed at the bottom (offset 0). */
  anchorSeat: Seat;
  renderSeatCard: (seat: Seat) => ReactNode;
  drawPileCount: number;
  discardPileCount: number;
  discardTopCard: CardView | null;
  processingZone: readonly ProcessingCardView[];
  processingZoneTestId?: string;
  /** Optional extra content rendered between pile counts and Processing Zone (e.g. GodView draw pile preview). */
  centerHeaderExtra?: ReactNode;
  /** Content rendered inside the center arena below Processing Zone (prompt banner / overlays / frame status). */
  centerFooter: ReactNode;
  /** Content rendered beside the anchor SeatCard in the bottom row. */
  bottomPanel: ReactNode;
  /** Optional bar rendered below the bottom row (e.g. Replay timeline controls). */
  bottomExtra?: ReactNode;
  bottomContainerAlign?: "end" | "stretch";
}

/**
 * Shared 8-seat classic ring tabletop arena layout (Top 3 + Left 2 + Center + Right 2 + Bottom Anchor)
 * with single-source-of-truth pile counts and Processing Zone rendering.
 * Used by both `TabletopView` (live match) and `ReplayPlayerView` (God & Seat replay).
 */
export function TabletopRingArena({
  anchorSeat,
  renderSeatCard,
  drawPileCount,
  discardPileCount,
  discardTopCard,
  processingZone,
  processingZoneTestId = "processing-zone",
  centerHeaderExtra,
  centerFooter,
  bottomPanel,
  bottomExtra,
  bottomContainerAlign = "end",
}: TabletopRingArenaProps) {
  const topSeats = [
    seatAtOffset(anchorSeat, 5),
    seatAtOffset(anchorSeat, 4),
    seatAtOffset(anchorSeat, 3),
  ];
  const leftSeats = [seatAtOffset(anchorSeat, 6), seatAtOffset(anchorSeat, 7)];
  const rightSeats = [seatAtOffset(anchorSeat, 2), seatAtOffset(anchorSeat, 1)];

  return (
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

        {/* Center: Pile Counts + Processing Zone + Footer */}
        <div className="flex max-h-full min-w-0 flex-1 flex-col items-center justify-center gap-2.5 overflow-y-auto rounded-2xl border border-stone-800/90 bg-stone-900/55 p-3">
          <div className="flex flex-wrap items-center justify-center gap-3 text-xs text-stone-300">
            <div className="rounded-lg border border-stone-700 bg-stone-950 px-3 py-1.5">
              摸牌堆{" "}
              <span className="font-mono font-bold text-amber-300">
                {drawPileCount}
              </span>
            </div>
            <div className="rounded-lg border border-stone-700 bg-stone-950 px-3 py-1.5">
              弃牌堆{" "}
              <span className="font-mono font-bold text-stone-200">
                {discardPileCount}
              </span>
              {discardTopCard && (
                <span className="ml-2 text-stone-400">
                  顶：
                  {formatCardBrief(
                    discardTopCard.kind,
                    discardTopCard.suit,
                    discardTopCard.rank,
                  )}
                </span>
              )}
            </div>
          </div>

          {centerHeaderExtra}

          {/* Processing Zone */}
          <div
            data-testid={processingZoneTestId}
            className="flex min-h-18 w-full flex-wrap items-center justify-center gap-2 rounded-xl border border-stone-800 bg-stone-950/60 p-2.5"
          >
            {processingZone.length === 0 ? (
              <span className="text-xs text-stone-500">处理区空闲</span>
            ) : (
              processingZone.map((pc) => {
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

          {centerFooter}
        </div>

        <div className="flex flex-col justify-center gap-3">
          {rightSeats.map(renderSeatCard)}
        </div>
      </div>

      {/* Bottom row: Anchor SeatCard + view-specific hand / controls */}
      <div
        className={`flex gap-3 rounded-2xl border border-stone-800 bg-stone-900/95 p-3 ${
          bottomContainerAlign === "stretch" ? "items-stretch" : "items-end"
        }`}
      >
        {renderSeatCard(anchorSeat)}
        {bottomPanel}
      </div>

      {bottomExtra}
    </div>
  );
}
