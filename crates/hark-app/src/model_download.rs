//! Model download lifecycle as seen from the UI.
//!
//! Same shape as [`crate::update::Updater`]: the network and disk work runs on
//! a detached worker thread and reports back over an `mpsc` channel, which the
//! UI thread drains in [`ModelDownload::poll`]. The UI thread never blocks and
//! never touches the filesystem in a paint pass.
//!
//! Two differences from the updater, both forced by size: the transfer is
//! ~670 MB rather than a few MB, so progress is reported continuously and the
//! whole thing is cancellable and resumable.

use hark_local_stt::{LocalSttError, ModelSpec, ModelStatus, Progress};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

/// How long the download server may send nothing before the download gives up
/// with its partial files kept. Cancel is independent of this timeout.
const DOWNLOAD_STALL_TIMEOUT_MS: u64 = 30_000;

/// Where the download is in its lifecycle.
pub enum Phase {
    /// Nothing running. The model may or may not be on disk; ask `status()`.
    Idle,
    Downloading(Progress),
    /// Cancelled by the user. Partial files are kept for resume.
    Cancelled,
    Failed(String),
}

/// Worker -> UI messages.
enum Msg {
    Progress(Progress),
    Finished(Result<(), LocalSttError>),
}

pub struct ModelDownload {
    phase: Phase,
    rx: Option<Receiver<Msg>>,
    cancel: Arc<AtomicBool>,
    spec: &'static ModelSpec,
    /// Cached disk status. Refreshed on demand rather than per frame, since
    /// it stats four files.
    status: ModelStatus,
}

impl ModelDownload {
    pub fn new(spec: &'static ModelSpec) -> Self {
        ModelDownload {
            phase: Phase::Idle,
            rx: None,
            cancel: Arc::new(AtomicBool::new(false)),
            spec,
            status: spec.status(),
        }
    }

    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    pub fn spec(&self) -> &'static ModelSpec {
        self.spec
    }

    pub fn status(&self) -> ModelStatus {
        self.status
    }

    pub fn is_busy(&self) -> bool {
        matches!(self.phase, Phase::Downloading(_))
    }

    /// Re-stat the model directory. Call after a download, a delete, or when
    /// the settings page is first shown — not every frame.
    pub fn refresh_status(&mut self) {
        self.status = self.spec.status();
    }

    /// Begin (or resume) the download on a worker thread. No-op while one is
    /// already running.
    pub fn start(&mut self, ctx: &egui::Context) {
        if self.is_busy() {
            return;
        }
        // Not `shared_client`: its 15 s is tuned for dictation, too short a
        // pause to give up on here. On a blocking client this is a limit per
        // read, not on the whole transfer.
        let client = match hark_stt::client_with_timeout(DOWNLOAD_STALL_TIMEOUT_MS) {
            Ok(c) => c,
            Err(e) => {
                self.phase = Phase::Failed(format!("cannot start the download: {e}"));
                return;
            }
        };
        let dir = match self.spec.dir() {
            Ok(d) => d,
            Err(e) => {
                self.phase = Phase::Failed(e.to_string());
                return;
            }
        };

        // A fresh flag per run: a cancel from a previous run must not
        // immediately kill this one.
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        let spec = self.spec;
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        self.phase = Phase::Downloading(Progress {
            done_bytes: 0,
            total_bytes: spec.total_bytes(),
            current_file: "",
        });
        self.rx = Some(rx);

        std::thread::Builder::new()
            .name("hark-model-download".to_string())
            .spawn(move || {
                let mut on_progress = |p: Progress| {
                    let _ = tx.send(Msg::Progress(p));
                    // Wake the UI thread; the downloader already throttles
                    // these to ~10/s so this cannot become a repaint storm.
                    crate::app::wake_ui(&ctx);
                };
                let result =
                    hark_local_stt::download(spec, &dir, &client, &cancel, &mut on_progress);
                let _ = tx.send(Msg::Finished(result));
                crate::app::wake_ui(&ctx);
            })
            .expect("spawning the download thread cannot fail");
    }

    /// Ask the worker to stop. Partial files stay on disk so a later start
    /// resumes rather than restarting ~670 MB.
    pub fn cancel(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Delete the downloaded weights. Refuses while a download is running,
    /// so the worker can never be writing into a directory being removed.
    pub fn delete(&mut self) -> Result<(), String> {
        if self.is_busy() {
            return Err("Cancel the download before deleting the model.".to_string());
        }
        match self.spec.dir() {
            Ok(dir) => self.finish_delete(Some(&dir), hark_local_stt::remove(&dir)),
            Err(error) => self.finish_delete(None, Err(error)),
        }
    }

    fn finish_delete(
        &mut self,
        dir: Option<&Path>,
        result: Result<(), LocalSttError>,
    ) -> Result<(), String> {
        // remove_dir_all can fail after removing some of the weights. Both
        // the card and first-run setup need the remaining files' actual state.
        self.status = dir.map_or(ModelStatus::NotDownloaded, |path| self.spec.status_in(path));
        match result {
            Ok(()) => {
                self.phase = Phase::Idle;
                Ok(())
            }
            Err(error) => {
                // Io's default display describes a failed write. For Delete,
                // show the OS reason in the context of the actual operation.
                let detail = match &error {
                    LocalSttError::Io { source, .. } => source.to_string(),
                    _ => error.to_string(),
                };
                self.phase = Phase::Failed(format!("Could not delete the local model. {detail}"));
                Err(error.to_string())
            }
        }
    }

    /// Drain worker messages. Called once per frame from the settings page.
    pub fn poll(&mut self) {
        let Some(rx) = &self.rx else {
            return;
        };
        let mut finished = false;
        while let Ok(msg) = rx.try_recv() {
            match msg {
                Msg::Progress(p) => self.phase = Phase::Downloading(p),
                Msg::Finished(result) => {
                    self.phase = match result {
                        Ok(()) => Phase::Idle,
                        Err(LocalSttError::Cancelled) => Phase::Cancelled,
                        Err(other) => Phase::Failed(other.to_string()),
                    };
                    finished = true;
                }
            }
        }
        if finished {
            self.rx = None;
            self.refresh_status();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_delete_failure_rechecks_the_remaining_weights_and_shows_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let spec = &hark_local_stt::PARAKEET_V3_INT8;
        let mut download = ModelDownload::new(spec);
        download.status = ModelStatus::Ready;
        let remaining = spec.files.last().unwrap();
        let path = dir.path().join(remaining.name);
        std::fs::File::create(&path)
            .unwrap()
            .set_len(remaining.bytes)
            .unwrap();
        let result = download.finish_delete(
            Some(dir.path()),
            Err(LocalSttError::Io {
                path: path.display().to_string(),
                source: std::io::ErrorKind::PermissionDenied.into(),
            }),
        );
        assert!(result.is_err());
        assert!(matches!(download.phase(), Phase::Failed(message) if message.contains("delete")));
        assert_eq!(
            download.status(),
            ModelStatus::Partial {
                have_bytes: remaining.bytes
            }
        );

        std::fs::remove_file(path).unwrap();
        download.finish_delete(Some(dir.path()), Ok(())).unwrap();
        assert!(matches!(download.phase(), Phase::Idle));
        assert_eq!(download.status(), ModelStatus::NotDownloaded);
    }

    #[test]
    fn only_user_cancellation_suppresses_a_download_error() {
        let mut download = ModelDownload::new(&hark_local_stt::PARAKEET_V3_INT8);
        let (tx, rx) = mpsc::channel();
        download.rx = Some(rx);
        let error = LocalSttError::Http {
            file: "tokens.txt".into(),
            detail: "connection cancelled by peer".into(),
        };
        let message = error.to_string();
        tx.send(Msg::Finished(Err(error))).unwrap();
        download.poll();
        assert!(matches!(download.phase(), Phase::Failed(detail) if detail == &message));

        let (tx, rx) = mpsc::channel();
        download.rx = Some(rx);
        tx.send(Msg::Finished(Err(LocalSttError::Cancelled)))
            .unwrap();
        download.poll();
        assert!(matches!(download.phase(), Phase::Cancelled));
    }
}
