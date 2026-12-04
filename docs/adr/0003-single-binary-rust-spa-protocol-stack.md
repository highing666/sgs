# 单二进制 Rust (axum) 托管 React 19 SPA 与 ts-rs 协议契约

v1 联机服务采用单个 Rust 二进制（`axum`）在同一端口同时托管前端静态资源与 JSON over WebSocket 通信，默认监听 `[::]` IPv4/IPv6 双栈且不引入数据库（进行中房间纯内存运行，终局回放自动落盘为本地 JSON 文件）；前端选用 React 19 + TypeScript + Vite + Tailwind CSS v4 + Zustand，并由 Rust 侧 `ts-rs` 自动导出 `serde` 协议类型作为唯一真相源。此架构将 Mac 局域网开服成本压至单命令启动，同时确保 v2 前置 Caddy/Nginx 接入公网 IPv6 与阿里云域名 DDNS 时网络层与前端协议代码零重构。

## Considered Options

- **前后端独立部署 + SSR 框架（如 Next.js）+ SQLite**：引入额外 Node 运行时与数据库迁移成本，与「无账号体系、单机 Mac 局域网随开随玩」的轻量定位冲突。
- **二进制协议（Protobuf / MessagePack）**：省带宽但增加跨语言代码生成工具链与抓包调试成本；8 人局单帧 `PlayerView` JSON 仅 3～6 KB，带宽远非瓶颈。
- **单二进制 `axum` + React 19 SPA + `ts-rs` + 零数据库 JSON 回放归档（采纳）**：开发迭代快、类型安全端到端贯通、局域网与未来公网 IPv6/TLS 部署路径一致。

## Consequences

- 前后端共用仓库工作区，构建流水线须包含「Rust 导出 TS 类型 → 前端类型检查与打包」环节，保证协议变更在编译期暴露。
- 进行中的对局不落盘持久化，若 Mac 服务端进程异常崩溃则当局状态丢失；已完结对局均自动归档为独立 JSON `Replay` 文件，可直接用于复盘或 Golden Scenarios 回归测试。
- WebSocket 同步采用全量 `PlayerView` 快照加增量可读事件流，放弃复杂客户端增量 patch 状态机，以极低带宽换取断线重连与状态一致性的绝对可靠。
