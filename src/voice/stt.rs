use std::path::Path;
use tracing::debug;

use crate::error::{AgentError, Result};

pub struct SttClient {
    provider: String,
    api_key: String,
    api_url: String,
    language: String,
}

impl SttClient {
    pub fn from_env() -> Self {
        let provider = std::env::var("AGENT_STT_PROVIDER")
            .unwrap_or_else(|_| "aliyun".into());
        let api_key = std::env::var("AGENT_STT_API_KEY")
            .unwrap_or_default();
        let api_url = std::env::var("AGENT_STT_API_URL")
            .unwrap_or_else(|_| match provider.as_str() {
                "aliyun" => "https://nls-gateway-cn-shanghai.aliyuncs.com/stream/v1/asr".into(),
                _ => "https://api.openai.com/v1/audio/transcriptions".into(),
            });
        let language = std::env::var("AGENT_STT_LANGUAGE")
            .unwrap_or_else(|_| "zh".into());
        Self { provider, api_key, api_url, language }
    }

    pub fn is_configured(&self) -> bool {
        !self.api_key.is_empty()
    }

    pub async fn transcribe(&self, audio_path: &Path) -> Result<String> {
        if !self.is_configured() {
            return Err(AgentError::Other("STT API Key 未配置 (AGENT_STT_API_KEY)".into()));
        }

        if !audio_path.exists() {
            return Err(AgentError::Other(format!("音频文件不存在: {}", audio_path.display())));
        }

        debug!("[stt] Transcribing {} via {}", audio_path.display(), self.provider);

        let client = reqwest::Client::new();

        match self.provider.as_str() {
            "aliyun" => self.aliyun_stt(&client, audio_path).await,
            _ => self.openai_stt(&client, audio_path).await,
        }
    }

    async fn openai_stt(&self, client: &reqwest::Client, audio_path: &Path) -> Result<String> {
        let file_bytes = std::fs::read(audio_path)
            .map_err(|e| AgentError::Other(format!("读取音频失败: {}", e)))?;

        let file_name = audio_path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("audio.wav")
            .to_string();

        let part = reqwest::multipart::Part::bytes(file_bytes)
            .file_name(file_name)
            .mime_str("audio/wav")
            .map_err(|e| AgentError::Other(format!("MIME error: {}", e)))?;

        let form = reqwest::multipart::Form::new()
            .part("file", part)
            .text("model", "whisper-1")
            .text("language", self.language.clone());

        let resp = client
            .post(&self.api_url)
            .header("Authorization", format!("Bearer {}", self.api_key))
            .multipart(form)
            .send()
            .await
            .map_err(|e| AgentError::Other(format!("STT 请求失败: {}", e)))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(AgentError::Other(format!("STT HTTP {}: {}", status, &text[..text.len().min(200)])));
        }

        let data: serde_json::Value = resp.json().await
            .map_err(|e| AgentError::Other(format!("STT 响应解析失败: {}", e)))?;

        let text = data.get("text")
            .and_then(|t| t.as_str())
            .unwrap_or("")
            .to_string();

        debug!("[stt] Transcribed: {} chars", text.len());
        Ok(text)
    }

    async fn aliyun_stt(&self, client: &reqwest::Client, audio_path: &Path) -> Result<String> {
        let file_bytes = std::fs::read(audio_path)
            .map_err(|e| AgentError::Other(format!("读取音频失败: {}", e)))?;

        let url = format!(
            "{}?appkey={}&token={}&format=wav&sample_rate=16000&enable_punctuation_prediction=true",
            self.api_url,
            urlencoding::encode(&self.api_key),
            urlencoding::encode(&self.api_key),
        );

        let resp = client
            .post(&url)
            .header("Content-Type", "audio/wav")
            .body(file_bytes)
            .send()
            .await
            .map_err(|e| AgentError::Other(format!("阿里云 STT 请求失败: {}", e)))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(AgentError::Other(format!("阿里云 STT HTTP {}: {}", status, &text[..text.len().min(200)])));
        }

        let data: serde_json::Value = resp.json().await
            .map_err(|e| AgentError::Other(format!("阿里云 STT 响应解析失败: {}", e)))?;

        let text = data.get("result")
            .and_then(|r| r.as_str())
            .unwrap_or("");

        debug!("[stt] Transcribed: {} chars", text.len());
        Ok(text.to_string())
    }
}
