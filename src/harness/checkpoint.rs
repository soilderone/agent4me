use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const DEFAULT_CHECKPOINT_DIR: &str = ".agent-rs/checkpoints";
const MAX_CHECKPOINTS: usize = 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CheckpointManifest {
    id: String,
    reason: String,
    created_at: i64,
    files: Vec<CheckpointFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CheckpointFile {
    original_path: String,
    existed: bool,
    backup_name: Option<String>,
}

pub fn create_checkpoint(paths: &[PathBuf], reason: &str) -> Result<Option<String>, String> {
    if checkpoints_disabled() || paths.is_empty() {
        return Ok(None);
    }

    let id = format!(
        "{}-{}",
        chrono::Utc::now().format("%Y%m%d%H%M%S"),
        uuid::Uuid::new_v4().simple()
    );
    let root = checkpoint_root().join(&id);
    let files_dir = root.join("files");
    std::fs::create_dir_all(&files_dir)
        .map_err(|e| format!("创建 checkpoint 目录失败: {}", e))?;

    let mut files = Vec::new();
    for (idx, path) in paths.iter().enumerate() {
        let abs = absolutize(path);
        if abs.exists() && abs.is_file() {
            let backup_name = format!("file-{}", idx);
            std::fs::copy(&abs, files_dir.join(&backup_name))
                .map_err(|e| format!("备份 {} 失败: {}", abs.display(), e))?;
            files.push(CheckpointFile {
                original_path: abs.display().to_string(),
                existed: true,
                backup_name: Some(backup_name),
            });
        } else {
            files.push(CheckpointFile {
                original_path: abs.display().to_string(),
                existed: false,
                backup_name: None,
            });
        }
    }

    let manifest = CheckpointManifest {
        id: id.clone(),
        reason: reason.to_string(),
        created_at: chrono::Utc::now().timestamp(),
        files,
    };
    let manifest_text = serde_json::to_string_pretty(&manifest)
        .map_err(|e| format!("序列化 checkpoint 失败: {}", e))?;
    std::fs::write(root.join("manifest.json"), manifest_text)
        .map_err(|e| format!("写入 checkpoint manifest 失败: {}", e))?;

    cleanup_old_checkpoints();
    Ok(Some(id))
}

pub fn rollback_latest() -> Result<String, String> {
    let latest = latest_checkpoint_dir()
        .ok_or_else(|| "没有可回滚的 checkpoint".to_string())?;
    rollback_checkpoint(&latest)
}

fn rollback_checkpoint(dir: &Path) -> Result<String, String> {
    let manifest_path = dir.join("manifest.json");
    let manifest_text = std::fs::read_to_string(&manifest_path)
        .map_err(|e| format!("读取 checkpoint manifest 失败: {}", e))?;
    let manifest: CheckpointManifest = serde_json::from_str(&manifest_text)
        .map_err(|e| format!("解析 checkpoint manifest 失败: {}", e))?;

    for file in &manifest.files {
        let original = PathBuf::from(&file.original_path);
        if file.existed {
            let backup = file
                .backup_name
                .as_ref()
                .ok_or_else(|| format!("checkpoint {} 缺少备份文件名", manifest.id))?;
            if let Some(parent) = original.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("创建目录 {} 失败: {}", parent.display(), e))?;
            }
            std::fs::copy(dir.join("files").join(backup), &original)
                .map_err(|e| format!("恢复 {} 失败: {}", original.display(), e))?;
        } else if original.exists() {
            std::fs::remove_file(&original)
                .map_err(|e| format!("删除新建文件 {} 失败: {}", original.display(), e))?;
        }
    }

    Ok(format!(
        "已回滚 checkpoint {} ({} 个文件, reason={})",
        manifest.id,
        manifest.files.len(),
        manifest.reason
    ))
}

fn latest_checkpoint_dir() -> Option<PathBuf> {
    let root = checkpoint_root();
    let entries = std::fs::read_dir(root).ok()?;
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir() && p.join("manifest.json").exists())
        .collect();
    dirs.sort();
    dirs.pop()
}

fn cleanup_old_checkpoints() {
    let root = checkpoint_root();
    let entries = match std::fs::read_dir(&root) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    let remove_count = dirs.len().saturating_sub(MAX_CHECKPOINTS);
    for dir in dirs.into_iter().take(remove_count) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

fn checkpoints_disabled() -> bool {
    if std::env::var("AGENT_DISABLE_CHECKPOINTS")
        .map(|v| matches!(v.to_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false)
    {
        return true;
    }

    #[cfg(test)]
    {
        return !std::env::var("AGENT_ENABLE_CHECKPOINTS")
            .map(|v| matches!(v.to_lowercase().as_str(), "1" | "true" | "yes"))
            .unwrap_or(false);
    }

    #[cfg(not(test))]
    false
}

fn checkpoint_root() -> PathBuf {
    std::env::var("AGENT_CHECKPOINT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(DEFAULT_CHECKPOINT_DIR))
}

fn absolutize(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, OnceLock};

    fn test_lock() -> &'static Mutex<()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(()))
    }

    #[test]
    fn checkpoint_restore_existing_file() {
        let _guard = test_lock().lock().unwrap();
        let dir = std::env::temp_dir().join(format!("agent_rs_checkpoint_{}", uuid::Uuid::new_v4()));
        let _ = std::fs::create_dir_all(&dir);
        let checkpoint_dir = dir.join("checkpoints");
        std::env::set_var("AGENT_CHECKPOINT_DIR", &checkpoint_dir);
        std::env::set_var("AGENT_ENABLE_CHECKPOINTS", "true");

        let file = dir.join("a.txt");
        std::fs::write(&file, "old").unwrap();
        create_checkpoint(&[file.clone()], "test").unwrap();
        std::fs::write(&file, "new").unwrap();
        rollback_latest().unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "old");

        std::env::remove_var("AGENT_CHECKPOINT_DIR");
        std::env::remove_var("AGENT_ENABLE_CHECKPOINTS");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn checkpoint_removes_new_file() {
        let _guard = test_lock().lock().unwrap();
        let dir = std::env::temp_dir().join(format!("agent_rs_checkpoint_new_{}", uuid::Uuid::new_v4()));
        let _ = std::fs::create_dir_all(&dir);
        let checkpoint_dir = dir.join("checkpoints");
        std::env::set_var("AGENT_CHECKPOINT_DIR", &checkpoint_dir);
        std::env::set_var("AGENT_ENABLE_CHECKPOINTS", "true");

        let file = dir.join("new.txt");
        create_checkpoint(&[file.clone()], "test").unwrap();
        std::fs::write(&file, "created").unwrap();
        rollback_latest().unwrap();
        assert!(!file.exists());

        std::env::remove_var("AGENT_CHECKPOINT_DIR");
        std::env::remove_var("AGENT_ENABLE_CHECKPOINTS");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
