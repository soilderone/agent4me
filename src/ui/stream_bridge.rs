use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc as std_mpsc, Arc, Mutex as StdMutex};

use serde_json::Value;
use tokio::sync::{mpsc, Mutex};
use tokio::task::JoinHandle;

use crate::core::agent::Agent;
use crate::core::stream::StreamEvent;
use crate::harness::guardrails::ApprovalCallback;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalDecision {
    Allow,
    Deny,
    AlwaysAllow,
}

pub struct ApprovalRequest {
    pub id: u64,
    pub tool_name: String,
    pub arguments: Value,
    pub respond_to: std_mpsc::Sender<ApprovalDecision>,
}

pub enum BridgeEvent {
    Started { input: String },
    Stream(StreamEvent),
    ApprovalRequest(ApprovalRequest),
    WorkerFinished,
    WorkerError(String),
}

static NEXT_APPROVAL_ID: AtomicU64 = AtomicU64::new(1);

pub fn create_tui_approval_callback(
    tx: mpsc::UnboundedSender<BridgeEvent>,
) -> ApprovalCallback {
    let always_allowed = Arc::new(StdMutex::new(HashSet::<String>::new()));

    Box::new(move |tool_name: &str, arguments: &Value| -> bool {
        if always_allowed
            .lock()
            .map(|allowed| allowed.contains(tool_name))
            .unwrap_or(false)
        {
            return true;
        }

        let (decision_tx, decision_rx) = std_mpsc::channel();
        let request = ApprovalRequest {
            id: NEXT_APPROVAL_ID.fetch_add(1, Ordering::Relaxed),
            tool_name: tool_name.to_string(),
            arguments: arguments.clone(),
            respond_to: decision_tx,
        };

        if tx.send(BridgeEvent::ApprovalRequest(request)).is_err() {
            return false;
        }

        match decision_rx.recv() {
            Ok(ApprovalDecision::Allow) => true,
            Ok(ApprovalDecision::AlwaysAllow) => {
                if let Ok(mut allowed) = always_allowed.lock() {
                    allowed.insert(tool_name.to_string());
                }
                true
            }
            Ok(ApprovalDecision::Deny) | Err(_) => false,
        }
    })
}

pub fn spawn_stream_task(
    agent: Arc<Mutex<Agent>>,
    input: String,
    tx: mpsc::UnboundedSender<BridgeEvent>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let _ = tx.send(BridgeEvent::Started {
            input: input.clone(),
        });

        let result = async {
            let mut ag = agent.lock().await;
            let mut rx = ag.run_stream(&input).await;
            drop(ag);

            while let Some(event) = rx.recv().await {
                let _ = tx.send(BridgeEvent::Stream(event));
            }
            Ok::<(), String>(())
        }
        .await;

        match result {
            Ok(()) => {
                let _ = tx.send(BridgeEvent::WorkerFinished);
            }
            Err(err) => {
                let _ = tx.send(BridgeEvent::WorkerError(err));
            }
        }
    })
}
