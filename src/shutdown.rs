use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tracing::info;

pub struct ShutdownSignal {
    tx: tokio::sync::watch::Sender<bool>,
    rx: tokio::sync::watch::Receiver<bool>,
}

impl ShutdownSignal {
    pub fn new() -> Self {
        let (tx, rx) = tokio::sync::watch::channel(false);
        Self { tx, rx }
    }

    pub fn trigger(&self) {
        let _ = self.tx.send(true);
    }

    pub async fn wait(&self) {
        let mut rx = self.rx.clone();
        while !*rx.borrow_and_update() {
            if rx.changed().await.is_err() {
                break;
            }
        }
    }

    pub fn is_triggered(&self) -> bool {
        *self.rx.borrow()
    }
}

pub fn setup_shutdown_handler() -> ShutdownSignal {
    let signal = ShutdownSignal::new();
    let tx = signal.tx.clone();
    
    tokio::spawn(async move {
        tokio::signal::ctrl_c().await.ok();
        info!("收到中断信号，正在优雅关闭...");
        let _ = tx.send(true);
    });
    
    signal
}
