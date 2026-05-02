# Agent4Me

基于 ReAct（Reasoning + Acting）模式的 AI Agent，集成小红书「今天吃什么」内容生产工作流。

## 功能概览

### 通用 Agent

- **ReAct 推理循环**：逐步思考 → 调用工具 → 观察结果 → 继续推理或给出答案
- **工具系统**：calculator / search / http_request / pdf_translator，支持并行执行、超时保护、参数校验
- **双层记忆**：短期对话记忆（滑动窗口 + LLM 摘要压缩）+ 长期记忆（JSON 持久化、LRU 淘汰）
- **自我反思**：工具执行失败时自动注入反思提示，引导 LLM 调整策略
- **安全防护**：HTTP 工具内置 SSRF 防护（阻断私有 IP、禁止危险协议）

### 小红书内容工作流

围绕「今天吃什么」这一高频痛点，自动生成完整的小红书发布素材：

```
用户偏好（口味/人数/忌口）
        │
        ▼
  ① 菜单生成 → 2-3 套荤素搭配的家常菜单
        │
        ▼
  ② 配图生成 → 家庭饭桌美食照片（DALL-E / 兼容接口）
        │
        ▼
  ③ 文案生成 → 标题 + 正文 + 互动提问 + 标签
        │
        ▼
  输出到本地文件夹
```

支持**交互模式**（逐步确认/修改）和**全自动模式**（一键生成）。

## 快速开始

### 安装依赖

```bash
pip install requests pymupdf
# 开发额外依赖
pip install pytest ruff
```

### 配置环境变量

```bash
# 必需
export AGENT_API_KEY=你的OpenAI兼容API密钥
export AGENT_API_BASE_URL=https://api.openai.com/v1  # 可选，默认 OpenAI

# 图像生成（可选，不设则复用上面的 key）
export AGENT_IMAGE_API_KEY=你的图像API密钥
export AGENT_IMAGE_API_BASE_URL=https://api.openai.com/v1
export AGENT_IMAGE_MODEL=dall-e-3

# 其他可选配置
export AGENT_MODEL=gpt-4o
export AGENT_TEMPERATURE=0.7
export AGENT_MAX_REACT_STEPS=10
export AGENT_TIMEOUT=60
export AGENT_XHS_OUTPUT_DIR=./xhs_output
```

### 运行

```bash
python3 main.py

# 带日志
python3 main.py --verbose   # 详细日志
python3 main.py --debug     # 调试日志
```

### CLI 命令

| 命令 | 说明 |
|------|------|
| `xhs` | 启动小红书工作流（交互模式，逐步确认） |
| `xhs auto` | 启动小红书工作流（全自动模式） |
| `memory` | 查看长期记忆内容 |
| `clear` | 清除对话历史 |
| `stats` | 查看 Token 用量统计 |
| `exit` | 退出 |

## 小红书工作流输出

每次生成会在 `xhs_output/` 下创建独立文件夹：

```
xhs_output/2026-05-02_2人份清淡家常菜_143025/
├── image.png          # AI 生成的饭桌配图
├── content.md         # 完整文案（标题 + 正文 + 标签 + 菜单详情）
└── metadata.json      # 结构化数据（菜单 / 图片 prompt / Token 用量）
```

## 项目结构

```
agent/
├── main.py                  # 入口：CLI 交互循环 + xhs 子命令
├── config.py                # 环境变量配置 + 校验
├── pyproject.toml           # 依赖管理
│
├── core/                    # Agent 核心
│   ├── agent.py             # Agent 主类（ReAct 循环 + 反思 + 降级）
│   └── react.py             # ReAct 步骤解析 + system prompt 构建
│
├── llm/                     # LLM 客户端
│   ├── client.py            # 文本生成（重试退避 + Token 追踪）
│   └── image_client.py      # 图像生成（OpenAI images 兼容）
│
├── tools/                   # 工具系统
│   ├── base.py              # Tool 抽象基类 + 参数校验
│   ├── registry.py          # 工具注册中心（并行执行 + 超时保护）
│   ├── calculator.py        # 数学计算器
│   ├── search.py            # 搜索（可接入 Tavily）
│   ├── http_request.py      # HTTP 请求（SSRF 防护）
│   └── pdf_translator.py    # PDF 翻译器
│
├── memory/                  # 记忆系统
│   ├── conversation.py      # 短期对话（滑动窗口 + 摘要压缩）
│   └── storage.py           # 长期记忆（JSON 持久化 + LRU 淘汰）
│
├── workflows/               # 工作流
│   ├── base.py              # Workflow / WorkflowStep 基类
│   ├── menu.py              # 菜单生成步骤
│   ├── image.py             # 配图生成步骤
│   ├── copywriter.py        # 文案生成步骤
│   └── xiaohongshu.py       # 小红书工作流编排器
│
├── utils/
│   └── logger.py            # 日志基础设施
│
└── tests/                   # 单元测试
    ├── test_calculator.py
    ├── test_registry.py
    ├── test_memory.py
    └── test_react.py
```

## 环境变量一览

| 变量 | 默认值 | 说明 |
|------|--------|------|
| `AGENT_API_KEY` | (必填) | LLM API 密钥 |
| `AGENT_API_BASE_URL` | `https://api.openai.com/v1` | LLM API 地址 |
| `AGENT_MODEL` | `gpt-4o` | 文本模型 |
| `AGENT_TEMPERATURE` | `0.7` | 生成温度 [0, 2] |
| `AGENT_MAX_REACT_STEPS` | `10` | 最大推理步数 |
| `AGENT_MAX_REACT_MESSAGES` | `20` | 对话窗口大小 |
| `AGENT_TIMEOUT` | `60` | API 超时（秒） |
| `AGENT_MAX_RETRIES` | `3` | 最大重试次数 |
| `AGENT_TOOL_TIMEOUT` | `30` | 工具执行超时（秒） |
| `AGENT_MEMORY_PATH` | `memory_store.json` | 长期记忆文件路径 |
| `AGENT_MEMORY_CAPACITY` | `1000` | 长期记忆容量上限 |
| `AGENT_IMAGE_API_KEY` | (复用 API_KEY) | 图像 API 密钥 |
| `AGENT_IMAGE_API_BASE_URL` | (复用 API_BASE_URL) | 图像 API 地址 |
| `AGENT_IMAGE_MODEL` | `dall-e-3` | 图像模型 |
| `AGENT_IMAGE_SIZE` | `1024x1024` | 图片尺寸 |
| `AGENT_XHS_OUTPUT_DIR` | `./xhs_output` | 工作流输出目录 |

## 测试

```bash
python3 -m pytest tests/ -v
```

## License

MIT
