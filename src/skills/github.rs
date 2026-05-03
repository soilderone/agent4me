use serde::Deserialize;
use tracing::debug;

use crate::error::{AgentError, Result};
use crate::skills::downloader::Downloader;

const GITHUB_API_BASE: &str = "https://api.github.com";

#[derive(Debug, Clone, Deserialize)]
struct GitHubContent {
    name: String,
    path: String,
    #[serde(rename = "type")]
    content_type: String,
    download_url: Option<String>,
    encoding: Option<String>,
    content: Option<String>,
}

pub struct GithubResolver {
    downloader: Downloader,
}

impl GithubResolver {
    pub fn new() -> Self {
        Self {
            downloader: Downloader::new(),
        }
    }

    pub async fn resolve(
        &self,
        owner: &str,
        repo: &str,
        path: Option<&str>,
    ) -> Result<Vec<(String, String)>> {
        let skill_path = path.unwrap_or("");
        let api_path = if skill_path.is_empty() {
            format!("{}/repos/{}/{}/contents", GITHUB_API_BASE, owner, repo)
        } else {
            format!(
                "{}/repos/{}/{}/contents/{}",
                GITHUB_API_BASE, owner, repo, skill_path
            )
        };

        debug!("GitHub resolve: {}", api_path);

        let resp_text = self
            .downloader
            .download_text(&api_path)
            .await
            .map_err(|e| {
                AgentError::Other(format!(
                    "GitHub API 访问失败 {}/{}: {}",
                    owner, repo, e
                ))
            })?;

        let contents: serde_json::Value =
            serde_json::from_str(&resp_text).unwrap_or(serde_json::Value::Null);

        let mut files = Vec::new();

        if contents.is_array() {
            self.process_directory_listing(&contents, &mut files).await?;
        } else if contents.is_object() {
            if let Some(content) = contents.get("content") {
                let name = contents
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("SKILL.md");
                let decoded = decode_base64_content(content.as_str().unwrap_or(""));
                files.push((name.to_string(), decoded));
            }
        }

        if files.is_empty() && skill_path.is_empty() {
            debug!("No SKILL.md at root, scanning subdirectories...");
            files = self.scan_subdirectories(owner, repo, &contents).await?;
        }

        if files.is_empty() {
            return Err(AgentError::Other(format!(
                "在 github:{}/{} 中未找到 SKILL.md",
                owner, repo
            )));
        }

        Ok(files)
    }

    async fn process_directory_listing(
        &self,
        contents: &serde_json::Value,
        files: &mut Vec<(String, String)>,
    ) -> Result<()> {
        let items = contents
            .as_array()
            .ok_or_else(|| AgentError::Other("Invalid GitHub response".into()))?;

        for item in items {
            let name = item
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let item_type = item.get("type").and_then(|v| v.as_str()).unwrap_or("");
            let download_url = item.get("download_url").and_then(|v| v.as_str());

            if item_type == "file" && name.to_lowercase() == "skill.md" {
                if let Some(url) = download_url {
                    let content = self.downloader.download_text(url).await.unwrap_or_default();
                    files.push((name.to_string(), content));
                }
            }
        }

        Ok(())
    }

    async fn scan_subdirectories(
        &self,
        owner: &str,
        repo: &str,
        root_contents: &serde_json::Value,
    ) -> Result<Vec<(String, String)>> {
        let items = root_contents
            .as_array()
            .ok_or_else(|| AgentError::Other("Invalid root listing".into()))?;

        let mut all_files = Vec::new();

        for item in items {
            let name = item
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let item_type = item.get("type").and_then(|v| v.as_str()).unwrap_or("");

            if item_type != "dir" || name.starts_with('.') {
                continue;
            }

            let sub_api = format!(
                "{}/repos/{}/{}/contents/{}",
                GITHUB_API_BASE, owner, repo, name
            );

            if let Ok(text) = self.downloader.download_text(&sub_api).await {
                if let Ok(sub_contents) = serde_json::from_str::<serde_json::Value>(&text) {
                    let mut sub_files = Vec::new();
                    let _ = self
                        .process_directory_listing(&sub_contents, &mut sub_files)
                        .await;
                    if !sub_files.is_empty() {
                        for (fname, fcontent) in sub_files {
                            all_files.push((format!("{}/{}", name, fname), fcontent));
                        }
                    }
                }
            }
        }

        Ok(all_files)
    }

    pub async fn download_url(
        &self,
        owner: &str,
        repo: &str,
        path: &str,
    ) -> Result<String> {
        let url = format!(
            "https://raw.githubusercontent.com/{}/{}/main/{}",
            owner, repo, path
        );

        self.downloader
            .download_text(&url)
            .await
            .or_else(|_| async {
                let alt_url = format!(
                    "https://raw.githubusercontent.com/{}/{}/master/{}",
                    owner, repo, path
                );
                self.downloader.download_text(&alt_url).await
            })
            .await
    }
}

impl Default for GithubResolver {
    fn default() -> Self {
        Self::new()
    }
}

fn decode_base64_content(encoded: &str) -> String {
    let cleaned: String = encoded.chars().filter(|c| !c.is_whitespace()).collect();
    base64::engine::general_purpose::STANDARD
        .decode(&cleaned)
        .map(|bytes| String::from_utf8_lossy(&bytes).to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_base64_works() {
        let encoded = "SGVsbG8gV29ybGQ=";
        let decoded = decode_base64_content(encoded);
        assert_eq!(decoded, "Hello World");
    }

    #[test]
    fn decode_base64_with_whitespace() {
        let encoded = "SGVs\nbG8g\nV29y\nbGQ=";
        let decoded = decode_base64_content(encoded);
        assert_eq!(decoded, "Hello World");
    }
}
