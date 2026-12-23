//! Which release asset this install updates from. Names must match the build scripts
//! (see the asset table in docs/RELEASING.md).

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallKind {
    /// Inno Setup install (an uninstaller sits next to the exe).
    WinInstaller,
    /// Unzipped portable folder.
    WinPortable,
    /// Running from inside `AirMedia Player.app`.
    MacApp,
    /// A tar.gz install on Linux.
    LinuxBin,
    /// Android: the update button opens the APK in the browser.
    Android,
    /// No safe way to update in place (e.g. a bare macOS binary): open the release page.
    Unsupported,
}

impl InstallKind {
    /// Whether this kind downloads and installs by itself (vs. sending the user to a URL).
    pub fn one_click(self) -> bool {
        !matches!(self, InstallKind::Android | InstallKind::Unsupported)
    }

    /// Release asset name for `version` (tag without the leading `v`).
    pub fn asset_name(self, version: &str) -> Option<String> {
        let name = match self {
            InstallKind::WinInstaller => format!("airmedia-v{version}-windows-x64-setup.exe"),
            InstallKind::WinPortable => format!("airmedia-v{version}-windows-x64.zip"),
            InstallKind::MacApp => format!("airmedia-v{version}-macos-universal.dmg"),
            InstallKind::LinuxBin => {
                format!("airmedia-v{version}-linux-{}.tar.gz", std::env::consts::ARCH)
            }
            InstallKind::Android => format!("airmedia-v{version}-android-universal.apk"),
            InstallKind::Unsupported => return None,
        };
        Some(name)
    }
}

pub fn select_asset<'a>(assets: &'a [Asset], version: &str, kind: InstallKind) -> Option<&'a Asset> {
    let name = kind.asset_name(version)?;
    assets.iter().find(|a| a.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(name: &str) -> Asset {
        Asset { name: name.into(), url: format!("https://x/{name}"), size: 1 }
    }

    #[test]
    fn picks_platform_asset() {
        let assets = vec![
            a("airmedia-v1.2.3-windows-x64-setup.exe"),
            a("airmedia-v1.2.3-windows-x64.zip"),
            a("airmedia-v1.2.3-macos-universal.dmg"),
            a(&format!("airmedia-v1.2.3-linux-{}.tar.gz", std::env::consts::ARCH)),
            a("airmedia-v1.2.3-android-universal.apk"),
            a("SHA256SUMS.txt"),
        ];
        for (kind, needle) in [
            (InstallKind::WinInstaller, "setup.exe"),
            (InstallKind::WinPortable, "x64.zip"),
            (InstallKind::MacApp, ".dmg"),
            (InstallKind::LinuxBin, ".tar.gz"),
            (InstallKind::Android, ".apk"),
        ] {
            let got = select_asset(&assets, "1.2.3", kind).unwrap();
            assert!(got.name.ends_with(needle), "{kind:?} -> {}", got.name);
        }
        assert!(select_asset(&assets, "1.2.3", InstallKind::Unsupported).is_none());
        assert!(select_asset(&assets, "9.9.9", InstallKind::WinInstaller).is_none());
    }

    #[test]
    fn one_click_kinds() {
        assert!(InstallKind::WinInstaller.one_click());
        assert!(!InstallKind::Android.one_click());
        assert!(!InstallKind::Unsupported.one_click());
    }
}
