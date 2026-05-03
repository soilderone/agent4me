use std::io::Write;
use std::path::Path;

use crate::error::{AgentError, Result};

pub struct Downloader {
    client: reqwest::Client,
}

impl Downloader {
    pub fn new() -> Self {
        Self {
            client: reqwest::Client::new(),
        }
    }

    pub async fn download_text(&self, url: &str) -> Result<String> {
        let resp = self
            .client
            .get(url)
            .timeout(std::time::Duration::from_secs(30))
            .send()
            .await
            .map_err(AgentError::Http)?;

        let status = resp.status();
        if !status.is_success() {
            return Err(AgentError::Other(format!(
                "下载失败 HTTP {}: {}",
                status,
                url
            )));
        }

        resp.text()
            .await
            .map_err(|e| AgentError::Other(format!("读取响应失败: {}", e)))
    }

    pub async fn download_bytes(&self, url: &str) -> Result<Vec<u8>> {
        let resp = self
            .client
            .get(url)
            .timeout(std::time::Duration::from_secs(60))
            .send()
            .await
            .map_err(AgentError::Http)?;

        let status = resp.status();
        if !status.is_success() {
            return Err(AgentError::Other(format!(
                "下载失败 HTTP {}: {}",
                status,
                url
            )));
        }

        resp.bytes()
            .await
            .map(|b| b.to_vec())
            .map_err(|e| AgentError::Other(format!("读取响应失败: {}", e)))
    }

    pub fn extract_zip(data: &[u8], target_dir: &Path) -> Result<Vec<(String, String)>> {
        std::fs::create_dir_all(target_dir)?;

        let reader = std::io::Cursor::new(data);
        let mut archive = zip::ZipArchive::new(reader)
            .map_err(|e| AgentError::Other(format!("ZIP 解析失败: {}", e)))?;

        let mut files = Vec::new();

        for i in 0..archive.len() {
            let mut entry = archive
                .by_index(i)
                .map_err(|e| AgentError::Other(format!("ZIP 读取条目失败: {}", e)))?;

            let entry_name = entry.name().to_string();
            if entry_name.contains("..") || entry_name.starts_with('/') {
                continue;
            }

            if entry.is_dir() {
                let dir_path = target_dir.join(&entry_name);
                std::fs::create_dir_all(&dir_path)?;
                continue;
            }

            let file_path = target_dir.join(&entry_name);
            if let Some(parent) = file_path.parent() {
                std::fs::create_dir_all(parent)?;
            }

            let is_text = is_text_file(&entry_name);
            if is_text {
                let mut content = String::new();
                std::io::Read::read_to_string(&mut entry, &mut content)
                    .map_err(|e| AgentError::Other(format!("读取 {} 失败: {}", entry_name, e)))?;
                files.push((entry_name.clone(), content.clone()));

                let mut f = std::fs::File::create(&file_path)?;
                f.write_all(content.as_bytes())?;
            } else {
                let mut buf = Vec::new();
                std::io::Read::read_to_end(&mut entry, &mut buf)
                    .map_err(|e| AgentError::Other(format!("读取 {} 失败: {}", entry_name, e)))?;
                let mut f = std::fs::File::create(&file_path)?;
                f.write_all(&buf)?;
            }
        }

        Ok(files)
    }

    pub fn copy_local(source: &Path, target_dir: &Path) -> Result<Vec<(String, String)>> {
        std::fs::create_dir_all(target_dir)?;

        let mut files = Vec::new();
        copy_dir_recursive(source, target_dir, &mut files)?;
        Ok(files)
    }

    pub fn save_single_file(content: &str, filename: &str, target_dir: &Path) -> Result<Vec<(String, String)>> {
        std::fs::create_dir_all(target_dir)?;
        let file_path = target_dir.join(filename);
        std::fs::write(&file_path, content)?;
        Ok(vec![(filename.to_string(), content.to_string())])
    }

    pub fn compute_hash(data: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(data);
        format!("{:x}", hasher.finalize())
    }
}

impl Default for Downloader {
    fn default() -> Self {
        Self::new()
    }
}

fn is_text_file(name: &str) -> bool {
    let text_extensions = [
        "md", "txt", "yaml", "yml", "json", "toml", "xml", "html", "css",
        "js", "ts", "py", "rs", "go", "sh", "bash", "zsh", "rb", "java",
        "c", "cpp", "h", "hpp", "sql", "env", "ini", "cfg", "conf",
        "gitignore", "dockerignore", "editorconfig",
    ];

    let lower = name.to_lowercase();
    text_extensions.iter().any(|ext| lower.ends_with(&format!(".{}", ext)))
        || lower == "skill.md"
        || lower == "makefile"
        || lower == "dockerfile"
        || lower == "license"
        || lower == "readme"
}

fn copy_dir_recursive(
    source: &Path,
    target: &Path,
    files: &mut Vec<(String, String)>,
) -> Result<()> {
    if !source.is_dir() {
        if source.is_file() {
            let content = std::fs::read_to_string(source).unwrap_or_default();
            let name = source
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            files.push((name, content));
            std::fs::copy(source, target)?;
        }
        return Ok(());
    }

    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let src_path = entry.path();
        let file_name = entry.file_name();
        let tgt_path = target.join(&file_name);

        if src_path.is_dir() {
            if file_name == ".git" || file_name == "node_modules" {
                continue;
            }
            std::fs::create_dir_all(&tgt_path)?;
            copy_dir_recursive(&src_path, &tgt_path, files)?;
        } else {
            let is_text = is_text_file(&file_name.to_string_lossy());
            if is_text {
                let content = std::fs::read_to_string(&src_path).unwrap_or_default();
                files.push((
                    file_name.to_string_lossy().to_string(),
                    content.clone(),
                ));
                std::fs::write(&tgt_path, &content)?;
            } else {
                std::fs::copy(&src_path, &tgt_path)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_text_file_detection() {
        assert!(is_text_file("SKILL.md"));
        assert!(is_text_file("script.py"));
        assert!(is_text_file("config.yaml"));
        assert!(is_text_file("data.json"));
        assert!(!is_text_file("image.png"));
        assert!(!is_text_file("binary.exe"));
    }

    #[test]
    fn save_single_file_works() {
        let dir = std::env::temp_dir().join("agent_test_downloader");
        let _ = std::fs::remove_dir_all(&dir);
        let files = Downloader::save_single_file(
            "# Test\n\nHello",
            "SKILL.md",
            &dir,
        )
        .unwrap();
        assert_eq!(files.len(), 1);
        assert!(dir.join("SKILL.md").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn compute_hash_deterministic() {
        let h1 = Downloader::compute_hash(b"hello");
        let h2 = Downloader::compute_hash(b"hello");
        assert_eq!(h1, h2);
        let h3 = Downloader::compute_hash(b"world");
        assert_ne!(h1, h3);
    }
}
