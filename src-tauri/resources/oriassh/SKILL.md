---
name: oriassh
description: Use OriaSSH’s local CLI for hosts, services and forwards saved in the user’s OriaSSH workspace. This includes opening VNC or a web service by host and service name, reviewing shared terminals, and transferring files.
---

# OriaSSH

Use the same Agent name on every workspace call, for example `oriassh --agent Codex config list`. This reads saved names and IDs without connecting to SSH. Substitute your own display name for `Codex`. The examples below omit this prefix. Review the documented preview before applying a configuration change.

## Find the command

Use `oriassh help <group>` when you need syntax or options. Use `oriassh help` to discover a group. Both work offline. If the shell cannot find `oriassh`, check terminal command registration and the Agent's PATH, then reopen the Agent after correcting either. If OriaSSH reports that CLI access is disabled, ask the user to turn on **Start CLI** in **Settings → Agent access**.

## Open a service

For “open VNC on <host>”, find that host in `config list`, then find the VNC service card saved on that host. Match its name and its `hostId`. Different hosts can each have a card named VNC with its own service ID. Use the ID of the card on the requested host.

- When that card has one matching local forward (`startForwardIds`), run `service open SERVICE_ID --start-forward`. The same call reuses a listener or starts the saved forward and opens the client. When several local forwards are listed, match their IDs in `forwards` and run `service open SERVICE_ID --start-forward --via FORWARD_ID` for the requested route. Ask which route to use if the request leaves it ambiguous.
- For a saved direct endpoint, use `service open SERVICE_ID --host HOST_ID`. HTTP and HTTPS use the default browser. Database and Redis URLs use the registered client. For a web service on a linked SOCKS5 forward, use `service open SERVICE_ID --via FORWARD_ID --browser BROWSER` with the selected browser. `service run` and `service connect` can execute server-side actions. Use them when the user asks for those actions.
- If an older workspace still has a standalone VNC forward, check `forward status FORWARD_ID`, start it with `forward start FORWARD_ID` if stopped, then use `forward open FORWARD_ID --vnc`. OriaSSH opens its built-in viewer. A completed open receipt confirms the client launch. The viewer handles VNC login.

If the installed CLI differs from these examples, check its offline `oriassh help service open --json` or `oriassh help forward open --json`. On older versions, service records use `hostIds` and `service list` on accessible hosts provides `forwardIds`. A saved VNC service can still open in OriaSSH with `service open SERVICE_ID --via FORWARD_ID` on its listening forward, or with `--host HOST_ID` for a configured direct endpoint. For a listening standalone forward whose saved `serviceProtocol` is `vnc`, use `forward open FORWARD_ID`. If the available commands cannot preserve the requested account, route or viewer, explain which feature needs the newer app and CLI. Open a system VNC client only when explicitly requested.

## Select an SSH account

Normally omit `--login`. OriaSSH uses the Agent’s default or its only eligible account. First-use service approval can offer account selection in the same desktop card. When the user names an account or a command returns `account_selection_required`, match the account in `host logins HOST_ID` and pass its ID with `--login LOGIN_ID` on the original command. If several accounts fit and there is no selection card, ask which to use. A one-off choice does not require changing the default account.

## Review terminal output

For completed commands and their output in the active tab, use `terminal history`. For a specific pane, use `terminal sessions` to find its `sessionId`, then `terminal history --session ID`. For live output from a shared pane, use `terminal read ID`.

## Follow a pending request

By default the CLI waits for the result. If it needs desktop approval or user input, tell the user what to review in OriaSSH and keep reading the same running invocation. Report its final result and honor a denial.

If you used `--no-wait` before the command, exit code 2 means pending. When the receipt contains an operation ID, run `oriassh --agent NAME operation wait ID` with the same identity. If the wait returns `waitTimedOut`, the operation is still running. Wait again with the same ID to avoid submitting it twice. If the first receipt was solely a pairing request, submit the original command once after pairing is approved.

Use only the credentials and SSH routes managed by OriaSSH. Keep passwords, passphrases, and private keys out of arguments, generated files, and conversation output.
