// Help must work before an agent has a profile or a desktop connection.
use std::process::Command;

fn offline(args: &[&str]) -> std::process::Output {
    let isolated = tempfile::tempdir().unwrap();
    Command::new(env!("CARGO_BIN_EXE_oriassh"))
        .env("ORIASSH_TEST_DATA_DIR", isolated.path())
        .env("ORIASSH_AGENT_KEY_DIR", isolated.path().join("profiles"))
        .args(args)
        .env("ORIASSH_AGENT_NAME", "")
        .output()
        .unwrap()
}

fn help(args: &[&str]) -> Vec<u8> {
    let result = offline(args);
    assert!(result.status.success(), "{args:?}");
    result.stdout
}

#[test]
fn host_and_service_help_show_login_and_launch_commands() {
    for (topic, command) in [
        (
            "terminal",
            "terminal history [--query TEXT] [--limit COUNT] [--list] [--session ID [--after CURSOR] [--record BLOCK]]",
        ),
        ("terminal", "terminal sessions"),
        ("terminal", "terminal attach SESSION"),
        ("terminal", "terminal execute SESSION"),
        ("exec", "exec HOST --service SERVICE_ID --action ACTION"),
        ("host", "host logins HOST"),
        ("host", "host add [SSH_ALIAS]"),
        ("host", "host use-login HOST LOGIN_ID"),
        ("service", "service open ID [--via FORWARD_ID]"),
        ("service", "service.directProtocol"),
        ("service", "[--browser edge|chrome|firefox]"),
        ("forward", "forward open ID"),
        ("forward", "openServiceButton"),
        ("forward", "serviceProtocol"),
        ("config", "restore automatic selection"),
        (
            "forward",
            "forward open-browser ID --browser edge|chrome|firefox",
        ),
    ] {
        let output = help(&["help", topic]);
        assert!(String::from_utf8_lossy(&output).contains(command));
    }
}

#[test]
fn service_open_usage_errors_lead_to_the_offline_route_guide() {
    let result = offline(&[
        "--agent",
        "Fixture",
        "service",
        "open",
        "fixture",
        "--start-forward",
        "--browser",
        "firefox",
    ]);
    assert_eq!(result.status.code(), Some(1));
    let error: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(error["code"], "invalid_arguments");
    assert_eq!(error["hint"], "Run oriassh help service open for usage.");
    let guide = String::from_utf8(help(&["help", "service", "open"])).unwrap();
    assert!(guide.contains("startForwardIds") && guide.contains("forwards[].id"));
    assert!(guide.contains("--start-forward") && guide.contains("VNC opens in OriaSSH"));
}

#[test]
fn offline_help_aliases_agree_at_the_root_and_for_topics() {
    for topic in [None, Some("canvas")] {
        let expected = match topic {
            Some(t) => help(&["help", t]),
            None => help(&["help"]),
        };
        assert!(String::from_utf8_lossy(&expected).contains("canvas"));
        let variants = match topic {
            Some(t) => vec![vec![t, "--help"], vec![t, "-h"], vec![t, "help"]],
            None => vec![vec![], vec!["--help"], vec!["-h"], vec!["help", "--help"]],
        };
        for args in variants {
            assert_eq!(help(&args), expected);
        }
    }
}

#[test]
fn offline_help_uses_the_command_path_when_operands_are_present() {
    assert_eq!(
        help(&["service", "template", "show", "dsh", "--help", "--json"]),
        help(&["help", "service", "template", "show", "--json"])
    );
    assert_eq!(
        help(&["capabilities", "local", "--help", "--json"]),
        help(&["help", "capabilities", "--json"])
    );
    assert_eq!(
        help(&["exec", "local", "--cwd", "/fixture", "--help", "--", "/bin/pwd"]),
        help(&["help", "exec", "local"])
    );
    let legacy: serde_json::Value = serde_json::from_slice(&help(&[
        "host",
        "use-login",
        "fixture",
        "account",
        "--help",
        "--json",
    ]))
    .unwrap();
    let compatibility = legacy["commands"][0]["results"][0]["compatibility"]
        .as_str()
        .unwrap();
    assert!(compatibility.contains("Legacy policies only"));
    assert!(compatibility.contains("--login LOGIN_ID"));
}

#[test]
fn offline_version_groups_and_wait_metadata_are_discoverable() {
    let version: serde_json::Value =
        serde_json::from_slice(&help(&["--version", "--json"])).unwrap();
    assert_eq!(version["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(help(&["task"]), help(&["help", "task"]));
    let info: serde_json::Value =
        serde_json::from_slice(&help(&["help", "task", "run", "--json"])).unwrap();
    assert_eq!(
        info["commands"][0]["results"][0]["whenPending"]["wait"],
        "task wait TASK_ID ID"
    );
    assert!(String::from_utf8_lossy(&help(&["operation", "status", "--help"])).contains("--raw"));
    assert!(String::from_utf8_lossy(&help(&["help", "service", "run"])).contains("'$health'"));
    let out = Command::new(env!("CARGO_BIN_EXE_oriassh"))
        .args(["operation", "wait", "example", "--timeout", "-1"])
        .env_remove("ORIASSH_AGENT_NAME")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stdout).contains("invalid_timeout"));
}

#[test]
fn every_indexed_command_is_searchable_and_common_workflows_are_linked() {
    let index: serde_json::Value = serde_json::from_slice(&help(&["help", "--json"])).unwrap();
    for group in index["commands"].as_array().unwrap() {
        for usage in group["usage"].as_array().unwrap() {
            let line = usage.as_str().unwrap();
            let mut args = vec!["help"];
            args.extend(line.split_whitespace().take_while(|word| {
                word.starts_with(|c: char| c.is_ascii_lowercase()) && !word.contains('|')
            }));
            let output = help(&args);
            assert!(String::from_utf8_lossy(&output).contains(line), "{line}");
        }
    }
    for group in ["host", "forward", "service"] {
        let info: serde_json::Value =
            serde_json::from_slice(&help(&["help", group, "--json"])).unwrap();
        let example = info["example"].as_str().unwrap();
        assert!(example.contains("help delete") && example.contains("help config"));
    }
    let guide = help(&["help", "delete", "--json"]);
    let guide_value: serde_json::Value = serde_json::from_slice(&guide).unwrap();
    assert_eq!(guide_value["commands"][0]["name"], "config");
    for group in ["config", "host", "forward", "service"] {
        assert_eq!(help(&[group, "delete", "--help", "--json"]), guide);
    }
    let config = String::from_utf8(help(&["help", "config"])).unwrap();
    for kind in ["host", "service", "forward"] {
        assert!(config.contains(&format!(r#""delete":{{"kind":"{kind}""#)));
    }
    for args in [
        vec!["exec"],
        vec!["pair"],
        vec!["canvas", "port"],
        vec!["canvas", "local"],
    ] {
        let mut explicit = vec!["help"];
        explicit.extend(&args);
        assert_eq!(help(&args), help(&explicit));
    }
}

#[test]
fn offline_service_templates_generate_config_input_and_reject_invalid_overrides() {
    let guide = String::from_utf8(help(&["help", "service", "template"])).unwrap();
    assert!(guide.contains("Windows PowerShell 5.1"));

    let value =
        |args: &[&str]| -> serde_json::Value { serde_json::from_slice(&help(args)).unwrap() };
    let list = value(&["service", "template", "list"]);
    assert!(list["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["id"] == "dsh-systemd"));
    let show = value(&["service", "template", "show", "dsh"]);
    let start = &show["definition"]["actions"][0];
    assert_eq!(start["mode"], "command");
    assert_eq!(start["timeoutSecs"], 0);
    assert_eq!(
        start["command"],
        "'dsh' '--profile' 'web' '--host' '127.0.0.1' '--port' '{{service.port}}'"
    );
    let draft = value(&[
        "service",
        "template",
        "draft",
        "dsh",
        "--host",
        "fixture",
        "--executable",
        "/opt/node/bin/dsh",
        "--port",
        "13081",
    ]);
    assert_eq!(draft["service"]["port"], 13081);
    assert_eq!(draft["service"]["executable"], "/opt/node/bin/dsh");
    assert_eq!(draft["service"]["template"], "dsh");
    assert_eq!(draft["hostId"], "fixture");
    for options in [
        vec!["dsh", "--host", "fixture", "--port", "0"],
        vec!["dsh", "--host", "fixture", "--executable", "relative"],
        vec!["missing", "--host", "fixture"],
        vec![
            "dsh-systemd",
            "--host",
            "fixture",
            "--resource",
            "invalid unit",
        ],
        vec!["dsh"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_oriassh"))
            .args(["service", "template", "draft"])
            .args(options)
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
    }
}

#[cfg(windows)]
#[test]
fn redirected_draft_preserves_unicode_in_legacy_console_code_pages() {
    let exe = "/opt/中文🚀/dsh";
    let output = help(&[
        "service",
        "template",
        "draft",
        "dsh",
        "--host",
        "fixture",
        "--executable",
        exe,
    ]);
    assert!(output.is_ascii());
    let draft: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(draft["service"]["executable"], exe);
}

#[test]
fn offline_theme_reference_matches_the_template() {
    let template: serde_json::Value =
        serde_json::from_slice(&help(&["theme", "template"])).unwrap();
    let reference: serde_json::Value = serde_json::from_slice(&help(&["theme", "tokens"])).unwrap();
    assert_eq!(reference["contract"], template["contract"]);
    for item in reference["items"].as_array().unwrap() {
        let key = item["path"].as_str().unwrap();
        assert!(
            item["usage"].is_string() && item["format"].is_string() && !item["example"].is_null(),
            "{key}"
        );
        if item["required"] == true {
            for mode in ["light", "dark"] {
                assert!(!template["modes"][mode][key].is_null(), "{key}");
            }
        }
    }
    let response: serde_json::Value =
        serde_json::from_slice(&help(&["theme", "tokens", "color.primary"])).unwrap();
    assert_eq!(response["token"]["type"], "color");
    let response: serde_json::Value = serde_json::from_slice(&help(&[
        "service",
        "template",
        "draft",
        "dsh",
        "--host",
        "A",
        "--service",
        "B",
    ]))
    .unwrap();
    assert_eq!(response["service"]["id"], "B");
    assert!(response["service"].get("port").is_none());
}
