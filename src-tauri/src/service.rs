//! Resolve launch URLs from saved hosts and services, or from active forwards.
use crate::model::{ForwardKind, Host, Rule, Runtime, ServiceProtocol};
use std::net::IpAddr;

fn loopback(host: &str) -> bool {
    host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
        || host.eq_ignore_ascii_case("localhost")
        || host.to_ascii_lowercase().ends_with(".localhost")
}

pub(crate) fn remote_loopback(rule: &Rule) -> bool {
    rule.kind == ForwardKind::R && loopback(&rule.bind_address)
}

fn authority(host: &str) -> Result<String, String> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(match ip {
            IpAddr::V4(_) => ip.to_string(),
            IpAddr::V6(_) => format!("[{ip}]"),
        });
    }
    if host.is_empty()
        || host.len() > 253
        || !host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return Err(crate::native_message::plain("serviceAddress"));
    }
    Ok(host.into())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DirectProtocol {
    Http,
    Https,
    Vnc,
    Postgresql,
    Mysql,
    Mongodb,
    Redis,
    Rediss,
}

impl From<ServiceProtocol> for DirectProtocol {
    fn from(protocol: ServiceProtocol) -> Self {
        match protocol {
            ServiceProtocol::Http => Self::Http,
            ServiceProtocol::Https => Self::Https,
            ServiceProtocol::Vnc => Self::Vnc,
        }
    }
}

impl DirectProtocol {
    pub(crate) fn agent_client(self) -> &'static str {
        if self == Self::Vnc {
            "oriassh"
        } else {
            "systemDefault"
        }
    }

    fn scheme(self) -> &'static str {
        match self {
            DirectProtocol::Http => "http",
            DirectProtocol::Https => "https",
            DirectProtocol::Vnc => "vnc",
            DirectProtocol::Postgresql => "postgresql",
            DirectProtocol::Mysql => "mysql",
            DirectProtocol::Mongodb => "mongodb",
            DirectProtocol::Redis => "redis",
            DirectProtocol::Rediss => "rediss",
        }
    }
}

// Keep Agent and proxy launches consistent with the service card's directProtocol().
pub(crate) fn direct_protocol(
    service: &crate::commands::Service,
    rules: &[Rule],
    host_id: &str,
) -> Option<DirectProtocol> {
    use DirectProtocol::*;
    if let Some(protocol) = service.direct_protocol {
        return Some(protocol);
    }
    let mut linked = rules
        .iter()
        .filter(|r| {
            r.host_id == host_id && r.kind != ForwardKind::D && service.rule_ids.contains(&r.id)
        })
        .filter_map(|r| r.service_protocol);
    if let Some(first) = linked.next() {
        if linked.all(|protocol| protocol == first) {
            return Some(first.into());
        }
    }
    let icon = match &service.icon {
        Some(crate::model::RuleIcon::Builtin(value)) => value.as_str(),
        _ => "",
    };
    let category = service.category.as_deref().unwrap_or_else(|| {
        let presets = crate::service_templates::catalog::all();
        if let Some(preset) = presets
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(service.name.trim()))
        {
            return &preset.category;
        }
        let mut categories = presets
            .iter()
            .filter(|p| p.icon == icon)
            .map(|p| p.category.as_str());
        categories
            .next()
            .filter(|first| categories.all(|category| category == *first))
            .unwrap_or("other")
    });
    let identity = format!("{} {}", service.name, icon).to_ascii_lowercase();
    let matches = |names: &[&str]| {
        identity
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .any(|word| names.contains(&word))
    };
    if category == "desktop" || matches(&["vnc"]) || identity.contains("tigervnc") {
        return Some(Vnc);
    }
    for (names, protocol) in [
        (&["postgres", "postgresql"][..], Postgresql),
        (&["mysql", "mariadb"][..], Mysql),
        (&["mongo", "mongodb"][..], Mongodb),
        (&["redis", "valkey"][..], Redis),
    ] {
        if matches(names) {
            return Some(protocol);
        }
    }
    if matches!(category, "databases" | "caches") {
        match service.port {
            Some(5432) => return Some(Postgresql),
            Some(3306) => return Some(Mysql),
            Some(27017) => return Some(Mongodb),
            Some(6379) => return Some(Redis),
            _ if !matches(&["elasticsearch"]) => return None,
            _ => {}
        }
    }
    if matches!(service.port, Some(443 | 8443)) {
        return Some(Https);
    }
    (matches!(
        category,
        "web" | "development" | "inference" | "observability" | "storage" | "other"
    ) || matches(&["elasticsearch"]))
    .then_some(Http)
}

pub(crate) fn open_registered_url(app: &tauri::AppHandle, url: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        // The detached shell launcher only reports whether /usr/bin/open spawned.
        // Wait for Launch Services to accept or reject the URL.
        let _ = app;
        let result = std::process::Command::new("/usr/bin/open")
            .arg(url)
            .output()
            .map_err(|error| error.to_string())?;
        if result.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&result.stderr).trim().into())
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        use tauri_plugin_shell::ShellExt;
        #[cfg(windows)]
        {
            let (scheme, _) = url.split_once(':').ok_or("missing URL scheme")?;
            let scheme = windows::core::HSTRING::from(scheme);
            windows_protocol_handler(windows::core::PCWSTR(scheme.as_ptr()))
                .map_err(|error| error.to_string())?;
        }
        #[allow(deprecated)]
        app.shell().open(url, None).map_err(|e| e.to_string())
    }
}

#[cfg(windows)]
pub(crate) fn windows_protocol_handler(scheme: windows::core::PCWSTR) -> windows::core::Result<()> {
    use windows::Win32::{
        Foundation::ERROR_NO_ASSOCIATION,
        UI::Shell::{
            AssocQueryStringW, ASSOCF_IS_PROTOCOL, ASSOCSTR_COMMAND, ASSOCSTR_DDECOMMAND,
            ASSOCSTR_DELEGATEEXECUTE, ASSOCSTR_DROPTARGET,
        },
    };
    // A bare URL Protocol marker resolves to its own ProgID even with no
    // handler. Check the resolved verb, including COM-based packaged handlers.
    for field in [
        ASSOCSTR_COMMAND,
        ASSOCSTR_DELEGATEEXECUTE,
        ASSOCSTR_DROPTARGET,
        ASSOCSTR_DDECOMMAND,
    ] {
        let mut length = 0;
        if unsafe { AssocQueryStringW(ASSOCF_IS_PROTOCOL, field, scheme, None, None, &mut length) }
            .is_ok()
            && length > 1
        {
            return Ok(());
        }
    }
    Err(ERROR_NO_ASSOCIATION.to_hresult().into())
}

pub fn host_service_url(
    host: &Host,
    port: Option<u16>,
    protocol: DirectProtocol,
) -> Result<String, String> {
    let port = port
        .filter(|p| *p != 0)
        .ok_or_else(|| crate::native_message::plain("servicePort"))?;
    let scheme = protocol.scheme();
    Ok(format!("{scheme}://{}:{port}/", authority(&host.address)?))
}

pub fn service_url(rule: &Rule, host: &Host, runtime: &Runtime) -> Result<String, String> {
    let protocol = rule
        .service_protocol
        .ok_or(crate::native_message::plain("serviceProtocol"))?
        .into();
    forwarded_url(rule, host, runtime, protocol)
}

pub fn linked_service_url(
    service: &crate::commands::Service,
    rule: &Rule,
    host: &Host,
    runtime: &Runtime,
    protocol: DirectProtocol,
) -> Result<String, String> {
    if !linked_service_matches(service, rule, host)
        || service
            .direct_protocol
            .is_some_and(|saved| saved != protocol)
    {
        return Err("staleAction".into());
    }
    forwarded_url(rule, host, runtime, protocol)
}

pub(crate) fn linked_service_matches(
    service: &crate::commands::Service,
    rule: &Rule,
    host: &Host,
) -> bool {
    rule.kind == ForwardKind::L
        && rule.host_id == host.id
        && service.owner_host() == Some(host.id.as_str())
        && service.rule_ids.contains(&rule.id)
}

// Used only to recover links in configurations written before service cards owned their L rules.
pub(crate) fn legacy_linked_service_matches(
    services: &[crate::commands::Service],
    service: &crate::commands::Service,
    rule: &Rule,
    host: &Host,
) -> bool {
    if rule.kind != ForwardKind::L || service.owner_host() != Some(rule.host_id.as_str()) {
        return false;
    }
    if service.rule_ids.contains(&rule.id) {
        return true;
    }
    // Older L rules are grouped with the unique matching port on this host.
    let local_target = rule.target_host.eq_ignore_ascii_case(&host.address)
        || rule.target_host.eq_ignore_ascii_case("localhost")
        || matches!(rule.target_host.as_str(), "127.0.0.1" | "::1");
    local_target
        && service.port == Some(rule.target_port)
        && !services.iter().any(|other| {
            other.id != service.id
                && other.owner_host() == Some(rule.host_id.as_str())
                && (other.rule_ids.contains(&rule.id) || other.port == service.port)
        })
}

pub(crate) fn forwarded_url(
    rule: &Rule,
    host: &Host,
    runtime: &Runtime,
    protocol: DirectProtocol,
) -> Result<String, String> {
    if runtime.rule_id != rule.id || runtime.status != "listening" {
        return Err(crate::native_message::plain("serviceListening"));
    }
    if runtime.configuration_changed {
        return Err(crate::native_message::plain("serviceHostChanged"));
    }
    let scheme = protocol.scheme();
    let bound = runtime.bound_address.map(|ip| ip.to_string());
    let address = match rule.kind {
        ForwardKind::D => return Err(crate::native_message::plain("serviceSocks")),
        ForwardKind::L => match bound.as_deref().unwrap_or(&rule.bind_address) {
            "0.0.0.0" => "127.0.0.1",
            "::" => "::1",
            address => address,
        },
        ForwardKind::R => {
            if remote_loopback(rule) {
                return Err(crate::native_message::plain("serviceRemoteLoopback"));
            }
            match rule.bind_address.as_str() {
                "0.0.0.0" | "::" | "*" => host.address.as_str(),
                address => address,
            }
        }
    };
    let port = if rule.kind == ForwardKind::L {
        runtime.bound_port.unwrap_or(rule.bind_port)
    } else {
        rule.bind_port
    };
    if port == 0 {
        return Err(crate::native_message::plain("servicePort"));
    }
    let authority = authority(address)?;
    let url = tauri::Url::parse(&format!("{scheme}://{authority}:{port}/"))
        .map_err(|_| crate::native_message::plain("serviceAddress"))?;
    if rule.kind == ForwardKind::R
        && url
            .host_str()
            .is_some_and(|host| loopback(host.trim_matches(['[', ']'])))
    {
        return Err(crate::native_message::plain("serviceRemoteLoopback"));
    }
    Ok(url.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn direct_service_uses_the_saved_service_port_and_a_valid_host() {
        let mut host = Host {
            address: "2001:db8::1".into(),
            port: 22,
            ..Default::default()
        };
        assert_eq!(
            host_service_url(&host, Some(25432), DirectProtocol::Postgresql).unwrap(),
            "postgresql://[2001:db8::1]:25432/"
        );
        assert!(host_service_url(&host, None, DirectProtocol::Vnc).is_err());
        assert!(host_service_url(&host, Some(0), DirectProtocol::Http).is_err());
        host.address = "server.invalid/path".into();
        assert!(host_service_url(&host, Some(8443), DirectProtocol::Https).is_err());
    }
    fn fixture() -> (Rule, Host, Runtime) {
        (
            Rule {
                id: "service-fixture".into(),
                service_protocol: Some(ServiceProtocol::Http),
                bind_port: 18080,
                ..Default::default()
            },
            Host {
                address: "ssh.example.invalid".into(),
                ..Default::default()
            },
            Runtime {
                rule_id: "service-fixture".into(),
                status: "listening".into(),
                ..Default::default()
            },
        )
    }
    #[test]
    fn service_open_and_proxy_browser_use_the_card_protocol_for_each_host() {
        use DirectProtocol::*;
        let (mut rule, _, _) = fixture();
        rule.host_id = "target".into();
        rule.kind = ForwardKind::D;
        let mut fixed = rule.clone();
        fixed.id = "fixed".into();
        fixed.kind = ForwardKind::L;
        fixed.service_protocol = Some(ServiceProtocol::Https);
        let mut service: crate::commands::Service = serde_json::from_value(serde_json::json!({
            "id":"service","name":"custom","revision":"v1","hostIds":["target"],"actions":[],
            "ruleIds":[rule.id,fixed.id],"noLocalEnvironment":true
        }))
        .unwrap();
        for (name, category, port, expected) in [
            ("custom", "web", 80, Some(Http)),
            ("custom", "web", 8443, Some(Https)),
            ("custom", "desktop", 5999, Some(Vnc)),
            ("custom", "databases", 5432, Some(Postgresql)),
            ("MariaDB", "other", 13306, Some(Mysql)),
            ("Mongo", "other", 27018, Some(Mongodb)),
            ("Valkey", "other", 6380, Some(Redis)),
            ("Elasticsearch", "databases", 9200, Some(Http)),
            ("custom", "containers", 2375, None),
            ("custom", "caches", 1234, None),
        ] {
            service.name = name.into();
            service.category = Some(category.into());
            service.port = Some(port);
            assert_eq!(
                direct_protocol(&service, std::slice::from_ref(&rule), "target"),
                expected,
                "{name} {port}"
            );
            let proxy_url = crate::proxy_browser::service_url(&rule, &service, &[]);
            match expected {
                Some(protocol @ (Http | Https)) => assert_eq!(
                    proxy_url.unwrap(),
                    format!("{}://127.0.0.1:{port}/", protocol.scheme())
                ),
                _ => assert_eq!(proxy_url.unwrap_err(), "serviceProxyWebOnly"),
            }
        }
        service.name = "custom".into();
        service.category = Some("desktop".into());
        assert_eq!(
            direct_protocol(&service, std::slice::from_ref(&fixed), "target"),
            Some(Https)
        );
        assert_eq!(
            direct_protocol(&service, std::slice::from_ref(&fixed), "other"),
            Some(Vnc)
        );
        assert_eq!(
            crate::proxy_browser::service_url(&rule, &service, std::slice::from_ref(&fixed))
                .unwrap(),
            "https://127.0.0.1:1234/"
        );
        service.direct_protocol = Some(Rediss);
        assert_eq!(direct_protocol(&service, &[fixed], "target"), Some(Rediss));
        assert_eq!(Rediss.agent_client(), "systemDefault");
        assert_eq!(Vnc.agent_client(), "oriassh");
    }

    #[test]
    fn schemes_and_local_listeners_use_the_forwarded_port() {
        let (mut rule, host, runtime) = fixture();
        assert_eq!(
            service_url(&rule, &host, &runtime).unwrap(),
            "http://127.0.0.1:18080/"
        );
        rule.bind_address = "0.0.0.0".into();
        rule.service_protocol = Some(ServiceProtocol::Https);
        assert_eq!(
            service_url(&rule, &host, &runtime).unwrap(),
            "https://127.0.0.1:18080/"
        );
        rule.bind_address = "::".into();
        rule.service_protocol = Some(ServiceProtocol::Vnc);
        assert_eq!(
            service_url(&rule, &host, &runtime).unwrap(),
            "vnc://[::1]:18080/"
        );
        rule.bind_address = "2001:db8::1".into();
        assert_eq!(
            service_url(&rule, &host, &runtime).unwrap(),
            "vnc://[2001:db8::1]:18080/"
        );
    }
    #[test]
    fn automatic_http_and_vnc_use_the_measured_listener() {
        let (mut rule, host, mut runtime) = fixture();
        rule.bind_port = 0;
        assert!(service_url(&rule, &host, &runtime).is_err());
        runtime.bound_address = Some("::1".parse().unwrap());
        runtime.bound_port = Some(51842);
        assert_eq!(
            service_url(&rule, &host, &runtime).unwrap(),
            "http://[::1]:51842/"
        );
        rule.service_protocol = Some(ServiceProtocol::Vnc);
        assert_eq!(
            service_url(&rule, &host, &runtime).unwrap(),
            "vnc://[::1]:51842/"
        );
        runtime.status = "stopped".into();
        assert!(service_url(&rule, &host, &runtime).is_err());
    }
    #[test]
    fn linked_service_uses_its_live_local_listener_with_the_inferred_protocol() {
        let (mut rule, mut host, mut rt) = fixture();
        host.id = "remote".into();
        rule.service_protocol = None;
        rule.host_id = "remote".into();
        let profile: crate::commands::Service = serde_json::from_value(serde_json::json!({
            "id":"web", "name":"Web", "revision":"v1", "hostIds":["remote"],
            "ruleIds":[rule.id], "actions":[], "port":13085, "noLocalEnvironment":true,
        }))
        .unwrap();
        rt.bound_port = Some(50881);
        let open = |rule: &Rule, rt: &Runtime| {
            linked_service_url(&profile, rule, &host, rt, DirectProtocol::Http)
        };
        assert_eq!(open(&rule, &rt).unwrap(), "http://127.0.0.1:50881/");
        rt.configuration_changed = true;
        assert!(open(&rule, &rt).is_err());
        rt.configuration_changed = false;
        rule.host_id = "other".into();
        assert!(open(&rule, &rt).is_err());
        rule.host_id = "remote".into();
        rule.target_port = 13085;
        rule.target_host = "127.0.0.1".into();
        rule.id = "legacy".into();
        rt.rule_id.clone_from(&rule.id);
        assert!(open(&rule, &rt).is_err());
        assert!(legacy_linked_service_matches(
            std::slice::from_ref(&profile),
            &profile,
            &rule,
            &host
        ));
        let mut other = profile.clone();
        other.id = "second-service".into();
        assert!(!legacy_linked_service_matches(
            &[profile.clone(), other],
            &profile,
            &rule,
            &host
        ));
    }
    #[test]
    fn remote_listener_is_explicit_and_dynamic_has_no_service_endpoint() {
        let (mut rule, host, runtime) = fixture();
        rule.kind = ForwardKind::R;
        for address in [
            "127.0.0.1",
            "127.1.2.3",
            "::1",
            "localhost",
            "x.localhost",
            "127.1",
            "0x7f000001",
        ] {
            rule.bind_address = address.into();
            assert!(service_url(&rule, &host, &runtime).is_err());
        }
        rule.bind_address = "0.0.0.0".into();
        assert_eq!(
            service_url(&rule, &host, &runtime).unwrap(),
            "http://ssh.example.invalid:18080/"
        );
        rule.bind_address = "service.example.invalid".into();
        assert_eq!(
            service_url(&rule, &host, &runtime).unwrap(),
            "http://service.example.invalid:18080/"
        );
        rule.kind = ForwardKind::D;
        assert!(service_url(&rule, &host, &runtime).is_err());
    }
    #[test]
    fn rejects_inactive_changed_or_unselected_services_and_url_injection() {
        let (mut rule, host, mut runtime) = fixture();
        for status in [
            "connecting",
            "stopped",
            "failed",
            "reconnecting",
            "verifying-host",
        ] {
            runtime.status = status.into();
            assert!(service_url(&rule, &host, &runtime).is_err());
        }
        runtime.status = "listening".into();
        runtime.configuration_changed = true;
        assert!(service_url(&rule, &host, &runtime).is_err());
        runtime.configuration_changed = false;
        rule.service_protocol = None;
        assert!(service_url(&rule, &host, &runtime).is_err());
        rule.service_protocol = Some(ServiceProtocol::Http);
        for address in [
            "evil.invalid/path",
            "user@evil.invalid",
            "x?y",
            "x#y",
            "x%2fy",
            " x",
            "x\n",
            "https://x",
            "-arg",
            "x;open",
        ] {
            rule.bind_address = address.into();
            assert!(service_url(&rule, &host, &runtime).is_err(), "{address:?}");
        }
    }
}
