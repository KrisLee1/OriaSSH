use super::Service;
use crate::model::{ForwardKind, Host, Rule};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn allocate_split_id(
    service_id: &str,
    host_id: &str,
    used: &mut BTreeSet<String>,
) -> String {
    for attempt in 0u64.. {
        // Serialize separate fields so arbitrary legacy IDs cannot collide by concatenation.
        let input = serde_json::to_vec(&("oriassh.host-service.v1", service_id, host_id, attempt))
            .expect("serializable identifiers");
        let digest = Sha256::digest(input);
        let id = uuid::Builder::from_custom_bytes(digest[..16].try_into().unwrap())
            .into_uuid()
            .to_string();
        if used.insert(id.clone()) {
            return id;
        }
    }
    unreachable!("exhausted service IDs")
}

pub(crate) fn legacy_owners<'a>(
    explicit: &[String],
    linked: impl Iterator<Item = &'a str>,
    execution: &str,
) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let owners: Vec<_> = explicit
        .iter()
        .filter(|id| !id.is_empty() && seen.insert(id.as_str()))
        .cloned()
        .collect();
    if !owners.is_empty() {
        return owners;
    }
    let derived: BTreeSet<_> = linked.filter(|id| !id.is_empty()).collect();
    if !derived.is_empty() {
        return derived.into_iter().map(str::to_owned).collect();
    }
    (!execution.is_empty())
        .then(|| execution.to_owned())
        .into_iter()
        .collect()
}

#[derive(Default)]
pub(crate) struct ServiceMigration {
    pub(crate) changed: bool,
    pub(crate) renamed: Vec<(String, String, String)>,
}

pub(crate) fn normalize_services(services: &mut Vec<Service>, rules: &[Rule]) -> ServiceMigration {
    let mut migration = ServiceMigration::default();
    let rules: BTreeMap<_, _> = rules.iter().map(|r| (r.id.as_str(), r)).collect();
    let mut used = services.iter().map(|s| s.id.clone()).collect();
    for mut service in std::mem::take(services) {
        let linked = service
            .rule_ids
            .iter()
            .filter_map(|id| rules.get(id.as_str()).copied());
        let owners = legacy_owners(
            &service.host_ids,
            linked.clone().map(|r| r.host_id.as_str()),
            &service.execution_host_id,
        );
        // executionHostId alone did not authorize running this definition on that host.
        if service.host_ids.iter().all(String::is_empty)
            && !linked.clone().any(|rule| !rule.host_id.is_empty())
            && !service.execution_host_id.is_empty()
        {
            service.execution_enabled = false;
        }
        let mut copies = Vec::new();
        for host in owners.iter().skip(1) {
            let mut copy = service.clone();
            // The older systemd wrapper names its remote unit after the original service ID.
            copy.prepare_managed_actions();
            copy.id = allocate_split_id(&service.id, host, &mut used);
            scope_to_host(&mut copy, Some(host), &rules);
            migration
                .renamed
                .push((host.clone(), service.id.clone(), copy.id.clone()));
            copies.push(copy);
        }
        migration.changed |= scope_to_host(&mut service, owners.first(), &rules);
        services.push(service);
        services.extend(copies);
    }
    migration
}

fn scope_to_host(
    service: &mut Service,
    owner: Option<&String>,
    rules: &BTreeMap<&str, &Rule>,
) -> bool {
    let mut changed = !service.execution_host_id.is_empty();
    service.execution_host_id.clear();
    let hosts: Vec<_> = owner.cloned().into_iter().collect();
    if hosts != service.host_ids {
        service.host_ids = hosts;
        changed = true;
    }
    let counts = (service.rule_ids.len(), service.login_by_host.len());
    service.rule_ids.retain(|id| {
        rules
            .get(id.as_str())
            .is_some_and(|rule| Some(&rule.host_id) == owner)
    });
    service.login_by_host.retain(|host, _| Some(host) == owner);
    changed |= counts != (service.rule_ids.len(), service.login_by_host.len());
    if service.port.is_none() {
        let ports: BTreeSet<_> = service
            .rule_ids
            .iter()
            .filter_map(|id| {
                let rule = rules[id.as_str()];
                match rule.kind {
                    ForwardKind::L => Some(rule.target_port),
                    ForwardKind::R => Some(rule.bind_port),
                    ForwardKind::D => None,
                }
            })
            .collect();
        if ports.len() == 1 {
            service.port = ports.into_iter().next();
            changed = true;
        }
    }
    changed
}

pub(crate) fn bind_inferred_forwards(
    services: &mut [Service],
    rules: &[Rule],
    hosts: &[Host],
) -> bool {
    let bound: BTreeSet<_> = services
        .iter()
        .flat_map(|s| s.rule_ids.iter().cloned())
        .collect();
    let host_by_id: BTreeMap<_, _> = hosts.iter().map(|h| (h.id.as_str(), h)).collect();
    let mut by_endpoint: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for (index, service) in services.iter().enumerate() {
        if let (Some(host), Some(port)) = (service.owner_host(), service.port) {
            by_endpoint.entry((host, port)).or_default().push(index);
        }
    }
    let mut links = Vec::new();
    for rule in rules
        .iter()
        .filter(|r| r.kind == ForwardKind::L && !bound.contains(&r.id))
    {
        let Some([index]) = by_endpoint
            .get(&(rule.host_id.as_str(), rule.target_port))
            .map(Vec::as_slice)
        else {
            continue;
        };
        let missing;
        let host = match host_by_id.get(rule.host_id.as_str()) {
            Some(host) => *host,
            None => {
                // Loopback targets can be identified without re-reading an unavailable SSH source.
                missing = Host {
                    id: rule.host_id.clone(),
                    address: String::new(),
                    ..Default::default()
                };
                &missing
            }
        };
        if !rule.target_host.is_empty()
            && crate::service::legacy_linked_service_matches(
                services,
                &services[*index],
                rule,
                host,
            )
        {
            links.push((*index, rule.id.clone()));
        }
    }
    let changed = !links.is_empty();
    for (index, id) in links {
        services[index].rule_ids.push(id);
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn service(id: &str, owners: &[&str], rules: &[&str]) -> Service {
        serde_json::from_value(json!({
            "id":id,"name":"Viewer","hostIds":owners,"ruleIds":rules,"revision":"original",
            "color":"#abcdef","noLocalEnvironment":true,"actions":[],
        }))
        .unwrap()
    }

    #[test]
    fn legacy_service_owners_split_stably_without_reassigning_other_hosts_links_or_logins() {
        let first_collision = allocate_split_id("original", "b", &mut BTreeSet::new());
        let mut shared = service("original", &["a", "b"], &["rb", "ra", "rc"]);
        shared.login_by_host = BTreeMap::from([
            ("a".into(), "login-a".into()),
            ("b".into(), "login-b".into()),
        ]);
        shared.execution_enabled = false;
        let mut rule_derived = service("rules", &[], &["rb", "ra"]);
        rule_derived.execution_host_id = "other".into();
        let mut reference_only = service("legacy-target", &[], &[]);
        reference_only.execution_host_id = "c".into();
        let definitions = vec![
            shared,
            rule_derived,
            reference_only,
            service(&first_collision, &["c"], &[]),
        ];
        let rules =
            [("ra", "a", 5900), ("rb", "b", 5901), ("rc", "c", 5902)].map(|(id, owner, port)| {
                Rule {
                    id: id.into(),
                    host_id: owner.into(),
                    target_port: port,
                    ..Default::default()
                }
            });
        let mut normalized = definitions.clone();
        let migration = normalize_services(&mut normalized, &rules);
        assert!(migration.changed);
        assert_eq!(normalized.len(), 6);
        let [a, b, derived_a, derived_b, c, collision] = normalized.as_slice() else {
            unreachable!()
        };
        assert_eq!(a.id, "original");
        assert_eq!(a.owner_host(), Some("a"));
        assert_eq!(a.rule_ids, ["ra"]);
        assert_eq!(a.port, Some(5900));
        assert_eq!(
            a.login_by_host,
            BTreeMap::from([("a".into(), "login-a".into())])
        );
        assert_ne!(b.id, first_collision);
        assert_eq!(b.rule_ids, ["rb"]);
        assert_eq!(b.port, Some(5901));
        assert_eq!(
            b.login_by_host,
            BTreeMap::from([("b".into(), "login-b".into())])
        );
        assert_eq!(b.revision, "original");
        assert_eq!(b.color, a.color);
        assert!(!a.execution_enabled && !b.execution_enabled);
        assert_eq!(derived_a.owner_host(), Some("a"));
        assert_eq!(derived_b.owner_host(), Some("b"));
        assert!(derived_a.execution_enabled && derived_b.execution_enabled);
        assert_eq!(c.owner_host(), Some("c"));
        assert!(!c.execution_enabled);
        assert_eq!(collision.id, first_collision);
        assert_eq!(
            migration.renamed[0],
            ("b".into(), "original".into(), b.id.clone())
        );
        let saved = serde_json::to_value(&normalized).unwrap();
        assert!(!normalize_services(&mut normalized, &rules).changed);
        let mut retry = definitions;
        normalize_services(&mut retry, &rules);
        assert_eq!(serde_json::to_value(retry).unwrap(), saved);
    }

    #[test]
    fn splitting_the_legacy_systemd_launcher_keeps_its_remote_unit() {
        let mut shared = service("original", &["a", "b"], &[]);
        let unit = "'oriatunnel-original.service'";
        let wrapper = format!(
            r#"if [ "$(loginctl show-user "$(id -u)" --property=Linger --value 2>/dev/null)" != yes ]; then
  printf '%s\n' 'systemd user service requires Linger=yes to survive logout.' >&2
  exit 1
fi
if [ "$(systemctl --user show --property=ActiveState --value -- {unit} 2>/dev/null)" = failed ]; then
  systemctl --user reset-failed -- {unit} || exit $?
fi
systemd-run --user --no-ask-password --service-type=exec --unit={unit} --setenv=PATH -- /bin/sh -c 'fixture'"#
        );
        shared.actions.push(serde_json::from_value(json!({
            "id":"start","kind":"start","label":"Start","command":wrapper,"confirm":true,"successCodes":[0],"timeoutSecs":5
        })).unwrap());
        shared.control.start_action_id = Some("start".into());
        let mut services = vec![shared];
        normalize_services(&mut services, &[]);
        for service in &mut services {
            service.prepare_managed_actions();
            let action: Value = serde_json::to_value(&service.actions[0]).unwrap();
            assert_eq!(
                action["systemdLaunch"]["unit"],
                "oriatunnel-original.service"
            );
            assert_eq!(action["command"], "fixture");
        }
    }

    #[test]
    fn all_inferred_forwards_of_a_large_card_remain_valid_after_migration() {
        let mut card = service("viewer", &["h"], &[]);
        card.port = Some(5900);
        let mut cards = [card];
        let rules: Vec<_> = (0..300)
            .map(|i| Rule {
                id: format!("forward-{i}"),
                host_id: "h".into(),
                target_host: "127.0.0.1".into(),
                target_port: 5900,
                ..Default::default()
            })
            .collect();
        assert!(bind_inferred_forwards(&mut cards, &rules, &[]));
        assert_eq!(cards[0].rule_ids.len(), rules.len());
        cards[0].validate().unwrap();
        assert!(!bind_inferred_forwards(&mut cards, &rules, &[]));
    }
}
