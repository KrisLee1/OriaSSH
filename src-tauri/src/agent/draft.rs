//! The external draft is deliberately narrower than the desktop's persisted model.
use super::*;
use crate::commands::Service;
use crate::model::{Config, ForwardKind, Host, HostAppearance, Rule, RuleIcon, ServiceProtocol};
use crate::service::DirectProtocol;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Draft {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<HostFields>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service: Option<ServiceFields>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forward: Option<ForwardEdit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delete: Option<Removal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub login_id: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct HostFields {
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    appearance: Option<AppearanceEdit>,
    pub address: Option<String>,
    pub user: Option<String>,
    pub port: Option<u16>,
    #[serde(
        default,
        rename = "proxyJump",
        deserialize_with = "optional_field",
        skip_serializing_if = "Option::is_none"
    )]
    proxy_jump: Option<Option<String>>,
}
impl HostFields {
    fn changes_route(&self) -> bool {
        self.address.is_some()
            || self.user.is_some()
            || self.port.is_some()
            || self.proxy_jump.is_some()
    }
}
// Omitted fields preserve the current value; an explicit null clears that field.
fn optional_field<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AppearanceEdit {
    #[serde(
        default,
        deserialize_with = "optional_field",
        skip_serializing_if = "Option::is_none"
    )]
    icon: Option<Option<crate::model::RuleIcon>>,
    #[serde(
        default,
        deserialize_with = "optional_field",
        skip_serializing_if = "Option::is_none"
    )]
    color: Option<Option<String>>,
}
impl AppearanceEdit {
    fn apply(&self, icon: &mut Option<RuleIcon>, color: &mut Option<String>) {
        if let Some(value) = &self.icon {
            icon.clone_from(value);
        }
        if let Some(value) = &self.color {
            color.clone_from(value);
        }
    }

    fn fill(&mut self, defaults: HostAppearance) {
        self.icon.get_or_insert(defaults.icon);
        self.color.get_or_insert(defaults.color);
    }
}

// Prefer a named product over a port, which may be shared by unrelated services.
fn suggested_style(name: &str, port: Option<u16>, fallback: &str) -> HostAppearance {
    let lower = name.to_lowercase();
    let words: Vec<_> = lower.split(|c: char| !c.is_alphanumeric()).collect();
    let catalog = crate::model::connection_icon_catalog()["icons"]
        .as_array()
        .expect("icon list");
    let named = catalog
        .iter()
        .filter_map(|item| {
            let id = item["id"].as_str()?;
            let chinese = item["zh"].as_str()?.split_whitespace().next()?;
            let matched = words.contains(&id)
                || lower == id
                || (!chinese.is_ascii() && lower.contains(chinese));
            matched.then_some((item["category"] == "service", id))
        })
        .max_by_key(|(brand, id)| (*brand, id.len()))
        .map(|(_, id)| id);
    let alias = words.iter().find_map(|word| match *word {
        "vnc" | "rdp" => Some("remote-desktop"),
        "postgres" => Some("postgresql"),
        "web" | "http" | "https" => Some("globe"),
        "db" => Some("database"),
        "gpu" => Some("nvidia"),
        "jupyterlab" => Some("jupyter"),
        "rocky" | "debian" | "fedora" => Some("linux"),
        _ => None,
    });
    let id = named.or(alias).unwrap_or(match port {
        Some(5432) => "postgresql",
        Some(3306) => "mysql",
        Some(6379) => "redis",
        Some(5900..=5999) => "remote-desktop",
        Some(80 | 443 | 8080) => "globe",
        _ => fallback,
    });
    let color = match id {
        "nginx" | "gitea" | "mongodb" | "nvidia" | "linux" => "#67ad98",
        "redis" | "ubuntu" | "gitlab" => "#df7f78",
        "jupyter" | "apachetomcat" | "grafana" => "#e8b45f",
        "remote-desktop" | "brain" | "cpu" | "bot" => "#a58adf",
        "network" | "router" | "globe" | "workflow" => "#58b9c8",
        _ => "#5b9fe6",
    };
    HostAppearance {
        icon: Some(RuleIcon::Builtin(id.into())),
        color: Some(color.into()),
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ServiceFields {
    #[serde(skip_serializing_if = "Option::is_none")]
    appearance: Option<AppearanceEdit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    template: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    resource: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    executable: Option<String>,
    id: Option<String>,
    name: Option<String>,
    port: Option<u16>,
    #[serde(
        default,
        rename = "directProtocol",
        deserialize_with = "optional_field",
        skip_serializing_if = "Option::is_none"
    )]
    direct_protocol: Option<Option<DirectProtocol>>,
    #[serde(
        default,
        rename = "loginId",
        deserialize_with = "optional_field",
        skip_serializing_if = "Option::is_none"
    )]
    login_id: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    control: Option<crate::service_control::Control>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    commands: Vec<crate::commands::Action>,
    #[serde(
        default,
        rename = "removeCommands",
        skip_serializing_if = "Vec::is_empty"
    )]
    remove_commands: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ForwardFields {
    #[serde(skip_serializing_if = "Option::is_none")]
    appearance: Option<AppearanceEdit>,
    id: Option<String>,
    name: String,
    kind: ForwardKind,
    bind_address: String,
    bind_port: u16,
    #[serde(default)]
    target_host: String,
    #[serde(default)]
    target_port: u16,
    service_id: Option<String>,
    #[serde(
        default,
        deserialize_with = "optional_field",
        skip_serializing_if = "Option::is_none"
    )]
    service_protocol: Option<Option<ServiceProtocol>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    auto_connect: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reconnect: Option<crate::model::ReconnectPolicy>,
}
#[derive(Clone, Debug, Default)]
struct ForwardPolicy {
    auto_connect: Option<bool>,
    reconnect: Option<crate::model::ReconnectPolicy>,
}
impl ForwardFields {
    fn policy(&self) -> ForwardPolicy {
        ForwardPolicy {
            auto_connect: self.auto_connect,
            reconnect: self.reconnect.clone(),
        }
    }
}
impl ForwardPolicy {
    fn changes(&self) -> bool {
        self.auto_connect.is_some() || self.reconnect.is_some()
    }
    fn apply(&self, rule: &mut Rule) {
        if let Some(value) = self.auto_connect {
            rule.auto_connect = value;
        }
        if let Some(value) = &self.reconnect {
            rule.reconnect.clone_from(value);
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub(super) enum ForwardEdit {
    Route(ForwardFields),
    Services {
        id: String,
        #[serde(rename = "serviceIds")]
        service_ids: Vec<String>,
    },
    Metadata {
        id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        appearance: Option<AppearanceEdit>,
        #[serde(
            default,
            rename = "serviceProtocol",
            deserialize_with = "optional_field",
            skip_serializing_if = "Option::is_none"
        )]
        service_protocol: Option<Option<ServiceProtocol>>,
        #[serde(rename = "autoConnect", skip_serializing_if = "Option::is_none")]
        auto_connect: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        reconnect: Option<crate::model::ReconnectPolicy>,
    },
}

impl ForwardEdit {
    fn protocol_change(&self) -> Option<(Option<&str>, Option<ServiceProtocol>)> {
        match self {
            Self::Route(fields) => Some((fields.id.as_deref(), fields.service_protocol?)),
            Self::Metadata {
                id,
                service_protocol,
                ..
            } => Some((Some(id), (*service_protocol)?)),
            Self::Services { .. } => None,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Removal {
    kind: Resource,
    id: String,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Resource {
    Host,
    Service,
    Forward,
}

#[derive(Serialize)]
pub(super) struct LoginChoice<'a> {
    pub id: String,
    pub(super) user: &'a str,
    pub(super) label: &'a str,
}

pub(super) fn login_choices(host: &Host) -> impl Iterator<Item = LoginChoice<'_>> {
    let primary = (!host.credential_only).then(|| LoginChoice {
        id: crate::model::primary_login_id(&host.id),
        user: &host.user,
        label: &host.primary_login_label,
    });
    primary
        .into_iter()
        .chain(host.logins.iter().map(|login| LoginChoice {
            id: login.id.clone(),
            user: &login.user,
            label: &login.label,
        }))
}

pub(super) fn label(s: &str) -> bool {
    !s.trim().is_empty()
        && s.len() <= 256
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
fn address(s: &str) -> bool {
    label(s) && !s.chars().any(char::is_whitespace) && !s.contains(['/', '\\', '@'])
}

impl Draft {
    pub(super) fn requires_desktop_review(&self, c: &Config) -> bool {
        self.host
            .as_ref()
            .is_some_and(|h| h.proxy_jump.is_some() || self.host_id.is_some() && h.changes_route())
            || self.service.as_ref().is_some_and(|s| {
                s.control.is_some()
                    || s.login_id.is_some()
                    || s.port.is_some()
                        && c.services
                            .iter()
                            .any(|saved| Some(&saved.id) == s.id.as_ref() && s.port != saved.port)
            })
            || match &self.forward {
                Some(ForwardEdit::Route(f)) => f.policy().changes(),
                Some(ForwardEdit::Metadata {
                    auto_connect,
                    reconnect,
                    ..
                }) => auto_connect.is_some() || reconnect.is_some(),
                _ => false,
            }
    }

    pub(super) fn desktop_review(
        &self,
        c: &Config,
        hosts: &[Host],
        original: Option<&Host>,
    ) -> Value {
        let mut review = json!({});
        let endpoint = |h: &Host| json!({"id":h.id,"name":h.name,"address":h.address,"port":h.port,"user":h.user});
        if let Some(fields) = self.host.as_ref().filter(|f| f.changes_route()) {
            let mut proposed = original.cloned().unwrap_or_else(|| Host {
                id: "<new host>".into(),
                ..Default::default()
            });
            if let Some(value) = &fields.name {
                proposed.name.clone_from(value);
            }
            if let Some(value) = &fields.address {
                proposed.address.clone_from(value);
            }
            if let Some(value) = &fields.user {
                proposed.user.clone_from(value);
            }
            if let Some(value) = fields.port {
                proposed.port = value;
            }
            if let Some(value) = &fields.proxy_jump {
                proposed.proxy_jump.clone_from(value);
            }
            let path = |host: &Host| {
                let mut route = crate::model::resolve_jumps(hosts, host).unwrap_or_default();
                route.push(host.clone());
                route.iter().map(&endpoint).collect::<Vec<_>>()
            };
            review["route"] = json!({"before":original.map(path),"after":path(&proposed)});
        }
        if let Some(service) = &self.service {
            let saved = service
                .id
                .as_ref()
                .and_then(|id| c.services.iter().find(|s| &s.id == id));
            if let Some(login) = &service.login_id {
                let before = original.and_then(|host| saved?.execution_login(host, None).ok());
                let after = original.and_then(|host| {
                    if let Some(login) = login {
                        host.login(Some(login)).ok()
                    } else {
                        host.default_login().ok()
                    }
                });
                review["login"] = json!({"before":before.as_ref().map(&endpoint),"after":after.as_ref().map(&endpoint),"useDefault":login.is_none()});
            }
            if let Some(control) = &service.control {
                let inspect = |probe: &crate::service_control::StatusProbe| {
                    service
                        .commands
                        .iter()
                        .find(|action| action.id == probe.action_id)
                        .or_else(|| {
                            saved?
                                .actions
                                .iter()
                                .find(|action| action.id == probe.action_id)
                        })
                        .and_then(|action| {
                            action
                                .for_execution(service.port.or_else(|| saved?.port))
                                .ok()
                        })
                        .map(|action| action.command)
                };
                review["probes"] = json!({
                    "control":control,
                    "statusCommand":control.status_probe.as_ref().and_then(inspect),
                });
            }
            if let Some(port) = service
                .port
                .filter(|port| saved.is_some_and(|s| s.port != Some(*port)))
            {
                let forwards: Vec<_> = c
                    .rules
                    .iter()
                    .filter(|rule| {
                        saved.is_some_and(|s| s.rule_ids.contains(&rule.id))
                            && rule.kind != ForwardKind::D
                    })
                    .map(|rule| {
                        let before = if rule.kind == ForwardKind::L {
                            rule.target_port
                        } else {
                            rule.bind_port
                        };
                        json!({"name":rule.name,"kind":rule.kind,"from":before,"to":port})
                    })
                    .collect();
                review["ports"] =
                    json!({"from":saved.and_then(|s| s.port),"to":port,"forwards":forwards});
            }
        }
        let policy = match &self.forward {
            Some(ForwardEdit::Route(f)) => Some((f.id.as_ref(), f.policy(), Some(f))),
            Some(ForwardEdit::Metadata {
                id,
                auto_connect,
                reconnect,
                ..
            }) => Some((
                Some(id),
                ForwardPolicy {
                    auto_connect: *auto_connect,
                    reconnect: reconnect.clone(),
                },
                None,
            )),
            _ => None,
        };
        if let Some((id, policy, route)) = policy.filter(|(_, policy, _)| policy.changes()) {
            let rule = id.and_then(|id| c.rules.iter().find(|r| &r.id == id));
            review["forwardPolicy"] = json!({
                "autoConnect":policy.auto_connect,
                "reconnect":policy.reconnect,
                "command":rule.filter(|r| !r.no_remote_command).map(|r| &r.remote_command),
                "kind":route.map(|r| r.kind).or_else(|| rule.map(|r| r.kind)),
                "bindAddress":route.map(|r| &r.bind_address).or_else(|| rule.map(|r| &r.bind_address)),
                "bindPort":route.map(|r| r.bind_port).or_else(|| rule.map(|r| r.bind_port)),
                "targetHost":route.map(|r| &r.target_host).or_else(|| rule.map(|r| &r.target_host)),
                "targetPort":route.map(|r| r.target_port).or_else(|| rule.map(|r| r.target_port)),
            });
        }
        review
    }
    pub(super) fn protocol_changes(&self, c: &Config) -> Value {
        let mut changes = json!({});
        if let Some(service) = &self.service {
            if let Some(to) = service.direct_protocol {
                let from = service
                    .id
                    .as_ref()
                    .and_then(|id| c.services.iter().find(|s| &s.id == id))
                    .and_then(|s| s.direct_protocol);
                changes["service"] = json!({"from":from,"to":to});
            }
        }
        if let Some((id, to)) = self.forward.as_ref().and_then(ForwardEdit::protocol_change) {
            let from = id
                .and_then(|id| c.rules.iter().find(|rule| rule.id == id))
                .and_then(|rule| rule.service_protocol);
            changes["forward"] = json!({"from":from,"to":to});
        }
        changes
    }

    pub(super) fn fill_new_styles(&mut self, c: &Config) {
        if let Some(host) = self.host.as_mut().filter(|_| self.host_id.is_none()) {
            let style = suggested_style(host.name.as_deref().unwrap_or(""), None, "server");
            host.appearance
                .get_or_insert_with(Default::default)
                .fill(style);
        }
        if let Some(service) = self.service.as_mut().filter(|s| s.id.is_none()) {
            if let Some(preset) = service
                .template
                .as_deref()
                .and_then(|id| crate::service_templates::catalog::lookup(id).ok())
            {
                service.name.get_or_insert_with(|| preset.name.clone());
                service.port = service.port.or(preset.port);
                service
                    .appearance
                    .get_or_insert_with(Default::default)
                    .fill(HostAppearance {
                        icon: Some(RuleIcon::Builtin(preset.icon.clone())),
                        color: Some(preset.color.clone()),
                    });
            }
            let style = suggested_style(
                service.name.as_deref().unwrap_or(""),
                service.port,
                "server-cog",
            );
            service
                .appearance
                .get_or_insert_with(Default::default)
                .fill(style);
        }
        if let Some(ForwardEdit::Route(f)) = &mut self.forward {
            if f.id.is_some() {
                return;
            }
            let port = if f.kind == ForwardKind::R {
                f.bind_port
            } else {
                f.target_port
            };
            let mut style = suggested_style(&f.name, Some(port), "network");
            let linked = f
                .service_id
                .as_ref()
                .or_else(|| self.service.as_ref()?.id.as_ref());
            if let Some(s) = linked.and_then(|id| c.services.iter().find(|s| &s.id == id)) {
                style.icon = s.icon.clone().or(style.icon);
                style.color = s.color.clone().or(style.color);
            }
            if let Some(s) = &self.service {
                if f.service_id.is_none() || f.service_id == s.id {
                    if let Some(edit) = &s.appearance {
                        edit.apply(&mut style.icon, &mut style.color);
                    }
                }
            }
            f.appearance
                .get_or_insert_with(Default::default)
                .fill(style);
        }
    }
    pub(super) fn template_preview(&self, c: &Config) -> Option<Value> {
        let service = self.service.as_ref()?;
        let preset =
            crate::service_templates::catalog::lookup(service.template.as_deref()?).ok()?;
        let current = service
            .id
            .as_ref()
            .and_then(|id| c.services.iter().find(|s| &s.id == id));
        let port = current
            .and_then(|s| s.port)
            .or(service.port)
            .or(preset.port);
        let mut template = preset
            .for_agent(service.resource.as_deref(), service.executable.as_deref())
            .ok()?;
        if let Some(launcher) = template
            .actions
            .iter()
            .find(|a| a.kind == "start")
            .and_then(|a| a.systemd_launch.as_ref())
        {
            let unit = launcher.unit.clone();
            crate::commands::prepare_systemd_controls(&mut template.actions, &unit);
        }
        let actions = template
            .actions
            .iter()
            .map(|action| action.for_execution(port))
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        let previous = current.map(|s| {
            let mut copy = s.clone();
            copy.prepare_managed_actions();
            let actions: Vec<_> = copy.actions.iter().map(|a| a.for_execution(copy.port).unwrap_or_else(|_| a.clone())).collect();
            json!({"name":s.name,"actions":actions,"control":s.control,"noLocalEnvironment":s.no_local_environment})
        });
        Some(
            json!({"name":service.name.as_ref().unwrap_or(&preset.name),"commands":actions,"control":template.control,"previous":previous,"port":port}),
        )
    }
    pub(super) fn destructive(&self) -> bool {
        self.delete.is_some()
            || self.service.as_ref().is_some_and(|s| {
                !s.remove_commands.is_empty() || s.id.is_some() && s.template.is_some()
            })
    }
    pub(super) fn edits_commands(&self) -> bool {
        self.service.as_ref().is_some_and(|s| {
            s.template.is_some()
                || s.control.is_some()
                || !s.commands.is_empty()
                || !s.remove_commands.is_empty()
        })
    }
    pub(super) fn needs(&self, c: &Config) -> Vec<Capability> {
        let mut v = vec![];
        if self.host.is_some() || self.login_id.is_some() {
            v.push(if self.host_id.is_none() {
                Capability::Create
            } else {
                Capability::Host
            });
        }
        if self.service.is_some()
            || self.forward.as_ref().is_some_and(|f| {
                matches!(f, ForwardEdit::Services { .. })
                    || matches!(f, ForwardEdit::Route(route) if route.service_id.is_some())
            })
        {
            v.push(Capability::Service)
        }
        if self.edits_commands() {
            v.push(Capability::ServiceCommands);
        }
        if self.forward.is_some() {
            v.push(Capability::Forward)
        }
        if self.changes_linked_port(c) && !v.contains(&Capability::Forward) {
            v.push(Capability::Forward);
        }
        if let Some(del) = &self.delete {
            v.push(Capability::Delete);
            v.push(match del.kind {
                Resource::Host => Capability::Host,
                Resource::Service => Capability::Service,
                Resource::Forward => Capability::Forward,
            })
        }
        if let (Some(del), Some(host)) = (&self.delete, &self.host_id) {
            match del.kind {
                Resource::Host => {
                    if c.rules.iter().any(|r| &r.host_id == host) {
                        v.push(Capability::Forward)
                    }
                    if c.services.iter().any(|s| s.host_ids.contains(host)) {
                        v.push(Capability::Service)
                    }
                }
                Resource::Forward if c.services.iter().any(|s| s.rule_ids.contains(&del.id)) => {
                    v.push(Capability::Service)
                }
                _ => {}
            }
        }
        v
    }
    pub(super) fn changes_linked_port(&self, c: &Config) -> bool {
        self.service.as_ref().is_some_and(|f| {
            f.port.is_some()
                && c.services.iter().any(|s| {
                    Some(&s.id) == f.id.as_ref() && s.port != f.port && !s.rule_ids.is_empty()
                })
        })
    }
    // An edit to a shared service affects its other owners even when submitted from one host.
    pub(super) fn shared_owners(&self, c: &Config) -> BTreeSet<String> {
        let Some(host) = &self.host_id else {
            return BTreeSet::new();
        };
        let service_id = self.service.as_ref().and_then(|s| s.id.as_ref());
        c.services
            .iter()
            .filter(|s| {
                s.host_ids.contains(host)
                    && (service_id == Some(&s.id)
                        || match &self.forward {
                            Some(ForwardEdit::Services { id, service_ids }) => {
                                service_ids.contains(&s.id) != s.rule_ids.contains(id)
                            }
                            Some(ForwardEdit::Route(route)) if route.kind == ForwardKind::D => {
                                route.service_id.as_ref() == Some(&s.id)
                            }
                            _ => false,
                        })
            })
            .flat_map(|s| s.host_ids.iter().filter(|h| *h != host).cloned())
            .collect()
    }
    pub(super) fn deleted_service(&self) -> Option<&str> {
        self.delete
            .as_ref()
            .filter(|d| matches!(d.kind, Resource::Service))
            .map(|d| d.id.as_str())
    }

    pub(super) fn affected(&self, c: &Config, hosts: &[Host]) -> Value {
        let Some(del) = &self.delete else {
            return Value::Null;
        };
        if let Some(id) = self.deleted_service() {
            let impact = super::super::command_api::ServiceDeletionImpact::collect(
                c,
                hosts,
                &BTreeSet::from([id]),
            );
            let deleted = c
                .services
                .iter()
                .filter(|s| s.id == id)
                .map(|s| json!({"id":s.id,"name":s.name}))
                .collect::<Vec<_>>();
            let forwards = impact.forwards.iter().map(|r|json!({"id":r.id,"name":r.name,"hostId":r.host_id,"bindAddress":r.bind_address,"bindPort":r.bind_port})).collect::<Vec<_>>();
            return json!({"services":deleted,"forwards":forwards,"unlinkedServices":impact.unlinked_services,"revision":digest(&impact)});
        }
        let host = self.host_id.as_deref().unwrap_or_default();
        let rules: Vec<_> = c
            .rules
            .iter()
            .filter(|r| {
                r.host_id == host
                    && match del.kind {
                        Resource::Host => true,
                        Resource::Forward => r.id == del.id,
                        Resource::Service => c
                            .services
                            .iter()
                            .any(|s| s.id == del.id && s.rule_ids.contains(&r.id)),
                    }
            })
            .map(|r| json!({"name":r.name,"id":r.id}))
            .collect();
        let services: Vec<_> = c
            .services
            .iter()
            .filter(|s| {
                s.host_ids.iter().any(|id| id == host)
                    && match del.kind {
                        Resource::Host => true,
                        Resource::Service => s.id == del.id,
                        Resource::Forward => s.rule_ids.contains(&del.id),
                    }
            })
            .map(|s| json!({"name":s.name,"id":s.id}))
            .collect();
        json!({"services":services,"forwards":rules})
    }

    pub(super) fn prepare(
        &self,
        state: &AppState,
        c: &mut Config,
        effective: Option<&Host>,
        hosts: &[Host],
        ids: &[String; 3],
    ) -> Result<Value, String> {
        if let Some(id) = &self.login_id {
            let host = effective.ok_or("denied")?;
            let login = login_choices(host)
                .find(|login| &login.id == id)
                .ok_or("unknown_login")?;
            let default_id = (id != &crate::model::primary_login_id(&host.id)).then(|| id.clone());
            if let Some(metadata) = c.host_metadata.get_mut(&host.id) {
                metadata.default_login_id.clone_from(&default_id);
                if let Some(snapshot) = c.host_snapshots.get_mut(&host.id) {
                    snapshot.default_login_id = default_id;
                }
            } else if let Some(manual) = c.hosts.iter_mut().find(|h| h.id == host.id) {
                manual.default_login_id = default_id;
            } else {
                return Err("source_read_only".into());
            }
            return Ok(json!({"hostId":host.id,"login":login}));
        }
        if self.delete.is_some()
            && (self.host.is_some() || self.service.is_some() || self.forward.is_some())
            || self.needs(c).is_empty()
        {
            return Err("invalid_draft".into());
        }
        let mut host = match (effective, &self.host) {
            (Some(h), _) => h.clone(),
            (None, Some(f)) if self.host_id.is_none() => {
                let address_value = f
                    .address
                    .as_deref()
                    .filter(|a| address(a))
                    .ok_or("invalid_address")?;
                let user = f
                    .user
                    .as_deref()
                    .filter(|u| label(u) && crate::model::valid_ssh_user(u))
                    .ok_or("invalid_user")?;
                let port = f.port.unwrap_or(22);
                if port == 0 {
                    return Err("invalid_port".into());
                }
                Host {
                    id: ids[0].clone(),
                    name: f.name.clone().ok_or("invalid_name")?,
                    address: address_value.into(),
                    user: user.into(),
                    port,
                    source: "manual".into(),
                    ..Default::default()
                }
            }
            _ => return Err("denied".into()),
        };
        let mut result = json!({"hostId":host.id});
        if let Some(f) = &self.host {
            if f.name.as_deref().is_some_and(|name| !label(name))
                || (f.name.is_none() && f.appearance.is_none() && !f.changes_route())
            {
                return Err("invalid_name".into());
            }
            if f.changes_route() {
                if effective.is_some() && !c.hosts.iter().any(|saved| saved.id == host.id) {
                    return Err("source_read_only".into());
                }
                if let Some(value) = &f.address {
                    if !address(value) {
                        return Err("invalid_address".into());
                    }
                    host.address.clone_from(value);
                }
                if let Some(value) = &f.user {
                    if !crate::model::valid_ssh_user(value) || !label(value) {
                        return Err("invalid_user".into());
                    }
                    host.user.clone_from(value);
                }
                if let Some(value) = f.port {
                    if value == 0 {
                        return Err("invalid_port".into());
                    }
                    host.port = value;
                }
                if let Some(value) = &f.proxy_jump {
                    if value.as_ref().is_some_and(|route| !label(route)) {
                        return Err("invalid_jump".into());
                    }
                    host.proxy_jump.clone_from(value);
                }
                let mut proposed = hosts.to_vec();
                proposed.retain(|candidate| candidate.id != host.id);
                proposed.push(host.clone());
                for candidate in &proposed {
                    if candidate.id == host.id
                        || crate::model::rule_uses_host(
                            &Rule {
                                host_id: candidate.id.clone(),
                                ..Default::default()
                            },
                            &proposed,
                            &host.id,
                        )
                    {
                        crate::model::resolve_jumps(&proposed, candidate)?;
                    }
                }
            }
            if let Some(name) = &f.name {
                host.name.clone_from(name);
            }
            if let Some(appearance) = &f.appearance {
                let mut style = host.appearance.clone().unwrap_or_default();
                appearance.apply(&mut style.icon, &mut style.color);
                style.validate()?;
                host.appearance = (style.icon.is_some() || style.color.is_some()).then_some(style);
            }
            if effective.is_none() {
                c.hosts.push(host.clone());
            } else if let Some(metadata) = c.host_metadata.get_mut(&host.id) {
                metadata.name.clone_from(&host.name);
                metadata.appearance.clone_from(&host.appearance);
            } else if let Some(manual) = c.hosts.iter_mut().find(|h| h.id == host.id) {
                manual.name.clone_from(&host.name);
                manual.appearance.clone_from(&host.appearance);
                manual.address.clone_from(&host.address);
                manual.user.clone_from(&host.user);
                manual.port = host.port;
                manual.proxy_jump.clone_from(&host.proxy_jump);
            } else {
                return Err("source_read_only".into());
            }
        }
        if let Some(removal) = &self.delete {
            match removal.kind {
                Resource::Host => {
                    if removal.id != host.id {
                        return Err("denied".into());
                    }
                    let impact =
                        state.host_deletion_impact(c, &host.id, &state.deletion_hosts(c))?;
                    if impact.rules.iter().any(|r| {
                        r.host_id != host.id
                            || state
                                .runtimes
                                .lock()
                                .unwrap()
                                .get(&r.id)
                                .is_some_and(|runtime| {
                                    !matches!(
                                        runtime.status.as_str(),
                                        "failed" | "stopped" | "needs-attention" | "tested"
                                    )
                                })
                    }) || impact
                        .services
                        .iter()
                        .any(|s| !s.remove || service_busy(state, &s.id))
                        || impact.active
                        || state
                            .runtimes
                            .lock()
                            .unwrap()
                            .get(&format!("host-test:{}", host.id))
                            .is_some_and(|r| {
                                !matches!(
                                    r.status.as_str(),
                                    "failed" | "stopped" | "needs-attention" | "tested"
                                )
                            })
                    {
                        return Err("resource_in_use".into());
                    }
                    result["deletedForwardIds"] =
                        json!(impact.rules.iter().map(|r| &r.id).collect::<Vec<_>>());
                    c.rules.retain(|r| r.host_id != host.id);
                    c.services
                        .retain(|s| !impact.services.iter().any(|i| i.id == s.id));
                    c.hosts.retain(|h| h.id != host.id);
                    c.host_metadata.remove(&host.id);
                    c.host_snapshots.remove(&host.id);
                    c.hidden_hosts.retain(|id| id != &host.id);
                    c.agent_access.forget_host(&host.id);
                }
                Resource::Service => {
                    let selected = BTreeSet::from([removal.id.as_str()]);
                    let impact = super::super::command_api::ServiceDeletionImpact::collect(
                        c, hosts, &selected,
                    );
                    let removed = impact
                        .remove(state, c, &selected)
                        .map_err(|_| "resource_in_use")?;
                    result["deletedForwardIds"] = json!(removed);
                }
                Resource::Forward => {
                    let rule = c
                        .rules
                        .iter()
                        .find(|r| r.host_id == host.id && r.id == removal.id)
                        .ok_or("denied")?;
                    if c.services.iter().any(|s| {
                        s.rule_ids.contains(&rule.id)
                            && (s.host_ids != [host.id.clone()] || service_busy(state, &s.id))
                    }) {
                        return Err("resource_in_use".into());
                    }
                    for s in c
                        .services
                        .iter_mut()
                        .filter(|s| s.rule_ids.contains(&removal.id))
                    {
                        s.rule_ids.retain(|rid| rid != &removal.id);
                        s.revision = new_id();
                    }
                    c.rules.retain(|r| r.id != removal.id);
                    result["deletedForwardIds"] = json!([removal.id]);
                }
            }
            result["deletedId"] = json!(removal.id);
            return Ok(result);
        }
        if let Some(f) = &self.service {
            if (f.resource.is_some() || f.executable.is_some()) && f.template.is_none() {
                return Err("template_required".into());
            }
            if f.template.is_some()
                && (f.control.is_some() || !f.commands.is_empty() || !f.remove_commands.is_empty())
            {
                return Err("template_conflicts_with_commands".into());
            }
            if f.name.as_deref().is_some_and(|name| !label(name))
                || (f.name.is_none()
                    && f.port.is_none()
                    && f.direct_protocol.is_none()
                    && f.login_id.is_none()
                    && !self.edits_commands()
                    && f.appearance.is_none())
            {
                return Err("invalid_name".into());
            }
            let id = f.id.as_ref().unwrap_or(&ids[1]);
            let mut service = if f.id.is_some() {
                let old = c
                    .services
                    .iter()
                    .find(|s| &s.id == id && s.host_ids.contains(&host.id))
                    .ok_or("denied")?;
                if f.template.is_some() && f.port.is_some() && f.port != old.port {
                    return Err("template_preserves_port".into());
                }
                if service_busy(state, id) {
                    return Err("resource_in_use".into());
                }
                let mut s = old.clone();
                if let Some(name) = &f.name {
                    s.name.clone_from(name);
                }
                if let Some(port) = f.port {
                    s.port = Some(port);
                }
                s.revision = new_id();
                s
            } else {
                if c.services.len() >= 256 {
                    return Err("service_limit".into());
                }
                Service {
                    id: id.clone(),
                    name: f.name.clone().ok_or("invalid_name")?,
                    port: f.port,
                    host_ids: vec![host.id.clone()],
                    rule_ids: vec![],
                    execution_enabled: false,
                    revision: new_id(),
                    login_by_host: Default::default(),
                    direct_protocol: None,
                    category: None,
                    color: None,
                    icon: None,
                    execution_host_id: String::new(),
                    no_local_environment: true,
                    actions: vec![],
                    control: Default::default(),
                }
            };
            if let Some(id) = &f.template {
                let preset = crate::service_templates::catalog::lookup(id)?;
                let template = preset.for_agent(f.resource.as_deref(), f.executable.as_deref())?;
                service.port = service.port.or(preset.port);
                service.name = f.name.clone().unwrap_or_else(|| preset.name.clone());
                service.icon = Some(RuleIcon::Builtin(preset.icon.clone()));
                service.color = Some(preset.color.clone());
                service.actions = template.actions;
                service.control = template.control;
                service.category = Some(preset.category.clone());
            }
            if let Some(edit) = &f.appearance {
                edit.apply(&mut service.icon, &mut service.color);
            }
            if let Some(protocol) = f.direct_protocol {
                service.direct_protocol = protocol;
                result["directProtocol"] = json!(protocol);
            }
            if let Some(login) = &f.login_id {
                if let Some(login) = login {
                    host.login(Some(login))?;
                    service.login_by_host.insert(host.id.clone(), login.clone());
                } else {
                    service.login_by_host.remove(&host.id);
                }
            }
            if let Some(control) = &f.control {
                service.control.clone_from(control);
            }
            let mut changed = BTreeSet::new();
            for id in &f.remove_commands {
                if !changed.insert(id) || !service.actions.iter().any(|action| &action.id == id) {
                    return Err("invalid_action_id".into());
                }
                service.actions.retain(|action| &action.id != id);
            }
            for action in &f.commands {
                if !changed.insert(&action.id) || !label(&action.id) || !label(&action.label) {
                    return Err("invalid_action_id".into());
                }
                if let Some(old) = service.actions.iter_mut().find(|item| item.id == action.id) {
                    if !action.confirm
                        && !f
                            .control
                            .as_ref()
                            .and_then(|p| p.status_probe.as_ref())
                            .is_some_and(|probe| probe.action_id == action.id)
                    {
                        let mut approved = old.clone();
                        approved.label.clone_from(&action.label);
                        if digest(&approved) != digest(action) {
                            return Err("confirmation_required".into());
                        }
                    }
                    *old = action.clone();
                } else {
                    if !action.confirm
                        && !f
                            .control
                            .as_ref()
                            .and_then(|p| p.status_probe.as_ref())
                            .is_some_and(|probe| probe.action_id == action.id)
                    {
                        return Err("confirmation_required".into());
                    }
                    service.actions.push(action.clone());
                }
            }
            service.validate()?;
            if self.changes_linked_port(c) {
                let port = service.port.ok_or("service_port_required")?;
                for rule in c
                    .rules
                    .iter_mut()
                    .filter(|rule| service.rule_ids.contains(&rule.id))
                {
                    match rule.kind {
                        ForwardKind::L => rule.target_port = port,
                        ForwardKind::R => rule.bind_port = port,
                        ForwardKind::D => continue,
                    }
                    rule.validate()?;
                }
            }
            c.services.retain(|s| &s.id != id);
            c.services.push(service);
            result["serviceId"] = json!(id);
        }
        if let Some(ForwardEdit::Services { id, service_ids }) = &self.forward {
            let rule = c
                .rules
                .iter()
                .find(|r| &r.id == id && r.host_id == host.id)
                .ok_or("denied")?;
            if rule.kind != ForwardKind::D {
                return Err("dynamic_forward_required".into());
            }
            let selected: BTreeSet<_> = service_ids.iter().collect();
            if selected.len() != service_ids.len() || service_ids.len() > 256 {
                return Err("invalid_draft".into());
            }
            for sid in service_ids {
                if !c
                    .services
                    .iter()
                    .any(|s| s.id == *sid && s.host_ids.contains(&host.id))
                {
                    return Err("denied".into());
                }
            }
            let mut links = Vec::new();
            for service in &c.services {
                let linked = service.rule_ids.contains(id);
                let keep = selected.contains(&service.id);
                if linked || keep {
                    if !service.host_ids.contains(&host.id) {
                        return Err("denied".into());
                    }
                    if linked != keep && service_busy(state, &service.id) {
                        return Err("resource_in_use".into());
                    }
                    links.push(super::super::command_api::ServiceLink {
                        id: service.id.clone(),
                        revision: service.revision.clone(),
                        selected: keep,
                    });
                }
            }
            super::super::command_api::bind_rule_services(c, id, &host.id, &links)?;
            result["forwardId"] = json!(id);
            result["serviceIds"] = json!(service_ids);
        }
        if let Some(ForwardEdit::Metadata {
            id,
            appearance,
            service_protocol,
            auto_connect,
            reconnect,
        }) = &self.forward
        {
            let policy = ForwardPolicy {
                auto_connect: *auto_connect,
                reconnect: reconnect.clone(),
            };
            if appearance.is_none() && service_protocol.is_none() && !policy.changes() {
                return Err("invalid_draft".into());
            }
            let rule = c
                .rules
                .iter_mut()
                .find(|r| &r.id == id && r.host_id == host.id)
                .ok_or("denied")?;
            if let Some(edit) = appearance {
                edit.apply(&mut rule.icon, &mut rule.color);
            }
            if let Some(protocol) = service_protocol {
                set_forward_protocol(rule, *protocol)?;
                result["serviceProtocol"] = json!(protocol);
            }
            policy.apply(rule);
            rule.validate()?;
            result["forwardId"] = json!(id);
        }
        if let Some(ForwardEdit::Route(f)) = &self.forward {
            let policy = f.policy();
            if !label(&f.name)
                || !address(&f.bind_address)
                || (f.kind != ForwardKind::D && !address(&f.target_host))
            {
                return Err("invalid_forward".into());
            }
            let id = f.id.as_ref().unwrap_or(&ids[2]);
            let mut rule = if f.id.is_some() {
                let old = c
                    .rules
                    .iter()
                    .find(|r| &r.id == id && r.host_id == host.id)
                    .ok_or("denied")?;
                if !old.no_remote_command || !old.remote_command.is_empty() {
                    return Err("desktop_review_required".into());
                }
                if old.auto_connect && !policy.changes() {
                    return Err("desktop_review_required".into());
                }
                old.clone()
            } else {
                Rule {
                    id: id.clone(),
                    host_id: host.id.clone(),
                    ..Default::default()
                }
            };
            if let Some(edit) = &f.appearance {
                edit.apply(&mut rule.icon, &mut rule.color);
            }
            rule.name.clone_from(&f.name);
            rule.kind = f.kind;
            rule.bind_address.clone_from(&f.bind_address);
            rule.bind_port = f.bind_port;
            rule.target_host.clone_from(&f.target_host);
            rule.target_port = f.target_port;
            policy.apply(&mut rule);
            if let Some(protocol) = f.service_protocol {
                set_forward_protocol(&mut rule, protocol)?;
                result["serviceProtocol"] = json!(protocol);
            }
            let requested = f.service_id.as_deref().or(result["serviceId"].as_str());
            if rule.kind == ForwardKind::D {
                if let Some(sid) = requested {
                    let service = c
                        .services
                        .iter_mut()
                        .find(|s| s.id == sid && s.host_ids.contains(&host.id))
                        .ok_or("denied")?;
                    if !service.rule_ids.contains(id) {
                        if service_busy(state, sid) {
                            return Err("resource_in_use".into());
                        }
                        service.rule_ids.push(id.clone());
                        service.revision = new_id();
                        service.validate()?;
                    }
                }
            } else {
                let mut existing = c.services.iter().filter(|s| s.rule_ids.contains(id));
                let first = existing.next().map(|s| s.id.clone());
                if existing.next().is_some()
                    || (requested.is_some() && first.is_some() && requested != first.as_deref())
                {
                    return Err("service_link_conflict".into());
                }
                if let Some(sid) = requested.or(first.as_deref()) {
                    let s = owned_service(c, &host.id, sid)?;
                    let port = s.port.ok_or("service_port_required")?;
                    if service_busy(state, sid)
                        || (if rule.kind == ForwardKind::L {
                            rule.target_port
                        } else {
                            rule.bind_port
                        }) != port
                    {
                        return Err("service_link_conflict".into());
                    }
                    if first.is_none() {
                        let s = c.services.iter_mut().find(|s| s.id == sid).unwrap();
                        s.rule_ids.push(id.clone());
                        s.revision = new_id();
                        s.validate()?;
                    }
                }
            }
            rule.resolve_host_login(&host);
            host.login(rule.login_identity_id.as_deref())?;
            rule.validate()?;
            c.rules.retain(|r| &r.id != id);
            c.rules.push(rule);
            result["forwardId"] = json!(id);
        }
        if self.service.is_some() || self.forward.is_some() {
            c.host_snapshots
                .insert(host.id.clone(), super::super::host_checkpoint(host));
        }
        Ok(result)
    }
}
fn set_forward_protocol(rule: &mut Rule, protocol: Option<ServiceProtocol>) -> Result<(), String> {
    if rule.kind == ForwardKind::D && protocol.is_some() {
        return Err("fixed_forward_required".into());
    }
    rule.service_protocol = protocol;
    Ok(())
}
fn owned_service<'a>(c: &'a Config, host: &str, id: &str) -> Result<&'a Service, String> {
    c.services
        .iter()
        .find(|s| s.id == id && s.host_ids.len() == 1 && s.host_ids[0] == host)
        .ok_or_else(|| "denied".into())
}
fn service_busy(state: &AppState, id: &str) -> bool {
    state.terminals.busy(id)
        || state
            .commands
            .list()
            .iter()
            .any(|r| r.active() && r.service_id == id)
}
