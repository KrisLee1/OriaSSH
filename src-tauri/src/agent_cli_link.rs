// A PKG supplies this link. A drag-installed application uses the same target.
use std::{io, os::unix::fs::symlink, path::Path};

const BINARY: &str = "/Applications/OriaSSH.app/Contents/MacOS/oriassh";
const COMMAND: &str = "/usr/local/bin/oriassh";

fn installed() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|dir| dir.join("oriassh")))
        .is_some_and(|p| p == Path::new(BINARY) && p.is_file())
}

fn status(binary: &Path, command: &Path) -> &'static str {
    match command.symlink_metadata() {
        Ok(_) if command.canonicalize().ok().as_deref() == Some(binary) => "ready",
        Ok(_) => "occupied",
        Err(error) if error.kind() == io::ErrorKind::NotFound => "install",
        Err(_) => "install",
    }
}

fn link(binary: &Path, command: &Path) -> io::Result<()> {
    if status(binary, command) == "ready" {
        return Ok(());
    }
    std::fs::create_dir_all(command.parent().expect("CLI link has a parent"))?;
    symlink(binary, command)
}

pub(crate) fn configure() {
    if installed() {
        // Ordinary startup never opens an authorization dialog.
        let _ = link(Path::new(BINARY), Path::new(COMMAND));
    }
}

pub(crate) fn installed_status() -> Option<&'static str> {
    installed().then(|| status(Path::new(BINARY), Path::new(COMMAND)))
}

#[tauri::command]
pub(crate) async fn install_cli_link(window: tauri::WebviewWindow) -> Result<(), String> {
    crate::app::command_api::local(&window)?;
    if !installed() {
        return Err("cli_install_location".into());
    }
    tauri::async_runtime::spawn_blocking(|| {
        let binary = Path::new(BINARY);
        let command = Path::new(COMMAND);
        if link(binary, command).is_ok() { return Ok(()); }
        if status(binary, command) == "occupied" { return Err("cli_name_in_use".into()); }
        // Fixed installed paths only. Never replace an existing executable.
        let script = r#"do shell script "set -e; test ! -e /usr/local/bin/oriassh; test ! -L /usr/local/bin/oriassh; /bin/mkdir -p /usr/local/bin; /bin/ln -s /Applications/OriaSSH.app/Contents/MacOS/oriassh /usr/local/bin/oriassh" with administrator privileges"#;
        let result = std::process::Command::new("/usr/bin/osascript").args(["-e",script]).output();
        if result.is_ok_and(|r|r.status.success()) && status(binary,command) == "ready" { Ok(()) }
        else { Err("cli_link_unavailable".into()) }
    }).await.map_err(|_| "cli_link_unavailable".to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn link_is_repeatable_and_does_not_replace_other_commands() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let binary = root.join("app/oriassh");
        std::fs::create_dir(binary.parent().unwrap()).unwrap();
        std::fs::write(&binary, b"cli").unwrap();
        let command = root.join("bin/oriassh");
        link(&binary, &command).unwrap();
        link(&binary, &command).unwrap();
        assert_eq!(status(&binary, &command), "ready");
        let other = root.join("foreign");
        std::fs::write(&other, b"keep").unwrap();
        assert!(link(&binary, &other).is_err());
        assert_eq!(std::fs::read(other).unwrap(), b"keep");
        let stale = root.join("old-link");
        symlink(root.join("missing"), &stale).unwrap();
        assert!(link(&binary, &stale).is_err());
        assert_eq!(status(&binary, &stale), "occupied");
    }
}
