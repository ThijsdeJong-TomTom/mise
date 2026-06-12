//! Source-formula fallback: building from source means evaluating the
//! formula's Ruby, which only Homebrew itself can do. When a formula has no
//! bottle this machine can pour, mise delegates that one install to a real
//! `brew` executable — bottles are still always poured natively.

use std::path::{Path, PathBuf};

use super::api::Formula;
use super::prefix;
use super::tag;
use crate::cmd::CmdLineRunner;
use crate::result::Result;
use crate::ui::progress_report::SingleReport;

/// does this formula have a bottle that can be poured on this machine?
pub fn has_bottle(formula: &Formula) -> bool {
    formula
        .bottle_files()
        .and_then(|files| tag::select(files))
        .is_some()
}

/// why `has_bottle` is false, for error/dry-run output
pub fn missing_bottle_reason(formula: &Formula) -> String {
    match formula.bottle_files() {
        Some(files) if !files.is_empty() => {
            let mut tags: Vec<String> = files.keys().cloned().collect();
            tags.sort();
            format!("bottles exist only for: {}", tags.join(", "))
        }
        _ => "source-only formula, no bottles".to_string(),
    }
}

/// A `brew` executable able to build formulae into the canonical prefix: a
/// real Homebrew living at the prefix, or a `brew` on PATH. brew derives its
/// prefix from its own install location (the HOMEBREW_PREFIX env var cannot
/// redirect it), so a brew rooted elsewhere would install kegs where mise
/// never looks — candidates are verified via `brew --prefix` and rejected
/// when their prefix is not the canonical one.
pub fn brew_bin() -> Option<PathBuf> {
    let want = prefix::prefix();
    let mut candidates = vec![want.join("bin").join("brew")];
    if let Some(on_path) = crate::file::which("brew") {
        candidates.push(on_path);
    }
    candidates.dedup();
    for brew in candidates {
        if !brew.exists() {
            continue;
        }
        let Some(reported) = brew_prefix(&brew) else {
            warn!("brew: ignoring {} — `--prefix` failed", brew.display());
            continue;
        };
        if same_path(&reported, &want) {
            return Some(brew);
        }
        warn!(
            "brew: ignoring {} — its prefix {} is not {}",
            brew.display(),
            reported.display(),
            want.display(),
        );
    }
    None
}

fn brew_prefix(brew: &Path) -> Option<PathBuf> {
    crate::cmd::cmd(brew, ["--prefix"])
        .read()
        .ok()
        .map(|out| PathBuf::from(out.trim()))
}

/// equal paths, or paths that resolve to the same place through symlinks
fn same_path(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

pub fn install_args(name: &str) -> Vec<String> {
    // `brew install` builds from source on its own when it has no bottle for
    // the machine — and if brew can pour a bottle mise's tag selection
    // missed, pouring it is strictly better than forcing a source build
    vec![
        "install".to_string(),
        "--formula".to_string(),
        name.to_string(),
    ]
}

/// Run `brew install --formula <name>`. brew resolves and installs its own
/// dependency closure (including build dependencies, which the bottle pour
/// path never needs); the kegs it writes are the same kegs mise's status
/// checks read.
pub fn build(brew: &Path, name: &str, pr: &dyn SingleReport) -> Result<()> {
    CmdLineRunner::new(brew)
        .args(install_args(name))
        .env("HOMEBREW_NO_AUTO_UPDATE", "1")
        .env("HOMEBREW_NO_INSTALL_CLEANUP", "1")
        .env("HOMEBREW_NO_ENV_HINTS", "1")
        .with_pr(pr)
        .execute()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::super::api::{BottleFile, BottleSpec, Versions};
    use super::*;

    fn formula(tags: &[&str]) -> Formula {
        let files: HashMap<String, BottleFile> = tags
            .iter()
            .map(|tag| {
                (
                    tag.to_string(),
                    BottleFile {
                        cellar: ":any".to_string(),
                        url: "https://example.com/bottle.tar.gz".to_string(),
                        sha256: "0".repeat(64),
                    },
                )
            })
            .collect();
        let mut bottle = HashMap::new();
        if !tags.is_empty() {
            bottle.insert("stable".to_string(), BottleSpec { files });
        }
        Formula {
            name: "test".to_string(),
            aliases: vec![],
            versions: Versions {
                stable: Some("1.0.0".to_string()),
            },
            revision: 0,
            keg_only: false,
            dependencies: vec![],
            bottle,
            variations: HashMap::new(),
        }
    }

    #[test]
    fn test_has_bottle() {
        // the version-independent "all" tag matches every machine
        assert!(has_bottle(&formula(&["all"])));
        assert!(!has_bottle(&formula(&[])));
    }

    #[test]
    fn test_missing_bottle_reason() {
        assert_eq!(
            missing_bottle_reason(&formula(&[])),
            "source-only formula, no bottles"
        );
        assert_eq!(
            missing_bottle_reason(&formula(&["x86_64_linux", "arm64_sonoma"])),
            "bottles exist only for: arm64_sonoma, x86_64_linux"
        );
    }

    #[test]
    fn test_same_path() {
        assert!(same_path(
            Path::new("/opt/homebrew"),
            Path::new("/opt/homebrew")
        ));
        // nonexistent paths can't be canonicalized, so different spellings
        // don't match
        assert!(!same_path(
            Path::new("/nonexistent/homebrew"),
            Path::new("/nonexistent/other")
        ));
        // symlinks resolve to the same place
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        let link = dir.path().join("link");
        std::fs::create_dir(&real).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(same_path(&link, &real));
    }

    #[test]
    fn test_install_args() {
        assert_eq!(
            install_args("ffmpeg"),
            vec!["install", "--formula", "ffmpeg"]
        );
    }
}
