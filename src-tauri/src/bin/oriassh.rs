#[path = "oriassh/theme.rs"]
mod theme;
#[cfg(windows)]
#[path = "oriassh/windows_launcher.rs"]
mod windows_launcher;
use serde_json::{json, Value};
use std::{io::Read, process::ExitCode};
#[cfg(not(windows))]
use std::{
    path::Path,
    process::{Child, Command, Stdio},
};

use oria_ssh_lib::agent_cli_commands::{command_prefix, TOPICS};
const GLOBALS: &str = "--agent NAME (ORIASSH_AGENT_NAME), --profile NAME (ORIASSH_AGENT_PROFILE), --no-wait (return the initial receipt), --json, --help/-h, --version/-V. ORIASSH_AGENT_KEY_DIR selects the identity key directory.";
const QUICKSTART: &str = "Agents: identify yourself on every call, e.g. oriassh --agent Codex config list to find saved host, service and forward IDs. Use the same name on later calls. To open a service, find its card on the requested host (oriassh help service open). You may keep the default avatar or design your own SVG (oriassh help icon). For arranging cards and connections, discover their IDs with canvas list, independently of SSH access. For a new service, first check service template list and inspect a matching template with service template show ID. When creating hosts, services or forwards, choose an icon and color suited to their purpose in the draft (oriassh help config). OriaSSH fills omitted appearance fields on creation. Preserve existing styles on unrelated edits. For interactive prompts that need the user, call terminal request-input SESSION and wait in the same conversation. Use capabilities for software, local and SSH policies, or capabilities HOST --login LOGIN_ID for one SSH account. Use local instead of a host ID for approved local file, terminal and command operations. --profile NAME is optional for an existing pairing. First access may need approval in OriaSSH. Keep the CLI process running while the user reviews the desktop notification. It waits through approval, credentials and host trust, then returns the result in the same call. If your tool yields a session handle, keep reading that session. For asynchronous use, put --no-wait before the command and track its receipt. Results are JSON. Exit codes: 0 success, 2 pending, 1 failed.";
const SERVICE_OPEN_GUIDE: &str = "Find the requested host in config list, then the service card added to that host. Cards with the same name on other hosts have their own IDs. When the card has one eligible loopback L forward, use service open ID --start-forward. It reuses the listener or starts the forward and opens the client in one operation. When this card has several routes, match its startForwardIds to forwards[].id and add --via FORWARD_ID for the intended route. Add --login LOGIN_ID for a specific account. With no default the sole eligible account is selected automatically. When a review offers several accounts, select one on the same desktop card. Keep waiting on the original request.
Use --host HOST to open the saved direct endpoint, or --via FORWARD_ID on its own for an existing listener. A linked SOCKS5 web service takes --via FORWARD_ID --browser edge|chrome|firefox. VNC opens in OriaSSH, websites in the browser, and databases in the registered protocol client. A completed receipt confirms the client was opened. The client handles connection and authentication. Server startup is a separate service action.";
const DELETE_GUIDE: &str = r#"To delete a workspace definition, choose exactly one draft:
{"hostId":"HOST","delete":{"kind":"forward","id":"FORWARD"}}
{"hostId":"HOST","delete":{"kind":"service","id":"SERVICE"}}
{"hostId":"HOST","delete":{"kind":"host","id":"HOST"}}
Use oriassh config preview --file draft.json (or --file - for stdin), review the affected resources, then oriassh config apply --plan PLAN_ID. Deleting configuration follows the effective deletion and resource permissions. Allowing high-risk deletion requires confirmation in desktop settings. Deleting a service also stops and deletes the local (L) forwards it owns. A legacy L forward shared by two cards stays with the surviving card until the last owner is deleted. The preview lists the affected forwards. Unrelated rules and R/D forwards remain. Deleting a forward stops its listener, including one left by a previously deleted service. An active service action or terminal can return resource_in_use. Remote service processes keep running. For remote project files, see oriassh help task delete."#;

const TEMPLATE_GUIDE: &str = "List and inspect built-in desktop recipes offline. Example: oriassh service template show dsh. To create a service, run oriassh service template draft dsh --host HOST_ID --port 13081 > draft.json, then oriassh config preview --file draft.json and oriassh config apply --plan PLAN_ID. This redirection also works in Windows PowerShell 5.1. To import into an existing service, add --service SERVICE_ID instead of --port. Preview the previous and replacement actions and checks, then apply the plan. The existing port, forward links and execution permission are preserved. Draft emits the input JSON directly. Managed templates accept --resource UNIT. For a structured launcher outside the remote SSH PATH, pass --executable /absolute/path/to/program. Native foreground starts stream output in command mode with timeout 0. Review and enable the new service on its desktop card. To track a long-running start, use --no-wait service run SERVICE_ID --host HOST_ID --action start and operation status OPERATION_ID.";

// PowerShell 5.1 decodes native stdout using the console code page before
// redirecting to UTF-16. JSON escapes survive every intermediate code page.
#[cfg(windows)]
fn template_json(value: &Value) -> String {
    use std::fmt::Write;
    let mut output = String::new();
    for ch in value.to_string().chars() {
        if ch.is_ascii() {
            output.push(ch);
        } else {
            for unit in ch.encode_utf16(&mut [0; 2]) {
                write!(output, "\\u{unit:04x}").expect("write to String");
            }
        }
    }
    output
}

fn template_command(args: &[String]) -> Result<Value, String> {
    use oria_ssh_lib::service_templates::catalog;
    match args {
        [list] if list == "list" => Ok(
            json!({"status":"ok","items":catalog::all().iter().map(|p| p.metadata()).collect::<Vec<_>>()}),
        ),
        [show, id] if show == "show" => {
            let preset = catalog::lookup(id)?;
            Ok(
                json!({"status":"ok","template":preset.metadata(),"definition":preset.for_agent(None, None)?}),
            )
        }
        [draft, id, options @ ..] if draft == "draft" => {
            let preset = catalog::lookup(id)?;
            let (mut host, mut resource, mut port, mut executable) = (None, None, None, None);
            let mut existing = None;
            for pair in options.chunks(2) {
                let [flag, value] = pair else {
                    return Err("invalid_arguments".into());
                };
                match flag.as_str() {
                    "--host" if host.is_none() && !value.trim().is_empty() => host = Some(value),
                    "--service" if existing.is_none() && !value.trim().is_empty() => {
                        existing = Some(value)
                    }
                    "--executable" if executable.is_none() => executable = Some(value.as_str()),
                    "--resource" if resource.is_none() => resource = Some(value.as_str()),
                    "--port" if port.is_none() => {
                        port = Some(
                            value
                                .parse::<u16>()
                                .ok()
                                .filter(|p| *p > 0)
                                .ok_or("invalid_port")?,
                        )
                    }
                    _ => return Err("invalid_arguments".into()),
                }
            }
            let host = host.ok_or("host_required")?;
            preset.for_agent(resource, executable)?;
            let mut service = json!({"template":id,"name":preset.name});
            if let Some(existing) = existing {
                if port.is_some() {
                    return Err("template_preserves_port".into());
                }
                service["id"] = json!(existing);
            } else if let Some(port) = port.or(preset.port) {
                service["port"] = json!(port);
            }
            if let Some(executable) = executable {
                service["executable"] = json!(executable);
            }
            if let Some(resource) = resource {
                service["resource"] = json!(resource);
            }
            Ok(json!({"hostId":host,"service":service}))
        }
        _ => Err("invalid_arguments".into()),
    }
}

fn help(args: &[String], as_json: bool) -> ExitCode {
    let args = match args {
        [group, command, ..]
            if matches!(group.as_str(), "config" | "host" | "forward" | "service")
                && command == "delete" =>
        {
            &args[..2]
        }
        [guide, ..] if guide == "delete" => &args[..1],
        _ => {
            let prefix = command_prefix(args);
            if prefix.is_empty() {
                args
            } else {
                prefix
            }
        }
    };
    let prefix = args.join(" ");
    let delete_guide = matches!(
        prefix.as_str(),
        "delete" | "config delete" | "host delete" | "forward delete" | "service delete"
    );

    let mut groups = Vec::new();
    for &(name, about, usage) in TOPICS {
        let commands: Vec<_> = usage
            .lines()
            .filter(|line| {
                if delete_guide {
                    return line.starts_with("config preview ")
                        || line.starts_with("config apply ");
                }
                prefix.is_empty()
                    || *line == prefix
                    || line
                        .strip_prefix(&prefix)
                        .is_some_and(|rest| rest.starts_with(' '))
            })
            .collect();
        if !commands.is_empty() {
            let results: Vec<_> = commands
                .iter()
                .map(|usage| {
                    let words: Vec<_> = usage.split_whitespace().take(2).collect();
                    let flow = match words.as_slice() {
                        ["theme", "template" | "tokens"] => "direct",
                        ["task", "open" | "terminal" | "exec"] => "operation",
                        ["task", "extend" | "files" | "read" | "write" | "delete" | "run"] => {
                            "task"
                        }
                        ["pair", ..]
                        | ["host", "list" | "add" | "request" | "logins" | "use-login" | "test"]
                        | ["canvas", ..]
                        | ["config", "list" | "apply"]
                        | ["service", "run" | "open" | "connect"]
                        | ["forward", "start" | "status" | "open" | "open-browser"]
                        | ["exec", ..]
                        | ["terminal", "open" | "attach" | "last" | "send" | "execute" | "key" | "request-input" | "read" | "close"]
                        | ["file", ..]
                        | ["transfer", ..]
                        | ["theme", ..] => "operation",
                        _ => "direct",
                    };
                    let mut item = json!({"usage":usage});
                    match flow {
                        "operation" => {
                            item["whenPending"] =
                                json!({"id":"operationId","wait":"operation wait OPERATION_ID"});
                        }
                        "task" => {
                            item["whenPending"] = json!({"id":"id","wait":"task wait TASK_ID ID"});
                        }
                        _ => {}
                    }
                    if words.as_slice() == ["terminal", "history"] {
                        item["whenPending"] = json!({"id":"panes[].operationId","wait":"operation wait OPERATION_ID"});
                    }
                    if matches!(words.as_slice(), ["task", "open"]) {
                        item["whenReady"] = json!({"id":"result.taskId"});
                    }
                    if words.as_slice() == ["host", "use-login"] {
                        item["compatibility"] = json!("Legacy policies only. For current policies, select the default in OriaSSH Agent access or pass --login LOGIN_ID to a command that supports it.");
                    }
                    item
                })
                .collect();
            groups
                .push(json!({"name":name,"description":about,"usage":commands,"results":results}));
        }
    }
    if groups.is_empty() {
        println!(
            "{}",
            json!({"status":"error","code":"unknown_help_topic","hint":"Run oriassh help."})
        );
        return ExitCode::FAILURE;
    }
    let example = match args.first().map(String::as_str) {
        Some("config") => Some(r##"Example draft for a new host, service and local forward:
{"host":{"name":"Development","address":"dev.example.com","user":"dev","port":22},"service":{"name":"Web","port":8080},"forward":{"name":"Preview","kind":"L","bindAddress":"127.0.0.1","bindPort":0,"targetHost":"127.0.0.1","targetPort":8080}}
Use config list for IDs of editable local definitions, independently of SSH access. For an existing host, use its hostId at the top level. Pass the draft to config preview, inspect the result, then pass its planId to config apply. Newly saved forwards are stopped. For a new local (L) forward, supply forward.serviceId for an existing service on this host or create the service in the same draft.
Set a service card's connection protocol with {"hostId":"HOST","service":{"id":"SERVICE","directProtocol":"https"}}. The supported values are http, https, vnc, postgresql, mysql, mongodb, redis and rediss. Use null to restore automatic selection.
Set a fixed L/R forward's Open Service button with {"hostId":"HOST","forward":{"id":"FORWARD","serviceProtocol":"http"}}. Use http, https or vnc to match the actual service, or null to clear the selection. Changing only the protocol needs no reconnect. D (SOCKS5) uses a proxy browser.
A dynamic (D) forward can serve multiple services on its SSH host, each using its own port. Include forward.serviceId in a D route draft to add a link. To replace only the links of an existing D forward, preview {"hostId":"HOST","forward":{"id":"FORWARD","serviceIds":["SERVICE_A","SERVICE_B"]}}. An empty serviceIds array clears the links.
To rename a host, preview {"hostId":"HOST","host":{"name":"NEW_NAME"}}.
Change a manually managed host's address, user, port or ProxyJump chain with {"hostId":"HOST","host":{"address":"new.example.com","port":2222,"proxyJump":"JUMP_ID"}}. ProxyJump takes ordered, comma-separated saved host IDs; null clears the chain. The desktop reviews the new route.
Use service.loginId to select an already attached SSH identity for the draft's host; null follows the host default. Editing service.port also updates linked fixed forwards in one reviewed plan. service.control accepts the desktop policy (statusProbe, healthProbe, startActionId, checkAfterActions, ttlSecs). Custom probes are reviewed in the desktop; changing only the execution permission remains a desktop action.
Set startup and recovery settings without editing a listener: {"hostId":"HOST","forward":{"id":"FORWARD","autoConnect":true,"reconnect":{"enabled":true,"maxAttempts":8,"initialDelaySecs":2,"maxDelaySecs":30}}}.
All three resources accept appearance.icon (builtin ID or one emoji) and appearance.color (#RRGGBB). List supported builtin IDs with oriassh config icons. Choose a meaningful style as part of creation; omitted fields receive defaults based on the name, port or linked service. A later edit preserves omitted fields; null clears an individual field.
Examples of appearance-only edits:
{"hostId":"HOST","host":{"appearance":{"icon":{"kind":"emoji","value":"🖥️"},"color":"#367AB1"}}}
{"hostId":"HOST","service":{"id":"SERVICE","appearance":{"icon":{"kind":"builtin","value":"gitea"},"color":"#67ad98"}}}
{"hostId":"HOST","forward":{"id":"FORWARD","appearance":{"icon":{"kind":"builtin","value":"network"},"color":"#58b9c8"}}}
For a new service, use oriassh help service template to start from a built-in recipe. To add or update one service action by ID: {"hostId":"HOST","service":{"id":"SERVICE","commands":[{"id":"status","kind":"status","label":"Status","command":"uname -s","timeoutSecs":15,"successCodes":[0],"confirm":true}]}}. Other actions are preserved. Use service.removeCommands with selected IDs to remove them. Saving does not execute commands or change execution permission."##),
        Some("service") if args.get(1).is_some_and(|s| s == "template") => Some(TEMPLATE_GUIDE),
        Some("service") if args.get(1).is_some_and(|s| s == "open") => Some(SERVICE_OPEN_GUIDE),
        Some("service") => Some("Use config list to find the requested host, then select its service card. See oriassh help service open for its client and SSH route. Use --login LOGIN_ID with service run and service connect. A pinned service account runs its actions. For service connect, --login selects the forwarding account and also runs actions when no service account is pinned. Use service template list, show and draft to create a service from a desktop template. service list includes port, directProtocol, the effective direct protocol in openProtocolByHost, forwardIds, executionEnabled, action IDs and available checks. To show a direct launch button on the service card, save a port and use service.directProtocol if the protocol cannot be inferred. If the Open Service button is missing on a forward, use forward status FORWARD_ID and check openServiceButton; set forward.serviceProtocol as needed. See oriassh help config for draft examples. If service_disabled is returned, open the service card and choose Review and enable. Use --action '$status' or --action '$health' for configured probes (quote the dollar sign in your shell). An action marked for confirmation requires desktop approval each time under the standard presets. Fully managed SSH skips the action's confirmation unless the effective permission requires approval. For deletion see oriassh help delete."),
        Some("forward") => Some(r#"Use forward status ID for the current phase, actual listener address/port, configured serviceProtocol and openServiceButton (visible, enabled, reason and hint). With no protocol selected on an L/R forward the button is hidden. Preview {"hostId":"HOST","forward":{"id":"FORWARD","serviceProtocol":"http"}} with config preview --file -, then use config apply --plan PLAN_ID. Choose the actual protocol (http, https or vnc), or null to clear it. The button is enabled when the configured forward is listening with current connection settings and has a reachable entrance. For VNC, use the service card when available. For a known VNC forward, start it if stopped and use forward open ID --vnc to open OriaSSH’s built-in viewer, including when the rule has no saved protocol. D uses forward open-browser. Use forward list to find visible rule IDs or config list to find saved configurations. A status query for a known rule can request its host scope. Use forward start ID --login LOGIN_ID to choose an account from host logins HOST. For a known configured loopback rule, forward start can request the SSH host scope and resume under the same operationId. forward stop stops a forward started by your identity. For dynamic forwarding links see serviceIds in oriassh help config. For deletion see oriassh help delete."#),
        Some("operation") => Some("operation list returns your operation IDs and statuses. status reads once. wait polls for up to 60 seconds by default. --timeout SECONDS returns the latest pending state with waitTimedOut and exit 2; the operation continues. --raw writes completed file bytes to stdout. Authentication, trust and transfer conflicts require desktop input."),
        Some("host") => Some("host add ALIAS saves a workspace record. When host list shows accountSelectionRequired, use capabilities HOST --login LOGIN_ID for account-specific permissions. host logins HOST lists allowed SSH identities. currentLoginId is the effective choice when --login is omitted. defaultLoginId identifies a configured default. host test HOST --login LOGIN_ID tests an allowed identity. Without --login, SSH commands use this Agent’s default, or the only eligible target account if no default is set. Manage the allowed accounts and Agent default in OriaSSH Settings > Agent access. host use-login HOST LOGIN_ID changes the saved host login for legacy Agent policies only. For current policies, choose the Agent default in Settings > Agent access > Advanced > SSH operations, or pass --login LOGIN_ID to an individual command that supports it. Host discovery and saving records do not connect. For names, appearances or deletion see oriassh help config or oriassh help delete."),
        Some("icon") => Some(r##"Draw a static SVG up to 32 KiB using the SVG namespace, a viewBox, paths/shapes and optional local gradients. Example: <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="10" fill="#3178c6"/></svg>. Submit with oriassh --agent Codex icon set --file - (stdin) or --file avatar.svg."##),
        Some("canvas") => Some("Use canvas list for card and forward IDs even when SSH host access is disabled. View canvas controls layout queries. Moving cards and ports uses the layout permissions. A port belongs to the forward’s host. OFFSET is a fraction from 0 to 1 along the chosen edge, measured from the left or top. Reset restores automatic placement. Coordinates are canvas units at the card's top left. X increases rightwards, Y downwards. The origin is independent of zoom and pan. Move accepts finite coordinates between -1000000 and 1000000. Use operation wait ID for pending changes."),
        Some("transfer") => Some("Use absolute paths. A transfer requests missing SSH host scope in the current operation. Between-host transfers require download permission on the source account and upload permission on the destination account, with directory access at both endpoints. Uploads and downloads share one list of authorized local folders and also require the corresponding remote directory scope. The destination must be an existing directory. OriaSSH preserves the source name and recursively copies directories. Use transfer pause or transfer resume with your active operation ID. Track it with operation status/wait or cancel with operation cancel. Resolve conflicts in the desktop transfer queue."),
        Some("theme") => Some("Start offline: oriassh theme template > theme.json. Use oriassh theme tokens or theme tokens color.primary for purpose, type, constraints and an example. Edit modes.light and modes.dark, then run oriassh theme create --name NAME --file theme.json. Use theme list for IDs and theme show ID to read result.theme. Apply a theme with theme use ID. Use theme edit ID --file theme.json [--name NAME] or theme delete ID for a custom theme."),
        Some("file") => Some("Use file commands to inspect and edit authorized directories. Use local instead of an SSH host ID to work on this computer. file delete local PATH [PATH ...] deletes approved local files or empty directories. file write accepts up to 256 KiB, and file read returns up to 32 KiB with nextOffset. After an SSH version conflict, get the current version from the file_exists receipt of a write without --overwrite. Reread and reconcile the file before passing that version to --overwrite. If the file is absent, the write without --overwrite creates it. The retry requires approval under the standard SSH presets. Fully managed SSH applies the effective write permission. file mkdir creates one directory under an authorized write root. file rename accepts a new name in the same parent directory, reviews the exact change and will not replace an existing item. For file deletion in an authorized project, see oriassh help task delete. For transfers, see oriassh help transfer."),
        Some("exec") => Some("Run oriassh --agent Codex exec HOST_ID -- uname -s to query a Unix-like kernel. Add --login LOGIN_ID before -- to select a permitted account, or omit it to use the Agent default or the sole eligible account. Use capabilities HOST --login LOGIN_ID to inspect the effective permissions. Use exec local [--cwd DIRECTORY] -- PROGRAM [ARG ...] to execute on this computer. The direct command rules cover built-in diagnostics, fixed program and argument combinations, and arbitrary commands. Built-in diagnostics include uname (optionally -s, -r, -m, -a), id (optionally -u or -un), whoami, and cat /etc/os-release. Use service run ID --host HOST --action ACTION for configured service actions. The SSH exec channel returns stdout, stderr and exit status without opening a terminal pane. If approval or credentials are needed, keep the CLI session running."),
        Some("terminal") => Some("Use terminal last HOST [--login LOGIN_ID] for the latest completed command on the selected account in the active tab. terminal sessions lists available local and SSH panes with sessionId, SSH loginId, tab and pane positions. terminal attach SESSION requests access to an existing pane, without opening another connection. terminal open HOST [--login LOGIN_ID] opens a shared terminal or reuses one already handed to you on the selected account. Use terminal open local to open a terminal on this computer. terminal history searches completed commands in the active tab. Add --session ID to target any listed pane, --list to omit output, --record BLOCK to get one command, or --after CURSOR for another page. terminal read SESSION reads live output and supports --after CURSOR. terminal send SESSION --stdin stages one command for the user; add --execute before --stdin to run it yourself. terminal execute SESSION submits the current draft. terminal key SESSION KEY requires execution permission. Use terminal request-input SESSION when a prompt needs the user; wait for it to complete or run terminal status SESSION to check the input owner. Add --finish key for single-key menus. Never request secrets in chat. If the user stops sharing, attach again only when the task needs access. For one-shot commands use exec."),
        Some("capabilities") => Some("Use the same --agent or --profile as the operation. Run capabilities for this Agent’s software, local and default SSH policies. defaultPreset reports the common approval preset, or null for separate or legacy policies. software.configInventory and software.canvasInventory report the rules for config list and canvas list. Run capabilities local to inspect this computer’s policy, including local.fixedCommands. Run capabilities HOST for the default or sole eligible account, or capabilities HOST --login LOGIN_ID to inspect a permitted account’s effective rules. target.fixedCommands lists exact argument vectors with their modes, and target.serviceActions lists service and action IDs with their effective modes. Use host list and host logins HOST for IDs. Manage policy in OriaSSH Settings > Agent access."),
        Some("pair") => Some("For explicit pairing, use oriassh --profile dev pair --name Builder and compare the short code in OriaSSH. Reuse --profile dev for later calls. Named agents can also start directly with --agent NAME."),
        Some("task") => Some("Example: oriassh task open HOST /srv/app. An added directory opens directly. Otherwise ask the user to allow the directory in OriaSSH. The command waits and returns result.taskId for task read, write or run. For background work use --no-wait before the command, then operation wait OPERATION_ID or task wait TASK_ID ID. Project sessions have no default expiry. Use --minutes (1 to 480) only for a time-limited session. Run any program with task exec TASK -- PROGRAM [ARG ...] in the project directory under the SSH account’s command permissions. build and test require read access. Both waits accept --timeout SECONDS (default 60). A timeout returns exit 2 and leaves the action running. Builds and tests use the tool detected from the project, with an optional --tool on task run. File deletion follows the SSH file deletion setting within authorized directories. A changed deletion manifest requires confirmation. A conflicting overwrite also requires confirmation unless Fully managed SSH applies."),
        _ => None,
    };
    let config_example;
    let example = if delete_guide {
        Some(DELETE_GUIDE)
    } else if args.first().is_some_and(|group| group == "config") {
        config_example = format!("{}\n{DELETE_GUIDE}", example.unwrap_or_default());
        Some(config_example.as_str())
    } else {
        example
    };
    if as_json {
        println!(
            "{}",
            json!({"usage":"oriassh [--agent NAME] COMMAND","quickstart":QUICKSTART,"globalOptions":GLOBALS,"guides":{"delete":"oriassh help delete"},"pending":{"waiting_for_input":"Enter the requested input in the desktop terminal; the waiting command resumes","waiting_for_access":"Approve access on the desktop; the waiting command resumes","waiting_for_pairing":"Compare the short code on the desktop","waiting_for_approval":"Review the request on the desktop","waiting_for_auth":"Enter credentials on the desktop","waiting_for_trust":"Verify the fingerprint on the desktop","waiting_for_transfer":"Resolve the conflict or resume the transfer on the desktop"},"commands":groups,"example":example})
        );
    } else {
        println!(
            "OriaSSH · local CLI for SSH workspaces\n\nUsage: oriassh [--agent NAME] COMMAND\n"
        );
        for group in groups {
            let name = group["name"].as_str().unwrap();
            println!("  {name:<13} {}", group["description"].as_str().unwrap());
            if !args.is_empty() {
                for line in group["usage"].as_array().unwrap() {
                    println!("    oriassh {}", line.as_str().unwrap());
                }
            }
        }
        if args.is_empty() {
            println!("\nWorkflow: oriassh help delete  (host, service or forward configuration)");
        }
        if let Some(example) = example {
            println!("\n{example}");
        }
        println!("\n{GLOBALS}");
        if args.is_empty() {
            println!("\n{QUICKSTART}");
        }
        println!("Use oriassh help COMMAND or oriassh COMMAND --help for syntax.");
    }
    ExitCode::SUCCESS
}

fn coordinate(s: &str) -> Result<f64, String> {
    s.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && v.abs() <= 1_000_000.0)
        .ok_or_else(|| "invalid_position".into())
}
fn input(path: &str, limit: usize) -> Result<Vec<u8>, String> {
    let reader: Box<dyn Read> = if path == "-" {
        Box::new(std::io::stdin())
    } else {
        Box::new(std::fs::File::open(path).map_err(|_| "file_unavailable")?)
    };
    let mut bytes = Vec::new();
    reader
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "file_unavailable")?;
    if bytes.len() > limit {
        return Err("input_too_large".into());
    }
    Ok(bytes)
}

fn text_input(path: &str, limit: usize, invalid: &str) -> Result<String, String> {
    // Windows PowerShell 5.1 redirects native stdout as UTF-16LE. Allow its
    // encoded size, then enforce the existing limit on the decoded UTF-8 text.
    let bytes = input(path, limit * 2 + 3)?;
    let text = if let Some(utf16) = bytes.strip_prefix(&[0xff, 0xfe]) {
        let (units, remainder) = utf16.as_chunks::<2>();
        if !remainder.is_empty() {
            return Err(invalid.into());
        }
        char::decode_utf16(units.iter().copied().map(u16::from_le_bytes))
            .collect::<Result<String, _>>()
            .map_err(|_| invalid)?
    } else {
        let utf8 = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
        if utf8.len() > limit {
            return Err("input_too_large".into());
        }
        std::str::from_utf8(utf8).map_err(|_| invalid)?.to_owned()
    };
    if text.len() > limit {
        return Err("input_too_large".into());
    }
    Ok(text)
}

fn json_input(path: &str) -> Result<Value, String> {
    let source = text_input(path, 65536, "invalid_json")?;
    serde_json::from_str(&source).map_err(|_| "invalid_json".into())
}

fn task(args: &[&str]) -> Result<Value, String> {
    let (id, request) = match args {
        ["open", host, "--file", path] => {
            return Ok(json!({"op":"taskopen","host":host,"spec":json_input(path)?}))
        }
        ["open", host, root] => {
            return Ok(json!({"op":"taskopendirectory","host":host,"root":root}))
        }
        ["open", host, root, options @ ..] => {
            let mut overrides = json!({});
            for pair in options.chunks(2) {
                match pair {
                    ["--name", v] => overrides["name"] = json!(v),
                    ["--minutes", v] => {
                        overrides["minutes"] =
                            json!(v.parse::<u32>().map_err(|_| "invalid_duration")?)
                    }
                    ["--tool", v] => overrides["tool"] = json!(v),
                    ["--actions", v] => {
                        let actions: Vec<_> = v.split(',').collect();
                        if actions
                            .iter()
                            .any(|a| !matches!(*a, "read" | "write" | "build" | "test"))
                        {
                            return Err("invalid_actions".into());
                        }
                        overrides["actions"] = json!(actions);
                    }
                    _ => return Err("invalid_arguments".into()),
                }
            }
            return Ok(
                json!({"op":"taskopendirectory","host":host,"root":root,"options":overrides}),
            );
        }
        ["list"] => ("", json!({"action":"list"})),
        ["status", id] => (*id, json!({"action":"status"})),
        ["status" | "wait", id, op] => (*id, json!({"action":"status","op":op})),
        [action @ ("end" | "terminal"), id] => (*id, json!({"action":action})),
        ["extend", id, "--file", path] => {
            (*id, json!({"action":"extend","spec":json_input(path)?}))
        }
        [action @ ("read" | "files"), id, path, rest @ ..] => {
            let offset = match rest {
                [] => 0,
                ["--offset", v] => v.parse::<u64>().map_err(|_| "invalid_offset")?,
                _ => return Err("invalid_arguments".into()),
            };
            (*id, json!({"action":action,"path":path,"offset":offset}))
        }
        ["write", id, path, "--file", local, rest @ ..] => {
            let version = match rest {
                [] => None,
                ["--version", v] => Some(*v),
                _ => return Err("invalid_arguments".into()),
            };
            (
                *id,
                json!({"action":"write","path":path,"data":data_encoding::BASE64.encode(&input(local,262144)?),"version":version}),
            )
        }
        ["exec", id, "--", argv @ ..] if !argv.is_empty() => {
            (*id, json!({"action":"exec","argv":argv}))
        }
        ["delete", id, paths @ ..] if !paths.is_empty() => {
            (*id, json!({"action":"delete","paths":paths}))
        }
        ["run", id, kind @ ("build" | "test"), options @ ..] => {
            let mut r = json!({"action":"run","kind":kind});
            let mut options = options;
            while !options.is_empty() {
                match options {
                    ["--root", v, rest @ ..] => {
                        r["root"] = json!(v);
                        options = rest;
                    }
                    ["--tool", v, rest @ ..] => {
                        r["tool"] = json!(v);
                        options = rest;
                    }
                    ["--artifact", v, rest @ ..] => {
                        r["artifact"] = json!(v);
                        options = rest;
                    }
                    ["--filter", v, rest @ ..] => {
                        r["filter"] = json!(v);
                        options = rest;
                    }
                    ["--verbose", rest @ ..] => {
                        r["verbose"] = json!(true);
                        options = rest;
                    }
                    _ => return Err("invalid_arguments".into()),
                }
            }
            (*id, r)
        }
        _ => return Err("invalid_arguments".into()),
    };
    Ok(json!({"op":"task","id":id,"request":request}))
}
fn command(args: &[String]) -> Result<Value, String> {
    let mut a: Vec<_> = args.iter().map(String::as_str).collect();
    if matches!(a.as_slice(), ["service", "open" | "run" | "connect", _, ..]) {
        // Put the account option last for the shared login parser. Skip each other
        // option's value so an action whose name is "--login" stays intact.
        let mut index = 3;
        while let Some(&flag) = a.get(index) {
            if flag == "--login" && index + 1 < a.len() {
                a[index..].rotate_left(2);
                break;
            }
            index += if flag == "--start-forward" { 1 } else { 2 };
        }
    }
    if let [base @ .., "--login", login] = a.as_slice() {
        if matches!(
            base,
            ["service", "run", ..]
                | ["service", "connect", ..]
                | ["service", "open", _, "--host", _]
                | ["service", "open", _, "--start-forward"]
                | ["service", "open", _, "--via", _, "--start-forward"]
                | ["service", "open", _, "--start-forward", "--via", _]
                | ["exec", _, "--service", _, "--action", _]
                | ["terminal", "last", _]
                | ["forward", "start", _]
                | ["file", "list" | "read" | "write" | "mkdir" | "rename", ..]
                | ["task", "open", ..]
                | ["transfer", "upload" | "download", ..]
        ) {
            if !valid_login(login) {
                return Err("invalid_arguments".into());
            }
            let mut request = command_body(base)?;
            if request["host"] == "local" {
                return Err("invalid_arguments".into());
            }
            let op = match request["op"].as_str() {
                Some(
                    op @ ("servicerun" | "serviceconnect" | "serviceopenforward"
                    | "serviceopendirect" | "terminallast" | "forwardstart"),
                ) => op,
                Some("file") => "fileas",
                Some("write") => "writeas",
                Some("filemutation") => "filemutationas",
                Some("taskopen") => "taskopenas",
                Some("taskopendirectory") => "taskopendirectoryas",
                Some("transfer") => "transferas",
                _ => return Err("invalid_arguments".into()),
            };
            request["op"] = json!(op);
            request["login"] = json!(login);
            return Ok(request);
        }
    }
    command_body(&a)
}

fn valid_login(login: &str) -> bool {
    !login.is_empty() && !login.starts_with('-')
}

fn command_body(args: &[&str]) -> Result<Value, String> {
    Ok(match args {
        ["icon", "set", "--file", path] => {
            let svg = text_input(path, 32 * 1024, "invalid_agent_icon")?;
            json!({"op":"icon","svg":svg})
        }
        ["transfer", "between", source_host, source, target_host, destination, options @ ..] => {
            let mut source_login = None;
            let mut target_login = None;
            for pair in options.chunks(2) {
                match pair {
                    ["--source-login", login] if source_login.is_none() && valid_login(login) => {
                        source_login = Some(*login);
                    }
                    ["--target-login", login] if target_login.is_none() && valid_login(login) => {
                        target_login = Some(*login);
                    }
                    _ => return Err("invalid_arguments".into()),
                }
            }
            let mut request = json!({"op":"relay","source_host":source_host,"source":source,"target_host":target_host,"destination":destination});
            if source_login.is_some() || target_login.is_some() {
                request["op"] = json!("relayas");
                request["source_login"] = json!(source_login);
                request["target_login"] = json!(target_login);
            }
            request
        }
        ["transfer", direction @ ("upload" | "download"), host, source, target] => {
            let (local, remote) = if *direction == "upload" {
                (source, target)
            } else {
                (target, source)
            };
            if !std::path::Path::new(local).is_absolute() {
                return Err("local_absolute_path_required".into());
            }
            if std::fs::symlink_metadata(local)
                .map_err(|_| "file_unavailable")?
                .is_symlink()
            {
                return Err("unsupportedTransfer".into());
            }
            let local = std::fs::canonicalize(local).map_err(|_| "file_unavailable")?;
            json!({"op":"transfer","direction":direction,"host":host,"local":local.to_str().ok_or("invalid_path")?,"remote":remote})
        }
        ["theme", "list"] => json!({"op":"theme","request":{"action":"list"}}),
        ["theme", action @ ("show" | "use" | "delete"), id] => {
            json!({"op":"theme","request":{"action":action,"id":id}})
        }
        ["theme", "create", "--name", name, "--file", path] => {
            let source = text_input(path, 128 * 1024, "invalid_theme")?;
            json!({"op":"theme","request":{"action":"create","name":name,"source":source}})
        }
        ["theme", "edit", id, "--file", path, rest @ ..] => {
            let name = match rest {
                [] => None,
                ["--name", name] => Some(*name),
                _ => return Err("invalid_arguments".into()),
            };
            let source = text_input(path, 128 * 1024, "invalid_theme")?;
            let mut request = json!({"action":"edit","id":id,"source":source});
            if let Some(name) = name {
                request["name"] = json!(name);
            }
            json!({"op":"theme","request":request})
        }
        ["canvas", "list"] => json!({"op":"canvaslist"}),
        ["canvas", "get", host] => json!({"op":"canvas","request":{"action":"get","host":host}}),
        ["canvas", "local", "get"] => json!({"op":"canvas","request":{"action":"getlocal"}}),
        ["canvas", "move", host, x, y] => {
            json!({"op":"canvas","request":{"action":"move","host":host,"x":coordinate(x)?,"y":coordinate(y)?}})
        }
        ["canvas", "local", "move", x, y] => {
            json!({"op":"canvas","request":{"action":"movelocal","x":coordinate(x)?,"y":coordinate(y)?}})
        }
        ["canvas", "port", "get", host, rule, end @ ("host" | "local")] => {
            json!({"op":"canvas","request":{"action":"getport","host":host,"rule":rule,"end":end}})
        }
        ["canvas", "port", "reset", host, rule, end @ ("host" | "local")] => {
            json!({"op":"canvas","request":{"action":"setport","host":host,"rule":rule,"end":end,"placement":null}})
        }
        ["canvas", "port", "set", host, rule, end @ ("host" | "local"), side @ ("top" | "right" | "bottom" | "left"), offset] =>
        {
            let offset = coordinate(offset)?;
            if !(0.0..=1.0).contains(&offset) {
                return Err("invalid_position".into());
            }
            json!({"op":"canvas","request":{"action":"setport","host":host,"rule":rule,"end":end,"placement":{"side":side,"offset":offset}}})
        }
        ["icon", "clear"] => json!({"op":"icon","svg":null}),
        ["task", args @ ..] => task(args)?,
        ["pair", "--name", name] => json!({"op":"pair","name":name}),
        ["capabilities"] => json!({"op":"capabilities"}),
        ["capabilities", host] if !host.starts_with('-') => {
            json!({"op":"capabilities","host":host})
        }
        ["capabilities", host, "--login", login]
            if *host != "local" && !host.starts_with('-') && valid_login(login) =>
        {
            json!({"op":"capabilities","host":host,"login":login})
        }
        ["host", "request"] => json!({"op":"hostrequest"}),
        ["host", "add"] => json!({"op":"hostadd"}),
        ["host", "add", alias] => json!({"op":"hostadd","alias":alias}),
        ["host", "logins", host] => json!({"op":"hostlogins","host":host}),
        ["host", "test", host] => json!({"op":"hosttest","host":host}),
        ["host", "test", host, "--login", login] => {
            json!({"op":"hosttest","host":host,"login":login})
        }
        ["host", "use-login", host, login] => {
            json!({"op":"hostuselogin","host":host,"login":login})
        }
        [kind @ ("host" | "service" | "forward"), "list"] => json!({"op":"list","kind":kind}),
        ["config", "list"] => json!({"op":"configlist"}),
        ["config", "preview", "--file", path] => json!({"op":"preview","draft":json_input(path)?}),
        ["file", "write", host, path, "--file", local, rest @ ..] => {
            let expected = match rest {
                [] => None,
                ["--overwrite", v] => Some(*v),
                _ => return Err("invalid_arguments".into()),
            };
            json!({"op":"write","host":host,"path":path,"data":data_encoding::BASE64.encode(&input(local, 256*1024)?),"expected":expected})
        }
        ["terminal", "history", options @ ..] => {
            let mut query = "";
            let mut after = 0u64;
            let mut limit = 100usize;
            let mut session = None;
            let mut list_only = false;
            let mut record = None;
            let mut options = options;
            while !options.is_empty() {
                match options {
                    ["--list", rest @ ..] => {
                        list_only = true;
                        options = rest;
                    }
                    ["--record", value, rest @ ..] => {
                        record = Some(*value);
                        options = rest;
                    }
                    ["--query", value, rest @ ..] if value.len() <= 1024 => {
                        query = value;
                        options = rest;
                    }
                    ["--session", value, rest @ ..] => {
                        session = Some(*value);
                        options = rest;
                    }
                    ["--after", value, rest @ ..] => {
                        after = value.parse().map_err(|_| "invalid_cursor")?;
                        options = rest;
                    }
                    ["--limit", value, rest @ ..] => {
                        limit = value.parse().map_err(|_| "invalid_arguments")?;
                        options = rest;
                    }
                    _ => return Err("invalid_arguments".into()),
                }
            }
            if !(1..=500).contains(&limit)
                || ((after > 0 || record.is_some()) && session.is_none())
                || (list_only && record.is_some())
            {
                return Err("invalid_arguments".into());
            }
            json!({"op":"history","query":query,"after":after,"limit":limit,"session":session,"list_only":list_only,"record":record})
        }
        ["terminal", "sessions"] => json!({"op":"terminalsessions"}),
        ["terminal", "close", session] => json!({"op":"terminalclose","session":session}),
        ["terminal", "attach", session] => json!({"op":"terminalattach","session":session}),
        ["terminal", "status", session] => json!({"op":"terminalstatus","session":session}),
        ["terminal", "last", host] => json!({"op":"terminallast","host":host}),
        ["terminal", "open", host] => json!({"op":"terminalopen","host":host}),
        ["terminal", "open", host, "--login", login] if *host != "local" && valid_login(login) => {
            json!({"op":"terminalopenas","host":host,"login":login})
        }
        ["terminal", "request-input", session] => {
            json!({"op":"terminalrequestinput","session":session})
        }
        ["terminal", "request-input", session, "--finish", finish @ ("enter" | "key")] => {
            json!({"op":"terminalrequestinput","session":session,"finish":finish})
        }
        ["terminal", "read", session] => json!({"op":"terminalread","session":session}),
        ["terminal", "read", session, "--after", cursor] => {
            json!({"op":"terminalread","session":session,"after":cursor.parse::<u64>().map_err(|_|"invalid_cursor")?})
        }
        ["terminal", "send", session, "--stdin"]
        | ["terminal", "send", session, "--execute", "--stdin"] => {
            let mut line = text_input("-", 4096, "invalid_input")?;
            if line.ends_with('\n') {
                line.pop();
                if line.ends_with('\r') {
                    line.pop();
                }
            }
            let kind = if args.len() == 5 { "execute" } else { "line" };
            json!({"op":"terminalsend","session":session,"input":{(kind):line}})
        }
        ["terminal", "execute", session] => json!({"op":"terminalexecutedraft","session":session}),
        ["terminal", "key", session, key] => {
            json!({"op":"terminalsend","session":session,"input":{"key":key}})
        }
        ["exec", host, "--service", id, "--action", action] => {
            json!({"op":"servicerun","id":id,"host":host,"action":action})
        }
        ["exec", "local", "--cwd", cwd, "--", argv @ ..] if !argv.is_empty() => {
            json!({"op":"localexec","cwd":cwd,"argv":argv})
        }
        ["exec", host, "--", argv @ ..] if !argv.is_empty() => {
            json!({"op":"exec","host":host,"argv":argv})
        }
        ["exec", host, "--login", login, "--", argv @ ..]
            if *host != "local" && valid_login(login) && !argv.is_empty() =>
        {
            json!({"op":"execas","host":host,"login":login,"argv":argv})
        }
        ["file", kind @ ("read" | "list"), host, path] => {
            json!({"op":"file","kind":kind,"host":host,"path":path})
        }
        ["file", "delete", "local", paths @ ..] if !paths.is_empty() => {
            json!({"op":"localdelete","paths":paths})
        }
        ["file", "mkdir", host, path] => json!({"op":"filemutation","host":host,"path":path}),
        ["file", "rename", host, path, name] => {
            json!({"op":"filemutation","host":host,"path":path,"rename_to":name})
        }
        ["transfer", action @ ("pause" | "resume"), id] => {
            json!({"op":"transfercontrol","action":action,"id":id})
        }
        ["file", kind @ ("read" | "list"), host, path, "--offset", offset] => {
            json!({"op":"file","kind":kind,"host":host,"path":path,"offset":offset.parse::<u64>().map_err(|_|"invalid_offset")?})
        }
        ["operation", "list"] => json!({"op":"operationlist"}),
        ["forward", "status", id] => json!({"op":"forwardstatus","id":id}),
        ["forward", "start", id] => json!({"op":"forwardstart","id":id}),
        ["forward", "stop", id] => json!({"op":"forwardstop","id":id}),
        ["forward", "open", id, "--vnc"] => json!({"op":"openservice","forward":id,"vnc":true}),
        ["forward", "open", id] => json!({"op":"openservice","forward":id}),
        ["forward", "open-browser", id, "--browser", browser] => {
            json!({"op":"openservice","forward":id,"browser":browser})
        }
        ["service", "open", id, "--start-forward"] => json!({"op":"serviceopenforward","id":id}),
        ["service", "open", id, "--via", forward, "--start-forward"]
        | ["service", "open", id, "--start-forward", "--via", forward] => {
            json!({"op":"serviceopenforward","id":id,"forward":forward})
        }
        ["service", "open", id] => json!({"op":"openservice","service":id}),
        ["service", "open", id, "--host", host] => {
            json!({"op":"serviceopendirect","id":id,"host":host})
        }
        ["service", "connect", id, "--via", forward] => {
            json!({"op":"serviceconnect","id":id,"forward":forward})
        }
        ["service", "open", id, "--via", forward] => {
            json!({"op":"openservice","service":id,"forward":forward})
        }
        ["service", "open", id, "--browser", browser] => {
            json!({"op":"openservice","service":id,"browser":browser})
        }
        ["service", "open", id, "--via", forward, "--browser", browser]
        | ["service", "open", id, "--browser", browser, "--via", forward] => {
            json!({"op":"openservice","service":id,"forward":forward,"browser":browser})
        }
        ["service", "run", id, "--host", host, "--action", action]
        | ["service", "run", id, "--action", action, "--host", host] => {
            json!({"op":"servicerun","id":id,"host":host,"action":action})
        }
        ["config", "apply", "--plan", id] => json!({"op":"apply","id":id}),
        ["operation", "status", id] => json!({"op":"wait","id":id}),
        ["operation", op @ ("wait" | "cancel"), id] => json!({"op":op,"id":id}),
        _ => return Err("invalid_arguments".into()),
    })
}

#[cfg(target_os = "macos")]
fn desktop_launcher(cli: &Path) -> Option<Command> {
    let bundle = cli.parent()?.parent()?.parent()?;
    if bundle.extension()? != "app"
        || !bundle.join("Contents/Info.plist").is_file()
        || !cli.with_file_name("oria-tunnel").is_file()
    {
        return None;
    }
    // LaunchServices supplies the GUI application's identity and session context.
    let mut command = Command::new("/usr/bin/open");
    command.args(["-g", "-a"]).arg(bundle);
    #[cfg(debug_assertions)]
    for name in ["ORIASSH_TEST_DATA_DIR", "ORIASSH_TEST_SSH_CONFIG"] {
        if let Some(value) = std::env::var_os(name) {
            let mut assignment = std::ffi::OsString::from(name);
            assignment.push("=");
            assignment.push(value);
            command.arg("--env").arg(assignment);
        }
    }
    command.args(["--args", "--background"]);
    Some(command)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn desktop_launcher(cli: &Path) -> Option<Command> {
    let sibling = cli.with_file_name("oria-ssh");
    if !sibling.is_file() {
        return None;
    }
    let mut command = Command::new(sibling);
    command.arg("--background");
    Some(command)
}

#[cfg(not(windows))]
fn start_desktop(cli: &Path) -> std::io::Result<Option<Child>> {
    desktop_launcher(cli)
        .map(|mut launcher| {
            launcher
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
        })
        .transpose()
}

#[cfg(windows)]
use windows_launcher::start_desktop;

async fn call_desktop(profile: &str, body: &Value) -> std::io::Result<Value> {
    use oria_ssh_lib::agent_transport::client;
    let first_error = match client(profile, body.clone()).await {
        Err(e) if e.to_string() == "desktop_unavailable" => e,
        other => return other,
    };
    let cli = std::env::current_exe()?.canonicalize()?;
    let Some(mut child) = start_desktop(&cli)? else {
        return Err(first_error);
    };
    for _ in 0..40 {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        match client(profile, body.clone()).await {
            Err(e) if e.to_string() == "desktop_unavailable" => {
                // LaunchServices can finish before the app starts listening.
                if child.try_wait()?.is_some_and(|status| !status.success()) {
                    break;
                }
            }
            other => return other,
        }
    }
    Err(first_error)
}

fn pending(reply: &Value) -> bool {
    matches!(
        reply["status"].as_str(),
        Some(
            "waiting"
                | "starting"
                | "connecting"
                | "running"
                | "waiting_for_input"
                | "waiting_for_access"
                | "waiting_for_pairing"
                | "waiting_for_approval"
                | "waiting_for_auth"
                | "waiting_for_trust"
                | "waiting_for_transfer"
        )
    )
}

// Poll only read-only status requests. Never repeat a submitted action.
async fn poll_result(
    profile: &str,
    query: &Value,
    last: &mut Value,
    report: bool,
) -> std::io::Result<()> {
    let mut previous = Value::Null;
    let mut delay_ms = 0;
    while pending(last) {
        if report && last["status"] != previous {
            let mut progress = json!({"status":last["status"]});
            if query["op"] == "task" {
                progress["taskId"] = query["id"].clone();
                progress["id"] = query["request"]["op"].clone();
            } else {
                progress["operationId"] = query["id"].clone();
            }
            if last["status"]
                .as_str()
                .is_some_and(|s| s.starts_with("waiting_for_"))
            {
                progress["hint"] = if last["status"] == "waiting_for_input" {
                    json!("Type directly in the OriaSSH terminal. This command resumes after submission.")
                } else {
                    json!("Review the request in OriaSSH. Keep this CLI session running; it resumes after your decision.")
                };
            }
            if last["status"] == "waiting_for_pairing" {
                progress["code"] = last["code"].clone();
            }
            eprintln!("{progress}");
            previous = last["status"].clone();
        }
        if delay_ms != 0 {
            tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
        }
        delay_ms = if delay_ms == 0 {
            15
        } else {
            (delay_ms * 2).min(350)
        };
        match oria_ssh_lib::agent_transport::client(profile, query.clone()).await {
            Ok(receipt) => *last = receipt,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

async fn follow(profile: &str, body: &Value, mut receipt: Value) -> std::io::Result<Value> {
    if !pending(&receipt) {
        return Ok(receipt);
    }
    let query = if let Some(id) = receipt["operationId"].as_str() {
        json!({"op":"wait","id":id})
    } else if body["op"] == "task" && receipt["id"].is_string() {
        json!({"op":"task","id":body["id"],"request":{"action":"status","op":receipt["id"]}})
    } else {
        return Ok(receipt);
    };
    let avatar = receipt.get("avatarSuggestion").cloned();
    poll_result(profile, &query, &mut receipt, true).await?;
    if matches!(body["op"].as_str(), Some("hostlogins" | "forwardstatus"))
        && receipt["status"] == "completed"
    {
        let mut choices = receipt["result"].take();
        choices["status"] = json!("ok");
        choices["operationId"] = receipt["operationId"].take();
        receipt = choices;
    }
    if let Some(suggestion) = avatar {
        receipt["avatarSuggestion"] = suggestion;
    }
    Ok(receipt)
}

fn permission_hint(body: &Value, receipt: &Value) -> Option<&'static str> {
    let op = body["op"].as_str()?;
    let code = receipt["code"]
        .as_str()
        .or_else(|| receipt["result"]["code"].as_str());
    let local = body["host"] == "local" || matches!(op, "localexec" | "localdelete");
    if code == Some("forward_service_required") {
        return Some("A new local (L) forward belongs to a service on this host. Supply forward.serviceId in the config draft, or create the service and its forward in the same draft.");
    }
    if receipt["status"] == "denied" {
        return Some("The request was declined in OriaSSH. Report that decision to the user.");
    }
    if matches!(
        code,
        Some("account_not_allowed" | "transit_account_not_allowed")
    ) {
        return Some("In OriaSSH Settings > Agent access, check the permitted SSH accounts for the target host and any jump hosts.");
    }
    if code == Some("desktop_settings_required") {
        return Some("Use --login LOGIN_ID for a single operation, or choose the Agent's default account in Settings > Agent access > Advanced > SSH operations.");
    }
    if code == Some("invalid_arguments")
        && (op == "serviceopenforward"
            || (op == "openservice" && body["vnc"] == true)
            || (body["login"].is_string()
                && matches!(
                    op,
                    "servicerun"
                        | "serviceconnect"
                        | "serviceopendirect"
                        | "terminallast"
                        | "forwardstart"
                )))
    {
        return Some("The desktop rejected an option supported by this CLI. An older OriaSSH desktop may lack this feature. Check that the running desktop and registered CLI come from the same updated build.");
    }
    if code == Some("directory_required") && local {
        return Some("In OriaSSH Settings > Agent access > Authorized project folders, authorize the local path for this Agent.");
    }
    if code == Some("managed_route_changed") {
        return Some("The SSH route for this fully managed account changed. Review the account in Settings > Agent access and confirm the new route before using it.");
    }
    if code == Some("service_account_mismatch") {
        return Some("This service has a fixed SSH account. Check loginByHost in service list and confirm the intended account before proceeding.");
    }
    if code == Some("account_selection_required") {
        return Some(match op {
            "forwardstart" => "Use host logins HOST to list accounts, then forward start ID --login LOGIN_ID.",
            "serviceopenforward" => "Use host logins HOST to identify the requested account. Add --login LOGIN_ID to the same service open command, keeping --start-forward and the selected --via route.",
            "serviceopendirect" => "Use host logins HOST to identify the requested account, then service open ID --host HOST --login LOGIN_ID.",
            "relay" | "relayas" => "Use host logins HOST on each endpoint, then transfer between with --source-login LOGIN_ID and --target-login LOGIN_ID.",
            _ => "Use host logins HOST to list accounts. Pass --login LOGIN_ID on commands that support it, or choose this Agent's default account in Settings > Agent access > Advanced > SSH operations.",
        });
    }
    if code != Some("denied") {
        return None;
    }
    match op {
        "exec" | "localexec" if local => Some("Use capabilities local to check this Agent's command rules in OriaSSH Settings > Agent access > Advanced > This computer."),
        "exec" | "execas" => Some("Check the host, SSH account and direct command rules with capabilities HOST [--login LOGIN_ID]. To change the policy, use Settings > Agent access."),
        "terminalopen" if local => Some("Use capabilities local to check permission to open a terminal in OriaSSH Settings > Agent access > Advanced > This computer."),
        "terminalopen" | "terminalopenas" => Some("Check this account's terminal permissions in OriaSSH Settings > Agent access > Advanced > SSH operations."),
        "terminalattach" | "terminalsend" | "terminalexecutedraft" | "terminalread" | "terminalhistory" | "terminalclose" | "terminalrequestinput" => Some("Check the terminal's permissions for this Agent in OriaSSH Settings > Agent access. For a local pane, select This computer. For an SSH pane, check SSH operations for the pane's account. Run terminal sessions to find available panes."),
        "hostlogins" => Some("Check the workspace host ID and this Agent's SSH host access."),
        "hostuselogin" => Some("Check the workspace host ID, SSH host access and Host configuration permission in Agent access."),
        "openservice" | "serviceopenforward" | "serviceopendirect" | "forwardstart" => Some("The requested resource or permission is unavailable to this Agent. To review, check the saved IDs in config list and the host and account rules in Settings > Agent access."),
        "localdelete" | "file" | "write" | "filemutation" if local => Some("Use capabilities local to check this Agent's file permissions in OriaSSH Settings > Agent access > Advanced > This computer. Check the target path under Authorized project folders."),
        "file" | "fileas" | "write" | "writeas" | "filemutation" | "filemutationas" => Some("Check SSH operations and Authorized project folders for the host and account in OriaSSH Settings > Agent access."),
        _ => None,
    }
}

fn service_hint(body: &Value, reply: &Value) -> Option<&'static str> {
    if !matches!(
        body["op"].as_str(),
        Some("openservice" | "serviceopenforward" | "serviceopendirect" | "forwardstatus")
    ) {
        return None;
    }
    let code = reply["code"]
        .as_str()
        .or_else(|| reply["result"]["code"].as_str());
    match code {
        Some("service_protocol_required") if matches!(body["op"].as_str(), Some("serviceopenforward" | "serviceopendirect")) || body["service"].is_string() => Some("Check openProtocolByHost in service list. Set service.directProtocol in the service settings to choose how to open this endpoint."),
        Some("service_protocol_required") => Some("Check forward status FORWARD_ID and set forward.serviceProtocol for a known HTTP, HTTPS or VNC endpoint. For a known VNC forward, forward open FORWARD_ID --vnc opens OriaSSH’s built-in viewer."),
        Some("open_service_failed") => Some("Review the service protocol in OriaSSH. Web services need a browser and database or cache URLs need a registered client for that protocol."),
        Some("service_forward_required") => Some("Check startForwardIds for the selected host's service card in config list. Use --host HOST_ID when the saved direct endpoint is intended."),
        Some("forward_account_mismatch") => Some("The listening forward uses another SSH account. Select a matching forward or verify the active account before opening it."),
        Some("vnc_protocol_mismatch") => Some("The selected forward or service uses a different protocol. Check service list and forward list for the intended VNC endpoint."),
        Some("forward_not_listening") if body["service"].is_string() && body["browser"].is_null() => Some("For a saved loopback L forward, add --start-forward to the same service open command. Check startForwardIds in config list and retain the selected --via route."),
        Some("forward_not_listening") => Some("Run forward status FORWARD_ID and check openServiceButton. Start the forward and wait for it to listen."),
        Some("scope_changed") => Some("The saved connection or SSH route changed. Verify the service, host, account and route in OriaSSH. For a forwarded service, check forward status FORWARD_ID."),
        Some("remote_loopback") => Some("This R forward listens on the SSH server's loopback and cannot be opened from this computer."),
        Some("proxy_web_only") => Some("A proxy browser opens HTTP or HTTPS services. Use service open ID --host HOST or a matching fixed forward for VNC and database clients."),
        Some("proxy_browser_required") if body["service"].is_string() => Some("For a linked web service, keep the service and --via route and add --browser edge|chrome|firefox to service open."),
        Some("proxy_browser_required") => Some("D forwards use forward open-browser FORWARD_ID --browser edge|chrome|firefox."),
        Some("dynamic_forward_required") => Some("A proxy browser requires a SOCKS5 (D) forward. Check the intended host and forward kind in config list."),
        Some("ambiguous_forward") if body["op"] == "serviceopenforward" => Some("The selected service card has several eligible forwards. In config list, match this card's startForwardIds to forwards[].id. Use service open ID --start-forward --via FORWARD_ID for the intended route and keep any --login selection."),
        Some("ambiguous_forward") => Some("Check forwardIds on the selected card in service list. Add --via FORWARD_ID for the intended listener to the same command, keeping any selected --browser."),
        _ => None,
    }
}

async fn request(
    profile: &str,
    name: &str,
    body: &Value,
    auto_wait: bool,
) -> std::io::Result<Value> {
    use oria_ssh_lib::agent_transport::client;
    let mut reply = call_desktop(profile, body).await?;
    let mut avatar_suggestion = None;
    if reply["code"] == "not_paired" {
        let mut access = client(profile, json!({"op":"access","name":name})).await?;
        if body["op"] == "icon" {
            access
                .as_object_mut()
                .and_then(|o| o.remove("avatarSuggestion"));
        }
        if auto_wait {
            access = follow(profile, body, access).await?;
        }
        if access["status"] != "paired" {
            return Ok(access);
        }
        avatar_suggestion = access.get("avatarSuggestion").cloned();
        // The original command was rejected before dispatch because access was missing.
        reply = client(profile, body.clone()).await?;
    }
    if auto_wait {
        reply = follow(profile, body, reply).await?;
    }
    if reply["hint"].is_null() {
        if let Some(hint) = permission_hint(body, &reply).or_else(|| service_hint(body, &reply)) {
            reply["hint"] = json!(hint);
        }
    }
    if let Some(suggestion) = avatar_suggestion {
        reply["avatarSuggestion"] = suggestion;
    }
    Ok(reply)
}

async fn terminal_history(
    profile: &str,
    name: &str,
    args: &Value,
    auto_wait: bool,
) -> std::io::Result<Value> {
    let tab = if args["session"].is_null() {
        request(profile, name, &json!({"op":"terminalpanes"}), auto_wait).await?
    } else {
        json!({"sessions":[args["session"]]})
    };
    let Some(sessions) = tab["sessions"].as_array() else {
        return Ok(tab);
    };
    let mut panes = Vec::new();
    let mut status = "ok";
    for id in sessions {
        let page = json!({"op":"terminalhistory","session":id,"tab":tab["tab"],"after":args["after"],"limit":args["limit"],"query":args["query"],"list_only":args["list_only"],"record":args["record"]});
        let mut receipt = request(profile, name, &page, auto_wait).await?;
        if receipt["status"] == "completed" {
            panes.push(receipt["result"].take());
        } else {
            if pending(&receipt) {
                if status != "error" {
                    status = "waiting";
                }
            } else {
                status = "error";
            }
            receipt["sessionId"] = id.clone();
            panes.push(receipt);
        }
    }
    Ok(json!({"status":status,"panes":panes}))
}

async fn wait_for_result(profile: &str, body: &Value, seconds: u32) -> std::io::Result<Value> {
    use tokio::time::{timeout_at, Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(seconds.into());
    let mut last = if body["op"] == "task" {
        json!({"status":"waiting","taskId":body["id"],"id":body["request"]["op"]})
    } else {
        json!({"status":"waiting","operationId":body["id"]})
    };
    let poll = async {
        match call_desktop(profile, body).await {
            Ok(receipt) => last = receipt,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(e),
        }
        poll_result(profile, body, &mut last, false).await
    };
    match timeout_at(deadline, poll).await {
        Ok(result) => result?,
        Err(_) => {
            last["waitTimedOut"] = json!(true);
            if body["op"] == "task" {
                last["taskId"] = body["id"].clone();
            }
        }
    }
    Ok(last)
}

#[derive(Default)]
struct InvocationArgs {
    command: Vec<String>,
    exec_tail: Vec<String>,
    profile: Option<String>,
    name: Option<String>,
    as_json: bool,
    help: bool,
    no_wait: bool,
}

fn invocation_args(mut args: impl Iterator<Item = String>) -> Result<InvocationArgs, &'static str> {
    let mut invocation = InvocationArgs::default();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--" => {
                invocation.exec_tail.push(arg);
                invocation.exec_tail.extend(args);
                break;
            }
            "--json" => invocation.as_json = true,
            "--help" | "-h" => invocation.help = true,
            "--profile" => invocation.profile = Some(args.next().ok_or("missing_profile_name")?),
            "--agent" => invocation.name = Some(args.next().ok_or("missing_agent_name")?),
            "--no-wait" if invocation.command.is_empty() => invocation.no_wait = true,
            // Consume a command option's value before looking for global flags. Values
            // such as a history query or a path can have the same spelling as a flag.
            "--action" | "--actions" | "--after" | "--artifact" | "--browser" | "--cwd"
            | "--executable" | "--file" | "--filter" | "--finish" | "--host" | "--limit"
            | "--login" | "--minutes" | "--name" | "--offset" | "--overwrite" | "--plan"
            | "--port" | "--query" | "--record" | "--resource" | "--root" | "--service"
            | "--session" | "--source-login" | "--target-login" | "--timeout" | "--tool"
            | "--version" | "--via"
                if !invocation.command.is_empty() =>
            {
                invocation.command.push(arg);
                invocation.command.extend(args.next());
            }
            _ => invocation.command.push(arg),
        }
    }
    Ok(invocation)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let InvocationArgs {
        command: mut args,
        exec_tail: tail,
        profile,
        name,
        as_json,
        help: help_requested,
        no_wait,
    } = match invocation_args(std::env::args().skip(1)) {
        Ok(invocation) => invocation,
        Err(code) => {
            println!("{}", json!({"status":"error","code":code}));
            return ExitCode::FAILURE;
        }
    };
    let mut profile = profile
        .or_else(|| std::env::var("ORIASSH_AGENT_PROFILE").ok())
        .unwrap_or_else(|| "default".into());
    let name = name.or_else(|| std::env::var("ORIASSH_AGENT_NAME").ok());
    if let Some(value) = &name {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(serde_json::to_vec(&(&profile, value)).unwrap());
        profile = format!("named-{}", data_encoding::HEXLOWER.encode(&digest[..24]));
    }
    let verb = if help_requested {
        "help".into()
    } else {
        oria_ssh_lib::agent_cli_commands::verb(&args)
    };
    let offline = matches!(
        verb.as_str(),
        "help"
            | "version"
            | "cli"
            | "config icons"
            | "host icons"
            | "theme template"
            | "theme tokens"
    ) || verb.starts_with("service template");
    let resource = oria_ssh_lib::agent_cli_commands::resource_slot(&verb)
        .and_then(|(_, slot)| args.get(slot))
        .map(|id| oria_ssh_lib::agent_cli_commands::resource_hash(id));
    let activity = oria_ssh_lib::agent_transport::observe(&profile, &verb, resource, offline).await;
    let mut disposition = None;
    let exit = async {
        // Help is local, including when a terminal inherited a stale Agent identity.
        if verb == "help" {
            if args.first().is_some_and(|a| a == "help") {
                args.remove(0);
            } else if args.len() == 2 && args[1] == "help"
                && TOPICS.iter().any(|(topic, _, _)| *topic == args[0])
            {
                args.pop();
            }
            return help(&args, as_json);
        }
        if args == ["--version"] || args == ["-V"] {
            let version = env!("CARGO_PKG_VERSION");
            if as_json {
                println!("{}", json!({"name":"oriassh","version":version}));
            } else {
                println!("oriassh {version}");
            }
            return ExitCode::SUCCESS;
        }
        if args == ["theme", "template"] && tail.is_empty() {
            print!("{}", theme::TEMPLATE);
            return ExitCode::SUCCESS;
        }
        if args.starts_with(&["theme".into(), "tokens".into()]) && tail.is_empty() {
            let result = match &args[2..] {
                [] => theme::tokens(None),
                [key] => theme::tokens(Some(key)),
                _ => Err("invalid_arguments".into()),
            };
            return match result {
                Ok(value) => {
                    println!("{value}");
                    ExitCode::SUCCESS
                }
                Err(code) => {
                    println!("{}", json!({"status":"error","code":code}));
                    ExitCode::FAILURE
                }
            };
        }
        if args.starts_with(&["service".into(), "template".into()]) && tail.is_empty() {
            return match template_command(&args[2..]) {
                Ok(value) => {
                    #[cfg(windows)]
                    let value = {
                        use std::io::IsTerminal;
                        if args.get(2).is_some_and(|action| action == "draft")
                            && !std::io::stdout().is_terminal()
                        {
                            template_json(&value)
                        } else {
                            value.to_string()
                        }
                    };
                    println!("{value}");
                    ExitCode::SUCCESS
                }
                Err(code) => {
                    eprintln!(
                        "{}",
                        json!({"status":"error","code":code,"hint":"Run oriassh help service template."})
                    );
                    ExitCode::FAILURE
                }
            };
        }
        if let Some(value) = &name {
            if value.trim().is_empty()
                || value.len() > 128
                || value.chars().any(|c| {
                    c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                })
            {
                println!(r#"{{"status":"error","code":"invalid_agent_name"}}"#);
                return ExitCode::FAILURE;
            }
        }
        let name = name.unwrap_or_else(|| {
            if profile == "default" {
                "Local CLI".into()
            } else {
                profile.clone()
            }
        });
        args.extend(tail);
        if args == ["config", "icons"] || args == ["host", "icons"] {
            let catalog: Value = serde_json::from_str(include_str!(
                "../../../src/features/tunnels/connection-icon-catalog.json"
            ))
            .expect("embedded icon catalog");
            println!("{}", json!({"status":"ok","items":catalog["icons"]}));
            return ExitCode::SUCCESS;
        }
        let wait = matches!(args.first().map(String::as_str), Some("task" | "operation"))
            && args.get(1).is_some_and(|a| a == "wait");
        let operation_query = args.first().is_some_and(|a| a == "operation")
            && args
                .get(1)
                .is_some_and(|a| matches!(a.as_str(), "wait" | "status"));
        let raw = operation_query && args.iter().skip(3).any(|a| a == "--raw");
        if raw {
            let pos = args.iter().skip(3).position(|a| a == "--raw").unwrap() + 3;
            args.remove(pos);
        }
        let mut seconds = 60;
        if wait {
            let positional = if operation_query { 3 } else { 4 };
            if let Some(i) = args
                .iter()
                .skip(positional)
                .position(|a| a == "--timeout")
                .map(|i| i + positional)
            {
                let Some(n) = args
                    .get(i + 1)
                    .and_then(|v| v.parse::<u32>().ok())
                    .filter(|n| *n > 0)
                else {
                    let error = json!({"status":"error","code":"invalid_timeout","hint":"Use a positive number of seconds."});
                    if raw {
                        eprintln!("{error}");
                    } else {
                        println!("{error}");
                    }
                    return ExitCode::FAILURE;
                };
                seconds = n;
                args.drain(i..i + 2);
            }
        }
        let mut result = match command(&args) {
            Ok(body) if body["op"] == "history" => terminal_history(&profile,&name,&body,!no_wait).await.map_err(|e|e.to_string()),
            Ok(body) if wait => wait_for_result(&profile,&body,seconds).await.map_err(|e|e.to_string()),
            Ok(body) => {
                let task_status = body["op"] == "task" && body["request"]["action"] == "status";
                let auto_wait = !no_wait && !operation_query && !task_status && body["op"] != "cancel";
                request(&profile, &name, &body, auto_wait).await.map_err(|e| e.to_string())
            }
            Err(e) => Err(e),
        }
        .unwrap_or_else(|code| match code.as_str() {
            "invalid_arguments" => {
                let topic = command_prefix(&args).join(" ");
                let usage = format!("oriassh help {topic}");
                json!({"status":"error","code":code,"hint":format!("Run {} for usage.", usage.trim_end())})
            }
            "desktop_unavailable" => json!({"status":"error","code":code,"hint":"Open OriaSSH and check local CLI access under Settings."}),
            "desktop_access_denied" => json!({"status":"error","code":code,"hint":"The current process cannot access OriaSSH's local IPC endpoint."}),
            _ => json!({"status":"error","code":code}),
        });
        if args.first().is_some_and(|group| group == "terminal")
            && args.get(1).is_some_and(|action| action == "read")
            && result["status"] == "completed"
        {
            result = result["result"].take();
        }
        if result["code"] == "service_disabled" {
            result["hint"] = json!(
                "Open the service card in OriaSSH and choose Review and enable to review its commands."
            );
        }
        if result["code"] == "desktop_input_active" {
            result["hint"] = json!("The user is typing in the same terminal. Keep reading this session and wait for inputOwner to return to agent before submitting new input.");
        }
        if raw && result["status"] == "completed" {
            if result["result"]["encoding"] != "base64" {
                eprintln!("not_a_file_chunk");
                return ExitCode::FAILURE;
            }
            let Some(bytes) = result["result"]["data"]
                .as_str()
                .and_then(|s| data_encoding::BASE64.decode(s.as_bytes()).ok())
            else {
                return ExitCode::FAILURE;
            };
            if std::io::Write::write_all(&mut std::io::stdout().lock(), &bytes).is_err() {
                return ExitCode::FAILURE;
            }
        } else if raw {
            eprintln!("{result}");
        } else {
            println!("{result}");
        }
        disposition = Some(oria_ssh_lib::agent_transport::InvocationResult::from_receipt(&result));
        match result["status"].as_str() {
            Some("unknown" | "error" | "denied" | "expired" | "cancelled") => ExitCode::FAILURE,
            Some(
                "waiting"
                | "starting"
                | "running"
                | "connecting"
                | "waiting_for_transfer"
                | "waiting_for_trust"
                | "waiting_for_auth"
                | "waiting_for_access"
                | "waiting_for_pairing"
                | "waiting_for_input"
                | "waiting_for_approval",
            ) => ExitCode::from(2),
            _ => ExitCode::SUCCESS,
        }
    }.await;
    use oria_ssh_lib::agent_transport::{finish_observation, InvocationResult};
    finish_observation(
        activity,
        disposition.unwrap_or(if exit == ExitCode::SUCCESS {
            InvocationResult::Completed
        } else {
            InvocationResult::Failed
        }),
    )
    .await;
    exit
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Value, String> {
        let args: Vec<_> = args.iter().map(|value| (*value).to_owned()).collect();
        command(&args)
    }

    #[test]
    fn project_command_preserves_the_program_and_its_arguments() {
        assert_eq!(
            parse(&[
                "task",
                "exec",
                "project-id",
                "--",
                "custom-tool",
                "--help",
                "a b"
            ])
            .unwrap(),
            json!({"op":"task","id":"project-id","request":{"action":"exec","argv":["custom-tool","--help","a b"]}})
        );
    }

    #[test]
    fn global_flags_do_not_consume_command_option_values() {
        for query in [
            "--json",
            "--help",
            "-h",
            "--profile",
            "--agent",
            "--no-wait",
            "--version",
            "--",
        ] {
            let invocation = invocation_args(
                ["terminal", "history", "--query", query]
                    .map(str::to_owned)
                    .into_iter(),
            )
            .unwrap();
            assert!(!invocation.help && !invocation.as_json);
            assert!(invocation.profile.is_none() && invocation.name.is_none());
            assert!(invocation.exec_tail.is_empty());
            assert_eq!(command(&invocation.command).unwrap()["query"], query);
        }
        let invocation = invocation_args(
            [
                "--agent",
                "fixture",
                "--no-wait",
                "terminal",
                "history",
                "--query",
                "--json",
                "--json",
            ]
            .map(str::to_owned)
            .into_iter(),
        )
        .unwrap();
        assert_eq!(invocation.name.as_deref(), Some("fixture"));
        assert!(invocation.no_wait && invocation.as_json);
        assert_eq!(command(&invocation.command).unwrap()["query"], "--json");

        let invocation = invocation_args(
            [
                "exec",
                "local",
                "--",
                "/bin/echo",
                "--help",
                "--agent",
                "--json",
            ]
            .map(str::to_owned)
            .into_iter(),
        )
        .unwrap();
        assert!(!invocation.help && !invocation.as_json);
        assert!(invocation.name.is_none());
        assert_eq!(
            invocation.exec_tail,
            ["--", "/bin/echo", "--help", "--agent", "--json"]
        );
    }

    #[test]
    fn permissions_hints_identify_the_target_scope() {
        let denied = json!({"status":"error","code":"denied"});
        for args in [
            vec!["exec", "local", "--", "/bin/pwd"],
            vec!["exec", "local", "--cwd", "/fixture", "--", "/bin/pwd"],
            vec!["file", "read", "local", "/fixture/file"],
            vec!["file", "delete", "local", "/fixture/file"],
            vec!["terminal", "open", "local"],
        ] {
            let hint = permission_hint(&parse(&args).unwrap(), &denied).unwrap();
            assert!(hint.contains("This computer"), "{args:?}: {hint}");
            assert!(!hint.contains("SSH operations"), "{args:?}: {hint}");
        }
        let local_read = parse(&["file", "read", "local", "/fixture/file"]).unwrap();
        assert!(
            permission_hint(&local_read, &json!({"code":"directory_required"}))
                .unwrap()
                .contains("Authorized project folders")
        );
        let remote_read = parse(&["file", "read", "fixture", "/fixture/file"]).unwrap();
        assert!(permission_hint(&remote_read, &denied)
            .unwrap()
            .contains("SSH operations"));
    }

    #[test]
    fn service_open_hints_keep_the_route_and_account_and_distinguish_version_errors() {
        let start = parse(&["service", "open", "s", "--start-forward", "--login", "a"]).unwrap();
        let direct = parse(&["service", "open", "s", "--host", "h"]).unwrap();
        let proxy = parse(&["service", "open", "s", "--browser", "firefox"]).unwrap();
        let ambiguous = json!({"result":{"code":"ambiguous_forward"}});
        let hint = service_hint(&start, &ambiguous).unwrap();
        for field in [
            "startForwardIds",
            "forwards[].id",
            "--start-forward",
            "--via",
            "--login",
        ] {
            assert!(hint.contains(field));
        }
        assert!(service_hint(&proxy, &ambiguous)
            .unwrap()
            .contains("--browser"));
        let listener = parse(&["service", "open", "s", "--via", "f"]).unwrap();
        let stopped = service_hint(&listener, &json!({"code":"forward_not_listening"})).unwrap();
        assert!(stopped.contains("--start-forward") && stopped.contains("--via"));
        let socks = service_hint(&listener, &json!({"code":"proxy_browser_required"})).unwrap();
        assert!(socks.contains("service open") && socks.contains("--browser"));
        let selection = json!({"code":"account_selection_required"});
        assert!(permission_hint(&direct, &selection)
            .unwrap()
            .contains("--host HOST --login"));
        assert!(permission_hint(&start, &selection)
            .unwrap()
            .contains("--start-forward"));
        let invalid = json!({"code":"invalid_arguments"});
        let vnc = parse(&["forward", "open", "f", "--vnc"]).unwrap();
        for body in [&start, &vnc] {
            assert!(permission_hint(body, &invalid)
                .unwrap()
                .contains("older OriaSSH"));
            let denied = permission_hint(body, &json!({"code":"denied"})).unwrap();
            assert!(!denied.contains("--host") && !denied.contains("older OriaSSH"));
        }
        assert!(permission_hint(&direct, &invalid).is_none());
    }

    #[test]
    fn service_open_can_request_a_saved_forward_without_starting_the_service() {
        for args in [
            vec![
                "service",
                "open",
                "s",
                "--via",
                "f",
                "--start-forward",
                "--login",
                "acct",
            ],
            vec![
                "service",
                "open",
                "s",
                "--login",
                "acct",
                "--via",
                "f",
                "--start-forward",
            ],
            vec![
                "service",
                "open",
                "s",
                "--via",
                "f",
                "--login",
                "acct",
                "--start-forward",
            ],
            vec![
                "service",
                "open",
                "s",
                "--start-forward",
                "--via",
                "f",
                "--login",
                "acct",
            ],
        ] {
            assert_eq!(
                parse(&args).unwrap(),
                json!({"op":"serviceopenforward","id":"s","forward":"f","login":"acct"})
            );
        }
        assert_eq!(
            parse(&["service", "open", "s", "--start-forward"]).unwrap(),
            json!({"op":"serviceopenforward","id":"s"})
        );
        assert!(parse(&[
            "service",
            "open",
            "s",
            "--start-forward",
            "--browser",
            "chrome"
        ])
        .is_err());
        assert!(parse(&["service", "open", "s", "--host", "h", "--start-forward"]).is_err());
        assert!(parse(&[
            "service",
            "open",
            "s",
            "--login",
            "a",
            "--start-forward",
            "--login",
            "b"
        ])
        .is_err());
    }

    #[test]
    fn forward_open_accepts_an_explicit_vnc_viewer() {
        assert_eq!(
            parse(&["forward", "open", "f", "--vnc"]).unwrap(),
            json!({"op":"openservice","forward":"f","vnc":true})
        );
        assert!(parse(&["forward", "open", "f", "--vnc", "--browser", "edge"]).is_err());
        assert!(parse(&["service", "open", "s", "--via", "f", "--vnc"]).is_err());
    }

    #[test]
    fn forward_start_accepts_one_optional_login() {
        assert_eq!(
            parse(&["forward", "start", "vnc"]).unwrap(),
            json!({"op":"forwardstart","id":"vnc"})
        );
        let selected = parse(&["forward", "start", "vnc", "--login", "operator"]).unwrap();
        assert_eq!(
            selected,
            json!({"op":"forwardstart","id":"vnc","login":"operator"})
        );
        assert!(parse(&["forward", "start", "vnc", "--login"]).is_err());
        assert!(parse(&["forward", "start", "vnc", "--login", "--login"]).is_err());
        assert!(
            permission_hint(&selected, &json!({"code":"account_selection_required"}))
                .unwrap()
                .contains("forward start ID --login LOGIN_ID")
        );
    }

    #[test]
    fn service_and_terminal_commands_accept_an_account_only_where_it_can_be_selected() {
        for args in [
            vec!["service", "run", "s", "--host", "h", "--action", "inspect"],
            vec!["exec", "h", "--service", "s", "--action", "inspect"],
            vec!["service", "connect", "s", "--via", "f"],
            vec!["service", "open", "s", "--host", "h"],
            vec!["terminal", "last", "h"],
        ] {
            let mut expected = parse(&args).unwrap();
            expected["login"] = json!("operator");
            let mut selected = args;
            selected.extend(["--login", "operator"]);
            assert_eq!(parse(&selected).unwrap(), expected);
        }
        assert!(parse(&["service", "open", "s", "--via", "f", "--login", "operator"]).is_err());
        assert!(parse(&["terminal", "read", "session", "--login", "operator"]).is_err());
        assert_eq!(
            parse(&[
                "service", "run", "s", "--action", "--login", "--login", "acct", "--host", "h"
            ])
            .unwrap(),
            json!({"op":"servicerun","id":"s","host":"h","action":"--login","login":"acct"})
        );
    }

    #[test]
    fn capability_queries_include_only_the_requested_scope() {
        assert_eq!(
            parse(&["capabilities"]).unwrap(),
            json!({"op":"capabilities"})
        );
        assert_eq!(
            parse(&["capabilities", "dev"]).unwrap(),
            json!({"op":"capabilities","host":"dev"})
        );
        assert_eq!(
            parse(&["capabilities", "dev", "--login", "agent-dev"]).unwrap(),
            json!({"op":"capabilities","host":"dev","login":"agent-dev"})
        );
        assert!(parse(&["capabilities", "--login", "agent-dev"]).is_err());
        assert!(parse(&["capabilities", "dev", "--login"]).is_err());
    }

    #[test]
    fn local_uses_the_same_target_slot_without_ssh_login() {
        assert_eq!(parse(&["capabilities", "local"]).unwrap()["host"], "local");
        assert_eq!(
            parse(&["terminal", "open", "local"]).unwrap()["host"],
            "local"
        );
        let local = parse(&["exec", "local", "--cwd", "/fixture", "--", "/bin/pwd"]).unwrap();
        assert_eq!(
            local,
            json!({"op":"localexec","cwd":"/fixture","argv":["/bin/pwd"]})
        );
        assert_eq!(
            parse(&["file", "delete", "local", "/fixture/file"]).unwrap()["op"],
            "localdelete"
        );
        assert!(parse(&["file", "read", "local", "/fixture/file", "--login", "root"]).is_err());
        assert!(parse(&["terminal", "open", "local", "--login", "root"]).is_err());
        assert!(parse(&["exec", "local", "--login", "root", "--", "id"]).is_err());
    }

    #[test]
    fn direct_command_preserves_literal_arguments_after_the_separator() {
        assert_eq!(
            parse(&["exec", "dev", "--", "uname", "-s"]).unwrap(),
            json!({"op":"exec","host":"dev","argv":["uname","-s"]})
        );
        assert_eq!(
            parse(&[
                "exec",
                "dev",
                "--login",
                "agent-dev",
                "--",
                "fixture-once",
                "--login",
                "--json",
                "a b"
            ])
            .unwrap(),
            json!({"op":"execas","host":"dev","login":"agent-dev","argv":["fixture-once","--login","--json","a b"]})
        );
        assert!(parse(&["exec", "dev", "--login", "agent-dev", "--"]).is_err());
        assert_eq!(
            parse(&["terminal", "open", "dev", "--login", "agent-dev"]).unwrap(),
            json!({"op":"terminalopenas","host":"dev","login":"agent-dev"})
        );
    }

    #[test]
    fn theme_mutations_use_separate_desktop_actions() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("theme.json");
        std::fs::write(&source, "{}").unwrap();
        let path = source.to_str().unwrap();
        assert_eq!(
            parse(&["theme", "edit", "custom", "--file", path]).unwrap(),
            json!({"op":"theme","request":{"action":"edit","id":"custom","source":"{}"}})
        );
        assert_eq!(
            parse(&["theme", "edit", "custom", "--file", path, "--name", "New"]).unwrap(),
            json!({"op":"theme","request":{"action":"edit","id":"custom","source":"{}","name":"New"}})
        );
        assert_eq!(
            parse(&["theme", "delete", "custom"]).unwrap(),
            json!({"op":"theme","request":{"action":"delete","id":"custom"}})
        );
    }

    #[test]
    fn textual_file_inputs_accept_powershell_and_utf8_boms() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("service draft.json");
        let path = file.to_str().unwrap();
        let source = r#"{"name":"项目 🚀"}"#;
        let draft: Value = serde_json::from_str(source).unwrap();
        let utf16: Vec<_> = [0xff, 0xfe]
            .into_iter()
            .chain(source.encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        let utf8 = [&[0xef, 0xbb, 0xbf], source.as_bytes()].concat();
        for bytes in [&utf16[..], &utf8[..], source.as_bytes()] {
            std::fs::write(&file, bytes).unwrap();
            assert_eq!(
                parse(&["config", "preview", "--file", path]).unwrap()["draft"],
                draft
            );
            assert_eq!(
                parse(&["task", "open", "fixture", "--file", path]).unwrap()["spec"],
                draft
            );
            assert_eq!(
                parse(&["theme", "create", "--name", "Fixture", "--file", path]).unwrap()
                    ["request"]["source"],
                source
            );
            assert_eq!(
                parse(&["file", "write", "fixture", "/report", "--file", path]).unwrap()["data"],
                data_encoding::BASE64.encode(bytes)
            );
        }
    }

    #[test]
    fn text_input_checks_decoded_size_and_rejects_malformed_utf16() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("input");
        let path = file.to_str().unwrap();
        std::fs::write(&file, [0xff, 0xfe, b'x', 0, b'y', 0]).unwrap();
        assert_eq!(text_input(path, 2, "invalid_input").unwrap(), "xy");
        assert_eq!(
            text_input(path, 1, "invalid_input").unwrap_err(),
            "input_too_large"
        );
        for bytes in [&[0xff, 0xfe, b'x'][..], &[0xff, 0xfe, 0x00, 0xd8]] {
            std::fs::write(&file, bytes).unwrap();
            assert_eq!(
                text_input(path, 4, "invalid_input").unwrap_err(),
                "invalid_input"
            );
        }
    }

    #[test]
    fn file_task_and_relay_select_the_requested_endpoint_accounts() {
        assert_eq!(
            parse(&[
                "file",
                "read",
                "dev",
                "/reports/test.log",
                "--offset",
                "42",
                "--login",
                "read"
            ])
            .unwrap(),
            json!({"op":"fileas","kind":"read","host":"dev","path":"/reports/test.log","offset":42,"login":"read"})
        );
        assert_eq!(
            parse(&[
                "task",
                "open",
                "dev",
                "/project",
                "--name",
                "test",
                "--login",
                "workspace"
            ])
            .unwrap(),
            json!({"op":"taskopendirectoryas","host":"dev","root":"/project","options":{"name":"test"},"login":"workspace"})
        );
        assert_eq!(
            parse(&[
                "transfer",
                "between",
                "dev",
                "/project/artifact",
                "prod",
                "/stage",
                "--target-login",
                "deployer"
            ])
            .unwrap(),
            json!({"op":"relayas","source_host":"dev","target_host":"prod","source":"/project/artifact","destination":"/stage","source_login":null,"target_login":"deployer"})
        );
        assert!(parse(&[
            "transfer",
            "between",
            "dev",
            "/project/artifact",
            "prod",
            "/stage",
            "--source-login",
            "one",
            "--source-login",
            "two"
        ])
        .is_err());
    }
}
