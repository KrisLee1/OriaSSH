use super::*;
use crate::{
    commands::Service,
    model::Runtime,
    proxy_browser::{self, Browser},
    service::{direct_protocol, forwarded_url, linked_service_matches, DirectProtocol},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(in crate::app::agent) struct Endpoint {
    pub(super) forward: String,
    pub(super) service: Option<String>,
    pub(super) login: Option<String>,
    explicit_vnc: bool,
    run_id: String,
    destination: Destination,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
enum Destination {
    Direct {
        url: String,
        protocol: DirectProtocol,
    },
    Proxy {
        browser: Browser,
        address: String,
        url: Option<String>,
    },
}

impl Endpoint {
    pub(super) fn belongs_to(&self, attempt: &str) -> bool {
        self.run_id.starts_with(&format!("agent:{attempt}:"))
    }

    pub(super) fn browser(&self) -> Option<Browser> {
        match self.destination {
            Destination::Direct { .. } => None,
            Destination::Proxy { browser, .. } => Some(browser),
        }
    }

    pub(super) fn capability(&self) -> Capability {
        capability(self.browser())
    }

    pub(super) fn detail(&self, name: &str) -> Value {
        match &self.destination {
            Destination::Direct { url, protocol } => {
                json!({"name":name,"serviceUrl":url,"protocol":protocol,"client":protocol.agent_client()})
            }
            Destination::Proxy {
                browser,
                address,
                url,
            } => {
                json!({"name":name,"serviceUrl":url,"proxyAddress":address,"proxyBrowser":browser.name()})
            }
        }
    }

    pub(super) fn confirm(
        &self,
        state: &AppState,
        cfg: &Config,
        hosts: &[Host],
        agent: &Agent,
    ) -> Result<Runtime, String> {
        let rule = cfg
            .rules
            .iter()
            .find(|r| r.id == self.forward)
            .ok_or("scope_changed")?;
        let host = hosts
            .iter()
            .find(|h| h.id == rule.host_id)
            .ok_or("scope_changed")?;
        let profile = self
            .service
            .as_ref()
            .and_then(|id| cfg.services.iter().find(|s| &s.id == id));
        if self.service.is_some() && profile.is_none() {
            return Err("scope_changed".into());
        }
        let (endpoint, runtime) = listener(
            state,
            &cfg.rules,
            hosts,
            host,
            rule,
            profile,
            self.browser(),
            self.explicit_vnc,
            agent,
            false,
        )
        .map_err(|_| "scope_changed")?;
        (endpoint == *self)
            .then_some(runtime)
            .ok_or_else(|| "scope_changed".into())
    }

    pub(super) async fn open(
        &self,
        state: &AppState,
        app: &tauri::AppHandle,
        lease: &Lease,
        rule: &Rule,
    ) {
        match self.launch(state, app, lease, rule).await {
            Ok(result) => finish(state, app, lease, "completed", result),
            Err(code) => finish(state, app, lease, "error", json!({"code":code})),
        }
    }

    async fn launch(
        &self,
        state: &AppState,
        app: &tauri::AppHandle,
        lease: &Lease,
        rule: &Rule,
    ) -> Result<Value, String> {
        let workers = state.workers.lock().await;
        let runtime = {
            let cfg = state.config.lock().unwrap();
            if state.allow_launch().is_err()
                || !lease.valid_config(state, &cfg)
                || !workers
                    .get(&self.forward)
                    .is_some_and(|worker| !worker.cancel.is_cancelled())
            {
                return Err("scope_changed".into());
            }
            let hosts = state.configured_hosts(&cfg);
            let scoped = lease.scope.service_config(&cfg, &hosts, &lease.owner)?;
            let agent = scoped
                .agent_access
                .agents
                .get(&lease.owner)
                .ok_or("denied")?;
            self.confirm(state, &scoped, &hosts, agent)?
        };
        if lease.cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        let mut outcome = json!({"forwardId":self.forward,"serviceId":self.service});
        let result = match &self.destination {
            Destination::Direct { url, protocol } => {
                outcome["url"] = json!(url);
                outcome["protocol"] = json!(protocol);
                outcome["client"] = json!(protocol.agent_client());
                crate::app::launch_forward_service(
                    app,
                    rule,
                    url.clone(),
                    *protocol == DirectProtocol::Vnc,
                    true,
                )
            }
            Destination::Proxy {
                browser,
                address,
                url,
            } => {
                outcome["url"] = json!(url);
                outcome["browser"] = json!(browser);
                outcome["proxy"] = json!(address);
                state
                    .path
                    .parent()
                    .ok_or_else(|| "proxy_browser_failed".to_string())
                    .and_then(|directory| {
                        proxy_browser::launch(
                            directory,
                            &runtime,
                            address,
                            *browser,
                            url.as_deref(),
                        )
                    })
            }
        };
        match result {
            Ok(()) => Ok(outcome),
            Err(error) => {
                let code = match crate::native_message::key(&error).as_deref() {
                    Some("proxyBrowserMissing") => "proxy_browser_missing",
                    Some("proxyBrowserPlatform") => "proxy_browser_unsupported",
                    _ if self.browser().is_some() => "proxy_browser_failed",
                    _ => "open_service_failed",
                };
                Err(code.to_string())
            }
        }
    }
}

pub(in crate::app::agent) fn saved_service_forward(
    service: &Service,
    rule: &Rule,
    host: &Host,
) -> bool {
    rule.kind == ForwardKind::L
        && rule.no_remote_command
        && !external_listener(rule)
        && (rule.target_host.eq_ignore_ascii_case(&host.address)
            || rule.target_host.eq_ignore_ascii_case("localhost")
            || rule
                .target_host
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback()))
        && service.port == Some(rule.target_port)
        && linked_service_matches(service, rule, host)
}

pub(super) fn start_resources<'a>(
    cfg: &'a Config,
    hosts: &[Host],
    service: &str,
    forward: &str,
) -> Result<(&'a Rule, &'a Service, DirectProtocol), String> {
    let rule = cfg.rules.iter().find(|r| r.id == forward).ok_or("denied")?;
    let host = hosts
        .iter()
        .find(|h| h.id == rule.host_id && managed(cfg, h))
        .ok_or("denied")?;
    let profile = cfg
        .services
        .iter()
        .find(|s| s.id == service && saved_service_forward(s, rule, host))
        .ok_or("denied")?;
    let protocol = rule
        .service_protocol
        .map(Into::into)
        .or_else(|| direct_protocol(profile, &cfg.rules, &host.id))
        .ok_or("service_protocol_required")?;
    Ok((rule, profile, protocol))
}

#[allow(clippy::too_many_arguments)]
pub(in crate::app::agent) fn select_start(
    state: &AppState,
    cfg: &Config,
    hosts: &[Host],
    agent: &Agent,
    service: String,
    forward: Option<String>,
    login: Option<String>,
    can_view: impl Fn(&Host) -> bool,
) -> Result<Target, String> {
    let profile = cfg
        .services
        .iter()
        .find(|s| s.id == service)
        .ok_or("denied")?;
    // Hidden resources can still be requested by ID, but only the desktop may see their details.
    let owner = profile.owner_host().ok_or("denied")?;
    let visible = hosts
        .iter()
        .find(|h| h.id == owner && managed(cfg, h))
        .is_some_and(&can_view);
    let reason = |code: &str| {
        if visible {
            code.to_owned()
        } else {
            "denied".to_owned()
        }
    };
    let mut candidates = cfg.rules.iter().filter_map(|rule| {
        if forward.as_ref().is_some_and(|id| *id != rule.id) {
            return None;
        }
        let host = hosts.iter().find(|h| {
            h.id == rule.host_id && managed(cfg, h) && agent.host_visibility(h) != Mode::Deny
        })?;
        saved_service_forward(profile, rule, host).then_some((rule, host))
    });
    let (rule, host) = candidates
        .next()
        .ok_or_else(|| reason("service_forward_required"))?;
    if candidates.next().is_some() {
        return Err(reason("ambiguous_forward"));
    }
    let runtime = state.runtimes.lock().unwrap().get(&rule.id).cloned();
    if let Some(rt) = runtime.filter(|rt| rt.status == "listening") {
        let running = rt
            .host_snapshot
            .as_ref()
            .ok_or_else(|| reason("scope_changed"))?
            .login_id();
        if login.as_ref().is_some_and(|id| *id != running) {
            return Err(reason("forward_account_mismatch"));
        }
        let (endpoint, _) = listener(
            state,
            &cfg.rules,
            hosts,
            host,
            rule,
            Some(profile),
            None,
            false,
            agent,
            true,
        )
        .map_err(|error| reason(&error))?;
        return Ok(Target::OpenService(endpoint));
    }
    Ok(Target::StartOpen {
        service,
        forward: rule.id.clone(),
        login,
    })
}

pub(super) async fn open_started_service(
    state: &AppState,
    app: &tauri::AppHandle,
    lease: &Lease,
    service: &str,
    rule: &Rule,
    run_id: &str,
) -> Result<Value, String> {
    let endpoint = {
        let cfg = state.config.lock().unwrap();
        let hosts = state.configured_hosts(&cfg);
        let scoped = lease.scope.service_config(&cfg, &hosts, &lease.owner)?;
        let (saved, profile, _) = start_resources(&scoped, &hosts, service, &rule.id)?;
        let host = hosts
            .iter()
            .find(|h| h.id == saved.host_id)
            .ok_or("scope_changed")?;
        let agent = scoped
            .agent_access
            .agents
            .get(&lease.owner)
            .ok_or("denied")?;
        listener(
            state,
            &cfg.rules,
            &hosts,
            host,
            saved,
            Some(profile),
            None,
            false,
            agent,
            false,
        )?
        .0
    };
    if endpoint.run_id != run_id || !endpoint.belongs_to(&lease.attempt_id) {
        return Err("scope_changed".into());
    }
    endpoint.launch(state, app, lease, rule).await
}

fn capability(browser: Option<Browser>) -> Capability {
    if browser.is_some() {
        Capability::OpenProxyBrowser
    } else {
        Capability::OpenService
    }
}

#[allow(clippy::too_many_arguments)]
pub(in crate::app::agent) fn select(
    state: &AppState,
    cfg: &Config,
    hosts: &[Host],
    agent: &Agent,
    service: Option<&str>,
    forward: Option<&str>,
    browser: Option<Browser>,
    explicit_vnc: bool,
    can_view: impl Fn(&Host) -> bool,
) -> Result<Target, String> {
    if explicit_vnc && (forward.is_none() || service.is_some() || browser.is_some()) {
        return Err("invalid_arguments".into());
    }
    let profile = service
        .map(|id| cfg.services.iter().find(|s| s.id == id).ok_or("denied"))
        .transpose()?;
    if profile.is_none() && forward.is_none() {
        return Err("invalid_arguments".into());
    }
    let mut available = None;
    let mut error = "denied".to_string();
    for rule in &cfg.rules {
        if forward.is_some_and(|id| rule.id != id) {
            continue;
        }
        let Some(host) = hosts.iter().find(|h| {
            h.id == rule.host_id
                && managed(cfg, h)
                && agent.host_visibility(h) != Mode::Deny
                && (agent.managed_policy()
                    || agent.workspace_request_mode(h, capability(browser)) != Mode::Deny)
        }) else {
            continue;
        };
        if (rule.kind == ForwardKind::D) != browser.is_some() {
            if forward.is_some() && can_view(host) {
                error = if browser.is_some() {
                    "dynamic_forward_required"
                } else {
                    "proxy_browser_required"
                }
                .into();
            }
            continue;
        }
        if profile.is_some_and(|s| !match rule.kind {
            ForwardKind::L => linked_service_matches(s, rule, host),
            _ => s.owner_host() == Some(host.id.as_str()) && s.rule_ids.contains(&rule.id),
        }) {
            continue;
        }
        let linked = profile.or_else(|| {
            if rule.service_protocol.is_some() || rule.kind != ForwardKind::L {
                return None;
            }
            let mut linked = cfg
                .services
                .iter()
                .filter(|s| linked_service_matches(s, rule, host));
            linked.next().filter(|_| linked.next().is_none())
        });
        match listener(
            state,
            &cfg.rules,
            hosts,
            host,
            rule,
            linked,
            browser,
            explicit_vnc,
            agent,
            profile.is_some_and(|profile| saved_service_forward(profile, rule, host)),
        ) {
            Ok((endpoint, _)) if available.is_none() => available = Some(endpoint),
            Ok(_) => return Err("ambiguous_forward".into()),
            Err(reason) if can_view(host) => error = reason,
            Err(_) => {}
        }
    }
    Ok(Target::OpenService(available.ok_or(error)?))
}

#[allow(clippy::too_many_arguments)]
fn listener(
    state: &AppState,
    rules: &[Rule],
    hosts: &[Host],
    host: &Host,
    rule: &Rule,
    service: Option<&Service>,
    browser: Option<Browser>,
    explicit_vnc: bool,
    agent: &Agent,
    preview_access: bool,
) -> Result<(Endpoint, Runtime), String> {
    let runtime = state
        .runtimes
        .lock()
        .unwrap()
        .get(&rule.id)
        .cloned()
        .filter(|r| {
            r.status == "listening"
                && (rule.kind == ForwardKind::R || r.bound_port.is_some_and(|port| port != 0))
        })
        .ok_or("forward_not_listening")?;
    if !state
        .generations
        .lock()
        .unwrap()
        .get(&rule.id)
        .is_some_and(|id| id == &runtime.run_id)
    {
        return Err("forward_not_listening".into());
    }
    let running = runtime
        .host_snapshot
        .as_ref()
        .ok_or("forward_not_listening")?;
    let login = forward_runtime_login(agent, &runtime);
    let mut configured = rule.clone();
    if let Some(id) = &login {
        configured.login_identity_id = Some(id.clone());
    } else {
        configured.resolve_host_login(host);
    }
    let active = state
        .runtime_rules
        .lock()
        .unwrap()
        .get(&rule.id)
        .filter(|r| configured.same_connection(r))
        .cloned()
        .ok_or("scope_changed")?;
    // Admission still goes through the desktop. This preview only identifies the saved
    // service and the live listener for the account that the desktop will review.
    let mut preview;
    let agent = if preview_access && agent.needs_account_consent(host) {
        preview = agent.clone();
        preview.prepare_first_access(host, login.as_deref())?;
        &preview
    } else {
        agent
    };
    let endpoint = agent.resolve_login(host, login.as_deref())?;
    if agent.managed_policy() && agent.ssh_mode_for(&endpoint, capability(browser)) == Mode::Deny {
        return Err("denied".into());
    }
    let mut frozen = runtime.jump_snapshots.clone();
    frozen.push(running.clone());
    let current = crate::service_control::identity(&resolved_route(agent, hosts, &endpoint)?);
    if current != crate::service_control::identity(&frozen) {
        return Err("scope_changed".into());
    }
    let destination = if let Some(browser) = browser {
        let address = proxy_browser::endpoint(&configured, &active, &runtime)
            .map_err(|_| "proxy_endpoint_unavailable")?;
        let url = service
            .map(|s| proxy_browser::service_url(rule, s, rules))
            .transpose()
            .map_err(|error| match error.as_str() {
                "serviceProxyWebOnly" => "proxy_web_only",
                _ => "service_endpoint_unavailable",
            })?;
        Destination::Proxy {
            browser,
            address,
            url,
        }
    } else {
        let protocol = match rule.service_protocol {
            Some(saved) => saved.into(),
            None => match service {
                Some(service) => {
                    direct_protocol(service, rules, &host.id).ok_or("service_protocol_required")?
                }
                None if explicit_vnc => DirectProtocol::Vnc,
                None => return Err("service_protocol_required".into()),
            },
        };
        if explicit_vnc && protocol != DirectProtocol::Vnc {
            return Err("vnc_protocol_mismatch".into());
        }
        let url = forwarded_url(rule, running, &runtime, protocol).map_err(|error| {
            match crate::native_message::key(&error).as_deref() {
                Some("serviceRemoteLoopback") => "remote_loopback",
                Some("serviceHostChanged") => "scope_changed",
                _ => "service_endpoint_unavailable",
            }
        })?;
        Destination::Direct { url, protocol }
    };
    Ok((
        Endpoint {
            forward: rule.id.clone(),
            service: service.map(|s| s.id.clone()),
            login,
            explicit_vnc,
            run_id: runtime.run_id.clone(),
            destination,
        },
        runtime,
    ))
}
