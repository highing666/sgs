# 三国杀（8 人军争高手对弈版）v1 产品与架构规格总览

本目录是 **v1 正式动工的唯一权威规格真相源**，整合了规划路线图全部已闭环架构与产品决策。所有实现工单、代码评审与验收门禁均以本目录文档、`GLOSSARY.md` 与 `docs/adr/` 为准。

---

## 1. 产品定位与非目标

### 核心目标

构建一款面向「高手过招」的 **8 人军争身份局**（1 主 2 忠 4 反 1 内）三国杀：

- **第一优先级**：**严格规则结算**（三国杀 OL / 十周年 早期经典军争口径，32 名高博弈度经典标/界武将，160 张经典军争牌堆）与 **像真正高手一样的纯 Rust 本地 AI 棋力**（允许单步思考数秒换取棋力）。
- **对局形态**：支持 1～8 名真人 + 强力机器人自动补满 8 席；Mac（Apple M1 Pro，8 核，16 GB RAM）单命令运行单个 Rust 二进制服务，局域网内浏览器（电脑/手机横屏）免账号输入昵称直连。
- **工程基石**：确定性事件溯源（同随机种子 100% 比特复现）+ 完整上帝视角/单席视角复盘 + 无头千局自博弈评测 + 严格服务端信息隔离（防抓包与阵亡报牌）。

### 明确不在 v1 范围内（Out of Scope）

- 华丽特效、配音、精良武将插画与复杂动画；
- 手机竖屏独立响应式牌桌布局（v1 聚焦桌面横屏视图，手机访问直接横屏使用）；
- 账号体系、天梯排位、多房间大厅列表、局内语音与社交系统；
- 局中观战（旁观）模式、服务端数据库持久化（SQLite/Postgres）与进程崩溃后局中断点续传（进行中房间纯内存运行，终局自动落盘 JSON `Replay`）；
- 除 8 人军争身份局外的其他模式（5 人局、2v2、斗地主、国战等）与大将池/阴间将扩展；
- 公网 IPv6 穿透、阿里云域名 DDNS 联动、公网安全鉴权与防攻击加固（v1 仅在网络层原生保持 `[::]` IPv4/IPv6 双栈与相对路径 WebSocket 兼容）；
- 精细化操作舒适度高级偏好（如智能跳过空等窗口配置、自定义快捷键等）；
- 跨机 `Bender`（RTX 3060 12 GB）轻量策略/价值神经网络离线自博弈训练与推理管线（v1 仅预留 `Evaluator`/`PolicyPrior` Trait 接口，`AiSeat` 根访问分布诊断导出与 `sgs-sim` 搜索轨迹样本导出 CLI 均推迟至 Phase 2）；
- 本地 `Qwen3.5-9B`（`Bender:8080`）接入出牌、局内发言或赛后复盘（v1 服务端彻底零跨机依赖，仅在 `sgs-ai` 预留默认关闭的离线实验 Trait）。

---

## 2. 规格文档索引

| 文档 | 覆盖范围 |
| :--- | :--- |
| [01-rules-and-generals.md](./01-rules-and-generals.md) | 8 人军争局前流程、160 张经典牌堆、32 名精选武将精确口径、高争议复合规则与 6 项 OL 细则、胜负奖惩与 200 回合安全阀 |
| [02-core-engine.md](./02-core-engine.md) | `sgs-core` 纯无头零 I/O 架构、显式延续栈与 `Copy` POD `GameState`、7 大互斥牌区守恒、静态枚举技能分派、语义原子 `Action`、`PlayerView` 与 `determinize` 下沉、`ChaCha8Rng` 命令溯源 `Replay` |
| [03-ai-architecture.md](./03-ai-architecture.md) | `sgs-ai` Belief-Biased SO-ISMCTS、105 维联合逆向规划贝叶斯身份滤波、`EvalWeights` 与 32 武将原型估值、内奸两阶段连续控场效用、组合窗口 Top-K 生成与深层折叠、手牌负证据衰减、双预算模式与四层棋力验收 |
| [04-protocol-and-web.md](./04-protocol-and-web.md) | `sgs-server` 单二进制 `axum`（`rust-embed` + `[::]` 双栈）、四态房间机、`SessionToken` 重连与托管、零泄密 `PlayerView` & 11 类 `Prompt`/`Action` Schema（`ts-rs`）、经典环形牌桌规范与服务端原生复盘 HTTP API |
| [05-testing-and-milestones.md](./05-testing-and-milestones.md) | Cargo Workspace 与目录结构、`Makefile` 与 CI 门禁、双轨黄金测试集（≥ 65 场景）与 40 题战术题库蓝图、M0–M5 垂直切片里程碑与 DoD 验收标准 |

---

## 3. 领域词汇与不可逆架构决策（ADR）

开发与评审须严格使用 [GLOSSARY.md](../../GLOSSARY.md)（33 条核心领域术语，切勿使用其中的 `_Avoid_` 词），并遵守以下 6 份架构决策记录：

- [ADR-0001](../adr/0001-deterministic-seat-order-responses.md)：响应窗口强制按 `Seat Order` 逐一询问（禁用并发抢答）
- [ADR-0002](../adr/0002-server-authoritative-player-view-isolation.md)：服务端按席位投影 `PlayerView` 并严禁泄露暗置卡牌标识（阵亡禁上帝视角防报牌）
- [ADR-0003](../adr/0003-single-binary-rust-spa-protocol-stack.md)：单二进制 Rust (`axum`) 托管 React 19 SPA 与 `ts-rs` 协议契约
- [ADR-0004](../adr/0004-explicit-continuation-stack-and-copy-game-state.md)：`sgs-core` 采用去函数化显式延续栈、零堆分配 `Copy` 状态与静态枚举技能分派
- [ADR-0005](../adr/0005-command-sourced-replay-and-semantic-actions.md)：采用 `ChaCha8Rng` 命令溯源回放、语义原子动作与内核级信息隔离
- [ADR-0006](../adr/0006-belief-biased-so-ismcts-and-exact-role-filtering.md)：v1 AI 采用纯 Rust Belief-Biased SO-ISMCTS 与 105 维精确贝叶斯身份滤波

---

## 4. 跨模块契约总览

```text
                ┌────────────────────────────────────────────────────┐
                │  web/ (React 19 + TS + Vite + Tailwind v4 + Zustand) │
                │  - 消费 Rust ts-rs 导出的唯一真相源协议类型           │
                │  - 桌面横屏环形牌桌 + 纯点击交互 + 复盘播放器          │
                └───────────────────────▲────────────────────────────┘
                                        │ JSON over WebSocket (/ws)
                                        │ Replay HTTP API (/api/replay/*)
                                        │ 生产构建 rust-embed 内嵌单二进制
                ┌───────────────────────▼────────────────────────────┐
                │  crates/sgs-server (axum, [::] IPv4/IPv6 双栈)      │
                │  - 单服单活跃房间 (Lobby→Drafting→Playing→Finished)  │
                │  - SessionToken 重连 / 房主治理 / 完局 Replay 落盘   │
                │  - 服务端原生 Replay LRU 缓存与按帧视角投影 API       │
                └──────────┬─────────────────────────┬───────────────┘
                           │                         │
            ┌──────────────▼──────────────┐   ┌──────▼──────────────────────┐
            │  crates/sgs-ai (纯 Rust)     │   │  crates/sgs-sim (无头 CLI)   │
            │  - 105 维逆向规划贝叶斯滤波   │   │  - Fast/Deep 压测与回归     │
            │  - SO-ISMCTS (4–6 核并行)    │   │  - Holdout 四层量化评测      │
            │  - EvalWeights / 40 题题库   │   │  - Replay 校验 & 权重消融    │
            └──────────────┬──────────────┘   └──────┬──────────────────────┘
                           │                         │
                           └────────────┬────────────┘
                                        ▼
                ┌────────────────────────────────────────────────────┐
                │  crates/sgs-core (纯同步、零 I/O、零 tokio 依赖)     │
                │  - Copy POD GameState (~6–8 KB) + FixedVec 延续栈   │
                │  - 160 牌堆 + 32 武将 + 7 大互斥牌区守恒            │
                │  - project_view / HiddenHandSlot / determinize     │
                │  - ChaCha8Rng / state_hash / Replay / ScenarioBuilder│
                └────────────────────────────────────────────────────┘
```

### 跨工单口径统一声明

本规格以最终原型与收口评审为准，以下两项明确覆写早期房间方案草案：

1. **终局前的牌桌战斗视图彻底去 AI 化**：战斗画面不展示「AI / 真人」徽章，也不显示「AI 思考中」条幅，仅高亮当前唯一活跃决策席位（席位断线状态与手动 AI 托管控制收敛于房间治理面板/房主菜单）。
2. **终端适配聚焦桌面横屏**：v1 不单独维护手机竖屏响应式牌桌组件，全 8 席统一等尺寸等结构卡片，移动端用户横屏访问即可。
