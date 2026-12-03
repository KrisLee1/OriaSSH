//! Agent runtime requests bind one reviewed resource and route to one desktop-owned operation.
use super::*;
mod oneshot;
pub(super) mod open_service;
pub(crate) mod project;
pub(crate) mod pty;
pub(super) mod service_access;
mod transfer;
mod write;
use crate::{
    app::{service_api, LoginCredentials},
    model::{resolve_jumps, AuthMethod, FailureKind, ForwardKind, Rule},
    service_control::Operation,
};
pub(super) use oneshot::{command_line, valid_path, FileOp};
use tokio_util::sync::CancellationToken;
pub(super) use transfer::Direction;
pub(super) use write::write_target;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum TransferControl {
    Pause,
    Resume,
}

pub(super) async fn control_transfer(
    state: &AppState,
    app: &tauri::AppHandle,
    owner: &str,
    id: &str,
    action: TransferControl,
) -> Result<Value, String> {
    state.allow_launch()?;
    {
        let requests = state.agent_requests.lock().unwrap();
        let cfg = state.config.lock().unwrap();
        let hosts = state.configured_hosts(&cfg);
        let entry = requests
            .entries
            .get(id)
            .filter(|e| e.owner == owner)
            .ok_or("denied")?;
        let Work::Remote(job) = &entry.work else {
            return Err("transfer_not_active".into());
        };
        if !matches!(
            job.scope.target,
            Target::Transfer { .. } | Target::Relay { .. }
        ) || !job.scope.valid(&cfg, &hosts, owner)
            || job.cancel.is_cancelled()
        {
            return Err("denied".into());
        }
    }
    let control = state.files.reserve_control(id)?;
    let verb = match action {
        TransferControl::Pause => "pause",
        TransferControl::Resume => "resume",
    };
    control.apply(verb, None, None, true).await?;
    changed(app);
    let (phase, progress) = state
        .files
        .transfer_progress(id)
        .ok_or("transfer_not_active")?;
    Ok(json!({"status":"ok","operationId":id,"phase":phase,"result":progress}))
}

fn forward_capability(rule: &Rule) -> Capability {
    match rule.kind {
        ForwardKind::L => Capability::RunLocal,
        ForwardKind::R => Capability::RunRemote,
        ForwardKind::D => Capability::RunDynamic,
    }
}

fn external_listener(rule: &Rule) -> bool {
    rule.kind == ForwardKind::R
        || !rule
            .bind_address
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

pub(super) fn service_policy_revision(service: &crate::commands::Service) -> String {
    let actions: Vec<_> = service
        .actions
        .iter()
        .cloned()
        .map(|mut action| {
            action.label.clear();
            action
        })
        .collect();
    digest(&(
        &service.login_by_host,
        &service.host_ids,
        service.port,
        service.no_local_environment,
        service.execution_enabled,
        &service.control,
        actions,
    ))
}

// A connected service may run commands with its pinned account and forward with a different account.
fn service_login<'a>(
    service: &'a crate::commands::Service,
    host: &str,
    requested: Option<&'a String>,
    connecting: bool,
) -> Result<Option<&'a String>, String> {
    let pinned = service.login_by_host.get(host);
    if !connecting
        && pinned
            .zip(requested)
            .is_some_and(|(fixed, selected)| fixed != selected)
    {
        return Err("service_account_mismatch".into());
    }
    Ok(pinned.or(requested))
}

pub(super) fn service_action_revision(service_revision: &str, route: &str) -> String {
    digest(&(service_revision, route))
}

pub(super) fn resolved_route(
    agent: &Agent,
    hosts: &[Host],
    endpoint: &Host,
) -> Result<Vec<Host>, String> {
    let route = selected_login_route(agent, hosts, endpoint)?;
    agent.validate_route_accounts(&route)?;
    Ok(route)
}

pub(super) fn selected_login_route(
    agent: &Agent,
    hosts: &[Host],
    endpoint: &Host,
) -> Result<Vec<Host>, String> {
    let mut route = resolve_jumps(hosts, endpoint).map_err(|_| "route_unavailable")?;
    if agent.managed_policy() {
        for hop in &mut route {
            *hop = agent.resolve_transit(hop)?;
        }
    }
    route.push(endpoint.clone());
    if route.iter().any(|host| !host.diagnostics.is_empty()) {
        return Err("route_unavailable".into());
    }
    Ok(route)
}

pub(super) fn terminal_attach_capability(agent: &Agent) -> Capability {
    if agent.managed_policy() {
        Capability::TerminalAttach
    } else {
        Capability::TerminalSend
    }
}

fn approved_route(agent: &Agent, route: &[Host], cap: Capability) -> bool {
    route.last().is_some_and(|host| {
        if !agent.managed_policy() {
            return agent.capability_route_matches(&host.id, cap, route);
        }
        if agent
            .account_policies
            .get(&host.id)
            .and_then(|scope| scope.accounts.get(&host.login_id()))
            .and_then(|account| account.managed_route.as_ref())
            .is_some_and(|approved| approved == &crate::service_control::identity(route))
        {
            return true;
        }
        agent.account_grant(host).is_some_and(|grant| {
            grant
                .capability_routes
                .get(&cap)
                .unwrap_or(&grant.ssh_route)
                == &crate::service_control::identity(route)
        })
    })
}

pub(super) fn is_runtime(cap: Capability) -> bool {
    matches!(
        cap,
        Capability::Relay
            | Capability::Upload
            | Capability::Download
            | Capability::RunLocal
            | Capability::RunRemote
            | Capability::RunDynamic
            | Capability::FileDelete
            | Capability::Develop
            | Capability::TerminalRead
            | Capability::TerminalOpen
            | Capability::TerminalAttach
            | Capability::TerminalClose
            | Capability::TerminalSend
            | Capability::TerminalExecute
            | Capability::Query
            | Capability::Exec
            | Capability::ExecRisk
            | Capability::RunService
            | Capability::OpenService
            | Capability::OpenProxyBrowser
    )
}

#[derive(Clone, Serialize)]
pub(super) struct HistoryPage {
    pub session: String,
    pub client: Option<String>,
    pub tab: Option<u64>,
    pub after: u64,
    pub through: u64,
    pub query: String,
    pub limit: usize,
    pub list_only: bool,
    pub record: Option<String>,
}
#[derive(Clone, Serialize)]
pub(super) struct ProjectCommand {
    task: String,
    root: String,
}

#[derive(Clone, Serialize)]
pub(super) enum Target {
    DesktopCommand {
        host: String,
        block: Option<String>,
        history: Option<HistoryPage>,
        login: Option<String>,
    },
    Project {
        host: String,
        login: Option<String>,
        spec: project::Spec,
        workspace: bool,
    },
    Pty {
        host: String,
        login: Option<String>,
    },
    PtyAttach {
        host: String,
        login: Option<String>,
        session: String,
        label: String,
    },
    PtyRead {
        host: String,
        login: Option<String>,
        session: String,
        label: String,
        client: Option<String>,
        after: u64,
    },
    PtyInput {
        host: String,
        login: Option<String>,
        session: String,
        label: String,
        client: String,
        input: pty::Submission,
    },
    Exec {
        #[serde(skip_serializing_if = "Option::is_none")]
        project: Option<ProjectCommand>,
        host: String,
        argv: Vec<String>,
        login: Option<String>,
    },
    HostTest {
        host: String,
        login: Option<String>,
    },
    Write {
        host: String,
        login: Option<String>,
        path: String,
        upload: write::Upload,
    },
    File {
        host: String,
        login: Option<String>,
        path: String,
        kind: FileOp,
        offset: u64,
    },
    FileMutation {
        host: String,
        login: Option<String>,
        path: String,
        rename_to: Option<String>,
    },
    Relay {
        source_host: String,
        source_login: Option<String>,
        source: String,
        target_host: String,
        target_login: Option<String>,
        destination: String,
    },
    Transfer {
        host: String,
        login: Option<String>,
        direction: Direction,
        local: String,
        remote: String,
    },
    Forward {
        id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        login: Option<String>,
    },
    Service {
        #[serde(skip_serializing_if = "Option::is_none")]
        login: Option<String>,
        id: String,
        host: String,
        action: String,
        via: Option<String>,
    },
    DirectService {
        #[serde(skip_serializing_if = "Option::is_none")]
        login: Option<String>,
        id: String,
        host: String,
    },
    StartOpen {
        service: String,
        forward: String,
        login: Option<String>,
    },
    OpenService(open_service::Endpoint),
}

struct Resolved {
    automatic: bool,
    review: bool,
    routine_forwarding: bool,
    policy_key: Option<String>,
    decision: Option<Value>,
    cap: Capability,
    source_route: Vec<Host>,
    route: Vec<Host>,
    rule: Option<Rule>,
    revision: String,
    summary: Value,
    key: String,
}

impl Target {
    pub(super) fn project_scope(&self) -> Option<(&str, Option<&str>, &project::Spec)> {
        match self {
            Self::Project {
                host,
                login,
                spec,
                workspace: true,
            } => Some((host, login.as_deref(), spec)),
            _ => None,
        }
    }

    pub(super) fn account_for_host<'a>(
        &'a self,
        cfg: &'a Config,
        host_id: &str,
    ) -> Option<&'a str> {
        match self {
            Self::DesktopCommand { host, login, .. }
            | Self::Exec { host, login, .. }
            | Self::HostTest { host, login }
            | Self::PtyAttach { host, login, .. }
            | Self::PtyRead { host, login, .. }
            | Self::PtyInput { host, login, .. }
            | Self::Pty { host, login }
            | Self::File { host, login, .. }
            | Self::FileMutation { host, login, .. }
            | Self::Write { host, login, .. }
            | Self::Project { host, login, .. }
            | Self::Transfer { host, login, .. }
                if host == host_id =>
            {
                login.as_deref()
            }
            Self::Relay {
                source_host,
                source_login,
                ..
            } if source_host == host_id => source_login.as_deref(),
            Self::Relay {
                target_host,
                target_login,
                ..
            } if target_host == host_id => target_login.as_deref(),
            Self::Service {
                id, host, login, ..
            }
            | Self::DirectService { id, host, login }
                if host == host_id =>
            {
                cfg.services
                    .iter()
                    .find(|service| &service.id == id)?
                    .login_by_host
                    .get(host)
                    .or(login.as_ref())
                    .map(String::as_str)
            }
            Self::Forward { id, login }
            | Self::StartOpen {
                forward: id, login, ..
            } if cfg
                .rules
                .iter()
                .any(|r| &r.id == id && r.host_id == host_id) =>
            {
                login.as_deref()
            }
            Self::OpenService(endpoint) => endpoint.login.as_deref(),
            _ => None,
        }
    }

    pub(super) fn review_key(
        &self,
        cfg: &Config,
        hosts: &[Host],
        owner: &str,
    ) -> Result<String, String> {
        Ok(self.resolve(cfg, hosts, owner)?.key)
    }

    // Input to an existing session stays tied to its original lease. Opening a
    // workspace directory under a routine preset already reviews host and directory together.
    fn requested_hosts<'a>(&'a self, cfg: &'a Config, managed_policy: bool) -> Vec<&'a str> {
        match self {
            Self::PtyInput { .. } => vec![],
            Self::Project {
                workspace: true, ..
            } if !managed_policy => vec![],
            Self::DesktopCommand { host, .. }
            | Self::Exec { host, .. }
            | Self::HostTest { host, .. }
            | Self::PtyAttach { host, .. }
            | Self::PtyRead { host, .. }
            | Self::Pty { host, .. }
            | Self::File { host, .. }
            | Self::FileMutation { host, .. }
            | Self::Write { host, .. }
            | Self::Service { host, .. }
            | Self::DirectService { host, .. }
            | Self::Project { host, .. }
            | Self::Transfer { host, .. } => vec![host],
            Self::Relay {
                source_host,
                target_host,
                ..
            } => vec![source_host, target_host],
            Self::Forward { id, .. }
            | Self::StartOpen { forward: id, .. }
            | Self::OpenService(open_service::Endpoint { forward: id, .. }) => cfg
                .rules
                .iter()
                .find(|r| r.id == *id)
                .map(|r| r.host_id.as_str())
                .into_iter()
                .collect(),
        }
    }

    fn needs_review(
        &self,
        agent: &Agent,
        hosts: &[Host],
        route: &[Host],
        rule: Option<&Rule>,
    ) -> bool {
        let host = route.last().expect("resolved route has an endpoint");
        if agent.managed_policy() {
            return match self {
                Self::Write { upload, .. } => upload.conflict && !agent.full_ssh(host),
                Self::Forward { .. } => rule.is_some_and(|rule| {
                    !agent.full_ssh(host)
                        && external_listener(rule)
                        && !permissions::exposed_capability(rule).is_some_and(|cap| {
                            let route_id = crate::service_control::identity(route);
                            agent.ssh_mode_for(host, cap) == Mode::Allow
                                && agent
                                    .account_grant(host)
                                    .and_then(|g| g.reviewed_forwards.get(&rule.id))
                                    == Some(&digest(&(rule, route_id)))
                        })
                }),
                _ => false,
            };
        }
        match self {
            Self::Pty { .. } => agent.preset.is_none(),
            Self::PtyInput {
                input: pty::Submission::Close,
                ..
            }
            | Self::FileMutation {
                rename_to: Some(_), ..
            } => true,
            Self::Write { upload, .. } => {
                upload.conflict || (upload.expected.is_some() && !agent.routine_preset())
            }
            Self::Forward { .. } => rule.is_some_and(|rule| {
                if !external_listener(rule) {
                    return false;
                }
                let Some(host) = hosts.iter().find(|h| h.id == rule.host_id) else {
                    return true;
                };
                let reviewed = grant(agent, host).and_then(|g| g.reviewed_forwards.get(&rule.id));
                !permissions::exposed_capability(rule).is_some_and(|cap| {
                    agent.ssh_mode(host, cap) == Mode::Allow
                        && read_route(hosts, host)
                            .is_ok_and(|route| reviewed == Some(&digest(&(rule, route))))
                })
            }),
            _ => false,
        }
    }

    fn independent_request(&self, review: bool) -> bool {
        review
            || matches!(
                self,
                Self::Exec { .. }
                    | Self::HostTest { .. }
                    | Self::Write { .. }
                    | Self::FileMutation { .. }
                    | Self::Project { .. }
            )
    }

    fn write_conflict_key(&self, owner: &str, route: &str) -> Option<String> {
        match self {
            Self::Write { host, path, .. } => Some(digest(&(owner, host, path, route))),
            _ => None,
        }
    }

    fn file_root(
        agent: &Agent,
        hosts: &[Host],
        host: &str,
        login: Option<&str>,
        path: &str,
        cap: Capability,
        list: bool,
    ) -> Result<(String, bool), String> {
        let h = hosts.iter().find(|h| h.id == host).ok_or("denied")?;
        let h = agent.resolve_login(h, login)?;
        if agent.ssh_mode_for(&h, cap) == Mode::Deny {
            return Err("denied".into());
        }
        match oneshot::directory(agent, &h, hosts, path, cap == Capability::FileWrite) {
            Ok(root) => Ok((root.into(), true)),
            Err(error)
                if matches!(
                    error.as_str(),
                    "denied" | "read_scope_changed" | "write_scope_changed"
                ) && agent.preset.is_some()
                    && project::safe(path) =>
            {
                let root = if list {
                    path
                } else {
                    path.rsplit_once('/').map_or("", |(parent, _)| parent)
                };
                if !project::safe(root) {
                    return Err("denied".into());
                }
                Ok((root.into(), false))
            }
            Err(error) => Err(error),
        }
    }

    fn transfer_in_scope(
        agent: &Agent,
        host: &Host,
        hosts: &[Host],
        path: &str,
        write: bool,
    ) -> bool {
        let cap = if write {
            Capability::FileWrite
        } else {
            Capability::FileRead
        };
        agent.ssh_mode_for(host, cap) != Mode::Deny
            && project::safe(path)
            && oneshot::directory(agent, host, hosts, path, write).is_ok()
    }

    pub(super) fn route_matches(
        &self,
        cfg: &Config,
        hosts: &[Host],
        owner: &str,
        route: &str,
    ) -> bool {
        let matches_route = |c| {
            self.resolve(c, hosts, owner)
                .is_ok_and(|r| crate::service_control::identity(&r.route) == route)
        };
        if matches_route(cfg) {
            return true;
        }
        let Self::DesktopCommand { host, .. } = self else {
            return false;
        };
        let Some(h) = hosts.iter().find(|h| &h.id == host) else {
            return false;
        };
        let agent = &cfg.agent_access.agents[owner];
        if agent.preset.is_none()
            || agent.host_visibility(h) != Mode::Ask
            || grant(agent, h).is_some()
        {
            return false;
        }
        // Preview the same first-use scope as request() without disclosing the host or recording a grant.
        let mut preview = cfg.clone();
        let actor = preview.agent_access.agents.get_mut(owner).unwrap();
        actor.set_visibility(hosts, h, Mode::Ask);
        if actor.managed_policy()
            && actor
                .prepare_first_access(h, self.account_for_host(cfg, &h.id))
                .is_err()
        {
            return false;
        }
        matches_route(&preview)
    }
    fn resolve(&self, config: &Config, hosts: &[Host], owner: &str) -> Result<Resolved, String> {
        let agent = config
            .agent_access
            .agents
            .get(owner)
            .filter(|_| config.agent_access.enabled)
            .ok_or("denied")?;

        let mut source_route = Vec::new();
        let mut file_covered = true;
        let mut related_mode = Mode::Allow;
        let mut confirm_service = false;
        let mut fixed_mode = None;
        let mut workflow_rule = None;
        let (host_id, cap, revision, mut rule, mut detail, login) = match self {
            Self::Project {
                host,
                login,
                spec,
                workspace,
            } => {
                spec.validate_request(config, hosts, owner, host, login.as_deref(), *workspace)?;
                (
                    host,
                    Capability::Develop,
                    String::new(),
                    None,
                    json!({"project":spec,"name":spec.name,"workspace":workspace}),
                    login.as_ref(),
                )
            }
            Self::DesktopCommand {
                host,
                history,
                login,
                ..
            } => (
                host,
                Capability::TerminalRead,
                String::new(),
                None,
                json!({"desktopCommand":true, "history":history, "session":history.as_ref().map(|page| &page.session)}),
                login.as_ref(),
            ),
            Self::Pty { host, login } => (
                host,
                if agent.managed_policy() {
                    Capability::TerminalOpen
                } else {
                    Capability::TerminalSend
                },
                String::new(),
                None,
                json!({"name":"","terminalAction":"open"}),
                login.as_ref(),
            ),
            Self::PtyAttach {
                host,
                login,
                session,
                label,
            } => (
                host,
                terminal_attach_capability(agent),
                String::new(),
                None,
                json!({"name":label,"session":session,"terminalAction":"attach"}),
                login.as_ref(),
            ),
            Self::PtyRead {
                host,
                login,
                session,
                label,
                ..
            } => (
                host,
                Capability::TerminalRead,
                String::new(),
                None,
                json!({"name":label,"session":session,"terminalAction":"read"}),
                login.as_ref(),
            ),
            Self::PtyInput {
                host,
                session,
                label,
                input,
                login,
                ..
            } => {
                input.bytes()?;
                let cap = if agent.managed_policy() && matches!(input, pty::Submission::Close) {
                    Capability::TerminalClose
                } else {
                    input.capability()
                };
                (
                    host,
                    cap,
                    String::new(),
                    None,
                    json!({"name":label,"session":session,"input":input,"terminalAction":if matches!(input, pty::Submission::Close) {"close"} else if input.capability() == Capability::TerminalSend {"stage"} else {"execute"}}),
                    login.as_ref(),
                )
            }
            Self::Exec {
                host,
                argv,
                login,
                project,
            } => {
                let command = oneshot::command_line(argv)?;
                let query = oneshot::diagnostic_program(argv);
                if query.is_none() && agent.managed_policy() {
                    let profile = hosts
                        .iter()
                        .find(|h| h.id == *host && managed(config, h))
                        .ok_or("denied")?;
                    let endpoint = agent.resolve_login(profile, login.as_deref())?;
                    fixed_mode = agent.fixed_command(&endpoint, argv);
                }
                let command = if let Some(program) = query {
                    let mut args = argv.clone();
                    args[0] = program.to_owned();
                    oneshot::command_line(&args)?
                } else {
                    command
                };
                let mut detail = json!({"command": command, "argv": argv, "name": ""});
                if let Some(project) = project {
                    let root = crate::commands::quote_shell_word(&project.root);
                    detail["cwd"] = json!(project.root);
                    detail["command"] = json!(format!(
                        "cd -P {root} && [ \"$(pwd -P)\" = {root} ] && {command}"
                    ));
                }
                (
                    host,
                    if query.is_some() {
                        Capability::Query
                    } else if fixed_mode.is_some() {
                        Capability::Exec
                    } else {
                        Capability::ExecRisk
                    },
                    String::new(),
                    None,
                    detail,
                    login.as_ref(),
                )
            }
            Self::File {
                host,
                login,
                path,
                kind,
                offset,
            } => {
                let (root, covered) = Self::file_root(
                    agent,
                    hosts,
                    host,
                    login.as_deref(),
                    path,
                    Capability::FileRead,
                    *kind == FileOp::List,
                )?;
                file_covered = covered;
                if *offset > i64::MAX as u64 || (*kind == FileOp::List && *offset > 1_000_000) {
                    return Err("invalid_offset".into());
                }
                (
                    host,
                    Capability::FileRead,
                    root.to_owned(),
                    None,
                    json!({"root":root,"path":path,"kindOfFileOp":kind,"offset":offset,"name":""}),
                    login.as_ref(),
                )
            }
            Self::HostTest { host, login } => (
                host,
                Capability::Query,
                String::new(),
                None,
                json!({"name":"","hostTest":true}),
                login.as_ref(),
            ),
            Self::FileMutation {
                host,
                login,
                path,
                rename_to,
            } => {
                let (root, covered) = Self::file_root(
                    agent,
                    hosts,
                    host,
                    login.as_deref(),
                    path,
                    Capability::FileWrite,
                    false,
                )?;
                if root == *path || !oneshot::valid_path(path) {
                    return Err("invalid_write_target".into());
                }
                if let Some(name) = rename_to {
                    if !oneshot::valid_component(name) || path.rsplit('/').next() == Some(name) {
                        return Err("invalid_path".into());
                    }
                }
                file_covered = covered;
                (
                    host,
                    Capability::FileWrite,
                    root.to_owned(),
                    None,
                    json!({"root":root,"path":path,"renameTo":rename_to,"fileMutation":if rename_to.is_some() {"rename"} else {"mkdir"},"name":""}),
                    login.as_ref(),
                )
            }
            Self::Write {
                host,
                login,
                path,
                upload,
            } => {
                let (root, covered) = Self::file_root(
                    agent,
                    hosts,
                    host,
                    login.as_deref(),
                    path,
                    Capability::FileWrite,
                    false,
                )?;
                file_covered = covered;
                if root == *path {
                    return Err("invalid_write_target".into());
                }
                (
                    host,
                    Capability::FileWrite,
                    root.to_owned(),
                    None,
                    json!({"root":root,"path":path,"size":upload.size,"sha256":upload.hash,"expected":upload.expected,"conflict":upload.conflict,"name":""}),
                    login.as_ref(),
                )
            }
            Self::Relay {
                source_host,
                source_login,
                source,
                target_host,
                target_login,
                destination,
            } => {
                if source_host == target_host
                    || source == "/"
                    || !valid_path(source)
                    || !valid_path(destination)
                {
                    return Err("invalid_transfer_path".into());
                }
                let h = hosts
                    .iter()
                    .find(|h| h.id == *source_host && managed(config, h))
                    .ok_or("denied")?;
                let h = agent.resolve_login(h, source_login.as_deref())?;
                let (source_cap, target_cap) = if agent.managed_policy() {
                    (Capability::Download, Capability::Upload)
                } else {
                    (Capability::Relay, Capability::Relay)
                };
                related_mode = agent.ssh_mode_for(&h, source_cap);
                if agent.managed_policy() {
                    related_mode = related_mode.min(agent.ssh_mode_for(&h, Capability::FileRead));
                }
                if related_mode == Mode::Deny {
                    return Err("denied".into());
                }
                if !agent.may_run_automatically(&h, source_cap)
                    || !Self::transfer_in_scope(agent, &h, hosts, source, false)
                {
                    related_mode = Mode::Ask;
                }
                source_route = resolved_route(agent, hosts, &h)?;
                if agent.preset.is_some() && !approved_route(agent, &source_route, source_cap) {
                    related_mode = Mode::Ask;
                }
                let path: Vec<_> = source_route
                    .iter()
                    .map(|h| json!({"name":h.name,"user":h.user,"address":h.address,"port":h.port}))
                    .collect();
                (
                    target_host,
                    target_cap,
                    String::new(),
                    None,
                    json!({"sourceRoute":path,"source":source,"destination":destination}),
                    target_login.as_ref(),
                )
            }
            Self::Transfer {
                host,
                login,
                direction,
                local,
                remote,
            } => {
                transfer::validate(*direction, local, remote)?;
                (
                    host,
                    direction.cap(),
                    String::new(),
                    None,
                    json!({"local":local,"remote":remote}),
                    login.as_ref(),
                )
            }
            Self::Forward { id, login } => {
                let r = config
                    .rules
                    .iter()
                    .find(|r| r.id == *id && r.no_remote_command)
                    .ok_or("denied")?;
                let cap = forward_capability(r);
                (
                    &r.host_id,
                    cap,
                    digest(r),
                    Some(r.clone()),
                    json!({"name":r.name,"kind":r.kind,"bindAddress":r.bind_address,"bindPort":r.bind_port,"targetHost":r.target_host,"targetPort":r.target_port}),
                    login.as_ref(),
                )
            }
            Self::Service {
                id,
                host,
                action,
                via,
                login,
            } => {
                let s = config
                    .services
                    .iter()
                    .find(|s| {
                        s.id == *id && s.execution_enabled && s.owner_host() == Some(host.as_str())
                    })
                    .ok_or("denied")?;
                let mut command = None;
                let mut workflow = None;
                let mut terminal = false;
                let label = if let Some(rule_id) = via {
                    let r = config
                        .rules
                        .iter()
                        .find(|rule| {
                            rule.id == *rule_id
                                && rule.host_id == *host
                                && rule.no_remote_command
                                && s.rule_ids.contains(rule_id)
                        })
                        .ok_or("denied")?;
                    let profile = hosts
                        .iter()
                        .find(|candidate| candidate.id == *host)
                        .ok_or("denied")?;
                    if s.control.start_action_id.is_none()
                        || s.control
                            .status_probe
                            .as_ref()
                            .is_some_and(|probe| probe.mode == "output")
                    {
                        return Err("service_workflow_unconfigured".into());
                    }
                    let endpoint = agent.resolve_login(profile, login.as_deref())?;
                    related_mode = agent.ssh_mode_for(&endpoint, forward_capability(r));
                    source_route = resolved_route(agent, hosts, &endpoint)?;
                    workflow_rule = Some(r);
                    confirm_service = true;
                    workflow = Some(r);
                    "$connect"
                } else {
                    match action.as_str() {
                        "$status" if s.control.status_probe.is_some() => "$status",
                        "$health" if s.control.health_probe.is_some() => "$health",
                        _ => {
                            let a = s.actions.iter().find(|a| a.id == *action).ok_or("denied")?;
                            terminal = a.mode == crate::commands::ExecutionMode::Terminal;
                            confirm_service = a.confirm || terminal;
                            if confirm_service {
                                let mut service = s.clone();
                                service.prepare_managed_actions();
                                let effective = service
                                    .actions
                                    .iter()
                                    .find(|a| a.id == *action)
                                    .ok_or("denied")?;
                                command = Some(effective.for_execution(service.port)?.command);
                            }
                            &a.label
                        }
                    }
                };
                let mut detail = json!({"name":s.name,"serviceId":id,"action":action,"label":label,"revision":s.revision,
                    "approvalRevision":service_policy_revision(s),"terminal":terminal});
                if let Some(command) = command {
                    detail["command"] = json!(command);
                }
                if let Some(rule) = workflow {
                    let mut service = s.clone();
                    service.prepare_managed_actions();
                    let start = service
                        .actions
                        .iter()
                        .find(|action| Some(&action.id) == s.control.start_action_id.as_ref())
                        .ok_or("service_workflow_unconfigured")?
                        .for_execution(s.port)?;
                    let status = service
                        .control
                        .status_probe
                        .as_ref()
                        .and_then(|probe| service.actions.iter().find(|a| a.id == probe.action_id))
                        .map(|a| a.for_execution(s.port))
                        .transpose()?;
                    detail["command"] = json!(start.command);
                    detail["workflow"] = json!({
                        "forwardId":rule.id,"kind":rule.kind,"bindAddress":rule.bind_address,"bindPort":rule.bind_port,
                        "targetHost":rule.target_host,"targetPort":rule.target_port,"status":status.map(|a| a.command),
                        "health":s.control.health_probe.as_ref().map(|probe| &probe.command),"route":source_route.iter().map(|h| json!({"name":h.name,"address":h.address,"port":h.port,"user":h.user,"loginId":h.login_id()})).collect::<Vec<_>>()
                    });
                }
                let revision =
                    workflow.map_or_else(|| s.revision.clone(), |rule| digest(&(s, rule)));
                (
                    host,
                    Capability::RunService,
                    revision,
                    None,
                    detail,
                    service_login(s, host, login.as_ref(), via.is_some())?,
                )
            }
            Self::DirectService { id, host, login } => {
                let service = config
                    .services
                    .iter()
                    .find(|s| s.id == *id && s.owner_host() == Some(host.as_str()))
                    .ok_or("denied")?;
                let profile = hosts.iter().find(|h| h.id == *host).ok_or("denied")?;
                let protocol = crate::service::direct_protocol(service, &config.rules, host)
                    .ok_or("service_protocol_required")?;
                let url = crate::service::host_service_url(profile, service.port, protocol)?;
                (
                    host,
                    Capability::OpenService,
                    service.revision.clone(),
                    None,
                    json!({"name":service.name,"serviceId":id,"serviceUrl":url,"protocol":protocol}),
                    service_login(service, host, login.as_ref(), false)?,
                )
            }
            Self::StartOpen {
                service,
                forward,
                login,
            } => {
                let (rule, profile, protocol) =
                    open_service::start_resources(config, hosts, service, forward)?;
                (
                    &rule.host_id,
                    Capability::OpenService,
                    digest(&(rule, profile, protocol)),
                    Some(rule.clone()),
                    json!({"name":profile.name, "serviceId":service, "forwardId":forward, "forwardName":rule.name,
                        "startForward":true,"kind":rule.kind,"bindAddress":rule.bind_address,
                        "bindPort":rule.bind_port,"targetHost":rule.target_host,"targetPort":rule.target_port,
                        "protocol":protocol,"client":protocol.agent_client()}),
                    login.as_ref(),
                )
            }
            Self::OpenService(endpoint) => {
                let rule = config
                    .rules
                    .iter()
                    .find(|r| r.id == endpoint.forward)
                    .ok_or("denied")?;
                let profile = endpoint
                    .service
                    .as_ref()
                    .map(|id| config.services.iter().find(|s| &s.id == id).ok_or("denied"))
                    .transpose()?;
                let name = profile.map_or(&rule.name, |s| &s.name);
                (
                    &rule.host_id,
                    endpoint.capability(),
                    digest(&(rule, profile)),
                    Some(rule.clone()),
                    endpoint.detail(name),
                    endpoint.login.as_ref(),
                )
            }
        };
        let h = hosts
            .iter()
            .find(|h| h.id == *host_id && managed(config, h))
            .ok_or("denied")?;
        let source_host = h;
        let existing_session = matches!(
            self,
            Self::PtyAttach { .. }
                | Self::PtyRead { .. }
                | Self::PtyInput { .. }
                | Self::DesktopCommand {
                    history: Some(_),
                    ..
                }
        );
        let primary = (agent.managed_policy() && existing_session && login.is_none())
            .then(|| crate::model::primary_login_id(host_id));
        let h = agent.resolve_login(h, login.map(String::as_str).or(primary.as_deref()))?;
        let route = resolved_route(agent, hosts, &h)?;
        let managed_policy = agent.managed_policy();
        let mut mode = if !managed_policy
            && matches!(
                self,
                Self::Project {
                    workspace: true,
                    ..
                }
            ) {
            agent.workspace_request_mode(source_host, cap)
        } else {
            agent.ssh_mode_for(&h, cap)
        };
        if matches!(self, Self::StartOpen { .. }) {
            related_mode = agent.ssh_mode_for(&h, Capability::RunLocal);
        }
        if let Some(fixed) = fixed_mode {
            mode = mode.min(fixed);
        }
        let submits_new_line = matches!(
            self,
            Self::PtyInput {
                input: pty::Submission::Execute(_),
                ..
            }
        );
        if submits_new_line {
            related_mode = related_mode.min(agent.ssh_mode_for(&h, Capability::TerminalSend));
        }
        let mut exact_service_scope = false;
        if managed_policy {
            if let Self::Service { id, action, .. } = self {
                let route_key = crate::service_control::identity(&route);
                let revision = service_action_revision(
                    detail["approvalRevision"].as_str().unwrap_or_default(),
                    &route_key,
                );
                if let Some(action_mode) = agent.service_action_mode(&h, id, action, &revision) {
                    mode = action_mode;
                    exact_service_scope = action_mode == Mode::Allow;
                } else if !agent.full_ssh(&h) && mode == Mode::Allow {
                    mode = Mode::Ask;
                }
                detail["approvalRevision"] = json!(revision);
                if detail["terminal"] == true {
                    related_mode =
                        related_mode.min(agent.ssh_mode_for(&h, Capability::TerminalOpen));
                }
                if let Some(forward) = workflow_rule {
                    if let Some(endpoint) = source_route.last() {
                        if !approved_route(agent, &source_route, forward_capability(forward))
                            || external_listener(forward) && !agent.full_ssh(endpoint)
                        {
                            related_mode = related_mode.min(Mode::Ask);
                        }
                    }
                }
                if agent.full_ssh(&h) {
                    confirm_service = false;
                }
            }
            if let Self::Project { spec, .. } = self {
                if spec.read {
                    related_mode = related_mode.min(agent.ssh_mode_for(&h, Capability::FileRead));
                }
                if spec.write {
                    related_mode = related_mode.min(agent.ssh_mode_for(&h, Capability::FileWrite));
                }
            }
            let desktop_read = matches!(
                self,
                Self::PtyRead { client: None, .. }
                    | Self::DesktopCommand {
                        history: Some(HistoryPage { client: None, .. }),
                        ..
                    }
            );
            if desktop_read
                && agent.ssh_preset_for(&h) == Some(Preset::HighRisk)
                && agent.operation_source(&h, Capability::TerminalRead) == "default"
            {
                related_mode = related_mode.min(agent.ssh_mode_for(&h, Capability::TerminalAttach));
            }
        }
        if mode.min(related_mode) == Mode::Deny {
            return Err("denied".into());
        }

        match self {
            Self::Transfer {
                direction,
                remote,
                local,
                ..
            } => {
                let write = *direction == Direction::Upload;
                if managed_policy {
                    let file = if write {
                        Capability::FileWrite
                    } else {
                        Capability::FileRead
                    };
                    related_mode = related_mode.min(agent.ssh_mode_for(&h, file));
                }
                file_covered = agent
                    .local_directories
                    .iter()
                    .any(|root| std::path::Path::new(local).starts_with(root))
                    && Self::transfer_in_scope(agent, &h, hosts, remote, write);
            }
            Self::Relay { destination, .. } => {
                if managed_policy {
                    related_mode = related_mode.min(agent.ssh_mode_for(&h, Capability::FileWrite));
                }
                file_covered = Self::transfer_in_scope(agent, &h, hosts, destination, true);
            }
            _ => {}
        }
        if related_mode == Mode::Deny {
            return Err("denied".into());
        }
        let relay_needs_directory = if let Self::Relay { source, .. } = self {
            !file_covered
                || !source_route.last().is_some_and(|endpoint| {
                    Self::transfer_in_scope(agent, endpoint, hosts, source, false)
                })
        } else {
            false
        };
        let review = relay_needs_directory
            || confirm_service
            || matches!(self, Self::Transfer { .. }) && !file_covered
            || self.needs_review(agent, hosts, &route, rule.as_ref());
        let external = rule.as_ref().is_some_and(external_listener);
        if matches!(self, Self::Forward { .. }) && external {
            detail["externalListener"] = json!(true);
        }
        let routine_forwarding = !external
            && matches!(
                agent.ssh_preset_for(&h),
                Some(Preset::HighRisk | Preset::Full)
            )
            && !review
            && mode == Mode::Allow
            && agent.host_visibility(&h) != Mode::Deny
            && related_mode == Mode::Allow
            && matches!(
                self,
                Self::Forward { .. } | Self::StartOpen { .. } | Self::OpenService(_)
            );
        let allowed = mode.min(related_mode) == Mode::Allow;
        let directory_granted = match self {
            Self::Project { spec, .. } => Some(spec.preapproved(agent, hosts, &h)),
            _ => None,
        };
        let mut automatic = file_covered
            && !review
            && directory_granted.map_or(allowed, |granted| granted && (!managed_policy || allowed));
        let relies_on_host = !matches!(
            self,
            Self::Project { .. }
                | Self::File { .. }
                | Self::Write { .. }
                | Self::FileMutation { .. }
        );
        if relies_on_host {
            automatic &= agent.may_run_automatically(&h, cap);
            if managed_policy
                || agent.preset.is_some()
                || grant(agent, source_host).is_some_and(|g| {
                    !g.ssh_route.is_empty() || g.capability_routes.contains_key(&cap)
                })
            {
                automatic &= (exact_service_scope || approved_route(agent, &route, cap))
                    && (!submits_new_line
                        || approved_route(agent, &route, Capability::TerminalSend));
            }
        }
        if matches!(self, Self::StartOpen { .. }) {
            automatic &= agent.may_run_automatically(&h, Capability::RunLocal)
                && approved_route(agent, &route, Capability::RunLocal);
        }
        automatic |= !review && service_access::remembered(self, config, agent, &route);
        if matches!(self, Self::Pty { .. })
            && h.unsupported_session_options.iter().any(|o| o != "SendEnv")
        {
            return Err("sessionOptions".into());
        }
        if !managed_policy {
            if let Some(r) = &mut rule {
                r.login_identity_id = Some(h.login_id());
            }
        }
        if route
            .iter()
            .chain(&source_route)
            .any(|hop| agent.host_visibility(hop) == Mode::Deny)
        {
            return Err("denied".into());
        }
        let path: Vec<_> = route
            .iter()
            .map(|h| json!({"name":h.name,"address":h.address,"port":h.port,"user":h.user,"loginId":h.login_id()}))
            .collect();
        let summary = json!({"target":path.last(),"sharedHosts":[],"affected":null,"changes":{},"runtime":{"cap":cap,"resource":detail,"route":path}});
        let policy_key = managed_policy.then(|| {
            let policies: Vec<_> = route
                .iter()
                .chain(&source_route)
                .map(|host| (agent.host_visibility(host), agent.account_mode(host)))
                .collect();
            // The route identity and reviewed operation are bound separately.
            // Permission changes to another action or account do not invalidate this lease.
            digest(&(policies, mode, related_mode, file_covered))
        });
        let decision = managed_policy.then(|| json!({
            "mode": if automatic { Mode::Allow } else { Mode::Ask },
            "rule": agent.operation_source(&h, cap),
            "reason": if review { "review_required" } else if !file_covered { "directory_required" }
                else if mode.min(related_mode) == Mode::Ask { "policy_requires_approval" }
                else if !automatic { "scope_required" } else { "allowed" },
            "hostId": h.id,
            "loginId": h.login_id(),
            "canRemember": agent.account_mode(&h) == Mode::Allow && related_mode == Mode::Allow
                && (!relies_on_host || agent.may_run_automatically(&h, cap)),
        }));
        let key = if managed_policy {
            digest(&(
                self,
                &revision,
                crate::service_control::identity(&route),
                crate::service_control::identity(&source_route),
                &summary,
            ))
        } else if source_route.is_empty() {
            digest(&(self, &revision, &route, &summary))
        } else {
            digest(&(self, &revision, &route, &source_route, &summary))
        };
        // Directory membership describes the approval UI. Adding a directory must
        // not change the identity of the operation that the user just approved.
        let mut summary = summary;
        if let Some(granted) = directory_granted {
            summary["runtime"]["resource"]["directoryGranted"] = json!(granted);
        }
        Ok(Resolved {
            automatic,
            review,
            routine_forwarding,
            policy_key,
            decision,
            cap,
            source_route,
            route,
            rule,
            revision,
            summary,
            key,
        })
    }
}

#[derive(Clone)]
pub(in crate::app) struct Scope {
    service_once: Option<service_access::OnceAccount>,
    task: Option<std::sync::Weak<project::Task>>,
    automatic: bool,
    review: bool,
    temporary_forwarding: bool,
    temporary_project: bool,
    project_approved: bool,
    pub(super) route_identity: String,
    source_identity: String,
    target: Target,
    key: String,
    policy_key: Option<String>,
}
impl Scope {
    pub(super) fn operation_kind(&self) -> &'static str {
        match &self.target {
            Target::Forward { .. } => "forward",
            Target::Service { .. } => "service",
            Target::StartOpen { .. } | Target::OpenService(_) | Target::DirectService { .. } => {
                "open"
            }
            Target::Project { .. } => "task",
            Target::Pty { .. }
            | Target::PtyInput { .. }
            | Target::PtyAttach { .. }
            | Target::PtyRead { .. } => "terminal",
            Target::DesktopCommand { .. } | Target::Exec { .. } => "exec",
            Target::HostTest { .. } => "host",
            Target::File { .. } | Target::Write { .. } | Target::FileMutation { .. } => "file",
            Target::Transfer { .. } | Target::Relay { .. } => "transfer",
        }
    }
    pub(super) fn valid_terminal_read(&self, state: &AppState, owner: &str) -> bool {
        let (session, client) = match &self.target {
            Target::PtyRead {
                session, client, ..
            } => (session, client),
            Target::DesktopCommand {
                history: Some(page),
                ..
            } => (&page.session, &page.client),
            _ => return true,
        };
        state
            .terminals
            .agent_read_context(session, owner)
            .is_some_and(|(_, route, active_client)| {
                route == self.route_identity && active_client == *client
            })
    }

    pub(super) fn load_desktop_commands(
        &self,
        state: &AppState,
        owner: &str,
        reply: &mut Value,
    ) -> Result<(), String> {
        if reply["status"] != "completed" {
            return Ok(());
        }
        if let Target::DesktopCommand {
            host,
            block,
            history,
            ..
        } = &self.target
        {
            reply["result"] = if let Some(page) = history {
                state.terminals.history_page(
                    &page.session,
                    owner,
                    &self.route_identity,
                    crate::terminal::HistoryQuery {
                        tab: page.tab,
                        after: page.after,
                        through: page.through,
                        text: &page.query,
                        limit: page.limit,
                        list_only: page.list_only,
                        block: page.record.as_deref(),
                    },
                )?
            } else if let Some(expected) = block {
                let record = state
                    .terminals
                    .last_command(host, &self.route_identity, owner)
                    .filter(|r| &r.block == expected)
                    .ok_or("command_changed")?;
                json!(record)
            } else {
                Value::Null
            };
        }
        Ok(())
    }
    pub(super) fn link_transferred(&self) -> bool {
        self.task
            .as_ref()
            .and_then(|link| link.upgrade())
            .is_some_and(|t| t.handed_off())
    }
    pub(super) fn valid(&self, c: &Config, hosts: &[Host], owner: &str) -> bool {
        if self
            .task
            .as_ref()
            .is_some_and(|t| t.upgrade().is_none_or(|t| !t.scoped(c, hosts)))
        {
            return false;
        }
        if self.project_approved {
            if let Target::Project {
                host, login, spec, ..
            } = &self.target
            {
                if !spec.covered(c, hosts, owner, host, login.as_deref()) {
                    return false;
                }
            }
        }
        self.resolve(c, hosts, owner).is_ok_and(|r| {
            r.key == self.key
                && r.policy_key == self.policy_key
                && r.review == self.review
                && (!self.automatic || r.automatic)
                && (!self.temporary_forwarding || r.routine_forwarding)
        })
    }
}

#[derive(Clone)]
pub(in crate::app) struct Lease {
    pub(in crate::app) id: String,
    pub(in crate::app) attempt_id: String,
    owner: String,
    scope: Scope,
    pub(in crate::app) cancel: CancellationToken,
}
impl Lease {
    pub(in crate::app) fn owner(&self) -> &str {
        &self.owner
    }

    pub(in crate::app) fn matches_route(&self, route: &[Host]) -> bool {
        self.scope.route_identity == crate::service_control::identity(route)
    }
    pub(in crate::app) fn matches_forward_route(&self, route: &[Host]) -> bool {
        self.scope.source_identity == crate::service_control::identity(route)
    }
    pub(in crate::app) fn effective_routes(
        &self,
        state: &AppState,
    ) -> Result<(Vec<Host>, Vec<Host>), String> {
        let config = state.config.lock().unwrap();
        let hosts = state.configured_hosts(&config);
        if !self.scope.valid(&config, &hosts, &self.owner) {
            return Err("denied".into());
        }
        let resolved = self.scope.resolve(&config, &hosts, &self.owner)?;
        Ok((resolved.route, resolved.source_route))
    }
    pub(in crate::app) fn persistent_forward(&self) -> Self {
        let mut lease = self.clone();
        lease.cancel = CancellationToken::new();
        lease
    }
    pub(in crate::app) fn valid_config(&self, state: &AppState, c: &Config) -> bool {
        !self.cancel.is_cancelled() && self.scope.valid(c, &state.configured_hosts(c), &self.owner)
    }
    pub(in crate::app) fn valid(&self, state: &AppState) -> bool {
        if self.cancel.is_cancelled() {
            return false;
        }
        let c = state.config.lock().unwrap();
        self.valid_config(state, &c)
    }
}
pub(super) struct Job {
    capability: Capability,
    pub(super) scope: Scope,
    summary: Value,
    phase: &'static str,
    result: Value,
    pub(super) prompt: Option<Value>,
    cancel: CancellationToken,
    attempt_id: Option<String>,
    opened_service: bool,
    consent_policy: String,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}
impl Job {
    pub(super) fn delegated_session(
        &self,
        c: &Config,
        hosts: &[Host],
        owner: &str,
        route: &str,
    ) -> Option<&str> {
        if self.result["delegated"] != true
            || self.scope.route_identity != route
            || !matches!(
                self.scope.target,
                Target::Pty { .. } | Target::PtyAttach { .. }
            )
            || !self.scope.valid(c, hosts, owner)
        {
            return None;
        }
        self.ready_terminal()
    }
    pub(super) fn operation_kind(&self) -> &'static str {
        self.scope.operation_kind()
    }

    #[cfg(test)]
    pub(super) fn mark_listening(&mut self, attempt: &str) {
        self.phase = "completed";
        self.attempt_id = Some(attempt.into());
    }

    pub(super) fn mark_delegated(&mut self, session: &str) {
        self.phase = "ready";
        self.result = json!({"sessionId":session,"delegated":true});
        self.scope.automatic = false;
    }

    fn permits_service_open(
        &self,
        endpoint: &open_service::Endpoint,
        route: &str,
        policy_key: &str,
        c: &Config,
        hosts: &[Host],
        owner: &str,
    ) -> bool {
        !self.opened_service
            && !self.scope.review
            && self.phase == "completed"
            && self.consent_policy == policy_key
            && matches!(&self.scope.target, Target::Forward {id, ..} if id == &endpoint.forward)
            && self.scope.route_identity == route
            && self.scope.valid(c, hosts, owner)
            && self
                .attempt_id
                .as_deref()
                .is_some_and(|attempt| endpoint.belongs_to(attempt))
    }

    pub(super) fn receipt_scope(&self) -> Scope {
        let mut scope = self.scope.clone();
        if let Target::Write { upload, .. } = &mut scope.target {
            upload.bytes = None;
        }
        scope
    }
    pub(super) fn is_oneshot(&self) -> bool {
        matches!(
            self.scope.target,
            Target::Project { .. }
                | Target::Relay { .. }
                | Target::Transfer { .. }
                | Target::DesktopCommand { .. }
                | Target::Exec { .. }
                | Target::HostTest { .. }
                | Target::File { .. }
                | Target::FileMutation { .. }
                | Target::Write { .. }
                | Target::Pty { .. }
                | Target::PtyInput { .. }
                | Target::PtyAttach { .. }
                | Target::PtyRead { .. }
                | Target::OpenService(_)
                | Target::DirectService { .. }
        )
    }
    pub(super) fn write_submitted(&self) -> bool {
        matches!(
            self.scope.target,
            Target::Write { .. } | Target::FileMutation { .. } | Target::PtyInput { .. }
        ) && self.phase == "running"
    }
    pub(super) fn cancel_result(&self) -> Value {
        if matches!(
            self.scope.target,
            Target::Service { .. } | Target::Exec { .. }
        ) && matches!(self.phase, "connecting" | "running")
            || self.write_submitted()
        {
            json!({"remoteOutcome":"unknown"})
        } else {
            Value::Null
        }
    }
    fn activity_target(&self) -> Option<Value> {
        // Derived from the resolved operation, independently of its display name or SSH login.
        let (kind, id) = match &self.scope.target {
            Target::Service { id, .. } | Target::DirectService { id, .. } => ("service", id),
            Target::StartOpen { service, .. } => ("service", service),
            Target::OpenService(endpoint) => match &endpoint.service {
                Some(id) => ("service", id),
                None => ("forward", &endpoint.forward),
            },
            Target::Forward { id, .. } => ("forward", id),
            Target::DesktopCommand { host, .. }
            | Target::Exec { host, .. }
            | Target::HostTest { host, .. }
            | Target::Pty { host, .. }
            | Target::PtyAttach { host, .. }
            | Target::PtyRead { host, .. }
            | Target::PtyInput { host, .. } => ("host", host),
            _ => return None,
        };
        Some(json!({"kind":kind,"id":id}))
    }

    pub(super) fn ready_terminal(&self) -> Option<&str> {
        if self.phase == "ready"
            && matches!(
                self.scope.target,
                Target::Pty { .. } | Target::PtyAttach { .. } | Target::Service { .. }
            )
        {
            self.result["sessionId"].as_str()
        } else {
            None
        }
    }

    pub(super) fn remembers_all_hosts(&self, agent: &Agent) -> bool {
        self.can_remember()
            && !agent.managed_policy()
            && agent.unified_ssh
            && !matches!(self.scope.target, Target::Project { .. })
            && agent.general_mode(self.capability) != Mode::Allow
    }

    fn can_remember(&self) -> bool {
        !self.scope.review
            && self.summary["runtime"]["resource"]["directoryGranted"] != true
            && !forced_confirmation(self.capability)
            && self.summary["runtime"]["resource"]["externalListener"] != true
            && self.summary["runtime"]["decision"]["canRemember"] != false
            && (self.scope.policy_key.is_none()
                || !matches!(
                    self.scope.target,
                    Target::Relay { .. }
                        | Target::Transfer { .. }
                        | Target::PtyAttach { .. }
                        | Target::DesktopCommand { .. }
                        | Target::PtyRead { .. }
                ))
    }

    pub(super) fn pending(&self, id: &str, agent: &Agent) -> Value {
        let name = &agent.name;
        let can_remember = self.can_remember()
            && (!agent.managed_policy()
                || !agent.unified_ssh
                || matches!(self.scope.target, Target::Project { .. }));
        json!({"kind":if self.prompt.is_some() {"auth"} else {"approval"},"id":id,"name":name,"activityTarget":self.activity_target(),"summary":self.summary,"prompt":self.prompt,"canRemember":can_remember,"allHosts":self.remembers_all_hosts(agent)})
    }
    pub(super) fn activity(&self) -> Option<Value> {
        if !matches!(
            self.phase,
            "starting" | "connecting" | "running" | "waiting_for_transfer"
        ) {
            return None;
        }
        let mut summary = self.summary.clone();
        if let Some(resource) = summary["runtime"]["resource"].as_object_mut() {
            resource.remove("input");
        }
        Some(
            json!({"phase":self.phase,"summary":summary,"activityTarget":self.activity_target(),
            "bytes":self.result["bytes"],"total":self.result["total"],
            "transferPhase":self.result["phase"].as_str().filter(|phase| matches!(*phase, "paused" | "conflict"))}),
        )
    }
    pub(super) fn status(&self, id: &str) -> Value {
        let mut out = json!({"status":self.phase,"operationId":id});
        if self.phase == "waiting_for_transfer" {
            out["nextAction"] = json!("open_transfer_queue");
        }
        if self.phase == "waiting_for_approval" {
            out["nextAction"] = json!("request_desktop_approval");
        }
        if let Some(decision) = self.summary["runtime"].get("decision") {
            out["decision"] = decision.clone();
        }
        if !self.result.is_null() {
            out["result"] = self.result.clone();
        }
        if self.prompt.is_some() {
            out["nextAction"] = json!("prompt_user_in_oria_ssh");
            out["host"] = self.summary["target"].clone();
            out["message"] = json!(if self.phase == "waiting_for_trust" {
                "Ask the user to open the host fingerprint notification in OriaSSH."
            } else {
                "Ask the user to open the authentication notification in OriaSSH and enter their credentials."
            });
        }
        out
    }
    pub(super) fn approve(
        &mut self,
        state: &AppState,
        c: &mut Config,
        owner: &str,
        decision: Decision,
    ) -> Result<(), String> {
        let hosts = state.configured_hosts(c);
        let resolved = self.scope.resolve(c, &hosts, owner)?;
        if !self.scope.valid(c, &hosts, owner) || resolved.key != self.scope.key {
            return Err("scope_changed".into());
        }
        if let Target::OpenService(endpoint) = &self.scope.target {
            endpoint.confirm(state, c, &hosts, &c.agent_access.agents[owner])?;
        }
        let always = matches!(decision, Decision::Always);
        if always
            && (resolved.review
                || !self.can_remember()
                || c.agent_access.agents[owner].managed_policy()
                    && c.agent_access.agents[owner].unified_ssh
                    && !matches!(self.scope.target, Target::Project { .. }))
        {
            return Err("once_required".into());
        }
        if let Target::Project {
            host,
            login,
            spec,
            workspace,
        } = &self.scope.target
        {
            if always {
                spec.grant_directories(state, c, owner, host, login.as_deref())?;
                self.scope.project_approved = true;
            } else {
                if *workspace {
                    let h = hosts.iter().find(|h| &h.id == host).ok_or("denied")?;
                    if grant(&c.agent_access.agents[owner], h).is_none()
                        && c.agent_access.agents[owner].host_visibility(h) == Mode::Ask
                    {
                        let mut next = c.clone();
                        next.agent_access
                            .agents
                            .get_mut(owner)
                            .ok_or("denied")?
                            .ensure_host(h);
                        next.agent_access.revision += 1;
                        state.persist(&next)?;
                        *c = next;
                    }
                }
                self.scope.project_approved =
                    spec.covered(c, &state.configured_hosts(c), owner, host, login.as_deref());
                self.scope.temporary_project = !self.scope.project_approved;
            }
        }
        let managed_policy = c.agent_access.agents[owner].managed_policy();
        if always && managed_policy && !matches!(self.scope.target, Target::Project { .. }) {
            let mut next = c.clone();
            let actor = next.agent_access.agents.get_mut(owner).ok_or("denied")?;
            let endpoint = resolved.route.last().ok_or("denied")?;
            let route = crate::service_control::identity(&resolved.route);
            if let Target::Service { id, action, .. } = &self.scope.target {
                let version = resolved.summary["runtime"]["resource"]["approvalRevision"]
                    .as_str()
                    .ok_or("scope_changed")?;
                actor.remember_service_action(endpoint, id, action, version, Mode::Allow)?;
            }
            let grant = actor.account_grant_mut(endpoint).ok_or("denied")?;
            if !matches!(self.scope.target, Target::Service { .. }) {
                grant.capability_routes.insert(resolved.cap, route.clone());
                grant.modes.insert(resolved.cap, Mode::Allow);
            }
            if matches!(
                self.scope.target,
                Target::File { .. } | Target::FileMutation { .. } | Target::Write { .. }
            ) {
                set_directory(
                    grant,
                    &route,
                    &resolved.revision,
                    resolved.cap == Capability::FileWrite,
                    true,
                )?;
            }
            if !self.scope.resolve(&next, &hosts, owner)?.automatic {
                return Err("scope_changed".into());
            }
            next.agent_access.revision += 1;
            state.persist(&next)?;
            *c = next;
            self.scope.automatic = true;
        }
        if always && !managed_policy && !matches!(self.scope.target, Target::Project { .. }) {
            let mut next = c.clone();
            let agent = next.agent_access.agents.get_mut(owner).ok_or("denied")?;
            // Remembering a loopback start must never re-enable a past public listener.
            if resolved.cap == Capability::RunLocal {
                for rule in c
                    .rules
                    .iter()
                    .filter(|r| permissions::exposed_capability(r) == Some(Capability::RunLocal))
                {
                    if agent.unified_ssh
                        || resolved
                            .route
                            .last()
                            .is_some_and(|host| host.id == rule.host_id)
                    {
                        if let Some(grant) = agent.hosts.get_mut(&rule.host_id) {
                            grant.reviewed_forwards.remove(&rule.id);
                        }
                    }
                }
            }
            if self.remembers_all_hosts(agent) {
                agent.general_modes.insert(resolved.cap, Mode::Allow);
                agent.bind_initial_routes(c, &hosts);
            }
            for route in [&resolved.route, &resolved.source_route] {
                let Some(endpoint) = route.last() else {
                    continue;
                };
                let host = hosts.iter().find(|h| h.id == endpoint.id).ok_or("denied")?;
                let route_id = crate::service_control::identity(route);
                let unified = agent.unified_ssh;
                let g = agent.ensure_host(host);
                if !unified {
                    g.modes.insert(resolved.cap, Mode::Allow);
                }
                g.capability_routes.insert(resolved.cap, route_id.clone());
                if matches!(
                    self.scope.target,
                    Target::File { .. } | Target::Write { .. }
                ) {
                    set_directory(
                        g,
                        &route_id,
                        &resolved.revision,
                        resolved.cap == Capability::FileWrite,
                        true,
                    )?;
                }
            }
            // A capability setting must not bypass per-directory or multi-host limits.
            if !self.scope.resolve(&next, &hosts, owner)?.automatic {
                return Err("scope_changed".into());
            }
            next.agent_access.revision += 1;
            state.persist(&next)?;
            *c = next;
            self.scope.automatic = true;
        }
        if let Target::Project { host, .. } = &self.scope.target {
            if let Some(agent) = c.agent_access.agents.get_mut(owner) {
                agent.retain_project_account(host, &self.cancel);
            }
        }
        if managed_policy && always {
            self.scope.policy_key = self.scope.resolve(c, &hosts, owner)?.policy_key;
        }
        self.consent_policy = c.agent_access.agents[owner]
            .host_policy_key(&resolved.route.last().ok_or("unknown_host")?.id);
        self.phase = "starting";
        Ok(())
    }
}
pub(super) fn start_forward(
    req: &mut Requests,
    owner: &str,
    cfg: &Config,
    hosts: &[Host],
    id: String,
    login: Option<String>,
) -> Result<Value, String> {
    let use_legacy_host_request = login.is_none();
    let agent = &cfg.agent_access.agents[owner];
    let rule = cfg.rules.iter().find(|r| r.id == id).ok_or("denied")?;
    let host = hosts
        .iter()
        .find(|h| h.id == rule.host_id && managed(cfg, h))
        .ok_or("denied")?;
    let needs_host =
        agent.host_visibility(host) == Mode::Ask && !req.can_disclose(owner, agent, host);
    let target = Target::Forward { id, login };
    if use_legacy_host_request
        && !agent.managed_policy()
        && agent.routine_preset()
        && agent.host_visibility(host) != Mode::Deny
        && needs_host
    {
        // Evaluate the existing rule under precisely the host grant the desktop would offer.
        let mut preview = cfg.clone();
        let actor = preview.agent_access.agents.get_mut(owner).ok_or("denied")?;
        if actor.unified_ssh {
            actor.host_default = Some(Mode::Allow);
        }
        actor.set_visibility(hosts, host, Mode::Allow);
        if target
            .resolve(&preview, hosts, owner)
            .is_ok_and(|scope| scope.routine_forwarding && scope.automatic)
        {
            return permissions::request_forward_host(req, owner, cfg, hosts, rule);
        }
    }
    request(req, owner, cfg, hosts, target)
}

pub(super) fn request(
    req: &mut Requests,
    owner: &str,
    c: &Config,
    hosts: &[Host],
    target: Target,
) -> Result<Value, String> {
    if let Some(reply) = service_access::request(req, owner, c, hosts, &target)? {
        return Ok(reply);
    }
    if let Target::Service { id, host, .. } = &target {
        let agent = &c.agent_access.agents[owner];
        if hosts
            .iter()
            .filter(|h| h.id == *host && managed(c, h) && req.can_disclose(owner, agent, h))
            .any(|h| {
                agent
                    .resolve_login(h, target.account_for_host(c, host))
                    .is_ok_and(|endpoint| {
                        agent.ssh_mode_for(&endpoint, Capability::RunService) != Mode::Deny
                    })
            })
            && c.services.iter().any(|s| {
                s.id == *id && !s.execution_enabled && s.owner_host() == Some(host.as_str())
            })
        {
            return Err("service_disabled".into());
        }
    }
    let agent = &c.agent_access.agents[owner];
    if agent.preset.is_some() {
        let mut missing = BTreeSet::new();
        for id in target.requested_hosts(c, agent.managed_policy()) {
            let h = hosts
                .iter()
                .find(|h| h.id == id && managed(c, h))
                .ok_or("denied")?;
            if agent.host_visibility(h) == Mode::Deny {
                return Err("denied".into());
            }
            if !req.can_disclose(owner, agent, h) || agent.needs_account_consent(h) {
                let directory_granted = agent
                    .resolve_login(h, target.account_for_host(c, &h.id))
                    .is_ok_and(|endpoint| match &target {
                        Target::Project { spec, .. } => spec.preapproved(agent, hosts, &endpoint),
                        Target::Write { path, .. } | Target::FileMutation { path, .. } => {
                            Target::transfer_in_scope(agent, &endpoint, hosts, path, true)
                        }
                        Target::File { path, .. } => {
                            Target::transfer_in_scope(agent, &endpoint, hosts, path, false)
                        }
                        _ => false,
                    });
                if !directory_granted {
                    missing.insert(id.to_owned());
                }
            }
        }
        if !missing.is_empty() {
            let mut preview = c.clone();
            let actor = preview.agent_access.agents.get_mut(owner).ok_or("denied")?;
            for h in hosts.iter().filter(|h| missing.contains(&h.id)) {
                // ensure_host retains restrictions on a changed identity.
                actor.set_visibility(hosts, h, Mode::Ask);
                if actor.managed_policy() {
                    actor.prepare_first_access(h, target.account_for_host(c, &h.id))?;
                }
            }
            let resolved = target.resolve(&preview, hosts, owner)?;
            return permissions::request_runtime_hosts(
                req,
                owner,
                c,
                hosts,
                missing,
                target,
                resolved.cap,
                resolved.key,
            );
        }
    }
    request_with_id(req, owner, c, hosts, target, None)
}

pub(super) fn request_with_id(
    req: &mut Requests,
    owner: &str,
    c: &Config,
    hosts: &[Host],
    mut target: Target,
    resume: Option<&str>,
) -> Result<Value, String> {
    let mut r = target.resolve(c, hosts, owner)?;
    let route = crate::service_control::identity(&r.route);
    if target
        .write_conflict_key(owner, &route)
        .is_some_and(|key| req.write_conflicts.contains(&key))
    {
        if let Target::Write { upload, .. } = &mut target {
            if upload.expected.is_some() {
                upload.conflict = true;
                r = target.resolve(c, hosts, owner)?;
            }
        }
    }
    let mut task = None;
    if let Target::Exec {
        project: Some(project),
        ..
    } = &target
    {
        let parent = req
            .tasks
            .get(&project.task)
            .filter(|t| t.lease.owner() == owner && t.scoped(c, hosts))
            .ok_or("task_closed")?;
        task = Some(Arc::downgrade(parent));
        r.summary["taskId"] = json!(project.task);
        r.summary["taskName"] = json!(parent.project_name());
    }
    if let Target::PtyInput { session, .. } = &target {
        if let Some(Entry {
            work: Work::Remote(parent),
            ..
        }) = session
            .strip_prefix("terminal:")
            .and_then(|id| req.entries.get(id))
        {
            task = parent.scope.task.clone();
            if task.is_some() {
                r.summary["taskName"] = parent.summary["taskName"].clone();
                r.summary["taskId"] = parent.summary["taskId"].clone();
            }
        }
        if let Some((id, entry, job)) = req.entries.iter().find_map(|(id, e)| match &e.work {
            Work::Remote(j)
                if e.owner == owner
                    && matches!(&j.scope.target, Target::PtyInput {session:s,..} if s==session) =>
            {
                Some((id, e, j))
            }
            _ => None,
        }) {
            return if job.scope.key == r.key && job.scope.policy_key == r.policy_key {
                Ok(status(id, entry))
            } else {
                Err("input_pending".into())
            };
        }
    }
    let host = &r.route.last().expect("resolved SSH target").id;
    let policy_key = c.agent_access.agents[owner].host_policy_key(host);
    let mut follow_forward = None;
    let mut host_approval = None;
    if r.routine_forwarding && !r.automatic {
        if let Target::OpenService(endpoint) = &target {
            follow_forward = req.entries.iter().find_map(|(id, entry)| {
                (entry.owner == owner
                    && entry.when.elapsed() < TTL
                    && matches!(&entry.work, Work::Remote(job)
                    if job.permits_service_open(endpoint, &route, &policy_key, c, hosts, owner)))
                .then(|| id.clone())
            });
        }
        if follow_forward.is_none() {
            host_approval = req
                .temporary_host(owner, host, &route, &policy_key)
                .map(str::to_owned);
        }
    }
    let temporary_forwarding = follow_forward.is_some() || host_approval.is_some();
    let approved = r.automatic || temporary_forwarding;
    if let Some((id, entry)) = req.entries.iter_mut().find(|(_, e)| {
        !matches!(target, Target::Pty { .. } | Target::HostTest { .. })
            && (e.waiting || !target.independent_request(r.review))
            && e.owner == owner
            && matches!(&e.work, Work::Remote(job) if job.scope.key==r.key && job.scope.policy_key==r.policy_key)
    }) {
        if !entry.waiting || !approved {
            return Ok(status(id, entry));
        }
        // A narrower desktop grant may have opened the resource since the prompt.
        entry.deny(id);
    }
    let phase = if approved {
        "starting"
    } else {
        "waiting_for_approval"
    };
    let mut summary = r.summary;
    if let Some(decision) = r.decision {
        summary["runtime"]["decision"] = decision;
    }
    let job = Job {
        capability: r.cap,
        scope: Scope {
            service_once: None,
            task,
            automatic: approved && r.automatic,
            review: r.review,
            temporary_forwarding,
            temporary_project: false,
            project_approved: r.automatic && matches!(&target, Target::Project { .. }),
            route_identity: route,
            source_identity: crate::service_control::identity(&r.source_route),
            target,
            key: r.key,
            policy_key: r.policy_key,
        },
        summary,
        phase,
        result: Value::Null,
        prompt: None,
        cancel: CancellationToken::new(),
        attempt_id: None,
        opened_service: false,
        consent_policy: policy_key,
    };
    let work = Work::Remote(Box::new(job));
    let id = if let Some(id) = resume {
        let entry = req.entry(owner, id)?;
        entry.work = work;
        entry.waiting = !approved;
        entry.when = Instant::now();
        id.to_owned()
    } else {
        req.insert(owner, work, !approved)?
    };
    if let Some(id) = follow_forward {
        if let Work::Remote(job) = &mut req.entry(owner, &id)?.work {
            job.opened_service = true;
        }
    }
    if let Some(id) = host_approval {
        if let Some(grant) = &mut req.entry(owner, &id)?.temporary_hosts {
            grant.routes.remove(host);
        }
    }
    Ok(json!({"status":phase,"operationId":id,"notify":true}))
}
pub(super) fn cancel_pending_forward(
    req: &mut Requests,
    owner: &str,
    rule: &str,
) -> Result<Value, String> {
    let (id, e) = req
        .entries
        .iter_mut()
        .filter(|(_, entry)| {
            let Work::Remote(job) = &entry.work else {
                return false;
            };
            entry.owner == owner
                && job.phase != "completed"
                && matches!(&job.scope.target,
                    Target::Forward { id, .. } | Target::StartOpen {forward:id,..} | Target::Service { via: Some(id), .. } if id == rule)
        })
        .max_by_key(|(_, entry)| entry.when)
        .ok_or("unknown_operation")?;
    e.cancel_remote(id);
    Ok(
        json!({"status":"completed","result":{"ruleId":rule,"startOperationId":id,"cancelledPending":true}}),
    )
}

pub(super) fn schedule(app: &tauri::AppHandle, id: &str) {
    let state = crate::app::state(app);
    let app = app.clone();
    let lease = {
        let mut requests = state.agent_requests.lock().unwrap();
        let Some(e) = requests.entries.get_mut(id) else {
            return;
        };
        let Work::Remote(j) = &mut e.work else { return };
        if j.phase != "starting" {
            return;
        }
        j.phase = "connecting";
        let attempt_id = new_id();
        j.attempt_id = Some(attempt_id.clone());
        Lease {
            attempt_id,
            id: id.into(),
            owner: e.owner.clone(),
            scope: j.scope.clone(),
            cancel: j.cancel.clone(),
        }
    };
    changed(&app);
    tauri::async_runtime::spawn(attempt(state, app, lease, BTreeMap::new(), vec![], true));
}

// Serialize the point of submission with policy edits and cancellation.
fn begin_write_commit(state: &AppState, app: &tauri::AppHandle, lease: &Lease) -> bool {
    let mut req = state.agent_requests.lock().unwrap();
    let Ok(entry) = req.entry(&lease.owner, &lease.id) else {
        return false;
    };
    let Work::Remote(job) = &mut entry.work else {
        return false;
    };
    if !lease.valid(state) || state.allow_launch().is_err() {
        return false;
    }
    job.phase = "running";
    job.prompt = None;
    job.result = json!({"submitted":true});
    drop(req);
    changed(app);
    true
}

fn update(
    state: &AppState,
    app: &tauri::AppHandle,
    lease: &Lease,
    phase: &'static str,
    result: Value,
    prompt: Option<Value>,
) {
    let mut requests = state.agent_requests.lock().unwrap();
    let Ok(e) = requests.entry(&lease.owner, &lease.id) else {
        return;
    };
    let Work::Remote(j) = &mut e.work else { return };
    if lease.cancel.is_cancelled() {
        return;
    }
    if j.phase == phase && j.result == result && j.prompt == prompt {
        return;
    }
    j.phase = phase;
    j.result = result;
    j.prompt = prompt;
    e.when = Instant::now();
    drop(requests);
    changed(app);
}
fn finish(state: &AppState, app: &tauri::AppHandle, lease: &Lease, status: &str, result: Value) {
    let mut requests = state.agent_requests.lock().unwrap();
    if let Some(key) = lease
        .scope
        .target
        .write_conflict_key(&lease.owner, &lease.scope.route_identity)
    {
        if result["code"] == "version_conflict" {
            requests.write_conflicts.insert(key);
        } else if status == "completed" {
            requests.write_conflicts.remove(&key);
        }
    }
    if let Ok(e) = requests.entry(&lease.owner, &lease.id) {
        if matches!(e.work, Work::Remote(_)) {
            if status == "denied" {
                e.deny(&lease.id);
            } else {
                e.finish(json!({"status":status,"operationId":lease.id,"result":result}));
            }
        }
    }
    drop(requests);
    changed(app);
}

fn auth_prompt(state: &AppState, app: &tauri::AppHandle, lease: &Lease, hosts: Vec<Host>) {
    if let Ok((route, source)) = lease.effective_routes(state) {
        let mut logins = BTreeMap::new();
        let ambiguous = route.iter().chain(&source).any(|host| {
            let login = host.login_id();
            logins
                .insert(&host.id, login.clone())
                .is_some_and(|previous| previous != login)
        });
        if ambiguous {
            finish(
                state,
                app,
                lease,
                "error",
                json!({"code":"separate_account_credentials_required"}),
            );
            return;
        }
    }
    update(
        state,
        app,
        lease,
        "waiting_for_auth",
        Value::Null,
        Some(json!({"nonce":new_id(),"hosts":hosts})),
    );
    // Expire even when the CLI exits and no GUI is polling.
    let state = crate::app::state(app);
    let app = app.clone();
    let lease = lease.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::select! { _=lease.cancel.cancelled()=>return, _=tokio::time::sleep(Duration::from_millis(400))=>{} }
            let req = state.agent_requests.lock().unwrap();
            let Some(e) = req.entries.get(&lease.id) else {
                return;
            };
            if !matches!(&e.work,Work::Remote(j) if j.phase=="waiting_for_auth") {
                return;
            }
            let expired = e.when.elapsed() >= TTL;
            drop(req);
            if expired || !lease.valid(&state) {
                finish(
                    &state,
                    &app,
                    &lease,
                    if expired { "expired" } else { "denied" },
                    Value::Null,
                );
                return;
            }
        }
    });
}
async fn attempt(
    state: Arc<AppState>,
    app: tauri::AppHandle,
    lease: Lease,
    mut secrets: BTreeMap<String, String>,
    remember: Vec<String>,
    initial: bool,
) {
    let resolved = {
        let c = state.config.lock().unwrap();
        lease
            .scope
            .resolve(&c, &state.configured_hosts(&c), &lease.owner)
    };
    let Ok(r) = resolved else {
        finish(&state, &app, &lease, "denied", Value::Null);
        return;
    };
    if r.key != lease.scope.key
        || !lease.valid(&state)
        || !lease.scope.valid_terminal_read(&state, &lease.owner)
    {
        finish(&state, &app, &lease, "denied", Value::Null);
        return;
    }
    if matches!(lease.scope.target, Target::DesktopCommand { .. }) {
        finish(&state, &app, &lease, "completed", Value::Null);
        return;
    }
    match &lease.scope.target {
        Target::PtyAttach { session, .. } => {
            pty::attach(state, app, lease.clone(), session.clone()).await;
            return;
        }
        Target::PtyRead {
            session,
            client,
            after,
            ..
        } => {
            match state
                .terminals
                .replay_page(session, &lease.owner, client.as_deref(), *after)
            {
                Ok(page) => finish(&state, &app, &lease, "completed", page),
                Err(code) => finish(&state, &app, &lease, "error", json!({"code":code})),
            }
            return;
        }
        Target::PtyInput {
            session,
            client,
            input,
            ..
        } => {
            pty::deliver(&state, &app, &lease, session, client, input).await;
            return;
        }
        _ => {}
    }
    if let Target::OpenService(endpoint) = &lease.scope.target {
        endpoint
            .open(
                &state,
                &app,
                &lease,
                r.rule.as_ref().expect("open service has a forward"),
            )
            .await;
        return;
    }
    if let Target::DirectService { id, host, .. } = &lease.scope.target {
        let detail = &r.summary["runtime"]["resource"];
        let result = {
            let _launch = state.workers.lock().await;
            let cfg = state.config.lock().unwrap();
            let allowed = state.allow_launch().is_ok() && lease.valid_config(&state, &cfg);
            drop(cfg);
            if allowed {
                serde_json::from_value::<crate::service::DirectProtocol>(detail["protocol"].clone())
                    .map_err(|_| "service_protocol_required".to_string())
                    .and_then(|protocol| {
                        crate::app::launch_direct_service(
                            &app,
                            host.clone(),
                            r.route.last().map(|h| h.user.clone()),
                            detail["serviceUrl"].as_str().unwrap_or_default().to_owned(),
                            protocol,
                            true,
                        )
                        .map(|_| protocol)
                    })
            } else {
                Err("denied".into())
            }
        };
        match result {
            Ok(protocol) => finish(
                &state,
                &app,
                &lease,
                "completed",
                json!({"serviceId":id,"hostId":host,"url":detail["serviceUrl"],"protocol":protocol,"client":protocol.agent_client()}),
            ),
            Err(_) => finish(
                &state,
                &app,
                &lease,
                "error",
                json!({"code":"open_service_failed"}),
            ),
        }
        return;
    }
    if initial {
        let mut seen = BTreeSet::new();
        let missing: Vec<_> = r
            .route
            .iter()
            .chain(&r.source_route)
            .filter(|h| seen.insert(h.id.clone()))
            .filter(|h| {
                h.auth_method == AuthMethod::Password
                    && state.vault.primary(h).read().is_ok_and(|v| v.is_none())
            })
            .cloned()
            .collect();
        if !missing.is_empty() {
            auth_prompt(&state, &app, &lease, missing);
            return;
        }
    }
    let supplied = secrets.keys().cloned().collect::<BTreeSet<_>>();
    let terminal_service = r.summary["runtime"]["resource"]["terminal"] == true;
    let result = match &lease.scope.target {
        Target::Project { .. }
        | Target::Relay { .. }
        | Target::Transfer { .. }
        | Target::File { .. }
        | Target::FileMutation { .. }
        | Target::Exec { .. }
        | Target::HostTest { .. }
        | Target::Write { .. }
        | Target::Pty { .. }
        | Target::Service { via: None, .. }
            if terminal_service || !matches!(&lease.scope.target, Target::Service { .. }) =>
        {
            let _launch = state.workers.lock().await;
            if state.allow_launch().is_err() || !lease.valid(&state) {
                finish(&state, &app, &lease, "denied", Value::Null);
                return;
            }
            let mut jobs = state.command_workers.lock().await;
            jobs.retain(|_, job| !job.is_finished());
            jobs.insert(
                format!("agent:{}", lease.attempt_id),
                tokio::spawn(oneshot::run(
                    state.clone(),
                    app,
                    lease,
                    r,
                    secrets,
                    remember,
                )),
            );
            return;
        }
        Target::DesktopCommand { .. }
        | Target::PtyInput { .. }
        | Target::PtyAttach { .. }
        | Target::PtyRead { .. }
        | Target::OpenService(_)
        | Target::DirectService { .. } => {
            unreachable!()
        }
        Target::Forward { .. } | Target::StartOpen { .. } => {
            let rule = r.rule.clone().unwrap();
            let credentials = LoginCredentials {
                secret: secrets.remove(&rule.host_id).unwrap_or_default().into(),
                jumps: secrets.into_iter().map(|(k, v)| (k, v.into())).collect(),
                remember: remember.into_iter().collect(),
            };
            crate::app::launch_impl(
                state.clone(),
                app.clone(),
                rule.clone(),
                false,
                true,
                credentials,
                Some(crate::app::LaunchGuard {
                    route: r.route.clone(),
                    agent: Some(lease.clone()),
                    workflow_cancel: None,
                }),
            )
            .await
            .map(|_| rule.id)
        }
        Target::Service {
            id,
            host,
            action,
            via,
            ..
        } => {
            let operation = match (via.is_some(), action.as_str()) {
                (true, _) => Operation::Connect,
                (_, "$status") => Operation::CheckStatus,
                (_, "$health") => Operation::CheckHealth,
                _ => Operation::Action,
            };
            service_api::start_guarded(
                state.clone(),
                app.clone(),
                service_api::Start {
                    service_id: id.clone(),
                    revision: r.summary["runtime"]["resource"]["revision"]
                        .as_str()
                        .unwrap_or_default()
                        .into(),
                    request_id: new_id(),
                    operation,
                    action_id: (operation == Operation::Action).then(|| action.clone()),
                    host_id: Some(host.clone()),
                    rule_id: via.clone(),
                    login_id: r.route.last().map(Host::login_id),
                    confirmed: true,
                    secrets,
                    remember_host_ids: remember,
                },
                Some(lease.clone()),
            )
            .await
            .map(|v| v.id)
        }
        _ => unreachable!("one-shot targets are handled above"),
    };
    match result {
        Ok(resource) => monitor(state, app, lease, r, resource, supplied).await,
        Err(e) => finish(
            &state,
            &app,
            &lease,
            "error",
            json!({"code":match e.as_str(){"forwardAlreadyActive"|"serviceBusy"=>"resource_busy","denied"|"staleAction"|"forwardChanged"=>"scope_changed",_=>"launch_failed"}}),
        ),
    }
}

async fn monitor(
    state: Arc<AppState>,
    app: tauri::AppHandle,
    lease: Lease,
    r: Resolved,
    resource: String,
    supplied: BTreeSet<String>,
) {
    let forward = r.rule.is_some();
    let remote_bind = r.rule.as_ref().filter(|rule| rule.kind == ForwardKind::R);
    let mut verified = None;
    let mut established = false;
    let mut opening_receipt = None;
    let started = Instant::now();
    loop {
        if lease.cancel.is_cancelled() {
            return;
        }
        if !lease.valid(&state) {
            finish(&state, &app, &lease, "denied", Value::Null);
            return;
        }
        let mut executing = false;
        let mut auth = None;
        let mut trust = None;
        if forward {
            let rt = state.runtimes.lock().unwrap().get(&resource).cloned();
            if let Some(rt) = rt.filter(|rt| {
                rt.run_id
                    .starts_with(&format!("agent:{}:", lease.attempt_id))
            }) {
                match rt.status.as_str() {
                    "verifying-host" => {
                        trust = rt
                            .fingerprint
                            .map(|fp| (rt.run_id, fp, rt.verification_endpoint))
                    }
                    "listening" if rt.bound_port.is_some() || remote_bind.is_some() => {
                        // SSH confirms the requested remote port. Only L/D have a local socket.
                        let address = rt
                            .bound_address
                            .map(|ip| ip.to_string())
                            .or_else(|| remote_bind.map(|rule| rule.bind_address.clone()));
                        let port = rt
                            .bound_port
                            .or_else(|| remote_bind.map(|rule| rule.bind_port));
                        let result = if let Target::StartOpen { service, .. } = &lease.scope.target
                        {
                            if let Some(previous) = &opening_receipt {
                                Value::clone(previous)
                            } else {
                                match open_service::open_started_service(
                                    &state,
                                    &app,
                                    &lease,
                                    service,
                                    r.rule.as_ref().unwrap(),
                                    &rt.run_id,
                                )
                                .await
                                {
                                    Ok(result) => {
                                        opening_receipt = Some(result.clone());
                                        result
                                    }
                                    Err(code) => {
                                        finish(&state, &app, &lease, "error", json!({"code":code}));
                                        return;
                                    }
                                }
                            }
                        } else {
                            json!({"ruleId":resource,"address":address,"port":port,"targetHealth":rt.target_health})
                        };
                        established = true;
                        update(&state, &app, &lease, "completed", result, None);
                    }
                    "failed" | "needs-attention"
                        if rt.error_kind == Some(FailureKind::Authentication) && !established =>
                    {
                        auth = Some(rt.auth_host_id)
                    }
                    "failed" | "needs-attention" | "stopped" => {
                        finish(
                            &state,
                            &app,
                            &lease,
                            if rt.status == "stopped" {
                                "cancelled"
                            } else {
                                "error"
                            },
                            json!({"code":rt.error_kind}),
                        );
                        return;
                    }
                    _ => {
                        update(&state, &app, &lease, "connecting", Value::Null, None);
                    }
                }
            } else if established || started.elapsed() > Duration::from_secs(2) {
                finish(&state, &app, &lease, "cancelled", Value::Null);
                return;
            }
        } else if let Some(run) = state.commands.list().into_iter().find(|v| v.id == resource) {
            executing = run.submitted;
            if run.active() && executing {
                update(
                    &state,
                    &app,
                    &lease,
                    "running",
                    json!({"phase":run.phase,"submitted":true}),
                    None,
                );
            }
            if run.phase == "verifying-host" {
                trust = run
                    .fingerprint
                    .map(|fp| (run.id.clone(), fp, run.verification_endpoint.clone()));
            } else if !run.active() {
                if run.error.as_deref() == Some("authentication") && !run.submitted {
                    auth = Some(run.auth_host_id);
                } else {
                    let fact = {
                        let c = state.config.lock().unwrap();
                        c.services
                            .iter()
                            .find(|s| s.id == run.service_id && s.revision == run.service_revision)
                            .map(|s| {
                                state.observations.view(
                                    s,
                                    &crate::service_control::identity(&r.route),
                                    crate::model::timestamp(),
                                )
                            })
                    };
                    let status = match run.phase.as_str() {
                        "succeeded" => "completed",
                        "cancelled" => "cancelled",
                        "timedOut" => "expired",
                        "unknown" => "unknown",
                        _ => "error",
                    };
                    let (stdout, stderr) = oneshot::service_output(&state.commands, &resource);
                    finish(
                        &state,
                        &app,
                        &lease,
                        status,
                        json!({"phase":run.phase,"code":run.error,"submitted":run.submitted,"exitCode":run.exit_code,"exitSignal":run.exit_signal,"stdout":stdout,"stderr":stderr,"status":fact.as_ref().map(|f|&f.status),"health":fact.as_ref().map(|f|&f.health),"steps":run.steps,"forwardId":run.workflow_rule_id,"forwardCreated":run.workflow_forward_created}),
                    );
                    return;
                }
            }
        }
        if let Some(failed_host) = auth {
            let hosts: Vec<_> = r
                .route
                .iter()
                .filter(|h| {
                    h.auth_method != AuthMethod::Agent
                        && (failed_host.as_ref().is_none_or(|id| *id == h.id)
                            || supplied.contains(&h.id))
                })
                .cloned()
                .collect();
            if hosts.is_empty() {
                finish(
                    &state,
                    &app,
                    &lease,
                    "error",
                    json!({"code":"authentication"}),
                );
            } else {
                auth_prompt(&state, &app, &lease, hosts);
            }
            return;
        }
        if let Some((run, fp, endpoint)) = trust {
            if verified.as_ref() != Some(&(run.clone(), fp.clone())) {
                verified = Some((run.clone(), fp.clone()));
                update(
                    &state,
                    &app,
                    &lease,
                    "waiting_for_trust",
                    Value::Null,
                    Some(
                        json!({"nonce":new_id(),"resource":resource,"run":run,"fingerprint":fp,"endpoint":endpoint}),
                    ),
                );
            }
        } else if verified.take().is_some() && !established {
            update(&state, &app, &lease, "connecting", Value::Null, None);
        }
        if !established && !executing && started.elapsed() >= TTL {
            finish(&state, &app, &lease, "expired", Value::Null);
            return;
        }
        tokio::select! {_=lease.cancel.cancelled()=>return,_=tokio::time::sleep(Duration::from_millis(150))=>{}}
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Response {
    id: String,
    nonce: String,
    secrets: BTreeMap<String, String>,
    remember: Vec<String>,
    cancel: bool,
}

#[tauri::command]
pub async fn agent_respond(
    state: State<'_, Arc<AppState>>,
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    response: Response,
) -> Result<(), String> {
    let Response {
        id,
        nonce,
        secrets,
        remember,
        cancel,
    } = response;
    crate::app::command_api::local(&window)?;
    if secrets.len() > 32 || secrets.values().any(|s| s.len() > 65536) {
        return Err("invalid_arguments".into());
    }
    let (lease, prompt) = {
        let mut req = state.agent_requests.lock().unwrap();
        let e = req.entries.get_mut(&id).ok_or("request_closed")?;
        let Work::Remote(j) = &mut e.work else {
            return Err("request_closed".into());
        };
        let p = j
            .prompt
            .as_ref()
            .filter(|p| p["nonce"] == nonce && e.when.elapsed() < TTL)
            .ok_or("request_closed")?
            .clone();
        let lease = Lease {
            attempt_id: if p.get("resource").is_some() {
                j.attempt_id.clone().ok_or("request_closed")?
            } else {
                new_id()
            },
            id: id.clone(),
            owner: e.owner.clone(),
            scope: j.scope.clone(),
            cancel: j.cancel.clone(),
        };
        if cancel || !lease.valid(&state) {
            e.finish(json!({"status":if cancel{"cancelled"}else{"denied"},"operationId":id}));
            drop(req);
            changed(&app);
            return Ok(());
        }
        if p.get("hosts").is_some() {
            let hosts = p["hosts"].as_array().ok_or("request_closed")?;
            if secrets
                .keys()
                .chain(&remember)
                .any(|id| !hosts.iter().any(|h| h["id"] == *id))
            {
                return Err("invalid_arguments".into());
            }
        }
        j.phase = "connecting";
        j.prompt = None;
        j.attempt_id = Some(lease.attempt_id.clone());
        (lease, p)
    };
    changed(&app);
    if let Some(resource) = prompt["resource"].as_str() {
        let result = crate::app::accept_host_key(
            &state,
            resource.into(),
            prompt["run"].as_str().ok_or("request_closed")?.into(),
            prompt["fingerprint"]
                .as_str()
                .ok_or("request_closed")?
                .into(),
            Some(&lease),
        );
        if result.is_err() {
            finish(
                &crate::app::state(&app),
                &app,
                &lease,
                "error",
                json!({"code":"trust_expired"}),
            );
        }
        return result;
    }
    tauri::async_runtime::spawn(attempt(
        state.inner().clone(),
        app,
        lease,
        secrets,
        remember,
        false,
    ));
    Ok(())
}
