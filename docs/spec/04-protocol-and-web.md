# 04. 局域网联机服务、通信协议与现代 Web 牌桌规格

本规格整合 [ADR-0002](../adr/0002-server-authoritative-player-view-isolation.md)、[ADR-0003](../adr/0003-single-binary-rust-spa-protocol-stack.md) 与最终交互原型验证结论（归档于抛弃型分支 `prototype/tabletop-protocol`）。

---

## 1. 服务端部署与房间治理（`sgs-server`）

### 1.1 单二进制同端口托管与 IPv6 双栈

- **单二进制运行**：单个 Rust `axum` 进程在同端口提供静态 SPA 资源、WebSocket 长连接（`/ws`）与复盘 HTTP API（`/api/replay/*`）。
- **静态资源嵌入**：生产构建使用 **`rust-embed`** 将 `web/dist` 编译期直接打入 `sgs-server` 二进制（同时保留 `--web-dir <path>` 命令行覆盖开关便于调试）；开发期由 Vite 开发服务器代理 `/ws` 与 `/api`。
- **网络监听与 v2 公网留口**：默认绑定 `[::]:<port>`（同时开启 IPv4/IPv6 双栈），局域网支持 `http://<mac>.local:<port>`（macOS Bonjour）或局域网 IP 访问；前端按当前页面协议自动推导相对路径 `ws://` / `wss://`，确保 v2 前置 Caddy/Nginx 接入公网 IPv6 与阿里云域名 DDNS 时网络层零修改。
- **零数据库与本地回放归档**：v1 无数据库，房间与进行中对局纯内存运行；每局进入 `Finished` 后自动将命令溯源 `Replay` JSON 落盘至本地 `replays/` 目录。

### 1.2 单服单活跃房间四态生命周期

内部保留 `RoomId` 边界便于 v2 多桌扩展，v1 对外提供单活跃 `Room`，免账号输入房内唯一昵称即可入座：

1. **`Lobby`**：真人入座、房主配置高层参数（AI 预设档位 `Fast`/`Standard`/`Master`、单步最大思考时长、AI 最小展示步进间隔〔默认约 500 ms，仅作用于联机层，无头评测绕过〕、可选真人步时开关、移除离线成员）；开局空位由 AI 自动补满 8 席并随机分配座次与身份。
2. **`Drafting`**：两阶段秘密选将——先 `LordPick`（主公 5 选 1 明置），再 `OthersPick`（其余 7 席并行互不重复 3 选 1 暗选，客户端仅见自身 3 选池与 `locked_seats`），全员选毕按 `Seat Order` 归档回放并统一亮将发 4 张起始手牌。
3. **`Playing`**：严格按 `Seat Order` 序贯推进；支持房主二次确认「中止对局回到 `Lobby`」。
4. **`Finished`**：统一揭晓全部 8 席真实身份、自动落盘 `Replay` JSON、开放上帝视角 ↔ 单席视角复盘与文件导出，并提供房主一键「再来一局」（保留在线真人与配置回到 `Lobby`）。

### 1.3 `SessionToken` 重连、托管与防锁死

- **会话重连**：首次入房由服务端签发不可预测随机 `SessionToken` 存浏览器 `localStorage`，刷新或断网重连自动恢复原席位与当前 `Prompt`；同 token 新标签页连接时自动踢掉旧连接（最新连接胜出）。
- **防卡桌与托管**：默认无硬性真人步时倒计时（保留房主可选开关），通过**房主手动将任意真人席位切为「AI 托管」**防止卡桌；托管期间 `sgs-ai` 通过重放公开事件流瞬间冷启动无缝接管；本人重连后可一键接回控制权。
- **防房主锁死**：首名入房真人为房主，支持主动转让与离房顺延；另支持 **Mac 本机（`localhost` 或启动终端打印的一次性管理口令）强制接管房主**。
- **无局中观战**：满 8 人或对局进入 `Drafting`/`Playing` 后，拒绝未持有效 `SessionToken` 的新连接。

---

## 2. 通信协议与严格零泄密 Schema（`ts-rs` 单一真相源）

Rust 侧 `serde` 判别联合类型为唯一真相源，通过 `ts-rs` 导出 TypeScript 类型至 `web/src/generated/protocol.ts`，由 CI 与 `make gen-ts` 保证零漂移。

### 2.1 WebSocket 消息封包

- **`ServerMessage`**：
  - `RoomSnapshot { room: RoomPublicState }`
  - `GameFrame { view: PlayerView, events: Vec<GameEvent> }`（全量 `PlayerView` 快照约 3–6 KB + 本步增量可读事件流，断线重连与正常推进复用同一路径）
  - `ActionRejected { prompt_id: u64, reason: String }`（客户端提交经「席位归属 + `prompt_id` 精确匹配 + `sgs-core::validate_action`」三重校验，过期/重复提交结构化拒绝且不改状态）
  - `ReplayReady { match_id: String, replay_id: String }`
- **`ClientMessage`**：
  - `JoinRoom { nickname: String, session_token: Option<String> }`
  - `SubmitAction { prompt_id: u64, action: Action }`
  - `RoomControl(RoomControlCmd)`（修改房间设置、开局、中止、再来一局、切换席位 AI 托管、接回控制权、转让/本机接管房主）

### 2.2 `PlayerView` 严格零泄密契约（见 ADR-0002）

- **公共字段**：`match_id`、`frame_seq`、`turn_count`（`0..=200`）、`round`、`status`（`Drafting | Playing | Finished`）、`active_turn_seat`、`active_phase`、`draw_pile_count`（**仅计数，绝不发牌堆数组**）、`discard_pile_count`、`discard_pile_top`、`processing_zone`（实体牌 + `virtual_as` 虚拟牌表达）。
- **`active_decision`**：`Option<{ seat, prompt_id, prompt_label }>`——仅指示当前唯一活跃决策席位与公共阶段语义，**绝不包含 `is_ai`、AI 思考进度或对手私有候选动作**。
- **`seats: [SeatPublicView; 8]`**（严格按 `Seat Order` `0..7`）：
  - `hp` / `max_hp`、`hand_count`（**永不携带他席手牌 `CardId`**）、`equips`（4 槽位明牌）、`judge_zone`（LIFO 明牌含 `virtual_as`）、`special_piles`（暗置牌区 `visible_cards: None` 仅计数）、`chained` / `turned_over` / `drunk` / `skills_sealed`；
  - `role: Option<Role>`（仅主公、自身、已阵亡角色或 `Finished` 后非空）；
  - 服务端由 `sgs-core` 纯函数预计算的 `distance_from_me` 与 `in_my_attack_range`（杜绝前端重算距离产生口径漂移）。
- **私有字段**：`viewer_seat`、`my_role`、`my_hand: Vec<CardView>`（阵亡后在 `Finished` 前置空，禁止提前上帝视角防报牌）、`my_prompt: Option<Prompt>`（仅当前唯一活跃决策席位非空）。

### 2.3 11 类 `Prompt` 与对应语义原子 `Action`

完整覆盖 32 武将与 160 张军争牌全部交互：

1. `DraftLord` / `DraftOther` → `PickGeneral { general_id }`
2. `PlayPhase`（携带 `playable_cards` 合法目标/两段目标/重铸提示，以及 `usable_skills` 且每项标注 `source: "General" | "Equipment"` 与可选 `equip_slot`） → `UseCard`（含 `as_card`/`recast`）| `UseActiveSkill` | `EndPlayPhase`
3. `RespondCard`（区分 `Use` / `Respond` / `Discard`，携带 `nullify_ctx` 无懈嵌套层数与当前有效态、`dying_ctx` 濒死需桃数与酒许可） → `SubmitResponse` | `Pass`
4. `ChooseZoneCard`（跨席盲选零泄密：手牌区仅发无语义随机槽位 `hand_slots: Vec<HiddenHandSlot>`，装备/判定区发明牌 `CardView`） → `PickZoneCard`
5. `GuanxingArrange`（【观星】牌堆顶/底排序） → `SubmitGuanxing { top, bottom }`
6. `DistributeCards`（【遗计】等按牌分配） → `SubmitDistribution { assignments }`
7. `SelectCards`（弃牌阶段、拼点、多选弃牌等） → `ConfirmCards` | `Pass`
8. `SelectTargets`（触发技选目标：【流离】、【放逐】、【节命】、【连营】等） → `ConfirmTargets` | `Pass`
9. `ChooseTriggerSkill`（同时机同桶多可选非锁定技窗口） → `TriggerSkill` | `Pass`
10. `ChooseOption`（【反间】二选一、【雌雄双股剑】、【乱武】、追杀确认等） → `SelectOption`

---

## 3. 现代 Web 前端技术栈与环形牌桌规范（`web/`）

### 3.1 技术栈

- **React 19 + TypeScript + Vite + Tailwind CSS v4 + Zustand**，包管理器使用本机零额外安装的 **`npm`**（锁定 `package-lock.json`）。

### 3.2 8 人经典环形牌桌与交互规范（原型冻结版）

- **布局形态**：**经典环形牌桌 + 右侧常驻实时战报栏**（上 3 席 + 左 2 席 + 右 2 席 + 底部本席手牌与控制区，中央为 `Processing Zone` / 牌堆计数 / `Prompt` 操作提示栏）。
- **全席位等尺寸等结构卡片**：所有 8 个席位卡片采用统一尺寸与信息排版模板，不按方位维护异构布局，提升全局扫盘一致性并压低前端复杂度。
- **桌面横屏优先（v1 边界）**：v1 聚焦桌面横屏视图，**不做手机竖屏独立响应式布局**（手机用户横屏直连游玩）。
- **战斗界面去 AI 化**：牌桌战斗画面**不显示「AI / 真人」徽章，也不显示「AI 思考中」条幅**，仅统一高亮当前活跃决策席位，还原高手同台博弈的纯粹感（断线状态与手动 AI 托管管理统一收口于房间治理菜单）。
- **装备主动技直挂装备槽位**：【丈八蛇矛】等可主动发动的装备技，依据 `UsableSkillHint { source: "Equipment", equip_slot }` 直接在装备区对应槽位高亮点击触发，不与武将技能混排。
- **状态视觉化**：`Chained`（横置）与 `Turned Over`（翻面）以直观视觉形态（如横置色带/铁链边饰、翻面暗背斜纹遮罩）呈现，辅以简短文字提示。
- **全端纯点击零拖拽**：手牌点选 → 合法目标高亮（支持【借刀杀人】两段有序点选与【铁索连环】直接重铸）→ 确认/取消；【观星】排序与【遗计】分牌均以纯点击按钮原子提交。

---

## 4. 服务端原生复盘 HTTP API 与复盘播放器

为避免引入 WASM 双目标编译链，复盘重放由 **`sgs-server` 调用原生 Rust `sgs-core`** 完成，并采用「一次加载索引 + 按帧拉取视图」避免单次传输数 MB 冗余快照：

- **`POST /api/replay/load`**：
  - 请求体支持 `{ "match_id": "..." }`（直接加载刚完结或本地 `replays/` 存档）或 `{ "replay": <Replay JSON> }`（用户前端上传本地回放文件）；
  - 服务端使用 `sgs-core` 完整确定性重放并逐帧校验 `state_hash`，将重放结果缓存于有界内存 LRU（默认保留最近 **8 局**）；
  - 返回 `{ replay_id, summary, total_frames, hash_verified, events_index }`（全量战报条目及其对应帧号，驱动右侧战报栏与时间轴）。
- **`GET /api/replay/{replay_id}/frame/{idx}?view=god|seat:0..7`**：
  - 即时返回目标帧的上帝视角 `GodView`（亮明全 8 席身份与完整手牌）或指定席位 `PlayerView`（100% 复现当时该席位可见信息）、本帧事件与 `state_hash` 校验状态。
- **`GET /api/replay/{match_id}/download`**：下载标准命令溯源 `Replay` JSON 档案。
- **复盘播放器交互**：支持上帝视角 ↔ 任意单席视角一键切换、首帧 / 上一步 / 自动播放与暂停 / 下一步 / 末帧 / 时间轴滑块、点击右侧战报条目直接跳帧，以及实时展示 `state_hash` 确定性校验徽章。
