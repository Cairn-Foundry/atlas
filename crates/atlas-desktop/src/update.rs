// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Updates of the application, from the source the release job built in, or none. Everything here blocks.
//!
//! Neither the address of the updates nor the key that checks them is in the sources: the release
//! job gives them to the compiler. A fork, or a build from the sources, looks for no update rather
//! than for those of another repository.
//!
//! The manifest, the signatures and the packages are those of the Tauri bundler, which packages Atlas.

use std::collections::HashMap;
use std::io::{self, Read};
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use atlas_i18n::tr;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use minisign_verify::{PublicKey, Signature};
use semver::Version;
use serde::Deserialize;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
/// A manifest is a few kilobytes: one that takes longer will not come.
const CHECK_TIMEOUT: Duration = Duration::from_secs(60);
const DOWNLOAD_CHUNK: usize = 64 * 1024;
/// Far above any package of Atlas: what stops a server that never ends its answer.
const LARGEST_PACKAGE: u64 = 1024 * 1024 * 1024;

/// Where this build looks for updates, and the key that signs them.
#[derive(Debug, Clone, Copy)]
pub struct Source {
    endpoint: &'static str,
    public_key: &'static str,
}

impl Source {
    /// None when the release job gave this build no source.
    pub fn of_this_build() -> Option<Self> {
        let given = |value: Option<&'static str>| value.filter(|value| !value.is_empty());
        Some(Self {
            endpoint: given(option_env!("ATLAS_UPDATE_ENDPOINT"))?,
            public_key: given(option_env!("ATLAS_UPDATE_PUBKEY"))?,
        })
    }

    #[cfg(test)]
    pub const fn nowhere() -> Self {
        Self {
            endpoint: "",
            public_key: "",
        }
    }
}

/// The bundler looks for these bytes in the binary and writes the kind of package over them.
#[cfg(not(target_os = "macos"))]
#[used]
static PACKAGE_MARK: [u8; 27] = *b"__TAURI_BUNDLE_TYPE_VAR_UNK";

/// The kind of package this copy was installed by, as the manifest names it: the one that updates it.
#[cfg(not(target_os = "macos"))]
fn package() -> Option<&'static str> {
    // SAFETY: the static is valid and initialised. Read as volatile, since the bundler rewrites it
    // after the compiler has seen its value.
    let mark = unsafe { std::ptr::read_volatile(&raw const PACKAGE_MARK) };
    match &mark[24..] {
        b"NSS" => Some("nsis"),
        b"APP" => Some("appimage"),
        b"DEB" => Some("deb"),
        _ => None,
    }
}

/// The kind of package this copy was installed by, as the manifest names it: the one that updates it.
#[cfg(target_os = "macos")]
fn package() -> Option<&'static str> {
    macos::application().map(|_| "app")
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    version: Version,
    /// Written by the release job next to the version.
    release_page: Option<String>,
    platforms: HashMap<String, Platform>,
}

#[derive(Deserialize)]
struct Platform {
    signature: String,
    url: String,
}

/// A newer version; what changed is on its release page, never in the application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Available {
    pub version: Version,
    pub release_page: Option<String>,
    url: String,
    signature: String,
}

#[cfg(test)]
impl Available {
    pub fn named(version: &str) -> Self {
        Self {
            version: Version::parse(version).expect("a version"),
            release_page: Some("https://example.com/releases".to_owned()),
            url: String::new(),
            signature: String::new(),
        }
    }
}

/// What runs the new version once it is installed.
#[derive(Debug, PartialEq, Eq)]
#[expect(dead_code, reason = "each system restarts its own way only")]
pub enum Restart {
    /// This process starts it when it quits.
    Open(PathBuf),
    /// The installer waits for this process to end, then starts it.
    ByInstaller,
}

fn agent(timeout: Option<Duration>) -> ureq::Agent {
    atlas_link::https::client()
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_global(timeout)
        .build()
        .new_agent()
}

/// The names under which the manifest may hold the package of this copy, the most precise first.
fn platform_keys(package: &str) -> [String; 2] {
    let system = if cfg!(target_os = "macos") {
        "darwin"
    } else {
        std::env::consts::OS
    };
    let machine = format!("{system}-{}", std::env::consts::ARCH);
    [format!("{machine}-{package}"), machine]
}

fn newer_than(current: &Version, mut manifest: Manifest, package: &str) -> Result<Option<Available>> {
    if manifest.version <= *current {
        return Ok(None);
    }
    let keys = platform_keys(package);
    let platform = keys
        .iter()
        .find_map(|key| manifest.platforms.remove(key))
        .ok_or_else(|| {
            anyhow!(tr!(
                "la version {} n'a pas de paquet pour cette machine ({})",
                "version {} has no package for this machine ({})",
                manifest.version,
                keys[0]
            ))
        })?;
    Ok(Some(Available {
        version: manifest.version,
        // The page is opened in the browser of the machine: nothing but a web address goes there.
        release_page: manifest.release_page.filter(|page| page.starts_with("https://")),
        url: platform.url,
        signature: platform.signature,
    }))
}

/// Asks the source for a version newer than this one.
pub fn check(source: Source) -> Result<Option<Available>> {
    let package = package().ok_or_else(|| {
        anyhow!(tr!(
            "cette copie d'Atlas n'a pas été installée par un paquet",
            "this copy of Atlas was not installed by a package"
        ))
    })?;
    let manifest = agent(Some(CHECK_TIMEOUT))
        .get(source.endpoint)
        .header("Accept", "application/json")
        .call()?
        .body_mut()
        .read_to_string()?;
    let current = Version::parse(env!("CARGO_PKG_VERSION"))?;
    newer_than(&current, serde_json::from_str(&manifest)?, package)
}

/// Downloads the package of the update and checks that it is the one that was signed. `on_progress`
/// is told the bytes received and, when the server gives it, the size.
pub fn download(source: Source, update: &Available, on_progress: impl Fn(u64, Option<u64>)) -> Result<Vec<u8>> {
    let response = agent(None)
        .get(&update.url)
        .header("Accept", "application/octet-stream")
        .call()?;
    let total = response.body().content_length();
    let mut reader = response.into_body().into_reader();
    let mut package = Vec::new();
    let mut chunk = vec![0; DOWNLOAD_CHUNK];
    loop {
        let read = match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        };
        package.extend_from_slice(&chunk[..read]);
        ensure!(package.len() as u64 <= LARGEST_PACKAGE, "the package never ends");
        on_progress(package.len() as u64, total);
    }
    verify(&package, &update.signature, source.public_key, &update.version)?;
    Ok(package)
}

/// The signature must hold, and be that of this version: the manifest is not signed, and could
/// announce a new version while it points at an old package.
fn verify(package: &[u8], signature: &str, public_key: &str, version: &Version) -> Result<()> {
    let decoded = |text: &str| anyhow::Ok(String::from_utf8(STANDARD.decode(text.trim())?)?);
    let public_key = PublicKey::decode(&decoded(public_key)?)?;
    let signature = Signature::decode(&decoded(signature)?)?;
    public_key.verify(package, &signature, true).with_context(|| {
        tr!(
            "la signature du paquet n'est pas valide",
            "the signature of the package is not valid"
        )
    })?;
    // Covered by the signature, hence read only once it is verified.
    let signed = signature
        .trusted_comment()
        .split('\t')
        .find_map(|field| field.strip_prefix("version:"))
        .and_then(|signed| Version::parse(signed.trim_start_matches('v')).ok());
    if signed.as_ref() != Some(version) {
        bail!(tr!(
            "le paquet n'a pas été signé pour la version {version}",
            "the package was not signed for version {version}"
        ));
    }
    Ok(())
}

/// Puts the package in place of this copy, which keeps running until it restarts.
pub fn install(package: &[u8]) -> Result<Restart> {
    #[cfg(target_os = "macos")]
    return macos::install(package);
    #[cfg(target_os = "windows")]
    return windows::install(package);
    #[cfg(target_os = "linux")]
    return linux::install(package);
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::{CString, OsStr};
    use std::fs;
    use std::io::{self, Write as _};
    use std::os::unix::ffi::OsStrExt as _;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    use anyhow::{Context as _, Result, bail, ensure};
    use atlas_i18n::tr;

    use super::Restart;

    /// The bundle this process runs from, None for a bare binary.
    pub fn application() -> Option<PathBuf> {
        let binary = std::env::current_exe().ok()?;
        let bundle = binary.ancestors().nth(3)?;
        (bundle.extension() == Some(OsStr::new("app"))).then(|| bundle.to_owned())
    }

    pub fn install(package: &[u8]) -> Result<Restart> {
        let application = application().context("not running from an application bundle")?;
        replace(&application, package)?;
        Ok(Restart::Open(application))
    }

    pub fn replace(application: &Path, package: &[u8]) -> Result<()> {
        // Beside the application when its folder can be written, so that it is moved and not copied.
        let folder = application.parent().context("an application without a folder")?;
        let named = |folder: &Path| tempfile::Builder::new().prefix(".atlas-update-").tempdir_in(folder);
        let staging = named(folder).or_else(|_| named(&std::env::temp_dir()))?;
        let unpacked = unpack(package, staging.path())?;
        let previous = staging.path().join("previous");
        let moved = swap(&unpacked, application).or_else(|error| match error.kind() {
            io::ErrorKind::PermissionDenied | io::ErrorKind::CrossesDevices => Err(error),
            // Not every file system swaps two folders.
            _ => exchange(&unpacked, application, &previous),
        });
        match moved {
            Ok(()) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::PermissionDenied | io::ErrorKind::CrossesDevices
                ) =>
            {
                exchange_as_administrator(&unpacked, application, &previous)?;
            }
            Err(error) => {
                if !application.exists() && previous.exists() {
                    // The only copy left: it must not go away with the staging folder.
                    let kept = staging.keep().join("previous");
                    bail!(tr!(
                        "{error}. La version précédente est dans {}",
                        "{error}. The previous version is in {}",
                        kept.display()
                    ));
                }
                return Err(error.into());
            }
        }
        Ok(())
    }

    /// Unpacks the archive and returns the only application it holds.
    fn unpack(package: &[u8], folder: &Path) -> Result<PathBuf> {
        let mut tar = Command::new("/usr/bin/tar")
            .args(["-xzf", "-", "-C"])
            .arg(folder)
            .stdin(Stdio::piped())
            .spawn()?;
        let written = tar.stdin.take().context("no input")?.write_all(package);
        ensure!(tar.wait()?.success(), "the archive could not be unpacked");
        written?;
        let mut applications = fs::read_dir(folder)?
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension() == Some(OsStr::new("app")));
        match (applications.next(), applications.next()) {
            (Some(application), None) => Ok(application),
            _ => bail!("the archive does not hold one application"),
        }
    }

    /// Exchanges the two folders at once: the application is never missing.
    fn swap(unpacked: &Path, application: &Path) -> io::Result<()> {
        let from = CString::new(unpacked.as_os_str().as_bytes())?;
        let to = CString::new(application.as_os_str().as_bytes())?;
        // SAFETY: both are valid strings ended by a zero, which outlive the call and are only read.
        let result = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_SWAP) };
        if result == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    fn exchange(unpacked: &Path, application: &Path, previous: &Path) -> io::Result<()> {
        fs::rename(application, previous)?;
        fs::rename(unpacked, application).inspect_err(|_| {
            let _ = fs::rename(previous, application);
        })
    }

    fn quoted(path: &Path) -> String {
        format!("'{}'", path.to_string_lossy().replace('\'', r"'\''"))
    }

    /// For an application whose folder belongs to the administrator: macOS asks for the password.
    fn exchange_as_administrator(unpacked: &Path, application: &Path, previous: &Path) -> Result<()> {
        let [unpacked, application, previous] = [unpacked, application, previous].map(quoted);
        let command = format!(
            "/bin/mv -f {application} {previous} && \
             {{ /bin/mv -f {unpacked} {application} || {{ /bin/mv -f {previous} {application}; exit 1; }}; }} && \
             /bin/rm -rf {previous}"
        );
        let script = "on run argv\ndo shell script (item 1 of argv) with administrator privileges\nend run";
        let output = Command::new("/usr/bin/osascript")
            .args(["-e", script, &command])
            .output()?;
        if !output.status.success() {
            bail!(String::from_utf8_lossy(&output.stderr).trim().to_owned());
        }
        Ok(())
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use std::fs;
    use std::process::Command;

    use anyhow::{Result, ensure};

    use super::Restart;

    /// Starts the installer, which replaces the files once this process has ended. Passive, as an
    /// update, then starts the application again.
    const ARGUMENTS: [&str; 3] = ["/P", "/UPDATE", "/R"];

    pub fn install(package: &[u8]) -> Result<Restart> {
        ensure!(package.starts_with(b"MZ"), "the package is not an installer");
        // Kept: the installer runs from there after this process has ended.
        let folder = tempfile::Builder::new().prefix("atlas-update-").tempdir()?.keep();
        let installer = folder.join("atlas-setup.exe");
        fs::write(&installer, package)?;
        Command::new(installer).args(ARGUMENTS).spawn()?;
        Ok(Restart::ByInstaller)
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::fs;
    use std::io::Write as _;
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use anyhow::{Context as _, Result, bail, ensure};
    use atlas_i18n::tr;

    use super::Restart;

    pub fn install(bytes: &[u8]) -> Result<Restart> {
        match super::package() {
            Some("appimage") => {
                let image = std::env::var_os("APPIMAGE").context("not running from an AppImage")?;
                let image = PathBuf::from(image);
                replace_image(&image, bytes)?;
                Ok(Restart::Open(image))
            }
            Some("deb") => {
                // Read first: once the file is replaced, the system says this one was deleted.
                let binary = std::env::current_exe()?;
                install_deb(bytes)?;
                Ok(Restart::Open(binary))
            }
            _ => bail!("this copy was not installed by a package"),
        }
    }

    /// Written beside the image then moved over it: the image is never half written.
    pub fn replace_image(image: &Path, bytes: &[u8]) -> Result<()> {
        ensure!(bytes.starts_with(b"\x7fELF"), "the package is not an AppImage");
        let folder = image.parent().context("an image without a folder")?;
        let mut staged = tempfile::Builder::new().prefix(".atlas-update-").tempfile_in(folder)?;
        staged.write_all(bytes)?;
        let mode = fs::metadata(image)?.permissions().mode();
        staged.as_file().set_permissions(fs::Permissions::from_mode(mode))?;
        staged.persist(image)?;
        Ok(())
    }

    /// The package manager asks for the password itself: Atlas never sees it.
    fn install_deb(bytes: &[u8]) -> Result<()> {
        ensure!(bytes.starts_with(b"!<arch>\n"), "the package is not a deb");
        let folder = tempfile::tempdir()?;
        let package = folder.path().join("atlas.deb");
        fs::write(&package, bytes)?;
        let status = Command::new("pkexec")
            .args(["dpkg", "-i"])
            .arg(&package)
            .status()
            .with_context(|| {
                tr!(
                    "pkexec est introuvable : installez le paquet depuis la page de la version",
                    "pkexec was not found: install the package from the release page"
                )
            })?;
        if !status.success() {
            bail!(tr!(
                "dpkg n'a pas installé le paquet ({status})",
                "dpkg did not install the package ({status})"
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Signed by the Tauri CLI for version 1.3.0, with a key made for this test.
    const PACKAGE: &[u8] = b"a package of Atlas\n";
    const PUBLIC_KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDAxMjRDNzI3OTY2NUU4NDAKUldSQTZHV1dKOGNrQVN0V1AvMGV1cUxuVkRRU2Urdm13ZEcyOGdsaTQzVW8vdVMvdkpWL2tGMEIK";
    const SIGNATURE: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVSQTZHV1dKOGNrQVpuMnVIRDdSdFAwaUI3Z2JkQUppcis0VGtoNnJzdVBUd1BjenRQMkF4bENIdk1QZDc5RU9PWTZkTm5KSlRaSGdyTlRWOExwVkgrL2g2SXlzUVpFZVFFPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk3Nzc5MTg2CWZpbGU6cGFja2FnZS50eHQJdmVyc2lvbjoxLjMuMApxdjEzK0xXZGRNeEtGM1FlZVRUSmNqWFREOGFBR0Jybk1tenNoUktlT0E4MUZyVkVTc3llTExlcmNpaHpNd0JDQVFMOEJmQXFtOHNxa0lyT3RGNkdDZz09Cg==";

    fn manifest(version: &str, keys: &[String]) -> Manifest {
        let platforms: serde_json::Map<_, _> = keys
            .iter()
            .map(|key| {
                let platform = json!({ "signature": "signature", "url": format!("https://example.com/{key}") });
                (key.clone(), platform)
            })
            .collect();
        let page = "https://example.com/releases/tag/v1.3.0";
        serde_json::from_value(json!({ "version": version, "releasePage": page, "platforms": platforms }))
            .expect("a manifest")
    }

    fn version(text: &str) -> Version {
        Version::parse(text).expect("a version")
    }

    #[test]
    fn only_a_newer_version_is_an_update() {
        let keys = platform_keys("app");
        for (current, announced, is_newer) in [
            ("1.2.0", "1.3.0", true),
            ("1.2.0", "1.2.0", false),
            ("1.2.0", "1.1.9", false),
            ("1.3.0-beta.9", "1.3.0-beta.10", true),
            ("1.3.0-beta.1", "1.3.0", true),
        ] {
            let found = newer_than(&version(current), manifest(announced, &keys), "app").expect("a check");
            assert_eq!(found.is_some(), is_newer, "{current} -> {announced}");
        }
    }

    #[test]
    fn an_update_comes_in_the_package_this_copy_was_installed_with() {
        let [precise, machine] = platform_keys("deb");
        let both = manifest("1.3.0", &[precise.clone(), machine.clone()]);
        let found = newer_than(&version("1.2.0"), both, "deb").expect("a check");
        assert_eq!(found.expect("an update").url, format!("https://example.com/{precise}"));
        let general = manifest("1.3.0", std::slice::from_ref(&machine));
        let found = newer_than(&version("1.2.0"), general, "deb").expect("a check");
        assert_eq!(found.expect("an update").url, format!("https://example.com/{machine}"));
        assert!(newer_than(&version("1.2.0"), manifest("1.3.0", &[]), "deb").is_err());
    }

    #[test]
    fn a_release_page_that_is_no_web_address_is_dropped() {
        let mut manifest = manifest("1.3.0", &platform_keys("app"));
        manifest.release_page = Some("file:///etc/passwd".to_owned());
        let found = newer_than(&version("1.2.0"), manifest, "app").expect("a check");
        assert_eq!(found.expect("an update").release_page, None);
    }

    #[test]
    fn a_package_is_taken_only_as_it_was_signed_and_for_its_version() {
        let signed = version("1.3.0");
        assert!(verify(PACKAGE, SIGNATURE, PUBLIC_KEY, &signed).is_ok());
        assert!(verify(b"another package\n", SIGNATURE, PUBLIC_KEY, &signed).is_err());
        assert!(verify(PACKAGE, SIGNATURE, PUBLIC_KEY, &version("1.4.0")).is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_application_is_replaced_and_nothing_else_is_left() {
        let folder = tempfile::tempdir().expect("a folder");
        let write = |name: &str, content: &str| {
            let contents = folder.path().join(name).join("Contents");
            std::fs::create_dir_all(&contents).expect("a bundle");
            std::fs::write(contents.join("version"), content).expect("a file");
        };
        write("Atlas.app", "new");
        let packed = std::process::Command::new("/usr/bin/tar")
            .args(["-czf", "-", "-C"])
            .arg(folder.path())
            .arg("Atlas.app")
            .output()
            .expect("an archive");
        std::fs::rename(folder.path().join("Atlas.app"), folder.path().join("Atlas (Beta).app")).expect("a move");
        write("Atlas (Beta).app", "old");
        let application = folder.path().join("Atlas (Beta).app");

        assert!(macos::replace(&application, b"not an archive").is_err());
        let version = || std::fs::read_to_string(application.join("Contents/version")).expect("a file");
        assert_eq!(version(), "old");
        macos::replace(&application, &packed.stdout).expect("a replacement");
        assert_eq!(version(), "new");
        assert_eq!(std::fs::read_dir(folder.path()).expect("a folder").count(), 1);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_image_is_replaced_and_stays_executable() {
        use std::os::unix::fs::PermissionsExt as _;
        let folder = tempfile::tempdir().expect("a folder");
        let image = folder.path().join("Atlas.AppImage");
        std::fs::write(&image, "old").expect("a file");
        std::fs::set_permissions(&image, std::fs::Permissions::from_mode(0o755)).expect("a mode");
        assert!(linux::replace_image(&image, b"not an image").is_err());
        linux::replace_image(&image, b"\x7fELF new").expect("a replacement");
        assert_eq!(std::fs::read(&image).expect("a file"), b"\x7fELF new");
        let mode = std::fs::metadata(&image).expect("a file").permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
    }
}
