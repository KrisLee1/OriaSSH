use super::*;
use std::time::{Duration, Instant};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteProgress {
    pub discovered: usize,
    pub deleted: usize,
    pub path: String,
    #[serde(default, skip_deserializing)]
    pub can_cancel: bool,
}

struct DeleteWork {
    id: String,
    progress: DeleteProgress,
    last_sent: Option<Instant>,
    cancel: CancellationToken,
}

impl DeleteWork {
    fn report(&mut self, path: &str, force: bool, manager: &Manager) -> Result<()> {
        if force
            || self
                .last_sent
                .is_none_or(|t| t.elapsed() >= Duration::from_millis(120))
        {
            self.progress.path = path.to_owned();
            manager.change(&self.id, |task| task.deletion = Some(self.progress.clone()));
            self.last_sent = Some(Instant::now());
        }
        if self.cancel.is_cancelled() {
            Err("cancelled".into())
        } else {
            Ok(())
        }
    }

    async fn remove_tree(&mut self, entry: Entry, manager: &Manager) -> Result<()> {
        let cancel = self.cancel.clone();
        self.report(&entry.path, false, manager)?;
        let mut pending = vec![(entry.path.clone(), false)];
        let mut visits = 0;
        while let Some((path, visited)) = pending.pop() {
            self.report(&path, false, manager)?;
            visits += 1;
            if visits > 50_000 {
                return Err("directoryLimit".into());
            }
            let meta = cancellable(&cancel, entry.fs.meta(&path)).await?;
            if visits == 1 && meta.as_ref() != Some(&entry.meta) {
                return Err("staleEntry".into());
            }
            let Some(meta) = meta else { continue };
            if meta.kind == "directory" && !visited {
                pending.push((path.clone(), true));
                let mut children = 0;
                entry
                    .fs
                    .visit_directory(&path, &cancel, |child| {
                        children += 1;
                        if children > 20_000 {
                            return Err("directoryLimit".into());
                        }
                        pending.push((entry.fs.join(&path, &child.name)?, false));
                        self.progress.discovered += 1;
                        self.report(&path, false, manager)
                    })
                    .await?;
            } else {
                if cancel.is_cancelled() {
                    return Err("cancelled".into());
                }
                // A submitted REMOVE/RMDIR can still succeed after a cancellation request.
                entry.fs.remove(&path, meta.kind == "directory").await?;
                self.progress.deleted += 1;
                self.report(&path, self.progress.deleted == 1, manager)?;
            }
        }
        Ok(())
    }
    async fn finish(mut self, manager: &Manager, entries: Vec<Entry>) -> Result<()> {
        let result = async {
            for entry in entries {
                self.remove_tree(entry, manager).await?;
            }
            Ok::<_, String>(())
        }
        .await;
        manager.deletions.lock().unwrap().remove(&self.id);
        manager.update(&self.id, |task| {
            task.phase = match &result {
                Ok(()) => "completed",
                Err(e) if e == "cancelled" => "cancelled",
                Err(_) => "failed",
            }
            .into();
            task.error = result.as_ref().err().cloned();
            task.finished = Some(crate::model::timestamp());
            task.deletion = Some(self.progress);
        });
        manager.leases.lock().unwrap().remove(&self.id);
        manager.save();
        manager.publish();
        result
    }
}

impl Manager {
    pub fn cancel_delete(&self, id: &str) {
        let cancel = self
            .deletions
            .lock()
            .unwrap()
            .get(id)
            .map(|(_, token)| token.clone());
        if let Some(cancel) = cancel {
            cancel.cancel();
            self.change(id, |task| {
                if task.active() {
                    task.phase = "deleteStopping".into();
                }
            });
        }
    }

    pub fn cancel_session_deletions(&self, session: &str) {
        for (owner, cancel) in self.deletions.lock().unwrap().values() {
            if owner == session {
                cancel.cancel();
            }
        }
    }

    fn prepare_delete(
        &self,
        id: String,
        entries: &[Entry],
        cancel: CancellationToken,
    ) -> Result<DeleteWork> {
        let session = entries
            .first()
            .and_then(|e| e.session.as_ref())
            .ok_or("invalidRequest")?;
        if entries
            .iter()
            .any(|e| !e.mutable || e.session.as_ref() != Some(session))
        {
            return Err("invalidRequest".into());
        }
        // Disconnect removes the endpoint before cancelling its registered deletions.
        let mut deletions = self.deletions.lock().unwrap();
        let endpoint = self.endpoint(Some(session))?.ok_or("notConnected")?;
        self.lease(&id, entries)?;
        if self.closing.load(Ordering::SeqCst) || cancel.is_cancelled() {
            self.leases.lock().unwrap().remove(&id);
            return Err("cancelled".into());
        }
        deletions.insert(id.clone(), (session.clone(), cancel.clone()));
        let progress = DeleteProgress {
            discovered: entries.len(),
            path: entries[0].path.clone(),
            ..Default::default()
        };
        self.tasks.lock().unwrap().insert(
            id.clone(),
            Task {
                id: id.clone(),
                direction: "delete".into(),
                phase: "deleting".into(),
                host_id: endpoint.host_id.clone(),
                host_name: endpoint.host_name.clone(),
                session_id: session.clone(),
                route_key: endpoint.route_key.clone(),
                source_remote: Some(endpoint),
                sources: entries.iter().map(|e| e.path.clone()).collect(),
                source_kinds: entries.iter().map(|e| e.meta.kind.clone()).collect(),
                started: crate::model::timestamp(),
                revision: 1,
                deletion: Some(progress.clone()),
                ..Default::default()
            },
        );
        drop(deletions);
        self.save();
        self.publish();
        Ok(DeleteWork {
            id,
            cancel,
            progress,
            last_sent: None,
        })
    }

    pub fn submit_delete(
        self: &Arc<Self>,
        id: String,
        entries: Vec<Entry>,
        cancel: CancellationToken,
    ) -> Result<()> {
        let work = self.prepare_delete(id, &entries, cancel)?;
        let manager = self.clone();
        self.track(tokio::spawn(async move {
            let _ = work.finish(&manager, entries).await;
        }));
        Ok(())
    }

    pub(super) async fn delete_now(&self, id: String, entry: Entry) -> Result<()> {
        let entries = vec![entry];
        self.prepare_delete(id, &entries, CancellationToken::new())?
            .finish(self, entries)
            .await
    }
}
