// Help is local so an agent can discover commands before the desktop is running.
pub const TOPICS: &[(&str, &str, &str)] = &[
    ("help", "Browse commands and subcommands offline in text or JSON", "help [COMMAND [SUBCOMMAND ...]] [--json]"),
    ("icon", "Set or clear your SVG avatar", "icon set --file LOCAL_SVG|-\nicon clear"),
    ("host", "Find hosts and inspect their permitted SSH accounts", "host list\nhost request\nhost add [SSH_ALIAS]\nhost logins HOST\nhost test HOST [--login LOGIN_ID]\nhost use-login HOST LOGIN_ID\nhost icons"),
    ("capabilities", "Inspect software, local and SSH permissions for this Agent", "capabilities [HOST [--login LOGIN_ID]]"),
    ("canvas", "Arrange cards and both forwarding endpoints on the desktop canvas", "canvas list\ncanvas get HOST\ncanvas move HOST X Y\ncanvas local get\ncanvas local move X Y\ncanvas port get HOST RULE local|host\ncanvas port set HOST RULE local|host top|right|bottom|left OFFSET\ncanvas port reset HOST RULE local|host"),
    ("config", "Create, rename, style and delete host, service and forward configurations", "config icons\nconfig list\nconfig preview --file PATH|-\nconfig apply --plan PLAN_ID"),
    ("service", "List services, open a forwarded service or request a configured action", "service list\nservice template list\nservice template show TEMPLATE\nservice template draft TEMPLATE --host HOST [--service SERVICE_ID | --port PORT] [--resource UNIT] [--executable ABSOLUTE_PATH]\nservice open ID [--via FORWARD_ID] --start-forward [--login LOGIN_ID]\nservice open ID [--via FORWARD_ID] [--browser edge|chrome|firefox]\nservice open ID --host HOST [--login LOGIN_ID]\nservice connect ID --via FORWARD_ID [--login LOGIN_ID]\nservice run ID --host HOST --action ACTION [--login LOGIN_ID]"),
    ("forward", "Manage configured forwards and open their services or proxy browsers", "forward list\nforward status ID\nforward start ID [--login LOGIN_ID]\nforward open ID [--vnc]\nforward open-browser ID --browser edge|chrome|firefox\nforward stop ID"),
    ("transfer", "Upload or download a file or directory in the desktop transfer queue", "transfer upload HOST LOCAL_SOURCE REMOTE_DIRECTORY [--login LOGIN_ID]\ntransfer download HOST REMOTE_SOURCE LOCAL_DIRECTORY [--login LOGIN_ID]\ntransfer between SOURCE_HOST REMOTE_SOURCE TARGET_HOST REMOTE_DIRECTORY [--source-login LOGIN_ID] [--target-login LOGIN_ID]\ntransfer pause OPERATION_ID\ntransfer resume OPERATION_ID"),
    ("theme", "Inspect and manage desktop themes", "theme template\ntheme tokens [TOKEN_PATH]\ntheme list\ntheme show ID\ntheme create --name NAME --file THEME.json|-\ntheme edit ID --file THEME.json|- [--name NAME]\ntheme delete ID\ntheme use ID"),
    ("file", "Work with files in approved local or SSH directories", "file list HOST ABSOLUTE_PATH [--offset N] [--login LOGIN_ID]\nfile read HOST ABSOLUTE_PATH [--offset N] [--login LOGIN_ID]\nfile write HOST ABSOLUTE_PATH --file LOCAL_PATH|- [--overwrite VERSION] [--login LOGIN_ID]\nfile mkdir HOST ABSOLUTE_PATH [--login LOGIN_ID]\nfile rename HOST ABSOLUTE_PATH NEW_NAME [--login LOGIN_ID]\nfile delete local ABSOLUTE_PATH [ABSOLUTE_PATH ...]"),
    ("exec", "Execute one non-interactive local or SSH command", "exec HOST [--login LOGIN_ID] -- PROGRAM [ARG ...]\nexec local [--cwd DIRECTORY] -- PROGRAM [ARG ...]\nexec HOST --service SERVICE_ID --action ACTION [--login LOGIN_ID]"),
    ("terminal", "Discover and share local and SSH terminal panes", "terminal sessions\nterminal attach SESSION\nterminal status SESSION\nterminal open HOST [--login LOGIN_ID] (use local for this computer)\nterminal last HOST [--login LOGIN_ID]\nterminal history [--query TEXT] [--limit COUNT] [--list] [--session ID [--after CURSOR] [--record BLOCK]]\nterminal request-input SESSION [--finish enter|key]\nterminal read SESSION [--after CURSOR]\nterminal send SESSION [--execute] --stdin\nterminal execute SESSION\nterminal close SESSION\nterminal key SESSION enter|interrupt|escape|up|down|tab"),
    ("task", "Open a remote directory to edit or delete files, build and test", "task open HOST ROOT [--name NAME] [--minutes N] [--actions read,write,build,test] [--tool auto|make|cargo|npm] [--login LOGIN_ID]\ntask open HOST --file SPEC.json [--login LOGIN_ID]\ntask extend TASK --file SPEC.json\ntask list\ntask status TASK [OP]\ntask wait TASK OP [--timeout SECONDS]\ntask end TASK\ntask files TASK PATH [--offset N]\ntask read TASK PATH [--offset N]\ntask write TASK PATH --file LOCAL_PATH|- [--version VERSION]\ntask delete TASK PATH...\ntask terminal TASK\ntask exec TASK -- PROGRAM [ARG ...]\ntask run TASK build|test [--root ROOT] [--tool auto|make|cargo|npm] [--filter TEST] [--verbose] [--artifact RELATIVE_FILE]"),
    ("operation", "Check, wait for or cancel a pending request", "operation list\noperation status ID [--raw]\noperation wait ID [--raw] [--timeout SECONDS]\noperation cancel ID"),
    ("pair", "Optional named identity with short-code confirmation", "pair --name NAME"),
];

// The command prefix contains only literal words from help. Operands and flags
// never enter the activity stream, even for malformed or unknown commands.
fn catalog_verbs() -> impl Iterator<Item = Vec<&'static str>> {
    TOPICS
        .iter()
        .flat_map(|(_, _, usage)| usage.lines())
        .map(|line| {
            line.split_whitespace()
                .take_while(|word| {
                    !word.starts_with('-')
                        && word.bytes().all(|c| c.is_ascii_lowercase() || c == b'-')
                })
                .collect()
        })
}

pub fn command_prefix(args: &[String]) -> &[String] {
    let length = catalog_verbs()
        .filter(|words| {
            args.len() >= words.len() && args.iter().zip(words).all(|(arg, word)| arg == word)
        })
        .map(|words| words.len())
        .max()
        .unwrap_or(0);
    &args[..length]
}

pub fn verb(args: &[String]) -> String {
    let is_topic = |group: &str| TOPICS.iter().any(|(topic, _, _)| *topic == group);
    let implicit_help = match args {
        [group] => group != "capabilities" && is_topic(group),
        [group, sub] => {
            (sub == "help" && is_topic(group))
                || (group == "canvas" && matches!(sub.as_str(), "local" | "port"))
                || (group == "service" && sub == "template")
        }
        _ => false,
    };
    if implicit_help || args.is_empty() || args[0] == "help" {
        return "help".into();
    }
    if matches!(args[0].as_str(), "--version" | "-V") {
        return "version".into();
    }
    let prefix = command_prefix(args);
    if prefix.is_empty() {
        "cli".into()
    } else {
        prefix.join(" ")
    }
}

pub fn allowed(verb: &str) -> bool {
    verb.len() <= 48
        && (matches!(verb, "cli" | "version")
            || catalog_verbs().any(|words| words.into_iter().eq(verb.split(' '))))
}

/// Only hash identifiers in known resource positions. No raw operand is published.
pub fn resource_slot(verb: &str) -> Option<(&'static str, usize)> {
    Some(match verb {
        "capabilities" | "exec" => ("host", 1),
        "terminal open" | "host logins" | "host use-login" | "host test" => ("host", 2),
        "service run" | "service open" | "service connect" => ("service", 2),
        "forward start"
        | "forward stop"
        | "forward open"
        | "forward status"
        | "forward open-browser" => ("forward", 2),
        _ => return None,
    })
}

pub fn resource_hash(id: &str) -> String {
    use sha2::{Digest, Sha256};
    data_encoding::HEXLOWER.encode(&Sha256::digest(id.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_documented_form_publishes_only_its_command() {
        for (_, _, usage) in TOPICS {
            for line in usage.lines() {
                let args: Vec<_> = line.split_whitespace().map(str::to_owned).collect();
                let name = verb(&args);
                assert_ne!(name, "cli", "{line}");
                assert!(allowed(&name), "{line}");
                assert!(!allowed(&format!("{name} private-value")));
            }
        }
        for (args, name) in [
            (
                vec!["service", "template", "draft", "private-value"],
                "service template draft",
            ),
            (vec!["exec", "private-host"], "exec"),
            (vec!["host", "help"], "help"),
            (vec!["canvas", "port"], "help"),
            (vec!["private-value"], "cli"),
        ] {
            assert_eq!(
                verb(&args.into_iter().map(str::to_owned).collect::<Vec<_>>()),
                name
            );
        }
    }
}
