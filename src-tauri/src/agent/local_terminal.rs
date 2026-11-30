//! Local PTYs use the desktop terminal manager and its per-session input guard.
use super::*;
use crate::{
    app::terminal_api::{join_terminal_worker, local_session, TerminalWorker},
    terminal::{self, HistoryQuery},
    workspace,
};
use remote::pty::Submission;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Target {
    Open,
    Attach {
        session: String,
        expected_client: String,
        label: String,
    },
    Read {
        session: String,
        client: String,
        label: String,
        after: u64,
    },
    History {
        session: String,
        client: String,
        label: String,
        tab: Option<u64>,
        after: u64,
        through: u64,
        query: String,
        limit: usize,
        list_only: bool,
        block: Option<String>,
    },
    Input {
        session: String,
        client: String,
        label: String,
        input: Submission,
    },
}

impl Target {
    pub(super) fn cap(&self) -> Capability {
        match self {
            Self::Open => Capability::TerminalOpen,
            Self::Attach { .. } => Capability::TerminalAttach,
            Self::Read { .. } | Self::History { .. } => Capability::TerminalRead,
            Self::Input {
                input: Submission::Close,
                ..
            } => Capability::TerminalClose,
            Self::Input { input, .. } => input.capability(),
        }
    }

    pub(super) fn related_cap(&self) -> Option<Capability> {
        matches!(
            self,
            Self::Input {
                input: Submission::Execute(_),
                ..
            }
        )
        .then_some(Capability::TerminalSend)
    }

    pub(super) fn detail(&self) -> Value {
        match self {
            Self::Open => json!({"name": "Local", "terminalAction": "open"}),
            Self::Attach { session, label, .. } => {
                json!({"name": label, "session": session, "terminalAction": "attach"})
            }
            Self::Read { session, label, .. } | Self::History { session, label, .. } => {
                json!({"name": label, "session": session, "terminalAction": "read"})
            }
            Self::Input {
                session,
                label,
                input,
                ..
            } => {
                let action = match input {
                    Submission::Line(_) => "stage",
                    Submission::Close => "close",
                    _ => "execute",
                };
                json!({"name": label, "session": session, "terminalAction": action, "input": input})
            }
        }
    }

    pub(super) fn validate(&self, state: &AppState, owner: &str) -> Result<(), String> {
        let requests = state.agent_requests.lock().unwrap();
        let config = state.config.lock().unwrap();
        self.validate_locked(state, &requests, &config, owner)
    }

    pub(super) fn validate_locked(
        &self,
        state: &AppState,
        requests: &Requests,
        config: &Config,
        owner: &str,
    ) -> Result<(), String> {
        let (session, client, live) = match self {
            Self::Open => return Ok(()),
            Self::Attach {
                session,
                expected_client,
                ..
            } => {
                let (pane, route) = state
                    .terminals
                    .command_pane(session)
                    .ok_or("session_unavailable")?;
                if !pane.local
                    || route != "local"
                    || pane.phase != "running"
                    || pane.client_id != *expected_client
                    || pane.agent_name.is_some()
                    || state.terminals.pane_location(session).is_none()
                {
                    return Err("session_unavailable".into());
                }
                return Ok(());
            }
            Self::Read {
                session, client, ..
            }
            | Self::History {
                session, client, ..
            } => (session, client, false),
            Self::Input {
                session,
                client,
                input,
                ..
            } => {
                input.bytes()?;
                state.terminals.agent_writer(session, client)?;
                (session, client, true)
            }
        };
        if owned(requests, config, owner, session, live)? != *client {
            return Err("denied".into());
        }
        let (pane, route) = state
            .terminals
            .command_pane(session)
            .ok_or("session_unavailable")?;
        if !pane.local
            || route != "local"
            || state.terminals.agent_client(session).as_ref() != Some(client)
        {
            return Err("session_unavailable".into());
        }
        Ok(())
    }

    pub(super) async fn execute(
        &self,
        state: Arc<AppState>,
        app: tauri::AppHandle,
        lease: local::Lease,
    ) -> Result<(&'static str, Value), String> {
        self.validate(&state, &lease.owner)?;
        if !lease.valid(&state) {
            return Err("denied".into());
        }
        match self {
            Self::Open => open(state, app, lease).await,
            Self::Attach {
                session,
                expected_client,
                ..
            } => {
                let gate = state.terminals.input_gate(session)?;
                let _guard = gate.lock().await;
                self.validate(&state, &lease.owner)?;
                if !lease.valid(&state) {
                    return Err("denied".into());
                }
                let name = owner_name(&state, &lease.owner)?;
                let client = format!("agent:{}", lease.id);
                state.terminals.delegate(
                    session,
                    "local",
                    expected_client,
                    &client,
                    &name,
                    &lease.owner,
                    false,
                )?;
                workspace::publish_terminals(&app, state.terminals.list());
                watch(state, app, lease, session.clone(), client);
                Ok(("ready", json!({"sessionId": session, "delegated": true})))
            }
            Self::Read {
                session,
                client,
                after,
                ..
            } => {
                let gate = state.terminals.input_gate(session)?;
                let _guard = gate.lock().await;
                self.validate(&state, &lease.owner)?;
                if !lease.valid(&state) {
                    return Err("denied".into());
                }
                Ok((
                    "completed",
                    state
                        .terminals
                        .replay_page(session, &lease.owner, Some(client), *after)?,
                ))
            }
            Self::History {
                session,
                tab,
                after,
                through,
                query,
                limit,
                list_only,
                block,
                ..
            } => {
                let gate = state.terminals.input_gate(session)?;
                let _guard = gate.lock().await;
                self.validate(&state, &lease.owner)?;
                if !lease.valid(&state) {
                    return Err("denied".into());
                }
                Ok((
                    "completed",
                    state.terminals.history_page(
                        session,
                        &lease.owner,
                        "local",
                        HistoryQuery {
                            tab: *tab,
                            after: *after,
                            through: *through,
                            text: query,
                            limit: *limit,
                            list_only: *list_only,
                            block: block.as_deref(),
                        },
                    )?,
                ))
            }
            Self::Input {
                session,
                client,
                input,
                ..
            } => deliver(self, state, app, lease, session, client, input).await,
        }
    }
}

fn owner_name(state: &AppState, owner: &str) -> Result<String, String> {
    state
        .config
        .lock()
        .unwrap()
        .agent_access
        .agents
        .get(owner)
        .map(|agent| agent.name.clone())
        .ok_or_else(|| "denied".into())
}

pub(super) fn owned(
    requests: &Requests,
    config: &Config,
    owner: &str,
    session: &str,
    live: bool,
) -> Result<String, String> {
    requests
        .entries
        .iter()
        .find_map(|(id, entry)| {
            if entry.owner != owner {
                return None;
            }
            let owns_session = match &entry.work {
                Work::Local(job) => {
                    job.phase == "ready"
                        && job.result["sessionId"] == session
                        && matches!(
                            &job.target,
                            local::Target::Terminal(Target::Open | Target::Attach { .. })
                        )
                        && job.valid(config, owner)
                }
                Work::Done(reply) if !live => {
                    reply["result"]["sessionId"] == session
                        && entry.completed_local.as_ref().is_some_and(|receipt| {
                            matches!(
                                receipt.cap,
                                Capability::TerminalOpen | Capability::TerminalAttach
                            ) && receipt.valid(config, owner)
                        })
                }
                _ => false,
            };
            owns_session.then(|| format!("agent:{id}"))
        })
        .ok_or_else(|| "session_unavailable".into())
}

pub(super) fn cancel_pending(requests: &mut Requests, session: &str) {
    for (id, entry) in &mut requests.entries {
        if matches!(&entry.work, Work::Local(job) if matches!(
            &job.target, local::Target::Terminal(Target::Input { session: target, input, .. })
                if target == session && !matches!(input, Submission::Close)
        )) {
            let submitted =
                matches!(&entry.work, Work::Local(job) if job.result["submitted"] == true);
            entry.finish(if submitted {
                json!({"status": "unknown", "operationId": id, "result": {"submitted":true,"outcome":"unknown"}})
            } else {
                json!({"status": "cancelled", "operationId": id})
            });
        }
    }
}

pub(super) async fn delegate_from_desktop(
    state: Arc<AppState>,
    app: tauri::AppHandle,
    session: String,
    client: String,
    owner: String,
    at_prompt: bool,
) -> Result<(), String> {
    let gate = state.terminals.input_gate(&session)?;
    let _guard = gate.lock().await;
    let (lease, agent_client) = {
        let mut requests = state.agent_requests.lock().unwrap();
        let config = state.config.lock().unwrap();
        let (pane, _) = state
            .terminals
            .command_pane(&session)
            .ok_or("session_unavailable")?;
        let target = local::Target::Terminal(Target::Attach {
            session: session.clone(),
            expected_client: client.clone(),
            label: pane.label,
        });
        let accepted = local::request(&state, &mut requests, &owner, &config, target)?;
        let operation = accepted["operationId"]
            .as_str()
            .ok_or("unknown_operation")?;
        let agent_client = format!("agent:{operation}");
        if let Err(code) = state.terminals.delegate(
            &session,
            "local",
            &client,
            &agent_client,
            &config.agent_access.agents[&owner].name,
            &owner,
            at_prompt,
        ) {
            requests.entries.remove(operation);
            return Err(code);
        }
        let entry = requests
            .entries
            .get_mut(operation)
            .ok_or("unknown_operation")?;
        let Work::Local(job) = &mut entry.work else {
            return Err("unknown_operation".into());
        };
        entry.waiting = false;
        job.phase = "ready";
        job.result = json!({"sessionId":session,"delegated":true});
        (job.lease(operation, &owner), agent_client)
    };
    workspace::publish_terminals(&app, state.terminals.list());
    changed(&app);
    watch(state, app, lease, session, agent_client);
    Ok(())
}

async fn open(
    state: Arc<AppState>,
    app: tauri::AppHandle,
    lease: local::Lease,
) -> Result<(&'static str, Value), String> {
    let id = format!("terminal:{}", lease.id);
    let client = format!("agent:{}", lease.id);
    let shell = terminal::local::shell();
    let cancel = {
        let _launch = state.workers.lock().await;
        state.allow_launch()?;
        let mut workers = state.terminal_workers.lock().await;
        if !lease.valid(&state) {
            return Err("denied".into());
        }
        let name = owner_name(&state, &lease.owner)?;
        let session = local_session(
            id.clone(),
            lease.id.clone(),
            client.clone(),
            Some(name),
            &shell,
            (80, 24),
        );
        let (_, cancel, input) = state.terminals.register(session)?;
        let input = input.ok_or("session_exists")?;
        state
            .terminals
            .bind_agent_command_route(&id, "local".into(), &lease.owner);
        let manager = state.terminals.clone();
        let changed: terminal::Changed = {
            let manager = manager.clone();
            let app = app.clone();
            Arc::new(move || workspace::publish_terminals(&app, manager.list()))
        };
        let worker = TerminalWorker::spawn(terminal::local::execute(
            manager,
            id.clone(),
            shell,
            cancel.clone(),
            input,
            changed,
        ));
        workers.retain(|_, job| !job.join.is_finished());
        workers.insert(id.clone(), worker);
        cancel
    };
    workspace::publish_terminals(&app, state.terminals.list());
    loop {
        if !lease.valid(&state) {
            cancel.cancel();
            return Err("denied".into());
        }
        let (session, _) = state
            .terminals
            .command_pane(&id)
            .ok_or("session_unavailable")?;
        if session.phase == "running" {
            watch(state, app, lease, id.clone(), client);
            return Ok(("ready", json!({"sessionId": id})));
        }
        if !session.active() {
            return Err(session
                .error
                .unwrap_or_else(|| "session_unavailable".into()));
        }
        tokio::select! {
            _ = lease.cancel.cancelled() => {
                cancel.cancel();
                return Err("cancelled".into());
            }
            _ = tokio::time::sleep(Duration::from_millis(20)) => {}
        }
    }
}

fn watch(
    state: Arc<AppState>,
    app: tauri::AppHandle,
    lease: local::Lease,
    session: String,
    client: String,
) {
    tauri::async_runtime::spawn(async move {
        let outcome = loop {
            tokio::select! {
                _ = lease.cancel.cancelled() => {},
                _ = tokio::time::sleep(Duration::from_millis(150)) => {}
            }
            let Some((pane, _)) = state.terminals.command_pane(&session) else {
                break (
                    "error",
                    json!({"sessionId": session,"code":"session_unavailable"}),
                );
            };
            if state.terminals.agent_client(&session).as_deref() != Some(&client) {
                break ("taken_over", json!({"sessionId": session}));
            }
            if !pane.active() {
                break (
                    if pane.phase == "exited" {
                        "completed"
                    } else {
                        "error"
                    },
                    json!({"sessionId":session,"phase":pane.phase,"exitCode":pane.exit_code,
                        "exitSignal":pane.exit_signal,"code":pane.error}),
                );
            }
            if !lease.valid(&state) {
                if pane.client_id == client {
                    let _ = state.terminals.cancel(&session, &client);
                } else {
                    let _ = state
                        .terminals
                        .adopt(&session, &pane.client_id, || {
                            state.terminals.agent_client(&session).as_deref() == Some(&client)
                        })
                        .await;
                }
                break ("denied", json!({"sessionId": session}));
            }
            handoff_password(&state, &app, &lease.owner, &session, &client);
        };
        {
            let mut requests = state.agent_requests.lock().unwrap();
            if let Some(entry) = requests.entries.get_mut(&lease.id) {
                if matches!(entry.work, Work::Local(_)) {
                    entry.finish(
                        json!({"status":outcome.0,"operationId":lease.id,"result":outcome.1}),
                    );
                }
            }
        }
        remote::pty::close_inputs(&state, &session);
        workspace::publish_terminals(&app, state.terminals.list());
        changed(&app);
    });
}

fn handoff_password(
    state: &AppState,
    app: &tauri::AppHandle,
    owner: &str,
    session: &str,
    client: &str,
) {
    let Some(submission) = state.terminals.pending_password(session) else {
        return;
    };
    let Ok(gate) = state.terminals.input_gate(session) else {
        return;
    };
    let Ok(_guard) = gate.try_lock_owned() else {
        return;
    };
    let mut requests = state.agent_requests.lock().unwrap();
    let config = state.config.lock().unwrap();
    if owned(&requests, &config, owner, session, true).as_deref() != Ok(client)
        || state.terminals.pending_password(session).as_ref() != Some(&submission)
    {
        return;
    }
    let submitted = match requests.entries.get(&submission).map(|entry| &entry.work) {
        Some(Work::Local(job)) if job.phase == "running" => true,
        Some(Work::Done(value)) if value["status"] == "completed" => false,
        _ => return,
    };
    let finish = terminal::InputFinish::Enter;
    let work = Work::HumanInput {
        submitted,
        local: true,
        session: session.to_owned(),
        finish,
    };
    let id = if submitted {
        submission
    } else {
        let Ok(id) = requests.insert(owner, work, false) else {
            return;
        };
        id
    };
    if state
        .terminals
        .start_requested_input(session, client, &id, finish)
        .is_err()
    {
        if !submitted {
            requests.entries.remove(&id);
        }
        return;
    }
    if submitted {
        let entry = requests.entries.get_mut(&id).unwrap();
        entry.work = Work::HumanInput {
            submitted,
            local: true,
            session: session.to_owned(),
            finish,
        };
        entry.when = Instant::now();
    }
    cancel_pending(&mut requests, session);
    drop(config);
    drop(requests);
    workspace::publish_terminals(app, state.terminals.list());
    notify_request(app);
}

async fn deliver(
    target: &Target,
    state: Arc<AppState>,
    app: tauri::AppHandle,
    lease: local::Lease,
    session: &str,
    client: &str,
    input: &Submission,
) -> Result<(&'static str, Value), String> {
    let gate = state.terminals.input_gate(session)?;
    if matches!(input, Submission::Close) {
        {
            let _guard = gate.lock().await;
            target.validate(&state, &lease.owner)?;
            if !lease.valid(&state) {
                return Err("denied".into());
            }
            state.terminals.cancel_agent(session, client)?;
        }
        join_terminal_worker(&state, session).await?;
        workspace::publish_terminals(&app, state.terminals.list());
        return Ok(("completed", json!({"sessionId":session})));
    }
    if let Submission::Line(command) = input {
        let _guard = gate.lock().await;
        target.validate(&state, &lease.owner)?;
        if !lease.valid(&state) {
            return Err("denied".into());
        }
        let draft = state
            .terminals
            .stage_agent_command(session, client, command.clone())?;
        workspace::publish_terminals(&app, state.terminals.list());
        return Ok((
            "completed",
            json!({"sessionId":session,"draftId":draft,"staged":true}),
        ));
    }
    let draft = match input {
        Submission::Draft { id, .. } => Some(id.clone()),
        _ => None,
    };
    let auth = matches!(input, Submission::Execute(line) | Submission::Draft { command: line, .. }
        if remote::pty::authentication_line(line));
    let reset_watch = matches!(input, Submission::Execute(_) | Submission::Draft { .. })
        || matches!(input, Submission::Key(key) if key == "interrupt");
    let authorize = {
        let state = state.clone();
        let lease = lease.clone();
        let target = target.clone();
        let session = session.to_owned();
        Arc::new(move || {
            if !lease.valid(&state) || target.validate(&state, &lease.owner).is_err() {
                return false;
            }
            if draft
                .as_ref()
                .is_some_and(|id| !state.terminals.consume_agent_draft(&session, id))
            {
                return false;
            }
            if reset_watch {
                state
                    .terminals
                    .watch_agent_line(&session, auth.then_some(lease.id.as_str()));
            }
            let mut requests = state.agent_requests.lock().unwrap();
            let Some(entry) = requests.entries.get_mut(&lease.id) else {
                return false;
            };
            let Work::Local(job) = &mut entry.work else {
                return false;
            };
            job.result = json!({"sessionId":session,"submitted":true});
            true
        })
    };
    let ack = state
        .terminals
        .review_input(session, client, input.bytes()?, authorize)?;
    match ack.await {
        Ok(Some(true)) => {}
        Ok(None) => return Err("session_unavailable".into()),
        Ok(Some(false)) => {
            return Ok((
                "unknown",
                json!({"sessionId":session,"submitted":true,"outcome":"unknown"}),
            ));
        }
        Err(_) => return Err("session_ended".into()),
    }
    if matches!(input, Submission::Draft { .. }) {
        workspace::publish_terminals(&app, state.terminals.list());
    }
    if auth {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while state.terminals.watching_submission(session, &lease.id) {
            tokio::select! {
                _ = lease.cancel.cancelled() => break,
                _ = tokio::time::sleep_until(deadline) => break,
                _ = tokio::time::sleep(Duration::from_millis(100)) => {}
            }
        }
    }
    Ok(("completed", json!({"sessionId":session,"submitted":true})))
}
