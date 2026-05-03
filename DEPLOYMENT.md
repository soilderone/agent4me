# agent-rs 部署与使用说明

本文档说明如何在本地、服务器和消息网关场景部署 `agent-rs`。

## 1. 环境要求

- macOS 或 Linux
- Rust stable toolchain
- 可访问目标 LLM Provider 的网络
- SQLite 运行库由 `rusqlite` bundled feature 处理，通常不需要单独安装
- 如使用浏览器工具，需要本机安装 Chrome/Chromium，或设置 `AGENT_CHROME_PATH`
- 如使用 Docker 终端后端，需要安装 Docker

安装 Rust：

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"
rustc --version
cargo --version
```

## 2. 构建

开发运行：

```bash
cargo run -- --mode repl
```

生产构建：

```bash
cargo build --release
```

生成的二进制在：

```text
target/release/agent-rs
```

可复制到固定目录：

```bash
mkdir -p /opt/agent-rs
cp target/release/agent-rs /opt/agent-rs/
```

## 3. 基础配置

推荐在项目根目录或部署目录创建 `.env`：

```env
AGENT_PROVIDER=openai
AGENT_MODEL=gpt-4o
AGENT_API_KEY=sk-xxxx
AGENT_API_BASE_URL=https://api.openai.com/v1

AGENT_TEMPERATURE=0.7
AGENT_MAX_REACT_STEPS=10
AGENT_MAX_CONTEXT_MESSAGES=20
AGENT_CONTEXT_TOKEN_BUDGET=4000
AGENT_TIMEOUT=60
AGENT_TOOL_TIMEOUT=30
AGENT_MAX_RETRIES=3

AGENT_GATEWAY_PORT=8080
AGENT_TERMINAL_BACKEND=local
```

也可以使用 `agent.toml`、`.agent.toml` 或 `.agent-rs/agent.toml`：

```toml
[agent]
model = "gpt-4o"
api_key = "sk-xxxx"
base_url = "https://api.openai.com/v1"
temperature = 0.7
max_react_steps = 10
timeout = 60
tool_timeout = 30
max_context_messages = 20
context_token_budget = 4000

[agent.gateway]
port = 8080

[agent.terminal]
backend = "local"
```

## 4. 启动模式

### REPL

```bash
./target/release/agent-rs --mode repl
```

适合本地交互、调试工具和管理 Skills。

### TUI

```bash
./target/release/agent-rs --mode tui
```

适合终端图形界面使用。

### Gateway

```bash
./target/release/agent-rs --mode gateway
```

适合部署为消息平台机器人服务。

## 5. 消息网关配置

### 钉钉

```env
AGENT_DINGTALK_TOKEN=xxxx
AGENT_DINGTALK_SECRET=SECxxxx
```

回调地址：

```text
https://your-domain.com/gateway/dingtalk
```

### 飞书

```env
AGENT_FEISHU_APP_ID=cli_xxxx
AGENT_FEISHU_APP_SECRET=xxxx
AGENT_FEISHU_VERIFICATION_TOKEN=xxxx
```

回调地址：

```text
https://your-domain.com/gateway/feishu
```

### 企业微信

```env
AGENT_WECOM_KEY=xxxx
AGENT_WECOM_TOKEN=xxxx
AGENT_WECOM_ENCODING_AES_KEY=xxxx
AGENT_WECOM_CORP_ID=wwxxxx
```

回调地址：

```text
https://your-domain.com/gateway/wecom
```

本地可先验证：

```bash
curl http://127.0.0.1:8080/health
curl http://127.0.0.1:8080/gateway/status
```

## 6. systemd 部署示例

创建目录：

```bash
sudo useradd --system --create-home --shell /usr/sbin/nologin agent
sudo mkdir -p /opt/agent-rs
sudo cp target/release/agent-rs /opt/agent-rs/
sudo cp .env /opt/agent-rs/.env
sudo chown -R agent:agent /opt/agent-rs
```

创建 `/etc/systemd/system/agent-rs.service`：

```ini
[Unit]
Description=agent-rs gateway
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
WorkingDirectory=/opt/agent-rs
EnvironmentFile=/opt/agent-rs/.env
ExecStart=/opt/agent-rs/agent-rs --mode gateway
Restart=always
RestartSec=5
User=agent
Group=agent

[Install]
WantedBy=multi-user.target
```

启动：

```bash
sudo systemctl daemon-reload
sudo systemctl enable agent-rs
sudo systemctl start agent-rs
sudo systemctl status agent-rs
```

查看日志：

```bash
journalctl -u agent-rs -f
```

## 7. Nginx 反向代理示例

```nginx
server {
    listen 80;
    server_name your-domain.com;

    location / {
        proxy_pass http://127.0.0.1:8080;
        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
    }
}
```

生产环境建议使用 HTTPS：

```bash
sudo certbot --nginx -d your-domain.com
```

## 8. Cron 定时任务

Cron 任务默认存储在：

```text
~/.agent-rs/cron_jobs.json
```

结构示例：

```json
{
  "daily-summary": {
    "name": "daily-summary",
    "prompt": "总结今天的重要事项，并给出明天计划。",
    "schedule": { "Daily": { "hour": 9, "minute": 0 } },
    "platform": "cli",
    "enabled": true,
    "skills": [],
    "last_run": null,
    "next_run": null,
    "run_count": 0,
    "created_at": null
  }
}
```

启动 `agent-rs` 后调度器会自动加载任务。REPL 中输入 `cron` 可查看当前任务。

## 9. 文件修改与回滚

`write_file` 和 `patch_file` 修改文件前会自动创建 checkpoint：

```text
.agent-rs/checkpoints/
```

回滚最近一次修改：

```text
rollback
```

如需禁用 checkpoint：

```env
AGENT_DISABLE_CHECKPOINTS=true
```

## 10. 安全建议

- 不要提交 `.env`、`.agent-rs/sessions.db`、`.agent-rs/MEMORY.md`、`.agent-rs/USER.md`。
- `terminal`、`write_file`、`patch_file`、`delegate_task`、`browser` 等高风险工具会触发确认。
- 生产环境建议使用专用低权限用户运行。
- Gateway 必须放在 HTTPS 后面，且应只暴露必要端点。
- 如果启用 Docker 终端后端，建议使用受控镜像和无网络沙箱。

## 11. 常见问题

### cargo: command not found

说明 Rust toolchain 未安装或 shell 未加载 cargo 环境：

```bash
source "$HOME/.cargo/env"
```

### 缺少 API Key

运行：

```bash
agent-rs --setup
```

或检查 `.env` 中是否有 `AGENT_API_KEY`。

### 浏览器工具启动失败

安装 Chrome/Chromium，或显式设置：

```env
AGENT_CHROME_PATH=/Applications/Google Chrome.app/Contents/MacOS/Google Chrome
```

### Gateway 有响应但机器人不回复

检查：

```bash
curl http://127.0.0.1:8080/health
curl http://127.0.0.1:8080/gateway/status
journalctl -u agent-rs -f
```

同时确认平台 token、secret、回调 URL 和公网 HTTPS 配置正确。
