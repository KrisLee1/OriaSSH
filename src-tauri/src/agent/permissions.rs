//! Preset defaults and the consent boundary for using workspace SSH hosts.
use super::*;
use crate::model::Rule;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Preset {
    Prompt,
    HighRisk,
    ReadOnly,
    Full,
}

impl Preset {
    fn mode(self, cap: Capability) -> Mode {
        use Capability::*;
        match (self, cap) {
            (Self::Prompt, _) => Mode::Ask,
            (Self::ReadOnly, FileRead | TerminalRead | Query) => Mode::Allow,
            (Self::ReadOnly, _) => Mode::Deny,
            (_, ExecRisk | TerminalExecute) => Mode::Ask,
            (Self::HighRisk, Delete | FileDelete | TerminalRead | TerminalSend | RunRemote) => {
                Mode::Ask
            }
            (Self::HighRisk, ServiceCommands | Relay | Upload | Download) => Mode::Ask,
            _ => Mode::Allow,
        }
    }
}

// A settings confirmation covers the listeners and destinations configured when the user grants access.
pub(super) fn exposed_capability(rule: &Rule) -> Option<Capability> {
    use crate::model::ForwardKind;
    if rule.auto_connect || !rule.no_remote_command {
        return None;
    }
    match rule.kind {
        ForwardKind::R => Some(Capability::RunRemote),
        ForwardKind::L
            if !rule
                .bind_address
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback()) =>
        {
            Some(Capability::RunLocal)
        }
        _ => None,
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct AccountScope {
    pub(super) default_login: Option<String>,
    pub(super) accounts: BTreeMap<String, AccountPolicy>,
}

#[derive(Clone, Debug)]
pub(super) struct TemporaryAccount {
    scope: AccountScope,
    expires: Instant,
    projects: Vec<tokio_util::sync::CancellationToken>,
}

impl TemporaryAccount {
    fn active(&self) -> bool {
        Instant::now() < self.expires || self.projects.iter().any(|job| !job.is_cancelled())
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct AccountPolicy {
    pub(super) user: String,
    pub(super) mode: Mode,
    pub(super) transit: bool,
    pub(super) grant: HostGrant,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) managed_route: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) service_access: Option<String>,
    // The first service review creates an Ask account without an explicit desktop Ask rule.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) service_created: bool,
    pub(super) fixed_commands: Vec<Vec<String>>,
    pub(super) service_actions: BTreeMap<String, BTreeMap<String, ServiceActionRule>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct ServiceActionRule {
    pub(super) mode: Mode,
    pub(super) revision: String,
}

fn managed_mode(preset: Preset, cap: Capability) -> Mode {
    use Capability::*;
    match (preset, cap) {
        (Preset::Full, _) => Mode::Allow,
        (Preset::Prompt, _) => Mode::Ask,
        (Preset::ReadOnly, FileRead | TerminalRead | Query | Exec | ThemeRead) => Mode::Allow,
        (Preset::ReadOnly, _) => Mode::Deny,
        (
            Preset::HighRisk,
            Delete | ThemeDelete | FileDelete | ExecRisk | TerminalExecute | TerminalAttach
            | RunRemote | ServiceCommands,
        ) => Mode::Ask,
        (Preset::HighRisk, _) => Mode::Allow,
    }
}

impl Agent {
    pub(super) fn new(name: String) -> Self {
        Self {
            name,
            preset: Some(Preset::HighRisk),
            software_preset: Some(Preset::HighRisk),
            ssh_preset: Some(Preset::HighRisk),
            local_access: initial_local_access(),
            ..Self::default()
        }
    }

    pub(super) fn local_operation_mode(&self, cap: Capability) -> Mode {
        if !LOCAL_CAPS.contains(&cap) {
            return Mode::Deny;
        }
        self.local_modes
            .get(&cap)
            .copied()
            .unwrap_or_else(|| managed_mode(self.local_preset.unwrap_or(Preset::HighRisk), cap))
    }

    pub(super) fn local_mode(&self, cap: Capability) -> Mode {
        self.local_access.min(self.local_operation_mode(cap))
    }

    pub(super) fn local_capabilities(&self) -> Value {
        json!({
            "host":LOCAL_TARGET,"access":self.local_access,"preset":self.local_preset.unwrap_or(Preset::HighRisk),
            "modes":LOCAL_CAPS.map(|cap|(cap,self.local_mode(cap))).into_iter().collect::<BTreeMap<_,_>>(),
            "fixedCommands": self.local_fixed_commands.iter().map(|argv| {
                json!({"argv": argv, "mode": self.local_mode(Capability::Exec)})
            }).collect::<Vec<_>>(),
        })
    }

    pub(super) fn managed_policy(&self) -> bool {
        self.software_preset.is_some() || self.ssh_preset.is_some()
    }

    pub(super) fn default_preset(&self) -> Option<Preset> {
        let software = self.software_preset?;
        let ssh = self.ssh_preset?;
        let local = self.local_preset.unwrap_or(Preset::HighRisk);
        (software == ssh && ssh == local).then_some(software)
    }

    pub(super) fn activate_policy(&mut self) {
        self.preset.get_or_insert(Preset::HighRisk);
        let baseline = self.preset.unwrap_or(Preset::HighRisk);
        self.software_preset.get_or_insert(baseline);
        self.ssh_preset.get_or_insert(baseline);
    }

    pub(super) fn ssh_preset_for(&self, host: &Host) -> Option<Preset> {
        if !self.managed_policy() {
            return self.preset;
        }
        (!self.unified_ssh)
            .then(|| self.host_presets.get(&host.id).copied())
            .flatten()
            .or(self.ssh_preset)
    }

    fn login_scope(&self, host: &str) -> Option<&AccountScope> {
        self.account_policies.get(host).or_else(|| {
            self.temporary_accounts
                .get(host)
                .filter(|grant| grant.active())
                .map(|grant| &grant.scope)
        })
    }

    fn approve_temporary_account(
        &mut self,
        host: &Host,
        login: Option<&str>,
    ) -> Result<(), String> {
        self.prepare_first_access(host, login)?;
        let mut scope = self
            .account_policies
            .remove(&host.id)
            .ok_or("unknown_host")?;
        for account in scope.accounts.values_mut() {
            account.mode = Mode::Ask;
        }
        self.temporary_accounts.retain(|_, grant| grant.active());
        let grant = self
            .temporary_accounts
            .entry(host.id.clone())
            .or_insert_with(|| TemporaryAccount {
                scope: scope.clone(),
                expires: Instant::now(),
                projects: Vec::new(),
            });
        if grant.scope.default_login != scope.default_login {
            grant.projects.clear();
        }
        grant.scope = scope;
        grant.expires = Instant::now() + TTL;
        Ok(())
    }

    pub(super) fn retain_project_account(
        &mut self,
        host: &str,
        job: &tokio_util::sync::CancellationToken,
    ) {
        if let Some(grant) = self.temporary_accounts.get_mut(host).filter(|g| g.active()) {
            grant.projects.retain(|job| !job.is_cancelled());
            grant.projects.push(job.clone());
        }
    }

    fn account(&self, host: &Host) -> Option<&AccountPolicy> {
        self.login_scope(&host.id)?
            .accounts
            .get(&host.login_id())
            .filter(|account| account.user == host.user)
    }

    pub(super) fn account_mode(&self, host: &Host) -> Mode {
        if !self.managed_policy() {
            return Mode::Allow;
        }
        if self.account_managed(host) {
            return Mode::Allow;
        }
        self.account(host)
            .map_or(Mode::Deny, |account| account.mode)
    }

    pub(super) fn account_grant(&self, host: &Host) -> Option<&HostGrant> {
        self.account(host)
            .filter(|account| account.mode != Mode::Deny)
            .map(|a| &a.grant)
    }

    pub(super) fn account_grant_mut(&mut self, host: &Host) -> Option<&mut HostGrant> {
        self.account_policies
            .get_mut(&host.id)?
            .accounts
            .get_mut(&host.login_id())
            .filter(|a| a.user == host.user && a.mode != Mode::Deny)
            .map(|a| &mut a.grant)
    }

    pub(super) fn resolve_login(
        &self,
        host: &Host,
        requested: Option<&str>,
    ) -> Result<Host, String> {
        if !self.managed_policy() {
            return requested.map_or_else(|| host.default_login(), |id| host.login(Some(id)));
        }
        let scope = self.login_scope(&host.id).ok_or("account_not_allowed")?;
        if let Some(id) = requested.or(scope.default_login.as_deref()) {
            let account = scope.accounts.get(id).ok_or("account_not_allowed")?;
            return Self::resolve_target_account(host, id, account);
        }
        let mut eligible = scope
            .accounts
            .iter()
            .filter_map(|(id, account)| Self::resolve_target_account(host, id, account).ok());
        let endpoint = eligible.next().ok_or("account_not_allowed")?;
        if eligible.next().is_some() {
            return Err("account_selection_required".into());
        }
        Ok(endpoint)
    }

    fn resolve_target_account(
        host: &Host,
        id: &str,
        account: &AccountPolicy,
    ) -> Result<Host, String> {
        if account.transit {
            return Err("account_not_allowed".into());
        }
        Self::resolve_account(host, id, account)
    }

    fn resolve_account(host: &Host, id: &str, account: &AccountPolicy) -> Result<Host, String> {
        let resolved = host.login(Some(id)).map_err(|_| "account_not_allowed")?;
        if resolved.login_id() != id || resolved.user != account.user || account.mode == Mode::Deny
        {
            return Err("account_not_allowed".into());
        }
        Ok(resolved)
    }

    pub(super) fn resolve_transit(&self, host: &Host) -> Result<Host, String> {
        if !self.managed_policy() {
            return Ok(host.clone());
        }
        let scope = self
            .account_policies
            .get(&host.id)
            .ok_or("transit_account_not_allowed")?;
        let allowed = |a: &AccountPolicy| a.transit && a.mode == Mode::Allow;
        let preferred = scope
            .default_login
            .as_deref()
            .filter(|id| scope.accounts.get(*id).is_some_and(allowed));
        if let Some(id) = preferred {
            return Self::resolve_account(host, id, &scope.accounts[id]);
        }
        let mut transit = scope
            .accounts
            .iter()
            .filter(|(_, account)| allowed(account))
            .filter_map(|(id, account)| Self::resolve_account(host, id, account).ok());
        match (transit.next(), transit.next()) {
            (Some(endpoint), None) => Ok(endpoint),
            _ => Err("transit_account_not_allowed".into()),
        }
    }

    pub(super) fn validate_route_accounts(&self, route: &[Host]) -> Result<(), String> {
        if !self.managed_policy() {
            return Ok(());
        }
        let (target, hops) = route.split_last().ok_or("route_unavailable")?;
        if self.host_visibility(target) == Mode::Deny
            || !self
                .account(target)
                .is_some_and(|a| a.mode != Mode::Deny && !a.transit)
            || !hops.iter().all(|hop| {
                self.host_visibility(hop) != Mode::Deny
                    && self
                        .account(hop)
                        .is_some_and(|a| a.transit && a.mode == Mode::Allow)
            })
        {
            return Err("account_not_allowed".into());
        }
        if self
            .account(target)
            .and_then(|account| account.managed_route.as_deref())
            .is_some_and(|approved| approved != crate::service_control::identity(route))
        {
            return Err("managed_route_changed".into());
        }
        Ok(())
    }

    pub(super) fn needs_account_consent(&self, host: &Host) -> bool {
        self.managed_policy()
            && self.host_visibility(host) != Mode::Deny
            && self.login_scope(&host.id).is_none()
    }

    pub(super) fn preview_login_route(
        &self,
        hosts: &[Host],
        host: &Host,
        login: Option<&str>,
    ) -> Result<Vec<Host>, String> {
        let mut preview;
        let agent = if self.needs_account_consent(host) {
            preview = self.clone();
            preview.prepare_first_access(host, login)?;
            &preview
        } else {
            self
        };
        let endpoint = agent.resolve_login(host, login)?;
        remote::resolved_route(agent, hosts, &endpoint)
    }

    pub(super) fn set_managed_account(
        &mut self,
        hosts: &[Host],
        host: &Host,
        login: &str,
        enabled: bool,
    ) -> Result<(), String> {
        if !self.managed_policy() {
            return Err("select_preset".into());
        }
        if !enabled {
            let account = self
                .account_policies
                .get_mut(&host.id)
                .and_then(|s| s.accounts.get_mut(login))
                .ok_or("unknown_account")?;
            account.managed_route = None;
            return Ok(());
        }
        let endpoint = host.login(Some(login)).map_err(|_| "unknown_account")?;
        if endpoint.login_id() != login || self.host_visibility(host) == Mode::Deny {
            return Err("account_not_allowed".into());
        }
        let first_account = !self.account_policies.contains_key(&host.id);
        let scope = self.account_policies.entry(host.id.clone()).or_default();
        let account = scope
            .accounts
            .entry(login.to_owned())
            .or_insert_with(|| AccountPolicy {
                user: endpoint.user.clone(),
                mode: Mode::Allow,
                ..Default::default()
            });
        if account.user != endpoint.user
            || account.mode == Mode::Deny
            || (account.mode == Mode::Ask && account.service_access.is_none())
            || account.transit
        {
            return Err("account_not_allowed".into());
        }
        // The desktop confirms the current route. Resolve it before committing the cloned policy.
        account.managed_route = None;
        let route = read_agent_route(self, hosts, &endpoint)?;
        let account = self
            .account_policies
            .get_mut(&host.id)
            .unwrap()
            .accounts
            .get_mut(login)
            .unwrap();
        account.managed_route = Some(route);
        if first_account
            && self
                .hosts
                .get(&host.id)
                .and_then(|grant| grant.visibility)
                .is_none()
        {
            self.set_visibility(hosts, host, Mode::Allow);
        }
        Ok(())
    }

    pub(super) fn can_remember_services_for_account(&self, endpoint: &Host) -> bool {
        self.account(endpoint).is_some_and(|account| {
            !account.transit
                && (account.mode == Mode::Allow
                    || (account.mode == Mode::Ask && account.service_created))
        })
    }

    pub(super) fn service_route(&self, endpoint: &Host) -> Option<&str> {
        self.account(endpoint)?.service_access.as_deref()
    }

    pub(super) fn service_rememberable(&self, endpoint: &Host, start: bool) -> bool {
        matches!(
            self.ssh_preset_for(endpoint),
            Some(Preset::HighRisk | Preset::Full)
        ) && self.host_visibility(endpoint) != Mode::Deny
            && self
                .hosts
                .get(&endpoint.id)
                .is_none_or(|g| g.visibility != Some(Mode::Ask))
            && self.operation_policy(endpoint, Capability::OpenService).0 == Mode::Allow
            && (!start || self.operation_policy(endpoint, Capability::RunLocal).0 == Mode::Allow)
    }

    pub(super) fn remember_service_account(
        &mut self,
        host: &Host,
        login: &str,
        hosts: &[Host],
    ) -> Result<(), String> {
        let new = !self.account_policies.contains_key(&host.id);
        if new {
            self.prepare_first_access(host, Some(login))?;
            self.account_policies
                .get_mut(&host.id)
                .ok_or("account_not_allowed")?
                .default_login = None;
        }
        let endpoint = self.resolve_login(host, Some(login))?;
        let route = read_agent_route(self, hosts, &endpoint)?;
        let account = self
            .account_policies
            .get_mut(&host.id)
            .and_then(|scope| scope.accounts.get_mut(login))
            .ok_or("account_not_allowed")?;
        account.service_access = Some(route);
        if new {
            // Service consent must not make unrelated SSH operations automatic.
            account.mode = Mode::Ask;
            account.service_created = true;
            // Permit discovery without binding the host's general SSH execution route.
            self.ensure_host(host).visibility = Some(Mode::Allow);
        }
        Ok(())
    }

    pub(super) fn prepare_first_access(
        &mut self,
        host: &Host,
        requested: Option<&str>,
    ) -> Result<(), String> {
        if !self.managed_policy() || self.account_policies.contains_key(&host.id) {
            return Ok(());
        }
        let login = requested.map_or_else(|| host.default_login(), |id| host.login(Some(id)))?;
        let id = login.login_id();
        if requested.is_some_and(|requested| requested != id) {
            return Err("account_not_allowed".into());
        }
        self.account_policies.insert(
            host.id.clone(),
            AccountScope {
                default_login: Some(id.clone()),
                accounts: BTreeMap::from([(
                    id,
                    AccountPolicy {
                        user: login.user,
                        mode: Mode::Allow,
                        ..AccountPolicy::default()
                    },
                )]),
            },
        );
        Ok(())
    }

    pub(super) fn ssh_mode_for(&self, host: &Host, cap: Capability) -> Mode {
        if !self.managed_policy() {
            return self.ssh_mode(host, cap);
        }
        if self.host_visibility(host) == Mode::Deny
            || !self
                .account(host)
                .is_some_and(|a| a.mode != Mode::Deny && !a.transit)
        {
            return Mode::Deny;
        }
        self.operation_policy(host, cap)
            .0
            .min(self.account_mode(host))
    }

    fn operation_policy(&self, host: &Host, cap: Capability) -> (Mode, &'static str) {
        if !self.unified_ssh {
            if let Some(mode) = self.account(host).and_then(|a| a.grant.modes.get(&cap)) {
                return (*mode, "account");
            }
            if let Some(mode) = self.hosts.get(&host.id).and_then(|h| h.modes.get(&cap)) {
                return (*mode, "host");
            }
        }
        if self.account_managed(host) {
            if let Some(mode) = self.general_modes.get(&cap) {
                return (*mode, "default");
            }
            return (Mode::Allow, "account");
        }
        if let Some(preset) = self
            .host_presets
            .get(&host.id)
            .filter(|_| !self.unified_ssh)
        {
            return (managed_mode(*preset, cap), "host");
        }
        (self.general_mode(cap), "default")
    }

    pub(super) fn operation_source(&self, host: &Host, cap: Capability) -> &'static str {
        self.operation_policy(host, cap).1
    }

    fn account_managed(&self, endpoint: &Host) -> bool {
        self.account(endpoint).is_some_and(|account| {
            account.mode != Mode::Deny && !account.transit && account.managed_route.is_some()
        })
    }

    pub(super) fn full_ssh(&self, host: &Host) -> bool {
        self.managed_policy()
            && (self.account_managed(host) || self.ssh_preset_for(host) == Some(Preset::Full))
    }

    pub(super) fn fixed_command(&self, host: &Host, argv: &[String]) -> Option<Mode> {
        if !self.managed_policy() || self.unified_ssh {
            return None;
        }
        self.account(host)?
            .fixed_commands
            .iter()
            .any(|command| command == argv)
            .then(|| self.ssh_mode_for(host, Capability::Exec))
    }

    pub(super) fn inherited_ssh_mode(&self, host: &Host, cap: Capability) -> Mode {
        if !self.unified_ssh {
            if let Some(mode) = self.hosts.get(&host.id).and_then(|h| h.modes.get(&cap)) {
                return *mode;
            }
            if let Some(preset) = self.host_presets.get(&host.id) {
                return managed_mode(*preset, cap);
            }
        }
        self.general_mode(cap)
    }

    pub(super) fn remember_service_action(
        &mut self,
        host: &Host,
        service: &str,
        action: &str,
        revision: &str,
        mode: Mode,
    ) -> Result<(), String> {
        let account = self
            .account_policies
            .get_mut(&host.id)
            .and_then(|s| s.accounts.get_mut(&host.login_id()))
            .filter(|a| a.user == host.user && a.mode != Mode::Deny)
            .ok_or("account_not_allowed")?;
        account
            .service_actions
            .entry(service.into())
            .or_default()
            .insert(
                action.into(),
                ServiceActionRule {
                    mode,
                    revision: revision.into(),
                },
            );
        Ok(())
    }

    pub(super) fn account_snapshot(&self, config: &Config, hosts: &[Host], host: &Host) -> Value {
        let scope = self.account_policies.get(&host.id);
        let accounts = draft::login_choices(host).filter_map(|choice| {
            let endpoint = host.login(Some(&choice.id)).ok()?;
            let rule = self.account(&endpoint);
            let selected_route = remote::selected_login_route(self, hosts, &endpoint).ok()
                .filter(|route| route.iter().all(|hop| self.host_visibility(hop) != Mode::Deny));
            let managed_route_changed = rule.and_then(|r| r.managed_route.as_ref()).is_some_and(|saved|
                selected_route.as_ref().is_none_or(|route| &crate::service_control::identity(route) != saved));
            let managed_route = selected_route.map(|route| route.iter().map(|hop| json!({"name":hop.name,"user":hop.user,"address":hop.address,"port":hop.port})).collect::<Vec<_>>());
            let actions = rule.map(|account| account.service_actions.iter().map(|(service, actions)| {
                (service, actions.iter().map(|(action, rule)| (action, rule.mode)).collect::<BTreeMap<_,_>>())
            }).collect::<BTreeMap<_,_>>());
            Some(json!({
                "effectiveServiceActions":self.effective_service_actions(config, hosts, &endpoint),
                "serviceAccess":rule.is_some_and(|account|account.service_access.is_some()),
                "id": choice.id, "user": choice.user, "label": choice.label,
                "managedRouteChanged":managed_route_changed, "managedRoute":managed_route, "configured":scope.is_some_and(|s| s.accounts.contains_key(&choice.id)), "managed":self.account_managed(&endpoint),
                "mode": rule.map_or(Mode::Deny, |r| r.mode), "transit":rule.is_some_and(|r|r.transit),
                "canDelegateTerminal":self.ssh_mode_for(&endpoint,remote::terminal_attach_capability(self)) != Mode::Deny,
                "modes":rule.into_iter().flat_map(|r| &r.grant.modes).filter(|(cap,_)| cap.available_to(self)).collect::<BTreeMap<_,_>>(),
                "effectiveModes":SSH_CAPS.map(|cap| (cap, self.ssh_mode_for(&endpoint,cap))).into_iter().collect::<BTreeMap<_,_>>(),
                "sources":SSH_CAPS.map(|cap| (cap, self.operation_source(&endpoint,cap))).into_iter().collect::<BTreeMap<_,_>>(),
                "directories":directories(self,hosts,&endpoint).into_iter().flatten().collect::<Vec<_>>(),
                "fixedCommands":rule.map(|r| r.fixed_commands.iter().map(|argv| json!({"argv":argv})).collect::<Vec<_>>()).unwrap_or_default(),
                "serviceActions":actions.unwrap_or_default(),
            }))
        }).collect::<Vec<_>>();
        let services = config
            .services
            .iter()
            .filter(|s| s.owner_host() == Some(host.id.as_str()))
            .map(|s| {
                let mut actions = s
                    .actions
                    .iter()
                    .map(|a| json!({"id":a.id,"label":a.label}))
                    .collect::<Vec<_>>();
                if s.control.status_probe.is_some() {
                    actions.push(json!({"id":"$status","label":"$status"}));
                }
                if s.control.health_probe.is_some() {
                    actions.push(json!({"id":"$health","label":"$health"}));
                }
                json!({"id":s.id,"name":s.name,"actions":actions})
            })
            .collect::<Vec<_>>();
        json!({"configured":scope.is_some(),"defaultLogin":scope.and_then(|s|s.default_login.as_ref()),"accounts":accounts,"services":services})
    }

    pub(super) fn effective_fixed_commands(&self, endpoint: &Host) -> Vec<Value> {
        self.account(endpoint)
            .into_iter()
            .flat_map(|account| &account.fixed_commands)
            .filter_map(|argv| {
                let mode = self.fixed_command(endpoint, argv)?;
                Some(json!({"argv": argv, "mode": mode}))
            })
            .collect()
    }

    pub(super) fn effective_service_actions(
        &self,
        config: &Config,
        hosts: &[Host],
        endpoint: &Host,
    ) -> BTreeMap<String, BTreeMap<String, Mode>> {
        let Some(account) = self.account(endpoint).filter(|_| !self.unified_ssh) else {
            return BTreeMap::new();
        };
        let Ok(route) = read_agent_route(self, hosts, endpoint) else {
            return BTreeMap::new();
        };
        account
            .service_actions
            .iter()
            .filter_map(|(id, actions)| {
                let service = config.services.iter().find(|service| {
                    &service.id == id && service.owner_host() == Some(endpoint.id.as_str())
                })?;
                let revision = remote::service_action_revision(
                    &remote::service_policy_revision(service),
                    &route,
                );
                let modes = actions
                    .keys()
                    .filter_map(|action| {
                        self.service_action_mode(endpoint, id, action, &revision)
                            .map(|mode| (action.clone(), mode))
                    })
                    .collect();
                Some((id.clone(), modes))
            })
            .collect()
    }

    pub(super) fn service_action_mode(
        &self,
        host: &Host,
        service: &str,
        action: &str,
        revision: &str,
    ) -> Option<Mode> {
        if !self.managed_policy() || self.unified_ssh {
            return None;
        }
        let rule = self
            .account(host)?
            .service_actions
            .get(service)?
            .get(action)?;
        Some(
            if rule.mode == Mode::Allow && rule.revision != revision {
                Mode::Ask
            } else {
                rule.mode
            }
            .min(self.account_mode(host)),
        )
    }

    pub(super) fn routine_preset(&self) -> bool {
        matches!(
            self.ssh_preset.or(self.preset),
            Some(Preset::HighRisk | Preset::Full)
        )
    }

    pub(super) fn general_mode(&self, cap: Capability) -> Mode {
        if self.managed_policy() {
            return (if cap == Capability::Create {
                self.create_override
            } else {
                self.general_modes.get(&cap).copied()
            })
            .unwrap_or_else(|| {
                managed_mode(
                    if cap.ssh() {
                        self.ssh_preset
                    } else {
                        self.software_preset
                    }
                    .unwrap_or(Preset::HighRisk),
                    cap,
                )
            });
        }
        if cap == Capability::Create {
            return self
                .create_override
                .or_else(|| self.preset.map(|p| p.mode(cap)))
                .unwrap_or(self.create);
        }
        if !cap.ssh() || self.unified_ssh || self.preset.is_none() {
            if let Some(mode) = self.general_modes.get(&cap) {
                return *mode;
            }
        }
        self.preset.map_or_else(
            || {
                if self.caps.contains(&cap) {
                    Mode::Ask
                } else {
                    Mode::Deny
                }
            },
            |preset| preset.mode(cap),
        )
    }

    pub(super) fn ssh_mode(&self, host: &Host, cap: Capability) -> Mode {
        if self.managed_policy() {
            return self
                .resolve_login(host, host.active_login_id.as_deref())
                .map_or(Mode::Deny, |login| self.ssh_mode_for(&login, cap));
        }
        if self.host_visibility(host) == Mode::Deny {
            return Mode::Deny;
        }
        if self.unified_ssh {
            return self.general_mode(cap);
        }
        let Some(grant) = grant(self, host) else {
            return if self.preset.is_some() && self.host_visibility(host) == Mode::Allow {
                self.general_mode(cap)
            } else {
                Mode::Deny
            };
        };
        if self.preset.is_some() {
            return grant
                .modes
                .get(&cap)
                .copied()
                .unwrap_or_else(|| self.general_mode(cap));
        }
        if self.caps.contains(&cap) {
            grant.modes.get(&cap).copied().unwrap_or_default()
        } else {
            Mode::Deny
        }
    }

    pub(super) fn custom_permissions(&self) -> bool {
        self.create_override.is_some()
            || self.host_default.is_some()
            || !self.inventory_modes.is_empty()
            || !self.general_modes.is_empty()
            || !self.excluded_hosts.is_empty()
            || self
                .hosts
                .values()
                .any(|g| g.visibility.is_some() || !g.modes.is_empty())
    }

    pub(super) fn apply_preset(&mut self, preset: Preset) {
        self.preset = Some(preset);
        self.preset_host_access = true;
        self.host_default = None;
        self.create_override = None;
        self.inventory_modes.clear();
        self.general_modes.clear();
        self.excluded_hosts.clear();
        self.legacy_config.clear();
        for g in self.hosts.values_mut() {
            g.modes.clear();
            g.capability_routes.clear();
            g.reviewed_forwards.clear();
            g.visibility = None;
            g.view_token = new_id();
        }
    }

    pub(super) fn bind_exposed_forwards(
        &mut self,
        config: &Config,
        hosts: &[Host],
        host_id: Option<&str>,
        cap: Capability,
    ) {
        for rule in config.rules.iter().filter(|r| {
            exposed_capability(r) == Some(cap) && host_id.is_none_or(|id| r.host_id == id)
        }) {
            let Some(host) = hosts
                .iter()
                .find(|h| h.id == rule.host_id && managed(config, h))
            else {
                continue;
            };
            if let Ok(route) = read_route(hosts, host) {
                self.ensure_host(host)
                    .reviewed_forwards
                    .insert(rule.id.clone(), digest(&(rule, route)));
            }
        }
    }

    pub(super) fn set_new_host_access(&mut self, hosts: &[Host], mode: Option<Mode>) {
        if self.managed_policy() {
            for host in hosts
                .iter()
                .filter(|host| self.account_policies.contains_key(&host.id))
            {
                let previous = self.host_visibility(host);
                self.hosts
                    .entry(host.id.clone())
                    .or_default()
                    .visibility
                    .get_or_insert(previous);
            }
        }
        self.host_default = mode;
    }

    pub(super) fn default_host_access(&self) -> Mode {
        if self.managed_policy() {
            return self.host_default.unwrap_or(Mode::Ask);
        }
        self.unified_ssh
            .then_some(self.host_default)
            .flatten()
            .unwrap_or(if self.preset_host_access && self.routine_preset() {
                Mode::Allow
            } else {
                Mode::Ask
            })
    }

    // An explicit desktop policy change covers the current routes. A later identity or hop
    // change must still be reviewed before using a remembered remote capability.
    pub(super) fn bind_initial_routes(&mut self, cfg: &Config, hosts: &[Host]) {
        for h in hosts.iter().filter(|h| managed(cfg, h)) {
            if self.host_visibility(h) == Mode::Allow
                && self.hosts.get(&h.id).is_none_or(|g| g.ssh_route.is_empty())
            {
                if let Ok(route) = read_route(hosts, h) {
                    self.ensure_host(h).ssh_route = route;
                }
            }
        }
    }

    pub(super) fn host_visibility(&self, host: &Host) -> Mode {
        if self.unified_ssh && !self.managed_policy() {
            return self.default_host_access();
        }
        if self.excluded_hosts.contains(&host.id)
            || self
                .hosts
                .get(&host.id)
                .is_some_and(|g| g.visibility == Some(Mode::Deny))
        {
            return Mode::Deny;
        }
        self.hosts
            .get(&host.id)
            .map_or(self.default_host_access(), |g| {
                g.visibility.unwrap_or(if self.preset.is_some() {
                    self.default_host_access()
                } else {
                    Mode::Allow
                })
            })
    }

    pub(super) fn may_run_automatically(&self, host: &Host, cap: Capability) -> bool {
        self.host_visibility(host) == Mode::Allow
            || grant(self, host).and_then(|g| g.modes.get(&cap)) == Some(&Mode::Allow)
            || (!self.unified_ssh
                && self.preset.is_none()
                && self.general_modes.get(&cap) == Some(&Mode::Allow))
    }

    pub(super) fn workspace_request_mode(&self, host: &Host, cap: Capability) -> Mode {
        if self.unified_ssh || grant(self, host).is_some() || self.preset.is_none() {
            return self.ssh_mode(host, cap);
        }
        if self.host_visibility(host) == Mode::Deny
            || self.hosts.get(&host.id).is_some_and(|grant| {
                grant.visibility == Some(Mode::Deny) || grant.modes.get(&cap) == Some(&Mode::Deny)
            })
        {
            return Mode::Deny;
        }
        self.general_mode(cap).min(Mode::Ask)
    }
    // Bind a pending SSH decision to this agent and host.
    pub(super) fn host_policy_key(&self, id: &str) -> String {
        let ssh_modes: BTreeMap<_, _> = self
            .general_modes
            .iter()
            .filter(|(cap, _)| cap.ssh())
            .collect();
        if self.managed_policy() {
            return digest(&(
                self.ssh_preset,
                self.host_presets.get(id),
                self.unified_ssh,
                self.host_default,
                &ssh_modes,
                self.hosts.get(id),
                self.account_policies.get(id),
                self.excluded_hosts.contains(id),
                self.login_scope(id),
            ));
        }
        let grant = self.hosts.get(id);
        digest(&(
            self.preset,
            self.default_host_access(),
            self.unified_ssh,
            &ssh_modes,
            self.caps
                .iter()
                .filter(|cap| cap.ssh())
                .collect::<BTreeSet<_>>(),
            self.excluded_hosts.contains(id),
            self.legacy_config.get(id),
            grant,
            grant.map(|g| &g.view_token),
        ))
    }

    pub(super) fn route_matches(&self, host: &str, route: &[Host]) -> bool {
        self.hosts
            .get(host)
            .is_some_and(|grant| grant.ssh_route == crate::service_control::identity(route))
    }

    pub(super) fn capability_route_matches(
        &self,
        host: &str,
        cap: Capability,
        route: &[Host],
    ) -> bool {
        self.hosts.get(host).is_some_and(|g| {
            g.capability_routes.get(&cap).unwrap_or(&g.ssh_route)
                == &crate::service_control::identity(route)
        })
    }

    pub(super) fn ensure_host(&mut self, host: &Host) -> &mut HostGrant {
        let expected = identity(host);
        let grant = self.hosts.entry(host.id.clone()).or_default();
        if self.preset.is_some() {
            // The record owns the settings. Remote rights are checked against their saved SSH route.
            grant.identity = expected;
        } else if grant.identity != expected {
            let mut modes = std::mem::take(&mut grant.modes);
            modes.retain(|_, mode| *mode != Mode::Allow);
            *grant = HostGrant {
                identity: expected,
                visibility: Some(if grant.visibility == Some(Mode::Deny) {
                    Mode::Deny
                } else {
                    Mode::Ask
                }),
                modes,
                ..HostGrant::default()
            };
        }
        grant
    }

    pub(super) fn set_visibility(&mut self, hosts: &[Host], host: &Host, mode: Mode) {
        self.excluded_hosts.remove(&host.id);
        let grant = self.ensure_host(host);
        grant.visibility = Some(mode);
        grant.view_token = new_id();
        if mode == Mode::Allow {
            grant.ssh_route = read_route(hosts, host).unwrap_or_default();
        }
    }
}

#[derive(Clone)]
pub(super) struct HostList {
    selection: HostSelection,
    candidates: BTreeMap<String, String>,
    runtime: Option<Box<remote::Target>>,
}

#[derive(Clone, PartialEq, Eq)]
enum HostSelection {
    ServiceOpen(Box<remote::service_access::Review>),
    View,
    Forward {
        id: String,
        rule: String,
    },
    ForwardStatus {
        host: String,
        rule: String,
        key: String,
    },
    Login {
        host: String,
        login: Option<String>,
    },
    Runtime {
        requested: BTreeSet<String>,
        capability: Capability,
        key: String,
    },
    Add {
        alias: Option<String>,
    },
}

impl HostSelection {
    fn allowed(&self, agent: &Agent) -> bool {
        match self {
            Self::View
            | Self::ServiceOpen(_)
            | Self::Forward { .. }
            | Self::Runtime { .. }
            | Self::Login { .. }
            | Self::ForwardStatus { .. } => true,
            Self::Add { .. } => agent.general_mode(Capability::Create) != Mode::Deny,
        }
    }

    fn candidates(&self, cfg: &Config, hosts: &[Host], agent: &Agent) -> BTreeMap<String, String> {
        match self {
            Self::ServiceOpen(review) => hosts
                .iter()
                .filter(|h| {
                    h.id == review.host && managed(cfg, h) && agent.host_visibility(h) != Mode::Deny
                })
                .map(|h| (h.id.clone(), digest(&(h, agent.host_policy_key(&h.id)))))
                .collect(),
            Self::View => hosts
                .iter()
                .filter(|h| managed(cfg, h))
                .filter(|h| agent.host_visibility(h) == Mode::Ask || agent.needs_account_consent(h))
                .map(|h| {
                    (
                        h.id.clone(),
                        digest(&(
                            identity(h),
                            &h.logins,
                            &h.default_login_id,
                            read_route(hosts, h).ok(),
                            agent.host_policy_key(&h.id),
                        )),
                    )
                })
                .collect(),
            Self::Forward { id, rule } => {
                let Some(forward) = cfg.rules.iter().find(|r| &r.id == id && digest(r) == *rule)
                else {
                    return BTreeMap::new();
                };
                hosts
                    .iter()
                    .filter(|h| {
                        h.id == forward.host_id
                            && managed(cfg, h)
                            && agent.host_visibility(h) != Mode::Deny
                    })
                    .filter_map(|h| {
                        let route = read_route(hosts, h).ok()?;
                        Some((
                            h.id.clone(),
                            digest(&(identity(h), route, agent.host_policy_key(&h.id))),
                        ))
                    })
                    .collect()
            }
            Self::Runtime { requested, .. } => Self::View
                .candidates(cfg, hosts, agent)
                .into_iter()
                .filter(|(id, _)| requested.contains(id))
                .collect(),
            Self::Login { host, .. } | Self::ForwardStatus { host, .. } => {
                if let Self::ForwardStatus { rule, key, .. } = self {
                    if !cfg
                        .rules
                        .iter()
                        .any(|r| &r.id == rule && &r.host_id == host && digest(r) == *key)
                    {
                        return BTreeMap::new();
                    }
                }
                Self::View
                    .candidates(cfg, hosts, agent)
                    .into_iter()
                    .filter(|(id, _)| id == host)
                    .collect()
            }
            Self::Add { alias } => {
                let by_id = hosts.iter().map(|host| (host.id.as_str(), host)).collect();
                let added = super::super::canvas_host_ids(cfg, &by_id);
                hosts
                    .iter()
                    .filter(|h| {
                        h.source == "config"
                            && !h.hidden
                            && h.diagnostics.is_empty()
                            && !added.contains(&h.id)
                            && alias
                                .as_ref()
                                .is_none_or(|alias| h.name.eq_ignore_ascii_case(alias))
                    })
                    .filter_map(|h| {
                        let route = read_route(hosts, h).ok()?;
                        Some((h.id.clone(), digest(&(h, route))))
                    })
                    .collect()
            }
        }
    }
}

impl HostList {
    pub(super) fn service_review(
        &self,
    ) -> Option<(&remote::service_access::Review, &remote::Target)> {
        if let HostSelection::ServiceOpen(review) = &self.selection {
            return Some((review, self.runtime.as_deref()?));
        }
        None
    }

    fn targeted(&self) -> bool {
        !matches!(
            self.selection,
            HostSelection::View | HostSelection::Add { .. }
        )
    }

    pub(super) fn add_alias(&self) -> Option<&Option<String>> {
        match &self.selection {
            HostSelection::Add { alias } => Some(alias),
            _ => None,
        }
    }

    pub(super) fn login_switch(&self) -> Option<(&str, &str)> {
        match &self.selection {
            HostSelection::Login {
                host,
                login: Some(id),
                ..
            } => Some((host, id)),
            _ => None,
        }
    }

    pub(super) fn continuation(&self) -> Option<remote::Target> {
        match &self.selection {
            HostSelection::Forward { id, .. } => Some(remote::Target::Forward {
                id: id.clone(),
                login: None,
            }),
            HostSelection::Runtime { .. } => self.runtime.as_deref().cloned(),
            _ => None,
        }
    }

    pub(super) fn allowed(&self, agent: &Agent) -> bool {
        self.selection.allowed(agent)
    }

    pub(super) fn target_changed(&self, cfg: &Config, hosts: &[Host], agent: &Agent) -> bool {
        matches!(
            self.selection,
            HostSelection::Runtime { .. }
                | HostSelection::ServiceOpen(_)
                | HostSelection::Forward { .. }
                | HostSelection::ForwardStatus { .. }
                | HostSelection::Login { .. }
        ) && self.selection.candidates(cfg, hosts, agent) != self.candidates
    }

    // An outstanding list request follows changes made directly in desktop settings.
    pub(super) fn view_resolved(&self, cfg: &Config, hosts: &[Host], agent: &Agent) -> bool {
        if self.selection != HostSelection::View {
            return false;
        }
        let mut unresolved = false;
        for host in hosts
            .iter()
            .filter(|h| managed(cfg, h) && self.candidates.contains_key(&h.id))
        {
            match agent.host_visibility(host) {
                Mode::Allow => return true,
                Mode::Ask => unresolved = true,
                Mode::Deny => {}
            }
        }
        !unresolved
    }

    pub(super) fn pending(&self, id: &str, agent: &Agent, cfg: &Config, hosts: &[Host]) -> Value {
        if let Some((review, _)) = self.service_review() {
            if let Some(host) = hosts.iter().find(|h| h.id == review.host) {
                return review.pending(id, agent, host);
            }
        }
        let current = self.selection.candidates(cfg, hosts, agent);
        let candidates: Vec<_> = hosts
            .iter()
            .filter(|h| self.matches(&current, &h.id))
            .map(|h| {
                let login = self.runtime.as_deref().and_then(|target| target.account_for_host(cfg,&h.id));
                let route = agent.preview_login_route(hosts, h, login).unwrap_or_default();
                let jumps: Vec<_> = route.iter().take(route.len().saturating_sub(1))
                    .map(|hop|json!({"name":hop.name,"user":hop.user,"address":hop.address,"port":hop.port})).collect();
                let offer_choice = agent.needs_account_consent(h)
                    && !matches!(self.selection, HostSelection::Add { .. })
                    && login.is_none();
                let choices = offer_choice.then(|| draft::login_choices(h).collect::<Vec<_>>());
                json!({"id":h.id,"name":h.name,"address":h.address,"port":h.port,
                    "user":route.last().map(|login|&login.user),"jumps":jumps,
                    "accountChoices":choices,"selectedLogin":route.last().map(Host::login_id)})
            })
            .collect();
        let mut pending = json!({"id":id,"kind":"hosts","name":agent.name,"candidates":candidates,"routineOnce":agent.routine_preset()});
        pending["allHosts"] = json!(
            !agent.managed_policy()
                && agent.unified_ssh
                && !matches!(self.selection, HostSelection::Add { .. })
        );
        pending["canRemember"] = json!(!matches!(self.selection, HostSelection::Add { .. }));
        if agent.unified_ssh {
            pending["routineOnce"] = json!(false);
        }
        pending["fixedHosts"] = json!(self.targeted());
        let read_scope = match self.selection {
            HostSelection::View => Some("hosts"),
            HostSelection::Login { login: None, .. } => Some("logins"),
            HostSelection::ForwardStatus { .. } => Some("forwardStatus"),
            _ => None,
        };
        if let Some(scope) = read_scope {
            pending["readScope"] = json!(scope);
        }
        if agent.managed_policy() {
            if let Some((host, _, spec)) = self
                .runtime
                .as_deref()
                .and_then(remote::Target::project_scope)
            {
                pending["project"] = json!({"host":host, "spec":spec});
            }
        }
        if let HostSelection::ForwardStatus { .. } = &self.selection {
            pending["routineOnce"] = json!(false);
        }
        if let HostSelection::Forward { id, .. } = &self.selection {
            pending["forwardName"] = json!(cfg.rules.iter().find(|r| &r.id == id).map(|r| &r.name));
        }
        if let HostSelection::Runtime { capability, .. } = &self.selection {
            pending["operationCapability"] = json!(capability);
            pending["routineOnce"] = json!(false);
        }
        if matches!(self.selection, HostSelection::Login { .. }) {
            pending["forLogin"] = json!(true);
            pending["routineOnce"] = json!(false);
        }
        if let HostSelection::Add { alias } = &self.selection {
            pending["adding"] = json!(true);
            pending["alias"] = json!(alias);
        }
        pending
    }

    fn matches(&self, current: &BTreeMap<String, String>, id: &str) -> bool {
        self.candidates
            .get(id)
            .is_some_and(|key| current.get(id) == Some(key))
    }
}

pub(super) fn host_items(
    agent: &Agent,
    cfg: &Config,
    hosts: &[Host],
    selected: &BTreeSet<String>,
) -> Vec<Value> {
    hosts.iter()
        .filter(|h| managed(cfg, h) && (agent.host_visibility(h) == Mode::Allow || selected.contains(&h.id)))
        .map(|h| {
            let resolved = agent.resolve_login(h, None);
            let selection_required = resolved.as_ref().is_err_and(|error| error == "account_selection_required");
            let endpoint = resolved.as_ref().ok();
            let mode = |cap| {
                if agent.managed_policy() {
                    endpoint.map_or(Mode::Deny, |account| agent.ssh_mode_for(account, cap))
                } else {
                    agent.ssh_mode(h, cap)
                }
            };
            json!({
                "id":h.id,"name":h.name,"address":h.address,"port":h.port,"appearance":h.appearance,
                "user":endpoint.map(|account| &account.user),"accountSelectionRequired":selection_required,
                "modes":SSH_CAPS.iter().map(|cap|(*cap,mode(*cap))).collect::<BTreeMap<_,_>>(),
                "readDirectories":endpoint.map(|account| visible_directories(agent,hosts,account,Capability::FileRead)).unwrap_or_default(),
                "writeDirectories":endpoint.map(|account| visible_directories(agent,hosts,account,Capability::FileWrite)).unwrap_or_default(),
                "projectDirectories":endpoint.filter(|_|mode(Capability::Develop)!=Mode::Deny)
                    .and_then(|account| directories(agent,hosts,account)).into_iter().flatten().collect::<Vec<_>>()
            })
        })
        .collect()
}

pub(super) fn host_list(
    req: &mut Requests,
    owner: &str,
    cfg: &Config,
    hosts: &[Host],
    request_more: bool,
) -> Result<Value, String> {
    let agent = &cfg.agent_access.agents[owner];
    let visible = hosts
        .iter()
        .filter(|h| managed(cfg, h) && req.can_disclose(owner, agent, h))
        .map(|h| h.id.clone())
        .collect();
    let items = host_items(agent, cfg, hosts, &visible);
    if !request_more && !items.is_empty() {
        return Ok(json!({"status":"ok","items":items}));
    }
    let selection = HostSelection::View;
    let candidates = selection.candidates(cfg, hosts, agent);
    if candidates.is_empty() {
        return Ok(json!({"status":"ok","items":items}));
    }
    request_hosts(
        req,
        owner,
        HostList {
            selection,
            candidates,
            runtime: None,
        },
    )
}

pub(super) fn request_forward_host(
    req: &mut Requests,
    owner: &str,
    cfg: &Config,
    hosts: &[Host],
    forward: &crate::model::Rule,
) -> Result<Value, String> {
    let selection = HostSelection::Forward {
        id: forward.id.clone(),
        rule: digest(forward),
    };
    request_single_host(req, owner, cfg, hosts, selection)
}

pub(super) fn request_login_host(
    req: &mut Requests,
    owner: &str,
    cfg: &Config,
    hosts: &[Host],
    host: &Host,
    login: Option<String>,
) -> Result<Value, String> {
    let agent = &cfg.agent_access.agents[owner];
    if agent.host_visibility(host) == Mode::Deny
        || ((login.is_some() || agent.preset.is_none())
            && config_mode(agent, Capability::Host, Some(host)) == Mode::Deny)
    {
        return Err("denied".into());
    }
    request_single_host(
        req,
        owner,
        cfg,
        hosts,
        HostSelection::Login {
            host: host.id.clone(),
            login,
        },
    )
}

pub(super) fn request_forward_status(
    req: &mut Requests,
    owner: &str,
    cfg: &Config,
    hosts: &[Host],
    host: &Host,
    rule: &crate::model::Rule,
) -> Result<Value, String> {
    let agent = &cfg.agent_access.agents[owner];
    if agent.preset.is_none()
        || agent.host_visibility(host) == Mode::Deny
        || agent
            .hosts
            .get(&host.id)
            .is_some_and(|g| g.visibility == Some(Mode::Deny))
    {
        return Err("denied".into());
    }
    request_single_host(
        req,
        owner,
        cfg,
        hosts,
        HostSelection::ForwardStatus {
            host: host.id.clone(),
            rule: rule.id.clone(),
            key: digest(rule),
        },
    )
}

pub(super) fn request_service_hosts(
    req: &mut Requests,
    owner: &str,
    cfg: &Config,
    hosts: &[Host],
    target: remote::Target,
    review: remote::service_access::Review,
) -> Result<Value, String> {
    let selection = HostSelection::ServiceOpen(Box::new(review));
    let candidates = selection.candidates(cfg, hosts, &cfg.agent_access.agents[owner]);
    request_hosts(
        req,
        owner,
        HostList {
            selection,
            candidates,
            runtime: Some(Box::new(target)),
        },
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn request_runtime_hosts(
    req: &mut Requests,
    owner: &str,
    cfg: &Config,
    hosts: &[Host],
    requested: BTreeSet<String>,
    target: remote::Target,
    capability: Capability,
    key: String,
) -> Result<Value, String> {
    let count = requested.len();
    let selection = HostSelection::Runtime {
        requested,
        capability,
        key,
    };
    let candidates = selection.candidates(cfg, hosts, &cfg.agent_access.agents[owner]);
    if count == 0 || candidates.len() != count {
        return Err("scope_changed".into());
    }
    request_hosts(
        req,
        owner,
        HostList {
            selection,
            candidates,
            runtime: Some(Box::new(target)),
        },
    )
}

fn request_single_host(
    req: &mut Requests,
    owner: &str,
    cfg: &Config,
    hosts: &[Host],
    selection: HostSelection,
) -> Result<Value, String> {
    let candidates = selection.candidates(cfg, hosts, &cfg.agent_access.agents[owner]);
    if candidates.len() != 1 {
        return Err("scope_changed".into());
    }
    request_hosts(
        req,
        owner,
        HostList {
            selection,
            candidates,
            runtime: None,
        },
    )
}

pub(super) fn host_add(
    state: &AppState,
    req: &mut Requests,
    owner: &str,
    cfg: &mut Config,
    hosts: &[Host],
    alias: Option<String>,
) -> Result<Value, String> {
    if alias.as_deref().is_some_and(|value| !draft::label(value)) {
        return Err("invalid_arguments".into());
    }
    let agent = &cfg.agent_access.agents[owner];
    if let Some(alias) = &alias {
        if agent.general_mode(Capability::Create) == Mode::Allow {
            let host = hosts
                .iter()
                .find(|host| {
                    host.source == "config"
                        && !host.hidden
                        && host.diagnostics.is_empty()
                        && host.name.eq_ignore_ascii_case(alias)
                })
                .ok_or("unknown_host")?;
            if !cfg.host_metadata.contains_key(&host.id) {
                let mut next = cfg.clone();
                super::super::stage_discovered_hosts(
                    &mut next,
                    hosts,
                    &BTreeSet::from([host.id.clone()]),
                )?;
                state.persist(&next)?;
                *cfg = next;
            }
            // Adding an explicitly named alias does not grant visibility or SSH access.
            return Ok(json!({"status":"completed","result":{"hostId":host.id}}));
        }
    }
    let selection = HostSelection::Add {
        alias: alias.map(|value| value.to_ascii_lowercase()),
    };
    let agent = &cfg.agent_access.agents[owner];
    if !selection.allowed(agent) {
        return Err("denied".into());
    }
    // Only the desktop learns whether a supplied alias matched a source.
    let candidates = selection.candidates(cfg, hosts, agent);
    request_hosts(
        req,
        owner,
        HostList {
            selection,
            candidates,
            runtime: None,
        },
    )
}

fn request_hosts(req: &mut Requests, owner: &str, request: HostList) -> Result<Value, String> {
    if let Some((id, _)) = req.entries.iter().find(|(_, e)| {
        e.waiting
            && e.owner == owner
            && matches!(&e.work, Work::HostList(list) if list.selection == request.selection && list.candidates == request.candidates)
    }) {
        return Ok(json!({"status":"waiting_for_approval","operationId":id}));
    }
    let id = req.insert(owner, Work::HostList(request), true)?;
    Ok(json!({"status":"waiting_for_approval","operationId":id,"notify":true}))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn decide_hosts(
    state: &AppState,
    cfg: &mut Config,
    id: &str,
    e: &mut Entry,
    request: &HostList,
    decision: Decision,
    selected: BTreeSet<String>,
    selected_accounts: BTreeMap<String, String>,
) -> Result<bool, String> {
    let mut next = cfg.clone();
    let hosts = state.configured_hosts(cfg);
    let agent = next.agent_access.agents.get_mut(&e.owner).ok_or("denied")?;
    if !request.allowed(agent) {
        return Err("scope_changed".into());
    }
    let approve = !matches!(decision, Decision::Deny);
    let targeted = request.targeted();
    if (approve || targeted) && selected.is_empty() {
        return Err("select_hosts".into());
    }
    if targeted && selected.len() != request.candidates.len() {
        return Err("select_hosts".into());
    }
    let current = request.selection.candidates(cfg, &hosts, agent);
    if selected.iter().any(|id| !request.matches(&current, id)) {
        return Err("scope_changed".into());
    }
    if !selected_accounts.is_empty() {
        if !approve
            || !agent.managed_policy()
            || matches!(request.selection, HostSelection::Add { .. })
            || selected_accounts.iter().any(|(id, login)| {
                !selected.contains(id)
                    || request
                        .runtime
                        .as_deref()
                        .and_then(|target| target.account_for_host(cfg, id))
                        .is_some()
                    || !hosts
                        .iter()
                        .find(|host| &host.id == id)
                        .is_some_and(|host| {
                            agent.needs_account_consent(host)
                                && draft::login_choices(host).any(|c| &c.id == login)
                        })
            })
        {
            return Err("scope_changed".into());
        }
        if let (HostSelection::Runtime { key, .. }, Some(target)) =
            (&request.selection, &request.runtime)
        {
            let mut preview = cfg.clone();
            let actor = preview
                .agent_access
                .agents
                .get_mut(&e.owner)
                .ok_or("denied")?;
            for host in hosts.iter().filter(|h| selected.contains(&h.id)) {
                actor.set_visibility(&hosts, host, Mode::Ask);
                actor.prepare_first_access(host, target.account_for_host(cfg, &host.id))?;
            }
            if target.review_key(&preview, &hosts, &e.owner).as_ref() != Ok(key) {
                return Err("scope_changed".into());
            }
        }
    }
    let adding = matches!(&request.selection, HostSelection::Add { .. });
    if approve && adding {
        super::super::stage_discovered_hosts(&mut next, &hosts, &selected)?;
        state.persist(&next)?;
        *cfg = next;
        let items: Vec<_> = hosts
            .iter()
            .filter(|h| selected.contains(&h.id))
            .map(|h| json!({"id":h.id,"name":h.name}))
            .collect();
        e.finish(json!({"status":"completed","operationId":id,"result":{"items":items}}));
        return Ok(true);
    }
    let uniform_allow =
        !agent.managed_policy() && agent.unified_ssh && matches!(decision, Decision::Always);
    if uniform_allow {
        agent.host_default = Some(Mode::Allow);
        agent.bind_initial_routes(cfg, &hosts);
    }
    if !approve
        && (agent.managed_policy()
            || agent.unified_ssh
            || matches!(request.selection, HostSelection::Add { .. }))
    {
        e.deny(id);
        return Ok(false);
    }
    if selected.is_empty() {
        e.deny(id);
        return Ok(false);
    }
    let mode = match decision {
        Decision::Once => Mode::Ask,
        Decision::Always | Decision::AlwaysAllHosts => Mode::Allow,
        Decision::Deny => Mode::Deny,
    };
    for host in hosts.iter().filter(|h| selected.contains(&h.id)) {
        if agent.managed_policy() && approve {
            let login = selected_accounts
                .get(&host.id)
                .map(String::as_str)
                .or_else(|| {
                    request
                        .runtime
                        .as_deref()
                        .and_then(|target| target.account_for_host(cfg, &host.id))
                });
            if matches!(decision, Decision::Always | Decision::AlwaysAllHosts) {
                agent.prepare_first_access(host, login)?;
                let route = agent.resolve_login(host, login).ok().and_then(|endpoint| {
                    read_agent_route(agent, &hosts, &endpoint)
                        .ok()
                        .map(|route| (endpoint, route))
                });
                if let Some((endpoint, route)) = route {
                    if let Some(grant) = agent.account_grant_mut(&endpoint) {
                        grant.ssh_route = route;
                    }
                }
            } else if request.continuation().is_some()
                && !agent.account_policies.contains_key(&host.id)
            {
                agent.approve_temporary_account(host, login)?;
            }
        }
        // A one-time operation on a new runtime route must not downgrade remembered viewing.
        if matches!(decision, Decision::Once) && agent.host_visibility(host) == Mode::Allow {
            let grant = agent.ensure_host(host);
            if grant.view_token.is_empty() {
                grant.view_token = new_id();
            }
            continue;
        }
        if matches!(decision, Decision::Once) {
            agent.ensure_host(host).view_token = new_id();
        } else if uniform_allow {
            agent.ensure_host(host).ssh_route = read_route(&hosts, host)?;
        } else {
            agent.set_visibility(&hosts, host, mode);
        }
    }
    if approve && selected_accounts.is_empty() {
        if let (HostSelection::Runtime { key, .. }, Some(target)) =
            (&request.selection, &request.runtime)
        {
            if target.review_key(&next, &hosts, &e.owner).as_ref() != Ok(key) {
                e.finish(json!({"status":"error","operationId":id,"code":"scope_changed"}));
                return Err("scope_changed".into());
            }
        }
    }
    let agent = next.agent_access.agents.get_mut(&e.owner).ok_or("denied")?;
    if agent.managed_policy() && matches!(decision, Decision::Always) {
        if let Some((host, login, spec)) = request
            .runtime
            .as_deref()
            .and_then(remote::Target::project_scope)
        {
            spec.stage_account_directories(agent, &hosts, host, login)?;
        }
    }
    let result = approve.then(|| json!({"items":host_items(&next.agent_access.agents[&e.owner], &next, &hosts, &selected)}));
    if !approve {
        next.agent_access.direct_access = false;
    }
    next.agent_access.revision += 1;
    state.persist(&next)?;
    *cfg = next;
    if approve {
        e.disclosed_hosts = Some(HostDisclosure {
            since: Instant::now(),
            receipt: match &request.selection {
                HostSelection::Login { login: None, .. } => Some(HostListReceipt::Logins),
                HostSelection::ForwardStatus { rule, key, .. } => {
                    Some(HostListReceipt::ForwardStatus {
                        rule: rule.clone(),
                        key: key.clone(),
                    })
                }
                HostSelection::View => Some(HostListReceipt::Hosts),
                _ => None,
            },
            hosts: selected
                .iter()
                .map(|id| {
                    (
                        id.clone(),
                        cfg.agent_access.agents[&e.owner].hosts[id]
                            .view_token
                            .clone(),
                    )
                })
                .collect(),
        });
        if matches!(decision, Decision::Once)
            && matches!(
                request.selection,
                HostSelection::View | HostSelection::Forward { .. }
            )
            && (!cfg.agent_access.agents[&e.owner].unified_ssh
                || matches!(request.selection, HostSelection::Forward { .. }))
            && cfg.agent_access.agents[&e.owner].routine_preset()
        {
            e.temporary_hosts = Some(TemporaryHosts {
                routes: hosts
                    .iter()
                    .filter(|host| selected.contains(&host.id))
                    .filter_map(|host| {
                        Some((
                            host.id.clone(),
                            digest(&(
                                read_route(&hosts, host).ok()?,
                                cfg.agent_access.agents[&e.owner].host_policy_key(&host.id),
                            )),
                        ))
                    })
                    .collect(),
            });
        }
    }
    e.finish(if let Some(result) = result {
        json!({"status":"completed","operationId":id,"result":result})
    } else {
        json!({"status":"denied","operationId":id})
    });
    Ok(false)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Inventory {
    ConfigInventory,
    CanvasInventory,
}

impl Inventory {
    pub(super) fn key(self) -> String {
        digest(&("inventory", self))
    }

    pub(super) fn mode(self, agent: &Agent) -> Mode {
        agent
            .inventory_modes
            .get(&self)
            .copied()
            .unwrap_or_else(|| self.inherited_mode(agent))
    }
    pub(super) fn inherited_mode(self, agent: &Agent) -> Mode {
        if let Some(preset) = agent.software_preset.or(agent.preset) {
            return if preset == Preset::Prompt {
                Mode::Ask
            } else {
                Mode::Allow
            };
        }
        use Capability::*;
        let caps: &[Capability] = match self {
            Self::CanvasInventory => &[Canvas, LocalCanvas],
            Self::ConfigInventory => &[Host, Service, Forward, ServiceCommands],
        };
        caps.iter()
            .map(|cap| agent.general_mode(*cap))
            .max()
            .unwrap_or_default()
    }

    pub(super) fn pending(self, id: &str, agent: &Agent) -> Value {
        json!({"id":id,"kind":"approval","name":agent.name,"summary":json!({"inventory":self,"changes":{}})})
    }

    fn result(self, agent: &Agent, cfg: &Config, hosts: &[Host]) -> Result<Value, String> {
        match self {
            Self::ConfigInventory => Ok(config_inventory(agent, cfg, hosts)),
            Self::CanvasInventory => canvas::list(agent, cfg, hosts),
        }
    }

    pub(super) fn request(
        self,
        req: &mut Requests,
        owner: &str,
        cfg: &Config,
        hosts: &[Host],
    ) -> Result<Value, String> {
        let agent = &cfg.agent_access.agents[owner];
        let mode = self.mode(agent);
        let key = self.key();
        if mode == Mode::Deny
            && (agent.preset.is_some() || agent.inventory_modes.contains_key(&self))
        {
            return Err("denied".into());
        }
        if (agent.preset.is_none() && !agent.inventory_modes.contains_key(&self))
            || mode == Mode::Allow
        {
            return self.result(agent, cfg, hosts);
        }
        if let Some((id, _)) = req.entries.iter().find(|(_, e)| {
            e.owner == owner
                && e.waiting
                && matches!(e.work,Work::Inventory(kind) if kind.key()==key)
        }) {
            return Ok(json!({"status":"waiting_for_approval","operationId":id}));
        }
        let id = req.insert(owner, Work::Inventory(self), true)?;
        Ok(json!({"status":"waiting_for_approval","operationId":id,"notify":true}))
    }

    pub(super) fn allowed(self, agent: &Agent) -> bool {
        self.mode(agent) != Mode::Deny
    }

    pub(super) fn decide(
        self,
        state: &AppState,
        cfg: &mut Config,
        id: &str,
        e: &mut Entry,
        decision: Decision,
    ) -> Result<(), String> {
        let agent = cfg
            .agent_access
            .agents
            .get(&e.owner)
            .filter(|agent| self.allowed(agent))
            .ok_or("denied")?;

        let hosts = state.configured_hosts(cfg);
        let result = if matches!(decision, Decision::Always) {
            let mut next = cfg.clone();
            next.agent_access
                .agents
                .get_mut(&e.owner)
                .ok_or("denied")?
                .inventory_modes
                .insert(self, Mode::Allow);
            let result = self.result(&next.agent_access.agents[&e.owner], &next, &hosts)?;
            next.agent_access.revision += 1;
            state.persist(&next)?;
            *cfg = next;
            result
        } else {
            self.result(agent, cfg, &hosts)?
        };
        e.finish(json!({"status":"completed","operationId":id,"result":result}));
        e.disclosed_inventory = Some((self, digest(&result)));
        Ok(())
    }

    pub(super) fn receipt(
        self,
        cfg: &Config,
        agent: &Agent,
        hosts: &[Host],
    ) -> Result<Value, String> {
        if !self.allowed(agent) {
            return Err("denied".into());
        }
        self.result(agent, cfg, hosts)
    }
}

pub(super) fn set_group(
    agent: &mut Agent,
    config: &Config,
    hosts: &[Host],
    id: Option<&str>,
    caps: &BTreeSet<Capability>,
    enabled: bool,
) -> Result<(), String> {
    if caps.iter().any(|cap| {
        if cap.ssh() {
            !agent.managed_policy() && agent.unified_ssh == id.is_some()
        } else {
            id.is_some()
        }
    }) {
        return Err("invalid_capability".into());
    }
    if let Some(id) = id {
        let h = hosts
            .iter()
            .find(|h| h.id == id && managed(config, h))
            .ok_or("unknown_host")?;
        for &cap in caps {
            let inherited = agent.general_mode(cap);
            let g = agent.ensure_host(h);
            if !enabled {
                g.modes.insert(cap, Mode::Deny);
            } else if g.modes.get(&cap).copied().unwrap_or(inherited) == Mode::Deny {
                g.modes.insert(cap, Mode::Ask);
            }
        }
    } else {
        for &cap in caps {
            if enabled && agent.general_mode(cap) != Mode::Deny {
                continue;
            }
            let mode = if enabled { Mode::Ask } else { Mode::Deny };
            if cap == Capability::Create {
                agent.create_override = Some(mode);
            } else {
                agent.general_modes.insert(cap, mode);
            }
        }
    }
    Ok(())
}

pub(super) fn copy_host_policy(
    agent: &mut Agent,
    config: &Config,
    hosts: &[Host],
    source: &Host,
    ids: &BTreeSet<String>,
) -> Result<(), String> {
    let source_record = grant(agent, source).cloned();
    if agent.hosts.contains_key(&source.id) && source_record.is_none() {
        return Err("scope_changed".into());
    }
    let source_grant = source_record.clone().unwrap_or_default();
    let visibility = if agent.excluded_hosts.contains(&source.id) {
        Some(Mode::Deny)
    } else {
        source_grant.visibility
    };
    let source_route = read_route(hosts, source)?;
    let read = current_roots(agent, hosts, source, false)
        .cloned()
        .unwrap_or_default();
    let write = current_roots(agent, hosts, source, true)
        .cloned()
        .unwrap_or_default();
    let projects = project_roots(agent, hosts, source)
        .cloned()
        .unwrap_or_default();
    let workspace = directories(agent, hosts, source)
        .cloned()
        .unwrap_or_default();
    for id in ids.iter().filter(|id| *id != &source.id) {
        let h = hosts
            .iter()
            .find(|h| &h.id == id && managed(config, h))
            .ok_or("unknown_host")?;
        let route = read_route(hosts, h)?;
        preserve_config(agent, h);
        if source_record.is_none() {
            agent.hosts.remove(id);
            if visibility == Some(Mode::Deny) {
                agent.excluded_hosts.insert(id.clone());
            } else {
                agent.excluded_hosts.remove(id);
            }
            continue;
        }
        agent.excluded_hosts.remove(id);
        let g = agent.ensure_host(h);
        g.visibility = visibility;
        g.view_token = new_id();
        g.ssh_route = if source_grant.ssh_route == source_route {
            route.clone()
        } else {
            String::new()
        };
        g.capability_routes = source_grant
            .capability_routes
            .iter()
            .map(|(&cap, bound)| {
                (
                    cap,
                    if bound == &source_route {
                        route.clone()
                    } else {
                        String::new()
                    },
                )
            })
            .collect();
        g.modes.retain(|cap, _| !cap.ssh());
        g.modes.extend(
            source_grant
                .modes
                .iter()
                .filter(|(cap, _)| cap.ssh())
                .map(|(cap, mode)| (*cap, *mode)),
        );
        g.roots = read.clone();
        g.write_roots = write.clone();
        g.project_roots = projects.clone();
        g.directories = workspace.clone();
        g.read_route = route.clone();
        g.write_route = route.clone();
        g.project_route = route.clone();
        g.directory_route = route;
    }
    Ok(())
}

pub(super) fn copy_key(
    config: &Config,
    hosts: &[Host],
    agent: &str,
    ids: &BTreeSet<String>,
    source: &Host,
) -> Result<String, String> {
    let routes = hosts
        .iter()
        .filter(|h| ids.contains(&h.id) || h.id == source.id)
        .map(|h| Ok((identity(h), read_route(hosts, h)?)))
        .collect::<Result<Vec<_>, String>>()?;
    Ok(digest(&(
        agent,
        &source.id,
        ids,
        routes,
        config.agent_access.revision,
    )))
}
