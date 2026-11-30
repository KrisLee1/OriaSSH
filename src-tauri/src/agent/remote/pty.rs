//! Desktop and CLI controllers share terminal sessions. Each handoff creates a fresh input lease.
use super::*;
use crate::{app::terminal_api::TerminalWorker, model::timestamp, terminal, tunnel, workspace};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Submission {
    Line(String),
    Execute(String),
    #[serde(skip_deserializing)]
    Draft {
        id: String,
        command: String,
    },
    Key(String),
    #[serde(skip_deserializing)]
    Close,
}
impl Submission {
    pub(in crate::app::agent) fn capability(&self) -> Capability {
        match self {
            Self::Line(_) => Capability::TerminalSend,
            Self::Execute(_) | Self::Key(_) | Self::Draft { .. } | Self::Close => {
                Capability::TerminalExecute
            }
        }
    }

    pub(in crate::app::agent) fn bytes(&self) -> Result<Vec<u8>, String> {
        match self {
            Self::Close => Ok(vec![]),
            Self::Line(s) | Self::Execute(s) | Self::Draft { command: s, .. }
                if !s.trim().is_empty() && s.len() <= 4095 && oneshot::visible(s) =>
            {
                let mut bytes = s.as_bytes().to_vec();
                bytes.push(b'\r');
                Ok(bytes)
            }
            Self::Key(key) => Ok(match key.as_str() {
                "enter" => b"\r".as_slice(),
                "interrupt" => b"\x03",
                "escape" => b"\x1b",
                "up" => b"\x1b[A",
                "down" => b"\x1b[B",
                "tab" => b"\t",
                _ => return Err("invalid_key".into()),
            }
            .into()),
            _ => Err("invalid_input".into()),
        }
    }
}
pub(in crate::app::agent) fn owned(
    req: &Requests,
    c: &Config,
    hosts: &[Host],
    owner: &str,
    session: &str,
    live: bool,
) -> Result<(String, String), String> {
    let (id, e) = req.entries.iter().find(|(_, e)| e.owner == owner && matches!(&e.work, Work::Remote(j) if j.phase == "ready" && j.result["sessionId"] == session))
        .or_else(|| req.entries.iter().find(|(id,e)| e.owner == owner && (session.strip_prefix("terminal:") == Some(id.as_str()) || matches!(&e.work, Work::Done(v) if !live && v["result"]["sessionId"] == session))))
        .ok_or("unknown_session")?;
    let scope = match &e.work {
        Work::Remote(j) if j.phase == "ready" => Some(&j.scope),
        Work::Done(v)
            if !live
                && matches!(v["status"].as_str(), Some("completed" | "error"))
                && v["result"]["sessionId"] == session =>
        {
            e.completed_scope.as_ref()
        }
        _ => None,
    }
    .ok_or("session_unavailable")?;
    let host = match &scope.target {
        Target::Pty { host, .. }
        | Target::PtyAttach { host, .. }
        | Target::Service { host, .. } => host,
        _ => return Err("unknown_session".into()),
    };
    if !scope.valid(c, hosts, owner) {
        return Err("denied".into());
    }
    Ok((host.clone(), format!("agent:{id}")))
}

pub(in crate::app::agent) fn authentication_line(line: &str) -> bool {
    // Restrict implicit handoff to a directly invoked authentication program.
    if line.contains([';', '|', '&', '\n', '`', '$', '>', '<']) {
        return false;
    }
    let mut words = line.split_ascii_whitespace();
    let mut program = words.next();
    if matches!(program, Some("command" | "exec")) {
        program = words.next();
    }
    program.is_some_and(|p| {
        let name = p
            .strip_prefix("/usr/bin/")
            .or_else(|| p.strip_prefix("/bin/"))
            .unwrap_or(p);
        matches!(name, "sudo" | "su" | "doas" | "ssh" | "scp" | "sftp")
    })
}

// Called by the session worker, which serializes reading SSH output with this decision.
fn handoff_password(
    state: &AppState,
    app: &tauri::AppHandle,
    lease: &Lease,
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
    let cfg = state.config.lock().unwrap();
    if owned(
        &requests,
        &cfg,
        &state.configured_hosts(&cfg),
        &lease.owner,
        session,
        true,
    )
    .is_err()
        || state.terminals.pending_password(session).as_ref() != Some(&submission)
    {
        return;
    }
    let finish = terminal::InputFinish::Enter;
    let work = |submitted| Work::HumanInput {
        submitted,
        local: false,
        session: session.to_owned(),
        finish,
    };
    let in_flight = match requests.entries.get(&submission).map(|e| &e.work) {
        Some(Work::Remote(job)) if job.write_submitted() => true,
        Some(Work::Done(receipt)) if receipt["status"] == "completed" => false,
        _ => {
            state.terminals.watch_agent_line(session, None);
            return;
        }
    };
    // Use the original send receipt while the submitting CLI is waiting. A subsequent
    // password challenge (e.g. a retry) gets its own input turn in the same terminal.
    let id = if in_flight {
        submission
    } else {
        let Ok(id) = requests.insert(&lease.owner, work(false), false) else {
            return;
        };
        id
    };
    if state
        .terminals
        .start_requested_input(session, client, &id, finish)
        .is_err()
    {
        if !in_flight {
            requests.entries.remove(&id);
        }
        return;
    }
    if in_flight {
        let e = requests.entries.get_mut(&id).unwrap();
        e.work = work(true);
        e.when = Instant::now();
    }
    cancel_pending_keys(&mut requests, session);
    drop(cfg);
    drop(requests);
    workspace::publish_terminals(app, state.terminals.list());
    notify_request(app);
}

pub(super) async fn deliver(
    state: &Arc<AppState>,
    app: &tauri::AppHandle,
    lease: &Lease,
    session: &str,
    client: &str,
    input: &Submission,
) {
    if matches!(input, Submission::Close) {
        let result = async {
            let gate = state.terminals.input_gate(session)?;
            {
                let _authority = gate.lock().await;
                if !lease.valid(state) {
                    return Err("denied".into());
                }
                update(
                    state,
                    app,
                    lease,
                    "running",
                    json!({"sessionId":session}),
                    None,
                );
                state.terminals.cancel_agent(session, client)?;
            }
            crate::app::terminal_api::join_terminal_worker(state, session).await
        }
        .await;
        match result {
            Ok(()) => {
                close_inputs(state, session);
                workspace::publish_terminals(app, state.terminals.list());
                finish(state, app, lease, "completed", json!({"sessionId":session}));
            }
            Err(code) => finish(state, app, lease, "error", json!({"code":code})),
        }
        return;
    }
    if let Submission::Line(command) = input {
        let result = async {
            let gate = state.terminals.input_gate(session)?;
            let _guard = gate.lock().await;
            if !lease.valid(state) {
                return Err("denied".into());
            }
            state
                .terminals
                .stage_agent_command(session, client, command.clone())
        }
        .await;
        match result {
            Ok(draft) => {
                workspace::publish_terminals(app, state.terminals.list());
                finish(
                    state,
                    app,
                    lease,
                    "completed",
                    json!({"sessionId":session,"draftId":draft,"staged":true}),
                );
            }
            Err(code) => finish(state, app, lease, "error", json!({"code":code})),
        }
        return;
    }
    let auth = matches!(input, Submission::Execute(line) | Submission::Draft { command: line, .. } if authentication_line(line));
    let reset_watch = matches!(input, Submission::Execute(_) | Submission::Draft { .. })
        || matches!(input, Submission::Key(k) if k == "interrupt");
    let draft = match input {
        Submission::Draft { id, .. } => Some(id.clone()),
        _ => None,
    };
    let begin_send = {
        let state = state.clone();
        let lease = lease.clone();
        let session = session.to_owned();
        Arc::new(move || {
            let mut req = state.agent_requests.lock().unwrap();
            let c = state.config.lock().unwrap();
            if !lease.valid_config(&state, &c)
                || owned(
                    &req,
                    &c,
                    &state.configured_hosts(&c),
                    &lease.owner,
                    &session,
                    true,
                )
                .is_err()
            {
                return false;
            }
            let Some(Entry {
                work: Work::Remote(job),
                ..
            }) = req.entries.get_mut(&lease.id)
            else {
                return false;
            };
            if draft
                .as_ref()
                .is_some_and(|draft| !state.terminals.consume_agent_draft(&session, draft))
            {
                return false;
            }
            job.phase = "running";
            job.result = json!({"submitted":true});
            if reset_watch {
                state
                    .terminals
                    .watch_agent_line(&session, auth.then_some(lease.id.as_str()));
            }
            true
        })
    };
    let result = async {
        let ack = state
            .terminals
            .review_input(
                session,
                client,
                input.bytes().map_err(|_| "invalid_input")?,
                begin_send,
            )
            .map_err(|_| "session_unavailable")?;
        match ack.await {
            Ok(Some(true)) => Ok(()),
            Ok(None) => Err("session_unavailable"),
            Ok(Some(false)) => Err("remote_unknown"),
            Err(_) => Err("session_ended"),
        }
    }
    .await;
    if matches!(input, Submission::Draft { .. }) {
        workspace::publish_terminals(app, state.terminals.list());
    }
    if auth && result.is_ok() {
        // Wait for interactive authentication or a return to the smart shell. A raw
        // shell or long-running command still gets its ordinary submission receipt.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while state.terminals.watching_submission(session, &lease.id) {
            tokio::select! {
                _ = lease.cancel.cancelled() => return,
                _ = tokio::time::sleep_until(deadline) => break,
                _ = tokio::time::sleep(Duration::from_millis(100)) => {}
            }
        }
    }
    match result {
        Ok(()) => finish(
            state,
            app,
            lease,
            "completed",
            json!({"sessionId":session,"submitted":true}),
        ),
        Err("remote_unknown") => finish(
            state,
            app,
            lease,
            "unknown",
            json!({"remoteOutcome":"unknown"}),
        ),
        Err(code) => finish(state, app, lease, "error", json!({"code":code})),
    }
}

pub(super) async fn start(
    state: Arc<AppState>,
    app: tauri::AppHandle,
    lease: Lease,
    r: &Resolved,
    connection: tunnel::Connection,
) -> Result<(), String> {
    let _launch = state.workers.lock().await;
    state.allow_launch()?;
    let (name, preset) = {
        let c = state.config.lock().unwrap();
        if !lease.valid_config(&state, &c) {
            return Err("denied".into());
        }
        let preset = match &lease.scope.target {
            Target::Service {
                id,
                action,
                via: None,
                ..
            } => {
                let mut profile = c
                    .services
                    .iter()
                    .find(|s| s.id == *id && s.revision == r.revision)
                    .ok_or("scope_changed")?
                    .clone();
                if state.terminals.busy(id)
                    || state
                        .commands
                        .list()
                        .iter()
                        .any(|run| run.service_id == *id && run.active())
                {
                    return Err("resource_busy".into());
                }
                profile.prepare_managed_actions();
                let action = profile
                    .actions
                    .iter()
                    .find(|item| {
                        item.id == *action && item.mode == crate::commands::ExecutionMode::Terminal
                    })
                    .ok_or("scope_changed")?
                    .for_execution(profile.port)?;
                Some((profile, action))
            }
            _ => None,
        };
        (c.agent_access.agents[&lease.owner].name.clone(), preset)
    };
    let h = r.route.last().ok_or("route_unavailable")?;
    let id = format!("terminal:{}", lease.id);
    let client = format!("agent:{}", lease.id);
    let session = terminal::Session {
        input_finish: None,
        desktop_input_turn: None,
        history_reader: None,
        agent_draft: None,
        agent_name: Some(name.clone()),
        local: false,
        rule_id: None,
        id: id.clone(),
        request_id: lease.id.clone(),
        client_id: client.clone(),
        host_id: h.id.clone(),
        route_host_ids: r.route.iter().map(|h| h.id.clone()).collect(),
        login_id: Some(h.login_id()),
        service_revision: preset.as_ref().map(|(profile, _)| profile.revision.clone()),
        host_name: h.name.clone(),
        endpoint: format!("{}@{}:{}", h.user, h.address, h.port),
        service_id: preset.as_ref().map(|(profile, _)| profile.id.clone()),
        action_id: preset.as_ref().map(|(_, action)| action.id.clone()),
        label: preset.as_ref().map_or_else(
            || h.name.clone(),
            |(profile, action)| format!("{} · {}", profile.name, action.label),
        ),
        phase: "opening-pty".into(),
        revision: 1,
        started_at: timestamp(),
        finished_at: None,
        submitted: false,
        exit_code: None,
        exit_signal: None,
        error: None,
        fingerprint: None,
        verification_endpoint: None,
        cols: 80,
        rows: 24,
    };
    let mut workers = state.terminal_workers.lock().await;
    let (_, cancel, input) = state.terminals.register(session)?;
    let input = input.ok_or("session_exists")?;
    state
        .terminals
        .bind_agent_command_route(&id, lease.scope.route_identity.clone(), &lease.owner);
    let changed: terminal::Changed = {
        let state = state.clone();
        let app = app.clone();
        let lease = lease.clone();
        let id = id.clone();
        Arc::new(move || {
            let all = state.terminals.list();
            if all
                .iter()
                .any(|s| s.id == id && s.phase == "running" && s.agent_name.is_some())
            {
                update(&state, &app, &lease, "ready", json!({"sessionId":id}), None);
            }
            workspace::publish_terminals(&app, all);
        })
    };
    let valid = {
        let state = state.clone();
        let lease = lease.clone();
        Arc::new(move || lease.valid(&state))
    };
    let action = preset.map(|(_, action)| action);
    let req = terminal::ChannelRequest {
        desktop_editor: action.is_none(),
        command: action.as_ref().map(|a| a.command.clone()),
        timeout_secs: action
            .as_ref()
            .and_then(|a| (a.timeout_secs > 0).then_some(a.timeout_secs)),
        success_codes: action.map_or_else(|| vec![0], |a| a.success_codes),
        validate: valid,
        changed: changed.clone(),
    };
    let task_state = state.clone();
    let job = id.clone();
    let worker = TerminalWorker::spawn(async move {
        let state = task_state;
        let run = terminal::execute_connected(
            state.terminals.clone(),
            job.clone(),
            cancel,
            input,
            connection,
            req,
        );
        tokio::pin!(run);
        loop {
            tokio::select! {
                _=&mut run=>break,
                _=lease.cancel.cancelled(), if !lease.scope.link_transferred()=>{},
                _=tokio::time::sleep(Duration::from_millis(200))=>{},
            }
            if state.terminals.agent_client(&job).as_deref() != Some(&client) {
                run.await;
                break;
            }
            if !lease.valid(&state) && !lease.scope.link_transferred() {
                let session = state.terminals.list().into_iter().find(|s| s.id == job);
                if let Some(s) = session {
                    if s.client_id == client {
                        let _ = state.terminals.cancel(&job, &client);
                    } else {
                        let _ = state
                            .terminals
                            .adopt(&job, &s.client_id, || {
                                state.terminals.agent_client(&job).as_deref() == Some(&client)
                            })
                            .await;
                        close_inputs(&state, &job);
                        workspace::publish_terminals(&app, state.terminals.list());
                    }
                }
                run.await;
                break;
            }
            handoff_password(&state, &app, &lease, &job, &client);
        }
        if let Some(s) = state
            .terminals
            .list()
            .into_iter()
            .find(|s| s.id == job && s.agent_name.is_some())
        {
            finish(
                &state,
                &app,
                &lease,
                if s.phase == "exited" {
                    "completed"
                } else {
                    "error"
                },
                json!({"sessionId":job,"phase":s.phase,"exitCode":s.exit_code,"exitSignal":s.exit_signal,"code":s.error}),
            );
        }
        close_inputs(&state, &job);
        super::changed(&app);
    });
    workers.retain(|_, job| !job.join.is_finished());
    workers.insert(id, worker);
    changed();
    Ok(())
}

pub(in crate::app::agent) fn close_inputs(state: &AppState, session: &str) {
    let mut req = state.agent_requests.lock().unwrap();
    cancel_pending_keys(&mut req, session);
    crate::app::agent::local_terminal::cancel_pending(&mut req, session);
    for (id, e) in &mut req.entries {
        if matches!(&e.work, Work::HumanInput{session:s,..} if s == session) {
            state.terminals.clear_requested_input(session, id);
            e.cancel_human_input(id);
        }
    }
}

pub(in crate::app::agent) fn cancel_pending_keys(req: &mut Requests, session: &str) {
    for (id, e) in &mut req.entries {
        if matches!(&e.work, Work::Remote(j) if matches!(
            &j.scope.target, Target::PtyInput { session: s, input, .. }
                if s == session && !(matches!(input, Submission::Close) && j.phase == "running")
        )) {
            let result = match &e.work {
                Work::Remote(j) if j.write_submitted() => json!({"remoteOutcome":"unknown"}),
                _ => json!({"code":"session_unavailable"}),
            };
            e.finish(json!({"status":"cancelled","operationId":id,"result":result}));
        }
    }
}

fn active_client(state: &AppState, session: &str) -> Result<String, String> {
    state
        .terminals
        .agent_client(session)
        .ok_or("session_unavailable".into())
}

#[tauri::command]
pub async fn delegate_terminal(
    state: State<'_, Arc<AppState>>,
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    id: String,
    client_id: String,
    agent: String,
    at_prompt: bool,
) -> Result<(), String> {
    crate::app::command_api::local(&window)?;
    workspace::scope(&window)?.check(&id)?;
    if state
        .terminals
        .command_pane(&id)
        .is_some_and(|(pane, _)| pane.local)
    {
        return crate::app::agent::local_terminal::delegate_from_desktop(
            state.inner().clone(),
            app,
            id,
            client_id,
            agent,
            at_prompt,
        )
        .await;
    }
    let gate = state.terminals.input_gate(&id)?;
    let _guard = gate.lock().await;
    let (lease, client) = {
        let mut req = state.agent_requests.lock().unwrap();
        let cfg = state.config.lock().unwrap();
        let hosts = state.configured_hosts(&cfg);
        let session = state
            .terminals
            .list()
            .into_iter()
            .find(|s| {
                s.id == id
                    && !s.local
                    && s.client_id == client_id
                    && s.agent_name.is_none()
                    && s.phase == "running"
            })
            .ok_or("session_unavailable")?;
        let actor = cfg
            .agent_access
            .agents
            .get(&agent)
            .filter(|_| cfg.agent_access.enabled)
            .ok_or("denied")?;
        let h = hosts
            .iter()
            .find(|h| h.id == session.host_id && managed(&cfg, h))
            .ok_or("denied")?;
        if actor.host_visibility(h) == Mode::Deny {
            return Err("denied".into());
        }
        let target = Target::PtyAttach {
            host: h.id.clone(),
            login: session.login_id.clone(),
            session: id.clone(),
            label: session.label.clone(),
        };
        let r = target.resolve(&cfg, &hosts, &agent)?;
        let route = crate::service_control::identity(&r.route);
        let result = request_with_id(&mut req, &agent, &cfg, &hosts, target, None)?;
        let op = result["operationId"]
            .as_str()
            .ok_or("unknown_operation")?
            .to_owned();
        let client = format!("agent:{op}");
        if let Err(err) = state.terminals.delegate(
            &id,
            &route,
            &client_id,
            &client,
            &actor.name,
            &agent,
            at_prompt,
        ) {
            req.entries.remove(&op);
            return Err(err);
        }
        let entry = req.entries.get_mut(&op).unwrap();
        entry.waiting = false;
        let Work::Remote(job) = &mut entry.work else {
            unreachable!()
        };
        job.mark_delegated(&id);
        let lease = Lease {
            id: op,
            owner: agent,
            attempt_id: new_id(),
            scope: job.scope.clone(),
            cancel: job.cancel.clone(),
        };
        (lease, client)
    };
    workspace::publish_terminals(&app, state.terminals.list());
    changed(&app);
    watch_shared_session(state.inner().clone(), app, lease, id, client);
    Ok(())
}

pub(super) async fn attach(state: Arc<AppState>, app: tauri::AppHandle, lease: Lease, id: String) {
    let client = format!("agent:{}", lease.id);
    let result = async {
        let gate = state.terminals.input_gate(&id)?;
        let _guard = gate.lock().await;
        let cfg = state.config.lock().unwrap();
        if !lease.valid_config(&state, &cfg) {
            return Err("denied".to_owned());
        }
        let (session, _) = state
            .terminals
            .command_pane(&id)
            .ok_or("session_unavailable")?;
        if session.local || !session.active() || session.agent_name.is_some() {
            return Err("session_unavailable".into());
        }
        state.terminals.delegate(
            &id,
            &lease.scope.route_identity,
            &session.client_id,
            &client,
            &cfg.agent_access.agents[&lease.owner].name,
            &lease.owner,
            false,
        )
    }
    .await;
    if let Err(code) = result {
        finish(&state, &app, &lease, "error", json!({"code":code}));
        return;
    }
    update(
        &state,
        &app,
        &lease,
        "ready",
        json!({"sessionId":id,"delegated":true}),
        None,
    );
    workspace::publish_terminals(&app, state.terminals.list());
    watch_shared_session(state, app, lease, id, client);
}

fn watch_shared_session(
    state: Arc<AppState>,
    app: tauri::AppHandle,
    lease: Lease,
    id: String,
    client: String,
) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::select! {
                _ = lease.cancel.cancelled() => {},
                _ = tokio::time::sleep(Duration::from_millis(200)) => {},
            }
            if state.terminals.agent_client(&id).as_deref() != Some(&client) {
                break;
            }
            if !lease.valid(&state) || !state.terminals.agent_controls(&id, &client) {
                if let Some(session) = state.terminals.list().into_iter().find(|s| s.id == id) {
                    let _ = state
                        .terminals
                        .adopt(&id, &session.client_id, || {
                            state.terminals.agent_client(&id).as_deref() == Some(&client)
                        })
                        .await;
                }
                finish(&state, &app, &lease, "completed", json!({"sessionId":id}));
                close_inputs(&state, &id);
                workspace::publish_terminals(&app, state.terminals.list());
                break;
            }
            handoff_password(&state, &app, &lease, &id, &client);
        }
    });
}

#[tauri::command]
pub async fn take_over_agent_terminal(
    state: State<'_, Arc<AppState>>,
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    id: String,
    client_id: String,
) -> Result<(), String> {
    crate::app::command_api::local(&window)?;
    workspace::scope(&window)?.check(&id)?;
    uuid::Uuid::parse_str(&client_id).map_err(|_| "invalidSession")?;
    let current_client = active_client(&state, &id)?;
    let op = current_client
        .strip_prefix("agent:")
        .ok_or("invalidSession")?;
    state
        .terminals
        .adopt(&id, &client_id, || {
            state.terminals.agent_client(&id).as_deref() == Some(&current_client)
        })
        .await?;
    {
        let mut req = state.agent_requests.lock().unwrap();
        if let Some(e) = req.entries.get_mut(op) {
            e.finish(json!({"status":"taken_over","operationId":op,"result":{"sessionId":id}}));
        }
    }
    close_inputs(&state, &id);
    workspace::publish_terminals(&app, state.terminals.list());
    changed(&app);
    Ok(())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn agent_terminal_draft(
    state: State<'_, Arc<AppState>>,
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    id: String,
    client_id: String,
    draft: String,
    command: Option<String>,
    bracketed_paste: bool,
) -> Result<(), String> {
    crate::app::command_api::local(&window)?;
    workspace::scope(&window)?.check(&id)?;
    let gate = state.terminals.input_gate(&id)?;
    let _guard = gate.lock().await;
    state.terminals.desktop_agent_draft(
        &id,
        &client_id,
        &draft,
        command.as_deref(),
        bracketed_paste,
    )?;
    workspace::publish_terminals(&app, state.terminals.list());
    Ok(())
}

fn authorized_session(state: &AppState, id: &str, op: &str) -> bool {
    let req = state.agent_requests.lock().unwrap();
    let c = state.config.lock().unwrap();
    req.entries.get(op).is_some_and(|e| {
        let client = format!("agent:{op}");
        crate::app::agent::local_terminal::owned(&req, &c, &e.owner, id, true)
            .is_ok_and(|active| active == client)
            || owned(&req, &c, &state.configured_hosts(&c), &e.owner, id, true)
                .is_ok_and(|(_, active)| active == client)
    })
}

#[tauri::command]
pub async fn switch_agent_terminal_input(
    state: State<'_, Arc<AppState>>,
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    id: String,
    turn: String,
) -> Result<(), String> {
    crate::app::command_api::local(&window)?;
    workspace::scope(&window)?.check(&id)?;
    let current_client = active_client(&state, &id)?;
    let op = current_client
        .strip_prefix("agent:")
        .ok_or("invalidSession")?;
    state
        .terminals
        .cancel_desktop_input(&id, &turn, || authorized_session(&state, &id, op))
        .await?;
    if let Some(e) = state.agent_requests.lock().unwrap().entries.get_mut(&turn) {
        if matches!(&e.work, Work::HumanInput{session,..} if session == &id) {
            e.cancel_human_input(&turn);
        }
    }
    workspace::publish_terminals(&app, state.terminals.list());
    changed(&app);
    Ok(())
}

#[tauri::command]
pub async fn agent_terminal_desktop_input(
    state: State<'_, Arc<AppState>>,
    app: tauri::AppHandle,
    submit: Option<bool>,
    window: tauri::WebviewWindow,
    id: String,
    turn: String,
    bytes: Vec<u8>,
) -> Result<(), String> {
    crate::app::command_api::local(&window)?;
    workspace::scope(&window)?.check(&id)?;
    let current_client = active_client(&state, &id)?;
    let op = current_client
        .strip_prefix("agent:")
        .ok_or("invalidSession")?;
    if !authorized_session(&state, &id, op) {
        return Err("denied".into());
    }
    if !submit.unwrap_or(false) {
        return state.terminals.desktop_turn_input(&id, &turn, bytes);
    }
    let ack = state.terminals.submit_requested_input(&id, &turn, bytes)?;
    let delivered = matches!(ack.await, Ok(Some(true)));
    {
        let mut req = state.agent_requests.lock().unwrap();
        if state.terminals.clear_requested_input(&id, &turn) {
            if let Some(e) = req.entries.get_mut(&turn) {
                let mut result = json!({"sessionId":id});
                if let Work::HumanInput {
                    submitted: true,
                    local,
                    ..
                } = e.work
                {
                    result["submitted"] = json!(true);
                    if !delivered {
                        result[if local { "outcome" } else { "remoteOutcome" }] = json!("unknown");
                    }
                }
                e.finish(json!({"status":if delivered {"completed"} else {"unknown"},"operationId":turn,"result":result}));
            }
        }
    }
    workspace::publish_terminals(&app, state.terminals.list());
    changed(&app);
    if delivered {
        Ok(())
    } else {
        Err("inputFailed".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_arms_password_handoff_for_direct_authentication_commands() {
        for line in [
            "sudo ls -la -- /root",
            "command /usr/bin/sudo -v",
            "su -",
            "ssh user@test",
        ] {
            assert!(authentication_line(line), "{line}");
        }
        for line in [
            "echo 'Password:'",
            "cat sudo",
            "/tmp/sudo -v",
            "sudo true; printf 'Password:'",
            "sudo-helper",
        ] {
            assert!(!authentication_line(line), "{line}");
        }
    }
}

#[tauri::command]
pub fn share_local_terminal_history(
    state: State<Arc<AppState>>,
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    id: String,
    client_id: String,
    agent: Option<String>,
) -> Result<(), String> {
    crate::app::command_api::local(&window)?;
    workspace::scope(&window)?.check(&id)?;
    let cfg = state.config.lock().unwrap();
    if agent.as_ref().is_some_and(|id| {
        !cfg.agent_access.enabled
            || cfg
                .agent_access
                .agents
                .get(id)
                .is_none_or(|actor| actor.local_mode(Capability::TerminalRead) == Mode::Deny)
    }) {
        return Err("denied".into());
    }
    state
        .terminals
        .share_local_commands(&id, &client_id, agent)?;
    drop(cfg);
    workspace::publish_terminals(&app, state.terminals.list());
    Ok(())
}
