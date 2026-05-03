use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Mutex;
use tracing::{error, info};

use crate::cron::jobs::{CronJob, JobStore};

pub struct CronScheduler {
    store: Arc<Mutex<JobStore>>,
    agent_factory: Option<Arc<dyn Fn() -> crate::core::agent::Agent + Send + Sync>>,
    tick_interval: Duration,
    running: bool,
}

impl CronScheduler {
    pub fn new(store: JobStore, tick_interval: Duration) -> Self {
        Self {
            store: Arc::new(Mutex::new(store)),
            agent_factory: None,
            tick_interval,
            running: false,
        }
    }

    pub fn set_agent_factory(&mut self, factory: Arc<dyn Fn() -> crate::core::agent::Agent + Send + Sync>) {
        self.agent_factory = Some(factory);
    }

    pub fn with_default_tick(store: JobStore) -> Self {
        Self::new(store, Duration::from_secs(60))
    }

    pub async fn start(&mut self) {
        if self.running {
            return;
        }
        self.running = true;
        info!("Cron scheduler started (tick: {}s)", self.tick_interval.as_secs());

        let mut interval = tokio::time::interval(self.tick_interval);

        while self.running {
            interval.tick().await;
            self.tick().await;
        }
    }

    pub fn stop(&mut self) {
        self.running = false;
        info!("Cron scheduler stopped");
    }

    async fn tick(&self) {
        let due_jobs = {
            let mut store = self.store.lock().await;
            store.get_due_jobs()
        };

        if due_jobs.is_empty() {
            return;
        }

        info!("Cron: {} job(s) due", due_jobs.len());

        for job in due_jobs {
            info!("Cron: executing '{}' -> {}", job.name, job.schedule.display());
            match self.execute_job(&job).await {
                Ok(output) => {
                    info!("Cron '{}' completed: {} chars", job.name, output.len());
                }
                Err(e) => {
                    error!("Cron '{}' failed: {}", job.name, e);
                }
            }
        }
    }

    async fn execute_job(&self, job: &CronJob) -> Result<String, String> {
        let factory = self.agent_factory.as_ref()
            .ok_or_else(|| "Agent factory not configured".to_string())?;

        let mut agent = factory();
        let result = agent.run(&job.prompt).await;
        Ok(result)
    }

    pub async fn add_job(&self, job: CronJob) -> Result<String, String> {
        let mut store = self.store.lock().await;
        store.add(job)
    }

    pub async fn remove_job(&self, name: &str) -> Result<String, String> {
        let mut store = self.store.lock().await;
        store.remove(name)
    }

    pub async fn toggle_job(&self, name: &str) -> Result<String, String> {
        let mut store = self.store.lock().await;
        store.toggle(name)
    }

    pub async fn list_jobs(&self) -> Vec<String> {
        let store = self.store.lock().await;
        let jobs = store.list();

        if jobs.is_empty() {
            return vec!["没有定时任务".to_string()];
        }

        let mut lines = vec![format!("定时任务 ({} 个):", jobs.len())];
        for job in jobs {
            let enabled = if job.enabled { "启用" } else { "停用" };
            let schedule = job.schedule.display();
            let last_run = job
                .last_run
                .map(|t| {
                    chrono::DateTime::from_timestamp(t, 0)
                        .map(|dt| dt.format("%Y-%m-%d %H:%M").to_string())
                        .unwrap_or_else(|| t.to_string())
                })
                .unwrap_or_else(|| "从未运行".into());
            lines.push(format!(
                "  {} [{}] {} — 上次运行: {}, 已运行 {} 次",
                job.name, enabled, schedule, last_run, job.run_count
            ));
            lines.push(format!("    提示: {}", &job.prompt[..job.prompt.len().min(80)]));
        }

        lines
    }
}

pub fn default_jobs_path() -> PathBuf {
    dirs::home_dir()
        .map(|h| h.join(".agent-rs").join("cron_jobs.json"))
        .unwrap_or_else(|| PathBuf::from("cron_jobs.json"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cron::jobs::ScheduleConfig;

    #[tokio::test]
    async fn scheduler_add_list_remove() {
        let dir = std::env::temp_dir().join(format!("agent_rs_sched_{}", uuid::Uuid::new_v4()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("jobs.json");
        let store = JobStore::load(&path);
        let scheduler = CronScheduler::with_default_tick(store);

        scheduler
            .add_job(CronJob {
                name: "test".into(),
                prompt: "hello".into(),
                schedule: ScheduleConfig::IntervalHours(1),
                platform: "cli".into(),
                enabled: true,
                skills: vec![],
                last_run: None,
                next_run: None,
                run_count: 0,
                created_at: None,
            })
            .await
            .unwrap();

        let list = scheduler.list_jobs().await;
        assert!(list.iter().any(|l| l.contains("test")));

        scheduler.remove_job("test").await.unwrap();
        let list = scheduler.list_jobs().await;
        assert!(list[0].contains("没有"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn scheduler_toggle() {
        let dir = std::env::temp_dir().join(format!("agent_rs_sched_toggle_{}", uuid::Uuid::new_v4()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("jobs.json");
        let store = JobStore::load(&path);
        let scheduler = CronScheduler::with_default_tick(store);

        scheduler
            .add_job(CronJob {
                name: "toggle-test".into(),
                prompt: "hi".into(),
                schedule: ScheduleConfig::IntervalMinutes(5),
                platform: "cli".into(),
                enabled: true,
                skills: vec![],
                last_run: None,
                next_run: None,
                run_count: 0,
                created_at: None,
            })
            .await
            .unwrap();

        scheduler.toggle_job("toggle-test").await.unwrap();
        let list = scheduler.list_jobs().await;
        assert!(list.iter().any(|l| l.contains("停用")));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
