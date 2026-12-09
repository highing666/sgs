# 05. 工程脚手架、测试验收门禁与分阶段实现里程碑

本规格定义仓库物理结构、本地/CI 门禁、黄金规则测试与战术题库体系，以及从零到 v1 可交付的 **M0–M5 垂直切片里程碑**。

---

## 1. 仓库目录结构与门禁工作流

### 1.1 Monorepo 目录布局

```text
sgs/
├── AGENTS.md                         # Agent 协作与领域文档规则
├── GLOSSARY.md                       # 33 条唯一领域术语表
├── Makefile                          # 零额外依赖的统一开发/门禁命令
├── Cargo.toml                        # Rust Cargo Workspace 根配置
├── crates/
│   ├── sgs-core/                     # 纯同步零 I/O 核心规则引擎 + tests/golden/
│   ├── sgs-ai/                       # 纯 Rust 高手 AI + tests/tactical/ & tests/tactical_puzzles.rs
│   ├── sgs-server/                   # axum 单二进制服务（rust-embed 内嵌 web/dist）
│   └── sgs-sim/                      # 无头自博弈压测、棋力对照、权重消融与 Replay 校验 CLI（搜索轨迹样本导出推迟至 Phase 2）
├── web/                              # React 19 + TS + Vite + Tailwind v4 + Zustand (npm)
│   └── src/generated/protocol.ts     # Rust ts-rs 导出的唯一真相源协议类型
├── tests/
│   └── replays/                      # 跨版本异常复现与回归 Replay JSON 集
├── docs/
│   ├── adr/                          # ADR-0001..0006 架构决策记录
│   ├── agents/                       # Tracker / Triage / Domain 协作文档
│   └── spec/                         # 本目录：v1 产品与架构规格（唯一权威真相源）
└── .github/workflows/ci.yml          # Fast Gate CI
```

### 1.2 统一门禁命令（`Makefile`）与三层治理

- **`make gen-ts`**：运行 `sgs-server` 的 `ts-rs` 导出二进制生成 `web/src/generated/protocol.ts`（CI 中校验 `git diff --exit-code` 防止类型漂移）。
- **`make check-fast`**（本地提交 & GitHub Actions PR/push 必跑，秒级至分钟级轻量门禁；沙箱内可运行不依赖 loopback 套接字的子集 `make check-sandbox`）：
  1. 格式与架构静态门禁（`cargo fmt --check`、零 `tokio` 污染 `sgs-core`、零 `GameState` / 硬编码 `GeneralId(n)` 污染 `sgs-ai`、UI 术语合 `GLOSSARY.md`、`room_core.rs` 纯同步等）；
  2. `cargo clippy` 全工作区（含 `--all-features`）零警告；
  3. `cargo test --workspace`（涵盖全量 ≥ 65 个 Golden Scenarios、全部 `tests/replays/` 回归集，以及 100 局固定种子快速无头冒烟〔校验零 `panic`、160 牌守恒、无死锁、`PlayerView` 零暗牌泄露〕；40 题高手战术题库在默认测试中标记 `#[ignore]` 以保持轻量）；
  4. `cd web && npm run typecheck && npm run test && npm run build`。
- **`make check-deep`**（常规分钟级深度回归，里程碑收口与关键规则/AI 变更前必跑）：
  1. `cargo test --workspace --all-features`；
  2. 40 题高手战术题库（`cargo test --release -p sgs-ai --test tactical_puzzles -- --ignored --nocapture`，固定种子 + `Standard` `512` 模拟）；
  3. **Random 1,000 局规则压测**（`sgs-sim smoke`）：保留严格的 **32 `General` 最低出场硬下限**（保障全量 32 将规则引擎覆盖）、零 `panic`、200 回合平局率 `< 5%`、100% `Replay` 往返 `state_hash` 比特一致；
  4. **Heuristic 100 局**与 **ISMCTS 32 局冒烟**（`Fast` 档位 `128` 模拟，校验 100% 不变量、零泄密与 `Replay` 往返一致）；
  5. `make check-e2e`（Playwright 全栈端到端联机与复盘回归）。
- **`make eval-m5`**（重型 M5 Holdout 终验签收门禁，独立于 `make check-deep`，仅在冻结权重与代码后的锁定 Holdout 种子段运行并输出 JSON / Markdown 终验报告至 `$(EVAL_M5_DIR)`）：
  1. Tier 1 千局 `Standard=512` 生态健康度与第 2 `Round` 末隐藏 `Role` 推断终验（`--tier1-gate` + `--save-draws`）；
  2. Tier 2 两组 `3:4:1` 400 镜像对（各 800 局，`Standard=512`）对照实验：vs `HeuristicOnly` 与 vs `NoBeliefSearch`（`--tier2-gate` + `--save-draws`）；
  3. 联机吞吐桥接校验：`sgs-sim bench` 在 `Standard` 4 核下验证 `2500 ms` 联机时限内稳定完成 `>= 512` 次模拟。
- **`make build-release`**：先执行 `make gen-ts` 与 `cd web && npm run typecheck && npm run test && npm run build` 产出 `web/dist`，再以 `SGS_REQUIRE_WEB_DIST=1 cargo build --release -p sgs-server` 打成内嵌静态资源的单一可执行文件（线上仅使用编译固化的 `EvalWeights::default()`，零外部运行期配置依赖）。

---

## 2. 双轨测试与四层量化验收体系

### 2.1 复杂规则黄金边界测试集（Golden Scenarios，最低基线 ≥ 65 场景）

- **双轨结构**：
  1. `crates/sgs-core/tests/golden/`：基于强类型流式 `ScenarioBuilder`（真实 160 牌池唯一语义抽取 + `draw_pile_top` 钉死 + 恒定 8 席拓扑与 `.dead()` + 直达目标 `Phase`）与 `ScenarioRunner`（默认显式匹配席位与 `Prompt`，仅显式作用域跳过原语 `pass_until` / `all_pass_current_window`）；
  2. `tests/replays/`：压测或联机实测捕获的真实异常 `Replay` JSON 回归集。
- **四维断言 + 每步隐式全局不变量守卫**：
  - 断言关键 `Prompt` 契约 + 领域事件子序列 + 终态精确状态 + 显式负向断言（禁止脆弱全量文本快照）；
  - 每次 `apply_action` 后自动校验：160 牌互斥守恒、延续栈合法、8 席 `project_view` 零暗牌泄露。
- **三层覆盖矩阵**：
  - **Tier 1（约 30 场景）**：铁索传导链（5）、无懈多层嵌套与闪电下传（4）、濒死单席连救与特殊复活（5）、同窗改判每人限一次（2）、封非锁定技边界（3）、装备与伤害修正优先级（5）、目标免疫与流离（2）、巧变/拼点/谦逊 LIFO 清理/判定区 LIFO（4）、死亡胜负优先与翻面（4）；
  - **Tier 2（约 32–36 场景）**：32 名武将 100% 逐将专属边界覆盖（含 6 项高危 OL 细则）；
  - **Tier 3（约 8 场景）**：`BeforeCardsMove` 二次校验、摸牌堆洗牌与双空降级、200 回合平局安全阀、`PlayerView` 零泄密与 `HiddenHandSlot` 盲选、`state_hash` 比特一致性与 `Replay` 往返。
- **补测纪律**：新增/修改规则必须补 ≥ 1 正向 + ≥ 1 边界/负向场景；修 Bug 必须先沉淀最小复现场景或精简 `Replay`（Red → Green）。

### 2.2 高手 AI 四层量化验收基准（M5 终验）

所有离线终验（Tier 1 / Tier 2 / Tier 3）统一锁定确定性 `SearchBudget::FixedSimulations(512)`（`AiPreset::Standard`，禁用时间早停），并遵守严格的 **Dev / Holdout 种子段隔离纪律**（严禁在 Holdout 种子上调参）：

- **常规冒烟段**：`2026_0100..`
- **Dev 调参段**：`2026_10_0000..`（调参期可通过 `sgs-sim dump-weights` 与 `--weights <path>` 配合 `Fast=128` 迭代，最终收敛权重回写为 `EvalWeights::default()` 编译固化进单二进制）
- **Holdout 锁定终验段**：Tier 1 `2026_90_0000..2026_90_0999`；Tier 2 vs `HeuristicOnly` `2026_91_0000..2026_91_0399`；Tier 2 vs `NoBeliefSearch` `2026_92_0000..2026_92_0399`

四层验收与联机吞吐桥接口径如下：

1. **Tier 1：千局无头自博弈生态健康度与第 2 `Round` 末身份推断**（Holdout `2026_90_0000..2026_90_0999`，1,000 局全 `FullSearch` `@ Standard=512`）：
   - **不变量与平局门禁**：100% `Replay` 往返 `state_hash` 比特一致与零泄密；200 回合安全阀平局率 **`< 1%`**，命中 `DrawByTurnLimit` 的对局通过 `--save-draws` 自动落盘为 `Replay` JSON；
   - **三 `Faction` 胜率区间**（分母统一取总完成对局数，含平局）：**`LordTeam` 40%–50%、`Rebel` 45%–55%、`Renegade` 5%–12%**；
   - **32 `General` 覆盖口径**：高出场次数硬下限仅保留于 Random 1,000 局规则压测（`make check-deep`）；AI 自博弈不向理性身份感知选将注入噪声，改为强制 **全部 32 `General` 均非零出场（`> 0`）** 并输出逐将选率与胜率诊断表；
   - **第 2 `Round` 末隐藏 `Role` 推断**：在首次观察到 `RoundStarted { round: 3 }` 时采样（跳过第 2 `Round` 结束前已完局的 `Match` 并单列提前终局局数），仅统计快照时刻仍存活且 `Role` 仍隐藏的 `Seat`（排除 `Seat::LORD` 与观测者自身）；主指标取 `Seat::LORD` 公开后验，辅指标同步报告存活非主公 `Seat` 私有 `role_marginals` 均值：
     1. Top-1 准确率统计显著高于多数类反贼基线 **`57.14%`（`4/7`，单侧精确检验 `p < 0.01`）**，并同步报告相对 `42.86%` 均匀基线的净提升；
     2. 忠反二分类 **AUROC `>= 0.72`（单侧 `p < 0.01`）**（仅在真实 `Role ∈ {Loyalist, Rebel}` 的未知存活 `Seat` 上以条件概率 `P(Rebel) / (P(Loyalist) + P(Rebel))` 计算，排除真实 `Renegade`）；
     3. 105 维合法排列平均对数似然与 Brier 分数严格优于局前先验。
2. **Tier 2：控变量阵营整队镜像置换对照**（每组固定 **400 镜像对 = 800 局** `@ Standard=512`，按席位 `3:4:1` 比例精确分配：`LordTeam` 150 对、`Rebel` 200 对、`Renegade` 50 对；同种子镜像互换天然产出完全一致的 8 `General` 选将；`DrawByTurnLimit` 对双方均记 `0` 胜；使用单侧精确配对 McNemar / 二项符号检验）：
   - **vs `HeuristicOnly`**（Holdout `2026_91_0000..2026_91_0399`）：综合净胜率提升 **`>= +10%`（`p < 0.01`）**，且满足防偏科护栏 **`LordTeam >= +8%`、`Rebel >= +8%`、`Renegade >= 0%`**；
   - **vs `NoBeliefSearch`**（Holdout `2026_92_0000..2026_92_0399`，双方同等 `Standard=512`）：综合净胜率提升 **`> 0`（单侧 `p < 0.05`，目标 `< 0.01`）**，且 `LordTeam` 与 `Rebel` 无统计显著倒退。
3. **Tier 3：高手战术题库（40 题，嵌入 6 条红线）**：
   - 六大类目：忠臣保主与协同（7）、反贼集火/补刀与防误收（7）、内奸控场与防 Kingmaking（7）、核心【无懈可击】留存与克制（6）、卖血将控刀/属性 `Chained`/改判 `Retrial` 协同（7）、32 武将招牌连招与必杀（6）；6 条零容忍红线直接作为对应类目内 `red_line: true` 题目（总计精确 40 题）；
   - **零作弊信念构造**：严禁测试期信念注入后门，全部考题均通过 `ScenarioBuilder` + 真实合法公开前奏 `Action` 驱动 `project_events` → `AiSeat::observe` → `project_view` + `SeatDeterminizer` → `AiSeat::decide`，并对输出强制执行 `sgs_core::validate_action`；
   - **语义谓词与多子种判定**：每题通过语义 `Acceptable` / `Forbidden` 谓词判定；统一运行于 `Standard`（`512` 模拟），普通题跑 1 个固定 canonical 种子、**6 条红线题跑 3 个独立固定种子且必须全部通过**；门禁要求 **总通过率 `>= 85%`（`>= 34/40`）**、**6 条红线 `100%` 零容忍**，且显式汇总 `forbidden_hits`（内奸防 Kingmaking、忠臣不误杀濒死主公且有【桃】必救、自身濒死有【桃】/【酒】必自救、反贼明牌必杀空手无防具主公、满手核心被【乐不思蜀】忠臣有必解【无懈可击】、反贼胜势不用 AOE 误扫残血队友致逆转）。
4. **联机吞吐桥接校验（`make eval-m5` 内置）**：
   - 通过 `sgs-sim bench` 在 `Standard` 4 核下实测单步吞吐，验证在联机默认上限 `ai_max_think_ms = 2500 ms` 内稳定完成 **`>= 512` 次模拟**，确保联机实时对弈棋力不低于离线 Tier 1–3 基准。
5. **Tier 4：人类高手实战盲测**：
   - 使用 `make build-release` 单二进制在 `Standard` 档位（`ai_max_think_ms = 2500`）完成 **`>= 5` 局**完整 8 `Player` 联机实战（至少覆盖 3 种 `Role`，每局自动落盘 `Replay`），以零 6 红线低级失误与流畅响应体感为退出线；若发现明显战略失误，须先沉淀为回归 `Replay` 或新增战术回归题、完成根因修复并复跑 Holdout 终验后再签收 v1。

> **Phase 2 范围界定（Out of Scope for v1 M5）**：`AiSeat` 根访问分布诊断导出接口与 `sgs-sim` 搜索轨迹 JSONL 样本导出 CLI 均推迟至 Phase 2（`Bender` RTX 3060 蒸馏阶段），不阻塞 v1 交付。

---

## 3. 分阶段垂直切片实现里程碑（M0–M5）

采用「先核心规则 → 再联机牌桌与 Heuristic 基线 → 再纯 Rust 高手 AI → 终验调优」的垂直切片交付顺序（M3 结束即可局域网真机完整对局并直接复用复盘播放器调试 M4/M5 AI）。

| 里程碑 | 核心目标与切片内容 | 验收完成定义（DoD） |
| :--- | :--- | :--- |
| **M0：工程脚手架与契约底座** | Cargo Workspace（4 crate）+ `web/`（React 19/Vite/Tailwind v4/Zustand/`npm`）+ `ts-rs` 导出链路 + `Makefile` + GitHub Actions Fast Gate CI | `make gen-ts` 与 `make check-fast` 全绿；空服务 `sgs-server` 能以 `rust-embed` 内嵌并响应静态首页与 `/ws` 握手 |
| **M1：军争核心引擎与基础牌闭环** | `sgs-core` `Copy` POD `GameState`、显式延续栈、7 大牌区守恒、160 牌堆全量基本/锦囊/装备结算、无懈嵌套、铁索传导、拼点、判定区 LIFO、死亡胜负、200 回合安全阀、语义 `Prompt`/`Action`、`PlayerView` 零泄密与 `HiddenHandSlot`、`determinize`、`ChaCha8Rng` `Replay`、`ScenarioBuilder` | 全部 Tier 1（非武将专属部分）与 Tier 3 Golden Scenarios 全绿；`sgs-sim` 100 局随机自博弈零 `panic`、160 牌 100% 守恒、100% `Replay` 往返 `state_hash` 一致 |
| **M2：32 武将全量落地与规则终验** | 按势力分批实现全部 32 将技能（魏 8 / 蜀 9 / 吴 9 / 群 6），落实 6 项高危 OL 复合细则与选将两阶段流程 | 全量 Tier 1 + Tier 2 + Tier 3（≥ 65 场景，32 将 100% 覆盖）全绿；`make check-deep`（≥ 1,000 局随机自博弈、32 将均达标、100% `Replay` 往返一致、200 回合平局率 `< 5%`）通过 |
| **M3：局域网联机服务与 Web 环形牌桌** | `sgs-server` 双栈 `[::]` + 四态房间 + `SessionToken` 重连/托管 + 完局 `Replay` 落盘 + 服务端原生复盘 HTTP API（LRU 缓存）；`web/` 经典环形牌桌（去 AI 化、桌面横屏优先、装备槽位主动技、纯点击交互）+ 复盘播放器；轻量 Heuristic AI 补满 8 席 | Mac 启动单二进制后，局域网多设备浏览器可无账号免配置完整打完 8 人局（含断线重连、房主切 AI 托管、终局上帝视角 ↔ 单席视角复盘与导出再上传），DevTools 抓包验证零暗牌/身份泄露 |
| **M4：纯 Rust 高手 AI 核心上线** | `sgs-ai` 105 维联合逆向规划贝叶斯身份滤波 + `EvalWeights` 32 将原型估值 + 内奸两阶段控场效用 + Root Parallel SO-ISMCTS（4–6 核）+ 6 大核心/7 个中等组合窗口 Top-K 生成 + 深层响应折叠 + 手牌负证据衰减 + 身份感知选将 + 联机动态限时 / `sgs-sim` 固定模拟次数双模式与三档预设 | 联机三档预设（`Fast`/`Standard`/`Master`）可稳定流畅运行于 M1 Pro 且房主切托管无缝冷启动；`sgs-sim` 固定模拟次数模式 100% 确定性可复现，单步吞吐达标 |
| **M5：棋力调优、四层验收与 v1 收口** | 补齐 40 题高手战术题库与 6 条红线门禁、升级 `sgs-sim` 四层评测/对照/权重消融平台、实行 Dev/Holdout 隔离的根因修复与 `EvalWeights` 调优并固化为默认权重、完成 Holdout `make eval-m5` 终验与 4 核吞吐桥接校验、开展 ≥ 5 局人类高手实战盲测与生产单二进制构建验收 | 四层棋力基准与联机吞吐桥接全部达标（Tier 1 生态与第 2 `Round` 末身份推断全过、Tier 2 两组 `3:4:1` 400 镜像对全过、40 题 `>= 85%` 且 6 红线 3 种子 `100%`、4 核 `2500 ms >= 512` 模拟、真人盲测闭环通过）；`make check-fast`、`make check-deep`、`make eval-m5` 与 `make build-release` 全绿 |

---

## 4. 渐进建单与交接纪律

- 遵循**按里程碑渐进展开工单**策略：规划收口时先在 GitHub 创建 Milestone `M0` 与 `M1` 及首批 6 个带 `ready-for-agent` 标签与原生 `blocked-by` 依赖的可执行工单（`M0-1`、`M1-1`..`M1-5`）。
- 后续里程碑（M2–M5）待前一里程碑 DoD 验收通过后，结合最新代码实况再行展开具体执行工单，避免过早建出失真清单。
