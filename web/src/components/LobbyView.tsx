import { useEffect, useRef, useState, type ChangeEvent, type FormEvent } from "react";

import type { AiPreset, RoomSettings } from "../generated/protocol";
import { useReplayStore } from "../store/useReplayStore";
import { useRoomStore } from "../store/useRoomStore";

const AI_PRESET_LABELS: Record<AiPreset, string> = {
  Fast: "极速 (Fast)",
  Standard: "标准 (Standard)",
  Master: "大师 (Master)",
};

export function LobbyView() {
  const wsStatus = useRoomStore((s) => s.wsStatus);
  const isLoopback = useRoomStore((s) => s.isLoopback);
  const room = useRoomStore((s) => s.room);
  const myMemberId = useRoomStore((s) => s.myMemberId);
  const supersededNotice = useRoomStore((s) => s.supersededNotice);
  const errorNotice = useRoomStore((s) => s.errorNotice);
  const updateSettings = useRoomStore((s) => s.updateSettings);
  const kickOfflineMember = useRoomStore((s) => s.kickOfflineMember);
  const transferHost = useRoomStore((s) => s.transferHost);
  const takeoverHost = useRoomStore((s) => s.takeoverHost);
  const leaveRoom = useRoomStore((s) => s.leaveRoom);
  const startMatch = useRoomStore((s) => s.startMatch);
  const clearError = useRoomStore((s) => s.clearError);
  const retakeSession = useRoomStore((s) => s.retakeSession);
  const returnToJoinForm = useRoomStore((s) => s.returnToJoinForm);
  const loadReplayFile = useReplayStore((s) => s.loadFromFile);
  const replayLoading = useReplayStore((s) => s.loading);
  const replayError = useReplayStore((s) => s.error);
  const clearReplayError = useReplayStore((s) => s.clearError);
  const uploadInputRef = useRef<HTMLInputElement | null>(null);

  const serverSettings = room?.settings;
  const [aiPreset, setAiPreset] = useState<AiPreset>(
    serverSettings?.ai_preset ?? "Standard",
  );
  const [aiMaxThinkMs, setAiMaxThinkMs] = useState<string>(
    String(serverSettings?.ai_max_think_ms ?? 2000),
  );
  const [aiMinStepDelayMs, setAiMinStepDelayMs] = useState<string>(
    String(serverSettings?.ai_min_step_delay_ms ?? 500),
  );
  const [timeoutEnabled, setTimeoutEnabled] = useState<boolean>(
    serverSettings?.human_turn_timeout_secs !== null &&
      serverSettings?.human_turn_timeout_secs !== undefined,
  );
  const [timeoutSecs, setTimeoutSecs] = useState<string>(
    String(serverSettings?.human_turn_timeout_secs ?? 45),
  );
  const [passcodeInput, setPasscodeInput] = useState("");

  useEffect(() => {
    if (!serverSettings) {
      return;
    }
    setAiPreset(serverSettings.ai_preset);
    setAiMaxThinkMs(String(serverSettings.ai_max_think_ms));
    setAiMinStepDelayMs(String(serverSettings.ai_min_step_delay_ms));
    if (serverSettings.human_turn_timeout_secs !== null) {
      setTimeoutEnabled(true);
      setTimeoutSecs(String(serverSettings.human_turn_timeout_secs));
    } else {
      setTimeoutEnabled(false);
    }
  }, [serverSettings]);

  if (!room) {
    return null;
  }

  const isHost =
    myMemberId !== null && room.host_member_id === myMemberId && !supersededNotice;
  const onlineCount = room.members.filter((m) => m.online).length;

  const handleSaveSettings = (e: FormEvent) => {
    e.preventDefault();
    const next: RoomSettings = {
      ai_preset: aiPreset,
      ai_max_think_ms: Number.parseInt(aiMaxThinkMs, 10) || 2000,
      ai_min_step_delay_ms: Number.parseInt(aiMinStepDelayMs, 10) || 0,
      human_turn_timeout_secs: timeoutEnabled
        ? Number.parseInt(timeoutSecs, 10) || 45
        : null,
    };
    updateSettings(next);
  };

  const handlePasscodeTakeover = (e: FormEvent) => {
    e.preventDefault();
    takeoverHost(passcodeInput.trim());
  };

  const handleUploadReplayFile = (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (file) {
      void loadReplayFile(file);
    }
    e.target.value = "";
  };

  return (
    <main
      data-testid="lobby-view"
      className="min-h-screen bg-gradient-to-b from-stone-950 via-stone-900 to-stone-950 p-6 text-stone-100"
    >
      <div className="mx-auto max-w-5xl space-y-6">
        <header className="flex flex-wrap items-center justify-between gap-4 rounded-2xl border border-amber-500/25 bg-stone-900/95 px-6 py-4 shadow-xl">
          <div>
            <div className="flex items-center gap-3">
              <h1 className="text-xl font-semibold tracking-wide text-amber-300">
                三国杀 · 8 人军争房间
              </h1>
              <span className="rounded-full bg-amber-500/15 px-3 py-0.5 text-xs font-medium text-amber-300 ring-1 ring-amber-500/30">
                等待开局 · {room.phase}
              </span>
            </div>
            <p className="mt-1 text-xs text-stone-400">
              房间号：{room.room_id} · 真人成员 {room.members.length} /{" "}
              {room.max_humans}（在线 {onlineCount} 人，开局后不足 8 席将由 AI
              自动补满）
            </p>
          </div>

          <div className="flex items-center gap-3">
            <span
              data-testid="ws-status-badge"
              className={`rounded-full px-3 py-1 text-xs font-medium ring-1 ${
                wsStatus === "connected"
                  ? "bg-emerald-500/15 text-emerald-300 ring-emerald-500/40"
                  : "bg-stone-800 text-stone-300 ring-stone-700"
              }`}
            >
              {wsStatus === "connected" ? "实时已连接" : "重连中..."}
            </span>
            <input
              ref={uploadInputRef}
              data-testid="lobby-upload-replay-input"
              type="file"
              accept=".json,application/json"
              onChange={handleUploadReplayFile}
              className="hidden"
            />
            <button
              data-testid="lobby-upload-replay-btn"
              type="button"
              disabled={replayLoading}
              onClick={() => uploadInputRef.current?.click()}
              className="rounded-lg border border-emerald-500/40 bg-emerald-500/15 px-3 py-1.5 text-xs font-medium text-emerald-200 transition hover:bg-emerald-500/25 disabled:opacity-50"
            >
              {replayLoading ? "加载复盘中..." : "上传本地复盘 JSON"}
            </button>
            {isHost && (
              <button
                data-testid="start-match-btn"
                type="button"
                onClick={startMatch}
                className="rounded-lg bg-amber-500 px-4 py-1.5 text-xs font-semibold text-stone-950 transition hover:bg-amber-400"
              >
                开始 8 人对局
              </button>
            )}
            {!supersededNotice && (
              <button
                data-testid="leave-room-btn"
                type="button"
                onClick={leaveRoom}
                className="rounded-lg border border-stone-700 px-3 py-1.5 text-xs font-medium text-stone-200 transition hover:border-rose-500/50 hover:bg-rose-500/10 hover:text-rose-200"
              >
                离开房间
              </button>
            )}
          </div>
        </header>

        {supersededNotice && (
          <div
            data-testid="superseded-banner"
            role="alert"
            className="flex flex-wrap items-center justify-between gap-4 rounded-2xl border border-amber-500/50 bg-amber-500/15 p-5 text-amber-100"
          >
            <div>
              <p className="font-semibold">连接已被新会话顶替</p>
              <p className="mt-1 text-sm text-amber-200/90">{supersededNotice}</p>
            </div>
            <div className="flex gap-2">
              <button
                type="button"
                onClick={retakeSession}
                className="rounded-lg bg-amber-500 px-3 py-1.5 text-xs font-semibold text-stone-950 transition hover:bg-amber-400"
              >
                在此标签页重新接管
              </button>
              <button
                type="button"
                onClick={returnToJoinForm}
                className="rounded-lg border border-amber-400/40 px-3 py-1.5 text-xs font-medium text-amber-100 transition hover:bg-amber-500/20"
              >
                返回入房页
              </button>
            </div>
          </div>
        )}

        {replayError && (
          <div
            data-testid="replay-error-banner"
            role="alert"
            className="flex items-center justify-between gap-4 rounded-xl border border-rose-500/40 bg-rose-500/10 px-4 py-3 text-sm text-rose-200"
          >
            <span>{replayError}</span>
            <button
              type="button"
              onClick={clearReplayError}
              className="text-xs text-rose-300 hover:text-rose-100"
            >
              关闭
            </button>
          </div>
        )}

        {errorNotice && (
          <div
            data-testid="error-banner"
            role="alert"
            className="flex items-center justify-between gap-4 rounded-xl border border-rose-500/40 bg-rose-500/10 px-4 py-3 text-sm text-rose-200"
          >
            <span>{errorNotice.reason}</span>
            <button
              type="button"
              onClick={clearError}
              className="text-xs text-rose-300 hover:text-rose-100"
            >
              关闭
            </button>
          </div>
        )}

        <div className="grid grid-cols-1 gap-6 lg:grid-cols-12">
          {/* Members List */}
          <section className="rounded-2xl border border-stone-800 bg-stone-900/90 p-6 lg:col-span-7">
            <div className="flex items-center justify-between border-b border-stone-800 pb-3">
              <h2 className="text-base font-semibold text-stone-100">
                已入座真人（{room.members.length} / {room.max_humans}）
              </h2>
              <span className="text-xs text-stone-400">
                首个入房者为房主，离开自动顺延
              </span>
            </div>

            <ul data-testid="member-list" className="mt-4 space-y-2.5">
              {room.members.map((member) => {
                const isSelf = member.member_id === myMemberId;
                return (
                  <li
                    key={member.member_id}
                    data-testid={`member-row-${member.nickname}`}
                    className="flex items-center justify-between gap-3 rounded-xl border border-stone-800 bg-stone-950/70 px-4 py-3"
                  >
                    <div className="flex items-center gap-2.5">
                      <span
                        className={`h-2.5 w-2.5 rounded-full ${
                          member.online ? "bg-emerald-400" : "bg-stone-600"
                        }`}
                      />
                      <span className="font-medium text-stone-100">
                        {member.nickname}
                      </span>
                      {isSelf && (
                        <span className="rounded bg-stone-800 px-1.5 py-0.5 text-[11px] text-stone-300">
                          我
                        </span>
                      )}
                      {member.is_host && (
                        <span
                          data-testid="host-badge"
                          className="rounded-full bg-amber-500/20 px-2.5 py-0.5 text-xs font-medium text-amber-300 ring-1 ring-amber-500/40"
                        >
                          房主
                        </span>
                      )}
                      <span
                        className={`rounded-full px-2 py-0.5 text-xs ${
                          member.online
                            ? "bg-emerald-500/10 text-emerald-300"
                            : "bg-stone-800 text-stone-400"
                        }`}
                      >
                        {member.online ? "在线" : "离线"}
                      </span>
                    </div>

                    <div className="flex items-center gap-2">
                      {isHost && !isSelf && member.online && (
                        <button
                          data-testid="transfer-host-btn"
                          type="button"
                          onClick={() => transferHost(member.member_id)}
                          className="rounded-lg border border-amber-500/40 bg-amber-500/10 px-2.5 py-1 text-xs font-medium text-amber-200 transition hover:bg-amber-500/20"
                        >
                          转让房主
                        </button>
                      )}
                      {isHost && !isSelf && !member.online && (
                        <button
                          data-testid="kick-member-btn"
                          type="button"
                          onClick={() => kickOfflineMember(member.member_id)}
                          className="rounded-lg border border-rose-500/40 bg-rose-500/10 px-2.5 py-1 text-xs font-medium text-rose-200 transition hover:bg-rose-500/20"
                        >
                          移除离线
                        </button>
                      )}
                    </div>
                  </li>
                );
              })}
            </ul>
          </section>

          {/* Right Column: Settings & Host Takeover */}
          <div className="space-y-6 lg:col-span-5">
            <section
              data-testid="settings-panel"
              className="rounded-2xl border border-stone-800 bg-stone-900/90 p-6"
            >
              <div className="flex items-center justify-between border-b border-stone-800 pb-3">
                <h2 className="text-base font-semibold text-stone-100">
                  房间配置
                </h2>
                <span className="text-xs text-stone-400">
                  {isHost ? "房主可修改" : "仅房主可修改"}
                </span>
              </div>

              <form onSubmit={handleSaveSettings} className="mt-4 space-y-4">
                <div>
                  <label
                    htmlFor="setting-ai-preset"
                    className="block text-xs font-medium text-stone-300"
                  >
                    AI 预设档位
                  </label>
                  <select
                    id="setting-ai-preset"
                    data-testid="setting-ai-preset"
                    disabled={!isHost}
                    value={aiPreset}
                    onChange={(e) => setAiPreset(e.target.value as AiPreset)}
                    className="mt-1.5 w-full rounded-lg border border-stone-700 bg-stone-950 px-3 py-2 text-sm text-stone-100 disabled:opacity-60"
                  >
                    {(Object.keys(AI_PRESET_LABELS) as AiPreset[]).map((key) => (
                      <option key={key} value={key}>
                        {AI_PRESET_LABELS[key]}
                      </option>
                    ))}
                  </select>
                </div>

                <div className="grid grid-cols-2 gap-3">
                  <div>
                    <label
                      htmlFor="setting-ai-max-think"
                      className="block text-xs font-medium text-stone-300"
                    >
                      AI 最大思考 (ms)
                    </label>
                    <input
                      id="setting-ai-max-think"
                      data-testid="setting-ai-max-think"
                      type="number"
                      min={100}
                      max={30000}
                      step={100}
                      disabled={!isHost}
                      value={aiMaxThinkMs}
                      onChange={(e) => setAiMaxThinkMs(e.target.value)}
                      className="mt-1.5 w-full rounded-lg border border-stone-700 bg-stone-950 px-3 py-2 text-sm text-stone-100 disabled:opacity-60"
                    />
                  </div>

                  <div>
                    <label
                      htmlFor="setting-ai-step-delay"
                      className="block text-xs font-medium text-stone-300"
                    >
                      AI 步进间隔 (ms)
                    </label>
                    <input
                      id="setting-ai-step-delay"
                      data-testid="setting-ai-step-delay"
                      type="number"
                      min={0}
                      max={5000}
                      step={50}
                      disabled={!isHost}
                      value={aiMinStepDelayMs}
                      onChange={(e) => setAiMinStepDelayMs(e.target.value)}
                      className="mt-1.5 w-full rounded-lg border border-stone-700 bg-stone-950 px-3 py-2 text-sm text-stone-100 disabled:opacity-60"
                    />
                  </div>
                </div>

                <div className="rounded-xl border border-stone-800 bg-stone-950/60 p-3">
                  <label className="flex items-center gap-2 text-xs font-medium text-stone-200">
                    <input
                      data-testid="setting-human-timeout-enabled"
                      type="checkbox"
                      disabled={!isHost}
                      checked={timeoutEnabled}
                      onChange={(e) => setTimeoutEnabled(e.target.checked)}
                      className="h-4 w-4 accent-amber-500"
                    />
                    开启真人单步超时上限（秒）
                  </label>
                  {timeoutEnabled && (
                    <input
                      data-testid="setting-human-timeout-secs"
                      type="number"
                      min={10}
                      max={300}
                      disabled={!isHost}
                      value={timeoutSecs}
                      onChange={(e) => setTimeoutSecs(e.target.value)}
                      className="mt-2 w-full rounded-lg border border-stone-700 bg-stone-950 px-3 py-1.5 text-sm text-stone-100 disabled:opacity-60"
                    />
                  )}
                </div>

                {isHost && (
                  <button
                    data-testid="save-settings-btn"
                    type="submit"
                    className="w-full rounded-xl bg-amber-500 px-4 py-2.5 text-sm font-semibold text-stone-950 transition hover:bg-amber-400"
                  >
                    保存并同步配置
                  </button>
                )}
              </form>
            </section>

            {/* Anti-lockout Host Takeover */}
            {!isHost && !supersededNotice && (
              <section
                data-testid="takeover-panel"
                className="rounded-2xl border border-stone-800 bg-stone-900/90 p-6"
              >
                <h2 className="text-base font-semibold text-stone-100">
                  房主防锁死接管
                </h2>
                <p className="mt-1 text-xs text-stone-400">
                  若原房主掉线失联，可通过本机环回地址或服务端启动时打印的一次性口令强接房主。
                </p>

                {isLoopback && (
                  <button
                    data-testid="localhost-takeover-btn"
                    type="button"
                    onClick={() => takeoverHost(null)}
                    className="mt-4 w-full rounded-xl border border-amber-500/40 bg-amber-500/15 px-4 py-2 text-sm font-medium text-amber-200 transition hover:bg-amber-500/25"
                  >
                    本机免口令接管房主
                  </button>
                )}

                <form
                  onSubmit={handlePasscodeTakeover}
                  className="mt-4 flex gap-2"
                >
                  <input
                    data-testid="passcode-input"
                    type="text"
                    value={passcodeInput}
                    onChange={(e) => setPasscodeInput(e.target.value)}
                    placeholder="输入一次性接管口令"
                    className="min-w-0 flex-1 rounded-lg border border-stone-700 bg-stone-950 px-3 py-2 font-mono text-sm text-stone-100 placeholder:font-sans placeholder:text-stone-500"
                  />
                  <button
                    data-testid="passcode-takeover-btn"
                    type="submit"
                    className="shrink-0 rounded-lg bg-stone-700 px-3.5 py-2 text-xs font-semibold text-stone-100 transition hover:bg-stone-600"
                  >
                    口令接管房主
                  </button>
                </form>
              </section>
            )}
          </div>
        </div>
      </div>
    </main>
  );
}
