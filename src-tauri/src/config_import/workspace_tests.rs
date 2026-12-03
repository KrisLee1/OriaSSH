use super::*;
use crate::config_export::{self, WorkspaceSelection};
use crate::model::{HostAppearance, Runtime};
use serde_json::{json, Value};

const SHARED: &str = "646da2e5-0d03-4454-ac69-25e39b0b9fd6";
const LOCAL: &str = "87f4fb77-2647-4895-a920-8690a5294839";

fn ids(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).into()).collect()
}

fn host(id: &str) -> Host {
    Host {
        id: id.into(),
        name: id.into(),
        address: format!("{id}.invalid"),
        port: 22,
        user: "base account".into(),
        source: "manual".into(),
        ..Default::default()
    }
}

fn selection(hosts: &[&str], rules: &[&str], services: &[&str]) -> WorkspaceSelection {
    WorkspaceSelection {
        host_ids: ids(hosts),
        rule_ids: ids(rules),
        service_ids: ids(services),
        include_service_commands: true,
    }
}

fn rule(id: &str, host: &str, kind: ForwardKind, bind_port: u16, login: &str) -> Rule {
    Rule {
        id: id.into(),
        name: id.into(),
        host_id: host.into(),
        kind,
        bind_address: "127.0.0.1".into(),
        bind_port,
        target_host: "localhost".into(),
        target_port: 9000,
        login_identity_id: Some(login.into()),
        auto_connect: true,
        repeat_command_on_reconnect: true,
        ..Default::default()
    }
}

fn workspace_fixture() -> Snapshot {
    let shared = LoginIdentity {
        id: SHARED.into(),
        label: "shared deploy".into(),
        user: "fixture deploy".into(),
        auth_method: AuthMethod::PrivateKey,
        identity_files: ids(&["/unexportable/identity"]),
    };
    let local = LoginIdentity {
        id: LOCAL.into(),
        label: "host-only login".into(),
        user: "fixture admin".into(),
        auth_method: AuthMethod::Agent,
        identity_files: vec![],
    };
    let make_host = |id: &str| Host {
        credential_only: true,
        credential_ids: ids(&[SHARED]),
        default_login_id: Some(SHARED.into()),
        logins: vec![shared.clone()],
        user: shared.user.clone(),
        auth_method: shared.auth_method.clone(),
        identity_files: shared.identity_files.clone(),
        proxy_jump: Some("jump".into()),
        ..host(id)
    };
    let alpha = make_host("alpha");
    let mut beta = make_host("beta");
    beta.logins.push(local);
    let standalone = Host {
        appearance: Some(HostAppearance {
            color: Some("#123456".into()),
            icon: None,
        }),
        primary_login_label: "standalone base".into(),
        tags: ids(&["offline"]),
        ..host("standalone")
    };
    let template = crate::service_templates::build("systemdUser", "fixture").unwrap();
    let mut service = crate::commands::Service {
        id: "service".into(),
        name: "service".into(),
        revision: "fixture".into(),
        host_ids: ids(&["alpha"]),
        rule_ids: ids(&["local"]),
        port: Some(9000),
        login_by_host: BTreeMap::from([("alpha".into(), SHARED.into())]),
        actions: template.actions,
        control: template.control,
        execution_enabled: true,
        no_local_environment: true,
        execution_host_id: String::new(),
        category: None,
        color: None,
        icon: None,
        direct_protocol: None,
    };
    service.control.check_after_actions = true;
    let beta_service = crate::commands::Service {
        id: "beta-service".into(),
        host_ids: ids(&["beta"]),
        rule_ids: ids(&["remote", "dynamic"]),
        login_by_host: BTreeMap::from([("beta".into(), LOCAL.into())]),
        ..service.clone()
    };
    Snapshot {
        added_host_ids: ids(&["standalone", "alpha", "beta", "jump"]),
        hosts: vec![alpha, beta, host("jump"), standalone, host("unrelated")],
        rules: vec![
            rule("local", "alpha", ForwardKind::L, 0, SHARED),
            rule("remote", "beta", ForwardKind::R, 17654, LOCAL),
            rule("dynamic", "beta", ForwardKind::D, 0, SHARED),
        ],
        services: vec![service, beta_service],
        login_credentials: vec![shared],
        runtimes: vec![Runtime::default()],
        ..Default::default()
    }
}

#[test]
fn standalone_host_file_round_trip() {
    let snapshot = workspace_fixture();
    let (document, review) =
        config_export::workspace(&snapshot, &selection(&["standalone"], &[], &[])).unwrap();
    assert_eq!(document["selectedHostIds"], json!(["standalone"]));
    assert_eq!(review.hosts.len(), 1);
    assert_eq!(review.service_count, 0);
    assert_eq!(review.rule_count, 0);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("workspace.json");
    config_export::write(&path, &document).unwrap();
    let (bytes, name) = ImportSource::Path {
        path: path.to_string_lossy().into_owned(),
    }
    .read()
    .unwrap();
    let (upload, _) = ImportSource::Upload {
        file_name: name.clone(),
        content: String::from_utf8(bytes.clone()).unwrap(),
    }
    .read()
    .unwrap();
    assert_eq!(upload, bytes);
    let package = parse(&bytes).unwrap();
    let preview = package.preview(&Snapshot::default(), "test".into(), name);
    assert_eq!(preview.selected_host_ids, Some(ids(&["standalone"])));
    assert_eq!(preview.hosts[0].logins[0].label, "standalone base");
    let plan = package
        .prepare(
            &Snapshot::default(),
            &Choices {
                host_ids: ids(&["standalone"]),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(plan.hosts.len(), 1);
    assert!(plan.rules.is_empty() && plan.services.is_empty());
    assert_ne!(plan.hosts[0].id, "standalone");
    assert_eq!(plan.hosts[0].appearance, snapshot.hosts[3].appearance);
    assert_eq!(plan.hosts[0].tags, ids(&["offline"]));
}

#[test]
fn migration_preserves_shared_graph_and_l_r_d_without_enabling_execution() {
    let snapshot = workspace_fixture();
    let scope = selection(
        &["standalone", "alpha", "beta", "jump"],
        &["local", "remote", "dynamic"],
        &["service", "beta-service"],
    );
    let (document, review) = config_export::workspace(&snapshot, &scope).unwrap();
    assert_eq!(review.hosts.len(), 4);
    assert_eq!(review.service_count, 2);
    assert_eq!(review.logins.len(), 1);
    assert_eq!(document["loginCredentials"][0]["identityFiles"], json!([]));
    assert_eq!(document["runtimeIncluded"], false);
    let alpha = document["hosts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|value| value["id"] == "alpha")
        .unwrap();
    assert_eq!(alpha["logins"], json!([]));
    assert_eq!(alpha["credentialIds"], json!([SHARED]));
    assert_eq!(alpha["identityFilesOmitted"], true);
    let text = document.to_string();
    assert!(
        !text.contains("/unexportable")
            && !text.contains("unrelated")
            && !text.contains("executionEnabled")
    );

    let package = parse(text.as_bytes()).unwrap();
    let choices = Choices {
        host_ids: scope.host_ids,
        service_ids: scope.service_ids,
        rule_ids: scope.rule_ids,
        ..Default::default()
    };
    let plan = package.prepare(&Snapshot::default(), &choices).unwrap();
    let repeated = package.prepare(&Snapshot::default(), &choices).unwrap();
    assert_eq!(plan.login_credentials.len(), 1);
    let shared = plan.login_credentials.values().next().unwrap();
    assert_ne!(shared.id, SHARED);
    assert!(!repeated.login_credentials.contains_key(&shared.id));
    assert_eq!(shared.user, "fixture deploy");
    let alpha = plan.hosts.iter().find(|h| h.name == "alpha").unwrap();
    let beta = plan.hosts.iter().find(|h| h.name == "beta").unwrap();
    for linked in [alpha, beta] {
        assert!(linked.credential_only);
        assert_eq!(linked.credential_ids, vec![shared.id.clone()]);
        assert_eq!(linked.default_login_id, Some(shared.id.clone()));
        let route = crate::model::resolve_jumps(&plan.hosts, linked).unwrap();
        assert_eq!(route[0].name, "jump");
        assert_ne!(route[0].id, "jump");
    }
    assert_ne!(beta.logins[0].id, LOCAL);
    assert_eq!(plan.services.len(), 2);
    for (host, login, rule_count) in [(alpha, &shared.id, 1), (beta, &beta.logins[0].id, 2)] {
        let card = plan
            .services
            .iter()
            .find(|s| s.owner_host() == Some(host.id.as_str()))
            .unwrap();
        assert!(!card.execution_enabled && !card.control.check_after_actions);
        assert_eq!(card.name, "service");
        assert_eq!(
            card.login_by_host,
            BTreeMap::from([(host.id.clone(), login.clone())])
        );
        assert_eq!(card.rule_ids.len(), rule_count);
        assert!(plan
            .rules
            .iter()
            .filter(|r| card.rule_ids.contains(&r.id))
            .all(|r| r.host_id == host.id));
    }
    for imported in &plan.rules {
        assert!(!imported.auto_connect && !imported.repeat_command_on_reconnect);
        let before = snapshot
            .rules
            .iter()
            .find(|candidate| candidate.kind == imported.kind)
            .unwrap();
        assert_eq!(imported.bind_port, before.bind_port);
        assert_eq!(imported.target_port, before.target_port);
    }
}

#[test]
fn legacy_shared_card_can_be_reviewed_and_imported_for_just_one_host() {
    let source = workspace_fixture();
    let select = selection(
        &[],
        &["local", "remote", "dynamic"],
        &["service", "beta-service"],
    );
    let (mut document, _) = config_export::workspace(&source, &select).unwrap();
    let shared = &mut document["services"][0];
    shared["hostIds"] = json!(["alpha", "beta"]);
    shared["ruleIds"] = json!(["remote", "dynamic"]);
    shared["loginByHost"] = json!({"alpha":SHARED, "beta":LOCAL});
    document["services"].as_array_mut().unwrap().truncate(1);
    let read = || parse(document.to_string().as_bytes()).unwrap();
    let package = read();
    let review = package.preview(&source, "t".into(), "legacy.json".into());
    assert_eq!(review.services.len(), 2);
    let alpha = &review.services[0].definition;
    let beta = &review.services[1].definition;
    assert_eq!(alpha.id, "service");
    assert_eq!(alpha.host_ids, ["alpha"]);
    assert_eq!(alpha.rule_ids, ["local"]);
    assert_eq!(beta.host_ids, ["beta"]);
    assert_eq!(beta.rule_ids, ["remote", "dynamic"]);
    assert_eq!(
        beta.login_by_host,
        BTreeMap::from([("beta".into(), LOCAL.into())])
    );
    assert_ne!(alpha.id, beta.id);
    assert_eq!(beta.id, read().services.unwrap()[1].id);
    assert_eq!(review.services[1].endpoint, "fixture admin@beta.invalid:22");
    let plan = package
        .prepare(
            &Snapshot::default(),
            &Choices {
                service_ids: vec![beta.id.clone()],
                rule_ids: ids(&["dynamic"]),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(plan.hosts.len(), 2);
    let host = plan.hosts.iter().find(|h| h.name == "beta").unwrap();
    let card = &plan.services[0];
    assert_eq!(card.name, "service");
    assert!(!card.execution_enabled);
    assert_eq!(card.owner_host(), Some(host.id.as_str()));
    assert_eq!(card.rule_ids, std::slice::from_ref(&plan.rules[0].id));
    assert_eq!(card.login_by_host[&host.id], host.logins[0].id);
    assert_eq!(card.actions.len(), source.services[0].actions.len());
    assert_eq!(
        card.control.status_probe.as_ref().unwrap().action_id,
        card.actions.iter().find(|a| a.kind == "status").unwrap().id
    );
    let both = package
        .prepare(
            &Snapshot::default(),
            &Choices {
                service_ids: vec![alpha.id.clone(), beta.id.clone()],
                ..Default::default()
            },
        )
        .unwrap();
    assert_ne!(both.services[0].id, both.services[1].id);
    assert_ne!(
        both.services[0].actions[0].id,
        both.services[1].actions[0].id
    );
    assert_eq!(
        both.services[0].actions[0].command,
        both.services[1].actions[0].command
    );
}

#[test]
fn a_large_legacy_service_is_previewed_once_and_any_one_host_can_be_imported() {
    let source = workspace_fixture();
    let (mut document, _) = config_export::workspace(
        &source,
        &selection(&["standalone", "beta"], &[], &["service"]),
    )
    .unwrap();
    let card = &mut document["services"][0];
    card["hostIds"] = json!(["alpha", "beta", "standalone"]);
    card["control"] = json!(crate::service_control::Control::default());
    let command = "x".repeat(64_000);
    card["actions"] = json!((0..18)
        .map(|i| json!({
            "id":format!("a-{i}"), "kind":"custom", "label":"script", "command":command,
            "timeoutSecs":10, "successCodes":[0], "confirm":true
        }))
        .collect::<Vec<_>>());
    let bytes = serde_json::to_vec(&document).unwrap();
    assert!(bytes.len() < MAX_BYTES);
    let package = parse(&bytes).unwrap();
    let preview = package.preview(&Snapshot::default(), "t".into(), "large.json".into());
    assert!(serde_json::to_vec(&preview).unwrap().len() < MAX_BYTES);
    assert_eq!(preview.services.len(), 3);
    let first = &preview.services[0];
    let third = &preview.services[2];
    assert_eq!(first.definition.actions.len(), 18);
    assert_eq!(third.review_source_id.as_ref(), Some(&first.definition.id));
    assert!(third.definition.actions.is_empty());
    let plan = package
        .prepare(
            &Snapshot::default(),
            &Choices {
                service_ids: vec![third.definition.id.clone()],
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(plan.hosts.len(), 1);
    assert_eq!(plan.hosts[0].name, "standalone");
    assert_eq!(
        plan.services[0].owner_host(),
        Some(plan.hosts[0].id.as_str())
    );
    assert_eq!(plan.services[0].actions.len(), 18);
    assert_eq!(plan.services[0].actions[17].command, command);
    assert!(!plan.services[0].execution_enabled);
}

#[test]
fn a_partial_export_keeps_a_standalone_forward_separate_from_a_matching_service() {
    let mut source = workspace_fixture();
    source.services[0].rule_ids.clear();
    let mut another = source.services[0].clone();
    another.id = "another".into();
    source.services.push(another);
    let scope = selection(&[], &["local"], &["service"]);
    let (mut document, _) = config_export::workspace(&source, &scope).unwrap();
    assert!(document["services"][0].get("executionHostId").is_none());
    let choices = Choices {
        service_ids: ids(&["service"]),
        rule_ids: ids(&["local"]),
        ..Default::default()
    };
    let prepare = |doc: &Value| {
        parse(doc.to_string().as_bytes())
            .unwrap()
            .prepare(&Snapshot::default(), &choices)
            .unwrap()
    };
    let modern = prepare(&document);
    assert_eq!(modern.services.len(), 2);
    assert!(modern.services[0].rule_ids.is_empty());
    assert_eq!(
        modern.services[1].rule_ids,
        std::slice::from_ref(&modern.rules[0].id)
    );
    assert!(modern.services[1].actions.is_empty() && modern.services[1].login_by_host.is_empty());
    document["services"][0]["executionHostId"] = json!("");
    let legacy = prepare(&document);
    assert_eq!(legacy.services.len(), 1);
    assert_eq!(
        legacy.services[0].rule_ids,
        std::slice::from_ref(&legacy.rules[0].id)
    );
    let mut competitor = document["services"][0].clone();
    competitor["id"] = "another".into();
    document["services"]
        .as_array_mut()
        .unwrap()
        .push(competitor);
    let ambiguous = prepare(&document);
    assert!(ambiguous.services[0].rule_ids.is_empty());
    assert_eq!(
        ambiguous.services[1].rule_ids,
        std::slice::from_ref(&ambiguous.rules[0].id)
    );
}

#[test]
fn importing_rules_without_their_service_creates_one_command_free_card_per_local_forward() {
    let mut source = workspace_fixture();
    source.rules[0].service_protocol = Some(ServiceProtocol::Vnc);
    let mut other = source.rules[0].clone();
    other.id = "second".into();
    source.rules.push(other);
    let selected = ids(&["local", "second", "remote", "dynamic"]);
    let documents = [
        config_export::package(&source, &selected, false).unwrap(),
        config_export::package_with_services(&source, &selected, &ids(&["service"]), false)
            .unwrap(),
        config_export::workspace(
            &source,
            &selection(&[], &["local", "second", "remote", "dynamic"], &[]),
        )
        .unwrap()
        .0,
    ];
    assert!(documents[0].get("services").is_none());
    assert_eq!(documents[2]["services"], json!([]));
    for document in documents {
        let package = parse(document.to_string().as_bytes()).unwrap();
        let preview = package.preview(&Snapshot::default(), "t".into(), "rules.json".into());
        assert_eq!(
            preview
                .rules
                .iter()
                .filter(|r| r.kind == ForwardKind::L)
                .count(),
            2
        );
        let plan = package
            .prepare(
                &Snapshot::default(),
                &Choices {
                    rule_ids: selected.clone(),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(plan.services.len(), 2);
        assert_eq!(plan.rules.len(), 4);
        for rule in plan.rules.iter().filter(|r| r.kind == ForwardKind::L) {
            let card = plan
                .services
                .iter()
                .find(|s| s.rule_ids.as_slice() == std::slice::from_ref(&rule.id))
                .unwrap();
            assert_eq!(card.owner_host(), Some(rule.host_id.as_str()));
            assert_eq!(card.name, rule.name);
            assert_eq!(card.port, Some(rule.target_port));
            assert_eq!(
                card.direct_protocol,
                Some(crate::service::DirectProtocol::Vnc)
            );
            assert!(
                !card.execution_enabled && card.actions.is_empty() && card.login_by_host.is_empty()
            );
            assert!(card.control.start_action_id.is_none() && card.control.health_probe.is_none());
            card.validate().unwrap();
        }
        assert_ne!(plan.services[0].id, plan.services[1].id);
    }
}

#[test]
fn automatic_import_cards_respect_service_capacity_and_long_utf8_rule_names() {
    let mut source = workspace_fixture();
    source.rules[0].name = "联".repeat(100);
    let document = config_export::package(&source, &ids(&["local", "remote"]), false).unwrap();
    let package = parse(document.to_string().as_bytes()).unwrap();
    let choose = |rule| Choices {
        rule_ids: ids(&[rule]),
        ..Default::default()
    };
    let empty = Snapshot::default();
    let plan = package.prepare(&empty, &choose("local")).unwrap();
    assert_eq!(plan.rules[0].name, source.rules[0].name);
    assert_eq!(plan.services[0].name, "联".repeat(85));
    plan.services[0].validate().unwrap();
    let full = Snapshot {
        services: (0..MAX_SERVICES)
            .map(|i| crate::commands::Service {
                id: i.to_string(),
                ..source.services[0].clone()
            })
            .collect(),
        ..Default::default()
    };
    assert_eq!(
        package.prepare(&full, &choose("local")).err().unwrap(),
        "servicePackageLimit"
    );
    assert!(package
        .prepare(&full, &choose("remote"))
        .unwrap()
        .services
        .is_empty());
}

#[test]
fn share_limits_scope_and_requires_opt_in_for_executable_content() {
    let snapshot = workspace_fixture();
    let mut scope = selection(&[], &[], &["service"]);
    scope.include_service_commands = false;
    assert!(config_export::workspace(&snapshot, &scope)
        .err()
        .unwrap()
        .contains("exportCommandsRequired"));
    scope.include_service_commands = true;
    let (document, review) = config_export::workspace(&snapshot, &scope).unwrap();
    assert_eq!(review.hosts.len(), 2);
    assert_eq!(document["selectedHostIds"], json!([]));
    assert_eq!(document["rules"], json!([]));
    assert_eq!(document["services"][0]["ruleIds"], json!([]));
    let package = parse(document.to_string().as_bytes()).unwrap();
    let plan = package
        .prepare(
            &Snapshot::default(),
            &Choices {
                service_ids: ids(&["service"]),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(plan.hosts.len(), 2);
    assert_eq!(plan.services[0].host_ids.len(), 1);
    assert!(plan.rules.is_empty());

    let scope = selection(&[], &["local"], &[]);
    let (document, review) = config_export::workspace(&snapshot, &scope).unwrap();
    assert_eq!(review.hosts.len(), 2);
    assert_eq!(document["services"], json!([]));
    assert!(config_export::workspace(&snapshot, &selection(&["unrelated"], &[], &[])).is_err());
    assert!(config_export::workspace(
        &snapshot,
        &selection(&["standalone", "standalone"], &[], &[])
    )
    .is_err());
}

#[test]
fn reused_forward_uses_the_existing_hosts_current_credential() {
    let source = workspace_fixture();
    let (mut document, _) =
        config_export::workspace(&source, &selection(&[], &["local"], &[])).unwrap();
    assert!(document["rules"][0].get("loginIdentityId").is_none());
    document["rules"][0]["loginIdentityId"] = SHARED.into();
    document["rules"][0]["followHostLogin"] = false.into();
    let package = parse(document.to_string().as_bytes()).unwrap();
    let mut destination_host = host("existing");
    destination_host.logins.push(LoginIdentity {
        id: LOCAL.into(),
        label: "Fixture".into(),
        user: "deploy".into(),
        auth_method: AuthMethod::Agent,
        identity_files: vec![],
    });
    destination_host.default_login_id = Some(LOCAL.into());
    let destination = Snapshot {
        hosts: vec![destination_host.clone()],
        added_host_ids: ids(&["existing"]),
        ..Default::default()
    };
    let choices = Choices {
        rule_ids: ids(&["local"]),
        reuse_hosts: BTreeMap::from([("alpha".into(), "existing".into())]),
        ..Default::default()
    };
    let imported = package.prepare(&destination, &choices).unwrap();
    assert!(imported.hosts.is_empty() && imported.login_credentials.is_empty());
    assert_eq!(imported.rules[0].host_id, "existing");
    assert_eq!(imported.rules[0].login_identity_id, Some(LOCAL.into()));
    assert_eq!(destination.hosts[0], destination_host);
}

#[test]
fn v3_strict_boundary_rejects_hidden_fields_paths_and_dangling_references() {
    let source = workspace_fixture();
    let (document, _) =
        config_export::workspace(&source, &selection(&["alpha"], &[], &[])).unwrap();
    let reject = |mut value: Value, change: &dyn Fn(&mut Value)| {
        change(&mut value);
        assert!(parse(value.to_string().as_bytes()).is_err());
    };
    for change in [
        (|value: &mut Value| value["version"] = 2.into()) as fn(&mut Value),
        |value: &mut Value| value["loginCredentials"][0]["password"] = "SENSITIVE_FIXTURE".into(),
        |value: &mut Value| value["loginCredentials"][0]["identityFiles"] = json!(["/local/key"]),
        |value: &mut Value| value["loginCredentials"] = json!([]),
        |value: &mut Value| value["selectedHostIds"] = json!(["unknown"]),
        |value: &mut Value| value["hosts"][0]["defaultLoginId"] = LOCAL.into(),
        |value: &mut Value| value["hosts"][0]["proxyJump"] = "alpha".into(),
        |value: &mut Value| value["runtimeIncluded"] = true.into(),
        |value: &mut Value| value["credentialsIncluded"] = true.into(),
    ] {
        reject(document.clone(), &change);
    }
}

#[test]
fn review_fingerprint_ignores_runtime_but_covers_exported_content() {
    let mut source = workspace_fixture();
    let scope = selection(&["standalone"], &[], &[]);
    let (_, preview) = config_export::workspace(&source, &scope).unwrap();
    source.revision += 1;
    source.runtimes.clear();
    let (_, same) = config_export::workspace(&source, &scope).unwrap();
    assert_eq!(preview.fingerprint, same.fingerprint);
    config_export::reviewed_workspace(&source, &scope, &preview.fingerprint).unwrap();
    source.hosts[3].name = "changed".into();
    let (_, changed) = config_export::workspace(&source, &scope).unwrap();
    assert_ne!(preview.fingerprint, changed.fingerprint);
    assert!(
        config_export::reviewed_workspace(&source, &scope, &preview.fingerprint)
            .unwrap_err()
            .contains("exportPreviewChanged")
    );
}

#[test]
fn workspace_reports_conflicts_without_changing_the_requested_listener() {
    let source = workspace_fixture();
    let (document, _) =
        config_export::workspace(&source, &selection(&[], &["remote"], &[])).unwrap();
    let package = parse(document.to_string().as_bytes()).unwrap();
    let mut existing_rule = source.rules[1].clone();
    existing_rule.id = "existing".into();
    let destination = Snapshot {
        hosts: vec![host("beta")],
        rules: vec![existing_rule.clone()],
        ..Default::default()
    };
    let preview = package.preview(&destination, "token".into(), "workspace.json".into());
    assert!(preview.rules[0].listener_conflict && preview.rules[0].conflict);
    let plan = package
        .prepare(
            &destination,
            &Choices {
                rule_ids: ids(&["remote"]),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(plan.rules[0].name, "remote (2)");
    assert_eq!(plan.rules[0].bind_port, existing_rule.bind_port);
    assert!(!plan.rules[0].auto_connect);
}

#[test]
fn workspace_size_limit_applies_to_the_pretty_file_before_replacing_anything() {
    let hosts = (0..12)
        .map(|index| Host {
            tags: vec!["x".repeat(3900); 50],
            ..host(&format!("host-{index}"))
        })
        .collect::<Vec<_>>();
    let selected = hosts.iter().map(|host| host.id.clone()).collect::<Vec<_>>();
    let snapshot = Snapshot {
        hosts,
        added_host_ids: selected.clone(),
        ..Default::default()
    };
    let scope = WorkspaceSelection {
        host_ids: selected,
        ..selection(&[], &[], &[])
    };
    assert!(config_export::workspace(&snapshot, &scope)
        .err()
        .unwrap()
        .contains("configTooLarge"));

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("existing.json");
    std::fs::write(&path, b"original fixture").unwrap();
    let too_large = json!({"payload": "x".repeat(MAX_BYTES)});
    assert!(config_export::write(&path, &too_large)
        .unwrap_err()
        .contains("configTooLarge"));
    assert_eq!(std::fs::read(&path).unwrap(), b"original fixture");
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
}
