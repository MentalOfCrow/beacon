//! Looking for a newer Beacon on GitHub, and putting it in place.
//!
//! * **The check** is one request for the public JSON of the latest
//!   release of [`REPO`]: no identifiers, nothing about the machine but
//!   the version in the user agent. It runs once a day while
//!   `[updates] check` is on, and when asked for from the palette.
//! * **Nothing is downloaded** until "Update Beacon" is chosen.
//! * **A download is used only when its SHA-256 matches** the release's
//!   checksum list (`SHA256SUMS-<system>.txt`) and the digest GitHub
//!   gives for the file: every one of the two that exists must agree,
//!   and at least one must exist.
//! * **How it is put in place** depends on how this copy was installed
//!   ([`Install`]): a copy in a folder of the user's own (the Windows zip,
//!   the Linux tarball or `cargo xtask install`, the macOS app) has its
//!   files swapped for the new ones; a copy the Windows installer put in
//!   place runs the next installer once Beacon has closed; one a package
//!   manager owns, or one built from source, is left alone, and the user
//!   is told how to update it.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use sha2::{Digest, Sha256};

/// Where releases are published.
pub const REPO: &str = "ulaas/beacon";
/// This build's version.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// How often the check runs by itself.
pub const DAY: Duration = Duration::from_secs(24 * 3600);
/// The largest release JSON and checksum list accepted.
const MAX_JSON: u64 = 4 << 20;
/// The largest download accepted.
const MAX_ASSET: u64 = 512 << 20;
/// File beside the config file that remembers when the last check ran.
const STAMP: &str = "update-check";
/// File the Windows installer puts beside beacon.exe, saying it did.
pub const MSI_MARK: &str = "installed-by-msi";

// ------------------------------------------------------------- versions

/// A version as `MAJOR.MINOR.PATCH[-pre]`, with an optional leading `v`.
/// Build metadata after `+` is ignored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Vec<String>,
}

impl Version {
    pub fn parse(text: &str) -> Option<Version> {
        let text = text.trim();
        let text = text.strip_prefix(['v', 'V']).unwrap_or(text);
        let text = text.split('+').next()?;
        let (core, pre) = match text.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (text, None),
        };
        let number = |part: &str| (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())).then(|| part.parse().ok()).flatten();
        let mut parts = core.split('.');
        let major = number(parts.next()?)?;
        let minor = number(parts.next()?)?;
        let patch = number(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }
        let pre: Vec<String> = match pre {
            Some(pre) => pre.split('.').map(str::to_string).collect(),
            None => Vec::new(),
        };
        if pre.iter().any(|id| id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')) {
            return None;
        }
        Some(Version { major, minor, patch, pre })
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch)).then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
            (true, true) => Ordering::Equal,
            // A release comes after each of its pre-releases.
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => {
                for (a, b) in self.pre.iter().zip(&other.pre) {
                    let order = match (a.parse::<u64>(), b.parse::<u64>()) {
                        (Ok(x), Ok(y)) => x.cmp(&y),
                        (Ok(_), Err(_)) => Ordering::Less,
                        (Err(_), Ok(_)) => Ordering::Greater,
                        (Err(_), Err(_)) => a.cmp(b),
                    };
                    if order != Ordering::Equal {
                        return order;
                    }
                }
                self.pre.len().cmp(&other.pre.len())
            }
        })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if !self.pre.is_empty() {
            write!(f, "-{}", self.pre.join("."))?;
        }
        Ok(())
    }
}

// ------------------------------------------------------------- releases

/// A release, as GitHub describes it.
#[derive(Clone, Debug)]
pub struct Release {
    pub version: Version,
    /// The release's page, for reading what changed and for downloading by hand.
    pub page: String,
    pub assets: Vec<Asset>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
    /// The SHA-256 GitHub computed when the file was uploaded, if it says.
    pub sha256: Option<String>,
}

/// Read a release from GitHub's JSON for it. Drafts are not releases.
pub fn parse_release(json: &str) -> Result<Release, String> {
    let value: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("GitHub's answer could not be read: {e}"))?;
    if value["draft"].as_bool() == Some(true) {
        return Err("the latest release is a draft".into());
    }
    let tag = value["tag_name"].as_str().ok_or("GitHub's answer names no release")?;
    let version = Version::parse(tag).ok_or_else(|| format!("the release {tag} has no version Beacon understands"))?;
    let page = value["html_url"].as_str().filter(|url| url.starts_with("https://github.com/")).map_or_else(|| format!("https://github.com/{REPO}/releases/latest"), str::to_string);
    let assets = value["assets"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|a| {
                    let url = a["browser_download_url"].as_str()?;
                    Some(Asset {
                        name: a["name"].as_str()?.to_string(),
                        url: url.starts_with("https://").then(|| url.to_string())?,
                        size: a["size"].as_u64().unwrap_or(0),
                        sha256: a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).filter(|h| is_sha256(h)).map(str::to_ascii_lowercase),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Release { version, page, assets })
}

fn agent() -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig};
    // ring rather than aws-lc: no C toolchain beyond Zig's. Its lack of
    // post-quantum key exchange does not matter for public release files,
    // which are checked against their SHA-256 anyway.
    #[allow(deprecated)]
    let crypto = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    ureq::Agent::config_builder()
        .user_agent(format!("Beacon/{CURRENT}"))
        .timeout_global(Some(Duration::from_secs(60)))
        .https_only(true)
        .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).unversioned_rustls_crypto_provider(crypto).build())
        .build()
        .new_agent()
}

fn get_text(agent: &ureq::Agent, url: &str) -> Result<String, String> {
    let mut answer = agent.get(url).header("Accept", "application/vnd.github+json").call().map_err(|e| describe(&e))?;
    answer.body_mut().with_config().limit(MAX_JSON).read_to_string().map_err(|e| describe(&e))
}

fn describe(e: &ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(404) => "GitHub has no release of Beacon yet".into(),
        ureq::Error::StatusCode(403 | 429) => "GitHub is not answering just now; try again later".into(),
        ureq::Error::StatusCode(code) => format!("GitHub answered {code}"),
        ureq::Error::Io(e) => e.to_string(),
        other => other.to_string(),
    }
}

/// The latest release, if it is newer than this build.
pub fn check() -> Result<Option<Release>, String> {
    let json = get_text(&agent(), &format!("https://api.github.com/repos/{REPO}/releases/latest"))?;
    let release = parse_release(&json)?;
    let current = Version::parse(CURRENT).expect("the crate's version is one");
    Ok((release.version > current).then_some(release))
}

/// Whether a day has passed since the last check, remembered in `dir`.
pub fn due(dir: &Path) -> bool {
    std::fs::metadata(dir.join(STAMP)).and_then(|m| m.modified()).ok().and_then(|at| SystemTime::now().duration_since(at).ok()).is_none_or(|age| age >= DAY)
}

/// Remember in `dir` that a check ran now.
pub fn stamp(dir: &Path) {
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(dir.join(STAMP), CURRENT);
}

// ------------------------------------------------------------- this copy

/// How this copy of Beacon was installed, which decides how it is updated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Install {
    /// beacon.exe in a folder of its own, from the zip: swapped in place.
    WindowsFolder(PathBuf),
    /// Put in place by the Windows installer, which runs again.
    WindowsInstaller(PathBuf),
    /// bin/beacon from the tarball, or where `cargo xtask install` put
    /// it: swapped in place.
    LinuxFolder(PathBuf),
    /// Beacon.app, in a folder the user can write to: swapped whole.
    MacApp(PathBuf),
    /// Somewhere Beacon cannot or should not change by itself; how to
    /// update it instead.
    Elsewhere(String),
}

/// How the program at `exe` was installed.
pub fn install_kind(exe: &Path) -> Install {
    let text = exe.to_string_lossy().replace('\\', "/");
    if text.contains("/target/debug/") || text.contains("/target/release/") || text.contains("/target/x86_64") || text.contains("/target/aarch64") {
        return Install::Elsewhere("This Beacon was built from source: pull the latest changes and build it again.".into());
    }
    let Some(dir) = exe.parent() else { return Install::Elsewhere(manual()) };
    if cfg!(target_os = "macos") {
        // .../Beacon.app/Contents/MacOS/beacon
        let app = dir.parent().and_then(Path::parent).filter(|app| app.extension().is_some_and(|e| e.eq_ignore_ascii_case("app")));
        return match app {
            Some(app) if app.parent().is_some_and(writable) => Install::MacApp(app.to_path_buf()),
            Some(_) => Install::Elsewhere("Beacon.app is in a folder Beacon cannot write to: download the new disk image and drag Beacon to Applications again.".into()),
            None => Install::Elsewhere(manual()),
        };
    }
    if cfg!(windows) {
        if dir.join(MSI_MARK).exists() {
            return Install::WindowsInstaller(exe.to_path_buf());
        }
        return if writable(dir) { Install::WindowsFolder(exe.to_path_buf()) } else { Install::Elsewhere("Beacon is in a folder it cannot write to: download the new version and put it there yourself.".into()) };
    }
    if text.starts_with("/usr/") && !text.starts_with("/usr/local/") {
        return Install::Elsewhere("Your system's package manager installed Beacon: update it with the .deb or .rpm of the new release.".into());
    }
    if writable(dir) { Install::LinuxFolder(exe.to_path_buf()) } else { Install::Elsewhere(manual()) }
}

fn manual() -> String {
    "Beacon cannot update this copy by itself: download the new version from the release page.".into()
}

/// Whether files can be made in `dir`.
fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".beacon-write-{}", std::process::id()));
    match std::fs::File::create(&probe) {
        Ok(_) => {
            let _ = std::fs::remove_file(probe);
            true
        }
        Err(_) => false,
    }
}

/// The release file for this kind of install, and the checksum list
/// that has its SHA-256.
pub fn asset_names(kind: &Install, version: &Version) -> Option<(String, &'static str)> {
    Some(match kind {
        Install::WindowsFolder(_) => (format!("beacon-{version}-windows-x64.zip"), "SHA256SUMS-windows.txt"),
        Install::WindowsInstaller(_) => (format!("beacon-{version}-windows-x64.msi"), "SHA256SUMS-windows.txt"),
        Install::LinuxFolder(_) => (format!("beacon-{version}-linux-x86_64.tar.gz"), "SHA256SUMS-linux.txt"),
        Install::MacApp(_) => (format!("beacon-{version}-macos-arm64.tar.gz"), "SHA256SUMS-macos.txt"),
        Install::Elsewhere(_) => return None,
    })
}

// ------------------------------------------------------------- downloading

fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The SHA-256 a checksum list (`<hex>  <name>` lines) gives for `name`.
pub fn sum_for(list: &str, name: &str) -> Option<String> {
    list.lines().find_map(|line| {
        let (hash, file) = line.trim().split_once(char::is_whitespace)?;
        let file = file.trim_start().trim_start_matches('*');
        (file == name && is_sha256(hash)).then(|| hash.to_ascii_lowercase())
    })
}

/// What the file must hash to: the checksum list's word and GitHub's,
/// which must agree; at least one of them must be there.
pub fn expected(listed: Option<String>, github: Option<String>) -> Result<String, String> {
    match (listed, github) {
        (Some(a), Some(b)) if a != b => Err("the release's checksums disagree with each other: not installing it".into()),
        (Some(a), _) | (None, Some(a)) => Ok(a),
        (None, None) => Err("the release gives no checksum for its file: not installing it".into()),
    }
}

/// Download the file this copy needs into `dir`, check it, and return
/// where it is.
fn download(release: &Release, kind: &Install, dir: &Path) -> Result<PathBuf, String> {
    let (name, list) = asset_names(kind, &release.version).ok_or("this copy cannot be updated by Beacon")?;
    let asset = release.assets.iter().find(|a| a.name == name).ok_or_else(|| format!("the release has no {name}"))?;
    if asset.size > MAX_ASSET {
        return Err(format!("{name} is larger than Beacon accepts"));
    }
    let agent = agent();
    let listed = match release.assets.iter().find(|a| a.name == list) {
        Some(sums) => Some(sum_for(&get_text(&agent, &sums.url)?, &name).ok_or_else(|| format!("{list} does not list {name}"))?),
        None => None,
    };
    let want = expected(listed, asset.sha256.clone())?;

    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = dir.join(&name);
    let mut answer = agent.get(&asset.url).call().map_err(|e| describe(&e))?;
    let mut reader = answer.body_mut().with_config().limit(MAX_ASSET).reader();
    let mut file = std::fs::File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0; 1 << 16];
    loop {
        let n = reader.read(&mut buf).map_err(|e| format!("the download stopped: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        std::io::Write::write_all(&mut file, &buf[..n]).map_err(|e| e.to_string())?;
    }
    drop(file);
    let got: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if got != want {
        let _ = std::fs::remove_file(&path);
        return Err(format!("{name} is not the file the release lists (its SHA-256 differs): not installing it"));
    }
    Ok(path)
}

// ------------------------------------------------------------- installing

/// What is left to do once the files are in place.
#[derive(Debug)]
pub enum Next {
    /// Start this program, the new version, and close.
    Restart(PathBuf),
    /// Close, and leave it to a helper that runs the installer and then
    /// starts Beacon again.
    Helper(std::process::Command),
}

/// Download the release, check it and put it in place for `kind`.
pub fn install(release: &Release, kind: &Install) -> Result<Next, String> {
    match kind {
        Install::Elsewhere(how) => Err(how.clone()),
        Install::LinuxFolder(exe) => {
            let dir = exe.parent().ok_or("no folder")?;
            let file = download(release, kind, &std::env::temp_dir().join("beacon-update"))?;
            let bytes = from_tarball(&file, |path| path.ends_with("bin/beacon"))?;
            let _ = std::fs::remove_file(&file);
            swap_file(exe, dir, &bytes)?;
            Ok(Next::Restart(exe.clone()))
        }
        Install::WindowsFolder(exe) => {
            let dir = exe.parent().ok_or("no folder")?;
            let file = download(release, kind, &std::env::temp_dir().join("beacon-update"))?;
            let bytes = from_zip(&file, "beacon.exe")?;
            let _ = std::fs::remove_file(&file);
            swap_file(exe, dir, &bytes)?;
            Ok(Next::Restart(exe.clone()))
        }
        Install::MacApp(app) => {
            let file = download(release, kind, &std::env::temp_dir().join("beacon-update"))?;
            let parent = app.parent().ok_or("no folder")?;
            let unpacked = parent.join(format!(".beacon-update-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&unpacked);
            unpack_tarball(&file, &unpacked)?;
            let _ = std::fs::remove_file(&file);
            let fresh = unpacked.join("Beacon.app");
            if !fresh.join("Contents/MacOS/beacon").is_file() {
                let _ = std::fs::remove_dir_all(&unpacked);
                return Err("the release's archive holds no Beacon.app".into());
            }
            let old = parent.join(format!(".Beacon-old-{}.app", std::process::id()));
            std::fs::rename(app, &old).map_err(|e| format!("could not move the old Beacon.app aside: {e}"))?;
            if let Err(e) = std::fs::rename(&fresh, app) {
                let _ = std::fs::rename(&old, app);
                let _ = std::fs::remove_dir_all(&unpacked);
                return Err(format!("could not put the new Beacon.app in place: {e}"));
            }
            let _ = std::fs::remove_dir_all(&old);
            let _ = std::fs::remove_dir_all(&unpacked);
            Ok(Next::Restart(app.join("Contents/MacOS/beacon")))
        }
        Install::WindowsInstaller(exe) => {
            let dir = std::env::temp_dir().join("beacon-update");
            let msi = download(release, kind, &dir)?;
            // The helper is a copy of this program outside the install
            // folder, so the installer can replace beacon.exe.
            let helper = dir.join("beacon-update-helper.exe");
            std::fs::copy(exe, &helper).map_err(|e| format!("could not make the update helper: {e}"))?;
            let mut command = std::process::Command::new(helper);
            command.arg("--finish-update").arg(&msi).arg("--wait-pid").arg(std::process::id().to_string()).arg("--then").arg(exe);
            Ok(Next::Helper(command))
        }
    }
}

/// The contents of the first file in a .tar.gz whose path `wanted` takes.
fn from_tarball(file: &Path, wanted: impl Fn(&Path) -> bool) -> Result<Vec<u8>, String> {
    let open = std::fs::File::open(file).map_err(|e| e.to_string())?;
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(open));
    for entry in archive.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path().map_err(|e| e.to_string())?.into_owned();
        if entry.header().entry_type().is_file() && wanted(&path) {
            let mut bytes = Vec::new();
            entry.by_ref().take(MAX_ASSET).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            return Ok(bytes);
        }
    }
    Err("the release's archive holds no beacon program".into())
}

/// Unpack a .tar.gz into `dir`, refusing paths that leave it.
fn unpack_tarball(file: &Path, dir: &Path) -> Result<(), String> {
    let open = std::fs::File::open(file).map_err(|e| e.to_string())?;
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(open));
    archive.set_preserve_permissions(true);
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    for entry in archive.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        // unpack_in refuses absolute paths and `..`.
        if !entry.unpack_in(dir).map_err(|e| e.to_string())? {
            return Err("the release's archive has a path outside itself".into());
        }
    }
    Ok(())
}

/// The contents of the file called `name` in a zip, in whatever folder.
fn from_zip(file: &Path, name: &str) -> Result<Vec<u8>, String> {
    let open = std::fs::File::open(file).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(open).map_err(|e| e.to_string())?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        if entry.is_file() && entry.name().is_ok_and(|n| n.rsplit('/').next() == Some(name)) {
            let mut bytes = Vec::new();
            entry.by_ref().take(MAX_ASSET).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            return Ok(bytes);
        }
    }
    Err(format!("the release's archive holds no {name}"))
}

/// Put `bytes` where `exe` is. The running program is moved aside first
/// (Windows will not overwrite a program that runs, but lets it be
/// renamed), and put back if the new one cannot be written.
fn swap_file(exe: &Path, dir: &Path, bytes: &[u8]) -> Result<(), String> {
    let name = exe.file_name().ok_or("no file name")?.to_string_lossy().into_owned();
    let fresh = dir.join(format!(".{name}.new"));
    std::fs::write(&fresh, bytes).map_err(|e| format!("could not write the new version: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fresh, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    }
    if cfg!(windows) {
        let old = dir.join(format!("{name}.old"));
        let _ = std::fs::remove_file(&old);
        std::fs::rename(exe, &old).map_err(|e| format!("could not move the running version aside: {e}"))?;
        if let Err(e) = std::fs::rename(&fresh, exe) {
            let _ = std::fs::rename(&old, exe);
            let _ = std::fs::remove_file(&fresh);
            return Err(format!("could not put the new version in place: {e}"));
        }
    } else if let Err(e) = std::fs::rename(&fresh, exe) {
        // A rename over a program that runs is allowed: the running one
        // keeps its copy until it ends.
        let _ = std::fs::remove_file(&fresh);
        return Err(format!("could not put the new version in place: {e}"));
    }
    Ok(())
}

/// Remove what an earlier update left beside `exe`: the version it
/// replaced, which was still running then.
pub fn tidy(exe: &Path) {
    if let (Some(dir), Some(name)) = (exe.parent(), exe.file_name()) {
        let _ = std::fs::remove_file(dir.join(format!("{}.old", name.to_string_lossy())));
    }
}

/// `beacon --finish-update <msi> --wait-pid <pid> --then <exe>`: wait for
/// the window that asked to close, run the installer with a progress bar
/// and nothing to answer, and start the new Beacon.
pub fn finish(args: &[String]) -> i32 {
    let get = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned();
    let (Some(msi), Some(then)) = (get("--finish-update"), get("--then")) else { return 2 };
    if let Some(pid) = get("--wait-pid").and_then(|p| p.parse::<u32>().ok()) {
        wait_for(pid);
    }
    let status = std::process::Command::new("msiexec").args(["/i", &msi, "/passive", "/norestart"]).status();
    let _ = std::fs::remove_file(&msi);
    let _ = std::process::Command::new(then).spawn();
    match status {
        Ok(s) if s.success() => 0,
        _ => 1,
    }
}

/// Wait up to a minute for the process `pid` to end.
#[cfg(windows)]
fn wait_for(pid: u32) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
    // SAFETY: the handle is checked before use and closed after.
    unsafe {
        let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if !handle.is_null() {
            WaitForSingleObject(handle, 60_000);
            CloseHandle(handle);
        }
    }
}

#[cfg(not(windows))]
fn wait_for(_pid: u32) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn versions_order() {
        assert!(v("0.4.27") > v("0.4.26"));
        assert!(v("v0.5.0") > v("0.4.99"));
        assert!(v("1.0.0") > v("1.0.0-rc.2"));
        assert!(v("1.0.0-rc.10") > v("1.0.0-rc.2"));
        assert!(v("1.0.0-beta") > v("1.0.0-alpha.1"));
        assert_eq!(v("1.2.3+build.5"), v("1.2.3"));
        assert_eq!(v("v1.2.3-rc.1").to_string(), "1.2.3-rc.1");
        for bad in ["", "1", "1.2", "1.2.3.4", "1.x.3", "1.2.3-", "1.2.3-a..b", "-1.2.3"] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
        assert!(Version::parse(CURRENT).is_some());
    }

    #[test]
    fn reads_a_release() {
        let json = r#"{"tag_name":"v0.5.0","draft":false,"html_url":"https://github.com/ulaas/beacon/releases/tag/v0.5.0","assets":[
            {"name":"beacon-0.5.0-linux-x86_64.tar.gz","size":10,"browser_download_url":"https://github.com/x/a.tar.gz","digest":"sha256:AB12000000000000000000000000000000000000000000000000000000000000"},
            {"name":"SHA256SUMS-linux.txt","size":1,"browser_download_url":"https://github.com/x/sums"},
            {"name":"insecure","size":1,"browser_download_url":"http://example.com/x"}]}"#;
        let r = parse_release(json).unwrap();
        assert_eq!(r.version, v("0.5.0"));
        assert_eq!(r.page, "https://github.com/ulaas/beacon/releases/tag/v0.5.0");
        assert_eq!(r.assets.len(), 2, "plain http is never used");
        assert_eq!(r.assets[0].sha256.as_deref(), Some("ab12000000000000000000000000000000000000000000000000000000000000"));
        assert_eq!(r.assets[1].sha256, None);
        assert!(parse_release(r#"{"tag_name":"v1.0.0","draft":true}"#).is_err());
        assert!(parse_release(r#"{"tag_name":"nightly"}"#).is_err());
    }

    #[test]
    fn checksums() {
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        let list = format!("{a}  beacon-1.0.0-linux-x86_64.tar.gz\n{b} *beacon_1.0.0_amd64.deb\n");
        assert_eq!(sum_for(&list, "beacon-1.0.0-linux-x86_64.tar.gz"), Some(a.clone()));
        assert_eq!(sum_for(&list, "beacon_1.0.0_amd64.deb"), Some(b.clone()));
        assert_eq!(sum_for(&list, "other"), None);
        assert_eq!(expected(Some(a.clone()), Some(a.clone())), Ok(a.clone()));
        assert_eq!(expected(None, Some(b.clone())), Ok(b.clone()));
        assert_eq!(expected(Some(a.clone()), None), Ok(a.clone()));
        assert!(expected(Some(a), Some(b)).is_err());
        assert!(expected(None, None).is_err());
    }

    #[test]
    fn names_the_file_for_each_install() {
        let version = v("1.2.3");
        let names = |kind| asset_names(&kind, &version).map(|(n, l)| (n, l.to_string()));
        assert_eq!(names(Install::LinuxFolder("/x".into())), Some(("beacon-1.2.3-linux-x86_64.tar.gz".into(), "SHA256SUMS-linux.txt".into())));
        assert_eq!(names(Install::WindowsInstaller("x".into())), Some(("beacon-1.2.3-windows-x64.msi".into(), "SHA256SUMS-windows.txt".into())));
        assert_eq!(names(Install::WindowsFolder("x".into())), Some(("beacon-1.2.3-windows-x64.zip".into(), "SHA256SUMS-windows.txt".into())));
        assert_eq!(names(Install::MacApp("x".into())), Some(("beacon-1.2.3-macos-arm64.tar.gz".into(), "SHA256SUMS-macos.txt".into())));
        assert_eq!(names(Install::Elsewhere(String::new())), None);
    }

    #[test]
    fn builds_from_source_are_left_alone() {
        assert!(matches!(install_kind(Path::new("/home/me/beacon/target/release/beacon")), Install::Elsewhere(_)));
        #[cfg(target_os = "linux")]
        assert!(matches!(install_kind(Path::new("/usr/bin/beacon")), Install::Elsewhere(_)));
    }

    #[test]
    fn swaps_a_program_and_reads_archives() {
        let dir = std::env::temp_dir().join(format!("beacon-update-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("pkg/bin")).unwrap();
        let exe = dir.join("beacon");
        std::fs::write(&exe, b"old").unwrap();
        // A tarball as the release has it.
        std::fs::write(dir.join("pkg/bin/beacon"), b"new").unwrap();
        let tarball = dir.join("a.tar.gz");
        {
            let gz = flate2::write::GzEncoder::new(std::fs::File::create(&tarball).unwrap(), flate2::Compression::fast());
            let mut builder = tar::Builder::new(gz);
            builder.append_dir_all("beacon-1.0.0-linux-x86_64", dir.join("pkg")).unwrap();
            builder.into_inner().unwrap().finish().unwrap();
        }
        let bytes = from_tarball(&tarball, |p| p.ends_with("bin/beacon")).unwrap();
        assert_eq!(bytes, b"new");
        swap_file(&exe, &dir, &bytes).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert!(!dir.join(".beacon.new").exists());
        // The whole tree, for the macOS app.
        unpack_tarball(&tarball, &dir.join("out")).unwrap();
        assert!(dir.join("out/beacon-1.0.0-linux-x86_64/bin/beacon").is_file());
        // A zip as the Windows release has it.
        let zipped = dir.join("a.zip");
        {
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&zipped).unwrap());
            zip.start_file("beacon-1.0.0-windows-x64/beacon.exe", zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut zip, b"exe").unwrap();
            zip.finish().unwrap();
        }
        assert_eq!(from_zip(&zipped, "beacon.exe").unwrap(), b"exe");
        assert!(from_zip(&zipped, "other.exe").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
