---
name: oriassh
description: Use OriaSSH's local CLI when the user asks to work with their OriaSSH workspace, such as listing configured hosts, reviewing shared terminal output, managing port forwards or services, or transferring files through OriaSSH.
---

# OriaSSH

Use the same Agent name on every workspace call. For example, `oriassh --agent Codex host list` lists configured hosts without connecting. Substitute your own display name for `Codex`. Check relevant records, permissions and any documented preview before applying a configuration change.

## Find the command

Use `oriassh help <group>` when you need syntax or options. Use `oriassh help` to discover a group. Both work offline. If the shell cannot find `oriassh`, check terminal command registration and the Agent's PATH, then reopen the Agent after correcting either. If OriaSSH reports that CLI access is disabled, ask the user to turn on **Start CLI** in **Settings → Agent access**.

## Review terminal output

For completed commands and their output in the active tab, use `terminal history`. For a specific pane, use `terminal sessions` to find its `sessionId`, then `terminal history --session ID`. For live output from a shared pane, use `terminal read ID`.

## Follow a pending request

By default the CLI waits for the result. If it needs desktop approval or user input, tell the user what to review in OriaSSH and keep reading the same running invocation. Report its final result and honor a denial.

If you used `--no-wait` before the command, exit code 2 means pending. When the receipt contains an operation ID, run `oriassh --agent NAME operation wait ID` with the same identity. If the wait returns `waitTimedOut`, the operation is still running. Wait again with the same ID to avoid submitting it twice. If the first receipt was solely a pairing request, submit the original command once after pairing is approved.

Use only the credentials and SSH routes managed by OriaSSH. Keep passwords, passphrases, and private keys out of arguments, generated files, and conversation output.
