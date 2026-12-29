//! Project chores, run as `cargo xtask <task>`.
//!
//! * `fetch` downloads the pinned MediaPipe library, the model files and the
//!   test photo into `vendor/`, checking each against a known SHA-256.
//! * `dist` builds the release and assembles `dist/vanishcam/`.
//! * `version` prints the version the next release gets.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};

/// MediaPipe version the bindings in `crates/mediapipe` are written against.
///
/// Not the newest on purpose: from 0.10.35 on the library reports usage to
/// Google with no way to switch it off. See `crates/mediapipe/src/lib.rs`.
const MEDIAPIPE_VERSION: &str = "0.10.33";

/// Byte strings that must not appear in the library. They mark a build that
/// can reach the network: the logging endpoint, or a Windows networking DLL.
const FORBIDDEN_IN_LIBRARY: &[&str] = &[
    "play.googleapis.com",
    "wininet.dll",
    "winhttp.dll",
    "ws2_32.dll",
];

struct Download {
    url: &'static str,
    sha256: &'static str,
    /// Where it goes, relative to `vendor/`.
    dest: &'static str,
}

struct Wheel {
    url: &'static str,
    sha256: &'static str,
    /// Files to take out of the wheel: (path inside it, path under `vendor/`).
    members: &'static [(&'static str, &'static str)],
}

const LINUX_WHEEL: Wheel = Wheel {
    url: "https://files.pythonhosted.org/packages/7b/bc/0695a2af4e35a8cbeaf0957eb2342acc1541ab363f36e8b51018193e05df/mediapipe-0.10.33-py3-none-manylinux_2_28_x86_64.whl",
    sha256: "410e796215d9eb2cf1fdd6aecbf416abab6e74a5eea5572f4b6da94658c764d9",
    members: &[("mediapipe/tasks/c/libmediapipe.so", "mediapipe/libmediapipe.so")],
};

const WINDOWS_WHEEL: Wheel = Wheel {
    url: "https://files.pythonhosted.org/packages/a3/e9/c11a67dfffc2e2d9f9e68e790fc1f1342962669a0d8546c9a479a18c07a2/mediapipe-0.10.33-py3-none-win_amd64.whl",
    sha256: "25c336c1697d51dddde99dd4568f2a22a1ac46f3f28f5a5bf583a4edf55a282d",
    members: &[("mediapipe/tasks/c/libmediapipe.dll", "mediapipe/libmediapipe.dll")],
};

const FILES: &[Download] = &[
    Download {
        url: "https://storage.googleapis.com/mediapipe-models/image_segmenter/selfie_segmenter/float16/1/selfie_segmenter.tflite",
        sha256: "191ac9529ae506ee0beefa6b2c945a172dab9d07d1e802a290a4e4038226658b",
        dest: "models/selfie_segmenter.tflite",
    },
    Download {
        url: "https://storage.googleapis.com/mediapipe-models/hand_landmarker/hand_landmarker/float16/1/hand_landmarker.task",
        sha256: "fbc2a30080c3c557093b5ddfc334698132eb341044ccee322ccf8bcf3607cde1",
        dest: "models/hand_landmarker.task",
    },
    Download {
        url: "https://storage.googleapis.com/mediapipe-models/face_landmarker/face_landmarker/float16/1/face_landmarker.task",
        sha256: "64184e229b263107bc2b804c6625db1341ff2bb731874b0bcc2fe6544e0bc9ff",
        dest: "models/face_landmarker.task",
    },
    // MediaPipe's own sample photo: a person with one hand across the forehead
    // and the other held out. Used by the binding tests.
    Download {
        url: "https://storage.googleapis.com/mediapipe-tasks/hand_landmarker/woman_hands.jpg",
        sha256: "70cbeb38e198c9862202e0979c21a99b40ca980d3e7b250176c85b1636a40f12",
        dest: "test/woman_hands.jpg",
    },
];

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let task = args.next().unwrap_or_default();
    match task.as_str() {
        "fetch" => fetch(),
        "dist" => dist(),
        "version" => version(args.any(|arg| arg == "--dev")),
        _ => {
            eprintln!("usage: cargo xtask <fetch|dist|version>");
            eprintln!("  fetch            download MediaPipe {MEDIAPIPE_VERSION}, the models and the test photo into vendor/");
            eprintln!("  dist             build the release and assemble dist/vanishcam/");
            eprintln!("  version          print the version the next release gets");
            eprintln!("  version --dev    the same, marked as a development build of this commit");
            std::process::exit(2);
        }
    }
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask sits in the workspace")
        .to_path_buf()
}

fn sha256_of(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// Downloads `url` to `dest` unless a file with the right hash is already there.
fn download(url: &str, sha256: &str, dest: &Path) -> Result<()> {
    if dest.exists() && sha256_of(dest)? == sha256 {
        println!("  have   {}", dest.display());
        return Ok(());
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    println!("  fetch  {url}");
    let partial = dest.with_extension("partial");
    // curl ships with Windows 10 and later, and with every Linux and macOS.
    let status = Command::new("curl")
        .args([
            "--location",
            "--fail",
            "--silent",
            "--show-error",
            "--retry",
            "3",
            "--output",
        ])
        .arg(&partial)
        .arg(url)
        .status()
        .context("could not run curl")?;
    if !status.success() {
        let _ = fs::remove_file(&partial);
        bail!("download failed: {url}");
    }
    let got = sha256_of(&partial)?;
    if got != sha256 {
        let _ = fs::remove_file(&partial);
        bail!("{url}\n  has SHA-256 {got}\n  but {sha256} was expected. Not using it.");
    }
    fs::rename(&partial, dest)?;
    Ok(())
}

fn fetch() -> Result<()> {
    let vendor = root().join("vendor");
    let wheel = if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        &WINDOWS_WHEEL
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        &LINUX_WHEEL
    } else {
        bail!("MediaPipe is only pinned for 64-bit Windows and Linux so far");
    };

    println!("MediaPipe {MEDIAPIPE_VERSION}");
    let wanted: Vec<PathBuf> = wheel
        .members
        .iter()
        .map(|(_, dest)| vendor.join(dest))
        .collect();
    let stamp = vendor.join("mediapipe").join(".wheel-sha256");
    let up_to_date = fs::read_to_string(&stamp)
        .map(|s| s.trim() == wheel.sha256)
        .unwrap_or(false)
        && wanted.iter().all(|p| p.exists());
    if up_to_date {
        for path in &wanted {
            println!("  have   {}", path.display());
        }
    } else {
        let archive_path = vendor.join(".cache").join("mediapipe.whl");
        download(wheel.url, wheel.sha256, &archive_path)?;
        let mut archive = zip::ZipArchive::new(fs::File::open(&archive_path)?)
            .context("the wheel is not a zip file")?;
        for (member, dest) in wheel.members {
            let dest = vendor.join(dest);
            fs::create_dir_all(dest.parent().expect("has a parent"))?;
            let mut entry = archive
                .by_name(member)
                .with_context(|| format!("{member} is not in the wheel"))?;
            let mut out = fs::File::create(&dest)?;
            std::io::copy(&mut entry, &mut out)?;
            drop(out);
            println!("  unpack {}", dest.display());
            check_library_is_offline(&dest)?;
        }
        fs::write(&stamp, wheel.sha256)?;
        // The wheel is only needed for unpacking.
        let _ = fs::remove_file(&archive_path);
    }

    println!("Models and test photo");
    for file in FILES {
        download(file.url, file.sha256, &vendor.join(file.dest))?;
    }
    println!("Done. Everything is in {}", vendor.display());
    Ok(())
}

/// Refuses a MediaPipe library that could reach the network.
fn check_library_is_offline(path: &Path) -> Result<()> {
    let bytes = fs::read(path)?.to_ascii_lowercase();
    for marker in FORBIDDEN_IN_LIBRARY {
        if bytes.windows(marker.len()).any(|w| w == marker.as_bytes()) {
            let _ = fs::remove_file(path);
            bail!(
                "{} contains `{marker}`, so this build of MediaPipe can reach the network.\n  VanishCam promises that nothing leaves the PC. Not using it.",
                path.display()
            );
        }
    }
    println!(
        "  check  no networking found in {}",
        path.file_name().unwrap_or_default().to_string_lossy()
    );
    Ok(())
}

fn run(command: &mut Command) -> Result<()> {
    let status = command
        .status()
        .with_context(|| format!("could not run {command:?}"))?;
    if !status.success() {
        bail!("{command:?} failed");
    }
    Ok(())
}

fn dist() -> Result<()> {
    if !cfg!(windows) {
        bail!("`cargo xtask dist` builds the Windows release and only runs on Windows");
    }
    let root = root();
    run(Command::new(env!("CARGO")).current_dir(&root).args([
        "build",
        "--release",
        "--locked",
        "-p",
        "vanishcam",
        "-p",
        "vanishcam-camera-source",
    ]))?;

    let out = root.join("dist").join("vanishcam");
    if out.exists() {
        fs::remove_dir_all(&out)?;
    }
    fs::create_dir_all(&out)?;
    let release = root.join("target").join("release");
    for name in ["vanishcam.exe", "vanishcam_camera.dll"] {
        fs::copy(release.join(name), out.join(name))
            .with_context(|| format!("{name} was not built"))?;
    }
    fs::copy(root.join("LICENSE"), out.join("LICENSE.txt"))?;
    fs::copy(root.join("docs").join("TRY-IT.md"), out.join("README.txt"))?;
    fs::copy(root.join("THIRD-PARTY.md"), out.join("THIRD-PARTY.txt"))?;

    // A picture of each gesture, to open in a browser.
    fs::create_dir_all(out.join("gestures"))?;
    for gesture in ["forehead", "wipe", "poof", "circle", "snap"] {
        let name = format!("{gesture}.svg");
        fs::copy(
            root.join("docs").join("gestures").join(&name),
            out.join("gestures").join(&name),
        )
        .with_context(|| format!("docs/gestures/{name} is missing"))?;
    }

    // The vision library and its models, where `vanishcam.exe` looks for
    // them, with the licence they come under.
    let vendor = root.join("vendor");
    for file in [
        "mediapipe/libmediapipe.dll",
        "models/selfie_segmenter.tflite",
        "models/hand_landmarker.task",
        "models/face_landmarker.task",
    ] {
        let (from, to) = (vendor.join(file), out.join(file));
        fs::create_dir_all(to.parent().expect("has a parent"))?;
        fs::copy(&from, &to).with_context(|| {
            format!(
                "{} is missing. Run `cargo xtask fetch` first.",
                from.display()
            )
        })?;
    }
    check_library_is_offline(&out.join("mediapipe").join("libmediapipe.dll"))?;
    fs::create_dir_all(out.join("licenses"))?;
    fs::copy(
        root.join("licenses").join("MediaPipe-LICENSE.txt"),
        out.join("licenses").join("MediaPipe-LICENSE.txt"),
    )?;
    // The same number `vanishcam --version` prints.
    let built = std::env::var("VANISHCAM_VERSION")
        .ok()
        .filter(|v| !v.is_empty());
    let built = match built {
        Some(version) => version,
        None => base_version(&root)?.to_string(),
    };
    fs::write(out.join("VERSION.txt"), format!("{built}\n"))?;
    println!("Release folder: {}", out.display());
    list_folder(&out, &out)
}

/// Prints every file under `folder` with its size.
fn list_folder(folder: &Path, top: &Path) -> Result<()> {
    let mut entries: Vec<_> = fs::read_dir(folder)?.collect::<std::io::Result<_>>()?;
    entries.sort_by_key(|entry| entry.path());
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            list_folder(&path, top)?;
        } else {
            let shown = path.strip_prefix(top).unwrap_or(&path);
            println!(
                "  {:>10} bytes  {}",
                entry.metadata()?.len(),
                shown.display()
            );
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ versions

/// A release number: major.minor.patch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Version {
    major: u64,
    minor: u64,
    patch: u64,
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl Version {
    /// Reads `1.2.3`, or `v1.2.3` as release tags are written. Anything else,
    /// including a tag with extra words after the number, is not a release.
    fn parse(text: &str) -> Option<Version> {
        let text = text.trim();
        let text = text.strip_prefix('v').unwrap_or(text);
        let mut parts = text.split('.');
        let version = Version {
            major: parts.next()?.parse().ok()?,
            minor: parts.next()?.parse().ok()?,
            patch: parts.next()?.parse().ok()?,
        };
        parts.next().is_none().then_some(version)
    }
}

/// The version the next release gets.
///
/// `base` is the version written in `Cargo.toml`; `released` are the versions
/// that already have a tag. Each release is one patch past the newest release
/// of the same major.minor line. The first release of a line is the base
/// itself. So releases number themselves, and a new line is started by hand,
/// by raising the version in `Cargo.toml`.
fn next_version(base: Version, released: &[Version]) -> Version {
    let newest = released
        .iter()
        .filter(|v| v.major == base.major && v.minor == base.minor)
        .max();
    match newest {
        Some(newest) if *newest >= base => Version {
            patch: newest.patch + 1,
            ..*newest
        },
        _ => base,
    }
}

/// The version written under `[workspace.package]` in the root `Cargo.toml`.
fn base_version(root: &Path) -> Result<Version> {
    let manifest = fs::read_to_string(root.join("Cargo.toml"))?;
    let mut in_section = false;
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_section = line == "[workspace.package]";
        } else if in_section {
            if let Some(value) = line.strip_prefix("version") {
                let value = value
                    .trim_start()
                    .strip_prefix('=')
                    .unwrap_or("")
                    .trim()
                    .trim_matches('"');
                return Version::parse(value).with_context(|| {
                    format!("`{value}` in Cargo.toml is not a version like 1.2.3")
                });
            }
        }
    }
    bail!("Cargo.toml has no version under [workspace.package]")
}

fn git(root: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .context("could not run git")?;
    if !output.status.success() {
        bail!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Prints the next release's version. With `dev`, marks it as a development
/// build of the current commit, for builds that will not be released.
fn version(dev: bool) -> Result<()> {
    let root = root();
    let base = base_version(&root)?;
    let released: Vec<Version> = git(&root, &["tag", "--list", "v*"])?
        .lines()
        .filter_map(Version::parse)
        .collect();
    let next = next_version(base, &released);
    if dev {
        let commit = git(&root, &["rev-parse", "--short=7", "HEAD"])?;
        println!("{next}-dev.{}", commit.trim());
    } else {
        println!("{next}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn versions_and_tags_are_read() {
        assert_eq!(
            v("0.1.0"),
            Version {
                major: 0,
                minor: 1,
                patch: 0
            }
        );
        assert_eq!(
            v("v12.3.45"),
            Version {
                major: 12,
                minor: 3,
                patch: 45
            }
        );
        assert_eq!(
            v(" v1.0.0\n"),
            Version {
                major: 1,
                minor: 0,
                patch: 0
            }
        );
        for not_a_release in [
            "",
            "v1.2",
            "1.2.3.4",
            "v1.2.3-dev.abc",
            "vanishcam",
            "v1.x.0",
        ] {
            assert_eq!(Version::parse(not_a_release), None, "{not_a_release}");
        }
    }

    #[test]
    fn the_first_release_is_the_version_in_cargo_toml() {
        assert_eq!(next_version(v("0.1.0"), &[]), v("0.1.0"));
    }

    #[test]
    fn each_release_is_one_patch_past_the_last() {
        assert_eq!(next_version(v("0.1.0"), &[v("0.1.0")]), v("0.1.1"));
        assert_eq!(
            next_version(v("0.1.0"), &[v("0.1.0"), v("0.1.1"), v("0.1.2")]),
            v("0.1.3")
        );
        // Tags are not listed in order.
        assert_eq!(
            next_version(v("0.1.0"), &[v("0.1.9"), v("0.1.10"), v("0.1.2")]),
            v("0.1.11")
        );
    }

    #[test]
    fn raising_the_version_in_cargo_toml_starts_a_new_line() {
        let released = [v("0.1.0"), v("0.1.7")];
        assert_eq!(next_version(v("0.2.0"), &released), v("0.2.0"));
        assert_eq!(next_version(v("1.0.0"), &released), v("1.0.0"));
        // And releases of other lines are left alone.
        assert_eq!(
            next_version(v("0.2.0"), &[v("0.1.7"), v("0.2.0"), v("0.3.4")]),
            v("0.2.1")
        );
    }

    #[test]
    fn a_base_ahead_of_the_last_release_wins() {
        assert_eq!(next_version(v("0.1.5"), &[v("0.1.2")]), v("0.1.5"));
        assert_eq!(next_version(v("0.1.5"), &[v("0.1.5")]), v("0.1.6"));
    }

    #[test]
    fn the_workspace_version_is_found() {
        assert_eq!(
            base_version(&root()).unwrap().to_string(),
            env!("CARGO_PKG_VERSION")
        );
    }
}
