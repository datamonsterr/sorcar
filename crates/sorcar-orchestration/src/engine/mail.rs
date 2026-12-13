//! `send`, `ask`, `reply`, `check` and `inbox` (ORCH-009/013/014/015/016/024).

use rusqlite::Connection;
use serde_json::json;
use sorcar_core::{DispatchId, RequestId, RunId};
use tokio::time::{Instant, timeout_at};

use crate::backend::{SoBackend, SoMessageKind, SoSession};
use crate::engine::state::{
    OnFailure, complete_dispatch, fail_dispatch, get_dispatch, insert_message, new_message,
};
use crate::engine::types::{
    AskInput, AskOutcome, CheckInput, CheckView, Delivery, InboxInput, ReplyInput, ReplyReceipt,
    SendInput, SendReceipt,
};
use crate::engine::workers::{params_hash, record, replay};
use crate::engine::{
    COORDINATOR, Orchestrator, dispatch_handle, non_blank_id, resolve_run, so_error, wait_bound,
};
use crate::error::{OrchError, Result, codes};
use crate::model::{Dispatch, DispatchStatus, Message, MessageType, Priority, Run};
use crate::store::OrchStore;

const OUTCOME_SUCCEEDED: &str = "succeeded";
const OUTCOME_FAILED: &str = "failed";

fn non_blank(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// The sender's dispatch: `--dispatch-id`, else a `dispatch:<id>` sender handle. Both given
/// and different is refused.
fn sender_dispatch(
    conn: &Connection,
    from: &str,
    dispatch_id: Option<&DispatchId>,
) -> Result<Option<Dispatch>> {
    let by_handle = dispatch_handle(from);
    let by_flag = non_blank_id(dispatch_id);
    if let (Some(h), Some(f)) = (by_handle.as_ref(), by_flag.as_ref())
        && h != f
    {
        return Err(OrchError::new(
            codes::CONFLICT,
            format!("Sender dispatch:{h} cannot report for dispatch {f}"),
        ));
    }
    match by_flag.or(by_handle) {
        Some(id) => Ok(Some(get_dispatch(conn, &id)?)),
        None => Ok(None),
    }
}

/// The run a message belongs to: `--run`, else the sender's dispatch's run, else the newest.
fn message_run(conn: &Connection, run: Option<&RunId>, dispatch: Option<&Dispatch>) -> Result<Run> {
    let run = match (non_blank_id(run), dispatch) {
        (Some(r), _) => resolve_run(conn, Some(&r))?,
        (None, Some(d)) => resolve_run(conn, Some(&d.run_id))?,
        (None, None) => resolve_run(conn, None)?,
    };
    if let Some(d) = dispatch
        && d.run_id != run.id
    {
        return Err(OrchError::invalid(format!(
            "Dispatch {} does not belong to run {}",
            d.id, run.id
        )));
    }
    Ok(run)
}

fn settled_outcome(status: DispatchStatus) -> &'static str {
    match status {
        DispatchStatus::Completed => OUTCOME_SUCCEEDED,
        _ => OUTCOME_FAILED,
    }
}

impl<B: SoBackend> Orchestrator<B> {
    /// Sends a message: to the coordinator inbox (default), or to worker runs
    /// (`dispatch:<id>` / `@all`) through SO `send_message` (ORCH-024).
    ///
    /// `worker_done` settles the sender's dispatch and task (ORCH-009); see
    /// `engine::state` for the failure policy. An identical replay is a no-op.
    #[expect(
        clippy::too_many_lines,
        reason = "QUAL-010: existing long function; split it when it next changes"
    )]
    pub async fn send(&self, input: SendInput) -> Result<SendReceipt> {
        let msg_type = match non_blank(input.msg_type.as_deref()) {
            Some(t) => MessageType::parse(&t)
                .ok_or_else(|| OrchError::invalid(format!("Invalid --type {t}")))?,
            None => MessageType::Status,
        };
        let priority = match non_blank(input.priority.as_deref()) {
            Some(p) => Some(
                Priority::parse(&p)
                    .ok_or_else(|| OrchError::invalid(format!("Invalid --priority {p}")))?,
            ),
            None => None,
        };
        let outcome = non_blank(input.outcome.as_deref());
        if msg_type == MessageType::WorkerDone {
            match outcome.as_deref() {
                Some(OUTCOME_SUCCEEDED | OUTCOME_FAILED) => {}
                Some(o) => {
                    return Err(OrchError::invalid(format!(
                        "Invalid --outcome {o}: expected succeeded or failed"
                    )));
                }
                None => {
                    return Err(OrchError::invalid(
                        "worker_done requires --outcome succeeded|failed",
                    ));
                }
            }
        }
        let subject = input.subject.clone().unwrap_or_default();
        let body = input.body.clone().unwrap_or_default();
        if subject.trim().is_empty() && body.trim().is_empty() {
            return Err(OrchError::invalid("--subject or --body is required"));
        }
        let request = match non_blank_id(input.request_id.as_ref()) {
            Some(id) => Some((id, params_hash(&input)?)),
            None => None,
        };
        let from = non_blank(input.from.as_deref()).unwrap_or_else(|| COORDINATOR.to_string());
        let to = non_blank(input.to.as_deref()).unwrap_or_else(|| COORDINATOR.to_string());
        let target = dispatch_handle(&to);
        if to == "@all" || target.is_some() {
            return self.send_to_workers(&input, &from, target, request).await;
        }

        let receipt = self
            .with_store(|conn| {
                if let Some((rid, hash)) = &request
                    && let Some(r) = replay::<SendReceipt>(conn, rid, "send", hash)?
                {
                    return Ok(r);
                }
                let dispatch = sender_dispatch(conn, &from, input.dispatch_id.as_ref())?;
                let run = message_run(conn, input.run.as_ref(), dispatch.as_ref())?;
                let task_id = non_blank_id(input.task_id.as_ref())
                    .or_else(|| dispatch.as_ref().map(|d| d.task_id.clone()));
                if msg_type == MessageType::WorkerDone {
                    let Some(mut d) = dispatch.clone() else {
                        return Err(OrchError::invalid(
                            "worker_done requires --dispatch-id or --from dispatch:<id>",
                        ));
                    };
                    if task_id.as_ref() != Some(&d.task_id) {
                        return Err(OrchError::new(
                            codes::CONFLICT,
                            format!(
                                "Dispatch {} does not belong to task {}",
                                d.id,
                                task_id.as_deref().unwrap_or("")
                            ),
                        ));
                    }
                    let outcome = outcome.as_deref().unwrap_or(OUTCOME_FAILED);
                    if !d.status.is_live() {
                        if settled_outcome(d.status) == outcome {
                            return Ok(SendReceipt {
                                duplicate: true,
                                ..SendReceipt::default()
                            });
                        }
                        return Err(OrchError::new(
                            codes::CONFLICT,
                            format!("Dispatch {} is already settled as {}", d.id, d.status),
                        ));
                    }
                    let result = if body.trim().is_empty() {
                        subject.clone()
                    } else {
                        body.clone()
                    };
                    if outcome == OUTCOME_SUCCEEDED {
                        complete_dispatch(conn, &mut d, Some(result))?;
                    } else {
                        fail_dispatch(conn, &mut d, Some(result), OnFailure::FailTask)?;
                    }
                }
                let mut msg = new_message(&run.id, &from, COORDINATOR, msg_type, &subject, &body);
                msg.priority = priority.unwrap_or(if msg_type == MessageType::Escalation {
                    Priority::High
                } else {
                    Priority::Normal
                });
                msg.task_id = task_id;
                msg.dispatch_id = dispatch.as_ref().map(|d| d.id.clone());
                msg.so_run_id = dispatch.as_ref().map(|d| d.so_run_id.clone());
                msg.payload = json!({
                    "outcome": outcome,
                    "filesModified": input.files_modified,
                    "reportPath": input.report_path,
                });
                let msg = insert_message(conn, msg)?;
                let receipt = SendReceipt {
                    message_id: Some(msg.id),
                    deliveries: Vec::new(),
                    duplicate: false,
                };
                if let Some((rid, hash)) = &request {
                    record(conn, rid, "send", hash, &receipt)?;
                }
                Ok(receipt)
            })
            .await?;
        if !receipt.duplicate && receipt.message_id.is_some() {
            self.wake_inbox();
        }
        Ok(receipt)
    }

    async fn send_to_workers(
        &self,
        input: &SendInput,
        from: &str,
        target: Option<DispatchId>,
        request: Option<(RequestId, String)>,
    ) -> Result<SendReceipt> {
        let (run, targets, replayed) = self
            .with_store(|conn| {
                if let Some((rid, hash)) = &request
                    && let Some(r) = replay::<SendReceipt>(conn, rid, "send", hash)?
                {
                    return Ok((None, Vec::new(), Some(r)));
                }
                let sender = dispatch_handle(from)
                    .map(|id| get_dispatch(conn, &id))
                    .transpose()?;
                let targets = if let Some(id) = &target {
                    vec![get_dispatch(conn, id)?]
                } else {
                    let run = message_run(conn, input.run.as_ref(), sender.as_ref())?;
                    let live: Vec<Dispatch> = OrchStore::new(conn)
                        .list_dispatches_for_run(&run.id)?
                        .into_iter()
                        .filter(|d| d.status.is_live())
                        .filter(|d| sender.as_ref().is_none_or(|s| s.id != d.id))
                        .collect();
                    return Ok((Some(run), live, None));
                };
                let run = message_run(conn, input.run.as_ref(), targets.first())?;
                Ok((Some(run), targets, None))
            })
            .await?;
        if let Some(r) = replayed {
            return Ok(r);
        }
        let Some(run) = run else {
            return Ok(SendReceipt::default());
        };
        let subject = input.subject.clone().unwrap_or_default();
        let body = input.body.clone().unwrap_or_default();
        let text = match (subject.trim().is_empty(), body.trim().is_empty()) {
            (false, false) => format!("{subject}\n\n{body}"),
            (true, _) => body.clone(),
            (false, true) => subject.clone(),
        };
        let mut deliveries = Vec::new();
        for d in &targets {
            let session = self
                .session_for(&d.run_id, d.so_session_id.as_ref())
                .await?;
            let out = session
                .send_message(&d.so_run_id, &text, SoMessageKind::Message)
                .await
                .map_err(so_error)?;
            deliveries.push(Delivery {
                dispatch_id: d.id.clone(),
                so_run_id: d.so_run_id.clone(),
                resumed: out.resumed,
            });
        }
        self.with_store(|conn| {
            let mut first = None;
            for d in &targets {
                let mut msg = new_message(
                    &run.id,
                    from,
                    &format!("dispatch:{}", d.id),
                    MessageType::Message,
                    &subject,
                    &body,
                );
                msg.task_id = Some(d.task_id.clone());
                msg.dispatch_id = Some(d.id.clone());
                msg.so_run_id = Some(d.so_run_id.clone());
                msg.read = true;
                let msg = insert_message(conn, msg)?;
                first.get_or_insert(msg.id);
            }
            let receipt = SendReceipt {
                message_id: first,
                deliveries,
                duplicate: false,
            };
            if let Some((rid, hash)) = &request {
                record(conn, rid, "send", hash, &receipt)?;
            }
            Ok(receipt)
        })
        .await
    }

    /// A worker asks the coordinator (CLI path; SO `ask_parent` arrives as an event). With
    /// `wait`, blocks until the reply or the timeout; on timeout fails with `timeout` and
    /// `data.messageId`, and the question stays pending (ORCH-013).
    pub async fn ask(&self, input: AskInput) -> Result<AskOutcome> {
        let bound = wait_bound(input.timeout_ms)?;
        if input.question.trim().is_empty() {
            return Err(OrchError::invalid("--question is required"));
        }
        let from = non_blank(input.from.as_deref()).unwrap_or_else(|| COORDINATOR.to_string());
        let question = self
            .with_store(|conn| {
                let dispatch = sender_dispatch(conn, &from, None)?;
                let run = message_run(conn, input.run.as_ref(), dispatch.as_ref())?;
                let mut msg = new_message(
                    &run.id,
                    &from,
                    COORDINATOR,
                    MessageType::Question,
                    "Question",
                    &input.question,
                );
                msg.task_id = dispatch.as_ref().map(|d| d.task_id.clone());
                msg.dispatch_id = dispatch.as_ref().map(|d| d.id.clone());
                msg.options = input.options.clone();
                msg.payload = json!({ "via": "cli" });
                insert_message(conn, msg)
            })
            .await?;
        self.wake_inbox();
        if !input.wait {
            return Ok(AskOutcome {
                message_id: question.id,
                answer: None,
            });
        }
        let deadline = Instant::now() + bound;
        loop {
            let notified = self.answers.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let answer = self
                .with_store(|conn| {
                    Ok(OrchStore::new(conn)
                        .list_thread_messages(&question.id)?
                        .into_iter()
                        .find(|m| m.msg_type == MessageType::Answer)
                        .map(|m| m.body))
                })
                .await?;
            if let Some(answer) = answer {
                return Ok(AskOutcome {
                    message_id: question.id,
                    answer: Some(answer),
                });
            }
            if timeout_at(deadline, notified).await.is_err() {
                return Err(OrchError::new(
                    codes::TIMEOUT,
                    format!(
                        "Timed out after {} ms waiting for a reply to {}; the question stays pending",
                        bound.as_millis(),
                        question.id
                    ),
                )
                .with_data(json!({ "messageId": question.id })));
            }
        }
    }

    /// Replies to a question (ORCH-014). The first reply to an SO question is SO
    /// `send_message(kind: answer)`; later replies go as `kind: message`. A CLI-asked question
    /// wakes the waiting `ask` with the body.
    pub async fn reply(&self, input: ReplyInput) -> Result<ReplyReceipt> {
        if input.body.trim().is_empty() {
            return Err(OrchError::invalid("--body is required"));
        }
        let (question, dispatch) = self
            .with_store(|conn| {
                let store = OrchStore::new(conn);
                let q = store.get_message(&input.id)?.ok_or_else(|| {
                    OrchError::not_found(format!("Message {} not found", input.id))
                })?;
                if q.msg_type != MessageType::Question {
                    return Err(OrchError::invalid(format!(
                        "Message {} is not a question",
                        q.id
                    )));
                }
                let d = match q.dispatch_id.as_ref() {
                    Some(id) => store.get_dispatch(id)?,
                    None => None,
                };
                Ok((q, d))
            })
            .await?;
        let first = !question.answered;
        let mut resumed = false;
        let target = match (&question.so_run_id, &dispatch) {
            (Some(run), d) => Some((
                run.clone(),
                d.as_ref().and_then(|d| d.so_session_id.clone()),
            )),
            (None, Some(d)) if !first => Some((d.so_run_id.clone(), d.so_session_id.clone())),
            (None, _) => None,
        };
        if let Some((so_run, so_session)) = target {
            let kind = if first && question.so_run_id.is_some() {
                SoMessageKind::Answer
            } else {
                SoMessageKind::Message
            };
            let session = self
                .session_for(&question.run_id, so_session.as_ref())
                .await?;
            resumed = session
                .send_message(&so_run, &input.body, kind)
                .await
                .map_err(so_error)?
                .resumed;
        }
        let answer = self
            .with_store(|conn| {
                let mut msg = new_message(
                    &question.run_id,
                    COORDINATOR,
                    &question.from,
                    if first {
                        MessageType::Answer
                    } else {
                        MessageType::Message
                    },
                    format!("Re: {}", question.subject),
                    &input.body,
                );
                msg.thread_id = Some(question.id.clone());
                msg.task_id.clone_from(&question.task_id);
                msg.dispatch_id.clone_from(&question.dispatch_id);
                msg.so_run_id.clone_from(&question.so_run_id);
                msg.read = true;
                let msg = insert_message(conn, msg)?;
                OrchStore::new(conn).mark_message_answered(&question.id)?;
                Ok(msg)
            })
            .await?;
        self.answers.notify_waiters();
        Ok(ReplyReceipt {
            message_id: answer.id,
            question_id: question.id,
            delivered_as: if first { "answer" } else { "message" }.to_string(),
            resumed,
        })
    }

    /// Returns unread coordinator mail oldest first and marks it read unless `peek`; with
    /// `wait`, returns as soon as mail arrives or the timeout passes (ORCH-016).
    pub async fn check(&self, input: CheckInput) -> Result<CheckView> {
        let bound = if input.wait {
            wait_bound(input.timeout_ms)?
        } else {
            std::time::Duration::ZERO
        };
        let types = input
            .types
            .iter()
            .map(|t| {
                MessageType::parse(t.trim())
                    .ok_or_else(|| OrchError::invalid(format!("Invalid --types entry {t}")))
            })
            .collect::<Result<Vec<_>>>()?;
        let deadline = Instant::now() + bound;
        loop {
            let notified = self.inbox.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let messages = self
                .with_store(|conn| {
                    let run = resolve_run(conn, input.run.as_ref())?;
                    let store = OrchStore::new(conn);
                    let mut msgs: Vec<Message> = store
                        .list_messages_for_run(&run.id, COORDINATOR, true)?
                        .into_iter()
                        .filter(|m| types.is_empty() || types.contains(&m.msg_type))
                        .collect();
                    if !input.peek {
                        for m in &mut msgs {
                            store.mark_message_read(&m.id)?;
                            m.read = true;
                        }
                    }
                    Ok(msgs)
                })
                .await?;
            if !messages.is_empty() || !input.wait {
                return Ok(check_view(messages));
            }
            if timeout_at(deadline, notified).await.is_err() {
                return Ok(check_view(Vec::new()));
            }
        }
    }

    /// Lists all coordinator mail of a run (read or not), oldest first, keeping the newest
    /// `limit`.
    pub async fn inbox(&self, input: InboxInput) -> Result<Vec<Message>> {
        self.with_store(|conn| {
            let run = resolve_run(conn, input.run.as_ref())?;
            let mut all =
                OrchStore::new(conn).list_messages_for_run(&run.id, COORDINATOR, false)?;
            if let Some(limit) = input.limit {
                let skip = all.len().saturating_sub(limit);
                all.drain(..skip);
            }
            Ok(all)
        })
        .await
    }
}

fn check_view(messages: Vec<Message>) -> CheckView {
    let text = if messages.is_empty() {
        "No messages.".to_string()
    } else {
        messages
            .iter()
            .map(|m| format!("{} [{}] from {}: {}", m.id, m.msg_type, m.from, m.subject))
            .collect::<Vec<_>>()
            .join("\n")
    };
    CheckView { messages, text }
}
