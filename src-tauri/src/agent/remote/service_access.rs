//! First-use review for opening a configured service. The choice and displayed
//! endpoint are re-resolved before recording consent or resuming the operation.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app::agent) struct Review {
    pub(in crate::app::agent) host: String,
    selected: Option<String>,
    accounts: BTreeMap<String, Choice>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Choice {
    key: String,
    policy: Option<String>,
    remember: bool,
    label: String,
    user: String,
    summary: Value,
}

// This authority is held only by the reviewed operation and its worker lease.
#[derive(Clone)]
pub(super) struct OnceAccount {
    host: String,
    login: String,
    policy: String,
}

impl Scope {
    pub(super) fn service_config<'a>(
        &self,
        cfg: &'a Config,
        hosts: &[Host],
        owner: &str,
    ) -> Result<std::borrow::Cow<'a, Config>, String> {
        let Some(once) = &self.service_once else {
            return Ok(std::borrow::Cow::Borrowed(cfg));
        };
        let mut next = cfg.clone();
        let host = hosts
            .iter()
            .find(|h| h.id == once.host)
            .ok_or("scope_changed")?;
        let agent = next.agent_access.agents.get_mut(owner).ok_or("denied")?;
        if !self.target.saved_endpoint(cfg, host)
            || !agent.needs_account_consent(host)
            || agent.host_policy_key(&host.id) != once.policy
        {
            return Err("scope_changed".into());
        }
        agent.prepare_first_access(host, Some(&once.login))?;
        Ok(std::borrow::Cow::Owned(next))
    }

    pub(super) fn resolve(
        &self,
        cfg: &Config,
        hosts: &[Host],
        owner: &str,
    ) -> Result<Resolved, String> {
        self.target.resolve(
            self.service_config(cfg, hosts, owner)?.as_ref(),
            hosts,
            owner,
        )
    }
}

impl Target {
    fn service_host<'a>(&'a self, cfg: &'a Config) -> Option<&'a str> {
        match self {
            Self::DirectService { host, .. } => Some(host),
            Self::StartOpen { forward, .. } => cfg
                .rules
                .iter()
                .find(|r| &r.id == forward)
                .map(|r| r.host_id.as_str()),
            Self::OpenService(endpoint)
                if endpoint.service.is_some() && endpoint.browser().is_none() =>
            {
                cfg.rules
                    .iter()
                    .find(|r| {
                        r.id == endpoint.forward
                            && r.kind == ForwardKind::L
                            && !external_listener(r)
                    })
                    .map(|r| r.host_id.as_str())
            }
            _ => None,
        }
    }

    fn saved_endpoint(&self, cfg: &Config, host: &Host) -> bool {
        let (id, forward) = match self {
            Self::DirectService {
                id, host: saved, ..
            } => {
                return saved == &host.id
                    && cfg
                        .services
                        .iter()
                        .any(|s| s.id == *id && s.owner_host() == Some(saved.as_str()))
            }
            Self::StartOpen {
                service, forward, ..
            } => (service, forward),
            Self::OpenService(endpoint) => match &endpoint.service {
                Some(id) if endpoint.browser().is_none() => (id, &endpoint.forward),
                _ => return false,
            },
            _ => return false,
        };
        cfg.rules
            .iter()
            .find(|r| r.id == *forward && r.host_id == host.id)
            .is_some_and(|rule| {
                cfg.services
                    .iter()
                    .find(|s| s.id == *id)
                    .is_some_and(|s| open_service::saved_service_forward(s, rule, host))
            })
    }

    fn service_login_target(&self, selected: &str) -> Self {
        let mut selected_target = self.clone();
        match &mut selected_target {
            Self::DirectService { login, .. } | Self::StartOpen { login, .. } => {
                *login = Some(selected.to_owned())
            }
            _ => {} // A live listener already carries the account from its worker.
        }
        selected_target
    }
}

pub(super) fn remembered(target: &Target, cfg: &Config, agent: &Agent, route: &[Host]) -> bool {
    let Some(host) = route.last() else {
        return false;
    };
    target.saved_endpoint(cfg, host)
        && agent.can_remember_services_for_account(host)
        && agent.service_route(host) == Some(crate::service_control::identity(route).as_str())
        && agent.service_rememberable(host, matches!(target, Target::StartOpen { .. }))
}

fn review(
    cfg: &Config,
    hosts: &[Host],
    owner: &str,
    target: &Target,
    host: &Host,
) -> Result<Review, String> {
    let agent = &cfg.agent_access.agents[owner];
    if let Target::DirectService { id, login, .. } = target {
        let service = cfg.services.iter().find(|s| s.id == *id).ok_or("denied")?;
        service_login(service, &host.id, login.as_ref(), false)?;
    }
    let explicit = target.account_for_host(cfg, &host.id);
    let first = agent.needs_account_consent(host);
    let preferred = if let Some(id) = explicit {
        Some(id.to_owned())
    } else if !first {
        match agent.resolve_login(host, None) {
            Ok(endpoint) => Some(endpoint.login_id()),
            Err(e) if e == "account_selection_required" => None,
            Err(e) => return Err(e),
        }
    } else {
        None
    };
    let mut accounts = BTreeMap::new();
    let mut last_error = "account_not_allowed".to_owned();
    for login in
        draft::login_choices(host).filter(|l| preferred.as_ref().is_none_or(|id| *id == l.id))
    {
        let selected = target.service_login_target(&login.id);
        let mut preview = cfg.clone();
        let actor = preview.agent_access.agents.get_mut(owner).ok_or("denied")?;
        if first {
            actor.prepare_first_access(host, Some(&login.id))?;
        }
        let resolved = match selected.resolve(&preview, hosts, owner) {
            Ok(r) => r,
            Err(error) => {
                last_error = error;
                continue;
            }
        };
        let endpoint = resolved.route.last().ok_or("denied")?;
        if endpoint.login_id() != login.id {
            continue;
        }
        let actor = &preview.agent_access.agents[owner];
        let remember = actor
            .service_rememberable(endpoint, matches!(selected, Target::StartOpen { .. }))
            && (first || actor.can_remember_services_for_account(endpoint));
        accounts.insert(
            login.id,
            Choice {
                key: resolved.key,
                policy: resolved.policy_key,
                remember,
                label: login.label.into(),
                user: login.user.into(),
                summary: resolved.summary,
            },
        );
    }
    if accounts.is_empty() {
        return Err(last_error);
    }
    let selected = (accounts.len() == 1).then(|| accounts.keys().next().unwrap().clone());
    Ok(Review {
        host: host.id.clone(),
        accounts,
        selected,
    })
}

impl Review {
    pub(in crate::app::agent) fn pending(&self, id: &str, agent: &Agent, host: &Host) -> Value {
        let preferred = self.selected.as_ref().and_then(|id| self.accounts.get(id));
        let first = preferred.unwrap_or_else(|| self.accounts.values().next().unwrap());
        let resource = &first.summary["runtime"]["resource"];
        let choices:Vec<_> = self.accounts.iter().map(|(login,c)|json!({"id":login,"label":c.label,"user":c.user,"canRemember":c.remember})).collect();
        let route = first.summary["runtime"]["route"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        json!({"id":id,"kind":"hosts","name":agent.name,"canRemember":self.accounts.values().any(|c|c.remember),
            "fixedHosts":true,"operationCapability":Capability::OpenService,"serviceConsent":resource,
            "summary":preferred.map(|choice| &choice.summary),"candidates":[{"id":host.id,"name":host.name,"address":host.address,"port":host.port,
            "user":preferred.map(|c|&c.user),"jumps":&route[..route.len().saturating_sub(1)],"selectedLogin":self.selected,"accountChoices":choices}]})
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::app::agent) fn decide(
        &self,
        state: &AppState,
        cfg: &mut Config,
        req: &mut Requests,
        owner: &str,
        id: &str,
        target: &Target,
        decision: Decision,
        selected: BTreeSet<String>,
        accounts: BTreeMap<String, String>,
    ) -> Result<bool, String> {
        if matches!(decision, Decision::Deny) {
            req.entry(owner, id)?.deny(id);
            return Ok(false);
        }
        if selected != BTreeSet::from([self.host.clone()])
            || accounts.keys().any(|id| id != &self.host)
            || matches!(decision, Decision::AlwaysAllHosts)
        {
            return Err("select_hosts".into());
        }
        let hosts = state.configured_hosts(cfg);
        let host = hosts
            .iter()
            .find(|h| h.id == self.host && managed(cfg, h))
            .ok_or("scope_changed")?;
        if review(cfg, &hosts, owner, target, host).as_ref() != Ok(self) {
            return Err("scope_changed".into());
        }
        let login = accounts
            .get(&self.host)
            .or(self.selected.as_ref())
            .ok_or("account_selection_required")?;
        let choice = self.accounts.get(login).ok_or("scope_changed")?;
        let always = matches!(decision, Decision::Always);
        if always && !choice.remember {
            return Err("once_required".into());
        }
        let target = target.service_login_target(login);
        let mut next = cfg.clone();
        let actor = next.agent_access.agents.get_mut(owner).ok_or("denied")?;
        let once = (!always && actor.needs_account_consent(host)).then(|| OnceAccount {
            host: host.id.clone(),
            login: login.clone(),
            policy: actor.host_policy_key(&host.id),
        });
        if always {
            actor.remember_service_account(host, login, &hosts)?;
        } else if once.is_some() {
            actor.prepare_first_access(host, Some(login))?;
        }
        if target.review_key(&next, &hosts, owner).as_ref() != Ok(&choice.key) {
            return Err("scope_changed".into());
        }
        if always {
            next.agent_access.revision += 1;
            state.persist(&next)?;
            *cfg = next.clone();
        }
        let result =
            request_with_id(req, owner, &next, &hosts, target, Some(id)).and_then(|receipt| {
                if receipt["operationId"] != id {
                    return Err("operation_in_progress".into());
                }
                let entry = req.entry(owner, id)?;
                let Work::Remote(job) = &mut entry.work else {
                    return Err("scope_changed".into());
                };
                if entry.waiting {
                    job.approve(state, &mut next, owner, Decision::Once)?;
                    entry.waiting = false;
                }
                job.scope.service_once = once;
                Ok(())
            });
        if let Err(code) = result {
            req.entry(owner, id)?
                .finish(json!({"status":"error","operationId":id,"code":code}));
        }
        Ok(always)
    }
}

pub(super) fn request(
    req: &mut Requests,
    owner: &str,
    cfg: &Config,
    hosts: &[Host],
    target: &Target,
) -> Result<Option<Value>, String> {
    let agent = &cfg.agent_access.agents[owner];
    let Some(host_id) = target.service_host(cfg).filter(|_| agent.managed_policy()) else {
        return Ok(None);
    };
    let host = hosts
        .iter()
        .find(|h| h.id == host_id && managed(cfg, h) && agent.host_visibility(h) != Mode::Deny)
        .ok_or("denied")?;
    if !target.saved_endpoint(cfg, host) {
        return Ok(None);
    }
    // Keep the ordinary fast path, including its checks for existing approved routes.
    if let Ok(r) = target.resolve(cfg, hosts, owner) {
        if r.automatic
            && (req.can_disclose(owner, agent, host) || remembered(target, cfg, agent, &r.route))
        {
            return request_with_id(req, owner, cfg, hosts, target.clone(), None).map(Some);
        }
    }
    let reviewed = review(cfg, hosts, owner, target, host).map_err(|code| {
        if req.can_disclose(owner, agent, host) {
            code
        } else {
            "denied".into()
        }
    })?;
    permissions::request_service_hosts(req, owner, cfg, hosts, target.clone(), reviewed).map(Some)
}
