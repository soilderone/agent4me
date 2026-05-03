use serde::{Deserialize, Serialize};
use tracing::{debug, warn};

use crate::error::{AgentError, Result};
use crate::skills::downloader::Downloader;
use crate::skills::types::SkillSearchResult;

const CLAWHUB_API_BASE: &str = "https://clawhub.ai/api/v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SearchResponse {
    results: Option<Vec<SkillEntry>>,
    skills: Option<Vec<SkillEntry>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SkillEntry {
    slug: Option<String>,
    name: Option<String>,
    description: Option<String>,
    downloads: Option<u64>,
    stars: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SkillDetail {
    slug: Option<String>,
    name: Option<String>,
    description: Option<String>,
    latest_version: Option<String>,
    metadata: Option<SkillDetailMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SkillDetailMeta {
    openclaw: Option<serde_json::Value>,
}

pub struct ClawhubClient {
    downloader: Downloader,
    api_base: String,
}

impl ClawhubClient {
    pub fn new() -> Self {
        Self {
            downloader: Downloader::new(),
            api_base: CLAWHUB_API_BASE.to_string(),
        }
    }

    pub fn with_api_base(api_base: &str) -> Self {
        Self {
            downloader: Downloader::new(),
            api_base: api_base.to_string(),
        }
    }

    pub async fn search(&self, query: &str, limit: usize) -> Result<Vec<SkillSearchResult>> {
        let url = format!(
            "{}/search?q={}&limit={}",
            self.api_base,
            urlencoding(query),
            limit
        );

        debug!("ClawHub search: {}", url);

        let resp_text = self.downloader.download_text(&url).await;

        match resp_text {
            Ok(text) => {
                let parsed: serde_json::Value =
                    serde_json::from_str(&text).unwrap_or(serde_json::Value::Null);

                let results = self.parse_search_results(&parsed);
                debug!("ClawHub search returned {} results", results.len());
                Ok(results)
            }
            Err(e) => {
                warn!("ClawHub search failed: {}", e);
                Ok(Vec::new())
            }
        }
    }

    pub async fn download_skill(&self, slug: &str) -> Result<Vec<(String, String)>> {
        let url = format!(
            "{}/download?slug={}&tag=latest",
            self.api_base,
            urlencoding(slug)
        );

        debug!("ClawHub download: {}", url);

        let data = self.downloader.download_bytes(&url).await?;

        let tmp_dir =
            std::env::temp_dir().join(format!("agent_clawhub_{}", slug.replace('/', "_")));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir)?;

        let files = Downloader::extract_zip(&data, &tmp_dir)?;

        let moved_files = move_to_skill_subdir(&tmp_dir, slug, &files)?;

        Ok(moved_files)
    }

    pub async fn get_detail(&self, slug: &str) -> Option<String> {
        let url = format!("{}/skills/{}", self.api_base, urlencoding(slug));
        self.downloader
            .download_text(&url)
            .await
            .ok()
    }

    fn parse_search_results(&self, data: &serde_json::Value) -> Vec<SkillSearchResult> {
        let mut results = Vec::new();

        let items = data
            .as_array()
            .or_else(|| data.get("results").and_then(|v| v.as_array()))
            .or_else(|| data.get("skills").and_then(|v| v.as_array()));

        if let Some(items) = items {
            for item in items {
                let name = item
                    .get("slug")
                    .or_else(|| item.get("name"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown")
                    .to_string();

                let description = item
                    .get("description")
                    .and_then(|v| v.as_str())
                    .map(String::from);

                results.push(SkillSearchResult {
                    name,
                    description,
                    source: "clawhub".to_string(),
                    installed: false,
                });
            }
        }

        results
    }
}

impl Default for ClawhubClient {
    fn default() -> Self {
        Self::new()
    }
}

fn move_to_skill_subdir(
    tmp_dir: &std::path::Path,
    slug: &str,
    files: &[(String, String)],
) -> Result<Vec<(String, String)>> {
    let skill_name = slug.split('/').last().unwrap_or(slug);
    let skill_subdir = tmp_dir.join(skill_name);

    if skill_subdir.exists() && skill_subdir.is_dir() {
        let mut result = Vec::new();
        collect_text_files(&skill_subdir, &mut result)?;
        return Ok(result);
    }

    let skill_md = tmp_dir.join("SKILL.md");
    if skill_md.exists() {
        let sub = tmp_dir.join(skill_name);
        std::fs::create_dir_all(&sub)?;
        for entry in std::fs::read_dir(tmp_dir)? {
            let entry = entry?;
            let name = entry.file_name();
            if name == skill_name {
                continue;
            }
            let src = entry.path();
            let dst = sub.join(&name);
            if src.is_dir() {
                let _ = std::fs::rename(&src, &dst);
            } else {
                let _ = std::fs::rename(&src, &dst);
            }
        }
        let mut result = Vec::new();
        collect_text_files(&sub, &mut result)?;
        return Ok(result);
    }

    Ok(files.to_vec())
}

fn collect_text_files(
    dir: &std::path::Path,
    files: &mut Vec<(String, String)>,
) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_text_files(&path, files)?;
        } else {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            if crate::skills::downloader::is_text_file(&name) {
                let content = std::fs::read_to_string(&path).unwrap_or_default();
                files.push((name, content));
            }
        }
    }
    Ok(())
}

fn urlencoding(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            ' ' => "%20".to_string(),
            '/' => "%2F".to_string(),
            '#' => "%23".to_string(),
            '?' => "%3F".to_string(),
            '&' => "%26".to_string(),
            '=' => "%3D".to_string(),
            _ => c.to_string(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urlencoding_works() {
        assert_eq!(urlencoding("hello world"), "hello%20world");
        assert_eq!(urlencoding("a/b"), "a%2Fb");
    }

    #[test]
    fn parse_search_results_from_array() {
        let client = ClawhubClient::new();
        let data = serde_json::json!([
            {"slug": "python-pro", "description": "Python expert"},
            {"slug": "code-review", "description": "Code review"}
        ]);
        let results = client.parse_search_results(&data);
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].name, "python-pro");
    }

    #[test]
    fn parse_search_results_from_object() {
        let client = ClawhubClient::new();
        let data = serde_json::json!({
            "results": [{"slug": "test", "description": "A test"}]
        });
        let results = client.parse_search_results(&data);
        assert_eq!(results.len(), 1);
    }
}
