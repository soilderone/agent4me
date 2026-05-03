use async_trait::async_trait;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;
use tracing::{debug, error, info};

use crate::error::{AgentError, Result};
use crate::tools::base::{Permission, Tool};

pub struct McpClient {
    processes: Arc<Mutex<HashMap<String, Child>>>,
    tools_cache: Arc<Mutex<HashMap<String, McpToolInfo>>>,
}

#[derive(Debug, Clone)]
struct McpToolInfo {
    server_name: String,
    tool_name: String,
    description: String,
    input_schema: Value,
}

impl McpClient {
    pub fn new() -> Self {
        Self {
            processes: Arc::new(Mutex::new(HashMap::new())),
            tools_cache: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub async fn connect(&self, name: &str, command: &str, args: &[String]) -> Result<()> {
        let child = Command::new(command)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| AgentError::Other(format!("启动 MCP server '{}' 失败: {}", name, e)))?;

        {
            let mut procs = self.processes.lock().await;
            procs.insert(name.to_string(), child);
        }

        info!("Connected to MCP server: {}", name);

        let init_response = self
            .send_request(
                name,
                "initialize",
                json!({
                    "protocolVersion": "2024-11-05",
                    "capabilities": {},
                    "clientInfo": {"name": "agent-rs", "version": "0.1.0"}
                }),
            )
            .await?;

        debug!("MCP '{}' initialized: {:?}", name, init_response);

        self.send_request(name, "notifications/initialized", json!({}))
            .await
            .ok();

        let tools_response = self
            .send_request(name, "tools/list", json!({}))
            .await?;

        if let Some(tools) = tools_response.get("tools").and_then(|t| t.as_array()) {
            let mut cache = self.tools_cache.lock().await;
            for tool in tools {
                let tool_name = tool
                    .get("name")
                    .and_then(|n| n.as_str())
                    .unwrap_or("unknown");
                let description = tool
                    .get("description")
                    .and_then(|d| d.as_str())
                    .unwrap_or("");
                let input_schema = tool
                    .get("inputSchema")
                    .cloned()
                    .unwrap_or(json!({"type": "object"}));

                let cache_key = format!("mcp__{}__{}", name, tool_name);
                cache.insert(
                    cache_key,
                    McpToolInfo {
                        server_name: name.to_string(),
                        tool_name: tool_name.to_string(),
                        description: description.to_string(),
                        input_schema,
                    },
                );
            }
        }

        Ok(())
    }

    pub async fn call_tool(&self, server_name: &str, tool_name: &str, arguments: Value) -> Result<String> {
        let response = self
            .send_request(
                server_name,
                "tools/call",
                json!({
                    "name": tool_name,
                    "arguments": arguments,
                }),
            )
            .await?;

        let content = response
            .get("content")
            .and_then(|c| c.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| item.get("text").and_then(|t| t.as_str()).map(String::from))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_else(|| response.to_string());

        Ok(content)
    }

    pub async fn list_tools(&self) -> Vec<(String, String, Value)> {
        let cache = self.tools_cache.lock().await;
        cache
            .values()
            .map(|info| {
                (
                    format!("mcp__{}__{}", info.server_name, info.tool_name),
                    info.description.clone(),
                    info.input_schema.clone(),
                )
            })
            .collect()
    }

    async fn send_request(&self, server_name: &str, method: &str, params: Value) -> Result<Value> {
        let mut procs = self.processes.lock().await;

        let child = procs
            .get_mut(server_name)
            .ok_or_else(|| AgentError::Other(format!("MCP server '{}' 未连接", server_name)))?;

        let request_id = format!("{}", std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis());

        let request = json!({
            "jsonrpc": "2.0",
            "id": request_id,
            "method": method,
            "params": params,
        });

        let request_str = format!("{}\n", serde_json::to_string(&request).unwrap_or_default());

        if let Some(stdin) = child.stdin.as_mut() {
            stdin
                .write_all(request_str.as_bytes())
                .await
                .map_err(|e| AgentError::Other(format!("写入 MCP 失败: {}", e)))?;
            stdin
                .flush()
                .await
                .map_err(|e| AgentError::Other(format!("flush MCP 失败: {}", e)))?;
        }

        if let Some(stdout) = child.stdout.as_mut() {
            let mut reader = BufReader::new(stdout);
            let mut full_response = String::new();
            let mut line = String::new();

            loop {
                line.clear();
                match reader.read_line(&mut line).await {
                    Ok(0) => break,
                    Ok(_) => {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            if !full_response.is_empty() {
                                break;
                            }
                            continue;
                        }
                        full_response.push_str(trimmed);
                        if let Ok(_) = serde_json::from_str::<Value>(&full_response) {
                            break;
                        }
                    }
                    Err(e) => {
                        return Err(AgentError::Other(format!("读取 MCP 响应失败: {}", e)));
                    }
                }
            }

            let response: Value = serde_json::from_str(full_response.trim())
                .map_err(|e| AgentError::Other(format!("解析 MCP 响应失败: {}", e)))?;

            if let Some(error) = response.get("error") {
                let msg = error.get("message").and_then(|m| m.as_str()).unwrap_or("unknown error");
                return Err(AgentError::Other(format!("MCP 错误: {}", msg)));
            }

            Ok(response.get("result").cloned().unwrap_or(json!({})))
        } else {
            Err(AgentError::Other("MCP stdout 不可用".into()))
        }
    }

    pub async fn disconnect(&self, name: &str) {
        let mut procs = self.processes.lock().await;
        if let Some(mut child) = procs.remove(name) {
            let _ = child.kill().await;
            info!("Disconnected MCP server: {}", name);
        }
    }
}

pub struct McpTool {
    client: Arc<McpClient>,
    server_name: String,
    tool_name: String,
    full_name: String,
    description: String,
    input_schema: Value,
}

impl McpTool {
    pub fn new(
        client: Arc<McpClient>,
        server_name: &str,
        tool_name: &str,
        description: &str,
        input_schema: Value,
    ) -> Self {
        let full_name = format!("mcp__{}__{}", server_name, tool_name);
        Self {
            client,
            server_name: server_name.to_string(),
            tool_name: tool_name.to_string(),
            full_name,
            description: description.to_string(),
            input_schema,
        }
    }
}

#[async_trait]
impl Tool for McpTool {
    fn name(&self) -> &str {
        &self.full_name
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn parameters(&self) -> Value {
        self.input_schema.clone()
    }

    fn permission(&self) -> Permission {
        Permission::Confirm
    }

    fn category(&self) -> &str {
        "mcp"
    }

    async fn run(&self, args: Value) -> Result<String> {
        self.client
            .call_tool(&self.server_name, &self.tool_name, args)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_tool_name_format() {
        let client = Arc::new(McpClient::new());
        let tool = McpTool::new(
            client,
            "filesystem",
            "read_file",
            "Read a file",
            json!({"type": "object"}),
        );
        assert_eq!(tool.name(), "mcp__filesystem__read_file");
        assert_eq!(tool.category(), "mcp");
    }

    #[tokio::test]
    async fn mcp_client_list_tools_empty() {
        let client = McpClient::new();
        let tools = client.list_tools().await;
        assert!(tools.is_empty());
    }

    #[tokio::test]
    async fn mcp_client_disconnect_nonexistent() {
        let client = McpClient::new();
        client.disconnect("nonexistent").await;
    }
}
