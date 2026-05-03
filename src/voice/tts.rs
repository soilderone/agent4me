use serde_json::{json, Value};
use std::path::Path;
use tracing::{debug, warn};

use crate::error::{AgentError, Result};

pub struct TtsClient {
    provider: String,
    api_key: String,
    api_url: String,
    voice: String,
}

impl TtsClient {
    pub fn from_env() -> Self {
        let provider = std::env::var("AGENT_TTS_PROVIDER")
            .unwrap_or_else(|_| "aliyun".into());
        let api_key = std::env::var("AGENT_TTS_API_KEY")
            .unwrap_or_default();
        let api_url = std::env::var("AGENT_TTS_API_URL")
            .unwrap_or_else(|_| match provider.as_str() {
                "aliyun" => "https://nls-gateway-cn-shanghai.aliyuncs.com/stream/v1/tts".into(),
                _ => "https://api.openai.com/v1/audio/speech".into(),
            });
        let voice = std::env::var("AGENT_TTS_VOICE")
            .unwrap_or_else(|_| match provider.as_str() {
                "aliyun" => "xiaoyun".into(),
                _ => "alloy".into(),
            });
        Self { provider, api_key, api_url, voice }
    }

    pub fn is_configured(&self) -> bool {
        !self.api_key.is_empty()
    }

    pub async fn synthesize(&self, text: &str, output_path: &Path) -> Result<()> {
        if !self.is_configured() {
            return Err(AgentError::Other("TTS API Key 未配置 (AGENT_TTS_API_KEY)".into()));
        }

        debug!("[tts] Synthesizing {} chars via {}", text.len(), self.provider);

        let client = reqwest::Client::new();

        match self.provider.as_str() {
            "aliyun" => self.aliyun_tts(&client, text, output_path).await,
            _ => self.openai_tts(&client, text, output_path).await,
        }
    }

    async fn openai_tts(&self, client: &reqwest::Client, text: &str, output_path: &Path) -> Result<()> {
        let resp = client
            .post(&self.api_url)
            .header("Authorization", format!("Bearer {}", self.api_key))
            .json(&json!({
                "model": "tts-1",
                "input": text,
                "voice": self.voice,
            }))
            .send()
            .await
            .map_err(|e| AgentError::Other(format!("TTS 请求失败: {}", e)))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(AgentError::Other(format!("TTS HTTP {}: {}", status, &text[..text.len().min(200)])));
        }

        let bytes = resp.bytes().await
            .map_err(|e| AgentError::Other(format!("TTS 响应读取失败: {}", e)))?;

        std::fs::write(output_path, &bytes)
            .map_err(|e| AgentError::Other(format!("TTS 写入失败: {}", e)))?;

        debug!("[tts] Saved to {} ({} bytes)", output_path.display(), bytes.len());
        Ok(())
    }

    async fn aliyun_tts(&self, client: &reqwest::Client, text: &str, output_path: &Path) -> Result<()> {
        let url = format!(
            "{}?appkey={}&token={}&text={}&voice={}&format=wav&sample_rate=16000",
            self.api_url,
            urlencoding::encode(&self.api_key),
            urlencoding::encode(&self.api_key),
            urlencoding::encode(text),
            self.voice,
        );

        let resp = client
            .get(&url)
            .send()
            .await
            .map_err(|e| AgentError::Other(format!("阿里云 TTS 请求失败: {}", e)))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(AgentError::Other(format!("阿里云 TTS HTTP {}: {}", status, &text[..text.len().min(200)])));
        }

        let bytes = resp.bytes().await
            .map_err(|e| AgentError::Other(format!("阿里云 TTS 响应读取失败: {}", e)))?;

        std::fs::write(output_path, &bytes)
            .map_err(|e| AgentError::Other(format!("TTS 写入失败: {}", e)))?;

        debug!("[tts] Saved to {} ({} bytes)", output_path.display(), bytes.len());
        Ok(())
    }
}
