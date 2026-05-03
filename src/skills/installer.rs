use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio::sync::Mutex;
use tracing::{info, warn};

use crate::error::{AgentError, Result};
use crate::skills::clawhub::ClawhubClient;
use crate::skills::downloader::Downloader;
use crate::skills::github::GithubResolver;
use crate::skills::loader::SkillLoader;
use crate::skills::scanner::SecurityScanner;
use crate::skills::types::{
    InstallRecord, InstallResult, InstallSource, LockFile, RiskLevel, ScanResult,
    SkillSearchResult,
};

pub struct SkillInstaller {
    skills_dir: PathBuf,
    lock_path: PathBuf,
    loader: Arc<Mutex<SkillLoader>>,
    scanner: SecurityScanner,
    downloader: Downloader,
    clawhub: ClawhubClient,
    github: GithubResolver,
    force: bool,
}

impl SkillInstaller {
    pub fn new(
        skills_dir: PathBuf,
        loader: Arc<Mutex<SkillLoader>>,
    ) -> Self {
        let lock_path = skills_dir.join("lock.json");
        Self {
            skills_dir,
            lock_path,
            loader,
            scanner: SecurityScanner::new(),
            downloader: Downloader::new(),
            clawhub: ClawhubClient::new(),
            github: GithubResolver::new(),
            force: false,
        }
    }

    pub fn with_force(mut self, force: bool) -> Self {
        self.force = force;
        self
    }

    pub async fn install(&self, source: &InstallSource) -> Result<InstallResult> {
        info!("Installing skill from: {}", source.display());

        let (files, skill_name, version) = self.resolve_source(source).await?;

        if files.is_empty() {
            return Err(AgentError::Other("未找到任何文件".to_string()));
        }

        let scan = self.scanner.scan_files(&files);
        self.check_scan(&scan, &source.display())?;

        let hash = self.compute_files_hash(&files);

        let name = skill_name
            .clone()
            .unwrap_or_else(|| self.infer_name(&files));

        let target_dir = self.skills_dir.join(&name);
        if target_dir.exists() {
            if !self.force {
                let l = self.loader.lock().await;
                if l.get_discovered().contains_key(&name) {
                    return Err(AgentError::Other(format!(
                        "Skill '{}' 已存在。使用 --force 覆盖。",
                        name
                    )));
                }
            }
            let _ = std::fs::remove_dir_all(&target_dir);
        }

        self.write_files(&files, &target_dir)?;

        self.update_lock(&name, source, version.as_deref(), &hash, &scan)?;

        {
            let mut l = self.loader.lock().await;
            let _ = l.discover();
        }

        info!("Skill '{}' installed successfully", name);

        Ok(InstallResult {
            name,
            version,
            source: source.display(),
            path: target_dir,
            scan_result: scan,
        })
    }

    pub async fn search(&self, query: &str) -> Vec<SkillSearchResult> {
        let mut results = Vec::new();

        match self.clawhub.search(query, 10).await {
            Ok(clawhub_results) => results.extend(clawhub_results),
            Err(e) => warn!("ClawHub search failed: {}", e),
        }

        {
            let loader = self.loader.lock().await;
            for (_, meta) in loader.get_discovered() {
                let matches = meta
                    .name
                    .to_lowercase()
                    .contains(&query.to_lowercase())
                    || meta
                        .description
                        .as_deref()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&query.to_lowercase());

                if matches {
                    results.push(SkillSearchResult {
                        name: meta.name.clone(),
                        description: meta.description.clone(),
                        source: "local".to_string(),
                        installed: true,
                    });
                }
            }
        }

        for result in &mut results {
            if result.source == "local" {
                result.installed = true;
            } else {
                let loader = self.loader.lock().await;
                result.installed = loader.get_discovered().contains_key(&result.name);
            }
        }

        results
    }

    pub async fn uninstall(&self, name: &str) -> Result<String> {
        let skill_dir = self.skills_dir.join(name);
        if !skill_dir.exists() {
            return Err(AgentError::Other(format!(
                "Skill '{}' 未安装",
                name
            )));
        }

        let _ = std::fs::remove_dir_all(&skill_dir);

        {
            let mut loader = self.loader.lock().await;
            let _ = loader.discover();
        }

        let mut lock = self.load_lock();
        lock.remove(name);
        let _ = self.save_lock(&lock);

        info!("Skill '{}' uninstalled", name);
        Ok(format!("Skill '{}' 已卸载", name))
    }

    pub async fn update(&self, name: Option<&str>) -> Vec<String> {
        let lock = self.load_lock();
        let mut results = Vec::new();

        let targets: Vec<InstallRecord> = if let Some(n) = name {
            lock.get(n).cloned().into_iter().collect()
        } else {
            lock.skills.values().cloned().collect()
        };

        for record in targets {
            let source = match InstallSource::parse(&record.source) {
                Some(s) => s,
                None => {
                    results.push(format!("Skill '{}' — 无法解析来源: {}", record.name, record.source));
                    continue;
                }
            };

            match self.install(&source).await {
                Ok(result) => {
                    results.push(format!(
                        "✓ Skill '{}' 更新成功 ({} → {})",
                        result.name,
                        record.version.as_deref().unwrap_or("?"),
                        result.version.as_deref().unwrap_or("?")
                    ));
                }
                Err(e) => {
                    results.push(format!("✗ Skill '{}' 更新失败: {}", record.name, e));
                }
            }
        }

        if targets.is_empty() {
            results.push("没有已安装的 skill 需要更新".to_string());
        }

        results
    }

    async fn resolve_source(
        &self,
        source: &InstallSource,
    ) -> Result<(Vec<(String, String)>, Option<String>, Option<String>)> {
        match source {
            InstallSource::Clawhub { slug } => {
                let files = self.clawhub.download_skill(slug).await?;
                let name = slug.split('/').last().map(String::from);
                Ok((files, name, None))
            }
            InstallSource::Github {
                owner,
                repo,
                path,
            } => {
                let files = self
                    .github
                    .resolve(owner, repo, path.as_deref())
                    .await?;
                Ok((files, None, None))
            }
            InstallSource::Url(url) => {
                if url.ends_with(".zip") {
                    let data = self.downloader.download_bytes(url).await?;
                    let tmp_dir =
                        std::env::temp_dir().join(format!("agent_url_{}", url.len()));
                    let _ = std::fs::remove_dir_all(&tmp_dir);
                    let files = Downloader::extract_zip(&data, &tmp_dir)?;
                    Ok((files, None, None))
                } else {
                    let content = self.downloader.download_text(url).await?;
                    let filename = url
                        .rsplit('/')
                        .next()
                        .unwrap_or("SKILL.md")
                        .to_string();
                    let files = vec![(filename, content)];
                    Ok((files, None, None))
                }
            }
            InstallSource::Local(path) => {
                let target = self.skills_dir.join("temp_install");
                let _ = std::fs::remove_dir_all(&target);
                let files = Downloader::copy_local(path, &target)?;
                Ok((files, None, None))
            }
        }
    }

    fn check_scan(&self, scan: &ScanResult, source: &str) -> Result<()> {
        if scan.risk_level == RiskLevel::Critical {
            let reasons = scan.blocked.join("; ");
            return Err(AgentError::Other(format!(
                "安全扫描未通过 (critical): {}. 来源: {}",
                reasons, source
            )));
        }

        if scan.risk_level == RiskLevel::High && !self.force {
            let reasons = scan.blocked.join("; ");
            return Err(AgentError::Other(format!(
                "安全扫描发现高风险问题: {}. 使用 --force 强制安装. 来源: {}",
                reasons, source
            )));
        }

        Ok(())
    }

    fn write_files(&self, files: &[(String, String)], target_dir: &Path) -> Result<()> {
        std::fs::create_dir_all(target_dir)?;

        for (name, content) in files {
            let path = target_dir.join(name);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&path, content)?;
        }

        Ok(())
    }

    fn infer_name(&self, files: &[(String, String)]) -> String {
        for (name, content) in files {
            if name.to_lowercase() == "skill.md" {
                if let Ok(meta) =
                    crate::skills::loader::parse_skill_metadata_from_content(content)
                {
                    return meta.name;
                }
            }
        }

        "unknown-skill".to_string()
    }

    fn compute_files_hash(&self, files: &[(String, String)]) -> String {
        let mut combined = String::new();
        for (name, content) in files {
            combined.push_str(name);
            combined.push_str(content);
        }
        Downloader::compute_hash(combined.as_bytes())
    }

    fn load_lock(&self) -> LockFile {
        if self.lock_path.exists() {
            let content = std::fs::read_to_string(&self.lock_path).unwrap_or_default();
            serde_json::from_str(&content).unwrap_or_default()
        } else {
            LockFile::new()
        }
    }

    fn save_lock(&self, lock: &LockFile) -> Result<()> {
        if let Some(parent) = self.lock_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let content = serde_json::to_string_pretty(lock)?;
        std::fs::write(&self.lock_path, content)?;
        Ok(())
    }

    fn update_lock(
        &self,
        name: &str,
        source: &InstallSource,
        version: Option<&str>,
        hash: &str,
        scan: &ScanResult,
    ) -> Result<()> {
        let mut lock = self.load_lock();
        lock.add_record(InstallRecord {
            name: name.to_string(),
            source: source.display(),
            version: version.map(String::from),
            installed_at: chrono::Local::now(),
            hash: hash.to_string(),
            scan_risk: scan.risk_level.to_string(),
        });
        self.save_lock(&lock)
    }
}

use crate::skills::types::LockFile;
