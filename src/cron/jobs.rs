use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CronJob {
    pub name: String,
    pub prompt: String,
    pub schedule: ScheduleConfig,
    pub platform: String,
    pub enabled: bool,
    #[serde(default)]
    pub skills: Vec<String>,
    #[serde(default)]
    pub last_run: Option<i64>,
    #[serde(default)]
    pub next_run: Option<i64>,
    #[serde(default)]
    pub run_count: u64,
    #[serde(default)]
    pub created_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ScheduleConfig {
    IntervalSeconds(u64),
    IntervalMinutes(u64),
    IntervalHours(u64),
    Daily { hour: u32, minute: u32 },
    Weekly { day: u32, hour: u32, minute: u32 },
    Once { timestamp: i64 },
}

impl ScheduleConfig {
    pub fn next_timestamp(&self, after: i64) -> Option<i64> {
        match self {
            ScheduleConfig::IntervalSeconds(secs) => Some(after + *secs as i64),
            ScheduleConfig::IntervalMinutes(mins) => Some(after + (*mins as i64) * 60),
            ScheduleConfig::IntervalHours(hrs) => Some(after + (*hrs as i64) * 3600),
            ScheduleConfig::Daily { hour, minute } => {
                let next = next_daily(after, *hour, *minute);
                Some(next)
            }
            ScheduleConfig::Weekly { day, hour, minute } => {
                let next = next_weekly(after, *day, *hour, *minute);
                Some(next)
            }
            ScheduleConfig::Once { timestamp } => {
                if *timestamp > after {
                    Some(*timestamp)
                } else {
                    None
                }
            }
        }
    }

    pub fn display(&self) -> String {
        match self {
            ScheduleConfig::IntervalSeconds(s) => format!("每 {} 秒", s),
            ScheduleConfig::IntervalMinutes(m) => format!("每 {} 分钟", m),
            ScheduleConfig::IntervalHours(h) => format!("每 {} 小时", h),
            ScheduleConfig::Daily { hour, minute } => format!("每天 {}:{}", hour, minute),
            ScheduleConfig::Weekly { day, hour, minute } => {
                let day_name = match day {
                    0 => "周日",
                    1 => "周一",
                    2 => "周二",
                    3 => "周三",
                    4 => "周四",
                    5 => "周五",
                    6 => "周六",
                    _ => "未知",
                };
                format!("{} {}:{}", day_name, hour, minute)
            }
            ScheduleConfig::Once { timestamp } => {
                chrono::DateTime::from_timestamp(*timestamp, 0)
                    .map(|t| t.format("%Y-%m-%d %H:%M").to_string())
                    .unwrap_or_else(|| timestamp.to_string())
            }
        }
    }
}

pub struct JobStore {
    path: std::path::PathBuf,
    jobs: HashMap<String, CronJob>,
}

impl JobStore {
    pub fn load(path: &Path) -> Self {
        let jobs = if path.exists() {
            match std::fs::read_to_string(path) {
                Ok(content) => serde_json::from_str(&content).unwrap_or_default(),
                Err(_) => HashMap::new(),
            }
        } else {
            HashMap::new()
        };

        Self {
            path: path.to_path_buf(),
            jobs,
        }
    }

    pub fn save(&self) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let content = serde_json::to_string_pretty(&self.jobs)
            .map_err(|e| format!("序列化失败: {}", e))?;
        std::fs::write(&self.path, content)
            .map_err(|e| format!("写入失败: {}", e))
    }

    pub fn add(&mut self, job: CronJob) -> Result<String, String> {
        if self.jobs.contains_key(&job.name) {
            return Err(format!("任务 '{}' 已存在", job.name));
        }

        let now = now_secs();
        let mut job = job;
        job.created_at = Some(now);
        job.next_run = job.schedule.next_timestamp(now);

        let name = job.name.clone();
        let display = job.schedule.display();
        self.jobs.insert(name.clone(), job);
        self.save()?;

        info!("Added cron job '{}': {}", name, display);
        Ok(format!("已添加定时任务 '{}' ({})", name, display))
    }

    pub fn remove(&mut self, name: &str) -> Result<String, String> {
        if self.jobs.remove(name).is_some() {
            self.save()?;
            Ok(format!("已删除任务 '{}'", name))
        } else {
            Err(format!("任务 '{}' 不存在", name))
        }
    }

    pub fn toggle(&mut self, name: &str) -> Result<String, String> {
        let job = self
            .jobs
            .get_mut(name)
            .ok_or_else(|| format!("任务 '{}' 不存在", name))?;
        job.enabled = !job.enabled;
        let status = if job.enabled { "启用" } else { "停用" };
        self.save()?;
        Ok(format!("任务 '{}' 已{}", name, status))
    }

    pub fn get_due_jobs(&mut self) -> Vec<CronJob> {
        let now = now_secs();
        let mut due = Vec::new();

        for job in self.jobs.values_mut() {
            if !job.enabled {
                continue;
            }

            if let Some(next) = job.next_run {
                if next <= now {
                    due.push(job.clone());
                    job.last_run = Some(now);
                    job.next_run = job.schedule.next_timestamp(now);
                    job.run_count += 1;
                }
            }
        }

        if !due.is_empty() {
            let _ = self.save();
        }

        due
    }

    pub fn list(&self) -> Vec<&CronJob> {
        let mut jobs: Vec<&CronJob> = self.jobs.values().collect();
        jobs.sort_by_key(|j| j.name.clone());
        jobs
    }

    pub fn get(&self, name: &str) -> Option<&CronJob> {
        self.jobs.get(name)
    }
}

fn next_daily(after: i64, hour: u32, minute: u32) -> i64 {
    use chrono::{Datelike, Timelike};

    let dt = chrono::DateTime::from_timestamp(after, 0)
        .unwrap_or_else(|| chrono::Utc::now());

    let mut next = dt
        .with_hour(hour)
        .and_then(|d| d.with_minute(minute))
        .and_then(|d| d.with_second(0))
        .unwrap_or(dt);

    if next.timestamp() <= after {
        next = next + chrono::Duration::days(1);
    }

    next.timestamp()
}

fn next_weekly(after: i64, day: u32, hour: u32, minute: u32) -> i64 {
    use chrono::{Datelike, Timelike};

    let dt = chrono::DateTime::from_timestamp(after, 0)
        .unwrap_or_else(|| chrono::Utc::now());

    let current_weekday = dt.weekday().num_days_from_sunday();
    let mut days_ahead = (day as i64) - (current_weekday as i64);
    if days_ahead < 0 {
        days_ahead += 7;
    }

    let target = dt + chrono::Duration::days(days_ahead);
    let next = target
        .with_hour(hour)
        .and_then(|d| d.with_minute(minute))
        .and_then(|d| d.with_second(0))
        .unwrap_or(target);

    if next.timestamp() <= after {
        let adjusted = next + chrono::Duration::weeks(1);
        return adjusted.timestamp();
    }

    next.timestamp()
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store() -> (JobStore, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("agent_rs_cron_{}", uuid::Uuid::new_v4()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("jobs.json");
        let store = JobStore::load(&path);
        (store, dir)
    }

    #[test]
    fn add_and_list_job() {
        let (mut store, dir) = temp_store();
        store.add(CronJob {
            name: "test".into(),
            prompt: "say hello".into(),
            schedule: ScheduleConfig::IntervalMinutes(30),
            platform: "cli".into(),
            enabled: true,
            skills: vec![],
            last_run: None,
            next_run: None,
            run_count: 0,
            created_at: None,
        }).unwrap();

        let list = store.list();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "test");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn duplicate_name_rejected() {
        let (mut store, dir) = temp_store();
        store.add(CronJob {
            name: "dup".into(),
            prompt: "a".into(),
            schedule: ScheduleConfig::IntervalHours(1),
            platform: "cli".into(),
            enabled: true,
            skills: vec![],
            last_run: None,
            next_run: None,
            run_count: 0,
            created_at: None,
        }).unwrap();

        let result = store.add(CronJob {
            name: "dup".into(),
            prompt: "b".into(),
            schedule: ScheduleConfig::IntervalHours(2),
            platform: "cli".into(),
            enabled: true,
            skills: vec![],
            last_run: None,
            next_run: None,
            run_count: 0,
            created_at: None,
        });
        assert!(result.is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_job() {
        let (mut store, dir) = temp_store();
        store.add(CronJob {
            name: "rm".into(),
            prompt: "x".into(),
            schedule: ScheduleConfig::IntervalSeconds(60),
            platform: "cli".into(),
            enabled: true,
            skills: vec![],
            last_run: None,
            next_run: None,
            run_count: 0,
            created_at: None,
        }).unwrap();

        store.remove("rm").unwrap();
        assert!(store.list().is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn toggle_job() {
        let (mut store, dir) = temp_store();
        store.add(CronJob {
            name: "toggle".into(),
            prompt: "x".into(),
            schedule: ScheduleConfig::IntervalHours(1),
            platform: "cli".into(),
            enabled: true,
            skills: vec![],
            last_run: None,
            next_run: None,
            run_count: 0,
            created_at: None,
        }).unwrap();

        store.toggle("toggle").unwrap();
        assert!(!store.get("toggle").unwrap().enabled);
        store.toggle("toggle").unwrap();
        assert!(store.get("toggle").unwrap().enabled);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn schedule_interval_next() {
        let s = ScheduleConfig::IntervalMinutes(30);
        let next = s.next_timestamp(1000).unwrap();
        assert_eq!(next, 1000 + 30 * 60);
    }

    #[test]
    fn schedule_once_past() {
        let s = ScheduleConfig::Once { timestamp: 1000 };
        assert!(s.next_timestamp(2000).is_none());
    }

    #[test]
    fn schedule_display() {
        assert!(ScheduleConfig::IntervalHours(2).display().contains("2 小时"));
        assert!(ScheduleConfig::Daily { hour: 9, minute: 30 }.display().contains("9:30"));
        assert!(ScheduleConfig::Weekly { day: 1, hour: 10, minute: 0 }.display().contains("周一"));
    }

    #[test]
    fn persist_and_reload() {
        let dir = std::env::temp_dir().join(format!("agent_rs_cron_persist_{}", uuid::Uuid::new_v4()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("jobs.json");

        {
            let mut store = JobStore::load(&path);
            store.add(CronJob {
                name: "persist".into(),
                prompt: "test".into(),
                schedule: ScheduleConfig::IntervalHours(1),
                platform: "cli".into(),
                enabled: true,
                skills: vec![],
                last_run: None,
                next_run: None,
                run_count: 0,
                created_at: None,
            }).unwrap();
        }

        let store2 = JobStore::load(&path);
        assert_eq!(store2.list().len(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
