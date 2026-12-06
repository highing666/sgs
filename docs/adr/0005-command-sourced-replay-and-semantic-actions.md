# 采用 ChaCha8 命令溯源回放、语义原子动作与内核级信息隔离

`GameState` 内嵌固定具名 `ChaCha8Rng` 驱动全流程随机性，确定性 `Replay` 以命令溯源（`engine_version` + `ruleset_id` + `initial_seed` + 选将记录 + 有序 `Action` 序列 + `state_hash` 校验和）为唯一真相源；动作空间采用「语义原子动作 + 仅在中间信息揭示或他人插结时拆分多步 `Prompt`」，并区分全量规则校验 `validate_action` 与有限窗口枚举 `legal_actions`；同时将 `PlayerView` 投影、暗牌盲选随机槽位（`HiddenHandSlot`）与 ISMCTS `determinize` 全部下沉至 `sgs-core` 统一维护。此举避免回放文件膨胀及前后端/AI 各自维护信息隔离导致的泄密或状态漂移，同时防止组合操作打碎微步而污染 ISMCTS 树深度。

## Considered Options

- **录制服务端→客户端 UI 事件/协议流作为回放**：便于前端直接播放动画，但文件冗长、与规则内核解耦后易发生状态漂移，且无法用于引擎回归差分与中途接管模拟。
- **将所有选牌/选目标操作打碎为单步微交互 `Prompt`**：单步分支因子小，但会把【制衡】、【弃牌】等操作拆成大量顺序等价路径，拉深并稀释 ISMCTS 统计，同时增加前端往返交互摩擦。
- **在 `sgs-server` 与 `sgs-ai` 中分别实现信息裁剪与暗牌映射**：易出现联机前端防作弊规则与 AI 观察空间口径不一致的隐蔽漏洞。
- **`ChaCha8Rng` 命令溯源 + 语义原子动作 + 信息隔离下沉 `sgs-core`（采纳）**：联机前端、AI 搜索、无头自博弈与 Golden Scenarios 共用同一套无作弊动作空间与 100% 比特级确定性复现契约。

## Consequences

- 跨版本升级 `sgs-core` 规则或动作枚举时需显式递增 `engine_version` / `ruleset_id`，以标明历史 `Replay` 的兼容边界。
- 对【制衡】、【观星】、【弃牌阶段】等组合数爆炸窗口，`validate_action` 仍接受任意合法结构化 `Action`，而 `sgs-ai` 需通过专用候选生成器做结构化动作裁剪（不得直接暴力全枚举）。
- `sgs-server` 无需单独维护盲选槽位映射表，直接透传内核 `PlayerView` 与 `Prompt`，由 `ts-rs` 导出端到端协议类型。
- **M3 并行 `OthersPick` 选将例外说明**：为缩短局域网联机选将等待，在 `Drafting` 阶段二（`OthersPick`）期间，`sgs-server` 经由内核只读查询 `draft_other_pool` 向各非主公席位并行下发其专属 3 选池 `Prompt` 与公开 `locked_seats` 位图，并在服务端缓存各席秘密提交的 `PickGeneral`；待全部 7 个非主公席位锁定后，服务端再按确定性 `Seat Order`（`Seat(1)..Seat(7)`）依次提交至 `sgs-core` 与 `ReplayRecorder`。由此保证命令溯源 `Replay` 档案及 `sgs-core` 内核状态机仍严格保持单决策序贯与 100% 比特级确定性。
- **单快照内核合法性提示契约**：`PlayPhase` 的 `UsableSkillHint` 与 `RespondCard`（含合法手牌、转化技能、`RespondReason`）以及 `SeatPublicView`（`hand_cards_banned`、`max_hand_size`）均由 `sgs-core` 在单帧 `PlayerView` 中权威计算下发（含少数动态规则如【缔盟】手牌差与距离无视的结构化约束），且静态武将结构目录随 `ts-rs` 契约一并导出；客户端与 `sgs-ai` 严禁另行维护影子规则表，也不引入多步往返合法性查询 RPC。
