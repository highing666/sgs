# sgs-core 采用去函数化显式延续栈、零堆分配 Copy 状态与静态枚举技能分派

核心规则引擎 `sgs-core` 保持纯同步、零 I/O 隔离，采用「去函数化显式延续栈（`FixedVec<Frame, 64>`）+ 零堆分配 `Copy` POD `GameState`（全整数句柄与 7 大互斥牌区单源真值表）+ 静态枚举 `SkillId` 声明式元数据分派 + 零开销泛型 `EventSink`」，且动态派生属性（距离、攻击范围、手牌上限、封技、虚拟牌属性）全部按需纯函数计算不维护缓存。此举刻意放弃 Rust `async`/协程、Trait Object 动态技能注册表与 OOP 对象图，以同时保证 8 人军争任意深度嵌套规则（无懈、濒死、铁索连环、改判）的严格可重入性，以及 Apple M1 Pro 上纳秒级 `clone()` 吞吐（支撑 ISMCTS 在任意嵌套决策点分叉模拟）。

## Considered Options

- **Rust `async/await` 或有栈协程模拟脚本式流程**：编写直观，但编译器生成的自引用 `Future` 既 `!Unpin` 又无法 `Clone`/序列化，有栈协程不可按字节拷贝，直接阻断 ISMCTS 在嵌套决策点克隆分叉。
- **Trait Object 技能（`Vec<Box<dyn Skill>>`）与 OOP 事件对象图**：贴近面向对象扩展习惯，但丧失 `GameState: Copy`，单次克隆退化为多次堆分配与虚表分派，摧毁缓存局部性与无头自博弈吞吐。
- **嵌入式脚本引擎（Lua / Rhai）**：具备运行时热扩将能力，但牺牲 Rust 编译期穷尽检查与高频模拟性能。
- **显式延续栈 + `Copy` POD `GameState` + 静态枚举技能分派（采纳）**：将控制流纯数据化、状态平铺定长化，并辅以无 `panic` 的 LIFO `Cleanup` 级联中断与 `BeforeCardsMove` 二次归属校验。

## Consequences

- `GameState` 内所有集合须采用编译期定长容量上限（如延续栈 64 层、总牌数 160 张），并在调试/测试期强制断言 160 张实体牌全局守恒，超限尽早暴露。
- 新增武将技能需在 `SkillId` 枚举、静态元数据表与对应势力模块中同步登记，换取编译器穷尽检查与零虚表内联优化。
- 无头模拟与 ISMCTS 热路径传入零大小类型 `NoopSink` 即可在单态化期完全擦除事件日志构造开销；联机服务与复盘则注入 `RecordingSink` 获取可读事件流。
