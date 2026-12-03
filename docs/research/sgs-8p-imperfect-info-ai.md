# 8 人军争身份局非完全信息博弈 AI 架构调研报告

> **调研范围**：面向 **8 人军争身份局**（1 主 2 忠 4 反 1 内、隐藏身份、动态多阵营联盟、固定 ~30 武将池、单步允许思考数秒），结合目标部署环境（服务端运行于 **Mac Apple M1 Pro 8 核 / 16 GB**；局域网 Windows 主机 `Bender` 配备 **NVIDIA RTX 3060 12 GB** 并运行 `Qwen3.5-9B-Q5_K_M` `llama-server:8080`），基于同行评审学术论文、主流开源代码库与官方硬件/框架文档的系统性架构调研。

---

## 核心结论与推荐架构（Executive Summary）

| 维度 | 推荐方案 | 核心依据 |
| :--- | :--- | :--- |
| **搜索算法** | **Belief-Biased SO-ISMCTS**（带贝叶斯信念偏置的单观察者信息集 MCTS）+ **浅深度截断（1–2 轮）** + **领域知识动作剪枝** | 相比 PIMC 显著缓解己方 Strategy Fusion；相比 MO-ISMCTS 避免 8 棵树导致的统计量稀疏爆炸；相比 CFR/ReBeL 避开 8 人一般和博弈的信息集维度灾难与收敛性失效。 |
| **身份推断与多阵营效用** | **105 维全局合法身份排列精确贝叶斯滤波**（Exact Bayesian Filtering + 演绎硬零化）+ **三阵营胜率向量** + **内奸阶段化平衡控场目标函数** | 8 人局除公开主公外，其余 7 人的 2 忠 4 反 1 内合法全排列仅 $\frac{7!}{2!4!1!}=105$ 种，可直接精确维护联合后验分布，天然满足全局人数守恒，避免逐人独立估分的漂移与串扰。 |
| **轻量神经网络增强** | **Phase 1 先建强搜索基线；Phase 2 在单卡 RTX 3060 12 GB 上做“专家轨迹蒸馏 + 完美信息蒸馏（PTIE）轻量网络（0.5M–2M 参数）”** | 单卡 3060 无法在合理时间内从零（tabula rasa）自博弈学出强 8 人军争策略，但面向固定 ~30 武将池，结合 Rust 高速模拟器 + ISMCTS 监督预热 + 特权 Critic 蒸馏，训练紧凑策略/价值/身份多头网络完全可行（数小时至数天级）。 |
| **M1 Pro Rust 推理** | **<1M 参数 batch=1 用 `candle`（`accelerate` 特性调用 AMX）或 `tract` 纯 CPU 推理；1M–5M 参数配合 Virtual Loss 做 `batch=16–32` 时用 `candle-metal` 或 `ort`** | Batch=1 极小网络上，GPU/ANE 的核调度与 FFI 往返开销（0.2–1.0 ms）高于 CPU 实际算力耗时（<0.1 ms）；优先保证搜索内循环零同步阻塞。 |
| **本地 9B LLM 边界** | **严禁进入实时出牌/响应关键路径**；严格限定于 **非战术异步辅助**（武将人设表水发言、赛后胜率/身份复盘解说、离线规则审查） | 一手实证基准一致表明：零样本 7B–14B LLM 在隐藏信息卡牌博弈中存在严重“知行鸿沟”与胜率短板，且 RTX 3060 上 `Qwen3.5-9B-Q5_K_M` 仅约 30–36 tok/s，单次 CoT 决策需 5–10 秒，无法承担 8 人局高频出牌/响应。 |

---

## 一、搜索算法选型：8 人隐藏身份卡牌博弈的范式对比与病态治理

### 1.1 为何 CFR / DeepCFR / ReBeL / Pluribus 不适合直接照搬到 8 人三国杀

近年来德州扑克与双人零和博弈领域的突破（如 **Pluribus**，Brown & Sandholm, *Science* 2019 [[1]](#ref-1)；**ReBeL**，Brown et al., NeurIPS 2020 [[2]](#ref-2)）确立了“反事实遗憾最小化（CFR）+ 深度受限子博弈求解”的理论标杆，**DeepRole**（Serrino et al., NeurIPS 2019 [[3]](#ref-3)）进一步将其扩展至 5 人隐藏身份游戏 *The Resistance: Avalon*。然而，该范式无法直接迁移至 **8 人军争身份局**，原因在于三道结构性壁垒：

1. **一般和多人博弈的收敛性缺失**：CFR 及其神经网络变体（ReBeL 等）的纳什均衡收敛保证严格建立在**二人零和（Two-Player Zero-Sum）**前提下 [[2]](#ref-2)。8 人军争属于 **三阵营动态联盟的一般和博弈（General-Sum Multi-Faction Game）**，不仅不存在唯一纳什均衡，即便在 6 人德扑中 Pluribus 也放弃了精确均衡保证，转而采用启发式蓝图策略 + 4 种延续策略的深度受限搜索 [[1]](#ref-1)。
2. **公共信念状态（PBS）维度灾难**：ReBeL 与 DeepRole 的核心是在**公共信念空间**上迭代求解 [[2]](#ref-2)[[3]](#ref-3)。*Avalon* 每局只有少数离散的组队提名与任务投票，无手牌与牌堆；而 8 人军争包含 160 张军争牌堆、8 名玩家私密手牌、30 武将的复杂触发技与响应链、以及 105 种隐藏身份组合，其公共信念状态空间远超向量形式 CFR 或神经网络值函数可泛化的上限。
3. **非对称高方差估值**：在 8 人局中，单名玩家的反事实收益高度依赖其余 7 名独立决策者在不同隐藏身份假设下的策略交互，导致深度 CFR 的值网络梯度方差爆炸，难以稳定收敛。

### 1.2 采样树搜索范式横向对比：PIMC vs SO-ISMCTS vs MO-ISMCTS

在扑克/桥牌/斗地主/隐藏身份桌游领域，工程与学界主流的非完全信息在线搜索算法围绕 **Determinization（决定化/可能世界采样）** 展开，其理论基石包括 Frank & Basin (1998) [[4]](#ref-4)、Long et al. (2010) [[5]](#ref-5) 与 Cowling, Powley & Whitehouse (2012) [[6]](#ref-6)。

#### 两大经典理论病态（Pathologies）

1. **Strategy Fusion（策略融合）**（Frank & Basin, 1998 [[4]](#ref-4)；Long et al., 2010 [[5]](#ref-5)）：
   - **定义**：搜索算法错误地假设决策者在未来能够针对属于**同一个信息集**（即当下对己方完全不可区分）的不同隐藏世界状态，采取彼此互斥的分支策略。
   - **在三国杀中的具体表现**：若使用朴素 PIMC（Determinized UCT），每次采样出一个“世界 A（3 号位手里有【闪】）”和“世界 B（3 号位手里无【闪】）”并分别独立求完美信息最优解，PIMC 会假设自己在未来子节点能“看见”对手有没有闪/无懈可击，从而系统性高估【过河拆桥】、【火攻】、【杀】等试探或斩杀动作的期望收益，产生盲目激进的“全知幻觉”。
2. **Non-Locality（非局部性）**（Frank & Basin, 1998 [[4]](#ref-4)；Long et al., 2010 [[5]](#ref-5)）：
   - **定义**：某一步动作的真实最优值不能仅靠当前子树的局部统计孤立确定，因为对手会依据其私有信息（手牌与真实身份）主动引导对局走向对自己有利的分支，从而动态改变隐藏信息的后验分布。
   - **在三国杀中的具体表现**：例如 4 号位在主公仅剩 1 血时放弃对主公出【杀】转而对 5 号位出【杀】——均匀随机采样会仍以高先验概率把 4 号位采样成反贼，忽视其行动已强烈指向“忠臣或控场内奸”，导致搜索对后续回合的阵营配合与集火方向判断失真。

#### 四类搜索方案综合对比

| 维度 | PIMC（Determinized UCT） | **SO-ISMCTS（推荐）** | MO-ISMCTS | 深度受限 CFR / ReBeL |
| :--- | :--- | :--- | :--- | :--- |
| **核心结构** | 采样 $K$ 个完整世界，分别建 $K$ 棵独立完全信息树，根节点投票/均值聚合 [[5]](#ref-5) | 仅维护 **1 棵以观察者信息集为节点的搜索树**；每次迭代采样 1 个一致世界并在该树上沿合法分支下行 [[6]](#ref-6) | 为**每位玩家维护 1 棵独立信息集树**（8 人局需 8 棵树），迭代时同步下行更新 [[6]](#ref-6) | 在公共信念状态（PBS）上做向量化子博弈 CFR 求解 [[2]](#ref-2)[[3]](#ref-3) |
| **Strategy Fusion 缓解** | 差（树内每个世界均按完全信息求解，严重策略融合）[[4]](#ref-4) | **良好**（己方同一信息集共享节点与统计量，强制寻找在多可能世界下稳健的统一动作）[[6]](#ref-6) | 最好（对己方和对手的隐蔽动作均做信息集隔离）[[6]](#ref-6) | 理论上最优（显式均衡求解） |
| **Non-Locality 缓解** | 差（若使用均匀采样）[[5]](#ref-5) | 需叠加 **Belief-Biased Determinization**（信念偏置采样）才能有效缓解 [[6]](#ref-6)[[7]](#ref-7) | 仍需信念加权采样，单独靠多树无法根除隐藏身份导致的非局部性 | 理论内生处理 |
| **8 人局样本效率** | 中（树间不共享统计量，重复搜索浪费预算）[[6]](#ref-6) | **高**（所有模拟预算集中在单棵树，配合可用计数 UCB1 快速收敛）[[6]](#ref-6) | **低**（8 棵树各自维护海量对手私有视图节点，单步数秒预算下统计量极度稀疏） | 极低（状态/信念空间维度爆炸） |
| **适用场景与一手证据** | 桥牌/Skat 等叶节点相关性高、偏置低的吃墩游戏 [[5]](#ref-5) | 斗地主、黑桃（AI Factory 商业手游 [[8]](#ref-8)）、*Secret Hitler* 隐藏身份桌游 [[7]](#ref-7) | 存在大量**部分可观察动作**的游戏（如 *Phantom 4-in-a-row*、盲棋）[[6]](#ref-6) | 双人零和扑克 [[2]](#ref-2)、动作极简的 5 人 *Avalon* [[3]](#ref-3) |

**选型结论**：在 8 人军争身份局中，绝大多数出牌、选目标、掉血、弃牌、摸牌数量与技能发动均为**公开可观察事件**（仅极少数如木牛流马暗置牌、火攻看牌等为局部私有），真正的核心不确定性来自**隐藏身份 + 未知手牌 + 未知牌堆顺序**。Cowling et al. (2012) [[6]](#ref-6) 与 Reinhardt (2020) 在 *Secret Hitler* 上的实证 [[7]](#ref-7) 以及 OpenSpiel 的 ISMCTS 参考实现 [[9]](#ref-9) 均表明，**SO-ISMCTS** 在此类公开动作占主导的隐藏身份/卡牌游戏中拥有最高的计算性价比；而为根治 Non-Locality，必须将其升级为 **Belief-Biased SO-ISMCTS**（见下文及第二节）。

### 1.3 SO-ISMCTS 关键工程细节：UCB 修正、一致采样与分支因子剪枝

1. **可用计数修正的 UCB1（Availability-Aware Selection）**：
   Cowling et al. (2012) [[6]](#ref-6) 指出，在 SO-ISMCTS 中并非所有子节点在当前 Determinization $d$ 下都是合法的（例如当前采样世界里对手没有【无懈可击】或己方摸到的牌不同）。因此选择阶段必须仅在兼容当前采样 $d$ 的合法子节点集合 $C(v, d)$ 中计算 UCB1，且分母/分子中的总访问次数必须使用该子节点**“实际可用的次数” $N_{\text{avail}}(v')$**，而非父节点总访问次数 $N(v)$：
   $$\text{UCB}_{\text{IS}}(v') = \frac{Q(v')}{n(v')} + c \sqrt{\frac{\ln N_{\text{avail}}(v')}{n(v')}}$$
   否则低概率合法动作会被错误地赋予极高的探索加成。

2. **公共历史一致的 Determinization（Consistent Belief-Biased Sampling）**：
   每次迭代在根节点采样完整世界 $d = (\mathbf{r}, H_{\text{unknown}}, D_{\text{deck}})$ 时，必须严格满足：
   - **身份一致性**：按第二节维护的 105 维联合后验 $P(\mathbf{r} \mid h_t)$ 抽取全局身份向量 $\mathbf{r}$，保证未阵亡玩家身份组合严格满足 2 忠 4 反 1 内守恒及已翻开身份的硬约束。
   - **牌池与观测一致性**：从 160 张完整军争牌池中扣除已知牌（己方手牌、全部装备区、判定区、弃牌堆、以及由【观星】/【遗计】/【顺手牵羊】/【火攻展示】等暴露出的已知暗牌），对剩余未知手牌按各玩家当前手牌数做带权无放回抽样。
   - **负证据软约束（Negative-Evidence Weighting）**：若某玩家在前一回合面对【杀】直接掉血未出【闪】，或濒死未出【桃】，在手牌抽样器中将其抽到【闪】/【桃】的权重乘以衰减系数（如 $0.15\text{–}0.25$，而非硬清零，保留“故意卖血/留闪防更高伤害”的可能），再将余牌随机洗入牌堆。

3. **分支因子控制与动作剪枝（Branching-Factor Pruning）**：
   借鉴 Whitehouse et al. (2013) 的知识增强 MCTS [[8]](#ref-8) 与张友杰等人在 *Legends of the Three Kingdoms* GECCO 竞赛中提出的层次化宏策略思想 [[10]](#ref-10)：
   - **组合动作规范化与严格劣势动作剪枝**：军争出牌阶段若允许任意排列组合出牌，分支因子极易突破上百。应将单步决策限定为“从当前合法单动作集合中选择下一个原子动作或结束出牌”，并注入无损规则剪枝：
     - 过滤显然无意义的等价/严格劣势动作（如满血无触发技吃【桃】、对空手牌且无装备目标使用【顺手牵羊】/【过河拆桥】、同花色同点数两张【杀】去重为单一规范代表）；
     - 对“自伤卖血配合”（如郭嘉、司马懿、荀彧、曹操等）通过武将标签白名单豁免剪枝，避免误杀高阶配合。
   - **响应链（闪/桃/无懈可击）的树内折叠**：8 人局中每出一张锦囊（如【南蛮入侵】、【无中生有】、【乐不思蜀】）最多会触发 7–8 次【无懈可击】询问，直接展开会让搜索树深度虚增数倍。工程上应区分：
     - **根节点处于响应窗口时**：完整搜索“响应 vs 不响应”；
     - **树内模拟深层（depth > 2）的响应窗口**：由轻量策略网络或极速确定性规则策略直接判定，不展开额外树节点，将搜索预算集中在真正改变局势的主动出牌决策上。
   - **浅深度截断（Depth-Limited Search）**：8 人军争完整一局常跨越 40–100 个玩家回合，随机 rollout 到终局方差极大且极慢。建议在 **完整一圈（8 个玩家回合）或前瞻 12–16 步决策** 处截断，调用局势评估函数（Phase 1）或轻量价值网络（Phase 2）直接返回三阵营胜率估计向量。
   - **多核并行策略**：在 Apple M1 Pro（8 核：6 性能核 + 2 能效核）上，单步允许思考 2–4 秒：
     - Phase 1（纯 CPU 启发式评估）：采用 **Root Parallelization（根并行，4–6 线程各自运行独立 SO-ISMCTS 树，结束时按访问次数加权聚合根节点动作分布）**，零锁竞争、近似线性加速（Chaslot et al., 2008 [[11]](#ref-11)）。
     - Phase 2（接入神经网络评估）：采用 **带 Virtual Loss（虚拟损失）的树并行 + 异步叶节点批评估** [[11]](#ref-11)，在共享树的同时将多路推理请求合并成 batch，兼顾探索多样性与算力利用率。

---

## 二、身份推断与多阵营博弈：8 人局信念建模与目标函数

### 2.1 学界方法与开源三国杀 AI 的对比分析

#### 1. 开源三国杀 AI 的实战经验（QSanguosha `SmartAI` 与 FreeKill）

在最具代表性的开源三国杀引擎 **QSanguosha**（`Mogara/QSanguosha` [[12]](#ref-12)）及其继承者 **FreeKill**（`Qsgs-Fans/FreeKill` [[13]](#ref-13)）中，核心 AI 脚本（`lua/ai/smart-ai.lua`）构建了一套久经实战检验的启发式身份推断机制：
- **基于动作的意图值累加（Intention Tracking）**：维护玩家对各目标的仇恨/友善意图值（通过 `updateIntention` 等机制，在攻击/拆顺/贴乐/救桃/无懈等事件发生时对施动者施加正负分值），将对主公的友善/敌对度转化为 `evaluateRoleTrends` / `role_evaluation` 里的忠、反、内倾向分。
- **二元阵营映射接口**：在出牌决策层通过 `isFriend(player)` / `isEnemy(player)` 统一抽象敌我关系，并结合已阵亡亮出的身份数进行简单修正。

**工程启示与局限**：QSanguosha 的意图事件表（哪些牌/技能对哪些目标释放蕴含多强的立场信号）是极宝贵的领域先验；但其缺陷同样明显——**各玩家独立打分破坏全局人数守恒**（可能同时判断出 5 个反贼或 0 个内奸），且**线性加分机制极易被“反贼首轮装忠”或“内奸前期保主”欺骗**，难以在树搜索中做概率化的多世界权衡。

#### 2. 学术界的联合贝叶斯滤波 + 演绎逻辑（Exact Joint Bayesian Filtering）

Serrino et al. (NeurIPS 2019, DeepRole [[3]](#ref-3)) 在隐藏身份博弈中指出，将**演绎逻辑硬约束（Deductive Reasoning）**与**联合身份分布的贝叶斯更新**结合，能大幅超越独立边缘估分。

**8 人军争身份局的一个极佳数学性质**：
主公身份从开局即公开，剩余 7 名玩家的身份由 **2 忠、4 反、1 内** 构成，所有合法全局身份排列 $\mathcal{R}$ 的总数仅为：
$$|\mathcal{R}| = \frac{7!}{2!\,4!\,1!} = 105$$
这意味着 **无需粒子滤波（Particle Filter）或近似变分推断——我们可以在微秒级时间内对全部 105 种全局身份排列执行精确贝叶斯滤波（Exact Bayesian Filtering）！**

- **初始化先验 $P_0(\mathbf{r})$**：
  - 己方为非主公玩家时，先将与己方真实身份冲突的排列直接清零（例如己方是忠臣，剩余 6 人的合法排列瞬间缩减至 $\frac{6!}{1!4!1!} = 30$ 种；己方是反贼缩减至 60 种；己方是内奸缩减至 15 种）。
  - 可选叠加**选将与座次微弱先验**（如近主位爆发菜刀更偏反贼、远位防御/辅助更偏忠内，但先验强度应克制，避免过拟合）。
- **硬证据演绎清零（Deductive Zeroing）**：
  - 每当一名玩家阵亡并亮出真实身份 $r_k^*$，所有满足 $r_k \neq r_k^*$ 的排列概率直接置 $0$ 并重归一化。随着战局推进，存活合法排列空间迅速坍缩至个位数，全局人数守恒永远严格成立。
- **软证据贝叶斯更新（Action Likelihood Update）**：
  当玩家 $i$ 在公开局面 $s_t$ 下执行动作 $a_i$ 时，对每一种存活排列 $\mathbf{r} \in \mathcal{R}$ 更新：
  $$P_t(\mathbf{r}) \propto P_{t-1}(\mathbf{r}) \cdot \left[ (1 - \epsilon)\,\pi_{\text{like}}(a_i \mid s_t, r_i, \hat{b}_i) + \epsilon \cdot \frac{1}{|A(s_t)|} \right]$$
  其中：
  - $\pi_{\text{like}}$ 为动作似然模型：
    - **Phase 1**：基于“动作对目标的净收益 $\Delta U(a_i, j)$”与“玩家 $i$ 在假设身份 $r_i$ 下对目标 $j$ 的立场对齐度 $\text{align}(r_i, r_j)$”构造带温度 $\tau$ 的 Softmax 似然（参考 QSanguosha 意图语义，但映射为概率似然）；
    - **Phase 2**：直接由自博弈/蒸馏训练出的轻量神经网络身份头或条件策略头提供校准后的对数似然。
  - **抗欺骗平滑项 $\epsilon$（Mixing Floor，如 $\epsilon \in [0.05, 0.15]$）**：极其关键！它防止反贼前期刻意出 1 张保护主公的牌（演戏）或忠臣释放【南蛮入侵】误伤主公时，将真实排列的后验概率永久打死到接近 $0$；同时引入**信息量自适应温度**：首轮盲狙阶段温度 $\tau$ 较高（更新温和），而“对濒死主公不救桃/出杀补刀”、“盲反集火明反”等高信息量事件温度 $\tau$ 较低（更新果断）。
- **边缘身份与阵营后验**：任意时刻玩家 $i$ 为身份 $c \in \{\text{忠, 反, 内}\}$ 的概率即为 $P_t(r_i = c) = \sum_{\mathbf{r}: r_i = c} P_t(\mathbf{r})$，直接输入给搜索树的状态特征与评估函数。

### 2.2 三阵营动态效用函数与内奸（Renegade）控场/防 Kingmaking 建模

Chen et al. (2024, *Alexandria Engineering Journal* [[14]](#ref-14)) 在以三国杀为案例的多智能体 Stackelberg 博弈研究中指出，主公-忠臣-反贼-内奸的非对称胜利条件天然产生动态联盟与“造王者（Kingmaking）”博弈。在 SO-ISMCTS 反向传播时，树节点绝不能只存单一标量胜率，而必须维护 **3 维阵营期望收益向量** $\mathbf{v} = (v_{\text{LordTeam}}, v_{\text{Rebel}}, v_{\text{Renegade}}) \in [0, 1]^3$（满足 $\sum v = 1$），每个节点轮到玩家 $i$ 选择动作时，依据当前 Determinization $d$ 中玩家 $i$ 的采样身份 $r_i(d)$ 提取对应分量的 UCB 值最大化。

#### 各阵营截断评估（Value Shaping）设计要点

1. **主公 & 忠臣（Lord / Loyalist）**：
   - 主目标最大化 $v_{\text{LordTeam}}$；
   - **主公安全非线性惩罚**：主公血量从 2 降至 1 的惩罚远大于从 4 降至 3（防反贼一轮集火斩杀）；
   - **误杀忠臣惩戒显式建模**：在模拟规则中精确执行“主公杀死忠臣需弃置全部手牌和装备区牌”，使搜索树在不确定 1 血目标是否为忠臣时自动保持谨慎，避免盲目收人头崩盘。
2. **反贼（Rebel）**：
   - 主目标最大化 $v_{\text{Rebel}}$；
   - 显式计入“击杀任意反贼摸 3 张牌”的跨阵营滚雪球效应（包括在己方残血反贼必死时，评估“队友收反贼人头拿 3 牌续爆”的高阶配合价值）。
3. **内奸（Renegade）——核心难点：动态平衡与防 Kingmaking**：
   - **失败病态**：内奸获胜需同时满足两个高门槛条件：（1）主公必须活到最后一个反贼与忠臣阵亡；（2）进入单挑时内奸具备击杀主公的血量/手牌/装备优势。如果截断评估函数不显式编码**双边势均力敌**，浅层搜索中的内奸会退化为“弱化版忠臣”（帮主忠碾压反贼，结果 1v3 必输）或“第五个反贼”（把主公打残，结果反贼收主公直接结束游戏）。
   - **阶段化控场势能函数（Phase-Aware Balance Objective）**：
     令 $S_{\text{lord}}(s)$ 为主忠方存活总战力（按血量、手牌、装备、武将强度加权），$S_{\text{rebel}}(s)$ 为反贼方存活总战力，$S_{\text{self}}(s)$ 为内奸自身状态强度：
     - **阶段 A（多方混战期，存活人数 $\ge 3$）**：
       $$U_{\text{renegade}}(s) = \alpha_1 S_{\text{self}}(s) + \alpha_2 \Phi_{\text{safe}}(\text{HP}_{\text{lord}}) - \alpha_3 \left| S_{\text{lord}}(s) - S_{\text{rebel}}(s) \right| - \alpha_4 N_{\text{loyalist}}(s) - \alpha_5 \text{Exposure}(s)$$
       其中：
       - $\Phi_{\text{safe}}(\text{HP}_{\text{lord}})$ 为主公防暴毙安全项（当主公 $\text{HP} \le 2$ 时权重急剧升高，迫使内奸跳出来救主或压制威胁最大的反贼）；
       - $-\alpha_3 |S_{\text{lord}} - S_{\text{rebel}}|$ 驱动内奸自动**“削强扶弱”**，维持主忠与反贼互相消耗的均势；
       - $-\alpha_4 N_{\text{loyalist}}(s)$ 引导内奸优先清除忠臣（因为后期活着的忠臣比反贼更致命，一旦反贼死光、忠臣尚在，内奸几乎必败）；
       - $-\alpha_5 \text{Exposure}(s)$ 为暴露惩罚（避免过早被全桌识别为内奸而遭双方集火）。
     - **阶段 B（主内单挑期，仅剩主公与内奸）**：
       目标函数平滑切换为纯二人零和单挑胜率 $V_{\text{duel}}(s)$，不再保留任何保主公项，全力斩杀主公。
   - 这种阶段化目标函数在 Phase 1 作为启发式截断估值直接驱动 SO-ISMCTS 控场；在 Phase 2 则作为稀疏终局胜率之外的**密集辅助训练信号**，显著降低内奸策略的学习难度。

---

## 三、轻量神经网络增强可行性（RTX 3060 12 GB 训练 + M1 Pro Rust 推理）

### 3.1 单张 RTX 3060 12 GB 的训练算力与样本复杂度实证评估

#### 1. 目标硬件基线与一手学术标杆对比

根据 NVIDIA 官方规格，**GeForce RTX 3060 12 GB**（Ampere 架构）配备 **3,584 CUDA 核心、12 GB GDDR6 显存、192-bit 位宽、360 GB/s 显存带宽及约 101 Tensor-TFLOPS（稀疏）/ ~51 FP16 Tensor-TFLOPS** [[15]](#ref-15)。将其与主流非完全信息卡牌/桌游 AI 标杆论文的实际训练成本直接对照：

| 标杆系统 | 游戏类型 | 核心算法与网络规模 | 论文实测硬件与训练耗时 | 对本项目的核心启示 |
| :--- | :--- | :--- | :--- | :--- |
| **DouZero** (Zha et al., ICML 2021) [[16]](#ref-16)[[17]](#ref-17) | 3 人斗地主（非对称阵营、大组合动作空间） | Deep Monte Carlo (DMC)；3 套独立 Q 网络，每套为 1 层 LSTM + 6 层 512 宽 MLP（单模型 ~1.5M–2M 参数） | **4× GTX 1080 Ti + 48 CPU 核**，从零自博弈训练约 **30 天** 登顶 Botzone 榜首 [[16]](#ref-16) | 动作直接拼接进状态编码的 $Q(s, a)$ 范式天然适配动态合法动作集；但**纯从零自博弈即便在 3 人斗地主也需 4 卡跑 1 个月**。 |
| **Suphx** (Li et al., MSR 2020) [[18]](#ref-18) | 4 人日本立直麻将 | 深层 CNN + Oracle Guiding（特权信息引导）+ Global Reward Prediction + 在线蒙特卡洛自适应 | 单智能体 **4× Titan XP + 40× Tesla K80（共 44 GPU）训练 2 天**，且前置使用大量人类顶段棋谱做监督预热 [[18]](#ref-18) | 证明**监督预热 + 特权信息引导（Oracle Guiding）**对非完全信息卡牌至关重要，但重型 CNN 大规模 RL 超出单卡消费级 GPU 预算。 |
| **PerfectDou** (Yang et al., NeurIPS 2022) [[19]](#ref-19) | 3 人斗地主 | **Perfect-Information Distillation（PTIE，完美信息蒸馏）** + PPO/GAE：训练期 Critic 输入全员真实手牌，执行期 Actor 仅输入局部观测 | 异步 Actor-Learner 集群，显著超越 DouZero 且收敛速度远快于纯 DMC [[19]](#ref-19) | **最契合 8 人三国杀的范式**：训练期 Critic 读取全部 8 人的真实身份与真实手牌，将价值估计方差砍掉一个数量级。 |
| **Off-Belief Learning** (Hu et al., ICML 2021) [[20]](#ref-20) | Hanabi（隐藏手牌协作） | 信念模型 + RL 自博弈 | 单机 **40 CPU 核 + 3–4 GPU**（1 张训练、2 张推理、1 张信念）[[20]](#ref-20) | 揭示核心瓶颈：**并行环境模拟（CPU Actors）往往先于单卡 GPU 梯度反传成为吞吐瓶颈**。 |
| **KataGo** (Wu, 2019) [[21]](#ref-21) | 围棋 | 残差网络 + **多辅助监督目标**（预测终局归属/分差等密集信号） | 引入辅助目标后将达到同等棋力的自博弈算力消耗降低 **~50 倍** [[21]](#ref-21) | 在单卡预算下，必须给轻量网络加挂**密集辅助预测头**（如 7 人身份后验、下一轮血量变化、阵营战力差），极大提升样本效率。 |

#### 2. 面向“固定 ~30 武将池 + 单张 RTX 3060 12 GB”的可行性结论

- **路线否决（不可行）**：在单张 RTX 3060 上效仿 DouZero 做 **完全从零（tabula rasa）的端到端 8 人自博弈 RL**。8 人局的策略组合复杂度与信用分配（Credit Assignment）难度远高于 3 人斗地主，从随机策略起步在单机 CPU+单卡 3060 上极难在数周内收敛到合理配合与内奸控场。
- **路线可行且高性价比**：**固定 ~30 武将池 + 紧凑结构化特征 + 轻量多头网络（0.5M–2M 参数）+ 三阶段混合训练**：
  1. **状态与动作编码（面向 ~30 武将池）**：
     - 每个玩家编码为一个紧凑实体向量（约 48–64 维：30 武将 ID 嵌入、血量/上限、手牌数、4 件装备槽与 3 判定槽标志、攻击/防御距离、公开身份或贝叶斯身份后验 3 维、历史意图摘要）；8 名玩家构成 $8 \times 64$ 实体序列；
     - 叠加全局上下文（牌堆余量、弃牌堆关键牌统计如已出桃/闪/无懈/杀计数、当前回合阶段、己方手牌计数向量约 60 维）；
     - 借鉴 DouZero [[16]](#ref-16) 将候选动作编码为定长向量（动作类型 + 牌类/花色/点数 + 目标座位特征），以 $f(s, a_k)$ 或交叉注意力评分，完美支持每步动态变化的合法动作集。
  2. **网络体积与单卡训练吞吐估算**：
     - 选用 **轻量 Residual MLP 或 2 层小型 Entity-Self-Attention（$d_{\text{model}}=128\text{–}256$）+ 4 层 256–512 宽残差头**，总参数量控制在 **0.5M–2.0M**。
     - 在 RTX 3060 12 GB 上启用 PyTorch AMP（FP16/BF16 Tensor Core），单模型参数 + 优化器状态仅占 **< 100 MB 显存**，可轻松以 `batch_size = 1024–4096` 运行，每秒可完成数万至十余万样本的梯度更新，GPU 端绝非瓶颈。
  3. **三阶段低成本训练管线（单卡 2–5 天可落地）**：
     - **Stage 1（专家轨迹生成）**：利用 Rust 编写的高速无头军争规则引擎，在 M1 Pro（8 核）+ Bender CPU 上并行运行 Phase 1 的 Belief-Biased SO-ISMCTS（配合多样化温度与少量规则对手池），数小时即可采集 **20,000–50,000 局（约 300 万–800 万决策步）** 含真实上帝视角标注的对局数据。
     - **Stage 2（监督预热 + PTIE 特权蒸馏 + KataGo 辅助头）**：
       - 同时训练 **Policy Head（模仿搜索根分布 $\pi_{\text{MCTS}}$）**、**3-Faction Value Head（预测三阵营胜率）**、**Role Posterior Head（监督预测 7 名非主公玩家的真实身份，交叉熵损失）**，并额外训练一个吃全局上帝视角（全员真实身份+手牌）的 **Privileged Critic**（PerfectDou PTIE 思路 [[19]](#ref-19)）作为软标签蒸馏给局部 Value Head。
       - 单卡 RTX 3060 12 GB 上 **2–6 小时** 即可完成一轮完整训练。
     - **Stage 3（Expert Iteration / 轻量 DMC-PTIE 迭代）**：将训好的轻量网络嵌入 Rust SO-ISMCTS 替换启发式先验与截断估值，生成更强的新一代对局数据，迭代 2–4 轮（总耗时控制在 2–5 天），即可在固定 30 武将池内获得显著超越纯规则/纯启发式搜索的棋力。

### 3.2 Apple M1 Pro（8 核 / 16 GB）上的 Rust 低延迟推理最佳实践

根据 Apple 官方规格，**Apple M1 Pro** 配备 **8 核 CPU（6P+2E，支持 ARM64 NEON 与 Apple AMX 矩阵协处理器）、14 核 GPU、16 核 Neural Engine（ANE）以及 200 GB/s 统一内存带宽** [[22]](#ref-22)。

在 ISMCTS 搜索循环中部署轻量神经网络时，最容易踩的架构陷阱是**盲目把 <1M 参数的模型扔给 GPU 或 CoreML 做 `batch=1` 推理**。对比国际象棋 **Stockfish NNUE**（极浅网络、纯 CPU SIMD 零批处理微秒级推理 [[23]](#ref-23)）与围棋 **KataGo**（深层网络、MCTS 虚拟损失攒批 GPU 推理 [[21]](#ref-21)）两套经典范式，并结合 Rust ML 推理框架一手文档（`pykeio/ort` [[24]](#ref-24)、`huggingface/candle` [[25]](#ref-25)、`sonos/tract` [[26]](#ref-26)、`tracel-ai/burn` [[27]](#ref-27)），对比如下：

| Rust 推理方案 | Apple M1 Pro 加速后端 | Batch=1（<1M 参数）延迟特征 | Batch=16–64（1M–5M 参数）吞吐 | 依赖与部署复杂度 | 适用场景 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **`huggingface/candle`** (`features = ["accelerate"]`) [[25]](#ref-25) | **CPU + Apple `Accelerate.framework`（AMX 矩阵引擎）** | **极低（~0.03–0.15 ms）**，无 GPU 上下文切换与 C++ FFI 拷贝开销 | 高（受限于 CPU 核与内存带宽） | 纯 Rust 生态 + 系统原生 Accelerate，无外部二进制分发负担 | **Phase 2 首选（<1M 参数同步/低并发推理）** |
| **`sonos/tract`** [[26]](#ref-26) | 纯 Rust 编译图优化 + **ARM64 NEON**（不依赖 CoreML） | **极低且极稳定**，冷启动毫秒级，零 FFI 开销 | 中高（纯 CPU） | 纯 Rust 静态链接，直接加载 PyTorch 导出的 ONNX | **Phase 2 强候选**（若追求 PyTorch → ONNX 零胶水无缝导出与极致跨平台确定性） |
| **手写静态前向 + `accelerate-src` (`cblas_sgemm`) / SIMD** | 直接调用 Apple AMX BLAS 或 ARM NEON | **理论极限（~0.02–0.08 ms）**，零动态内存分配（Arena/栈缓冲） | 中高 | 仅需几十行 Rust 代码（针对固定 MLP/残差块），但改网络结构需同步改代码 | 网络架构定型后的极致优化方案（类 Stockfish NNUE 思路） |
| **`huggingface/candle`** (`features = ["metal"]`) [[25]](#ref-25) | **Apple Metal GPU**（原生 `candle-metal-kernels`） | 中（Metal 命令缓冲提交 + 同步等待约 0.2–0.5 ms） | **极高**（充分利用 M1 Pro 14 核 GPU 与 200 GB/s 统一内存） | 纯 Rust 内存空间，依赖轻 | **Phase 2 进阶首选**（若模型升至 2M–5M 且采用 Virtual Loss 攒批 `batch=16–32`） |
| **`pykeio/ort`** (`features = ["coreml"]` / CPU EP) [[24]](#ref-24)[[28]](#ref-28) | ONNX Runtime C++ 包装；支持 CoreML EP（ANE/GPU）或 CPU/XNNPACK | **中高**（C-FFI 边界拷贝 + CoreML 首次编译 `.mlmodelc` 存在秒级冷启动，需开启缓存）[[28]](#ref-28) | 高（CoreML/ANE 适合大 batch 或 CNN/Transformer） | 需绑定/分发 ONNX Runtime C++ 动态库 | 仅当未来模型扩展为重型 Transformer/CNN 且需卸载到 ANE 时选用 |
| **`tracel-ai/burn`** (`cubecl-metal`) [[27]](#ref-27) | CubeCL JIT 编译原生 Metal 着色器 | 低至中（强在静态形状算子融合，框架体积较重） | 高 | 全栈 Rust 深度学习框架（含训练），但仅做推理略显沉重 | 若未来希望完全脱离 Python、在 Rust 内统一训练+推理时再考虑 |

#### M1 Pro 最佳实践建议

1. **先走纯 CPU 路径（`tract` 或 `candle + accelerate`）**：训练端（Bender RTX 3060）使用标准 PyTorch 训练并导出 `safetensors`（供 `candle`）或 `ONNX`（供 `tract`）。只要模型参数在 **0.5M–1.5M** 之间，在 M1 Pro 6 个性能核上各跑独立 SO-ISMCTS 线程，每线程直接做零锁 `batch=1`（或将同一状态下的 $K$ 个合法动作一次打成 `batch=K` 评估 $Q(s, a_{1..K})$！），单次决策前向仅需 **50–200 微秒**，2–3 秒思考时间内可轻松支撑 **5,000–15,000 次带神经网络评估的树节点扩展**。
2. **动作批量化天然契合 DouZero 架构**：即便单个状态是 `batch=1`，由于出牌阶段常有 $K=8\text{–}30$ 个合法候选动作，采用 **状态编码器跑 1 次 + 动作评分头一次打包 `batch=K` 计算**，可天然把矩阵乘法的计算密度拉高一个数量级，完美喂饱 Apple AMX 单元。
3. **仅在模型膨胀至 >2M 参数时切换 Metal 攒批**：当单次 CPU 推理超过 ~0.5 ms 成为瓶颈时，再引入 Virtual Loss 树并行 + 专用 `candle-metal` 推理线程攒批（`batch=16–32`），避免过早引入跨线程批处理队列的工程复杂度。

---

## 四、本地 9B LLM（`Qwen3.5-9B-Q5_K_M`）的真实能力边界

### 4.1 硬件实测吞吐与实时博弈延迟硬约束

目标局域网节点 `Bender` 配备单张 RTX 3060 12 GB（显存带宽 360 GB/s）并运行 `Qwen3.5-9B-Q5_K_M`（`llama-server:8080`）：
- **显存与速度实测**：`Qwen3.5-9B-Q5_K_M` 的 GGUF 权重体积约为 **6.0–6.1 GB** [[29]](#ref-29)，可完整装入 RTX 3060 12 GB 显存并为 KV Cache 保留 ~5–6 GB 空间；受 360 GB/s 显存带宽物理上限约束，在 `llama.cpp` CUDA + Flash Attention 下的实际生成速度（decode）约为 **30–36 tokens/s**（同类 9B 模型 Q4_K_M 约 ~36 tok/s，Q6_K 约 ~27–30 tok/s）[[30]](#ref-30)。
- **8 人军争场景的延迟硬账**：
  - 将 8 人武将、血量、装备、判定、公开弃牌、近两轮行为历史及当前合法动作列表序列化为 Prompt，通常达到 **1,500–3,000 tokens**；
  - 若要求 9B 模型通过思维链（CoT）推理隐藏身份并输出结构化合法动作（约 150–300 output tokens），单次调用端到端耗时 **5–10 秒**；
  - 更致命的是，一局 8 人军争往往有 **7 个 AI 席位**，单回合包含摸牌、出牌、多次【杀】/【闪】/【无懈可击】/【桃】响应询问；单张 RTX 3060 无法低延迟并发服务多个 AI 席位的高频战术决策，会直接把一局游戏拖成数十分钟的卡顿体验。

### 4.2 一手实证研究结论：7B–14B LLM 能否在复杂非完全信息卡牌中提升胜率？

综合 2023–2026 年顶会与 arXiv 一手实证基准，结论高度一致——**未经海量专精 AI 轨迹微调的 7B–14B LLM 在复杂隐藏信息战术卡牌中不仅无法稳定提升胜率，反而系统性弱于规则/搜索/RL 引擎**：

1. **PokerBench**（Zhuang et al., 2025, `arXiv:2501.08328` [[31]](#ref-31)）：
   - 在 11,000 个职业级无限注德州扑克 GTO 场景中，前沿闭源模型 **GPT-4 零样本准确率仅 53.55%**，开源 7B–8B（Llama-2-7B / Llama-3-8B）零样本表现更低；
   - 即使通过监督微调（SFT）让 **Llama-3-8B** 在静态测试集上达到 **78.26% Exact Match / 80.64% Action Accuracy**（账面大幅超越 GPT-4），但在 1,000 手真实单挑对战中，微调后的 Llama-3-8B 仍然输给 GPT-4（GPT-4 净胜约 **+22.20 bb/100**）[[31]](#ref-31)——暴露出小参数 LLM 面对动态对手自适应时的严重“知行鸿沟（Knowing-Doing Gap）”与脆弱性。
2. **Can Large Language Models Master Complex Card Games? (`THUDM/LLM4CardGame`)**（Wang et al., NeurIPS, `arXiv:2509.01328` [[32]](#ref-32)）：
   - 在斗地主、麻将、掼蛋等 **8 款复杂卡牌游戏** 上系统评测 Llama 与 Qwen 系列模型，证实 **零样本/纯 Prompt 无法掌握复杂卡牌博弈**；
   - 模型必须依赖 DouZero / DanZero / Mortal 等传统强专精 AI 生成海量专家对局轨迹进行 SFT 才能逼近专业 AI 水平，且会带来明显的通用能力退化（灾难性遗忘），需要混入通用指令数据缓解 [[32]](#ref-32)。
   - **工程反证**：想靠 9B LLM 做强战术先验，前提是你得先有一个强搜索/RL 老师来喂数据——这在架构上属于本末倒置；既然已经构建了轻量专精搜索/NN 引擎，在线推理速度比 9B LLM 快 4–5 个数量级且棋力更强。
3. **GTBench**（Duan et al., NeurIPS 2024, `arXiv:2402.12348` [[33]](#ref-33)）与 **GameBench**（Costarelli et al., 2024, `arXiv:2406.06613` [[34]](#ref-34)）：
   - 在跨 9–10 个完全/不完全信息博弈环境的系统基准测试中，所有被测开源及闭源 LLM（含 CoT 与 RAP 规划脚手架）的综合胜率与 Bradley–Terry 评分**均落后于人类基线**；GTBench 特别指出，在概率性与不完全信息博弈中，CoT/ToT 提示工程**并不能普遍保证推理收益** [[33]](#ref-33)[[34]](#ref-34)。
4. **隐藏身份社交推理实证：AvalonBench**（`arXiv:2310.05036` [[35]](#ref-35)）、**Werewolf 实证与 LLM+RL**（Xu et al., `arXiv:2309.04658` [[36]](#ref-36) & ICML 2024 `arXiv:2310.18940` [[37]](#ref-37)）、**Meta CICERO**（*Science* 2022 [[38]](#ref-38)）：
   - **AvalonBench** 发现标准 LLM 扮演好人阵营对抗规则坏人机器人时胜率显著低于规则基线，暴露出多步欺骗识别与长期协同的短板 [[35]](#ref-35)；
   - **Xu et al. (ICML 2024)** 证明纯 LLM 存在源自预训练分布的固有行为偏差（intrinsic biases），在狼人杀等竞争性隐藏身份博弈中极易被剥削，必须由 **RL 战略策略做最终动作选择**，LLM 仅负责自然语言候选与对话表达 [[37]](#ref-37)；
   - **Meta CICERO**（*Science* 2022）在 *Diplomacy* 上达到人类顶尖水平的核心架构原则正是**“战略规划与信念计算完全交给搜索+RL 引擎，语言模型严格受控于战略引擎输出的意图来生成对话”** [[38]](#ref-38)。

### 4.3 `Qwen3.5-9B-Q5_K_M` 在本项目的精确职责边界

基于上述一手证据与延迟约束，本项目应将 `Bender:8080` 上的 `Qwen3.5-9B-Q5_K_M` 严格限定为**非战术、非阻塞的语言与解释层**：

| 职责 | 是否允许使用 `Qwen3.5-9B` | 设计方式与降级策略 |
| :--- | :---: | :--- |
| 实时出牌决策 / 目标选择 | **禁止** | 全部由 M1 Pro 端 Rust Belief-SO-ISMCTS（+ Phase 2 轻量 NN）完成 |
| 响应窗口（闪 / 桃 / 无懈可击） | **禁止** | 毫秒级响应由 Rust 搜索/轻量网络/启发式完成 |
| 搜索树内 rollout 或根节点先验 | **禁止** | 延迟差 4–5 个数量级且零样本 9B 先验噪声大，会污染 UCB 收敛 |
| **局内心理战 / 表水发言 / 武将台词** | **强烈推荐（异步）** | 效仿 CICERO [[38]](#ref-38)：Rust 引擎产出结构化意图包（如 `persona=周瑜, pretended_role=忠臣, target=5号位, reason=声称5号位断杀且疑似明反`），异步请求 `llama-server:8080` 生成 1–2 句短台词；**严格不阻塞出牌时钟**（超时 >1.5s 或服务离线自动静默） |
| **赛后复盘与关键转折解说** | **强烈推荐** | 终局后将完整事件日志 + 贝叶斯身份后验演变曲线 + ISMCTS 胜率波动最大的 3–5 个关键回合喂给 `Qwen3.5-9B`，生成人类可读的复盘报告（如“第 4 轮内奸为何放过残血主公转杀明忠”） |
| **离线开发辅助（败局归因）** | **可选推荐** | 离线批量分析自博弈败局日志，辅助人类开发者发现启发式剪枝漏洞或武将技能配合盲区 |

---

## 五、端到端系统架构蓝图与分阶段落地路线

### 5.1 混合硬件协同架构图

```mermaid
flowchart TD
    subgraph M1Pro["服务端：Mac Apple M1 Pro (8C / 16GB, Rust 引擎)"]
        Engine["军争规则引擎 & 公开历史状态机"]
        Bayes["105 维全局身份精确贝叶斯滤波器\n(演绎硬零化 + 抗欺骗似然更新)"]
        Sampler["一致信念偏置采样器\n(角色排列 + 负证据加权手牌/牌堆)"]
        ISMCTS["Belief-Biased SO-ISMCTS\n(4-6 核并行 + 领域剪枝 + 浅截断)"]
        NN["Phase 2 轻量多头网络推理\n(0.5M-2M 参数, candle-accelerate / tract)"]
        Utility["三阵营胜率向量 & 内奸阶段化控场效用"]
        Intent["结构化表水意图 / 复盘日志导出器"]

        Engine --> Bayes
        Bayes --> Sampler
        Sampler --> ISMCTS
        ISMCTS <--> NN
        ISMCTS --> Utility
        ISMCTS --> Engine
        Engine --> Intent
    end

    subgraph Bender["局域网算力节点：Windows Bender (RTX 3060 12GB)"]
        Train["Phase 2 离线训练管线 (PyTorch AMP)\n专家轨迹 SL + PTIE 特权蒸馏 + 辅助头"]
        LLM["Qwen3.5-9B-Q5_K_M\n(llama-server:8080, 30-36 tok/s)"]
    end

    Engine -. "离线导出高速自博弈轨迹" .-> Train
    Train -. "导出 safetensors / ONNX 权重" .-> NN
    Intent -. "异步非阻塞 HTTP (发言/赛后复盘)" .-> LLM
```

### 5.2 分阶段实施路线与验收指标

1. **Phase 1（核心可用强 AI — 纯 Rust 搜索 + 精确贝叶斯信念）**
   - **交付物**：
     - 105 维全局身份排列精确贝叶斯滤波器 + 演绎硬零化 + 抗欺骗平滑项；
     - 公共历史一致的 Determinization 采样器（含负证据手牌权重衰减）；
     - 4–6 核 Root-Parallel Belief-Biased SO-ISMCTS（含可用计数 UCB1、严格劣势动作剪枝、深层响应折叠、1 圈截断 + 三阵营/内奸阶段化控场评估函数）。
   - **目标性能**：Apple M1 Pro 单步 2–3 秒内完成 **3,000–10,000 次模拟**，在固定 ~30 武将池内显著击败纯贪心/纯启发式基准 AI，且内奸表现出明确的前期保主、平衡战力、后期单挑切换行为。
2. **Phase 2（轻量神经网络增强 — RTX 3060 12 GB 训练 + M1 Pro 零拷贝推理）**
   - **交付物**：
     - 固定 ~30 武将池紧凑实体/动作特征编码器；
     - 在 Bender RTX 3060 12 GB 上执行 3 阶段训练（Phase 1 搜索轨迹 SL 预热 + PTIE 完美信息 Critic 蒸馏 + 身份/血量变化辅助头 + 2–3 轮 Expert Iteration），产出 0.5M–2.0M 参数的轻量多头网络；
     - 在 M1 Pro 上使用 `candle`（`accelerate`）或 `tract` 实现纯 CPU 亚毫秒级推理（`<0.2 ms`），接入 SO-ISMCTS 提供根节点先验、动作排序、身份似然校准与叶节点三阵营价值估计。
   - **目标性能**：相对 Phase 1 纯启发式 SO-ISMCTS，8 人全阵营综合胜率与内奸胜率实现统计显著提升，且单步耗时仍稳定在 1–3 秒内。
3. **Phase 3（`Qwen3.5-9B` 异步体验增强 — 不污染核心棋力）**
   - **交付物**：基于 CICERO 分层思想的异步表水/台词生成网关（带严格超时降级）+ 基于身份后验/胜率曲线的赛后复盘报告生成器。

---

## 六、参考文献与一手资料索引

- <a id="ref-1"></a>**[1]** Noam Brown, Tuomas Sandholm. *Superhuman AI for multiplayer poker* (Pluribus). **Science**, 365(6456): 885–890, 2019. DOI: [10.1126/science.aay2400](https://doi.org/10.1126/science.aay2400)
- <a id="ref-2"></a>**[2]** Noam Brown, Anton Bakhtin, Adam Lerer, Qucheng Gong. *Combining Deep Reinforcement Learning and Search for Imperfect-Information Games* (ReBeL). **NeurIPS 2020**. [https://arxiv.org/abs/2007.13544](https://arxiv.org/abs/2007.13544)
- <a id="ref-3"></a>**[3]** Jack Serrino, Max Kleiman-Weiner, David C. Parkes, Joshua B. Tenenbaum. *Finding Friend and Foe in Multi-Agent Games* (DeepRole). **NeurIPS 2019**. [https://arxiv.org/abs/1906.02330](https://arxiv.org/abs/1906.02330)
- <a id="ref-4"></a>**[4]** Ian Frank, David A. Basin. *Search in games with incomplete information: A case study using Bridge card play*. **Artificial Intelligence**, 100(1–2): 87–123, 1998. DOI: [10.1016/S0004-3702(98)00019-2](https://doi.org/10.1016/S0004-3702(98)00019-2)
- <a id="ref-5"></a>**[5]** Jeffrey Long, Nathan R. Sturtevant, Michael Buro, Timothy Furtak. *Understanding the Success of Perfect Information Monte Carlo Sampling in Game Tree Search*. **AAAI-10**, 2010. [https://ojs.aaai.org/index.php/AAAI/article/view/7562](https://ojs.aaai.org/index.php/AAAI/article/view/7562)
- <a id="ref-6"></a>**[6]** Peter I. Cowling, Edward J. Powley, Daniel Whitehouse. *Information Set Monte Carlo Tree Search*. **IEEE Transactions on Computational Intelligence and AI in Games (TCIAIG)**, 4(2): 120–143, 2012. DOI: [10.1109/TCIAIG.2012.2200894](https://doi.org/10.1109/TCIAIG.2012.2200894)
- <a id="ref-7"></a>**[7]** Jack Reinhardt. *Competing in a Complex Hidden Role Game with Information Set Monte Carlo Tree Search* (*Secret Hitler*). **arXiv:2005.07156**, 2020. [https://arxiv.org/abs/2005.07156](https://arxiv.org/abs/2005.07156)
- <a id="ref-8"></a>**[8]** Daniel Whitehouse, Peter I. Cowling, Edward J. Powley, Jeff Rollason. *Integrating Monte Carlo Tree Search with Knowledge-Based Methods to Create Engaging Play in a Commercial Mobile Game*. **AAAI AIIDE 2013**. DOI: [10.1609/aiide.v9i1.12679](https://doi.org/10.1609/aiide.v9i1.12679)
- <a id="ref-9"></a>**[9]** Google DeepMind. *OpenSpiel: A Framework for Reinforcement Learning in Games* (ISMCTS C++/Python reference implementation). GitHub: [https://github.com/google-deepmind/open_spiel](https://github.com/google-deepmind/open_spiel)
- <a id="ref-10"></a>**[10]** Youjie Zhang, Xiang Ding, Zhi Chen. *Solving Legends of the Three Kingdoms Based on Hierarchical Macro Strategy Model*. **ACM GECCO Companion** (Legends of the Three Kingdoms AI Competition track).
- <a id="ref-11"></a>**[11]** Guillaume M. J. B. Chaslot, Mark H. M. Winands, H. Jaap van den Herik. *Parallel Monte-Carlo Tree Search* (Root Parallelization & Virtual Loss). **Computers and Games (CG 2008)**, LNCS 5131. DOI: [10.1007/978-3-540-87608-3_6](https://doi.org/10.1007/978-3-540-87608-3_6)
- <a id="ref-12"></a>**[12]** Mogara. *QSanguosha* (`lua/ai/smart-ai.lua` 开源三国杀 AI 意图与身份评估实现). GitHub: [https://github.com/Mogara/QSanguosha](https://github.com/Mogara/QSanguosha)
- <a id="ref-13"></a>**[13]** Qsgs-Fans. *FreeKill* (开源新一代三国杀框架). GitHub: [https://github.com/Qsgs-Fans/FreeKill](https://github.com/Qsgs-Fans/FreeKill)
- <a id="ref-14"></a>**[14]** Qian Chen, Kanyu Bao, Yulin Wu, Xiaozhen Sun, Xuan Wang, Zoe Lin Jiang, Shuhan Qi, Yifan Li, Lei Cui. *Fairness mechanism and stackelberg strategy for multi-agent systems: A case study of legends of the three kingdoms*. **Alexandria Engineering Journal**, 104: 490–503, 2024. DOI: [10.1016/j.aej.2024.07.125](https://doi.org/10.1016/j.aej.2024.07.125)
- <a id="ref-15"></a>**[15]** NVIDIA Corporation. *GeForce RTX 3060 Family Official Specifications* (3,584 CUDA Cores, 12 GB GDDR6, 192-bit, 360 GB/s). [https://www.nvidia.com/en-us/geforce/graphics-cards/30-series/rtx-3060-3060ti/](https://www.nvidia.com/en-us/geforce/graphics-cards/30-series/rtx-3060-3060ti/)
- <a id="ref-16"></a>**[16]** Daochen Zha, Jingru Xie, Wenye Ma, Sheng Zhang, Xiangru Lian, Xia Hu, Ji Liu. *DouZero: Mastering DouDizhu with Self-Play Deep Reinforcement Learning*. **ICML 2021**. [https://arxiv.org/abs/2106.06135](https://arxiv.org/abs/2106.06135)
- <a id="ref-17"></a>**[17]** Kwai / Daochen Zha et al. *DouZero Official Repository*. GitHub: [https://github.com/kwai/DouZero](https://github.com/kwai/DouZero)
- <a id="ref-18"></a>**[18]** Junjie Li, Sotetsu Koyamada, Qiwei Ye, Guoqing Liu, Chao Wang, Ruihan Yang, Li Zhao, Tao Qin, Tie-Yan Liu, Hsiao-Wuen Hon. *Suphx: Mastering Mahjong with Deep Reinforcement Learning*. **arXiv:2003.13590**, 2020. [https://arxiv.org/abs/2003.13590](https://arxiv.org/abs/2003.13590)
- <a id="ref-19"></a>**[19]** Guan Yang, Minghuan Liu, Weijun Hong, Weinan Zhang, Fei Fang, Guangjun Zeng, Yue Lin. *PerfectDou: Dominating DouDizhu with Perfect Information Distillation*. **NeurIPS 2022**. [https://arxiv.org/abs/2203.16406](https://arxiv.org/abs/2203.16406)
- <a id="ref-20"></a>**[20]** Hengyuan Hu, Adam Lerer, Brandon Cui, Luis Pineda, Noam Brown, Jakob Foerster. *Off-Belief Learning*. **ICML 2021**. [https://arxiv.org/abs/2103.04000](https://arxiv.org/abs/2103.04000)
- <a id="ref-21"></a>**[21]** David J. Wu. *Accelerating Self-Play Learning in Go* (KataGo). **arXiv:1902.10565**, 2019. [https://arxiv.org/abs/1902.10565](https://arxiv.org/abs/1902.10565) | GitHub: [https://github.com/lightvector/KataGo](https://github.com/lightvector/KataGo)
- <a id="ref-22"></a>**[22]** Apple Inc. *Introducing M1 Pro and M1 Max* (Official Architecture & Memory Bandwidth Specifications). [https://www.apple.com/newsroom/2021/10/introducing-m1-pro-and-m1-max-the-most-powerful-chips-apple-has-ever-built/](https://www.apple.com/newsroom/2021/10/introducing-m1-pro-and-m1-max-the-most-powerful-chips-apple-has-ever-built/)
- <a id="ref-23"></a>**[23]** Stockfish Developers. *Stockfish NNUE Architecture & SIMD CPU Inference*. GitHub: [https://github.com/official-stockfish/Stockfish](https://github.com/official-stockfish/Stockfish) & [https://github.com/official-stockfish/nnue-pytorch](https://github.com/official-stockfish/nnue-pytorch)
- <a id="ref-24"></a>**[24]** pykeio. *ort: Safe Rust bindings for ONNX Runtime* (CoreML & CPU Execution Providers). GitHub: [https://github.com/pykeio/ort](https://github.com/pykeio/ort)
- <a id="ref-25"></a>**[25]** Hugging Face. *Candle: Minimalist ML Framework for Rust* (Apple Accelerate & Metal backends). GitHub: [https://github.com/huggingface/candle](https://github.com/huggingface/candle)
- <a id="ref-26"></a>**[26]** Sonos. *tract: Tiny, no-nonsense, self-contained, TensorFlow and ONNX inference in pure Rust*. GitHub: [https://github.com/sonos/tract](https://github.com/sonos/tract)
- <a id="ref-27"></a>**[27]** Tracel AI. *Burn: Comprehensive Dynamic Deep Learning Framework in Rust* (CubeCL Metal backend). GitHub: [https://github.com/tracel-ai/burn](https://github.com/tracel-ai/burn)
- <a id="ref-28"></a>**[28]** Microsoft ONNX Runtime Documentation. *CoreML Execution Provider*. [https://onnxruntime.ai/docs/execution-providers/CoreML-ExecutionProvider.html](https://onnxruntime.ai/docs/execution-providers/CoreML-ExecutionProvider.html)
- <a id="ref-29"></a>**[29]** Qwen Team / Hugging Face. *Qwen3.5-9B Model & GGUF Q5_K_M Quantization Specifications*. [https://huggingface.co/Qwen](https://huggingface.co/Qwen)
- <a id="ref-30"></a>**[30]** `llama.cpp` Official Repository & CUDA Memory-Bandwidth Decode Performance Characteristics. GitHub: [https://github.com/ggml-org/llama.cpp](https://github.com/ggml-org/llama.cpp)
- <a id="ref-31"></a>**[31]** Richard Zhuang, Akshat Gupta, Richard Yang, Aniket Rahane, Zhengyu Li, Gopala Anumanchipalli. *PokerBench: Training Large Language Models to become Professional Poker Players*. **arXiv:2501.08328**, 2025. [https://arxiv.org/abs/2501.08328](https://arxiv.org/abs/2501.08328)
- <a id="ref-32"></a>**[32]** Wei Wang, Fuqing Bie, Junzhe Chen, Dan Zhang, Shiyu Huang, Evgeny Kharlamov, Jie Tang. *Can Large Language Models Master Complex Card Games?* (**THUDM/LLM4CardGame**, NeurIPS). [https://arxiv.org/abs/2509.01328](https://arxiv.org/abs/2509.01328) | GitHub: [https://github.com/THUDM/LLM4CardGame](https://github.com/THUDM/LLM4CardGame)
- <a id="ref-33"></a>**[33]** Jinhao Duan, Renming Zhang, James Diffenderfer, Bhavya Kailkhura, Lichao Sun, Elias Stengel-Eskin, Mohit Bansal, Tianlong Chen, Kaidi Xu. *GTBench: Uncovering the Strategic Reasoning Limitations of LLMs via Game-Theoretic Evaluations*. **NeurIPS 2024**. [https://arxiv.org/abs/2402.12348](https://arxiv.org/abs/2402.12348)
- <a id="ref-34"></a>**[34]** Anthony Costarelli, Mat Allen, Roman Hauksson, Grace Sodunke, Suhas Hariharan, Carlson Cheng, Wenjie Li, Joshua Clymer, Arjun Yadav. *GameBench: Evaluating Strategic Reasoning Abilities of LLM Agents*. **arXiv:2406.06613**, 2024. [https://arxiv.org/abs/2406.06613](https://arxiv.org/abs/2406.06613)
- <a id="ref-35"></a>**[35]** Jonathan Light, Min Cai, Sheng Shen, Ziniu Hu. *AvalonBench: Evaluating LLMs Playing the Game of Avalon*. **arXiv:2310.05036**, 2023. [https://arxiv.org/abs/2310.05036](https://arxiv.org/abs/2310.05036)
- <a id="ref-36"></a>**[36]** Yuzhuang Xu, Shuo Wang, Peng Li, Fuwen Luo, Xiaolong Wang, Weidong Liu, Yang Liu. *Exploring Large Language Models for Communication Games: An Empirical Study on Werewolf*. **arXiv:2309.04658**, 2023. [https://arxiv.org/abs/2309.04658](https://arxiv.org/abs/2309.04658)
- <a id="ref-37"></a>**[37]** Zelai Xu, Chao Yu, Fei Fang, Yu Wang, Yi Wu. *Language Agents with Reinforcement Learning for Strategic Play in the Werewolf Game*. **ICML 2024**. [https://arxiv.org/abs/2310.18940](https://arxiv.org/abs/2310.18940)
- <a id="ref-38"></a>**[38]** Meta Fundamental AI Research Diplomacy Team (FAIR) (Anton Bakhtin, Noam Brown, Emily Dinan, Gabriele Farina, Colin Flaherty, Daniel Fried, Andrew Goff, Jonathan Gray, Hengyuan Hu, et al.). *Human-level play in the game of Diplomacy by combining language models with strategic reasoning* (CICERO). **Science**, 378(6624): 1067–1074, 2022. DOI: [10.1126/science.ade9097](https://doi.org/10.1126/science.ade9097)
