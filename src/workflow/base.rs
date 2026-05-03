use std::collections::HashMap;

use serde_json::Value;
use async_trait::async_trait;

#[async_trait]
pub trait WorkflowStep: Send + Sync {
    fn name(&self) -> &str;

    async fn execute(&self, context: &mut HashMap<String, Value>) -> crate::error::Result<()>;

    fn preview(&self, context: &HashMap<String, Value>) -> String {
        let _ = context;
        String::new()
    }
}

pub struct Workflow {
    steps: Vec<Box<dyn WorkflowStep>>,
    interactive: bool,
}

impl Workflow {
    pub fn new(interactive: bool) -> Self {
        Self {
            steps: Vec::new(),
            interactive,
        }
    }

    pub fn add_step(&mut self, step: Box<dyn WorkflowStep>) {
        self.steps.push(step);
    }

    pub async fn run(&self, initial_context: HashMap<String, Value>) -> crate::error::Result<HashMap<String, Value>> {
        let mut context = initial_context;

        for (i, step) in self.steps.iter().enumerate() {
            tracing::info!("Workflow step {}/{}: {}", i + 1, self.steps.len(), step.name());

            loop {
                step.execute(&mut context).await?;

                if !self.interactive {
                    break;
                }

                let preview = step.preview(&context);
                if !preview.is_empty() {
                    println!("\n{}", "=".repeat(50));
                    println!("{}", preview);
                    println!("{}", "=".repeat(50));
                }

                break;
            }
        }

        Ok(context)
    }
}
