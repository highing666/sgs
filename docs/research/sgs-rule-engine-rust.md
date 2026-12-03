# 开源三国杀规则引擎时机结算机制与 Rust 状态机建模调研

> **研究目标**：面向「100% 严格还原三国杀 OL / 十周年 8 人军争规则」与「在 Apple M1 Pro（8 核、16GB RAM）上支撑每秒数千步以上高速无头模拟与轻量 `clone()`（供 ISMCTS 搜索）」两大核心目标，基于主流开源三国杀引擎一手源码与 Rust 官方语言/生态文档，系统调研规则引擎的时机结算架构与最优 Rust 状态机范式。
>
> **关联议题**：[`highing666/sgs#2`](https://github.com/highing666/sgs/issues/2)

---

## 1. 执行摘要与核心结论

### 1.1 一句话架构决策建议

**在 Rust 中严禁照搬 Lua 协程、C++ 异常栈展开或 OOP 回调对象图；应采用「去函数化显式延续栈（Defunctionalized Explicit Continuation / Resumption Stack）+ 紧凑零堆分配 `Copy`/POD `GameState`（~5–7 KB）+ 静态分派命令-事件管线（零开销泛型 `EventSink`）+ 固定具名可复现 PRNG（`Xoshiro256PlusPlus` / `ChaCha8Rng`）」范式。**

### 1.2 三大开源三国杀引擎与推荐 Rust 架构横向对比

| 维度 | FreeKill（新月杀） | QSanguosha-v2（太阳神三国杀） | Noname（无名杀） | 推荐 Rust 架构（显式延续栈） |
| :--- | :--- | :--- | :--- | :--- |
| **实现语言与运行时** | C++ (Qt) + Lua 5.4 | C++ (Qt) + Lua 扩展 | TypeScript / JS (Promise) | 纯 Rust（无头核心零外部运行时） |
| **事件执行机制** | 每 `GameEvent` 创建一个 Lua 协程，由 `GameLogic:start()` 调度双栈（事件栈 + 清理栈） | 单房间单 `QThread` 原生调用栈 + `throw TriggerEvent` C++ 异常展开 | `GameEventManager` 维护 `eventStack`，`GameEvent` 经 `_triggered` 五态机 + `async`/`ArrayCompiler` 异步驱动 | **纯数据 `FixedVec<Frame, 64>` 显式延续栈** + 同步循环 `step_until_decision()` |
| **同时机多技能排序** | 三段式：early `refresh` → 降序 `priority` 桶 × 座位顺时针（玩家技先于装备/规则技）→ `late_refresh` | 运行时 `const_cast` 原地修改全局 `TriggerSkill` 动态优先级（`priority + len/100`）并 `qStableSort` 重扫 | `arrangeTrigger` 构造 `doingList`（`firstDo` + 座位顺序 + `lastDo`），单人内按最高优先级剪枝询问 | **栈帧 `TriggerWindow`** 记录 `(timing, prio_idx, seat_cursor, invoked_mask)`，无全局可变状态，天然可重入 |
| **无懈可击嵌套** | 将无懈统一为完整嵌套 `UseCard` + `CardEffect`，由 `nullification_skill` 置外层 `isCancellOut = true` | `Room::_askForNullification(..., positive)` 特化布尔翻转递归 | `useCard` 内置 `wuxie` 响应与 `neutralize`/`unneutralize` | **完整嵌套 `UseCard` + `CardEffect` 帧**，`response_to_frame: u8` 索引外层帧，100% 保留用牌/集智/失牌时机 |
| **铁索连环传导** | `ChangeHp` 扣血前立即解源横置并**快照**有序目标表，`Damage:exit()`（`DamageFinished` 后）按快照传导 | `DamageDone` 计房间全局 tag `is_chained`，`DamageComplete` 动态扫描全场传导 | `_lianhuan` / `_lianhuan2` 触发技父事件链 | 严格复刻 FreeKill / OL 语义：`ChangeHp` 快照 `FixedVec<PlayerId, 8>` 到父 `Damage` 帧，`Damage::Exit` 逐一传导 |
| **虚拟牌 / 转化牌** | 统一 `Card` 对象（虚拟牌 `id=0` + `subcards` + `skillNames` + `Global_VS_Pattern`） | `WrappedCard`（实体唯一，禁子牌）与临时堆分配 `Card`/`SkillCard` 分离 | 独立 `VCard` 类承载 `name/suit/number/cards[]` | **牌区仅存实体 `CardId(u8)`**，虚拟牌仅以值类型 `CardPlay` 存在于动作/结算帧与判定区槽位 |
| **RNG 与回放** | 房间隔离纯 Lua `xoshiro256**`（支持种子+决策重演）；客户端另存 `.fk.rep` | 全局 `qrand()`/`qShuffle()`（无房间确定性）；录制 C/S 协议文本流（`.txt`/`.png`） | `Math.random()`（不可设种）；`game.addVideo` 录 UI 动画指令流 | 内嵌 `Xoshiro256PlusPlus`（模拟）/ `ChaCha8Rng`（归档），支持 **Seed + Action 日志确定性事件溯源** |
| **ISMCTS 状态克隆** | 不适用（挂起 Lua 协程无法序列化/克隆） | 不适用（`QThread` 栈 + 指针图 + 全局静态可变状态） | 不适用（JS Promise 闭包无法克隆） | **极速 `memcpy`（~5–7 KB 零堆分配）**，Apple M1 Pro 单核预计十万级步/秒，8 核数百万步/秒 |

---

## 2. 主流开源三国杀规则引擎源码级剖析

### 2.1 回合阶段流转、时机钩子与多技能同时机优先级

#### 2.1.1 FreeKill（新月杀）：协程双栈调度 + Euler-Tour 历史索引 + 三段式触发器

FreeKill 将核心桌面框架（`Qsgs-Fans/FreeKill`）与三国杀规则包（`Qsgs-Fans/freekill-core`）解耦，其事件与时机系统是当前开源三国杀中规则还原度最高、抽象最清晰的实现之一：

1. **每事件独立 Lua 协程与双栈调度**
   - 在 [`Qsgs-Fans/freekill-core/lua/server/gameevent.lua`](https://github.com/Qsgs-Fans/freekill-core/blob/master/lua/server/gameevent.lua) 中，每个 `GameEvent` 定义了四阶段生命周期钩子：`prepare` → `main` → `clear` → `exit`（附带 `extra_clear` / `extra_exit`）。调用 `GameEvent:exec()` 时，会为该事件创建一个独立 Lua 协程 `coroutine.create(function() return self:main() end)`，压入 `game_event_stack` 并 `coroutine.yield(self, "__newEvent")` 交由调度器执行。
   - 在 [`Qsgs-Fans/freekill-core/lua/server/gamelogic.lua`](https://github.com/Qsgs-Fans/freekill-core/blob/master/lua/server/gamelogic.lua) 的 `GameLogic:start()` 主循环中，调度器同时维护 `game_event_stack` 与 `cleaner_stack`（始终优先执行 `id` 更大的最新事件或清理协程）。当发生事件打断（`__breakEvent` 或 `shutdown()`）时，调度器遍历 `game_event_stack` 将目标事件及之上的所有栈帧标记 `killed = true`，随后逐一关闭协程并通过**不可中断的 `GameEvent.ClearEvent`** 执行 `clear()` 清理工作（如将处理区残留牌移入弃牌堆、重置阶段状态），再回到父协程执行 `exit()`。
   - 当需要等待玩家网络响应时，`ServerRoomBase:yield()`（[`Qsgs-Fans/FreeKill/lua/server/roombase.lua`](https://github.com/Qsgs-Fans/FreeKill/blob/master/lua/server/roombase.lua)）向上层 `Scheduler`（[`Qsgs-Fans/FreeKill/src/server/gamelogic/roomthread.cpp`](https://github.com/Qsgs-Fans/FreeKill/blob/master/src/server/gamelogic/roomthread.cpp)）`yield("__handleRequest")`，从而令单条 C++ `RoomThread` 线程能够复用承载默认 200 个房间（`m_capacity = 200`）。

2. **Euler-Tour 区间时间戳 `[id, end_id]` 与历史范围检索**
   - 军争及十周年武将技能大量依赖「本阶段/本回合/本轮次内是否发生过某事件」（如「本回合使用过几张杀」「本阶段失去过牌」）。FreeKill 在 `GameLogic:pushEvent()` 为每个事件分配单调递增的 `id`，并在 `ClearEvent:main()` 结束出栈时记录 `end_id`（`lua/server/gameevent.lua` 与 `gamelogic.lua`），同时按事件基类分类存入 `event_recorder[base_class]`。
   - 借助区间嵌套性质（子事件的 `[child.id, child.end_id]` 严格落在父事件 `[parent.id, parent.end_id]` 内），`GameEvent:searchEvents()` 对 `event_recorder` 执行**二分查找** $O(\log N)$ 即可检索任意 `HistoryPhase` / `HistoryTurn` / `HistoryRound` / `HistoryGame` 范围内的历史事件。

3. **回合阶段流转**
   - 在 [`Qsgs-Fans/freekill-core/ltk/server/events/gameflow.lua`](https://github.com/Qsgs-Fans/freekill-core/blob/master/ltk/server/events/gameflow.lua) 中，`GameEvent.Phase` 严格拆分为三段：
     - `Phase:prepare()`：触发 `EventPhaseChanging` → 若被跳过则触发 `EventPhaseSkipping` 与 `EventPhaseSkipped` 并直接返回 `true` 跳过整个阶段；
     - `Phase:main()`：更新 `player.phase`，依次触发 `EventPhaseStart` → `EventPhaseProceeding` → 按阶段分派（`RoundStart`、`Start`、`Judge` [从判定区末尾 `table.remove(cards)` **后进先出 LIFO** 依次移入处理区并 `doCardEffect`]、`Draw` [`DrawNCards` → `drawCards` → `AfterDrawNCards`]、`Play` [循环触发 `BeforePlayCard` / `StartPlayCard` 与 `PlayCard` 请求直至空回复或 `phase_end`]、`Discard` [排除不受手牌上限限制的牌后强制弃至 `maxCards`]、`Finish`）；
     - `Phase:clear()`：触发 `EventPhaseEnd`，复位 `player.phase`，调用 `room:clearHistory(Player.HistoryPhase)`。

4. **三段式时机钩子与同时机多技能询问顺序**
   - 在 [`Qsgs-Fans/freekill-core/lua/core/trigger_event.lua`](https://github.com/Qsgs-Fans/freekill-core/blob/master/lua/core/trigger_event.lua) 中，`TriggerEvent:exec()` 的执行顺序极具参考价值：
     1. **Early Refresh 阶段（不可打断）**：从 `room.current` 开始顺时针遍历所有玩家，对 `canRefresh` 且非 `late_refresh` 的技能执行状态刷新；
     2. **主触发循环（优先级桶 × 座位顺序）**：
        - 若当前 `GameEvent` 已被 `killed`，则强制降级为 `refresh_only`，跳过全部正常触发；
        - 外层按 `skill_priority_table[event]` 严格降序遍历优先级桶 `prio`；
        - 每个优先级桶内，从 `room.current` 起顺时针遍历每个玩家 `player`；
        - 单玩家内：先过滤出 `isPlayerSkill(player, true)`（玩家自身武将技），全部处理完后再处理非玩家技（装备技、系统规则技等）；
        - 若同优先级且同类别下存在多个可触发技能（且 `prio > 0`），通过 `room:askToChoice(player, ...)` 由玩家自选发动顺序；
        - 通过 `self.invoked_times[skill.name]` 支持单时机可多次触发的技能（`triggerableTimes > 1`），若玩家在 `cost` 阶段取消（`isCancelCost`），则将 `invoked_times` 置为 `-1` 以免无限重复询问；
        - 任意技能返回 `broken = true` 或 `breakCheck()` / `cur_event.killed` 为真时立即中止后续询问；
     3. **Late Refresh 阶段**：再次顺时针执行 `late_refresh` 技能。

#### 2.1.2 QSanguosha-v2（太阳神三国杀）：原生线程阻塞 + C++ 异常展开 + 全局动态优先级

在 [`Mogara/QSanguosha-v2/src/server/roomthread.cpp`](https://github.com/Mogara/QSanguosha-v2/blob/master/src/server/roomthread.cpp) 中：
- **原生线程与异常控制流**：每个房间独占一个 `QThread`（`RoomThread`），规则执行直接运行在 C++ 原生调用栈上。回合中断或游戏结束时（如 `TurnBroken`、`GameFinished`、`StageChange`），直接 `throw TriggerEvent` 利用 C++ 异常栈展开跳回顶层 `actionNormal` / `run()`。
- **动态优先级就地修改与重扫**：`RoomThread::trigger()` 遍历 `skill_table[triggerEvent]` 时，通过 `const_cast<TriggerSkill *>(skill)->setDynamicPriority(priority + (double)len / 100)` 把当前座位偏移编码进浮点数动态优先级，然后 `qStableSort(..., CompareByPriority)`（同分时将 `WeaponSkill` / `ArmorSkill` / `GameRule` 排后）。每次有技能触发后重置 `i = 0` 重头扫描，用 `QList<const TriggerSkill *> triggered` 防重入。
- **架构缺陷**：`const_cast` 篡改全局共享的 `TriggerSkill` 单例字段在多房间并行或高速模拟下直接构成数据竞争；同时 C++ 原生调用栈与 `throw` 导致运行态完全无法序列化或分叉克隆。

#### 2.1.3 Noname（无名杀）：Promise 事件树 + 五态机 + `arrangeTrigger` 动态队列

在 [`libnoname/noname/docs/game-event/lifecycle.md`](https://github.com/libnoname/noname/blob/master/docs/game-event/lifecycle.md)、[`docs/game-event/trigger.md`](https://github.com/libnoname/noname/blob/master/docs/game-event/trigger.md)、[`docs/step-to-async-guide.md`](https://github.com/libnoname/noname/blob/master/docs/step-to-async-guide.md) 与 [`apps/core/noname/library/element/GameEvent/GameEventManager.ts`](https://github.com/libnoname/noname/blob/master/apps/core/noname/library/element/GameEvent/GameEventManager.ts) 中：
- **Promise 事件栈与编译器统一**：`GameEventManager` 维护 `eventStack`。旧式 `"step 0" / "step 1"` 内容函数经 `StepCompiler` 拆为函数数组，新版 `async` 函数经 `AsyncCompiler` 包装，二者最终统一走 `ArrayCompiler`，每步结束后自动 `await event.waitNext()` 等待挂载在 `next` 链上的子事件完成。
- **`_triggered` 五态机**：单个事件在 `loop()` 中依据 `_triggered`（`0`→`XXXBefore`，`1`→`XXXBegin`/`XXXOmitted`，`2`→执行 `content`，`3`→`XXXEnd`/`XXXAfter`，`4`→退出，`5`→`untrigger` 取消）流转。
- **`arrangeTrigger` 嵌套子事件**：`event.trigger(name)` 按座位顺序构造 `doingList`（首尾分别为 `firstDo`、`lastDo` 特殊队列），创建一个独立的 `arrangeTrigger` 子事件。内层循环每次筛选当前角色最高 `priority` 的技能集合，多候选时弹出 `chooseControl`，并且支持触发过程中动态调用 `addTrigger` / `removeTrigger` 增删后续待触发技能（解决「时机中途获得/失去技能」问题）。

---

### 2.2 四大典型嵌套响应栈机制的源码级拆解

#### 2.2.1 无懈可击嵌套（递归抵消栈）

- **FreeKill 实现**（最贴合 OL/十周年规则）：
  - [`ltk/server/events/usecard.lua`](https://github.com/Qsgs-Fans/freekill-core/blob/master/ltk/server/events/usecard.lua) 的 `CardEffect:main()` 依次流经 `fk.PreCardEffect` → `fk.BeforeCardEffect` → `fk.CardEffecting`，每步前后均调用 `effectCancellOutCheck()` 检查 `isCancellOut`（若为真则触发 `fk.CardEffectCancelledOut` 并 `breakEvent()`）。
  - 在 `fk.PreCardEffect` 阶段调用 [`CardSkill:preEffect()`](https://github.com/Qsgs-Fans/freekill-core/blob/master/ltk/core/skill_type/cardskill.lua#L281-L395)：对于锦囊牌，先扫描 `room.alive_players` 找出持有无懈可击或可用无懈转化技的角色列表 `players`，然后调用 [`Util.TrickOffsetFunc()`](https://github.com/Qsgs-Fans/freekill-core/blob/master/lua/core/util.lua#L329-L348) → [`Room:askToNullification()`](https://github.com/Qsgs-Fans/freekill-core/blob/master/ltk/server/room.lua#L2646-L2714)（多玩家竞速 `Request:new(players, "AskForUseCard", 1)`）。
  - 一旦某玩家打出无懈，**并不做简单布尔取反，而是直接把无懈作为一张新的锦囊牌递归调用 `room:useCard(use)`**（设置 `use.toCard = cardEffectData.card`、`use.responseToEvent = cardEffectData`）。该无懈进入自己的 `CardEffect` 后再次触发 `preEffect` 询问对这张无懈的无懈；若最内层无懈未被抵消，则执行 [`standard_cards/pkg/skills/nullification.lua`](https://github.com/Qsgs-Fans/freekill-core/blob/master/standard_cards/pkg/skills/nullification.lua) 的 `on_effect`：`effect.responseToEvent.isCancellOut = true`，从而抵消其所指向的外层锦囊效果。
- **QSanguosha-v2 实现**：
  - [`src/server/room.cpp`](https://github.com/Mogara/QSanguosha-v2/blob/master/src/server/room.cpp#L1045-L1185) 中 `Room::isCanceled()` 调用 `Room::_askForNullification(trick, from, to, positive, aiHelper)`，在玩家竞速响应后通过 `result = !_askForNullification(card, repliedPlayer, to, !positive, aiHelper)` 递归翻转布尔值返回。
  - **局限性**：虽然先调用了一次 `useCard()` 触发用牌时机，但无懈本身的生效流程被特化剥离于通用 `CardEffect` 之外，面对涉及「修改锦囊效果/不可被无懈/响应事件溯源」的复杂技能扩展性不如 FreeKill。
- **规则建模结论**：OL/十周年军争中，无懈可击是一张标准的普通锦囊（会正常触发黄月英【集智】、陆逊【连营】、失去手牌、锦囊生效前/后等全部时机），因此 **必须采用 FreeKill 式「统一嵌套 `UseCard` + `CardEffect` 帧」模型**。

#### 2.2.2 濒死求桃循环与嵌套濒死

- **FreeKill 实现**：
  - [`ltk/server/events/hp.lua`](https://github.com/Qsgs-Fans/freekill-core/blob/master/ltk/server/events/hp.lua#L120-L133) 中 `ChangeHp:main()` 在 `fk.HpChanged` 之后检测到 `who.hp < 1` 且 `num < 0` 且未 `preventDying` 时，立即插入 `room:enterDying()`。
  - [`ltk/server/events/death.lua`](https://github.com/Qsgs-Fans/freekill-core/blob/master/ltk/server/events/death.lua#L20-L60) 中 `Dying:main()` 置 `dying = true` → 触发 `fk.EnterDying` → 若仍 `hp < 1`，按当前回合起始的 `room:getAlivePlayers()` 顺时针依次对每位存活角色 `p` 触发 `fk.AskForPeaches`（由系统规则技循环询问该角色使用【桃】或濒死【酒】，直至濒死角色 `hp > 0`、死亡或该角色取消）→ 随后触发 `fk.AskForPeachesDone`（若仍 `hp < 1` 则由规则技调用 `killPlayer()` 执行 `GameEvent.Death`：`BeforeGameOverJudge` → `GameOverJudge` → `Death` → `BuryVictim` → `Deathed`）→ 最后在 `Dying:clear()` 重置 `dying = false` 并触发 `fk.AfterDying`。
- **QSanguosha-v2 & Noname 实现**：
  - QSanguosha-v2（[`src/server/room.cpp`](https://github.com/Mogara/QSanguosha-v2/blob/master/src/server/room.cpp#L195-L220)）用 `CurrentDying` 列表栈、Noname（[`apps/core/noname/library/element/content.ts`](https://github.com/libnoname/noname/blob/master/apps/core/noname/library/element/content.ts#L12399-L12460)）用 `_status.dying.unshift(player)` 均显式维护**濒死栈**——因为军争中完全可能出现「A 濒死 → 某技能结算导致 B 扣血进入嵌套濒死 → 先完整结算 B 的求桃与阵亡 → 再继续 A 的求桃」。显式延续栈天然支持任意深度嵌套濒死。

#### 2.2.3 铁索连环属性伤害传导（关键快照时机）

- **FreeKill 实现（精确契合 OL/十周年规则）**：
  - 扣血前快照与重置：在 [`ltk/server/events/hp.lua`](https://github.com/Qsgs-Fans/freekill-core/blob/master/ltk/server/events/hp.lua#L68-L78) 的 `ChangeHp:main()` 中，**先于 `fk.BeforeHpChanged`** 判断 `Fk:canChain(damageData.damageType) and damageData.to.chained`：
    1. 立即重置受伤害者横置状态 `damageData.to:setChainState(false)`；
    2. 若本伤害不是已传导的伤害（`not damageData.chain`），标记 `damageData.beginnerOfTheDamage = true`，并**立即按座次快照**全场其余处于横置状态的角色列表 `damageData.chain_table`。
  - 伤害结束后传导：在 [`ltk/server/events/hp.lua`](https://github.com/Qsgs-Fans/freekill-core/blob/master/ltk/server/events/hp.lua#L285-L314) 的 `Damage:exit()` 中（即 `fk.DamageFinished` 触发完毕、且原目标的卖血技/濒死结算全部完成后），按顺序遍历 `damageData.chain_table`，对每个**此时仍存活且仍处于横置状态**的角色发起新的 `room:damage({ ..., chain = true })`。
- **QSanguosha-v2 对比**：
  - [`src/server/gamerule.cpp`](https://github.com/Mogara/QSanguosha-v2/blob/master/src/server/gamerule.cpp#L452-L495) 在 `DamageDone` 仅对房间全局 tag `is_chained` 做整数自增，在 `DamageComplete` 时才重置横置并**动态扫描** `getAllPlayers()` 传导——当卖血技中途将他人横置或发生嵌套属性伤害时，与 OL/十周年「确定传导队列时点」存在细微规则偏差。

#### 2.2.4 判定与改判

- **FreeKill 实现**（[`ltk/server/events/judge.lua`](https://github.com/Qsgs-Fans/freekill-core/blob/master/ltk/server/events/judge.lua)）：
  - `Judge:main()` 依次执行：`fk.StartJudge` → 亮出牌堆顶 1 张牌移入 `Card.Processing`（应用 `filterCard` 锁定变形）→ `fk.AskForRetrial`（按当前回合起始顺时针询问司马懿【鬼才】、张角【鬼道】等改判技）→ `fk.FinishRetrial` → 计算判定结果 → `fk.FinishJudge`（如郭嘉【天妒】在此拿走处理区判定牌）→ `Judge:clear()` 检查该牌是否仍在 `Card.Processing` 且未 `skipDrop`，若是则移入 `Card.DiscardPile`。
  - `changeJudge()` 统一支持「弃置原判定牌（鬼才）」「换取原判定牌（鬼道 `exchange = true`）」及「打出改判（`response = true`）」。
- **QSanguosha-v2 & Noname**：流程高度一致（`StartJudge` → 顺时针 `AskForRetrial` → `FinishRetrial` → `FinishJudge`），Noname 另以 `player.judging` 栈支持嵌套判定（[`content.ts`](https://github.com/libnoname/noname/blob/master/apps/core/noname/library/element/content.ts#L12977-L13030)）。

---

### 2.3 虚拟牌/转化牌与牌区移动/所有权追踪

#### 2.3.1 三种虚拟牌/转化牌建模对比

| 引擎 | 核心类型与机制 | 优点 | 缺陷（尤其在 Rust 下） |
| :--- | :--- | :--- | :--- |
| **FreeKill** | [`ltk/core/card.lua`](https://github.com/Qsgs-Fans/freekill-core/blob/master/ltk/core/card.lua)：实体牌 `id >= 1`，虚拟牌 `id = 0` + `subcards: integer[]` + `fake_subcards` + `skillNames` + `Global_VS_Pattern` 预匹配表达式 | 统一接口，支持无实体虚拟牌、单子卡转化（武圣/龙胆）、多子卡转化（丈八蛇矛）与多技能叠名（芳魂+龙胆+朱雀羽扇） | 动态表 + 字符串正则 `Exppattern` 运行时解析，性能与内存开销高 |
| **QSanguosha-v2** | [`src/core/wrapped-card.h`](https://github.com/Mogara/QSanguosha-v2/blob/master/src/core/wrapped-card.h) + [`card.h`](https://github.com/Mogara/QSanguosha-v2/blob/master/src/core/card.h)：实体牌强制一对一包装为 `WrappedCard`（严禁 `subcards`，承载锁定技变形）；转化牌临时堆分配 `Card`/`SkillCard` | 明确隔离了「物理实体牌」与「临时虚拟牌」概念 | 临时虚拟牌需手写 `if (card->isVirtualCard()) delete card`，易泄漏/悬垂；`WrappedCard` 需持续同步脏状态 |
| **Noname** | [`apps/core/noname/library/element/vcard.js`](https://github.com/libnoname/noname/blob/master/apps/core/noname/library/element/vcard.js)：独立 `VCard` 对象，含 `name/suit/number/nature/cards[]` 与 `getCacheKey()` | 结构轻量直观，区分实体 `Card` 与逻辑 `VCard` | 依赖 JS 动态属性复制与对象引用共享 |

**OL/十周年军争虚拟牌花色/点数派生规则**（在 FreeKill `Card:addSubcards` 及 `matchVSPattern` 中均有体现）：
- **0 张实体子卡**（纯虚拟牌）：无花色（`NoSuit`）、无色（`NoColor`）、点数 `0`；
- **1 张实体子卡**（如关羽【武圣】、赵云【龙胆】、大乔【国色】、甘宁【奇袭】）：继承唯一子卡的花色、颜色与点数；
- **≥2 张实体子卡**（如【丈八蛇矛】、黄忠/张辽等双牌转化）：无花色（`NoSuit`）、点数 `0`；若全部子卡同为红色则逻辑颜色为红，全为黑色则逻辑颜色为黑，一红一黑则为无色（`NoColor`）——这对判定【仁王盾】、大乔/曹操/【无双】或花色相关技能至关重要！

#### 2.3.2 牌区移动与所有权一致性（防「幽灵牌/复制牌」的关键不变量）

在 [`Qsgs-Fans/freekill-core/ltk/server/events/movecard.lua`](https://github.com/Qsgs-Fans/freekill-core/blob/master/ltk/server/events/movecard.lua) 中，FreeKill 将全游戏卡牌划分为 **8 个互斥区域**：
`PlayerHand`（手牌区）、`PlayerEquip`（装备区）、`PlayerJudge`（判定区）、`PlayerSpecial`（武将牌上/旁，如权/田/创）、`Processing`（处理区）、`DrawPile`（牌堆）、`DiscardPile`（弃牌堆）、`Void`（移出游戏区）。

最关键的工程细节位于 `MoveCards:main()` 的 **`fk.BeforeCardsMove` 之后**：
> 在触发 `fk.BeforeCardsMove` 后，引擎**逐条重新校验 `room:getCardArea(info.cardId) == info.fromArea and room:getCardOwner(info.cardId) == data.from`**；如果某张牌在 `BeforeCardsMove` 期间已被其他技能插结移走，则自动从本次移动批次中剔除该 `moveInfo`！

这一二次校验机制直接根除了三国杀引擎中最臭名昭著的「插结移动导致一张实体牌同时出现在两个区域」Bug。在 Rust 中，配合「单源真值位置表 `card_loc: [CardLocation; 164]`」，甚至可以用 `debug_assert!` 在每次移动前后做 $O(1)$ 全局守恒校验（全盘 160 张实体牌总数为恒定不变量）。

---

### 2.4 确定性随机数（Seeded RNG）与事件溯源回放设计

对比三大引擎的一手源码，差异极为鲜明：
1. **QSanguosha-v2**：[`src/server/room.cpp`](https://github.com/Mogara/QSanguosha-v2/blob/master/src/server/room.cpp#L1020) 多处直接调用全局 Qt `qrand()` 与 `qShuffle()`，未按房间隔离种子。其回放系统（[`src/util/recorder.h`](https://github.com/Mogara/QSanguosha-v2/blob/master/src/util/recorder.h)、[`src/util/recorder.cpp`](https://github.com/Mogara/QSanguosha-v2/blob/master/src/util/recorder.cpp)、[`src/core/record-analysis.cpp`](https://github.com/Mogara/QSanguosha-v2/blob/master/src/core/record-analysis.cpp)）仅记录带毫秒时间戳的「服务端→客户端网络包文本流」（支持 `TXT2PNG` 隐写压缩），本质是**UI 协议录像**，无法用于逻辑重演或树搜索。
2. **Noname**：[`apps/core/noname/library/element/gameEvent.ts`](https://github.com/libnoname/noname/blob/master/apps/core/noname/library/element/gameEvent.ts#L1037-L1051) 的 `getRand()` 直接调用不可设种的原生 `Math.random()`；回放依赖 `game.addVideo(...)` 记录渲染动画序列。
3. **FreeKill**：在三大引擎中**唯一实现了房间级确定性 PRNG**——[`lua/lib/xoshiro256starstar.lua`](https://github.com/Qsgs-Fans/FreeKill/blob/master/lua/lib/xoshiro256starstar.lua) 以纯 Lua 5.4 实现 `xoshiro256**` 并封装为 `ServerRoomBase._rng`（[`lua/server/roombase.lua`](https://github.com/Qsgs-Fans/FreeKill/blob/master/lua/server/roombase.lua#L42-L43) 与 [`L575-L600`](https://github.com/Qsgs-Fans/FreeKill/blob/master/lua/server/roombase.lua#L575-L600)），源码注释明确指出其设计目的正是「脱离全局随机状态，仅凭随机数种子与玩家决策即可完整重现整局」。同时客户端也保留压缩录像 `.fk.rep`（[`src/client/client.cpp`](https://github.com/Qsgs-Fans/FreeKill/blob/master/src/client/client.cpp#L222-L258)）用于观战与复盘。
4. **Rust 生态官方确定性规范**（[The Rust Rand Book — Portability & Reproducibility](https://rust-random.github.io/book/update-0.8.html) / [`rand::rngs`](https://docs.rs/rand/latest/rand/rngs/index.html)）：
   - 官方文档明确将 `StdRng` 与 `SmallRng` 标记为 **non-portable**（底层算法可随 crate 版本升级或 32/64 位架构变更），**禁止用于跨版本确定性回放**；
   - 高频模拟与 ISMCTS 节点分支推荐使用固定具名的 [`rand_xoshiro::Xoshiro256PlusPlus`](https://docs.rs/rand_xoshiro/latest/rand_xoshiro/struct.Xoshiro256PlusPlus.html)（仅 32 字节状态，支持 `Clone`/`Serialize`，统计质量与速度极佳）；
   - 若需要跨平台、跨版本的长期对局录像归档或加密级不可预测性，则推荐 [`rand_chacha::ChaCha8Rng`](https://docs.rs/rand_chacha/latest/rand_chacha/struct.ChaCha8Rng.html)（The Rust Rand Book 官方推荐的可复现算法）。

---

## 3. 直接照搬 Lua/C++ OOP 回调或协程架构到 Rust 会踩哪些坑？

结合 Rust 官方语言模型（[The Rustonomicon — Aliasing](https://doc.rust-lang.org/nomicon/aliasing.html)、[`std::pin`](https://doc.rust-lang.org/std/pin/index.html)、[`std::ops::Coroutine`](https://doc.rust-lang.org/std/ops/trait.Coroutine.html)），将 FreeKill / QSanguosha / Noname 的架构直接翻译到 Rust 会撞上 **6 个结构性硬坑**：

### 坑 1：别名与可变性冲突（Aliasing XOR Mutability）引发借用灾难或重入 Panic
- 在 QSanguosha 与 FreeKill 中，`Room` 同时持有 `players`、`skill_table`、`event_stack`，而触发技方法签名本质是 `trigger(room, target, player, data)`，在遍历 `room.players` / `room.logic.skill_table` 的**过程中**就会回调修改 `room`（如摸牌、扣血、触发嵌套事件甚至动态增删技能）。
- 在 Rust 中，`&mut Room` 具有严格独占语义（[Rustonomicon: Aliasing](https://doc.rust-lang.org/nomicon/aliasing.html)），借用检查器会在编译期直接拒绝「边不可变借用 `room.players` / `room.skills` 边传入 `&mut room`」。
- 若试图用 `Rc<RefCell<Player>>` + `Rc<RefCell<Room>>` 绕过编译期检查，则在**合法重入路径**（如无懈嵌套无懈、卖血触发二次伤害、A 濒死期间触发 B 濒死）下，外层 `borrow_mut()` 尚未释放而内层再次请求同一对象的 `borrow_mut()`，必然触发运行时 **`BorrowMutError` panic**。

### 坑 2：`async/await` 与 `std::ops::Coroutine` 无法 `Clone` 与序列化，彻底阻断 ISMCTS
- 这是**面向 AI 搜索（ISMCTS）场景最致命的架构陷阱**。
- Rust 的 `async fn` 与 `std::ops::Coroutine` 由编译器降级为匿名、`!Unpin` 的**自引用状态机**（跨 `.await`/`yield` 存活的局部变量引用同一状态机内的另一字段，参见 [`std::pin`](https://doc.rust-lang.org/std/pin/index.html) 与 [`std::ops::Coroutine`](https://doc.rust-lang.org/std/ops/trait.Coroutine.html)）。
- 这些编译器生成的 `Future` / `Coroutine` **均不实现 `Clone` 与 `Serialize`**！而 ISMCTS 在任何一个决策点（无论是出牌阶段、还是嵌套在「南蛮入侵 → 卖血 → 濒死求桃 → 无懈可击」深处）都必须对当前 `GameState` 执行 `clone()` + determinization（重洗隐藏牌）来展开数千条模拟轨迹。如果把规则控制流藏在挂起的 `Future` 或协程里，引擎根本无法在决策点分叉克隆！

### 坑 3：有栈协程（Stackful Coroutine）不可按字节拷贝且破坏缓存局部性
- 若通过第三方库（如 `corosensei`）引入类似 Lua 的有栈协程，每个事件/房间需分配独立原生栈（通常数 KB–数十 KB），且栈帧内部充斥指向本栈绝对地址的指针与寄存器上下文；对栈内存做 `memcpy` 克隆会产生悬垂栈指针（直接触发未定义行为 UB），无法用于 MCTS 树搜索。

### 坑 4：OOP 对象图、循环引用与动态字典毁灭 `clone()` 吞吐
- FreeKill 中 `GameEvent.parent` 指针链、`all_game_events` 无限增长的历史事件表，以及大量以字符串为键的动态字典（`skill_data`、`mark`、`extra_data`、`tag`），如果直译为 Rust 的 `Vec<Box<GameEvent>>` + `HashMap<String, Value>`：
  - 单次 `GameState::clone()` 将退化为**数百次堆分配（`malloc`/`free`）+ 哈希表重拷贝 + 字符串深拷贝**；
  - 不仅单次克隆从纳秒级跌至几十微秒级，而且指针跳转（pointer chasing）会彻底摧毁 Apple M1 Pro 的 L1/L2 缓存局部性，在 8 核并行模拟时还会触发全局内存分配器锁竞争。

### 坑 5：C++ 异常式栈展开（`throw TurnBroken`）在 Rust 中反模式且不安全
- QSanguosha 用 `throw TriggerEvent` 强行跳过多层函数返回；Rust 中 `panic::catch_unwind` 是为异常故障设计的高开销机制（且 `panic = "abort"` 下不可用），绝不能作为高频正常业务控制流（如回合中断、伤害防止），且极易遗漏 `PhaseEnd` / 处理区回收等清理不变量。

### 坑 6：将带状态的技能打包为 `Vec<Box<dyn TriggerSkill>>` 阻碍克隆与内联
- 若把技能逻辑与技能运行时状态耦合在 trait object 中放进 `GameState`，则克隆 `GameState` 必须克隆整个 trait object 列表（需 `dyn-clone` 堆分配），同时每次时机遍历都要经过虚表动态派发，阻碍 LLVM 内联优化。

---

## 4. 推荐的 Rust 状态机范式：去函数化显式延续栈 + 紧凑值状态 + 命令-事件管线

为同时满足 **100% 严格还原 OL/十周年 8 人军争规则** 与 **Apple M1 Pro 每秒数千至数万步（乃至数百万步）高速无头模拟 + 纳秒级 `clone()`**，推荐如下四位一体的 Rust 架构设计。

### 4.1 顶层契约：OpenSpiel 风格纯同步步进 + 零开销泛型 `EventSink`

借鉴 Google DeepMind [OpenSpiel (`open_spiel/spiel.h`)](https://github.com/google-deepmind/open_spiel) 的经典博弈引擎接口（`Clone()` / `LegalActions()` / `ApplyAction()`），规则内核完全无头、无 IO、无异步运行时，对外仅暴露纯确定性同步状态转换函数：

```rust
pub enum StepOutcome {
    /// 暂停在某个玩家（或同时多玩家竞速，如无懈可击）的决策点
    NeedDecision(DecisionPrompt),
    /// 8 人军争胜负已分（主忠 / 反贼 / 内奸）
    GameOver(GameResult),
}

pub trait EventSink {
    fn emit(&mut self, event: DomainEvent);
}

/// 无头 ISMCTS 模拟使用零大小类型（ZST），单态化后编译器完全擦除所有事件日志构造开销
pub struct NoopSink;
impl EventSink for NoopSink {
    #[inline(always)]
    fn emit(&mut self, _event: DomainEvent) {}
}

impl RuleEngine {
    /// 推进显式延续栈，直到遇到下一个决策点或终局
    pub fn step_until_decision<S: EventSink>(
        &self,
        state: &mut GameState,
        sink: &mut S,
    ) -> StepOutcome { ... }

    /// 枚举当前决策点的全部合法动作（供 ISMCTS 扩展节点与合法性校验共享同一套真值）
    pub fn legal_actions(
        &self,
        state: &GameState,
        prompt: &DecisionPrompt,
        out: &mut FixedVec<Action, 128>,
    ) { ... }

    /// 提交一个已校验的合法动作，继续步进到下一个决策点
    pub fn apply_action<S: EventSink>(
        &self,
        state: &mut GameState,
        action: Action,
        sink: &mut S,
    ) -> Result<StepOutcome, RuleError> { ... }
}
```

**关键收益**：
- **合法动作生成与规则校验同源**：AI 搜索与人类客户端共享同一套 `legal_actions` / `validate_action`，杜绝「AI 模拟规则与真实对局规则漂移」。
- **无头零损耗、联机全可观测**：ISMCTS 用 `NoopSink` 跑全速；联机服务端与 UI 复盘用 `RecordingSink` 接收全部原子领域事件。

---

### 4.2 数据与逻辑分离：不可变静态库 + 紧凑可 `Copy` 扁平 `GameState`

1. **全整数句柄与自定义 `Copy` 定长栈数组 `FixedVec`**
   - 全部实体采用极窄整数句柄：`PlayerId(u8)`（0..8）、`CardId(u8)`（0..164，覆盖 160 张 OL/十周年军争牌堆及少量衍生/EX 牌）、`SkillId(u16)`、`GeneralId(u16)`。
   - **重要工程细节**：知名 crate [`arrayvec::ArrayVec`](https://docs.rs/arrayvec/latest/arrayvec/struct.ArrayVec.html) 因实现自定义 `Drop` 而**不支持 `Copy`**（仅支持 `Clone`）。对于内部元素均为 `Copy` 的牌堆/栈帧/目标列表，自定义一个 ~30 行的 `#[derive(Copy, Clone)] pub struct FixedVec<T: Copy, const N: usize> { buf: [T; N], len: u16 }`（或采用 `tinyvec::ArrayVec`），可使整个 `GameState` 成为 **POD / 平凡可拷贝类型**，`.clone()` 由 LLVM 直接优化为单次 `memcpy`！

2. **静态规则表 vs 运行时状态严格分离**
   - 160 张牌的静态牌面（花色、点数、牌名、基本/锦囊/装备类型）存放在只读 `static CARD_DB: [CardMeta; 164]`；
   - 所有武将技能触发逻辑以**无状态纯函数**形式注册在只读 `RuleEngine` 的静态触发索引表 `timing_table: [&'static [SkillHook]; TIMING_COUNT]`（启动时按 `priority` 降序预排好，运行时只读不写，彻底根除 QSanguosha 的 `const_cast` 与每步排序开销！）；
   - `GameState` 仅保存极轻量的每玩家运行时状态（武将 ID、技能启用/失效位图 `u64`、限定技/觉醒技位图、阶段/回合使用次数与标记）。

3. **单源真值牌区表示与位图加速**
   - 物理牌唯一归属数组：`card_loc: [CardLoc; 164]`（枚举：`DrawPile` / `DiscardPile` / `Processing` / `Hand(PlayerId)` / `Equip(PlayerId, EquipSlot)` / `Judge(PlayerId)` / `Special(PlayerId, PileTag)` / `Void`）。
   - 有序容器：`draw_pile: FixedVec<CardId, 164>`、`discard_pile: FixedVec<CardId, 164>`、`processing: FixedVec<CardId, 32>`，以及每玩家的 `hand: FixedVec<CardId, 64>`、`equips: [Option<CardId>; 5]`、`judge: FixedVec<JudgeSlot, 8>`（LIFO 栈，存 `(CardId, DelayedTrickKind)` 支持国色等转化延时锦囊）、`special: FixedVec<(CardId, PileTag), 16>`。
   - 可选辅助位图：`hand_mask: [[u64; 3]; 8]`（192 bit 覆盖 164 张牌）可 $O(1)$ 判断牌是否存在、批量过滤红/黑/基本/锦囊牌，并直接服务于 ISMCTS 的已知/未知牌掩码计算。

4. **Apple M1 Pro（8 核、16GB RAM）内存占用与吞吐量预算**

| `GameState` 组成部分 | 紧凑结构 | 估算大小 |
| :--- | :--- | :--- |
| 牌区真值表 + 公共牌堆（抽/弃/处理区） | `card_loc[164]` + 3 × `FixedVec` | ~0.6 KB |
| 8 名玩家牌区（手/装/判/武将牌上） | 8 × (`FixedVec<u8, 64>` + 装备/判定/特殊) | ~0.8 KB |
| 8 名玩家战斗与技能状态 | HP/MaxHP/身份/横置/翻面/酒/标记/位图 | ~0.8 KB |
| **显式延续栈 `ResumptionStack`** | `FixedVec<Frame, 64>`（单帧紧凑对齐 ~48–64 B） | ~3.2–4.0 KB |
| 轻量作用域历史摘要（阶段/回合/轮次） | 计数结构 + 近期事件定长环形缓冲 | ~0.5 KB |
| 内嵌确定性 PRNG | `Xoshiro256PlusPlus` | 32 B |
| **整局完整 `GameState` 合计** | **单一连续内存块，零堆分配** | **~6.0–6.7 KB** |

- **性能分析**：根据 Apple 官方 M1 Pro 发布规格（[Apple Newsroom, 2021-10-18](https://www.apple.com/newsroom/2021/10/introducing-m1-pro-and-m1-max-the-most-powerful-chips-ever-built/)），M1 Pro 具备高达 **200 GB/s** 统一内存带宽，且单核 L1 数据缓存足以完整容纳多份 6 KB `GameState`。
- 单次 `state.clone()`（~6 KB `memcpy`）在缓存命中下仅耗时 **~30–100 ns**；单次规则推演步（包含时机扫描 + 状态转移 + 合法动作生成）典型耗时 **~1–5 µs**。因此单核即可达到 **20 万–100 万步/秒**，8 核通过 `rayon` 无锁线程局部并行（每个 worker 线程仅在栈上克隆自己的 `GameState`，零堆锁竞争）可达 **数百万步/秒**——按 8 人军争单局 ~200–400 决策步换算，可支撑 **每秒数千至上万局完整随机模拟（rollout）**，完全满足高深度 ISMCTS 实时搜索需求。

---

### 4.3 去函数化显式延续栈（Resumption Stack）精确建模复杂嵌套

**去函数化（Defunctionalization）**的核心思想是：将原本隐式存在于 Lua 协程栈或 C++ 调用栈中的「局部变量 + 返回地址（下一步该做什么）」，显式地编码为纯数据 `enum Frame` 的变体字段，并压入 `state.stack: FixedVec<Frame, 64>`。

#### 4.3.1 核心 `Frame` 枚举设计

```rust
#[derive(Copy, Clone, Debug)]
pub enum Frame {
    /// 游戏主循环与回合阶段
    Round { round_no: u16, seat_cursor: u8 },
    Turn { player: PlayerId, phase_cursor: u8, extra: bool, broken: bool },
    Phase { player: PlayerId, phase: PhaseKind, stage: PhaseStage, skipped: bool, phase_end: bool },

    /// 用牌、目标指定与卡牌生效（含无懈嵌套）
    UseCard { data: UseCardData, stage: UseCardStage },
    AimLoop { use_frame: u8, stage_idx: u8, target_cursor: u8 }, // TargetSpecifying -> Confirming -> Specified -> Confirmed
    CardEffect { data: CardEffectData, stage: CardEffectStage, cancelled_out: bool },
    NullificationWindow {
        effect_frame: u8,           // 指向被询问抵消的 CardEffect 帧索引（零指针！）
        eligible: PlayerMask,       // 可响应无懈的存活玩家位图
        stage: NullifStage,
    },

    /// 伤害、铁索连环、体力变化、濒死与死亡
    Damage {
        data: DamageData,
        stage: DamageStage,
        chain_targets: FixedVec<PlayerId, 8>, // ChangeHp 阶段快照的有序传导目标
        chain_cursor: u8,
    },
    ChangeHp { data: ChangeHpData, parent_damage_frame: Option<u8>, stage: ChangeHpStage },
    Dying { victim: PlayerId, killer: Option<PlayerId>, savers: FixedVec<PlayerId, 8>, saver_cursor: u8, stage: DyingStage },
    Death { victim: PlayerId, killer: Option<PlayerId>, stage: DeathStage },

    /// 判定与改判
    Judge { data: JudgeData, stage: JudgeStage },

    /// 牌区原子移动
    MoveCards { batch: MoveBatch, stage: MoveStage },

    /// 通用时机询问帧（完全对齐 FreeKill 三段式 + 优先级桶 × 座位顺序）
    TriggerWindow {
        timing: Timing,
        target: Option<PlayerId>,
        payload_frame: u8,          // 指向触发该时机的宿主数据帧，零拷贝读写事件数据
        phase: TriggerPhase,        // EarlyRefresh -> MainLoop -> LateRefresh
        prio_idx: u8,               // 当前优先级桶索引
        seat_offset: u8,            // 从 room.current 起算的顺时针座位偏移 0..8
        player_skills_done: bool,   // 先玩家技、再装备/规则技
        invoked_mask: u32,          // 当前玩家在当前时机已发动/取消的技能位图（防死循环）
        refresh_only: bool,         // 若宿主帧已 interrupted，则仅执行 refresh
    },

    /// 多步交互型技能执行帧（如刚烈/反馈/观星/离间等需要中断询问玩家选择的技能）
    SkillExec {
        skill: SkillId,
        owner: PlayerId,
        payload_frame: u8,
        step: u8,                   // 去函数化的程序计数器（PC）
        locals: [u32; 4],           // 技能跨决策点保存的紧凑局部状态
    },
}
```

#### 4.3.2 四大复杂嵌套结算在显式延续栈中的精确推演

1. **无懈可击任意层嵌套**：
   - `CardEffect`（帧索引 `idx = k`）执行到 `CardEffectStage::PreEffect` 且牌为锦囊时，向栈顶压入 `NullificationWindow { effect_frame: k, ... }`；
   - 若有玩家选择使用无懈（单玩家回合制询问或多玩家竞速策略均可配置），`NullificationWindow` 弹出并压入一个新的 `UseCard { card: Nullification, response_to_frame: Some(k), ... }`；
   - 该无懈完整经历用牌、失去手牌、触发【集智】等全部时机后，进入自身的 `CardEffect`（帧索引 `idx = k'`），并再次压入内层 `NullificationWindow { effect_frame: k' }`；
   - 若无人再无懈，内层无懈执行 `CardEffectStage::OnEffect`，直接把 `state.stack[k].cancelled_out = true`；外层 `CardEffect(k)` 恢复执行后检测到 `cancelled_out`，触发 `CardEffectCancelledOut` 并跳过实际效果！
   - **全过程无指针、无堆分配、无递归调用栈溢出风险，且可在任意一层无懈询问点调用 `state.clone()`。**

2. **铁索连环属性伤害传导**：
   - 源伤害 `Damage`（帧索引 `d`，`chain: false`）执行到扣血阶段时压入 `ChangeHp { parent_damage_frame: Some(d), ... }`；
   - `ChangeHp` 在触发 `BeforeHpChanged` **之前**检测到火/雷伤害且目标处于横置：立即解除目标横置，并把按座次排好序的其余横置存活玩家写入 `state.stack[d].chain_targets`；
   - 接着正常完成 `BeforeHpChanged` → 扣血 → `HpChanged` →（如 `hp < 1` 则压入 `Dying` 完整结算求桃/死亡）→ 回到 `Damage(d)` 触发 `Damage`/`Damaged`（卖血技可在此嵌套压入任意子帧）→ `DamageFinished`；
   - 最后 `Damage(d)` 进入 `DamageStage::ExitChain`，逐个弹出 `chain_targets[chain_cursor]`，校验「仍存活且仍横置」后压入 `Damage { chain: true, ... }`，依次完成全部传导。

3. **濒死求桃与嵌套濒死**：
   - 任何 `ChangeHp` 扣血后若 `hp < 1`，立即压入 `Dying { victim, savers, saver_cursor: 0, stage: EnterDying }`；
   - `Dying` 触发 `EnterDying` 后，依次为 `savers[saver_cursor]` 暂停返回 `DecisionPrompt::AskPeach { saver, victim }`；
   - 若求桃期间发动技能（如卖血/救援/苦肉）使另一名角色 B 扣血至 `< 1`，栈顶直接再压入一层 `Dying(B)`，LIFO 自然先完整结算 B 再恢复 A；
   - 一旦某次【桃】/【酒】回血使 `victim.hp > 0`，`Dying` 帧检测到条件满足直接跳转到 `DyingStage::Cleanup`（重置 `dying` 标志并触发 `AfterDying`）。

4. **判定与多人顺时针改判**：
   - `Judge`（帧索引 `j`）依次流转：`StartJudge` → 亮出牌堆顶 1 张牌经 `MoveCards` 移入 `Processing`（写入 `Judge.card`）→ 压入 `TriggerWindow { timing: AskForRetrial, payload_frame: j }`；
   - 司马懿【鬼才】/张角【鬼道】在 `AskForRetrial` 中作为 `SkillExec` 子帧运行，通过 `MoveCards` 将新判定牌移入 `Processing`（并处理原判定牌弃置或换回手牌），原地更新 `state.stack[j].card`；
   - `TriggerWindow` 出栈后，`Judge(j)` 依次执行 `FinishRetrial` → 计算结果 → `FinishJudge` → `JudgeStage::Cleanup`（若 `Judge.card` 仍位于 `Processing`，压入 `MoveCards` 移入弃牌堆）。

5. **安全清理与级联中断（替代 `throw` 与 `coroutine.close`）**：
   - 当发生回合中断（如当前回合角色死亡）或伤害被防止时，引擎绝不使用 `panic`/`unwind`，而是从栈顶向下扫描至目标边界帧，将沿途帧标记 `interrupted = true` 并推进至各自的 `Cleanup` 状态；
   - 主循环继续按 LIFO 顺序逐帧执行每帧的 `Cleanup`（例如触发 `EventPhaseEnd`、清空阶段历史、把处理区残留实体牌移回弃牌堆、把 `TriggerWindow` 切为 `refresh_only`），彻底杜绝资源/卡牌泄漏与状态不一致。

---

### 4.4 虚拟牌/转化牌的纯值类型建模与牌区守恒不变量

1. **动作级逻辑牌 `CardPlay`（完全值类型，零堆分配）**：
   ```rust
   #[derive(Copy, Clone, Debug, Eq, PartialEq)]
   pub struct CardPlay {
       pub kind: CardKind,               // 逻辑牌名（杀/火杀/雷杀/闪/桃/无懈/乐不思蜀...）
       pub suit: Suit,                   // 派生花色（0卡/≥2卡为 NoSuit，1卡继承实体花色）
       pub color: Color,                 // 派生颜色（≥2卡同红为Red、同黑为Black、混色为NoColor）
       pub number: u8,                   // 派生点数（1卡继承实体点数，其余为 0）
       pub subcards: FixedVec<CardId, 4>,// 关联的物理实体牌 ID（武圣=1，丈八=2，纯虚拟=0）
       pub skill: Option<SkillId>,       // 转化来源技能
   }
   ```
2. **锁定技滤牌（`FilterSkill`）无状态按需计算**：
   - 如小乔【红颜】（黑桃视为红桃）等锁定技，不在房间内维护易脏的 `WrappedCard` 缓存，而是提供纯函数 `effective_face(state: &GameState, id: CardId, owner: Option<PlayerId>) -> CardFace`，按需根据当前持有者技能位图实时计算，完全消除缓存失效 Bug。
3. **牌区唯一归属与 `BeforeCardsMove` 二次校验**：
   - `MoveCards` 帧在触发 `BeforeCardsMove` 之后、真正提交区域转移之前，对批次内每张牌重新断言 `state.card_loc[id] == entry.expected_from`；若已被插结移走则剔除该条目。
   - 调试模式下每步校验 `∑(所有区域内实体牌总数) == TOTAL_DECK_CARDS` 且每张 `CardId` 仅出现一次，从结构上根除幽灵牌与牌复制。

---

### 4.5 确定性事件溯源回放与 ISMCTS 信息集适配

1. **双层确定性回放**：
   - **极简指令日志（Command Sourcing）**：仅需持久化 `(engine_version, ruleset, initial_seed: u64, seat_generals, Vec<(step_seq, PlayerId, Action)>)`，单局 8 人军争仅占 **~2–4 KB**。任意时刻用同一种子重放指令序列即可 100% 比特级复现整局状态，并可对关键步输出 `state_hash: u64`（如 XXH3 / FxHash）做差分回归测试。
   - **领域事件流（Event Sourcing via `EventSink`）**：回放或联机时接入 `EventRecorderSink`，即可完整还原客户端动画、战报与训练数据特征，而无头 MCTS 热路径完全零开销。
2. **面向 ISMCTS 的天然友好特性**：
   - **微秒级 Determinization**：对克隆出的 `GameState`，根据观察者 `viewer` 的可见信息掩码（己方手牌、已明置手牌、所有公开区牌均固定），将所有「对 `viewer` 不可见的他家手牌 + 牌堆」原地收集并做一次 Fisher-Yates 洗牌重新分配，同时按后验信念采样未知暗置身份，全程零堆分配；
   - **只读观察视图**：`Observation::from_state(&state, viewer)` 严格隐藏未公开信息，防止 AI 偷看牌堆或暗手牌。

---

## 5. 工程风险、OL/十周年军争高危边界与验证建议

在进入正式实现前，有几类三国杀 OL 与十周年军争规则的微妙边界需要通过最小原型（Prototype）加差分测试重点锁定：

1. **OL 与十周年的规则口径统一**：在启动 `sgs-core` 之前需明确锁定具体规则版本（如十周年 8 人军争标准），尤其关注：
   - 濒死求桃时「濒死角色自己使用【酒】」与【桃】的优先级与时机顺序；
   - 铁索连环在伤害被【藤甲】加伤/【白银狮子】减伤/伤害防止时的解横置与传导时点；
   - 多人同时机响应（如多名玩家均可打出【无懈可击】或【鬼才】/【鬼道】）时，在无头模拟中无懈可击采用**按当前回合起始顺时针依次询问**（消除网络竞速的非确定性，符合严谨博弈树建模，亦与多数线下/AI 规范一致）；
   - 延时锦囊判定区**后进先出（LIFO）**结算顺序与同区域不可置入同名延时锦囊的合法性校验。
2. **建议的最小原型验证清单（Benchmark + 黄金规则单测）**：
   - **性能基准**：在 Apple M1 Pro 上实测 6 KB `GameState::clone()` 延迟与 8 核并行随机 rollout 吞吐（验证达到数万至数十万步/秒的目标）；
   - **4 组黄金嵌套规则用例**（可与 FreeKill 测试脚本交叉验证）：
     1. 3 层嵌套无懈可击 + 黄月英【集智】摸牌 + 陆逊【连营】失牌；
     2. 铁索连环火杀触发【藤甲】+ 传导中途目标 A 濒死求桃 + 卖血技改变未传导目标 B 横置状态；
     3. 延时锦囊【乐不思蜀】判定 + 司马懿【鬼才】与张角【鬼道】同轮顺序改判 + 郭嘉【天妒】获判定牌；
     4. 【丈八蛇矛】一红一黑转化无色【杀】vs【仁王盾】+ `BeforeCardsMove` 期间插结移牌的原子性防复制校验。

---

## 6. 一手参考文献与源码索引

### 6.1 FreeKill（新月杀）
- 仓库：[`Qsgs-Fans/FreeKill`](https://github.com/Qsgs-Fans/FreeKill) · [`Qsgs-Fans/freekill-core`](https://github.com/Qsgs-Fans/freekill-core)
- 事件协程与生命周期：[`freekill-core/lua/server/gameevent.lua`](https://github.com/Qsgs-Fans/freekill-core/blob/master/lua/server/gameevent.lua)
- 事件双栈调度与 Euler-tour 历史检索：[`freekill-core/lua/server/gamelogic.lua`](https://github.com/Qsgs-Fans/freekill-core/blob/master/lua/server/gamelogic.lua)
- 三段式时机触发与多技能优先级：[`freekill-core/lua/core/trigger_event.lua`](https://github.com/Qsgs-Fans/freekill-core/blob/master/lua/core/trigger_event.lua)
- 回合与阶段流转：[`freekill-core/ltk/server/events/gameflow.lua`](https://github.com/Qsgs-Fans/freekill-core/blob/master/ltk/server/events/gameflow.lua)
- 用牌、目标指定与卡牌生效：[`freekill-core/ltk/server/events/usecard.lua`](https://github.com/Qsgs-Fans/freekill-core/blob/master/ltk/server/events/usecard.lua)
- 无懈可击询问与嵌套递归：[`freekill-core/ltk/core/skill_type/cardskill.lua`](https://github.com/Qsgs-Fans/freekill-core/blob/master/ltk/core/skill_type/cardskill.lua#L281-L395)、[`freekill-core/lua/core/util.lua`](https://github.com/Qsgs-Fans/freekill-core/blob/master/lua/core/util.lua#L329-L348)、[`freekill-core/ltk/server/room.lua`](https://github.com/Qsgs-Fans/freekill-core/blob/master/ltk/server/room.lua#L2646-L2714)、[`freekill-core/standard_cards/pkg/skills/nullification.lua`](https://github.com/Qsgs-Fans/freekill-core/blob/master/standard_cards/pkg/skills/nullification.lua)
- 伤害、扣血与铁索连环快照传导：[`freekill-core/ltk/server/events/hp.lua`](https://github.com/Qsgs-Fans/freekill-core/blob/master/ltk/server/events/hp.lua)
- 濒死求桃与阵亡：[`freekill-core/ltk/server/events/death.lua`](https://github.com/Qsgs-Fans/freekill-core/blob/master/ltk/server/events/death.lua)
- 判定与改判：[`freekill-core/ltk/server/events/judge.lua`](https://github.com/Qsgs-Fans/freekill-core/blob/master/ltk/server/events/judge.lua)
- 牌区移动与 `BeforeCardsMove` 二次校验：[`freekill-core/ltk/server/events/movecard.lua`](https://github.com/Qsgs-Fans/freekill-core/blob/master/ltk/server/events/movecard.lua)
- 虚拟牌与转化匹配：[`freekill-core/ltk/core/card.lua`](https://github.com/Qsgs-Fans/freekill-core/blob/master/ltk/core/card.lua)
- 房间隔离确定性 PRNG 与录像：[`FreeKill/lua/lib/xoshiro256starstar.lua`](https://github.com/Qsgs-Fans/FreeKill/blob/master/lua/lib/xoshiro256starstar.lua)、[`FreeKill/lua/server/roombase.lua`](https://github.com/Qsgs-Fans/FreeKill/blob/master/lua/server/roombase.lua)、[`FreeKill/src/server/gamelogic/roomthread.cpp`](https://github.com/Qsgs-Fans/FreeKill/blob/master/src/server/gamelogic/roomthread.cpp)、[`FreeKill/src/client/client.cpp`](https://github.com/Qsgs-Fans/FreeKill/blob/master/src/client/client.cpp#L222-L258)

### 6.2 QSanguosha-v2（太阳神三国杀）
- 仓库：[`Mogara/QSanguosha-v2`](https://github.com/Mogara/QSanguosha-v2)
- 线程事件循环、异常展开与动态优先级触发：[`src/server/roomthread.cpp`](https://github.com/Mogara/QSanguosha-v2/blob/master/src/server/roomthread.cpp)
- 濒死、判定、无懈递归与全局 `qrand`：[`src/server/room.cpp`](https://github.com/Mogara/QSanguosha-v2/blob/master/src/server/room.cpp)
- 铁索连环游戏规则处理：[`src/server/gamerule.cpp`](https://github.com/Mogara/QSanguosha-v2/blob/master/src/server/gamerule.cpp#L452-L495)
- `WrappedCard` 与实体/虚拟牌模型：[`src/core/wrapped-card.h`](https://github.com/Mogara/QSanguosha-v2/blob/master/src/core/wrapped-card.h)、[`src/core/card.h`](https://github.com/Mogara/QSanguosha-v2/blob/master/src/core/card.h)
- 协议流录制与回放：[`src/util/recorder.h`](https://github.com/Mogara/QSanguosha-v2/blob/master/src/util/recorder.h)、[`src/util/recorder.cpp`](https://github.com/Mogara/QSanguosha-v2/blob/master/src/util/recorder.cpp)、[`src/core/record-analysis.cpp`](https://github.com/Mogara/QSanguosha-v2/blob/master/src/core/record-analysis.cpp)

### 6.3 Noname（无名杀）
- 仓库：[`libnoname/noname`](https://github.com/libnoname/noname)
- 官方事件生命周期与触发系统文档：[`docs/game-event/lifecycle.md`](https://github.com/libnoname/noname/blob/master/docs/game-event/lifecycle.md)、[`docs/game-event/trigger.md`](https://github.com/libnoname/noname/blob/master/docs/game-event/trigger.md)、[`docs/step-to-async-guide.md`](https://github.com/libnoname/noname/blob/master/docs/step-to-async-guide.md)
- 事件管理器与 `GameEvent` 实现：[`apps/core/noname/library/element/GameEvent/GameEventManager.ts`](https://github.com/libnoname/noname/blob/master/apps/core/noname/library/element/GameEvent/GameEventManager.ts)、[`apps/core/noname/library/element/gameEvent.ts`](https://github.com/libnoname/noname/blob/master/apps/core/noname/library/element/gameEvent.ts)
- 核心事件内容（伤害/濒死/判定/无懈）：[`apps/core/noname/library/element/content.ts`](https://github.com/libnoname/noname/blob/master/apps/core/noname/library/element/content.ts)
- 虚拟牌 `VCard` 模型：[`apps/core/noname/library/element/vcard.js`](https://github.com/libnoname/noname/blob/master/apps/core/noname/library/element/vcard.js)

### 6.4 Rust 语言规范、生态库与硬件/博弈框架参考
- Rust Aliasing 规范：[The Rustonomicon — Aliasing](https://doc.rust-lang.org/nomicon/aliasing.html)
- `Pin` 与自引用类型：[Rust Standard Library — `std::pin`](https://doc.rust-lang.org/std/pin/index.html)
- 协程状态机：[Rust Standard Library — `std::ops::Coroutine`](https://doc.rust-lang.org/std/ops/trait.Coroutine.html)
- 确定性与可复现 PRNG：[The Rust Rand Book — Reproducibility / Portability](https://rust-random.github.io/book/update-0.8.html)、[`rand_xoshiro::Xoshiro256PlusPlus`](https://docs.rs/rand_xoshiro/latest/rand_xoshiro/struct.Xoshiro256PlusPlus.html)、[`rand_chacha::ChaCha8Rng`](https://docs.rs/rand_chacha/latest/rand_chacha/struct.ChaCha8Rng.html)
- 栈分配定长向量与 `Copy`/`Drop` 约束：[`arrayvec::ArrayVec`](https://docs.rs/arrayvec/latest/arrayvec/struct.ArrayVec.html)
- 博弈树搜索状态接口标准：[Google DeepMind OpenSpiel (`open_spiel/spiel.h`)](https://github.com/google-deepmind/open_spiel/blob/master/open_spiel/spiel.h)
- 目标硬件内存带宽规格：[Apple Newsroom — Introducing M1 Pro and M1 Max (2021-10-18)](https://www.apple.com/newsroom/2021/10/introducing-m1-pro-and-m1-max-the-most-powerful-chips-ever-built/)
