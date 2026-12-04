# 三国杀（8 人军争高手对弈版）

面向「高手过招」的 **8 人军争身份局**三国杀（1 主 2 忠 4 反 1 内）：严格遵循 OL / 十周年 早期经典军争规则与 32 名精选标/界武将，采用纯 Rust 确定性核心引擎与本地 Belief-Biased SO-ISMCTS 高手 AI，单二进制运行于 Mac 局域网，现代 Web 浏览器免账号直连对弈并内置确定性上帝视角复盘。

## 文档导航

- **v1 产品与架构规格（唯一权威真相源）**：[`docs/spec/README.md`](./docs/spec/README.md)
  - [01. 8 人军争规则口径与 32 武将规格](./docs/spec/01-rules-and-generals.md)
  - [02. Rust 核心规则引擎（`sgs-core`）规格](./docs/spec/02-core-engine.md)
  - [03. 纯 Rust 高手 AI（`sgs-ai`）架构与评估模型规格](./docs/spec/03-ai-architecture.md)
  - [04. 局域网联机服务、通信协议与现代 Web 牌桌规格](./docs/spec/04-protocol-and-web.md)
  - [05. 工程脚手架、测试验收门禁与分阶段实现里程碑](./docs/spec/05-testing-and-milestones.md)
- **领域术语表**：[`GLOSSARY.md`](./GLOSSARY.md)
- **架构决策记录（ADR）**：[`docs/adr/`](./docs/adr/)
- **Agent 协作约定**：[`AGENTS.md`](./AGENTS.md)
