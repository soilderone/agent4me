use async_trait::async_trait;
use serde_json::{json, Value};
use std::time::Duration;

use crate::error::{AgentError, Result};
use crate::tools::base::{Permission, Tool};

pub struct BrowserTool {
    chrome_path: Option<String>,
}

impl BrowserTool {
    pub fn new() -> Self {
        let chrome_path = std::env::var("AGENT_CHROME_PATH").ok();
        Self { chrome_path }
    }

    fn create_browser(&self) -> std::result::Result<headless_chrome::Browser, String> {
        let browser = headless_chrome::Browser::new(
            headless_chrome::LaunchOptions {
                headless: true,
                sandbox: false,
                window_size: Some((1280, 800)),
                chrome_binary: self.chrome_path.clone(),
                args: vec![
                    "--no-sandbox".into(),
                    "--disable-gpu".into(),
                    "--disable-dev-shm-usage".into(),
                    "--disable-setuid-sandbox".into(),
                ],
                ..Default::default()
            },
        ).map_err(|e| format!("启动浏览器失败: {}", e))?;
        Ok(browser)
    }

    async fn navigate_and_extract(&self, url: &str, selector: Option<&str>) -> Result<String> {
        let browser = self.create_browser()
            .map_err(|e| AgentError::Other(e))?;

        let tab = browser.new_tab()
            .map_err(|e| AgentError::Other(format!("创建标签页失败: {}", e)))?;

        tab.navigate_to(url)
            .map_err(|e| AgentError::Other(format!("导航失败: {}", e)))?;

        tab.wait_until_navigated()
            .map_err(|e| AgentError::Other(format!("等待页面加载失败: {}", e)))?;

        std::thread::sleep(Duration::from_secs(2));

        let extract_js = if let Some(sel) = selector {
            format!(
                r#"
                (function() {{
                    var els = document.querySelectorAll('{}');
                    return Array.from(els).map(function(el) {{ return el.innerText; }}).join('\\n');
                }})()
                "#,
                sel
            )
        } else {
            r#"
            (function() {
                var body = document.body;
                if (!body) return '';
                var clone = body.cloneNode(true);
                var scripts = clone.querySelectorAll('script, style, noscript, nav, footer, header');
                scripts.forEach(function(el) { el.remove(); });
                return clone.innerText.substring(0, 10000);
            })()
            "#.to_string()
        };

        let content = tab.evaluate(&extract_js, false)
            .map_err(|e| AgentError::Other(format!("提取内容失败: {}", e)))?;

        let text = content.trim().to_string();
        if text.is_empty() {
            return Ok("页面内容为空或无法提取".to_string());
        }

        Ok(format!("URL: {}\nTitle: {}\n\n{}",
            url,
            tab.get_title().unwrap_or_default().unwrap_or_default(),
            text
        ))
    }

    async fn take_screenshot(&self, url: &str) -> Result<String> {
        let browser = self.create_browser()
            .map_err(|e| AgentError::Other(e))?;

        let tab = browser.new_tab()
            .map_err(|e| AgentError::Other(format!("创建标签页失败: {}", e)))?;

        tab.navigate_to(url)
            .map_err(|e| AgentError::Other(format!("导航失败: {}", e)))?;

        tab.wait_until_navigated()
            .map_err(|e| AgentError::Other(format!("等待页面加载失败: {}", e)))?;

        std::thread::sleep(Duration::from_secs(2));

        let screenshot_data = tab.capture_screenshot(
            headless_chrome::protocol::cdp::Page::CaptureScreenshotFormatOption::Png,
            None,
            None,
            true,
        ).map_err(|e| AgentError::Other(format!("截图失败: {}", e)))?;

        let b64 = base64::engine::general_purpose::STANDARD.encode(&screenshot_data);
        Ok(format!("Screenshot (base64 PNG, {} bytes): data:image/png;base64,{}", screenshot_data.len(), &b64[..b64.len().min(200)]))
    }

    async fn execute_js(&self, url: &str, js: &str) -> Result<String> {
        let browser = self.create_browser()
            .map_err(|e| AgentError::Other(e))?;

        let tab = browser.new_tab()
            .map_err(|e| AgentError::Other(format!("创建标签页失败: {}", e)))?;

        tab.navigate_to(url)
            .map_err(|e| AgentError::Other(format!("导航失败: {}", e)))?;

        tab.wait_until_navigated()
            .map_err(|e| AgentError::Other(format!("等待页面加载失败: {}", e)))?;

        let result = tab.evaluate(js, false)
            .map_err(|e| AgentError::Other(format!("JS 执行失败: {}", e)))?;

        Ok(result)
    }
}

#[async_trait]
impl Tool for BrowserTool {
    fn name(&self) -> &str {
        "browser"
    }

    fn description(&self) -> &str {
        "Browser automation: navigate to URLs, extract content, take screenshots, execute JavaScript. Supports headless Chrome."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["extract", "screenshot", "execute_js"],
                    "description": "Action: extract=page content, screenshot=PNG capture, execute_js=run JavaScript"
                },
                "url": {
                    "type": "string",
                    "description": "URL to navigate to"
                },
                "selector": {
                    "type": "string",
                    "description": "CSS selector for content extraction (optional)"
                },
                "javascript": {
                    "type": "string",
                    "description": "JavaScript code to execute (for execute_js action)"
                }
            },
            "required": ["action", "url"]
        })
    }

    fn permission(&self) -> Permission {
        Permission::Confirm
    }

    fn category(&self) -> &str {
        "browser"
    }

    async fn run(&self, args: Value) -> Result<String> {
        let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("extract");
        let url = args.get("url").and_then(|v| v.as_str()).unwrap_or("");

        if url.is_empty() {
            return Ok("错误: url 不能为空".to_string());
        }

        match action {
            "extract" => {
                let selector = args.get("selector").and_then(|v| v.as_str());
                self.navigate_and_extract(url, selector).await
            }
            "screenshot" => {
                self.take_screenshot(url).await
            }
            "execute_js" => {
                let js = args.get("javascript").and_then(|v| v.as_str()).unwrap_or("document.title");
                self.execute_js(url, js).await
            }
            _ => Ok(format!("未知操作: {}", action)),
        }
    }
}
