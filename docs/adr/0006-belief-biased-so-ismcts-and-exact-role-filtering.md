# v1 AI 采用纯 Rust Belief-Biased SO-ISMCTS 与 105 维精确贝叶斯身份滤波

v1 高手机器人引擎（`sgs-ai`）采用 100% 运行于 Mac 本地的纯 Rust「Belief-Biased SO-ISMCTS（Root Parallelization + 可用计数修正 UCB1 + 1 轮浅深度截断 + 树内深层响应折叠 + 组合窗口 Top-K 候选生成 + 负证据加权采样）+ 105 维全局合法身份排列精确贝叶斯滤波 + 三阵营胜率向量与内奸两阶段控场效用」，并在评估与先验层抽象可插拔的 `Evaluator` / `PolicyPrior` 接口；同时在 v1 中将 `Bender` RTX 3060 轻量神经网络蒸馏推迟至 Phase 2 可选升级，将本地 `Qwen3.5-9B` 彻底解耦出主服务端。此举避免 8 人一般和隐藏身份博弈中的均衡求解爆炸与跨机训练/推理阻塞，在 Apple M1 Pro 单步数秒预算内即可获得可复现、零作弊且具备真实身份博弈与控场能力的高手棋力。

## Considered Options

- **CFR / DeepCFR / ReBeL / Pluribus 式公共信念子博弈求解**：仅在二人零和博弈具纳什收敛保证，在 8 人三阵营动态联盟与 160 张军争牌堆下公共信念空间维度爆炸且梯度方差不可控。
- **PIMC（Determinized UCT）或 MO-ISMCTS**：PIMC 存在严重的己方 Strategy Fusion 病态；MO-ISMCTS 需维护 8 棵独立观察者搜索树，在单步数秒预算下统计量过度稀释。
- **v1 同步强绑 `Bender` RTX 3060 轻量策略/价值网络训练**：单卡 3060 无法从零自博弈学出强 8 人军争策略，仍需先依赖 Phase 1 强搜索产出专家轨迹做监督预热与 PTIE 蒸馏；将其设为 v1 门禁会在引擎与联机闭环跑通前引入高昂跨机工程摩擦。
- **接入本地 `Qwen3.5-9B` 参与出牌、先验或局内/赛后辅助**：9B 零样本 LLM 在非完全信息卡牌中存在严重知行鸿沟且单次推理耗时 5–10 秒，严禁入实时路径；将其同步耦合进 v1 体验层也会带来不必要的跨机 HTTP 依赖，偏离「棋力与规则优先」目标。
- **纯 Rust Belief-Biased SO-ISMCTS + 105 维精确贝叶斯滤波 + 可插拔 `Evaluator`（采纳）**：利用 `sgs-core` ~6–8 KB `Copy` POD 状态实现单步数千至上万次零锁竞争并行模拟，精确守恒 105 种身份排列并在 `sgs-sim` 支持固定模拟次数确定性回归与 Phase 2 样本导出。

## Consequences

- 每个 AI 席位必须独立维护仅基于公开事件流与自身私有信息的 105 维贝叶斯滤波器和手牌负证据状态，严禁跨席位共享暗牌或偷窥全局 `GameState`；为保持 `rebuild_from_history(&[ViewEvent])` 零失忆且与在线 `observe` 100% 比特一致，`sgs-core` 在 `GameEvent` / `ViewEvent` 中补齐三类牌桌本就公开的事实（开局 `GeneralsRevealed`、阵亡 `PlayerDied.role`、响应窗口 `ResponsePassed`），由 `ObservedState` 维护轻量公开牌桌影子，以解析反事实估值（共享 `EvalWeights`）维护纯公开 `public_belief: [f64; 105]`，仅在读取/采样时叠加自身 `Role` 掩码。
- `sgs-core::determinize` 需支持接收 `sgs-ai` 传入的轻量手牌负证据权重，以防止采样世界与公开历史明显矛盾。
- **零作弊不透明 `SeatDeterminizer` 与 `SimWorld` 隔离边界**：为在不破坏 `sgs-ai`「全 crate 零 `GameState` 引用」（含 `Makefile` 门禁）隔离红线的前提下支撑 SO-ISMCTS 并行世界采样与微秒级零分配局面估值，由宿主（`sgs-server` / `sgs-sim`）通过 `sgs-core::determinize` 构造仅绑定单一目标 `Seat` 的不透明 `Copy + Send + Sync` 句柄 `SeatDeterminizer` 传入 `sgs-ai`；`SeatDeterminizer::sample(sampled_roles, &HandNegEvidence, &mut rng)` 返回专有封装类型 `SimWorld`（对外仅暴露只读采样局面访问器与内置 `NoopSink` 的推演方法），绝不暴露真实全局 `GameState` 读取途径。
- `sgs-ai` 必须同时支持「线上动态时间预算 + Early Stopping」与「无头评测 `sgs-sim` 固定模拟次数 + 确定性种子」双模式（基于零依赖 `std::thread::scope` 按固定 worker 槽位派生种子并按固定序合并根统计，保证 `FixedSimulations` 跨单核/多核 100% 比特确定性，且支持调用方覆盖每决策线程数以适配 `sgs-sim` 局级并发）；同时内置 `HeuristicOnly` / `NoBeliefSearch` / `FullSearch` 引擎模式开关，服务 M5 控变量消融评测。
- 未来启动 Phase 2（RTX 3060 轻量多头网络训练 + M1 Pro 纯 CPU 推理）时，只需实现 `Evaluator` / `PolicyPrior` 并消费 `sgs-sim` 导出的搜索轨迹样本，无需改动核心搜索框架或服务端协议。
