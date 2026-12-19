//! GitHub Releases lookup. `releases/latest` already skips drafts and pre-releases.

use super::asset::{select_asset, Asset, InstallKind};
use semver::Version;

pub const LATEST_URL: &str = "https://api.github.com/repos/marwinlewis/AirMedia/releases/latest";
pub const SUMS_NAME: &str = "SHA256SUMS.txt";
pub const SIG_NAME: &str = "SHA256SUMS.txt.minisig";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    /// Tag without the `v`, as used in asset names.
    pub tag_version: String,
    pub page_url: String,
    /// `None` when this release has no asset for this install: offer the page instead.
    pub asset: Option<Asset>,
    pub sums: Option<Asset>,
    pub sig: Option<Asset>,
}

#[derive(serde::Deserialize)]
struct GhRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(serde::Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    size: u64,
}

/// Parses the `releases/latest` JSON. `Ok(None)` when it isn't newer than `current`.
pub fn parse_release(json: &str, current: &str, kind: InstallKind) -> Result<Option<Release>, String> {
    let gh: GhRelease = serde_json::from_str(json).map_err(|e| format!("unexpected GitHub reply: {e}"))?;
    if gh.draft || gh.prerelease {
        return Ok(None);
    }
    let tag_version = gh.tag_name.trim_start_matches(['v', 'V']).to_string();
    let Ok(version) = Version::parse(&tag_version) else { return Ok(None) };
    let current = Version::parse(current).map_err(|e| format!("bad app version: {e}"))?;
    if version <= current {
        return Ok(None);
    }
    // Only accept download URLs on GitHub's own hosts.
    let assets: Vec<Asset> = gh
        .assets
        .into_iter()
        .filter(|a| a.browser_download_url.starts_with("https://github.com/"))
        .map(|a| Asset { name: a.name, url: a.browser_download_url, size: a.size })
        .collect();
    let find = |name: &str| assets.iter().find(|a| a.name == name).cloned();
    Ok(Some(Release {
        asset: select_asset(&assets, &tag_version, kind).cloned(),
        sums: find(SUMS_NAME),
        sig: find(SIG_NAME),
        version,
        tag_version,
        page_url: gh.html_url,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(tag: &str, pre: bool) -> String {
        format!(
            r#"{{"tag_name":"{tag}","html_url":"https://github.com/marwinlewis/AirMedia/releases/tag/{tag}",
            "draft":false,"prerelease":{pre},"assets":[
              {{"name":"airmedia-{tag}-windows-x64-setup.exe","browser_download_url":"https://github.com/marwinlewis/AirMedia/releases/download/{tag}/airmedia-{tag}-windows-x64-setup.exe","size":10}},
              {{"name":"SHA256SUMS.txt","browser_download_url":"https://github.com/marwinlewis/AirMedia/releases/download/{tag}/SHA256SUMS.txt","size":1}},
              {{"name":"SHA256SUMS.txt.minisig","browser_download_url":"https://github.com/marwinlewis/AirMedia/releases/download/{tag}/SHA256SUMS.txt.minisig","size":1}},
              {{"name":"airmedia-{tag}-windows-x64.zip","browser_download_url":"https://evil.example/x.zip","size":1}}
            ]}}"#
        )
    }

    #[test]
    fn newer_release_is_offered() {
        let r = parse_release(&json("v0.3.0", false), "0.2.0", InstallKind::WinInstaller).unwrap().unwrap();
        assert_eq!(r.version, Version::new(0, 3, 0));
        assert!(r.asset.unwrap().name.ends_with("setup.exe"));
        assert!(r.sums.is_some() && r.sig.is_some());
    }

    #[test]
    fn same_older_or_pre_release_is_ignored() {
        assert!(parse_release(&json("v0.2.0", false), "0.2.0", InstallKind::WinInstaller).unwrap().is_none());
        assert!(parse_release(&json("v0.1.9", false), "0.2.0", InstallKind::WinInstaller).unwrap().is_none());
        assert!(parse_release(&json("v0.3.0", true), "0.2.0", InstallKind::WinInstaller).unwrap().is_none());
        assert!(parse_release(&json("nightly", false), "0.2.0", InstallKind::WinInstaller).unwrap().is_none());
    }

    #[test]
    fn off_github_urls_are_dropped() {
        let r = parse_release(&json("v0.3.0", false), "0.2.0", InstallKind::WinPortable).unwrap().unwrap();
        assert!(r.asset.is_none());
    }

    #[test]
    fn prerelease_build_sees_final() {
        assert!(parse_release(&json("v0.3.0", false), "0.3.0-rc.1", InstallKind::WinInstaller).unwrap().is_some());
    }

    #[test]
    fn bad_json_is_error() {
        assert!(parse_release("{}", "0.2.0", InstallKind::WinInstaller).is_err());
    }
}
