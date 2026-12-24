//! In-app updater: looks for a newer GitHub release, downloads and verifies the asset for this
//! install on a worker thread, then hands it to [`install::apply`].

pub mod asset;
pub mod github;
pub mod install;
pub mod verify;

use asset::{Asset, InstallKind};
use crossbeam_channel::{Receiver, Sender};
use eframe::egui;
use github::Release;
use install::Prepared;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;
const MAX_SMALL_FILE: u64 = 64 * 1024;
/// Whole-request limit for small text files, so a stalled check can't hang forever.
const SMALL_FILE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Debug)]
pub enum UpdateState {
    Idle,
    Checking,
    Available(Release),
    Downloading { release: Release, received: u64, total: u64 },
    /// Verified and ready to install. `later` = install when the app closes.
    Ready { release: Release, prepared: Prepared, later: bool },
    Error { release: Option<Release>, message: String },
}

/// How the last finished check went, when it didn't find an update.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckOutcome {
    UpToDate,
    Failed(String),
}

enum Msg {
    Checked(Result<Option<Release>, String>),
    Progress(u64, u64),
    Downloaded(Result<Prepared, String>),
}

pub struct Updater {
    pub state: UpdateState,
    pub kind: InstallKind,
    /// Hidden by the user for this session.
    pub dismissed: bool,
    pub last_check: Option<CheckOutcome>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    ctx: egui::Context,
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct CheckRecord {
    last_check_unix: u64,
}

fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn record_path() -> Option<PathBuf> {
    crate::persistence::config_dir().map(|d| d.join("update_check.json"))
}

fn download_dir() -> Option<PathBuf> {
    crate::persistence::config_dir().map(|d| d.join("updates"))
}

// ring's provider lacks post-quantum key exchange; fine for fetching signed release files,
// and it avoids aws-lc-rs's cmake/nasm build requirements.
#[allow(deprecated)]
pub(crate) fn agent() -> ureq::Agent {
    // Desktop: OS trust store (honours AV/proxy roots). Android: bundled webpki roots, since the
    // platform verifier there needs a Java-side init.
    let roots = if cfg!(target_os = "android") {
        ureq::tls::RootCerts::WebPki
    } else {
        ureq::tls::RootCerts::PlatformVerifier
    };
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .root_certs(roots)
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .user_agent(format!("AirMedia/{}", crate::app_info::APP_VERSION))
        .timeout_connect(Some(Duration::from_secs(10)))
        .build()
        .new_agent()
}

impl Updater {
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        install::cleanup_after_update();
        if let Some(dir) = download_dir() {
            // Old downloads are useless once we're running; locked files are skipped.
            let _ = std::fs::remove_dir_all(dir);
        }
        Self {
            state: UpdateState::Idle,
            kind: install::detect_kind(),
            dismissed: false,
            last_check: None,
            tx,
            rx,
            ctx,
        }
    }

    /// Startup check, throttled to once a day.
    pub fn check_on_startup(&mut self, enabled: bool) {
        if !enabled {
            return;
        }
        let path = record_path();
        let last = path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<CheckRecord>(crate::persistence::strip_bom(&s)).ok())
            .map(|r| r.last_check_unix)
            .unwrap_or(0);
        let now = now_unix();
        if now.saturating_sub(last) < CHECK_INTERVAL_SECS {
            return;
        }
        if let Some(p) = path {
            if let Ok(json) = serde_json::to_string(&CheckRecord { last_check_unix: now }) {
                let _ = crate::persistence::write_atomic(&p, &json);
            }
        }
        self.check();
    }

    /// Check requested by the user: not throttled, and brings back a hidden banner.
    pub fn check_now(&mut self) {
        self.dismissed = false;
        self.check();
    }

    pub fn check(&mut self) {
        // A downloaded update is kept: checking again would throw it away.
        if self.is_busy() || matches!(self.state, UpdateState::Ready { .. }) {
            return;
        }
        self.last_check = None;
        self.state = UpdateState::Checking;
        let (tx, ctx, kind) = (self.tx.clone(), self.ctx.clone(), self.kind);
        std::thread::Builder::new()
            .name("update-check".into())
            .spawn(move || {
                let result = fetch_text(&agent(), github::LATEST_URL, MAX_SMALL_FILE * 16).and_then(|json| {
                    github::parse_release(&json, crate::app_info::APP_VERSION, kind)
                });
                let _ = tx.send(Msg::Checked(result));
                ctx.request_repaint();
            })
            .ok();
    }

    /// Starts downloading the asset of an available release.
    pub fn download(&mut self) {
        let release = match &self.state {
            UpdateState::Available(r) | UpdateState::Error { release: Some(r), .. } => r.clone(),
            _ => return,
        };
        let Some(asset) = release.asset.clone() else { return };
        let total = asset.size;
        self.state = UpdateState::Downloading { release: release.clone(), received: 0, total };
        let (tx, ctx, kind) = (self.tx.clone(), self.ctx.clone(), self.kind);
        std::thread::Builder::new()
            .name("update-download".into())
            .spawn(move || {
                let result = download_verified(&release, &asset, kind, &tx, &ctx);
                let _ = tx.send(Msg::Downloaded(result));
                ctx.request_repaint();
            })
            .ok();
    }

    /// Drains worker messages. Call once per frame.
    pub fn poll(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            self.state = match (msg, std::mem::replace(&mut self.state, UpdateState::Idle)) {
                (Msg::Checked(Ok(Some(r))), _) => UpdateState::Available(r),
                (Msg::Checked(Ok(None)), _) => {
                    self.last_check = Some(CheckOutcome::UpToDate);
                    UpdateState::Idle
                }
                (Msg::Checked(Err(e)), _) => {
                    // No banner when offline or rate-limited; only Preferences shows it.
                    log::info!("update check failed: {e}");
                    self.last_check = Some(CheckOutcome::Failed(e));
                    UpdateState::Idle
                }
                (Msg::Progress(received, total), UpdateState::Downloading { release, .. }) => {
                    UpdateState::Downloading { release, received, total }
                }
                (Msg::Downloaded(Ok(prepared)), UpdateState::Downloading { release, .. }) => {
                    UpdateState::Ready { release, prepared, later: false }
                }
                (Msg::Downloaded(Err(message)), UpdateState::Downloading { release, .. }) => {
                    UpdateState::Error { release: Some(release), message }
                }
                (_, prev) => prev,
            };
        }
    }

    pub fn is_busy(&self) -> bool {
        matches!(self.state, UpdateState::Checking | UpdateState::Downloading { .. })
    }

    /// Short status for the Preferences dialog; empty before the first check.
    pub fn status_text(&self) -> String {
        match (&self.state, &self.last_check) {
            (UpdateState::Checking, _) => "Checking…".into(),
            (UpdateState::Available(r), _) => format!("{} is available", r.version),
            (UpdateState::Downloading { release, .. }, _) => format!("Downloading {}", release.version),
            (UpdateState::Ready { release, later: true, .. }, _) => {
                format!("{} installs when you close the app", release.version)
            }
            (UpdateState::Ready { release, .. }, _) => format!("{} is ready to install", release.version),
            (UpdateState::Error { .. }, _) => "Update failed".into(),
            (UpdateState::Idle, Some(CheckOutcome::UpToDate)) => "You're up to date".into(),
            (UpdateState::Idle, Some(CheckOutcome::Failed(_))) => "Couldn't check for updates".into(),
            (UpdateState::Idle, None) => String::new(),
        }
    }

    /// Installs now and relaunches. On `Ok` the caller must save state and close the app.
    pub fn install_now(&mut self) -> Result<(), String> {
        let UpdateState::Ready { prepared, release, .. } = self.state.clone() else {
            return Err("no update ready".into());
        };
        install::apply(&prepared, true).map_err(|e| {
            let message = format!("Update failed: {e}");
            self.state = UpdateState::Error { release: Some(release), message: message.clone() };
            message
        })
    }

    pub fn install_later(&mut self) {
        if let UpdateState::Ready { later, .. } = &mut self.state {
            *later = true;
        }
    }

    /// Installs a "Later" update while the app shuts down (no relaunch).
    pub fn apply_on_exit(&mut self) {
        if let UpdateState::Ready { prepared, later: true, .. } = &self.state {
            if let Err(e) = install::apply(prepared, false) {
                log::warn!("update on exit failed: {e}");
            }
            self.state = UpdateState::Idle;
        }
    }
}

fn fetch_text(agent: &ureq::Agent, url: &str, limit: u64) -> Result<String, String> {
    let mut resp = agent
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .config()
        .timeout_global(Some(SMALL_FILE_TIMEOUT))
        .build()
        .call()
        .map_err(|e| e.to_string())?;
    resp.body_mut().with_config().limit(limit).read_to_string().map_err(|e| e.to_string())
}

fn download_verified(
    release: &Release,
    asset: &Asset,
    kind: InstallKind,
    tx: &Sender<Msg>,
    ctx: &egui::Context,
) -> Result<Prepared, String> {
    let (Some(sums), Some(sig)) = (&release.sums, &release.sig) else {
        return Err("this release is not signed".into());
    };
    let agent = agent();
    // Verify the signed checksum list before fetching the (large) asset.
    let sums_text = fetch_text(&agent, &sums.url, MAX_SMALL_FILE)?;
    let sig_text = fetch_text(&agent, &sig.url, MAX_SMALL_FILE)?;
    verify::verify_sums(sums_text.as_bytes(), &sig_text, verify::PUBLIC_KEYS)?;
    let expected = verify::expected_hash(&sums_text, &asset.name)
        .ok_or_else(|| format!("{} is missing from the checksum list", asset.name))?;

    let dir = download_dir().ok_or("no config folder")?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // `asset.name` is a plain file name chosen by `select_asset`, so it can't escape `dir`.
    let final_path = dir.join(&asset.name);
    let part = dir.join(format!("{}.part", asset.name));
    let fail = |e: String| {
        let _ = std::fs::remove_file(&part);
        e
    };

    let mut resp = agent.get(&asset.url).call().map_err(|e| e.to_string())?;
    let limit = asset.size.saturating_add(1024 * 1024);
    let mut reader = resp.body_mut().with_config().limit(limit).reader();
    let mut file = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut received = 0u64;
    loop {
        let n = reader.read(&mut buf).map_err(|e| fail(e.to_string()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        file.write_all(&buf[..n]).map_err(|e| fail(e.to_string()))?;
        received += n as u64;
        let _ = tx.send(Msg::Progress(received, asset.size));
        ctx.request_repaint();
    }
    file.sync_all().map_err(|e| fail(e.to_string()))?;
    drop(file);
    let got: verify::Sha256Hash = hasher.finalize().into();
    if got != expected {
        return Err(fail("download checksum mismatch".into()));
    }
    let _ = std::fs::remove_file(&final_path);
    std::fs::rename(&part, &final_path).map_err(|e| fail(e.to_string()))?;
    Ok(Prepared { path: final_path, kind })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Built by hand: `Updater::new` deletes the real download folder.
    fn updater(state: UpdateState) -> Updater {
        let (tx, rx) = crossbeam_channel::unbounded();
        Updater {
            state,
            kind: InstallKind::WinInstaller,
            dismissed: true,
            last_check: None,
            tx,
            rx,
            ctx: egui::Context::default(),
        }
    }

    fn release() -> Release {
        let json = r#"{"tag_name":"v9.0.0","html_url":"https://github.com/metisic/AirMedia/releases/tag/v9.0.0",
            "draft":false,"prerelease":false,"assets":[]}"#;
        github::parse_release(json, "0.1.0", InstallKind::WinInstaller).unwrap().unwrap()
    }

    #[test]
    fn reports_check_outcome() {
        let mut u = updater(UpdateState::Checking);
        assert_eq!(u.status_text(), "Checking…");
        u.tx.send(Msg::Checked(Ok(None))).unwrap();
        u.poll();
        assert_eq!(u.status_text(), "You're up to date");

        u.tx.send(Msg::Checked(Err("offline".into()))).unwrap();
        u.poll();
        assert_eq!(u.last_check, Some(CheckOutcome::Failed("offline".into())));
        assert_eq!(u.status_text(), "Couldn't check for updates");

        u.tx.send(Msg::Checked(Ok(Some(release())))).unwrap();
        u.poll();
        assert_eq!(u.status_text(), "9.0.0 is available");
    }

    #[test]
    fn manual_check_keeps_downloaded_update() {
        let prepared = Prepared { path: PathBuf::from("x"), kind: InstallKind::WinInstaller };
        let mut u = updater(UpdateState::Ready { release: release(), prepared, later: true });
        u.check_now();
        assert!(matches!(u.state, UpdateState::Ready { later: true, .. }));
        assert!(!u.dismissed);
    }

    /// Hits the real GitHub API: `cargo test --lib update::tests::live -- --ignored`.
    #[test]
    #[ignore]
    fn live_latest_release() {
        let json = super::fetch_text(&super::agent(), super::github::LATEST_URL, 1 << 20).unwrap();
        let r = super::github::parse_release(&json, "0.0.1", super::asset::InstallKind::WinInstaller).unwrap();
        let r = r.expect("a release newer than 0.0.1");
        eprintln!("latest {} asset={:?} sig={}", r.version, r.asset.map(|a| a.name), r.sig.is_some());
    }
}
