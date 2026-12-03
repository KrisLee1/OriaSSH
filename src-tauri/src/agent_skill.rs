use crate::app::agent::{opened_file_identity, publish_skill_update, remove_unchanged_file};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, Metadata, OpenOptions},
    io::{self, ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};
use tauri::{Emitter, Manager, WebviewWindow};

const SKILL: &[u8] = include_bytes!("../resources/oriassh/SKILL.md");
const MAX_SKILL_BYTES: u64 = 64 * 1024;
const DIRECTORY: &str = "oriassh";
const FILE: &str = "SKILL.md";
const UNAVAILABLE: &str = "skillUnavailable";
const WRITE_FAILED: &str = "skillWriteFailed";
const CONFLICT: &str = "skillConflict";
const DIRECTORY_REQUIRED: &str = "skillDirectoryRequired";
const REMOVE_FAILED: &str = "skillRemoveFailed";

pub(crate) struct Store {
    record: PathBuf,
    default_root: Option<PathBuf>,
    selected_root: Mutex<Option<PathBuf>>,
}

#[derive(Serialize, Deserialize)]
struct Installation {
    root: PathBuf,
    digest: [u8; 32],
    owned_identity: Option<String>,
    owns_directory: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pending_update: Option<PendingUpdate>,
}

#[derive(Serialize, Deserialize)]
struct PendingUpdate {
    digest: [u8; 32],
    identity: String,
}

#[derive(Debug, PartialEq, Eq, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
enum Status {
    Missing,
    Installed,
    Modified,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Snapshot {
    default_root: Option<String>,
    installed_root: Option<String>,
    status: Status,
    update_available: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InstallResult {
    snapshot: Snapshot,
    retained_previous: Option<String>,
}

impl Store {
    pub(crate) fn new(data_dir: &Path, user_home: Option<&Path>) -> Self {
        Self {
            record: data_dir.join("agent-skill.json"),
            default_root: user_home.map(|home| home.join(".agents").join("skills")),
            selected_root: Mutex::new(None),
        }
    }

    fn read(&self) -> Result<Option<Installation>, String> {
        match fs::read(&self.record) {
            Ok(bytes) => {
                let mut entry: Installation =
                    serde_json::from_slice(&bytes).map_err(|_| UNAVAILABLE)?;
                // A restart can occur on either side of the atomic file replacement.
                if let Some(next) = entry.pending_update.take().filter(|next| {
                    installed_file(&entry.root)
                        .ok()
                        .flatten()
                        .is_some_and(|file| file.identity == next.identity)
                }) {
                    entry.digest = next.digest;
                    entry.owned_identity = Some(next.identity);
                }
                Ok(Some(entry))
            }
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(_) => Err(UNAVAILABLE.into()),
        }
    }

    fn save(&self, installation: &Installation) -> io::Result<()> {
        let parent = self
            .record
            .parent()
            .expect("installation record has a parent");
        fs::create_dir_all(parent)?;
        let mut staged = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer(&mut staged, installation)?;
        staged.flush()?;
        staged.as_file().sync_all()?;
        staged.persist(&self.record)?;
        Ok(())
    }

    fn snapshot(&self, installation: Option<&Installation>) -> Snapshot {
        let (status, update_available) =
            installation.map_or((Status::Missing, false), Installation::state);
        Snapshot {
            default_root: self.default_root.as_deref().and_then(|path| {
                path.canonicalize()
                    .ok()
                    .as_deref()
                    .and_then(display)
                    .or_else(|| display(path))
            }),
            installed_root: installation.and_then(|entry| display(&entry.root)),
            status,
            update_available,
        }
    }

    fn read_snapshot(&self) -> Result<Snapshot, String> {
        let _guard = self.selected_root.lock().unwrap();
        Ok(self.snapshot(self.read()?.as_ref()))
    }

    fn select(&self, path: &Path) -> Result<String, String> {
        let root = path.canonicalize().map_err(|_| DIRECTORY_REQUIRED)?;
        let name = display(&root).ok_or(DIRECTORY_REQUIRED)?;
        if !root.is_dir() {
            return Err(DIRECTORY_REQUIRED.into());
        }
        *self.selected_root.lock().unwrap() = Some(root);
        Ok(name)
    }

    fn picker_start(&self, requested: Option<&str>) -> Option<PathBuf> {
        let requested = requested?;
        let installed = self.read().ok().flatten().map(|entry| entry.root);
        let selected = self.selected_root.lock().unwrap().clone();
        [selected, installed, self.default_root.clone()]
            .into_iter()
            .flatten()
            .filter_map(|directory| directory.canonicalize().ok())
            .find(|directory| {
                directory.is_dir() && display(directory).as_deref() == Some(requested)
            })
    }

    fn update(&self, expected_root: &str) -> Result<Snapshot, String> {
        let _guard = self.selected_root.lock().unwrap();
        let mut entry = self.read()?.ok_or(CONFLICT)?;
        if display(&entry.root).as_deref() != Some(expected_root) {
            return Err(CONFLICT.into());
        }
        let snapshot = self.snapshot(Some(&entry));
        if !snapshot.update_available {
            return if snapshot.status == Status::Installed && entry.digest == digest(SKILL) {
                Ok(snapshot)
            } else {
                Err(CONFLICT.into())
            };
        }

        let path = entry.file();
        let mut staged =
            tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(|_| WRITE_FAILED)?;
        staged
            .write_all(SKILL)
            .and_then(|_| staged.as_file().sync_all())
            .map_err(|_| WRITE_FAILED)?;
        let next_identity = opened_file_identity(staged.as_file()).map_err(|_| WRITE_FAILED)?;
        let next_digest = digest(SKILL);
        entry.pending_update = Some(PendingUpdate {
            identity: next_identity.clone(),
            digest: next_digest,
        });
        self.save(&entry).map_err(|_| WRITE_FAILED)?;
        publish_skill_update(
            &path,
            staged,
            entry.owned_identity.as_deref().ok_or(CONFLICT)?,
            entry.digest,
            MAX_SKILL_BYTES,
        )
        .map_err(|_| WRITE_FAILED)?;
        entry.owned_identity = Some(next_identity);
        entry.digest = next_digest;
        entry.pending_update = None;
        // The persisted pending record already resolves to the published file.
        let _ = self.save(&entry);
        let snapshot = self.snapshot(Some(&entry));
        if snapshot.status != Status::Installed {
            return Err(CONFLICT.into());
        }
        Ok(snapshot)
    }

    fn remove(&self, expected_root: &str) -> Result<Snapshot, String> {
        let mut selected = self.selected_root.lock().unwrap();
        if let Some(entry) = self.read()? {
            if display(&entry.root).as_deref() != Some(expected_root) || !entry.clean_up() {
                return Err(REMOVE_FAILED.into());
            }
            fs::remove_file(&self.record).map_err(|_| REMOVE_FAILED)?;
        }
        *selected = None;
        Ok(self.snapshot(None))
    }

    fn install(&self, requested: Option<&str>) -> Result<InstallResult, String> {
        let mut selected = self.selected_root.lock().unwrap();
        let previous = self.read()?;
        let root = match requested {
            None => {
                let default = self.default_root.as_ref().ok_or(UNAVAILABLE)?;
                fs::create_dir_all(default).map_err(|_| WRITE_FAILED)?;
                default.canonicalize().map_err(|_| WRITE_FAILED)?
            }
            Some(name) => {
                let root = selected
                    .as_deref()
                    .filter(|path| display(path).as_deref() == Some(name))
                    .or_else(|| {
                        previous
                            .as_ref()
                            .map(|entry| entry.root.as_path())
                            .filter(|path| display(path).as_deref() == Some(name))
                    })
                    .ok_or(DIRECTORY_REQUIRED)?;
                if root.canonicalize().ok().as_deref() != Some(root) {
                    return Err(DIRECTORY_REQUIRED.into());
                }
                root.to_owned()
            }
        };
        if display(&root).is_none() {
            return Err(DIRECTORY_REQUIRED.into());
        }

        let tracked_destination = previous.as_ref().filter(|entry| entry.root == root);
        let (replacement, created) = install_at(root, tracked_destination)?;
        if replacement.state().0 != Status::Installed || self.save(&replacement).is_err() {
            if created {
                replacement.clean_up();
            }
            return Err(WRITE_FAILED.into());
        }
        *selected = None;

        let retained_previous = previous
            .filter(|entry| entry.root != replacement.root && !entry.clean_up())
            .and_then(|entry| display(&entry.file()));
        Ok(InstallResult {
            snapshot: self.snapshot(Some(&replacement)),
            retained_previous,
        })
    }
}

impl Installation {
    fn file(&self) -> PathBuf {
        self.root.join(DIRECTORY).join(FILE)
    }

    fn state(&self) -> (Status, bool) {
        match installed_file(&self.root) {
            Ok(Some(file)) if file.digest == self.digest => (
                Status::Installed,
                file.digest != digest(SKILL)
                    && self.owned_identity.as_deref() == Some(&file.identity),
            ),
            Ok(None) => (Status::Missing, false),
            _ => (Status::Modified, false),
        }
    }

    fn clean_up(&self) -> bool {
        if self.state().0 == Status::Missing {
            return true;
        }
        // Extra files can be references added to the local skill. Keep them together.
        self.owned_identity.as_ref().is_some_and(|identity| {
            remove_unchanged_file(
                &self.file(),
                identity,
                self.digest,
                MAX_SKILL_BYTES,
                self.owns_directory,
            )
            .is_ok()
        })
    }
}

fn display(path: &Path) -> Option<String> {
    path.to_str().map(crate::files::fs::display_path)
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn is_link(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        metadata.is_symlink()
    }
}

struct InstalledFile {
    digest: [u8; 32],
    identity: String,
}

// An absent path is repairable. Symlinks, special files and replaced roots are conflicts.
fn installed_file(root: &Path) -> io::Result<Option<InstalledFile>> {
    let canonical = match root.canonicalize() {
        Ok(path) => path,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if root != canonical {
        return Err(ErrorKind::InvalidData.into());
    }
    let directory = root.join(DIRECTORY);
    match directory.symlink_metadata() {
        Ok(metadata) if metadata.is_dir() && !is_link(&metadata) => {}
        Ok(_) => return Err(ErrorKind::InvalidData.into()),
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    }
    let path = directory.join(FILE);
    match path.symlink_metadata() {
        Ok(metadata) if metadata.is_file() && !is_link(&metadata) => {}
        Ok(_) => return Err(ErrorKind::InvalidData.into()),
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || is_link(&metadata) || metadata.len() > MAX_SKILL_BYTES {
        return Err(ErrorKind::InvalidData.into());
    }
    let identity = opened_file_identity(&file).map_err(io::Error::other)?;
    let mut bytes = Vec::new();
    file.take(MAX_SKILL_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_SKILL_BYTES {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(Some(InstalledFile {
        digest: digest(&bytes),
        identity,
    }))
}

fn install_at(
    root: PathBuf,
    previous: Option<&Installation>,
) -> Result<(Installation, bool), String> {
    let directory = root.join(DIRECTORY);
    let made_directory = match fs::create_dir(&directory) {
        Ok(()) => true,
        Err(error) if error.kind() == ErrorKind::AlreadyExists => false,
        Err(_) => return Err(WRITE_FAILED.into()),
    };
    let bundled = digest(SKILL);
    let present = installed_file(&root)
        .map_err(|_| CONFLICT)?
        .map(|file| file.digest);
    let unchanged = previous.filter(|entry| present == Some(entry.digest));
    let created = present.is_none();
    let owned_identity = if created {
        // Reuse an empty directory, including repair after an externally removed Skill.
        if directory
            .read_dir()
            .map_err(|_| WRITE_FAILED)?
            .next()
            .is_some()
        {
            return Err(CONFLICT.into());
        }
        let write = || -> io::Result<fs::File> {
            let mut staged = tempfile::NamedTempFile::new_in(&directory)?;
            staged.write_all(SKILL)?;
            staged.as_file().sync_all()?;
            Ok(staged.persist_noclobber(directory.join(FILE))?)
        };
        match write() {
            Ok(file) => opened_file_identity(&file).ok(),
            Err(error) => {
                if made_directory {
                    let _ = fs::remove_dir(&directory);
                }
                return Err(if error.kind() == ErrorKind::AlreadyExists {
                    CONFLICT
                } else {
                    WRITE_FAILED
                }
                .into());
            }
        }
    } else {
        if unchanged.is_none() && present != Some(bundled) {
            return Err(CONFLICT.into());
        }
        unchanged.and_then(|entry| entry.owned_identity.clone())
    };
    Ok((
        Installation {
            root,
            digest: present.unwrap_or(bundled),
            pending_update: None,
            owned_identity,
            owns_directory: made_directory || previous.is_some_and(|entry| entry.owns_directory),
        },
        created,
    ))
}

#[tauri::command]
pub(crate) async fn agent_skill_snapshot(window: WebviewWindow) -> Result<Snapshot, String> {
    crate::app::command_api::local(&window)?;
    tokio::task::spawn_blocking(move || window.state::<Store>().read_snapshot())
        .await
        .map_err(|_| UNAVAILABLE)?
}

#[tauri::command]
pub(crate) async fn agent_skill_pick_directory(
    window: WebviewWindow,
    initial_directory: Option<String>,
) -> Result<Option<String>, String> {
    crate::app::command_api::local(&window)?;
    let owner = window.clone();
    let directory = tokio::task::spawn_blocking(move || {
        owner
            .state::<Store>()
            .picker_start(initial_directory.as_deref())
    })
    .await
    .map_err(|_| UNAVAILABLE)?;
    let mut dialog = rfd::AsyncFileDialog::new().set_parent(&window);
    if let Some(directory) = directory {
        dialog = dialog.set_directory(directory);
    }
    let Some(path) = dialog.pick_folder().await else {
        return Ok(None);
    };
    crate::app::command_api::local(&window)?;
    tokio::task::spawn_blocking(move || window.state::<Store>().select(path.path()).map(Some))
        .await
        .map_err(|_| UNAVAILABLE)?
}

#[tauri::command]
pub(crate) async fn agent_skill_install(
    window: WebviewWindow,
    root: Option<String>,
) -> Result<InstallResult, String> {
    crate::app::command_api::local(&window)?;
    tokio::task::spawn_blocking(move || {
        let result = window.state::<Store>().install(root.as_deref())?;
        let _ = window.emit_to("main", "agent-skill-changed", result.snapshot.clone());
        Ok(result)
    })
    .await
    .map_err(|_| WRITE_FAILED)?
}

#[tauri::command]
pub(crate) async fn agent_skill_update(
    window: WebviewWindow,
    expected_root: String,
) -> Result<Snapshot, String> {
    crate::app::command_api::local(&window)?;
    tokio::task::spawn_blocking(move || {
        let snapshot = window.state::<Store>().update(&expected_root)?;
        let _ = window.emit_to("main", "agent-skill-changed", snapshot.clone());
        Ok(snapshot)
    })
    .await
    .map_err(|_| WRITE_FAILED)?
}

#[tauri::command]
pub(crate) async fn agent_skill_remove(
    window: WebviewWindow,
    expected_root: String,
) -> Result<Snapshot, String> {
    crate::app::command_api::local(&window)?;
    tokio::task::spawn_blocking(move || {
        let snapshot = window.state::<Store>().remove(&expected_root)?;
        let _ = window.emit_to("main", "agent-skill-changed", snapshot.clone());
        Ok(snapshot)
    })
    .await
    .map_err(|_| REMOVE_FAILED)?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn old_installation(store: &Store) -> Installation {
        store.install(None).unwrap();
        let mut entry = store.read().unwrap().unwrap();
        fs::write(entry.file(), b"old bundled skill").unwrap();
        entry.digest = digest(b"old bundled skill");
        store.save(&entry).unwrap();
        entry
    }

    #[test]
    fn update_replaces_only_the_owned_skill_and_survives_restart() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path(), Some(temp.path()));
        let entry = old_installation(&store);
        let root = display(&entry.root).unwrap();
        assert!(store.read_snapshot().unwrap().update_available);
        assert!(store.update("stale root").is_err());
        let reference = entry.file().with_file_name("reference.md");
        fs::write(&reference, b"local reference").unwrap();
        let updated = store.update(&root).unwrap();
        assert_eq!(updated.status, Status::Installed);
        assert!(!updated.update_available);
        assert_eq!(fs::read(entry.file()).unwrap(), SKILL);
        assert_eq!(fs::read(&reference).unwrap(), b"local reference");
        let store = Store::new(temp.path(), Some(temp.path()));
        assert!(!store.update(&root).unwrap().update_available);
        fs::remove_file(reference).unwrap();
        assert_eq!(store.remove(&root).unwrap().status, Status::Missing);
    }

    #[test]
    fn update_preserves_edits_replacements_and_unowned_files() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path(), Some(temp.path()));
        let mut entry = old_installation(&store);
        let root = display(&entry.root).unwrap();
        let file = entry.file();
        fs::write(&file, b"local edits").unwrap();
        assert!(store.update(&root).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"local edits");
        fs::rename(&file, temp.path().join("original")).unwrap();
        fs::write(&file, b"old bundled skill").unwrap();
        for owned in [true, false] {
            if !owned {
                entry.owned_identity = None;
                store.save(&entry).unwrap();
            }
            assert!(!store.read_snapshot().unwrap().update_available);
            assert!(store.update(&root).is_err());
            assert_eq!(fs::read(&file).unwrap(), b"old bundled skill");
        }
    }

    #[test]
    fn interrupted_update_resolves_the_record_against_the_published_file() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path(), Some(temp.path()));
        let mut entry = old_installation(&store);
        let mut staged = tempfile::NamedTempFile::new_in(entry.file().parent().unwrap()).unwrap();
        staged.write_all(SKILL).unwrap();
        entry.pending_update = Some(PendingUpdate {
            digest: digest(SKILL),
            identity: opened_file_identity(staged.as_file()).unwrap(),
        });
        store.save(&entry).unwrap();
        assert!(store.read_snapshot().unwrap().update_available);
        staged.persist(entry.file()).unwrap();
        let recovered = store.read_snapshot().unwrap();
        assert_eq!(recovered.status, Status::Installed);
        assert!(!recovered.update_available);
        assert_eq!(
            store.remove(&display(&entry.root).unwrap()).unwrap().status,
            Status::Missing
        );
    }

    #[test]
    fn removal_checks_current_installation_and_can_be_retried() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path(), Some(temp.path()));
        let root = store
            .install(None)
            .unwrap()
            .snapshot
            .installed_root
            .unwrap();
        let directory = Path::new(&root).join(DIRECTORY);
        let file = directory.join(FILE);
        assert!(store.remove("another directory").is_err());
        assert_eq!(fs::read(&file).unwrap(), SKILL);
        fs::write(&file, b"user edits").unwrap();
        assert!(store.remove(&root).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"user edits");
        assert!(store.read().unwrap().is_some());
        fs::remove_file(&file).unwrap();
        assert!(store.remove(&root).unwrap().installed_root.is_none());
        store.install(None).unwrap();
        assert_eq!(store.remove(&root).unwrap().status, Status::Missing);
        assert!(!file.exists());
        assert!(!store.record.exists());
        assert!(store.remove(&root).unwrap().installed_root.is_none());
        assert_eq!(
            store.install(None).unwrap().snapshot.status,
            Status::Installed
        );
    }

    #[test]
    fn install_and_move_are_explicit_and_persist_across_restarts() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path(), Some(temp.path()));
        let default = store.default_root.as_ref().unwrap();
        assert_eq!(store.read_snapshot().unwrap().status, Status::Missing);
        assert!(!default.exists());
        let added = store.install(None).unwrap();
        assert_eq!(added.snapshot.status, Status::Installed);
        let default_file = default.join(DIRECTORY).join(FILE);
        assert_eq!(fs::read(&default_file).unwrap(), SKILL);

        let store = Store::new(temp.path(), Some(temp.path()));
        assert_eq!(store.read_snapshot().unwrap().status, Status::Installed);
        let custom = temp.path().join("测试 Skills");
        fs::create_dir(&custom).unwrap();
        assert!(
            matches!(store.install(custom.to_str()), Err(error) if error == DIRECTORY_REQUIRED)
        );
        let selected = store.select(&custom).unwrap();
        let moved = store.install(Some(&selected)).unwrap();
        assert_eq!(moved.snapshot.status, Status::Installed);
        assert_eq!(
            moved.snapshot.installed_root.as_deref(),
            Some(selected.as_str())
        );
        assert!(moved.retained_previous.is_none());
        assert!(!default_file.exists());
        let custom_file = custom.join(DIRECTORY).join(FILE);
        assert_eq!(fs::read(&custom_file).unwrap(), SKILL);

        fs::remove_file(custom_file).unwrap();
        assert_eq!(store.read_snapshot().unwrap().status, Status::Missing);
        assert_eq!(
            store.install(Some(&selected)).unwrap().snapshot.status,
            Status::Installed
        );
    }

    #[test]
    fn conflict_leaves_the_old_installation_and_other_skill_intact() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path(), Some(temp.path()));
        let installed = store.install(None).unwrap().snapshot.installed_root;
        let custom = temp.path().join("other");
        fs::create_dir_all(custom.join(DIRECTORY)).unwrap();
        let file = custom.join(DIRECTORY).join(FILE);
        fs::write(&file, b"existing Skill").unwrap();
        let selected = store.select(&custom).unwrap();
        assert!(matches!(store.install(Some(&selected)), Err(error) if error == CONFLICT));
        assert_eq!(store.read_snapshot().unwrap().installed_root, installed);
        assert_eq!(fs::read(file).unwrap(), b"existing Skill");
    }

    #[test]
    fn migration_retains_modified_or_unowned_skills() {
        for contents in [SKILL, b"edited Skill", b"custom references", b"replaced"] {
            let temp = tempfile::tempdir().unwrap();
            let store = Store::new(temp.path(), Some(temp.path()));
            let existing = store.default_root.as_ref().unwrap().join(DIRECTORY);
            let existing_file = existing.join(FILE);
            if contents == SKILL {
                // An identical file from another installer can be recognized without ownership.
                fs::create_dir_all(&existing).unwrap();
                fs::write(&existing_file, SKILL).unwrap();
            }
            store.install(None).unwrap();
            let expected = if contents == b"replaced" {
                fs::rename(&existing_file, temp.path().join("backup")).unwrap();
                fs::write(&existing_file, SKILL).unwrap();
                SKILL
            } else if contents == b"edited Skill" {
                fs::write(&existing_file, contents).unwrap();
                assert_eq!(store.read_snapshot().unwrap().status, Status::Modified);
                contents
            } else {
                if contents != SKILL {
                    fs::write(existing.join("reference.md"), contents).unwrap();
                }
                SKILL
            };
            let custom = temp.path().join("next");
            fs::create_dir(&custom).unwrap();
            let selected = store.select(&custom).unwrap();
            let result = store.install(Some(&selected)).unwrap();
            assert_eq!(
                result.retained_previous,
                display(&existing_file.canonicalize().unwrap())
            );
            assert_eq!(fs::read(existing_file).unwrap(), expected);
            assert_eq!(fs::read(custom.join(DIRECTORY).join(FILE)).unwrap(), SKILL);
        }
    }

    #[cfg(unix)]
    #[test]
    fn rejects_linked_entries_and_preserves_replaced_path_on_migration() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let store = Store::new(temp.path(), Some(temp.path()));
        store.install(None).unwrap();
        let existing = store.default_root.as_ref().unwrap().join(DIRECTORY);
        fs::rename(&existing, temp.path().join("backup")).unwrap();
        let unrelated = temp.path().join("unrelated");
        fs::create_dir(&unrelated).unwrap();
        fs::write(unrelated.join(FILE), SKILL).unwrap();
        symlink(&unrelated, &existing).unwrap();
        assert_eq!(store.read_snapshot().unwrap().status, Status::Modified);
        assert!(matches!(store.install(None), Err(error) if error == CONFLICT));

        let custom = temp.path().join("next");
        fs::create_dir_all(custom.join(DIRECTORY)).unwrap();
        let link = custom.join(DIRECTORY).join(FILE);
        symlink(unrelated.join(FILE), &link).unwrap();
        let selected = store.select(&custom).unwrap();
        assert!(matches!(store.install(Some(&selected)), Err(error) if error == CONFLICT));
        fs::remove_file(link).unwrap();
        let moved = store.install(Some(&selected)).unwrap();
        assert!(moved.retained_previous.is_some());
        assert_eq!(fs::read(unrelated.join(FILE)).unwrap(), SKILL);
    }
}
