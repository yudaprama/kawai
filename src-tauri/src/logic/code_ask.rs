//! `code_ask` — the coder agent's interactive clarification tool.
//!
//! omp's `ask` tool lets the model pause a run and ask the user a question
//! (optionally with candidate answers). The tool's `call` blocks on a
//! one-shot channel; the frontend renders an ask card from the streamed
//! [`CodeRunEvent::Ask`] and answers through the `code_answer_ask` Tauri
//! command, which resolves the channel via the process-global [`AskBroker`].
//!
//! The broker is global (ask ids are random per call), matching the
//! process-global engine/cancel registries; the Coding surface is Tauri-only
//! and one run owns the composer at a time.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use kawai_tools::{AgentTool, ToolError};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::oneshot;
use tokio::sync::mpsc::UnboundedSender;

use super::code_run::CodeRunEvent;

/// How long an ask stays pending before the tool gives up and lets the model
/// continue without an answer (a wedged UI must not pin the run forever).
const ASK_TIMEOUT: Duration = Duration::from_secs(15 * 60);

static ASK_SEQ: AtomicU64 = AtomicU64::new(0);

fn new_ask_id() -> String {
    let n = ASK_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("ask-{nanos:x}-{n}")
}

/// Pending ask channels keyed by ask id.
#[derive(Default)]
pub struct AskBroker {
    pending: Mutex<HashMap<String, oneshot::Sender<String>>>,
}

impl AskBroker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a fresh ask and return the receiver the tool awaits.
    fn register(&self, id: &str) -> oneshot::Receiver<String> {
        let (tx, rx) = oneshot::channel();
        // A poisoned lock means a panic while holding the map; recovering the
        // inner map keeps the coding surface alive.
        let mut guard = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        guard.insert(id.to_owned(), tx);
        rx
    }

    /// Deliver the user's answer. `false` when no live ask matches (already
    /// answered, timed out, or the run was cancelled).
    pub fn answer(&self, id: &str, answer: String) -> bool {
        let mut guard = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        match guard.remove(id) {
            Some(tx) => tx.send(answer).is_ok(),
            None => false,
        }
    }

    /// Drop a pending ask without answering (timeout / cancelled run).
    fn remove(&self, id: &str) {
        let mut guard = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        guard.remove(id);
    }
}

static GLOBAL_BROKER: OnceLock<Arc<AskBroker>> = OnceLock::new();

/// The process-global broker the `code_answer_ask` command resolves through.
pub fn global_broker() -> Arc<AskBroker> {
    GLOBAL_BROKER
        .get_or_init(|| Arc::new(AskBroker::new()))
        .clone()
}

/// Arguments of the `code_ask` tool.
#[derive(Debug, Deserialize)]
pub struct CodeAskArgs {
    /// The question to show the user.
    pub question: String,
    /// Optional short candidate answers rendered as one-tap buttons.
    #[serde(default)]
    pub options: Vec<String>,
}

/// The blocking ask tool. One instance per coding run, fed by the run's event
/// channel so the question reaches the UI before the tool awaits.
pub struct CodeAskTool {
    events: UnboundedSender<CodeRunEvent>,
    broker: Arc<AskBroker>,
}

impl CodeAskTool {
    pub fn new(events: UnboundedSender<CodeRunEvent>) -> Self {
        Self { events, broker: global_broker() }
    }
}

impl AgentTool for CodeAskTool {
    const NAME: &'static str = "code_ask";
    type Args = CodeAskArgs;
    type Output = Value;
    type Error = ToolError;

    fn description(&self) -> String {
        "Ask the user a clarifying question and WAIT for their answer before continuing. \
         Use only when the task is genuinely ambiguous and guessing would waste edits — \
         e.g. two incompatible approaches, a missing value only the user knows, or a \
         destructive choice. Provide 2–4 short `options` when the answer is a choice; the \
         user can always type a custom answer. Do NOT use this for things you can determine \
         by reading the code or running a command, and do NOT ask more than one question per call."
            .to_owned()
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "question": { "type": "string", "description": "The single, specific question for the user." },
                "options": {
                    "type": "array",
                    "maxItems": 4,
                    "items": { "type": "string" },
                    "description": "Optional 2–4 short candidate answers shown as buttons."
                }
            },
            "required": ["question"]
        })
    }

    async fn call(&self, args: Self::Args) -> Result<Self::Output, Self::Error> {
        let question = args.question.trim().to_owned();
        if question.is_empty() {
            return Err(ToolError("code_ask requires a non-empty question".to_owned()));
        }
        let options: Vec<String> = args
            .options
            .into_iter()
            .map(|o| o.trim().to_owned())
            .filter(|o| !o.is_empty())
            .take(4)
            .collect();

        let ask_id = new_ask_id();
        let receiver = self.broker.register(&ask_id);
        let _ = self.events.send(CodeRunEvent::Ask {
            ask_id: ask_id.clone(),
            question: question.clone(),
            options: options.clone(),
        });

        let answer = match tokio::time::timeout(ASK_TIMEOUT, receiver).await {
            Ok(Ok(text)) => text.trim().to_owned(),
            Ok(Err(_)) => {
                self.broker.remove(&ask_id);
                return Err(ToolError(
                    "the ask was cancelled before the user answered".to_owned(),
                ));
            }
            Err(_) => {
                self.broker.remove(&ask_id);
                return Err(ToolError(
                    "no answer arrived within 15 minutes — continue with the safest assumption or stop and explain"
                        .to_owned(),
                ));
            }
        };

        if answer.is_empty() {
            return Err(ToolError("the user submitted an empty answer".to_owned()));
        }

        Ok(json!({
            "kind": "code_ask",
            "askId": ask_id,
            "question": question,
            "options": options,
            "answer": answer,
            "answered": true,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answer_delivers_to_the_waiting_receiver() {
        let broker = AskBroker::new();
        let mut rx = broker.register("ask-1");
        assert!(broker.answer("ask-1", "use vitest".to_owned()));
        assert_eq!(rx.try_recv().expect("answer delivered"), "use vitest");
        // The entry is consumed — a second answer matches nothing.
        assert!(!broker.answer("ask-1", "again".to_owned()));
    }

    #[test]
    fn unknown_ask_answers_false() {
        let broker = AskBroker::new();
        assert!(!broker.answer("missing", "x".to_owned()));
    }

    #[test]
    fn remove_drops_a_pending_ask() {
        let broker = AskBroker::new();
        let mut rx = broker.register("ask-2");
        broker.remove("ask-2");
        assert!(!broker.answer("ask-2", "late".to_owned()));
        // Sender removed; the receiver sees the closed channel.
        assert!(rx.try_recv().is_err());
    }
}
