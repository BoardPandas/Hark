//! In-app update state machine, owned by `HarkApp` and driven by both the
//! startup banner ([`crate::ui::shell`]) and the Settings section
//! ([`crate::ui::settings::updates`]). Keeping one instance means the banner and
//! the settings page always agree on where the update is in its lifecycle.
//!
//! Network and disk work run on detached worker threads and report back over an
//! `mpsc` channel, exactly like the test-connection flow
//! ([`crate::ui::settings::test`]); the UI thread only drains results in
//! [`Updater::poll`] and never blocks. The rare update check does not share the
//! pipeline's hot-path client; it builds one per operation via
//! `hark_stt::shared_client`.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};

use hark_update::ReleaseInfo;

/// The current version reported by the running binary, kept in lockstep with
/// `package.json` (see the root `Cargo.toml`).
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Where each lifecycle stage renders from. `Available`/`Installing`/`Ready`
/// carry the release so the banner and settings can show its version + notes.
pub enum Phase {
    /// Nothing attempted yet this session.
    Idle,
    Checking,
    UpToDate,
    Available(ReleaseInfo),
    /// Downloading and verifying the release.
    Installing(ReleaseInfo),
    /// Preparing the verified package and checking that it can replace Hark.
    Restarting(ReleaseInfo),
    /// Verified and staged; a restart will finish the update.
    Ready {
        release: ReleaseInfo,
        staged: StagedUpdate,
    },
    /// The last check or install failed; the message is user-facing.
    Failed(String),
}

/// Worker -> UI messages.
enum Msg {
    Checked {
        release: Result<Option<ReleaseInfo>, String>,
        install_supported: bool,
    },
    Restarted(Result<StagedUpdate, String>),
    /// download + verify finished; Ok carries the staged path.
    Installed(Result<StagedUpdate, String>),
}

/// Own the download through verification, UI cancellation and worker delivery.
/// Pass the prepared launch to main only after a successful preparation.
/// Windows Setup needs the file until the new app can clean it up.
pub struct StagedUpdate {
    path: PathBuf,
    remove_on_drop: bool,
    launch: Option<Box<dyn FnOnce() -> Result<(), hark_update::UpdateError> + Send>>,
}

impl StagedUpdate {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            remove_on_drop: true,
            launch: None,
        }
    }

    fn prepare(mut self) -> Result<Self, String> {
        if self.launch.is_none() {
            let launch = hark_update::prepare_install(&self.path).map_err(|e| e.to_string())?;
            self.launch = Some(Box::new(launch));
        }
        Ok(self)
    }

    fn launch(mut self) -> Result<(), String> {
        let launch = self.launch.take().ok_or("Missing installer preparation")?;
        launch().map_err(|e| format!("Could not start the installer: {e}"))?;
        self.remove_on_drop = !cfg!(windows);
        Ok(())
    }
}

/// Received by main after eframe returns. A slow write may exceed the usual
/// bounded quit grace. Do not start the installer until storage confirms it
/// drained the queue, even if the storage worker was detached.
pub struct Handoff {
    pub staged: StagedUpdate,
    pub drained: Option<Receiver<crate::storage::DrainResult>>,
}

impl Handoff {
    pub fn launch(self) -> Result<(), String> {
        if let Some(drained) = self.drained {
            drained
                .recv_timeout(std::time::Duration::from_secs(15))
                .map_err(|_| "Could not confirm that Hark finished saving. Update cancelled.")??;
        }
        self.staged.launch()
    }
}

impl Drop for StagedUpdate {
    fn drop(&mut self) {
        if self.remove_on_drop {
            if let Err(error) = std::fs::remove_file(&self.path) {
                if error.kind() != std::io::ErrorKind::NotFound {
                    log::warn!("Could not remove staged update: {error}");
                }
            }
        }
    }
}

pub struct Updater {
    phase: Phase,
    rx: Option<Receiver<Msg>>,
    /// A new release opens the banner. Keep it through install and restart
    /// failures unless dismissed. Check failures belong in Settings alone.
    banner_visible: bool,
    install_supported: bool,
    pub restart_blocker: Option<&'static str>,
}

impl Updater {
    pub fn new() -> Self {
        Updater {
            phase: Phase::Idle,
            rx: None,
            banner_visible: false,
            install_supported: false,
            restart_blocker: None,
        }
    }

    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    /// The release under consideration, if any stage carries one.
    pub fn release(&self) -> Option<&ReleaseInfo> {
        match &self.phase {
            Phase::Available(r)
            | Phase::Installing(r)
            | Phase::Restarting(r)
            | Phase::Ready { release: r, .. } => Some(r),
            _ => None,
        }
    }

    /// True while a background check or install is running (drives spinners and
    /// disables the buttons).
    pub fn is_busy(&self) -> bool {
        matches!(
            self.phase,
            Phase::Checking | Phase::Installing(_) | Phase::Restarting(_)
        )
    }

    pub fn handoff_failed(&mut self, message: String) {
        self.phase = Phase::Failed(message);
        self.banner_visible = true;
    }

    /// Whether a matching asset can be installed here. Capability is checked
    /// on the update worker, so rendering never probes signatures or disk.
    pub fn can_self_install(&self) -> bool {
        self.install_supported && self.release().is_some_and(|r| r.has_installable_asset())
    }

    pub fn banner_visible(&self) -> bool {
        self.banner_visible
    }

    pub fn dismiss_banner(&mut self) {
        self.banner_visible = false;
    }

    /// Start a background check. No-op while one is already running.
    pub fn start_check(&mut self, ctx: &egui::Context) {
        if self.is_busy() {
            return;
        }
        self.banner_visible = false;
        let client = match hark_stt::shared_client() {
            Ok(c) => c,
            Err(e) => {
                self.phase = Phase::Failed(format!("cannot start update check: {e}"));
                return;
            }
        };
        self.spawn(ctx, "check", Phase::Checking, move || Msg::Checked {
            release: hark_update::check(&client, CURRENT_VERSION).map_err(|e| e.to_string()),
            install_supported: hark_update::self_install_supported(),
        });
    }

    /// Download and verify the pending release on a worker thread.
    pub fn start_install(&mut self, ctx: &egui::Context) {
        if self.is_busy() {
            return;
        }
        let Some(release) = self.release().cloned() else {
            return;
        };
        let client = match hark_stt::shared_client() {
            Ok(c) => c,
            Err(e) => {
                self.phase = Phase::Failed(format!("cannot start download: {e}"));
                return;
            }
        };
        self.spawn(
            ctx,
            "install",
            Phase::Installing(release.clone()),
            move || {
                let result = (|| {
                    let staged = StagedUpdate::new(hark_update::download(&client, &release)?);
                    let sig = hark_update::download_signature(&client, &release)?;
                    hark_update::verify_release(&staged.path, &release.asset_name, sig.as_deref())?;
                    Ok(staged)
                })()
                .map_err(|e: hark_update::UpdateError| e.to_string());
                Msg::Installed(result)
            },
        );
    }

    /// Mount, copy and verify on a worker. Starting the installer waits
    /// until the app exits normally, including the meeting and storage pumps.
    pub fn restart(&mut self, ctx: &egui::Context) {
        if self.restart_blocker.is_some() || !matches!(self.phase, Phase::Ready { .. }) {
            return;
        }
        let Phase::Ready { staged, release } = std::mem::replace(&mut self.phase, Phase::Idle)
        else {
            unreachable!()
        };
        self.spawn(ctx, "restart", Phase::Restarting(release), move || {
            Msg::Restarted(staged.prepare())
        });
    }

    fn spawn(
        &mut self,
        ctx: &egui::Context,
        operation: &str,
        busy: Phase,
        job: impl FnOnce() -> Msg + Send + 'static,
    ) {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        match std::thread::Builder::new()
            .name(format!("hark-update-{operation}"))
            .spawn(move || {
                let _ = tx.send(job());
                crate::app::wake_ui(&ctx);
            }) {
            Ok(_) => {
                self.phase = busy;
                self.rx = Some(rx);
            }
            Err(error) => {
                self.phase = Phase::Failed(format!("Could not start update {operation}: {error}"))
            }
        }
    }

    /// Reserve idle input only after preparation and all other checks.
    /// A successful reservation cancels the run, so it must lead to exit.
    pub fn poll(&mut self, try_retire: impl FnOnce() -> bool) -> Option<StagedUpdate> {
        let msg = self.rx.as_ref()?.try_recv().ok()?;
        self.rx = None;
        if let Msg::Checked {
            install_supported, ..
        } = &msg
        {
            self.install_supported = *install_supported;
        }
        match msg {
            Msg::Restarted(Ok(staged)) => {
                if self.restart_blocker.is_none() {
                    if try_retire() {
                        return Some(staged);
                    }
                    self.restart_blocker = Some("Wait for dictation to finish before restarting.");
                }
                if let Phase::Restarting(release) = std::mem::replace(&mut self.phase, Phase::Idle)
                {
                    self.phase = Phase::Ready { release, staged };
                }
            }
            Msg::Restarted(Err(error)) => {
                self.phase = Phase::Failed(format!("Could not install update: {error}"))
            }
            Msg::Checked {
                release: Ok(Some(release)),
                ..
            } => {
                // A fresh check un-dismisses the banner for a real update.
                self.banner_visible = true;
                self.phase = Phase::Available(release);
            }
            Msg::Checked {
                release: Ok(None), ..
            } => self.phase = Phase::UpToDate,
            Msg::Checked {
                release: Err(e), ..
            } => self.phase = Phase::Failed(e),
            Msg::Installed(Ok(staged)) => {
                if let Phase::Installing(release) = std::mem::replace(&mut self.phase, Phase::Idle)
                {
                    self.phase = Phase::Ready { release, staged };
                }
            }
            Msg::Installed(Err(e)) => self.phase = Phase::Failed(e),
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release() -> ReleaseInfo {
        ReleaseInfo {
            version: "99.0.0".into(),
            tag: "v99.0.0".into(),
            notes: String::new(),
            html_url: String::new(),
            asset_name: String::new(),
            asset_url: String::new(),
            signature_name: String::new(),
            signature_url: String::new(),
        }
    }

    fn deliver(updater: &mut Updater, msg: Msg) {
        let (tx, rx) = mpsc::channel();
        tx.send(msg).unwrap();
        updater.rx = Some(rx);
        assert!(updater.poll(|| panic!("must not retire input")).is_none());
    }

    #[test]
    fn banner_keeps_install_and_restart_failures_visible_but_respects_dismissal() {
        let mut updater = Updater::new();
        deliver(
            &mut updater,
            Msg::Checked {
                release: Err("offline".into()),
                install_supported: false,
            },
        );
        assert!(!updater.banner_visible());
        for (failure, dismissed) in [
            (Msg::Installed(Err("download failed".into())), false),
            (Msg::Restarted(Err("setup failed".into())), false),
            (Msg::Installed(Err("download failed".into())), true),
        ] {
            deliver(
                &mut updater,
                Msg::Checked {
                    release: Ok(Some(release())),
                    install_supported: true,
                },
            );
            assert!(updater.banner_visible());
            updater.phase = Phase::Installing(release());
            if dismissed {
                updater.dismiss_banner();
            }
            deliver(&mut updater, failure);
            assert!(matches!(updater.phase(), Phase::Failed(_)));
            assert_eq!(updater.banner_visible(), !dismissed);
            updater.dismiss_banner();
            assert!(!updater.banner_visible());
        }
    }

    fn download() -> (StagedUpdate, PathBuf) {
        let file = tempfile::NamedTempFile::new().unwrap();
        let (_, path) = file.keep().unwrap();
        (StagedUpdate::new(path.clone()), path)
    }

    #[test]
    fn meeting_starting_during_preparation_keeps_the_update_for_manual_retry() {
        let (mut staged, path) = download();
        staged.launch = Some(Box::new(|| {
            panic!("installer must not run during a meeting")
        }));
        let mut updater = Updater::new();
        updater.phase = Phase::Ready {
            release: release(),
            staged,
        };
        updater.restart(&egui::Context::default());
        assert!(matches!(updater.phase(), Phase::Restarting(_)));
        assert!(updater.is_busy());
        updater.restart_blocker = Some("Meeting in progress");
        let prepared = updater.rx.take().unwrap().recv().unwrap();
        deliver(&mut updater, prepared);
        updater.restart(&egui::Context::default());
        assert!(matches!(updater.phase(), Phase::Ready { .. }));
        updater.restart_blocker = None;
        assert!(updater.poll(|| panic!("must wait for a retry")).is_none());
        assert!(path.exists());
        drop(updater);
        assert!(!path.exists());
    }

    #[test]
    fn an_admitted_hold_wins_the_last_restart_check_and_keeps_the_package() {
        let (mut staged, path) = download();
        staged.launch = Some(Box::new(|| panic!("only the handoff may launch Setup")));
        let mut updater = Updater::new();
        updater.phase = Phase::Restarting(release());
        let (tx, rx) = mpsc::channel();
        tx.send(Msg::Restarted(Ok(staged))).unwrap();
        updater.rx = Some(rx);
        assert!(updater.restart_blocker.is_none());
        // The input thread admitted a hold after the UI sampled its state.
        assert!(updater.poll(|| false).is_none());
        assert!(matches!(updater.phase(), Phase::Ready { .. }));
        assert!(updater.restart_blocker.is_some());
        assert!(path.exists());

        // Finishing the hold alone must not trigger a delayed restart.
        updater.restart_blocker = None;
        assert!(updater
            .poll(|| panic!("must wait for an explicit retry"))
            .is_none());
        updater.restart(&egui::Context::default());
        let prepared = updater.rx.take().unwrap().recv().unwrap();
        let (tx, rx) = mpsc::channel();
        tx.send(prepared).unwrap();
        updater.rx = Some(rx);
        let staged = updater.poll(|| true).expect("retry after dictation");
        assert_eq!(staged.path, path);
    }

    #[test]
    fn update_handoff_waits_for_the_last_meeting_and_dictation_writes() {
        use crate::storage::{self, insights_tests, meetings::MeetingCmd, StorageCmd};
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("hark.db");
        let keys = hark_crypto::StorageKeys::from_master(
            &hark_crypto::MasterKey::generate().unwrap(),
            &[],
        )
        .unwrap();
        let mut storage = storage::spawn(&db, &keys, egui::Context::default()).unwrap();
        let pump = storage.sender();
        let (mut staged, path) = download();
        staged.launch = Some(Box::new(move || {
            let store = hark_store::Store::open_encrypted(&db, keys.store()).unwrap();
            let meeting = store.meeting("test-meeting").unwrap().unwrap();
            assert_eq!(meeting.segments.len(), 1);
            assert_eq!(meeting.summary.ended_ms, Some(2_000));
            assert_eq!(store.entries(None, 1, 0).unwrap().len(), 1);
            Ok(())
        }));
        let (tx, rx) = mpsc::channel();
        tx.send(Msg::Restarted(Ok(staged))).unwrap();
        let mut updater = Updater::new();
        updater.phase = Phase::Restarting(release());
        updater.rx = Some(rx);
        let handoff = Handoff {
            staged: updater.poll(|| true).expect("request normal exit"),
            drained: storage.take_drain_confirmation(),
        };
        assert!(updater.poll(|| panic!("handoff is single-use")).is_none());
        storage.send(insights_tests::start_meeting());
        drop(storage);
        assert!(matches!(
            handoff.drained.as_ref().unwrap().try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        pump.send(insights_tests::meeting_segment()).unwrap();
        pump.send(StorageCmd::Meeting(MeetingCmd::Stopped {
            id: "test-meeting".into(),
            ended_ms: 2_000,
        }))
        .unwrap();
        pump.send(insights_tests::record_command(1, 100)).unwrap();
        drop(pump);
        handoff.launch().unwrap();
        if cfg!(windows) {
            std::fs::remove_file(path).unwrap();
        } else {
            assert!(!path.exists());
        }
    }

    #[test]
    fn a_failed_final_write_cancels_setup_even_if_a_later_write_succeeds() {
        use crate::storage::insights_tests;
        let (dir, mut storage) = insights_tests::encrypted_worker(egui::Context::default());
        rusqlite::Connection::open(dir.path().join("hark.db"))
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER fail_record BEFORE INSERT ON entries
                BEGIN SELECT RAISE(ABORT, 'test record failure'); END;",
            )
            .unwrap();
        let (mut staged, path) = download();
        staged.launch = Some(Box::new(|| panic!("failed write must cancel installation")));
        let handoff = Handoff {
            staged,
            drained: storage.take_drain_confirmation(),
        };
        let pump = storage.sender();
        drop(storage);
        pump.send(insights_tests::record_command(0, 100)).unwrap();
        pump.send(insights_tests::start_meeting()).unwrap();
        drop(pump);
        assert!(handoff.launch().unwrap_err().contains("could not save"));
        assert!(!path.exists());
    }

    #[test]
    fn missing_storage_confirmation_cancels_the_handoff() {
        let (mut staged, path) = download();
        staged.launch = Some(Box::new(|| panic!("missing storage confirmation")));
        let (tx, rx) = mpsc::channel();
        drop(tx);
        assert!(Handoff {
            staged,
            drained: Some(rx)
        }
        .launch()
        .is_err());
        assert!(!path.exists());
    }

    #[test]
    fn closing_ui_before_worker_delivery_removes_the_download() {
        let (staged, path) = download();
        let (tx, rx) = mpsc::channel();
        drop(rx);
        assert!(tx.send(Msg::Installed(Ok(staged))).is_err());
        assert!(!path.exists());
    }

    #[test]
    fn replacing_ready_phase_removes_the_download() {
        let (staged, path) = download();
        let mut updater = Updater::new();
        updater.phase = Phase::Ready {
            release: release(),
            staged,
        };
        assert!(path.exists());
        updater.phase = Phase::Checking;
        assert!(!path.exists());
    }
}
