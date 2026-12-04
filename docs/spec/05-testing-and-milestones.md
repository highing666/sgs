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
│   ├── sgs-ai/                       # 纯 Rust 高手 AI + tests/tactical/
│   ├── sgs-server/                   # axum 单二进制服务（rust-embed 内嵌 web/dist）
│   └── sgs-sim/                      # 无头自博弈压测、棋力对照、回放校验与样本导出 CLI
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

### 1.2 统一门禁命令（`Makefile`）与 CI

- **`make gen-ts`**：运行 `sgs-core` / `sgs-server` 的 `ts-rs` 导出测试生成 `web/src/generated/protocol.ts`（CI 中校验 `git diff --exit-code` 防止类型漂移）。
- **`make check-fast`**（本地提交 & GitHub Actions PR/push 必跑）：
  1. `cargo clippy --workspace --all-targets -- -D warnings`
  2. `cargo test --workspace`（涵盖全量 ≥ 65 个 Golden Scenarios〔目标 `< 2 s`〕、全部 `tests/replays/` 回归集，以及 100 局固定种子快速无头冒烟〔校验零 `panic`、160 牌守恒、无死锁、`PlayerView` 零暗牌泄露〕）
  3. `cd web && npm run typecheck && npm run build`
- **`make check-deep`**（每个里程碑收口 / 合并关键规则与 AI 变更前运行）：
  1. `sgs-sim` ≥ 1,000 局随机/启发式/混合 AI 无头自博弈压测（校验全部 32 将最低出场局数、零 `panic`、200 回合平局率 `< 5%`〔高手 AI 验收期 `< 1%`〕）
  2. 全量 **Replay 往返复现校验**（录制 → 独立重放 → 终态 `state_hash` 100% 比特一致）
  3. 40 题高手战术题库（M4/M5 阶段启用，固定种子 + `Standard` 等价模拟次数）
- **`make build-release`**：先执行 `make gen-ts` 与 `cd web && npm run build` 产出 `web/dist`，再执行 `cargo build --release -p sgs-server`（由 `rust-embed` 打成单一可执行文件）。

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

1. **千局无头自博弈生态健康度**（≥ 1,000 局同版本 8 AI 固定种子）：
   - 200 回合安全阀平局率 **`< 1%`**；
   - 阵营胜率区间：**主忠 40%–50%、反贼 45%–55%、内奸 5%–12%**；
   - 第 2 `Round` 末隐藏身份 Top-1 准确率与忠反区分度显著高于随机基线。
2. **控变量基线压制力**（同种子分组置换对照 400–1,000 局）：
   - 相对纯规则启发式无搜索基线（Heuristic Baseline），单阵营综合胜率净提升 **≥ +10%（`p < 0.01`）**；
   - 统计显著优于关闭身份推断的盲搜基线（No-Belief ISMCTS）。
3. **高手战术题库（40 题）**：
   - 六大类目：忠臣保主与协同（7）、反贼集火/补刀与防误收（7）、内奸控场与防 Kingmaking（7）、核心【无懈可击】留存与克制（6）、卖血将控刀/属性连环/改判协同（7）、32 武将招牌连招与必杀（6）；
   - 每题定义 `AcceptableActions` 与 `ForbiddenActions`：**总通过率 ≥ 85%** 且 **6 条红线 100% 零容忍**（内奸防 Kingmaking、忠臣不误杀濒死主公且有桃必救、自身濒死有桃/酒必自救、反贼明牌必杀空手无防具主公、满手核心被乐忠臣有必解无懈、反贼胜势不用 AOE 误扫残血队友致逆转）。
4. **人类高手实战盲测**：真人与 v1 AI 实战 5–10 局，杜绝低级战略失误，达到需算牌与身份伪装才能稳赢的对抗体验。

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
| **M5：棋力调优、四层验收与 v1 收口** | 补齐 40 题高手战术题库、通过 `sgs-sim` 批量消融调优 `EvalWeights`、完成千局生态健康度与控变量压制力对照实验、开展 5–10 局人类高手实战盲测、生产单二进制构建验收 | 四层棋力基准全部达标（平局 `< 1%`、三阵营胜率健康、vs Heuristic ≥ +10% `p < 0.01`、40 题 ≥ 85% 且 6 红线 100%、真人盲测通过）；`make check-fast`、`make check-deep` 与 `make build-release` 全绿 |

---

## 4. 渐进建单与交接纪律

- 遵循**按里程碑渐进展开工单**策略：规划收口时先在 GitHub 创建 Milestone `M0` 与 `M1` 及首批 6 个带 `ready-for-agent` 标签与原生 `blocked-by` 依赖的可执行工单（`M0-1`、`M1-1`..`M1-5`）。
- 后续里程碑（M2–M5）待前一里程碑 DoD 验收通过后，结合最新代码实况再行展开具体执行工单，避免过早建出失真清单。
