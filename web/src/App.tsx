import { useEffect } from "react";

import { useConnectionStore } from "./store/useConnectionStore";

export function App() {
  const status = useConnectionStore((s) => s.status);
  const health = useConnectionStore((s) => s.health);
  const lastMessage = useConnectionStore((s) => s.lastMessage);
  const fetchHealth = useConnectionStore((s) => s.fetchHealth);
  const connect = useConnectionStore((s) => s.connect);
  const sendPing = useConnectionStore((s) => s.sendPing);
  const disconnect = useConnectionStore((s) => s.disconnect);

  useEffect(() => {
    void fetchHealth();
    connect();
    return () => {
      disconnect();
    };
  }, [fetchHealth, connect, disconnect]);

  return (
    <main className="min-h-screen flex items-center justify-center p-8 bg-gradient-to-b from-stone-950 to-stone-900">
      <section className="w-full max-w-xl rounded-2xl border border-amber-500/20 bg-stone-900/90 p-8 shadow-2xl">
        <header className="flex items-center justify-between border-b border-stone-800 pb-4">
          <div>
            <h1 className="text-2xl font-semibold tracking-wide text-amber-300">
              三国杀 · 8 人军争
            </h1>
            <p className="mt-1 text-sm text-stone-400">
              M0 单二进制服务与 ts-rs 协议骨架
            </p>
          </div>
          <span
            className={`rounded-full px-3 py-1 text-xs font-medium ${
              status === "connected"
                ? "bg-emerald-500/15 text-emerald-300 ring-1 ring-emerald-500/40"
                : "bg-stone-800 text-stone-300 ring-1 ring-stone-700"
            }`}
          >
            WS: {status}
          </span>
        </header>

        <dl className="mt-6 grid grid-cols-2 gap-4 text-sm">
          <div className="rounded-lg bg-stone-950/70 p-4 border border-stone-800">
            <dt className="text-stone-400">服务健康检查</dt>
            <dd className="mt-1 font-mono text-stone-100">
              {health
                ? `${health.status} (v${health.version}, p${health.protocol_version})`
                : "未连接"}
            </dd>
          </div>
          <div className="rounded-lg bg-stone-950/70 p-4 border border-stone-800">
            <dt className="text-stone-400">最近服务端消息</dt>
            <dd className="mt-1 font-mono text-xs text-amber-200 break-all">
              {lastMessage ? JSON.stringify(lastMessage) : "等待握手..."}
            </dd>
          </div>
        </dl>

        <div className="mt-6 flex gap-3">
          <button
            type="button"
            onClick={sendPing}
            disabled={status !== "connected"}
            className="rounded-lg bg-amber-500 px-4 py-2 text-sm font-medium text-stone-950 transition hover:bg-amber-400 disabled:cursor-not-allowed disabled:opacity-40"
          >
            发送 Ping
          </button>
          <button
            type="button"
            onClick={() => void fetchHealth()}
            className="rounded-lg border border-stone-700 px-4 py-2 text-sm font-medium text-stone-200 transition hover:bg-stone-800"
          >
            刷新健康检查
          </button>
        </div>
      </section>
    </main>
  );
}
