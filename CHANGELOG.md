# agent-rs 优化记录

## 交互式 UI 全面升级 (2026-05-03)

### Added
- `src/ui/confirm.rs`: 自定义样式确认对话框
  - ANSI 颜色面板化显示 (工具图标、参数详情、风险检测)
  - 3 选项: [Y] 允许 / [N] 拒绝 / [A] 本次会话始终允许
  - 工具特定预览: terminal(命令/超时)、write_file(路径/大小/预览)、patch_file(旧/新)、code_execution(代码)、delegate_task(任务/工具)
  - 风险自动检测: 删除操作、网络请求、提权操作、文件覆盖、外部 MCP
- `src/ui/skill_manager.rs`: 完整交互式 Skill 管理器
  - 滚动列表 (12 行可见区)，↑↓/j/k 导航
  - 单键操作: a=激活/停用, v=查看内容, s=安全扫描, x=卸载, i=安装提示, q=退出
  - 状态显示: ✓ 已激活 / ○ 可用，描述预览 (30 字符截断)
  - 内置安全扫描 (调用 SecurityScanner)
- `src/ui/dashboard.rs`: 面板化信息显示
  - `print_stats_dashboard()`: Token 用量面板 (进度条、百分比、K/M 格式化)
  - `print_trace_timeline()`: ReAct 执行追踪 (步骤数、耗时、Token、错误数)
  - `print_guardrails_info()`: 权限配置面板 (颜色编码: auto=绿/confirm=黄/deny=红)
  - `print_context_sections()`: 上下文组装面板 (段落名、优先级、Token 估算、进度条)
- `src/ui/repl_commands.rs`: REPL 命令全面升级
  - `print_repl_banner()`: 新横幅 (颜色化命令列表)
  - `print_help()`: 完整帮助面板
  - `handle_memory_command()`: MEMORY.md / USER.md 查看器
  - `handle_cron_command()`: Cron 任务管理面板
  - `handle_plugin_command()`: 插件管理面板 (扫描 .agent-rs/plugins 目录)
  - `handle_config_command()`: 运行时配置面板 (所有环境变量)
  - `handle_gateway_setup()`: 消息平台配置向导 (钉钉/飞书/企微，交互式表单)
  - `select_mode()`: 模式选择器 (repl/tui/gateway)
- `src/main.rs`: 完整线缆连接
  - REPL 使用新的 dashboard 面板 (stats/trace/guard/context)
  - `skills` 命令打开交互式 Skill 管理器
  - 新命令: clear(清除对话), memory, cron, plugin, config, gw-setup, help/?
  - 无效模式自动弹出模式选择器
  - TUI 模式支持 clear 命令
  - 修复了原有的花括号匹配错误
- `src/core/agent.rs`: 新增 `clear_messages()` 方法
- `src/ui/mod.rs`: 注册新模块 (confirm, dashboard, repl_commands, skill_manager)

## 交互式配置向导 (2026-05-03)

### Added
- `src/config/setup.rs`: 交互式终端配置向导
  - 提供商选择: OpenAI / Anthropic / DeepSeek / 智谱 / Moonshot / OpenRouter / Gemini / 自定义
  - 模型选择: 按提供商动态展示可选模型列表
  - API Key 输入 (隐藏输入)
  - Base URL (自动填充，可自定义)
  - 温度选择: 0.0 / 0.3 / 0.7 / 1.0 / 自定义
  - 最大推理步数: 5 / 10 / 20 / 50
  - 自动保存到 `.env` 文件
- `src/config.rs` → `src/config/mod.rs`: 重构为模块目录
- `src/main.rs`: 启动时自动加载 `.env` (dotenvy)
- `src/main.rs`: 配置缺失时自动启动交互式向导
- `src/main.rs`: 新增 `--setup` 参数强制运行配置向导

## P0: 核心工具系统 + 多提供商支持 (2026-05-02)

### P0.1 — Web 搜索工具

#### Added
- `src/tools/web_search.rs`: Web 搜索工具，支持 DuckDuckGo (免 API Key) 和 SearXNG (自托管) 两种后端
- `src/tools/web_extract.rs`: 网页内容提取工具，支持 URL 抓取 + HTML 清洗
- 新增配置项: `AGENT_WEB_SEARCH_BACKEND`, `AGENT_SEARXNG_URL`
- Cargo.toml 新增 `uuid`, `urlencoding` 依赖

#### Tests
- web_search: DDG HTML 解析、strip_tags、extract_href、urlencoding
- web_extract: HTML 清洗、script/style 剔除、entity 解码、空白清理

### P0.2 — 终端执行工具

#### Added
- `src/tools/terminal.rs`: Shell 命令执行工具
- 支持 sh/cmd 自动适配，超时控制，危险命令检测
- Confirm 权限级别 (需用户确认)

#### Tests
- 危险命令检测 (rm -rf, dd, curl|bash)
- 安全命令放行、空命令拒绝

### P0.3 — 文件操作工具 (4 合 1)

#### Added
- `src/tools/file_tools.rs`: 包含 ReadFile, WriteFile, PatchFile, SearchFiles 四个工具
- `read_file`: 支持行号偏移和限制
- `write_file`: 自动创建父目录，支持 append 模式
- `patch_file`: 精确字符串替换 (唯一匹配)
- `search_files`: 正则搜索 + glob 过滤 + 自动跳过 node_modules/.git 等

#### Tests
- 文件读写集成测试、patch 唯一/多匹配、搜索结果

### P0.4 — 多提供商 LLM 支持

#### Added
- `src/llm/provider.rs`: ProviderRegistry，支持 8 个提供商 (openai/anthropic/openrouter/deepseek/zhipu/moonshot/gemini/custom)
- `src/llm/anthropic.rs`: Anthropic Messages API 适配器 (独立请求格式、tool_use 解析、system prompt 提取)
- 自动模型名推断提供商 (claude→anthropic, gpt→openai, deepseek→deepseek, glm→zhipu, etc.)
- `src/llm/client.rs`: 增强为根据 ApiMode 路由到 OpenAI 或 Anthropic
- 新增配置项: `AGENT_PROVIDER`, `ANTHROPIC_API_KEY`, `OPENROUTER_API_KEY`, `DEEPSEEK_API_KEY`, etc.

#### Tests
- 提供商检测 (7 种模型前缀)、Anthropic payload 构建/解析、OpenAI→Anthropic 工具格式转换

### P0.5 — 代码执行沙箱

#### Added
- `src/tools/code_execution.rs`: 支持 Python 和 JavaScript 代码执行
- 临时文件隔离、超时控制、自动清理

#### Tests
- Python/JS 执行、错误处理、语言支持检测

---

## P1: 记忆系统升级 + 消息网关 + 技能增强

### P1.1 — SQLite 持久化记忆 (2026-05-02)

#### Added
- `src/memory/session_db.rs`: SQLite + FTS5 会话存储，支持全文搜索
- `src/memory/memory_manager.rs`: MEMORY.md/USER.md 结构化记忆管理
- `src/memory/storage.rs`: 重写为 SQLite 后端

### P1.2 — 记忆工具

#### Added
- `src/tools/memory_tool.rs`: 记忆管理工具 (save/replace/remove)
- `src/tools/session_search.rs`: 会话全文搜索工具 (FTS5)

### P1.3 — 消息网关 (钉钉/飞书/企微) (2026-05-03)

#### Added
- `src/gateway/message.rs`: 统一消息模型 GatewayMessage, GatewayReply, OutboundMessage
- `src/gateway/handler.rs`: GatewayHandler — 消息处理核心 (收到消息 → Agent run → 回复)
  - 按 (平台, chat_id) 隔离 Agent 会话
  - 自动 Markdown 检测
  - 会话池管理 (最多 100，LRU 淘汰)
- `src/gateway/session.rs`: SessionStore — 会话元数据追踪 (平台/用户/消息数/活跃时间)
- `src/gateway/platforms/mod.rs`: Platform trait + PlatformRegistry
  - `name()`, `is_enabled()`, `parse_incoming()`, `send_reply()`, `send_outbound()`, `verify_challenge()`
- `src/gateway/platforms/dingtalk.rs`: 钉钉适配器
  - 双向模式: 解析 Application Robot JSON 回调，通过 sessionWebhook 回复
  - 仅发送模式: Custom Robot webhook (access_token + HMAC-SHA256 签名)
  - 签名验证: `HmacSHA256(timestamp + "\n" + secret, secret)` → Base64 → URL encode
- `src/gateway/platforms/feishu.rs`: 飞书适配器
  - 双向模式: 事件订阅 `im.message.receive_v1`，challenge 验证，通过 message_id reply API
  - 仅发送模式: v2 API (`/im/v1/messages`)，需 tenant_access_token
  - Token 缓存: 自动刷新 (7200s TTL，提前 5min)
  - content 双重编码处理
- `src/gateway/platforms/wecom.rs`: 企业微信适配器
  - 双向模式: AES-CBC 解密 + XML 解析 (PKCS7 padding)
  - 仅发送模式: webhook (key 参数)
  - 支持 text/markdown 消息类型
- `src/gateway/runner.rs`: GatewayRunner — axum HTTP 服务器
  - 路由: POST `/gateway/dingtalk`, `/gateway/feishu`, `/gateway/wecom`
  - GET `/gateway/status` (平台状态/活跃会话)
  - GET `/health` (健康检查)
- `src/main.rs`: 新增 `--mode gateway` 启动消息网关
- Cargo.toml 新增: axum, tower-http, hmac, cbc, aes, hex, quick-xml
- 环境变量: AGENT_GATEWAY_PORT, AGENT_DINGTALK_TOKEN/SECRET, AGENT_FEISHU_APP_ID/APP_SECRET/VERIFICATION_TOKEN, AGENT_WECOM_KEY/TOKEN/ENCODING_AES_KEY/CORP_ID

### P1.4 — 技能系统增强

#### Added
- `src/skills/loader.rs`: SkillSummary struct, skills_list_summary, skill_view, create_skill, patch_skill, edit_skill, delete_skill
- `src/skills/skill_tool.rs`: 新增操作 view, manage_create, manage_patch, manage_edit, manage_delete

---

## P2: 进阶功能 (2026-05-02)

### P2.1 — Cron 定时任务

#### Added
- `src/cron/jobs.rs`: CronJob, ScheduleConfig, JobStore (持久化)
- `src/cron/scheduler.rs`: CronScheduler 带滴答循环

### P2.2 — 插件系统

#### Added
- `src/plugin/context.rs`: Plugin trait, PluginContext (工具/钩子/命令注册)
- `src/plugin/manager.rs`: PluginManager (注册/收集/扫描)

### P2.3 — 上下文压缩

#### Added
- `src/harness/context.rs`: total_token_estimate, is_over_budget, compress_messages (摘要压缩)

---

## P3: 高级功能 (2026-05-02)

### P3.1 — MCP 客户端集成

#### Added
- `src/tools/mcp_tool.rs`: McpClient (stdio transport, JSON-RPC 2.0) + McpTool (动态工具注册)
- 支持 initialize → tools/list → tools/call 完整流程
- 工具名格式: `mcp__{server}__{tool}`
- 环境变量: `AGENT_MCP_SERVERS` (TOML 配置)

### P3.2 — 容器隔离终端 (Docker)

#### Added
- `src/tools/terminal.rs`: 新增 Docker 后端 (TerminalBackend enum)
- 环境变量: `AGENT_TERMINAL_BACKEND=docker`, `AGENT_DOCKER_IMAGE`
- 安全限制: --network none, --pids-limit 256, --rm

### P3.3 — 子代理系统 (完整实现，参考 Hermes Agent)

#### Added
- `src/core/subagent.rs`: SubAgent — 独立 ReAct 循环，完全隔离的上下文和消息历史
  - SubAgentConfig: goal, context, tool_names, role (leaf/orchestrator), max_steps, timeout, depth
  - SubAgentResult: summary, steps_taken, tool_calls_made, usage, success
  - 工具黑名单: delegate_task, memory_tool, session_search, todo
  - 深度控制: max_depth (默认 1，最大 3)
  - Orchestrator 角色: 允许子代理继续委派（归还 delegate_task）
  - 中断传播: Arc<AtomicBool> 跨线程中断
  - 超时保护: 默认 600s
- `src/tools/delegate.rs`: 完全重写 — 真正的子代理生成
  - 单任务模式: `task` + 可选 `context`, `tools`, `role`, `max_steps`
  - 批量模式: `tasks` 数组，最多 3 个并行（tokio::spawn + join）
  - 共享 Arc<Mutex<LlmClient>> + Arc<Mutex<ToolRegistry>>（与父 Agent 共享凭证和工具）
  - 环境变量: AGENT_MAX_SPAWN_DEPTH, AGENT_SUBAGENT_MAX_STEPS, AGENT_SUBAGENT_TIMEOUT
- `src/core/agent.rs`: 新增 `from_shared()` 构造器，接受 Arc<Mutex<>> 引用
- `src/core/react.rs`: 系统提示增加「任务委派」指导段落（自动检测 delegate_task 工具）
- `src/main.rs`: 重构为共享 Arc 引用模式，Delegate/Agent 共享 LLM + Registry

### P3.4 — 任务规划工具

#### Added
- `src/tools/todo_tool.rs`: TodoTool — 任务规划与管理 (create/update/list/complete/delete/clear)
- 优先级: high/medium/low
- 状态: pending/in_progress/completed
