# agent-rs

`agent-rs` 是一个用 Rust 实现的 ReAct AI Agent，目标是对标 Hermes Agent 的常驻型个人/团队助手能力。项目当前包含多模型 LLM 接入、工具调用、Skills、持久记忆、消息网关、Cron 定时任务、子代理、插件和 TUI/REPL 交互界面。

## 核心能力

- **ReAct Agent**：多步推理、工具调用、错误反思、循环检测、步骤上限降级回答。
- **多 LLM Provider**：支持 OpenAI-compatible、Anthropic、OpenRouter、DeepSeek、智谱、Moonshot、Gemini 和自定义 Base URL。
- **工具系统**：计算器、Web 搜索、网页提取、终端执行、文件读写/patch/搜索、代码执行、图片生成、浏览器自动化、Todo、记忆、历史会话搜索、任务委派。
- **持久记忆**：`.agent-rs/MEMORY.md` 和 `.agent-rs/USER.md` 保存长期事实、用户偏好和可复用经验。
- **会话检索**：SQLite + FTS5 保存对话并支持 `session_search` 搜索历史上下文。
- **项目上下文**：自动加载 `.hermes.md`、`AGENTS.md`、`CLAUDE.md`、`SOUL.md`、`.cursorrules`、`.agent-rs/context.md`。
- **上下文引用**：用户输入中可使用 `@file`、`@dir`、`@diff`、`@diff:path`、`@https://...` 注入参考资料。
- **文件 Checkpoint**：`write_file` / `patch_file` 修改前自动创建 checkpoint，REPL/TUI 支持 `rollback`。
- **Skills 系统**：支持发现、激活、停用、查看、扫描、安装和管理 `SKILL.md` 风格技能。
- **消息网关**：支持钉钉、飞书、企业微信回调和回复。
- **Cron 定时任务**：启动时加载 `~/.agent-rs/cron_jobs.json`，定时调用 Agent 执行任务。
- **子代理**：`delegate_task` 可将独立子任务交给隔离上下文的子代理并行处理。
- **插件系统**：支持 `.agent-rs/plugins` 下的 Lua 插件注册工具。

## 目录结构

```text
src/
  core/       Agent 主循环、ReAct、子代理、流式事件
  tools/      工具实现与注册表
  llm/        LLM Provider、OpenAI-compatible、Anthropic 适配
  memory/     MEMORY/USER 文件记忆与 SQLite 会话存储
  skills/     Skill 加载、安装、安全扫描和工具化管理
  gateway/    钉钉/飞书/企微消息网关
  cron/       定时任务存储与调度器
  harness/    上下文、guardrails、hooks、tracing、checkpoint
  plugin/     Lua 插件系统
  ui/         REPL/TUI、确认弹窗、dashboard
```

## 快速开始

### 1. 安装 Rust

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"
```

### 2. 配置 API Key

首次启动时如果没有检测到配置，会进入交互式配置向导：

```bash
cargo run -- --setup
```

也可以手动创建 `.env`：

```env
AGENT_PROVIDER=openai
AGENT_MODEL=gpt-4o
AGENT_API_KEY=sk-xxxx
AGENT_API_BASE_URL=https://api.openai.com/v1

AGENT_MAX_REACT_STEPS=10
AGENT_MAX_CONTEXT_MESSAGES=20
AGENT_CONTEXT_TOKEN_BUDGET=4000
AGENT_TOOL_TIMEOUT=30
```

### 3. 启动 REPL

```bash
cargo run -- --mode repl
```

常用命令：

```text
help       查看命令
stats      Token 用量
trace      执行追踪
context    上下文段落
skills     Skill 管理
memory     查看记忆
cron       查看定时任务
config     查看运行配置
rollback   回滚最近一次文件修改
clear      清除当前对话
exit       退出
```

### 4. 启动 TUI

```bash
cargo run -- --mode tui
```

### 5. 启动消息网关

```bash
cargo run -- --mode gateway
```

默认端口是 `8080`，接口包括：

```text
POST /gateway/dingtalk
POST /gateway/feishu
POST /gateway/wecom
GET  /gateway/status
GET  /health
```

## 上下文引用用法

在对话中直接引用文件、目录、diff 或 URL：

```text
帮我 review @src/core/agent.rs
根据 @AGENTS.md 和 @src/tools 总结项目架构
看一下 @diff 并写提交说明
对比 @diff:src/main.rs 的改动风险
总结 @https://example.com/article
```

## Skills 使用

```bash
cargo run -- skill list
cargo run -- skill search python
cargo run -- skill install clawhub:python-pro
cargo run -- skill scan python-pro
cargo run -- skill uninstall python-pro
```

进入 REPL 后也可以用 `skills` 打开交互式管理器。

## 数据目录

项目内运行时数据默认写入 `.agent-rs/`：

```text
.agent-rs/
  MEMORY.md          长期 agent 记忆
  USER.md            用户画像和偏好
  sessions.db        SQLite 会话与全文搜索
  checkpoints/       文件修改 checkpoint
  plugins/           项目级 Lua 插件
  context.md         项目上下文，可选
```

Cron 任务默认写入 `~/.agent-rs/cron_jobs.json`；全局插件目录是 `~/.agent-rs/plugins/`。

不要把 `.env`、`sessions.db`、`MEMORY.md`、`USER.md` 和包含敏感信息的 checkpoint 提交到公共仓库。

## 当前状态

已实现的重点能力是本地 REPL/TUI、工具调用、持久记忆、项目上下文、Cron、网关和插件基础。OpenAI-compatible API Server、ACP/IDE 集成、更多消息平台、完整 MCP transport 和远程执行后端仍属于后续扩展项。

详细部署说明见 [DEPLOYMENT.md](./DEPLOYMENT.md)。
