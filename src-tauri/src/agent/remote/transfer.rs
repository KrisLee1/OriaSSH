use super::*;
use crate::{
    app::file_api,
    files::{
        self,
        fs::{Fs, Remote},
    },
    tunnel::Connection,
};
use std::path::{Component, Path};

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Direction {
    Upload,
    Download,
}
impl Direction {
    pub(super) fn cap(self) -> Capability {
        match self {
            Self::Upload => Capability::Upload,
            Self::Download => Capability::Download,
        }
    }
}
pub(super) fn validate(direction: Direction, local: &str, remote: &str) -> Result<(), String> {
    let path = Path::new(local);
    if !path.is_absolute()
        || local.len() > 4096
        || !oneshot::visible(local)
        || path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
        || !valid_path(remote)
        || (direction == Direction::Download && remote == "/")
        || (direction == Direction::Upload && path.file_name().is_none())
    {
        return Err("invalid_transfer_path".into());
    }
    Ok(())
}

async fn entry(fs: Fs, session: Option<String>, path: &str) -> Result<files::Entry, String> {
    let meta = fs.meta(path).await?.ok_or("missing")?;
    if !matches!(meta.kind.as_str(), "file" | "directory") || fs.canonical(path).await? != path {
        return Err("transfer_path_changed".into());
    }
    Ok(files::Entry {
        fs,
        session,
        path: path.into(),
        meta,
        mutable: false,
    })
}

struct Endpoint {
    session: files::Session,
    fs: Fs,
}
impl Endpoint {
    async fn open(connection: Connection, route: &[Host], lease: &Lease) -> Result<Self, String> {
        let host = route.last().ok_or("route_unavailable")?;
        let sftp = Remote::open(
            connection,
            &lease.cancel,
            Duration::from_secs(host.connection.connect_timeout_secs),
            15,
        )
        .await?;
        let session = files::Session {
            id: format!("files:{}", new_id()),
            host_id: host.id.clone(),
            host_name: host.name.clone(),
            login_id: host.login_id(),
            user: host.user.clone(),
            route_key: Some(crate::service_control::identity(route)),
            phase: "connected".into(),
            fingerprint: None,
            endpoint: None,
            error: None,
            route: route.iter().map(|h| h.id.clone()).collect(),
        };
        Ok(Self {
            session,
            fs: Fs::Remote(Arc::new(sftp)),
        })
    }
    async fn entry(&self, path: &str) -> Result<files::Entry, String> {
        entry(self.fs.clone(), Some(self.session.id.clone()), path).await
    }
    fn register(self, manager: &files::Manager, token: &CancellationToken) -> String {
        let id = self.session.id.clone();
        manager
            .route_keys
            .lock()
            .unwrap()
            .insert(id.clone(), self.session.route_key.clone().unwrap());
        manager
            .session_cancels
            .lock()
            .unwrap()
            .insert(id.clone(), token.clone());
        manager.remotes.lock().unwrap().insert(id.clone(), self.fs);
        manager
            .sessions
            .lock()
            .unwrap()
            .insert(id.clone(), self.session);
        id
    }
}
pub(super) async fn start(
    state: &Arc<AppState>,
    app: &tauri::AppHandle,
    lease: &Lease,
    resolved: &Resolved,
    connection: Connection,
    source_conn: Option<Connection>,
) -> Result<(), String> {
    let endpoint = Endpoint::open(connection, &resolved.route, lease).await?;
    let mut endpoints = vec![];
    let (source, target) = match &lease.scope.target {
        Target::Transfer {
            direction,
            local,
            remote,
            ..
        } => {
            let local_path = Path::new(local);
            let selected = match direction {
                Direction::Upload => local_path.to_owned(),
                Direction::Download => {
                    let name = remote
                        .rsplit('/')
                        .next()
                        .filter(|name| files::fs::local_name_ok(name))
                        .ok_or("invalid_transfer_path")?;
                    local_path.join(name)
                }
            };
            // The workspace contains the Agent policy and local identity keys.
            let private = tokio::fs::canonicalize(state.path.parent().ok_or("invalid_workspace")?)
                .await
                .map_err(|_| "invalid_workspace")?;
            if selected.starts_with(&private) || private.starts_with(&selected) {
                return Err("protected_workspace".into());
            }
            let local = entry(Fs::Local, None, local).await?;
            let remote = endpoint.entry(remote).await?;
            match direction {
                Direction::Upload => (local, remote),
                Direction::Download => (remote, local),
            }
        }
        Target::Relay {
            source,
            destination,
            ..
        } => {
            let from = Endpoint::open(
                source_conn.ok_or("route_unavailable")?,
                &resolved.source_route,
                lease,
            )
            .await?;
            let src = from.entry(source).await?;
            endpoints.push(from);
            (src, endpoint.entry(destination).await?)
        }
        _ => return Err("invalid_operation".into()),
    };
    endpoints.push(endpoint);
    let _launch = state.workers.lock().await;
    state.allow_launch()?;
    let requests = state.agent_requests.lock().unwrap();
    let config = state.config.lock().unwrap();
    if !lease.valid_config(state, &config) {
        return Err("denied".into());
    }
    let agent_name = config.agent_access.agents[&lease.owner].name.clone();
    drop(config);
    let manager = &state.files;
    file_api::bind(state, app);
    let disconnected = CancellationToken::new();
    let sessions: Vec<_> = endpoints
        .into_iter()
        .map(|e| e.register(manager, &disconnected))
        .collect();
    let result = manager.submit_entries(lease.id.clone(), vec![source], target, Some(agent_name));
    drop(requests);
    if let Err(e) = result {
        for id in &sessions {
            close_session(state, id);
        }
        return Err(e);
    }
    let (state, app, lease) = (state.clone(), app.clone(), lease.clone());
    manager.track(tokio::spawn(monitor(
        state,
        app,
        lease,
        sessions,
        disconnected,
    )));
    Ok(())
}

async fn monitor(
    state: Arc<AppState>,
    app: tauri::AppHandle,
    lease: Lease,
    sessions: Vec<String>,
    disconnected: CancellationToken,
) {
    loop {
        let Some((phase, progress)) = state.files.transfer_progress(&lease.id) else {
            finish(
                &state,
                &app,
                &lease,
                "error",
                json!({"code":"transfer_removed"}),
            );
            break;
        };
        let status = match phase.as_str() {
            "completed" => Some("completed"),
            "cancelled" => Some("cancelled"),
            "failed" | "interrupted" | "partial" => Some("error"),
            _ => None,
        };
        if let Some(status) = status {
            finish(&state, &app, &lease, status, progress);
            break;
        }
        if disconnected.is_cancelled() || !lease.valid(&state) {
            if state
                .files
                .control(&lease.id, "cancel", None)
                .await
                .is_err_and(|e| e == "taskBusy")
            {
                // A desktop resume or conflict decision owns the control slot. Cancel the resulting worker.
                tokio::time::sleep(Duration::from_millis(30)).await;
                continue;
            }
            finish(&state, &app, &lease, "cancelled", progress);
            break;
        }
        let status = if matches!(phase.as_str(), "paused" | "conflict") {
            "waiting_for_transfer"
        } else {
            "running"
        };
        update(&state, &app, &lease, status, progress, None);
        tokio::select! {
            _=lease.cancel.cancelled()=>(),
            _=disconnected.cancelled()=>(),
            _=tokio::time::sleep(Duration::from_millis(400))=>()
        }
    }
    for id in &sessions {
        close_session(&state, id);
    }
}

fn close_session(state: &AppState, id: &str) {
    file_api::disconnect(state, id);
    state.files.sessions.lock().unwrap().remove(id);
    state.files.route_keys.lock().unwrap().remove(id);
    state.files.publish();
}
