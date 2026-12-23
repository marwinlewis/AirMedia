//! Applying a verified download. Each `apply` starts the replacement and returns; the caller
//! then saves state and closes the app. Errors leave the current install untouched where possible.

use super::asset::InstallKind;
use std::io;
use std::path::{Path, PathBuf};
#[cfg(not(target_os = "android"))]
use std::process::Command;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prepared {
    pub path: PathBuf,
    pub kind: InstallKind,
}

pub fn detect_kind() -> InstallKind {
    if cfg!(target_os = "android") {
        return InstallKind::Android;
    }
    let Ok(exe) = std::env::current_exe() else { return InstallKind::Unsupported };
    let dir = exe.parent().unwrap_or(Path::new("."));
    if cfg!(windows) {
        if dir.join("unins000.exe").exists() {
            InstallKind::WinInstaller
        } else {
            InstallKind::WinPortable
        }
    } else if cfg!(target_os = "macos") {
        if app_bundle(&exe).is_some() {
            InstallKind::MacApp
        } else {
            InstallKind::Unsupported
        }
    } else if cfg!(target_os = "linux") {
        InstallKind::LinuxBin
    } else {
        InstallKind::Unsupported
    }
}

/// `…/AirMedia Player.app` when `exe` is `…/AirMedia Player.app/Contents/MacOS/<bin>`.
fn app_bundle(exe: &Path) -> Option<PathBuf> {
    let bundle = exe.parent()?.parent()?.parent()?;
    (bundle.extension()? == "app").then(|| bundle.to_path_buf())
}

/// Removes leftovers of a previous update: `*.old` files beside the exe (portable Windows).
pub fn cleanup_after_update() {
    let Ok(exe) = std::env::current_exe() else { return };
    let Some(dir) = exe.parent() else { return };
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            if e.path().extension().is_some_and(|x| x == "old") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

/// Starts the install. With `relaunch` the new version is started once it is in place.
pub fn apply(p: &Prepared, relaunch: bool) -> io::Result<()> {
    match p.kind {
        #[cfg(windows)]
        InstallKind::WinInstaller => win_installer(&p.path, relaunch),
        #[cfg(windows)]
        InstallKind::WinPortable => win_portable(&p.path, relaunch),
        #[cfg(target_os = "macos")]
        InstallKind::MacApp => mac_app(&p.path, relaunch),
        #[cfg(target_os = "linux")]
        InstallKind::LinuxBin => linux_bin(&p.path, relaunch),
        _ => {
            let _ = relaunch;
            Err(io::Error::new(io::ErrorKind::Unsupported, "in-place update is not supported here"))
        }
    }
}

fn err(msg: impl Into<String>) -> io::Error {
    io::Error::other(msg.into())
}

#[cfg(not(target_os = "android"))]
fn run(cmd: &mut Command) -> io::Result<()> {
    let out = cmd.output()?;
    if out.status.success() {
        Ok(())
    } else {
        Err(err(format!(
            "{:?} failed: {}",
            cmd.get_program(),
            String::from_utf8_lossy(&out.stderr).trim()
        )))
    }
}

#[cfg(not(target_os = "android"))]
fn exe_dir() -> io::Result<(PathBuf, PathBuf)> {
    let exe = std::env::current_exe()?;
    let dir = exe.parent().ok_or_else(|| err("no exe folder"))?.to_path_buf();
    Ok((exe, dir))
}

/// A fresh empty staging folder next to `download`.
#[cfg(not(target_os = "android"))]
fn staging_dir(download: &Path) -> io::Result<PathBuf> {
    let dir = download.with_extension("staging");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Can we create files in `dir`? (Program Files / root-owned installs can't.)
#[cfg(not(target_os = "android"))]
fn writable(dir: &Path) -> bool {
    let probe = dir.join(".airmedia-update-probe");
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

#[cfg(windows)]
fn win_installer(setup: &Path, relaunch: bool) -> io::Result<()> {
    let mut cmd = Command::new(setup);
    cmd.args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CLOSEAPPLICATIONS"]);
    if relaunch {
        cmd.arg("/RELAUNCH");
    }
    // Detached: the installer outlives us and waits for this process to exit.
    cmd.spawn().map(|_| ())
}

#[cfg(windows)]
fn win_portable(zip: &Path, relaunch: bool) -> io::Result<()> {
    let (exe, dir) = exe_dir()?;
    if !writable(&dir) {
        return Err(err(format!("{} is not writable", dir.display())));
    }
    let stage = staging_dir(zip)?;
    // bsdtar ships with Windows 10+ and reads zip archives.
    let tar = std::env::var_os("SystemRoot")
        .map(|r| PathBuf::from(r).join("System32").join("tar.exe"))
        .unwrap_or_else(|| PathBuf::from("tar.exe"));
    run(Command::new(tar).arg("-xf").arg(zip).arg("-C").arg(&stage))?;
    let exe_name = exe.file_name().ok_or_else(|| err("no exe name"))?;
    if !stage.join(exe_name).is_file() {
        return Err(err("update archive has no airmedia.exe"));
    }
    // Running/loaded files can be renamed but not overwritten: move each aside first.
    copy_tree(&stage, &dir, true)?;
    let _ = std::fs::remove_dir_all(&stage);
    if relaunch {
        Command::new(&exe).current_dir(&dir).spawn()?;
    }
    Ok(())
}

/// Copies `src` into `dst`. With `rename_existing`, an existing file is renamed to `<name>.old`
/// first (cleaned up on the next start).
#[cfg(windows)]
fn copy_tree(src: &Path, dst: &Path, rename_existing: bool) -> io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let target = dst.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_tree(&e.path(), &target, rename_existing)?;
            continue;
        }
        if rename_existing && target.exists() {
            let mut old = target.clone().into_os_string();
            old.push(".old");
            let _ = std::fs::remove_file(&old);
            std::fs::rename(&target, &old)?;
        }
        std::fs::copy(e.path(), &target)?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn linux_bin(tarball: &Path, relaunch: bool) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let (exe, dir) = exe_dir()?;
    if !writable(&dir) {
        return Err(err(format!("{} is not writable", dir.display())));
    }
    let stage = staging_dir(tarball)?;
    run(Command::new("tar").arg("-xzf").arg(tarball).arg("-C").arg(&stage))?;
    let exe_name = exe.file_name().ok_or_else(|| err("no exe name"))?;
    let new_bin = find_file(&stage, exe_name).ok_or_else(|| err("update archive has no airmedia binary"))?;
    // Write beside the target, then rename over it: atomic, and safe while running.
    let tmp = dir.join(".airmedia.new");
    std::fs::copy(&new_bin, &tmp)?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
    std::fs::rename(&tmp, &exe)?;
    let _ = std::fs::remove_dir_all(&stage);
    if relaunch {
        Command::new(&exe).spawn()?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn find_file(dir: &Path, name: &std::ffi::OsStr) -> Option<PathBuf> {
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        if p.is_dir() {
            if let Some(found) = find_file(&p, name) {
                return Some(found);
            }
        } else if p.file_name() == Some(name) {
            return Some(p);
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn mac_app(dmg: &Path, relaunch: bool) -> io::Result<()> {
    let (exe, _) = exe_dir()?;
    let bundle = app_bundle(&exe).ok_or_else(|| err("not running from an .app bundle"))?;
    let parent = bundle.parent().ok_or_else(|| err("no bundle folder"))?;
    // Translocated (run from Downloads/DMG) or /Applications without rights: can't swap.
    if !writable(parent) || bundle.to_string_lossy().contains("/AppTranslocation/") {
        return Err(err(format!("{} is not writable", parent.display())));
    }
    let mount = staging_dir(dmg)?;
    run(Command::new("hdiutil")
        .args(["attach", "-nobrowse", "-readonly", "-quiet", "-mountpoint"])
        .arg(&mount)
        .arg(dmg))?;
    let result = (|| {
        let src = std::fs::read_dir(&mount)?
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|x| x == "app"))
            .ok_or_else(|| err("disk image has no .app"))?;
        let new = bundle.with_extension("app.new");
        let _ = std::fs::remove_dir_all(&new);
        run(Command::new("ditto").arg(&src).arg(&new))?;
        let old = bundle.with_extension("app.old");
        let _ = std::fs::remove_dir_all(&old);
        std::fs::rename(&bundle, &old)?;
        if let Err(e) = std::fs::rename(&new, &bundle) {
            let _ = std::fs::rename(&old, &bundle);
            return Err(e);
        }
        let _ = std::fs::remove_dir_all(&old);
        Ok(())
    })();
    let _ = run(Command::new("hdiutil").args(["detach", "-quiet"]).arg(&mount));
    let _ = std::fs::remove_dir(&mount);
    result?;
    if relaunch {
        Command::new("open").arg("-n").arg(&bundle).spawn()?;
    }
    Ok(())
}
