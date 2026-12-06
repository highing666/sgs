import { useState, type FormEvent } from "react";

import { useReplayStore } from "../store/useReplayStore";
import { useRoomStore } from "../store/useRoomStore";

function statusLabel(wsStatus: string): { text: string; className: string } {
  switch (wsStatus) {
    case "connected":
      return {
        text: "已连接",
        className: "bg-emerald-500/15 text-emerald-300 ring-emerald-500/40",
      };
    case "connecting":
      return {
        text: "连接中...",
        className: "bg-amber-500/15 text-amber-300 ring-amber-500/40",
      };
    default:
      return {
        text: "未连接",
        className: "bg-stone-800 text-stone-300 ring-stone-700",
      };
  }
}

interface JoinRoomViewProps {
  onUploadReplayClick: () => void;
}

export function JoinRoomView({ onUploadReplayClick }: JoinRoomViewProps) {
  const wsStatus = useRoomStore((s) => s.wsStatus);
  const health = useRoomStore((s) => s.health);
  const savedNickname = useRoomStore((s) => s.savedNickname);
  const joinRoom = useRoomStore((s) => s.joinRoom);
  const replayLoading = useReplayStore((s) => s.loading);

  const [nickname, setNickname] = useState(savedNickname);

  const badge = statusLabel(wsStatus);

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault();
    joinRoom(nickname);
  };

  return (
    <main className="min-h-screen flex items-center justify-center p-6 bg-gradient-to-b from-stone-950 via-stone-900 to-stone-950 text-stone-100">
      <section className="w-full max-w-md rounded-2xl border border-amber-500/25 bg-stone-900/95 p-8 shadow-2xl">
        <header className="flex items-start justify-between gap-4 border-b border-stone-800 pb-5">
          <div>
            <h1 className="text-2xl font-semibold tracking-wide text-amber-300">
              三国杀 · 8 人军争
            </h1>
            <p className="mt-1 text-sm text-stone-400">
              免登录注册 · 局域网联机牌桌
            </p>
          </div>
          <span
            data-testid="ws-status-badge"
            className={`shrink-0 rounded-full px-3 py-1 text-xs font-medium ring-1 ${badge.className}`}
          >
            {badge.text}
          </span>
        </header>

        <form
          data-testid="join-form"
          onSubmit={handleSubmit}
          className="mt-6 space-y-4"
        >
          <div>
            <label
              htmlFor="nickname-input"
              className="block text-sm font-medium text-stone-300"
            >
              房间昵称（1~24 字，房内唯一）
            </label>
            <input
              id="nickname-input"
              data-testid="nickname-input"
              type="text"
              maxLength={24}
              autoFocus
              value={nickname}
              onChange={(e) => setNickname(e.target.value)}
              placeholder="例如：曹操、诸葛亮"
              className="mt-2 w-full rounded-xl border border-stone-700 bg-stone-950 px-4 py-3 text-base text-stone-100 placeholder:text-stone-500 focus:border-amber-400 focus:outline-none"
            />
          </div>

          <button
            data-testid="join-submit"
            type="submit"
            disabled={wsStatus !== "connected"}
            className="w-full rounded-xl bg-amber-500 px-4 py-3 text-base font-semibold text-stone-950 transition hover:bg-amber-400 disabled:cursor-not-allowed disabled:opacity-40"
          >
            加入房间
          </button>
        </form>

        <div className="mt-4 border-t border-stone-800 pt-4">
          <button
            data-testid="join-upload-replay-btn"
            type="button"
            disabled={replayLoading}
            onClick={onUploadReplayClick}
            className="w-full rounded-xl border border-emerald-500/40 bg-emerald-500/10 px-4 py-2.5 text-sm font-medium text-emerald-200 transition hover:bg-emerald-500/20 disabled:opacity-50"
          >
            {replayLoading ? "加载复盘中..." : "上传本地复盘 JSON"}
          </button>
        </div>

        <footer className="mt-6 flex items-center justify-between border-t border-stone-800 pt-4 text-xs text-stone-500">
          <span>自动签发本地 Session 凭证，刷新自动重连</span>
          <span>
            {health ? `v${health.version} · P${health.protocol_version}` : ""}
          </span>
        </footer>
      </section>
    </main>
  );
}
