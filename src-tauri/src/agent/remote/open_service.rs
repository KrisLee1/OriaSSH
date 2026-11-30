use super::*;
use crate::{
    commands::Service,
    model::{RuleIcon, Runtime, ServiceProtocol},
    proxy_browser::{self, Browser},
    service::{forwarded_url, linked_service_matches, DirectProtocol},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(in crate::app::agent) struct Endpoint {
    pub(super) forward: String,
    pub(super) service: Option<String>,
    pub(super) login: Option<String>,
    run_id: String,
    destination: Destination,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
enum Destination {
    Direct {
        url: String,
        vnc: bool,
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
            Destination::Direct { url, .. } => json!({"name":name,"serviceUrl":url}),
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
        let (endpoint, runtime) =
            listener(state, hosts, host, rule, profile, self.browser(), agent)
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
        let runtime = {
            let workers = state.workers.lock().await;
            let cfg = state.config.lock().unwrap();
            if state.allow_launch().is_ok()
                && lease.valid_config(state, &cfg)
                && workers
                    .get(&self.forward)
                    .is_some_and(|worker| !worker.cancel.is_cancelled())
            {
                cfg.agent_access.agents.get(&lease.owner).and_then(|agent| {
                    self.confirm(state, &cfg, &state.configured_hosts(&cfg), agent)
                        .ok()
                })
            } else {
                None
            }
        };
        let Some(runtime) = runtime else {
            finish(state, app, lease, "error", json!({"code":"scope_changed"}));
            return;
        };
        if lease.cancel.is_cancelled() {
            return;
        }
        let mut outcome = json!({"forwardId":self.forward,"serviceId":self.service});
        let result = match &self.destination {
            Destination::Direct { url, vnc } => {
                outcome["url"] = json!(url);
                crate::app::launch_forward_service(app, rule, url.clone(), *vnc, true)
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
            Ok(()) => finish(state, app, lease, "completed", outcome),
            Err(error) => {
                let code = match crate::native_message::key(&error).as_deref() {
                    Some("proxyBrowserMissing") => "proxy_browser_missing",
                    Some("proxyBrowserPlatform") => "proxy_browser_unsupported",
                    _ if self.browser().is_some() => "proxy_browser_failed",
                    _ => "open_service_failed",
                };
                finish(state, app, lease, "error", json!({"code":code}));
            }
        }
    }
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
    can_view: impl Fn(&Host) -> bool,
) -> Result<Target, String> {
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
            ForwardKind::L => linked_service_matches(&cfg.services, s, rule, host),
            _ => s.host_ids.contains(&host.id) && s.rule_ids.contains(&rule.id),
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
                .filter(|s| linked_service_matches(&cfg.services, s, rule, host));
            linked.next().filter(|_| linked.next().is_none())
        });
        match listener(state, hosts, host, rule, linked, browser, agent) {
            Ok((endpoint, _)) if available.is_none() => available = Some(endpoint),
            Ok(_) => return Err("ambiguous_forward".into()),
            Err(reason) if can_view(host) => error = reason,
            Err(_) => {}
        }
    }
    Ok(Target::OpenService(available.ok_or(error)?))
}

fn listener(
    state: &AppState,
    hosts: &[Host],
    host: &Host,
    rule: &Rule,
    service: Option<&Service>,
    browser: Option<Browser>,
    agent: &Agent,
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
    let mut configured = rule.clone();
    if !agent.managed_policy() {
        configured.resolve_host_login(host);
    }
    let active = state
        .runtime_rules
        .lock()
        .unwrap()
        .get(&rule.id)
        .filter(|r| {
            if agent.managed_policy() {
                crate::app::agent_forward_matches(&configured, r)
            } else {
                configured.same_connection(r)
            }
        })
        .cloned()
        .ok_or("scope_changed")?;
    let running = runtime
        .host_snapshot
        .as_ref()
        .ok_or("forward_not_listening")?;
    let mut frozen = runtime.jump_snapshots.clone();
    frozen.push(running.clone());
    let login = agent.managed_policy().then(|| running.login_id());
    let current = if agent.managed_policy() {
        let endpoint = agent.resolve_login(host, login.as_deref())?;
        if agent.ssh_mode_for(&endpoint, capability(browser)) == Mode::Deny {
            return Err("denied".into());
        }
        crate::service_control::identity(&resolved_route(agent, hosts, &endpoint)?)
    } else {
        read_route(hosts, host)?
    };
    if current != crate::service_control::identity(&frozen) {
        return Err("scope_changed".into());
    }
    if agent.managed_policy() {
        configured
            .login_identity_id
            .clone_from(&active.login_identity_id);
    }
    let destination = if let Some(browser) = browser {
        let address = proxy_browser::endpoint(&configured, &active, &runtime)
            .map_err(|_| "proxy_endpoint_unavailable")?;
        let url = service
            .map(|s| proxy_browser::service_url(rule, s))
            .transpose()
            .map_err(|_| "service_endpoint_unavailable")?;
        Destination::Proxy {
            browser,
            address,
            url,
        }
    } else {
        let protocol = match rule.service_protocol {
            Some(ServiceProtocol::Http) => DirectProtocol::Http,
            Some(ServiceProtocol::Https) => DirectProtocol::Https,
            Some(ServiceProtocol::Vnc) => DirectProtocol::Vnc,
            None => service
                .and_then(infer_protocol)
                .ok_or("service_protocol_required")?,
        };
        let url = forwarded_url(rule, running, &runtime, protocol).map_err(|error| {
            match crate::native_message::key(&error).as_deref() {
                Some("serviceRemoteLoopback") => "remote_loopback",
                Some("serviceHostChanged") => "scope_changed",
                _ => "service_endpoint_unavailable",
            }
        })?;
        Destination::Direct {
            url,
            vnc: protocol == DirectProtocol::Vnc,
        }
    };
    Ok((
        Endpoint {
            forward: rule.id.clone(),
            service: service.map(|s| s.id.clone()),
            login,
            run_id: runtime.run_id.clone(),
            destination,
        },
        runtime,
    ))
}

pub(super) fn infer_protocol(service: &Service) -> Option<DirectProtocol> {
    if let Some(protocol) = service.direct_protocol {
        return Some(protocol);
    }
    let name = service.name.to_ascii_lowercase();
    let icon = match &service.icon {
        Some(RuleIcon::Builtin(value)) => value.as_str(),
        _ => "",
    };
    let matches = |names: &[&str]| {
        names.contains(&icon)
            || name
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|word| names.contains(&word))
    };
    if service.category.as_deref() == Some("desktop") || matches(&["vnc", "tigervnc"]) {
        return Some(DirectProtocol::Vnc);
    }
    if matches(&[
        "postgres",
        "postgresql",
        "mysql",
        "mariadb",
        "mongo",
        "mongodb",
        "redis",
        "valkey",
    ]) || matches!(service.category.as_deref(), Some("databases" | "caches"))
        && !matches(&["elasticsearch"])
    {
        return None;
    }
    Some(if matches!(service.port, Some(443 | 8443)) {
        DirectProtocol::Https
    } else {
        DirectProtocol::Http
    })
}
