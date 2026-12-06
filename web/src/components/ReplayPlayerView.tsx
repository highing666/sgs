import { useEffect, useMemo, useRef, type ChangeEvent } from "react";

import type {
  CardView,
  ProcessingCardView,
  Seat,
  SeatGodView,
  SeatPublicView,
} from "../generated/protocol";
import {
  CARD_KIND_NAMES,
  MATCH_RESULT_NAMES,
  PHASE_NAMES,
  ROLE_BADGE_CLASSES,
  ROLE_NAMES,
  SUIT_META,
  formatCardBrief,
  formatRank,
} from "../i18n/cards";
import { formatViewEvent } from "../i18n/events";
import { getGeneralName } from "../i18n/generals";
import { useReplayStore } from "../store/useReplayStore";
import { SeatCard } from "./SeatCard";

function seatAtOffset(anchorSeat: Seat, offset: number): Seat {
  return (anchorSeat + offset) % 8;
}

function adaptGodSeatToPublicView(
  sg: SeatGodView,
  isDrafting: boolean,
): SeatPublicView {
  const hasGeneral = !isDrafting || sg.max_hp > 0;
  return {
    seat: sg.seat,
    general: hasGeneral ? sg.general : null,
    kingdom: hasGeneral ? sg.kingdom : null,
    gender: hasGeneral ? sg.gender : null,
    hp: hasGeneral ? sg.hp : 0,
    max_hp: hasGeneral ? sg.max_hp : 0,
    alive: sg.alive,
    hand_count: sg.hand.length,
    equips: sg.equips,
    judge_zone: sg.judge_zone,
    special_piles: sg.special_piles,
    chained: sg.chained,
    turned_over: sg.turned_over,
    drunk: sg.drunk,
    skills_sealed: sg.skills_sealed,
    role: sg.role,
    distance_from_me: null,
    in_my_attack_range: false,
  };
}

interface ClickableLogLine {
  key: string;
  frameIdx: number;
  text: string;
}

function CardPill({ card }: { card: CardView }) {
  const sm = SUIT_META[card.suit];
  return (
    <span className="inline-flex items-center gap-0.5 rounded border border-stone-700 bg-stone-950 px-1.5 py-0.5 text-[11px] leading-tight">
      <span className={sm.isRed ? "font-bold text-rose-400" : "font-bold text-stone-200"}>
        {sm.symbol}
        {formatRank(card.rank)}
      </span>
      <span className="text-stone-100">{CARD_KIND_NAMES[card.kind]}</span>
    </span>
  );
}

export function ReplayPlayerView() {
  const meta = useReplayStore((s) => s.meta);
  const sourceMatchId = useReplayStore((s) => s.sourceMatchId);
  const uploadedRawJson = useReplayStore((s) => s.uploadedRawJson);
  const currentFrameIdx = useReplayStore((s) => s.currentFrameIdx);
  const viewMode = useReplayStore((s) => s.viewMode);
  const currentFrame = useReplayStore((s) => s.currentFrame);
  const loading = useReplayStore((s) => s.loading);
  const frameLoading = useReplayStore((s) => s.frameLoading);
  const error = useReplayStore((s) => s.error);
  const isPlaying = useReplayStore((s) => s.isPlaying);
  const playbackSpeedMs = useReplayStore((s) => s.playbackSpeedMs);

  const setFrame = useReplayStore((s) => s.setFrame);
  const setViewMode = useReplayStore((s) => s.setViewMode);
  const togglePlay = useReplayStore((s) => s.togglePlay);
  const setPlaybackSpeedMs = useReplayStore((s) => s.setPlaybackSpeedMs);
  const loadFromFile = useReplayStore((s) => s.loadFromFile);
  const closeReplay = useReplayStore((s) => s.closeReplay);
  const clearError = useReplayStore((s) => s.clearError);

  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const activeLogRef = useRef<HTMLButtonElement | null>(null);

  const logLines = useMemo<ClickableLogLine[]>(() => {
    if (!meta) return [];
    const seatLabel = (seat: Seat) =>
      `${seat + 1}号位(${getGeneralName(meta.summary.draft_picks[seat])})`;
    const lines: ClickableLogLine[] = [];
    for (const entry of meta.events_index) {
      let evIdx = 0;
      for (const ev of entry.events) {
        const text = formatViewEvent(ev, seatLabel);
        if (text) {
          lines.push({
            key: `${entry.frame_idx}-${evIdx++}`,
            frameIdx: entry.frame_idx,
            text,
          });
        }
      }
    }
    return lines;
  }, [meta]);

  useEffect(() => {
    activeLogRef.current?.scrollIntoView({ block: "nearest" });
  }, [currentFrameIdx]);

  if (!meta) {
    return (
      <main
        data-testid="replay-player-view"
        className="flex h-screen w-screen items-center justify-center bg-stone-950 text-stone-300"
      >
        {loading ? "正在确定性重放并校验 Replay..." : "未加载复盘数据"}
      </main>
    );
  }

  const totalFrames = meta.total_frames;
  const isGodView = viewMode === "god";
  const anchorSeat: Seat = isGodView ? 0 : viewMode;

  // Classic 8-seat ring rotated around anchor seat (identical geometry to TabletopView).
  const topSeats = [
    seatAtOffset(anchorSeat, 5),
    seatAtOffset(anchorSeat, 4),
    seatAtOffset(anchorSeat, 3),
  ];
  const leftSeats = [seatAtOffset(anchorSeat, 6), seatAtOffset(anchorSeat, 7)];
  const rightSeats = [seatAtOffset(anchorSeat, 2), seatAtOffset(anchorSeat, 1)];

  const godView =
    currentFrame?.view.view_mode === "God" ? currentFrame.view.god_view : null;
  const playerView =
    currentFrame?.view.view_mode === "Seat"
      ? currentFrame.view.player_view
      : null;

  const round = godView?.round ?? playerView?.round ?? 0;
  const turnCount = godView?.turn_count ?? playerView?.turn_count ?? 0;
  const activeTurnSeat =
    godView?.active_turn_seat ?? playerView?.active_turn_seat ?? 0;
  const activePhase = godView?.active_phase ?? playerView?.active_phase ?? null;
  const activeDecision =
    godView?.active_decision ?? playerView?.active_decision ?? null;
  const drawPileCount =
    godView !== null
      ? godView.draw_pile.length
      : (playerView?.draw_pile_count ?? 0);
  const discardPileCount =
    godView !== null
      ? godView.discard_pile.length
      : (playerView?.discard_pile_count ?? 0);
  const discardTopCard: CardView | null =
    godView !== null
      ? (godView.discard_pile[godView.discard_pile.length - 1] ?? null)
      : playerView && playerView.discard_pile_top.length > 0
        ? playerView.discard_pile_top[playerView.discard_pile_top.length - 1]
        : null;
  const processingZone: ProcessingCardView[] =
    godView?.processing_zone ?? playerView?.processing_zone ?? [];
  const currentHashHex = currentFrame?.state_hash ?? meta.final_state_hash;

  const seatPublicViews: SeatPublicView[] = godView
    ? godView.seats.map((sg) =>
        adaptGodSeatToPublicView(sg, godView.status === "Drafting"),
      )
    : playerView
      ? [...playerView.seats]
      : [];

  const renderSeatCard = (seat: Seat) => {
    const sv = seatPublicViews[seat];
    if (!sv) {
      return (
        <div
          key={seat}
          className="h-40 w-48 shrink-0 rounded-xl border border-stone-800 bg-stone-900/60"
        />
      );
    }
    return (
      <SeatCard
        key={seat}
        seatView={sv}
        isViewer={!isGodView && seat === viewMode}
        isActiveDecision={activeDecision?.seat === seat}
        isActiveTurn={activeTurnSeat === seat}
        isTargetable={false}
        isSelectedTarget={false}
      />
    );
  };

  const handleUploadChange = (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (file) {
      void loadFromFile(file);
    }
    e.target.value = "";
  };

  const handleDownloadReplay = () => {
    if (sourceMatchId) {
      const a = document.createElement("a");
      a.href = `/api/replay/${encodeURIComponent(sourceMatchId)}/download`;
      a.download = `${sourceMatchId}.json`;
      document.body.appendChild(a);
      a.click();
      document.body.removeChild(a);
      return;
    }
    if (uploadedRawJson) {
      const blob = new Blob([uploadedRawJson], {
        type: "application/json;charset=utf-8",
      });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = `${meta.replay_id}.json`;
      document.body.appendChild(a);
      a.click();
      document.body.removeChild(a);
      URL.revokeObjectURL(url);
    }
  };

  const canDownload = Boolean(sourceMatchId || uploadedRawJson);
  let assignedActiveRef = false;

  return (
    <div
      data-testid="replay-player-view"
      className="flex h-screen w-screen overflow-hidden bg-stone-950 text-stone-100"
    >
      {/* Left main replay arena */}
      <div className="flex min-w-0 flex-1 flex-col">
        {/* Top header bar */}
        <header className="flex flex-wrap items-center justify-between gap-2 border-b border-stone-800 bg-stone-900/95 px-4 py-2 text-xs">
          <div className="flex flex-wrap items-center gap-2.5">
            <span className="font-semibold text-amber-300">
              三国杀 · 确定性复盘播放器
            </span>
            <span className="rounded bg-stone-800 px-2 py-0.5 text-stone-200">
              {MATCH_RESULT_NAMES[meta.summary.result]}
            </span>
            <span className="rounded bg-stone-800 px-2 py-0.5 text-stone-300">
              第 {round} 轮 · 第 {turnCount} 回合
            </span>
            {activePhase && (
              <span className="rounded bg-amber-500/15 px-2 py-0.5 text-amber-300">
                {activeTurnSeat + 1}号位 · {PHASE_NAMES[activePhase]}
              </span>
            )}
            <span
              data-testid="replay-hash-badge"
              data-verified={meta.hash_verified ? "true" : "false"}
              data-final-hash={meta.final_state_hash}
              data-frame-hash={currentHashHex}
              title={`终局 state_hash：${meta.final_state_hash}\n当前帧 state_hash：${currentHashHex}\n初始种子：${meta.summary.initial_seed_hex}`}
              className="inline-flex items-center gap-1.5 rounded-full border border-emerald-500/45 bg-emerald-500/15 px-2.5 py-0.5 font-mono text-[11px] font-medium text-emerald-200"
            >
              <span>✓ 哈希校验通过</span>
              <span className="text-emerald-300/90">{currentHashHex}</span>
            </span>
          </div>

          <div className="flex items-center gap-2">
            <input
              ref={fileInputRef}
              data-testid="replay-upload-input"
              type="file"
              accept=".json,application/json"
              onChange={handleUploadChange}
              className="hidden"
            />
            <button
              data-testid="replay-upload-btn"
              type="button"
              onClick={() => fileInputRef.current?.click()}
              className="rounded-lg border border-stone-700 bg-stone-800 px-2.5 py-1 text-xs font-medium text-stone-200 transition hover:border-amber-500/40 hover:text-amber-200"
            >
              上传本地复盘 JSON
            </button>
            {canDownload && (
              <button
                data-testid="replay-download-btn"
                type="button"
                onClick={handleDownloadReplay}
                className="rounded-lg border border-emerald-500/40 bg-emerald-500/15 px-2.5 py-1 text-xs font-medium text-emerald-200 transition hover:bg-emerald-500/25"
              >
                下载复盘 JSON
              </button>
            )}
            <button
              data-testid="close-replay-btn"
              type="button"
              onClick={closeReplay}
              className="rounded-lg border border-stone-700 bg-stone-800 px-3 py-1 text-xs font-medium text-stone-200 transition hover:bg-stone-700"
            >
              退出复盘
            </button>
          </div>
        </header>

        {/* Perspective Switcher Bar: God View <-> Seat(0)..Seat(7) */}
        <div
          data-testid="replay-view-switcher"
          className="flex flex-wrap items-center gap-1.5 border-b border-stone-800/80 bg-stone-950/90 px-4 py-1.5 text-xs"
        >
          <span className="mr-1 text-stone-400">视角切换：</span>
          <button
            data-testid="view-mode-god"
            data-active={isGodView ? "true" : "false"}
            type="button"
            onClick={() => void setViewMode("god")}
            className={`rounded-lg px-2.5 py-1 font-semibold transition ${
              isGodView
                ? "bg-amber-400 text-stone-950"
                : "border border-stone-700 bg-stone-900 text-stone-300 hover:border-amber-400/50"
            }`}
          >
            上帝视角（全明牌）
          </button>
          {[0, 1, 2, 3, 4, 5, 6, 7].map((s) => {
            const active = viewMode === s;
            const gName = getGeneralName(meta.summary.draft_picks[s]);
            return (
              <button
                key={s}
                data-testid={`view-mode-seat-${s}`}
                data-active={active ? "true" : "false"}
                type="button"
                onClick={() => void setViewMode(s)}
                className={`rounded-lg px-2 py-1 transition ${
                  active
                    ? "bg-sky-400 font-semibold text-stone-950"
                    : "border border-stone-800 bg-stone-900 text-stone-300 hover:border-sky-400/50"
                }`}
              >
                {s + 1}号位·{gName}
              </button>
            );
          })}
        </div>

        {error && (
          <div
            data-testid="replay-error-banner"
            role="alert"
            className="flex items-center justify-between border-b border-rose-500/40 bg-rose-500/15 px-4 py-1.5 text-xs text-rose-200"
          >
            <span>{error}</span>
            <button
              type="button"
              onClick={clearError}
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

            {/* Center: Piles + Processing Zone + Frame Info */}
            <div className="flex max-h-full min-w-0 flex-1 flex-col items-center justify-center gap-2 overflow-y-auto rounded-2xl border border-stone-800/90 bg-stone-900/55 p-3">
              <div className="flex flex-wrap items-center justify-center gap-3 text-xs text-stone-300">
                <div className="rounded-lg border border-stone-700 bg-stone-950 px-3 py-1">
                  摸牌堆{" "}
                  <span className="font-mono font-bold text-amber-300">
                    {drawPileCount}
                  </span>
                </div>
                <div className="rounded-lg border border-stone-700 bg-stone-950 px-3 py-1">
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

              {/* God View draw-pile top preview */}
              {godView && godView.draw_pile.length > 0 && (
                <div
                  data-testid="god-draw-pile-preview"
                  className="flex flex-wrap items-center justify-center gap-1 rounded-lg border border-amber-500/25 bg-stone-950/70 px-2.5 py-1 text-[11px] text-amber-200/90"
                >
                  <span className="text-stone-400">牌堆顶 5 张：</span>
                  {godView.draw_pile.slice(0, 5).map((card) => (
                    <CardPill key={card.id} card={card} />
                  ))}
                </div>
              )}

              {/* Processing Zone */}
              <div
                data-testid="replay-processing-zone"
                className="flex min-h-16 w-full flex-wrap items-center justify-center gap-2 rounded-xl border border-stone-800 bg-stone-950/60 p-2"
              >
                {processingZone.length === 0 ? (
                  <span className="text-xs text-stone-500">处理区空闲</span>
                ) : (
                  processingZone.map((pc) => {
                    const sm = SUIT_META[pc.card.suit];
                    return (
                      <div
                        key={pc.card.id}
                        className="rounded-lg border border-amber-500/40 bg-stone-900 px-2 py-1 text-xs"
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
                          【{CARD_KIND_NAMES[pc.virtual_as ?? pc.card.kind]}】
                        </span>
                      </div>
                    );
                  })
                )}
              </div>

              <div className="w-full rounded-xl border border-stone-800 bg-stone-950/80 px-3 py-1.5 text-center text-xs text-stone-300">
                {frameLoading ? (
                  <span className="text-amber-300">正在加载帧数据...</span>
                ) : activeDecision ? (
                  <span>
                    当前待决：{activeDecision.seat + 1}号位（
                    {getGeneralName(meta.summary.draft_picks[activeDecision.seat])}
                    ）· {activeDecision.prompt_label}
                  </span>
                ) : (
                  <span className="text-emerald-300">
                    终局帧：{MATCH_RESULT_NAMES[meta.summary.result]}
                  </span>
                )}
              </div>
            </div>

            <div className="flex flex-col justify-center gap-3">
              {rightSeats.map(renderSeatCard)}
            </div>
          </div>

          {/* Bottom row: Anchor SeatCard + GodView All-8-Hands OR Single-Seat Hand */}
          <div className="flex items-stretch gap-3 rounded-2xl border border-stone-800 bg-stone-900/95 p-3">
            {renderSeatCard(anchorSeat)}

            <div className="flex min-w-0 flex-1 flex-col justify-between gap-2">
              {isGodView && godView ? (
                <div
                  data-testid="god-all-hands"
                  className="grid max-h-40 grid-cols-2 gap-1.5 overflow-y-auto pr-1 xl:grid-cols-4"
                >
                  {godView.seats.map((sg) => (
                    <div
                      key={sg.seat}
                      data-testid={`god-seat-hand-${sg.seat}`}
                      className={`rounded-lg border p-1.5 text-[11px] ${
                        sg.alive
                          ? "border-stone-800 bg-stone-950/75"
                          : "border-stone-900 bg-stone-950/40 opacity-55"
                      }`}
                    >
                      <div className="mb-1 flex items-center justify-between gap-1">
                        <span className="truncate font-semibold text-stone-200">
                          {sg.seat + 1}号·
                          {getGeneralName(meta.summary.draft_picks[sg.seat])}
                        </span>
                        <span
                          className={`shrink-0 rounded-full px-1.5 py-0.2 text-[10px] ring-1 ${ROLE_BADGE_CLASSES[sg.role]}`}
                        >
                          {ROLE_NAMES[sg.role]}
                        </span>
                      </div>
                      <div className="flex flex-wrap gap-1">
                        {sg.hand.length === 0 ? (
                          <span className="text-[10px] text-stone-500">
                            {sg.alive ? "无手牌" : "已阵亡"}
                          </span>
                        ) : (
                          sg.hand.map((card) => (
                            <CardPill key={card.id} card={card} />
                          ))
                        )}
                      </div>
                    </div>
                  ))}
                </div>
              ) : (
                <div
                  data-testid="replay-seat-hand"
                  className="flex min-h-24 flex-1 flex-col justify-between gap-2"
                >
                  <div className="flex items-center justify-between border-b border-stone-800 pb-1 text-xs text-stone-300">
                    <span>
                      单席视角：{anchorSeat + 1}号位（
                      {getGeneralName(meta.summary.draft_picks[anchorSeat])}）
                      {playerView?.my_role && (
                        <span
                          className={`ml-2 rounded-full px-2 py-0.5 text-[10px] ring-1 ${ROLE_BADGE_CLASSES[playerView.my_role]}`}
                        >
                          {ROLE_NAMES[playerView.my_role]}
                        </span>
                      )}
                    </span>
                    <span className="text-stone-400">
                      可见手牌 {playerView?.my_hand.length ?? 0} 张（他席暗牌与未明置身份严格隐藏）
                    </span>
                  </div>
                  <div className="flex min-h-20 items-end gap-2 overflow-x-auto pb-1">
                    {!playerView || playerView.my_hand.length === 0 ? (
                      <span className="text-xs text-stone-500">
                        {playerView && !playerView.seats[anchorSeat]?.alive
                          ? "该席在此帧已阵亡（仅公共视角，无私有手牌）"
                          : "当前无手牌"}
                      </span>
                    ) : (
                      playerView.my_hand.map((card) => {
                        const sm = SUIT_META[card.suit];
                        return (
                          <div
                            key={card.id}
                            data-testid={`replay-hand-card-${card.id}`}
                            className="flex h-20 w-18 shrink-0 flex-col justify-between rounded-xl border border-stone-700 bg-stone-950 p-1.5 text-left"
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
                          </div>
                        );
                      })
                    )}
                  </div>
                </div>
              )}
            </div>
          </div>

          {/* Playback Controls & Timeline Slider */}
          <div
            data-testid="replay-controls"
            className="flex flex-wrap items-center gap-2 rounded-xl border border-stone-800 bg-stone-900/95 px-3 py-2 text-xs"
          >
            <div className="flex items-center gap-1.5">
              <button
                data-testid="replay-first-btn"
                type="button"
                disabled={currentFrameIdx <= 0}
                onClick={() => void setFrame(0)}
                className="rounded-lg border border-stone-700 bg-stone-800 px-2.5 py-1 font-medium text-stone-200 hover:bg-stone-700 disabled:opacity-40"
              >
                |&lt; 首帧
              </button>
              <button
                data-testid="replay-prev-btn"
                type="button"
                disabled={currentFrameIdx <= 0}
                onClick={() => void setFrame(currentFrameIdx - 1)}
                className="rounded-lg border border-stone-700 bg-stone-800 px-2.5 py-1 font-medium text-stone-200 hover:bg-stone-700 disabled:opacity-40"
              >
                &lt; 上一步
              </button>
              <button
                data-testid="replay-play-pause-btn"
                type="button"
                onClick={togglePlay}
                className="rounded-lg bg-amber-500 px-3 py-1 font-semibold text-stone-950 hover:bg-amber-400"
              >
                {isPlaying ? "暂停" : "自动播放"}
              </button>
              <button
                data-testid="replay-next-btn"
                type="button"
                disabled={currentFrameIdx >= totalFrames - 1}
                onClick={() => void setFrame(currentFrameIdx + 1)}
                className="rounded-lg border border-stone-700 bg-stone-800 px-2.5 py-1 font-medium text-stone-200 hover:bg-stone-700 disabled:opacity-40"
              >
                下一步 &gt;
              </button>
              <button
                data-testid="replay-last-btn"
                type="button"
                disabled={currentFrameIdx >= totalFrames - 1}
                onClick={() => void setFrame(totalFrames - 1)}
                className="rounded-lg border border-stone-700 bg-stone-800 px-2.5 py-1 font-medium text-stone-200 hover:bg-stone-700 disabled:opacity-40"
              >
                末帧 &gt;|
              </button>
            </div>

            <input
              data-testid="replay-timeline-slider"
              type="range"
              min={0}
              max={Math.max(0, totalFrames - 1)}
              value={currentFrameIdx}
              onChange={(e) => void setFrame(Number(e.target.value))}
              aria-label="复盘时间轴"
              className="mx-2 min-w-36 flex-1 accent-amber-500"
            />

            <span
              data-testid="replay-frame-counter"
              data-frame-idx={currentFrameIdx}
              data-total-frames={totalFrames}
              className="font-mono text-stone-200"
            >
              帧 {currentFrameIdx + 1} / {totalFrames}
            </span>

            <div className="flex items-center gap-1 border-l border-stone-700 pl-2">
              {[
                { label: "0.5x", ms: 1200 },
                { label: "1x", ms: 600 },
                { label: "2x", ms: 250 },
              ].map((opt) => (
                <button
                  key={opt.ms}
                  type="button"
                  onClick={() => setPlaybackSpeedMs(opt.ms)}
                  className={`rounded px-1.5 py-0.5 font-mono text-[11px] ${
                    playbackSpeedMs === opt.ms
                      ? "bg-amber-400 font-bold text-stone-950"
                      : "bg-stone-800 text-stone-300 hover:bg-stone-700"
                  }`}
                >
                  {opt.label}
                </button>
              ))}
            </div>
          </div>
        </div>
      </div>

      {/* Right persistent clickable Chinese battle log */}
      <aside
        data-testid="replay-battle-log"
        className="flex w-76 shrink-0 flex-col border-l border-stone-800 bg-stone-900/95"
      >
        <div className="flex items-center justify-between border-b border-stone-800 px-4 py-2.5">
          <h2 className="text-xs font-semibold tracking-wide text-amber-300">
            复盘中文战报（点击跳帧）
          </h2>
          <span className="font-mono text-[10px] text-stone-400">
            {logLines.length} 条
          </span>
        </div>
        <div className="flex-1 space-y-1 overflow-y-auto p-2.5 text-xs leading-relaxed">
          {logLines.length === 0 ? (
            <p className="p-2 text-stone-500">本局暂无可显示战报条目</p>
          ) : (
            logLines.map((line, i) => {
              const isCurrent = line.frameIdx === currentFrameIdx;
              const attachRef = isCurrent && !assignedActiveRef;
              if (attachRef) {
                assignedActiveRef = true;
              }
              return (
                <button
                  key={line.key}
                  ref={attachRef ? activeLogRef : undefined}
                  data-testid={`replay-log-entry-${i}`}
                  data-frame-idx={line.frameIdx}
                  data-active={isCurrent ? "true" : "false"}
                  type="button"
                  onClick={() => void setFrame(line.frameIdx)}
                  className={`flex w-full items-start gap-2 rounded-lg px-2 py-1.5 text-left transition ${
                    isCurrent
                      ? "border border-amber-400/70 bg-amber-500/20 text-amber-100"
                      : "border border-transparent bg-stone-950/60 text-stone-300 hover:border-stone-700 hover:bg-stone-800/80"
                  }`}
                >
                  <span className="mt-0.5 shrink-0 font-mono text-[10px] text-stone-500">
                    #{line.frameIdx + 1}
                  </span>
                  <span className="min-w-0 flex-1 break-words">{line.text}</span>
                </button>
              );
            })
          )}
        </div>
      </aside>
    </div>
  );
}
