# 02. Rust 核心规则引擎（`sgs-core`）规格

`sgs-core` 是整个系统的规则真值与模拟热路径内核。严格遵循 [ADR-0004](../adr/0004-explicit-continuation-stack-and-copy-game-state.md) 与 [ADR-0005](../adr/0005-command-sourced-replay-and-semantic-actions.md)。

---

## 1. 隔离边界与依赖约束

- **零 I/O、零异步**：严禁依赖 `tokio`、网络库、文件系统、系统时钟（`std::time::SystemTime`）与非确定性随机源（`StdRng`/`SmallRng`/`thread_rng`）。
- **允许依赖**：极简纯计算依赖——`serde`、`rand_core`、`rand_chacha`（固定具名 `ChaCha8Rng`）、可选 `ts-rs` feature（仅用于导出前后端协议类型）。
- **单一真相源**：规则校验、信息隔离投影（`PlayerView`）、跨席盲选映射（`HiddenHandSlot`）与 ISMCTS 状态确定化（`determinize`）全部内聚于 `sgs-core`，供 `sgs-server`、`sgs-ai` 与 `sgs-sim` 共享，彻底消除联机与 AI 口径漂移。

---

## 2. 执行模型与零堆分配 `Copy` 状态（见 ADR-0004）

### 2.1 去函数化显式延续栈（Explicit Continuation Stack）

- 将所有可嵌套、可挂起、可中断的规则流程编码为纯数据 `enum Frame`，存入编译期定长栈 `FixedVec<Frame, 64>`（位于 `GameState` 内部）：
  - 回合/阶段帧（`TurnFrame` / `PhaseFrame`）
  - 卡牌使用与多目标结算帧（`CardUseFrame` / `TargetResolveFrame`）
  - 无懈可击多层嵌套帧（`NullifyFrame`）
  - 伤害与铁索连环快照帧（`DamageFrame` / `ChainResolveFrame`）
  - 濒死求桃帧（`DyingFrame`）
  - 判定与同窗改判帧（`JudgeFrame` / `RetrialFrame`）
  - 拼点、牌区批量移动与通用时机窗口帧（`PindianFrame` / `MoveCardsFrame` / `TriggerWindowFrame`）
- **同步步进主循环**：`step_until_decision(&mut state, &mut sink)` 持续弹栈/推进帧状态，直到遇到以下两种结果之一即刻返回 `StepOutcome`：
  1. `NeedDecision(Prompt)`：当前挂起等待唯一活跃席位提交合法 `Action`；
  2. `Finished(MatchResult)`：胜负已分或触达 200 回合安全阀 `DrawByTurnLimit`。
- **绝不使用 Rust `async`/`await` 或有栈协程**，保证在任意嵌套深度（例如无懈嵌无懈、濒死触发铁索传导后再濒死）都能以纳秒级按字节 `Copy` 克隆出完整可分叉的 `GameState`。

### 2.2 紧凑 `Copy` POD `GameState`（目标体积 ~6–8 KB）

- 全部实体采用定长整数句柄：`Seat(u8)`（`0..8`）、`CardId(u8)`（`0..160`）、`GeneralId(u8)`（`0..32`）、`SkillId(u16)`。
- 所有内部容器使用定长数组或栈上定长列表 `FixedVec<T, N>`，无任何 `Vec`/`HashMap`/`String` 堆分配。
- `GameState` 实现 `Copy + Clone`，在 Apple M1 Pro 单核支持纳秒级 `clone()` 供 `sgs-ai` 高频模拟。

### 2.3 7 大严格互斥牌区与 160 牌全局守恒

160 张实体牌由单源真值位置表唯一归属于以下 7 大互斥牌区之一：

1. `DrawPile`（摸牌堆，有序）
2. `DiscardPile`（弃牌堆，有序）
3. `Processing Zone`（处理区，暂存使用/打出/判定/拼点中的实体牌）
4. `Hand(Seat)`（手牌区）
5. `Equipment Zone(Seat, EquipSlot)`（装备区 4 槽位：武器/防具/进攻马/防御马）
6. `Judge Zone(Seat)`（判定区，LIFO 有序且携带 `virtual_as` 逻辑牌名）
7. `Special Pile(Seat, SpecialPileKind)`（武将牌上牌区，如界陆逊【谦逊】扣置手牌，遵循各自可见性规则）

**统一牌移动管线（`MoveCards`）**：

- 一切牌区变更均通过统一 `MoveCards` 批次结构携带 `MoveReason`（使用/打出/弃置/获得/判定/拼点/重铸/置入特殊区等）与来源牌区信息；
- 在触发 `BeforeCardsMove` 时机后，对批次内**每张牌强制执行二次归属校验**（若该牌在 `BeforeCardsMove` 期间已被其他技能截获移走，则自动跳过该张牌，防止幽灵复制或误移）；
- 在 `debug_assertions` 及所有测试/回归模式中，每次 `apply_action` 后强制断言 **160 张实体牌精确守恒（无重复、无失踪、总计恒为 160）**。

### 2.4 `Virtual Card` 与零缓存纯函数派生属性

- 物理牌区仅存放实体 `CardId`；`Virtual Card` 仅作为轻量值类型 `CardPlay`（携带逻辑牌名、颜色/花色、点数、来源 `SkillId` 与底层 `FixedVec<CardId, 4>`）存在于动作、延续帧和判定区槽位中。
- 以下全部派生属性均通过**无缓存纯函数按需实时计算**，绝不在 `GameState` 内维护易漂移的缓存字段：
  - 席位间距离（结合存活座次、-1/+1 马、界马超【马术】）；
  - 攻击范围（武器射程与距离关系）；
  - 手牌上限（基础体力、界周瑜【英姿】、袁绍【血裔】、界黄月英【集智】本回合增量、界甄姬【洛神】本回合免计牌掩码）；
  - 出【杀】次数限制与目标合法性（【空城】、【帷幕】、【奇才】、封非锁定技掩码）；
  - 虚拟牌颜色与点数（如【丈八蛇矛】两红/两黑/一红一黑无色规则）。
- `GameState` 仅保存原子事实标志与紧凑位图（如 `u8` 席位掩码、`[u64; 3]` 160 牌集掩码）。

### 2.5 零开销泛型 `EventSink`

```rust
pub trait EventSink {
    fn emit(&mut self, event: GameEvent);
}
```

- **热路径（ISMCTS 与无头快速模拟）**：注入零大小类型 `NoopSink`，经 Rust 单态化在编译期完全擦除事件构造与分支开销；
- **联机服务、复盘与测试断言**：注入 `RecordingSink`，产出结构化、可本地化渲染的增量 `GameEvent` 流。

---

## 3. 静态枚举技能分派、三段式 `TriggerWindow` 与无 `panic` 中断

### 3.1 静态枚举 `SkillId` 与声明式元数据表

- 全部 32 武将技能、装备技能与规则技统一枚举于 `SkillId`，绝不使用 `Vec<Box<dyn Skill>>` 或运行时脚本引擎。
- 静态常量表 `SKILL_META[SkillId]` 声明：
  - 监听的 `Timing` 位掩码（`u64`/`u128`）；
  - 优先级桶（`GeneralSkill > EquipmentSkill > RuleSkill`）；
  - 特性标志：`is_locked`（`Locked Skill`）、`is_limited`（`Limited Skill`）、`is_lord`（`Lord Skill`）。
- 运行时通过静态 `match` 分派至按势力组织的纯函数模块（`skills/wei.rs`、`skills/shu.rs`、`skills/wu.rs`、`skills/qun.rs`、`skills/equip.rs`），享受编译器穷尽检查与激进内联。

### 3.2 三段式 `TriggerWindow` 排序

每抵达一个 `Timing` 节点，按严格三段执行：

1. **前段静默刷新**：刷新无交互的被动规则事实；
2. **主体有序结算**：按 `优先级桶（武将 > 装备 > 规则） × 基准席位起按 Seat Order` 扫描命中技能：
   - 命中 `Locked Skill`：自动顺序结算，不发交互 `Prompt`；
   - 同席同桶存在单个或多个可选非锁定技：向该席发单次 `ChooseTriggerSkill` `Prompt`（列齐所有当前合法技能 + `Pass`）；择一结算后返回窗口重评剩余可选技能，直至选 `Pass` 或穷尽；
3. **尾段刷新**：清理窗口瞬态标记。

### 3.3 无 `panic` 的 LIFO `Cleanup` 级联中断

- 当当前回合角色阵亡、伤害被防止（如【寒冰剑】）、锦囊被【无懈可击】抵消或触达 200 回合安全阀时，**严禁通过 `panic` 或跳过帧直接丢弃延续栈**；
- 统一将栈顶至目标边界帧标记 `interrupted = true`，主循环强制按 **LIFO 顺序**依次执行每一帧的 `Cleanup` 分支（确保 `Processing Zone` 实体牌可靠归入弃牌堆、临时增伤/封技标记按作用域清除、界陆逊【谦逊】扣置手牌在回合角色中途阵亡时仍可靠归还手牌）。

---

## 4. 动作空间、内核级信息隔离与确定性回放（见 ADR-0005）

### 4.1 语义原子动作与仅信息揭示拆分

- **单条结构化 `Action`**：所有无中间信息揭示的批量选择（如【制衡】弃牌集、【观星】顶底排布、【弃牌阶段】弃牌集、【仁德】给牌目标与张数、【缔盟】双目标与弃牌集）统一建模为单条语义原子 `Action`，防止打碎为微步稀释 ISMCTS 树深。
- **多步 `Prompt` 拆分边界**：仅在存在中间信息揭示或他人插结时拆分（如【顺手牵羊】/【过河拆桥】先选目标再选区/槽位、【反间】先亮牌再由目标二选一、【拼点】双暗扣再揭晓、【遗计】先摸 2 张看见牌面再分牌）。
- **双接口区分**：
  - `validate_action(&state, &prompt, &action) -> Result<(), ActionError>`：对**所有窗口（含组合爆炸窗口）**提供 100% 精确规则合法性校验；
  - `legal_actions(&state, &prompt, &mut out)`：用于有限分支窗口的合法动作枚举；组合爆炸窗口通过 `Prompt` 元信息标明，由 `sgs-ai` 专用 Top-K 候选生成器产出经 `validate_action` 校验的候选集。

### 4.2 信息隔离投影与 `determinize`

- **`project_view(&state, viewer_seat) -> PlayerView`**：
  - 严禁向任何 `viewer_seat` 暴露他席暗置手牌的真实 `CardId`、摸牌堆序列、他人隐藏 `Role` 及不可见的 `Special Pile` 卡牌；
  - 阵亡玩家在 `Finished` 前视同公共观察者，仅见公开状态；
  - 盲选他人暗手牌统一由 `state.rng` 确定性洗牌生成无语义 `HiddenHandSlot(u8)` 映射，待 `PickZoneCard` 提交后由内核安全还原真实 `CardId`。
- **`determinize(&state, viewer_seat, sampled_roles, neg_evidence_weights, &mut sim_rng) -> GameState`**：
  - 固定 `viewer_seat` 的全部已知公开/私有信息，将全部未知实体牌（他席手牌 + 摸牌堆 + 不可见特殊牌区）依据传入的轻量手牌负证据权重重新加权洗牌分配，并填入采样的隐藏 `Role` 排列，同时重设 `state.rng` 防止模拟偷看未来牌序。

### 4.3 `ChaCha8Rng` 与命令溯源 `Replay`

- 对局内全部随机性（身份座次分配、选将发池、洗牌、盲选槽位洗牌）均由 `GameState` 内嵌的 `ChaCha8Rng` 驱动；ISMCTS 外部 determinization 可使用独立的 `Xoshiro256PlusPlus`。
- `Replay` JSON 数据结构（唯一真相源）：
  - `engine_version: String`、`ruleset_id: String`（跨规则版本变更须递增）
  - `initial_seed: u64`
  - `match_config: MatchConfig`
  - `draft_picks: [GeneralId; 8]`（主公 + 按 `Seat Order` 归档的 7 席选将结果）
  - `actions: Vec<RecordedAction>`（有序 `(prompt_id, seat, action)`）
  - `final_state_hash: u64`（可选每隔 N 步记录检查点 `checkpoint_hashes`）
  - `result: MatchResult`
- `state.state_hash() -> u64`：跨平台稳定哈希（如固定密钥 SipHash / FNV-1a / BLAKE3 截断，**严禁依赖 `std::collections::hash_map::DefaultHasher`**），覆盖全部规则有效状态与 `ChaCha8Rng` 内部游标。

---

## 5. `sgs-core` 对外同步原语契约

1. `GameState::new_match(config: MatchConfig, seed: u64) -> GameState`
2. `ScenarioBuilder::new(seed: u64)`（专供 Golden Scenarios、40 题战术题库与调试构造任意合法残局）
3. `step_until_decision(&mut state, &mut sink) -> StepOutcome`
4. `validate_action(&state, &prompt, &action) -> Result<(), ActionError>`
5. `apply_action(&mut state, action: Action, &mut sink) -> Result<(), ActionError>`
6. `legal_actions(&state, &prompt, &mut out)`
7. `project_view(&state, viewer: ViewerScope) -> PlayerView` / `project_god_view(&state) -> GodView`
8. `determinize(&state, viewer: Seat, sampled_roles: [Role; 8], neg_weights: &HandNegEvidence, rng: &mut impl RngCore) -> GameState`
9. `state.state_hash() -> u64` 与 `Replay::verify_and_replay(&self) -> Result<ReplayTrace, ReplayError>`
