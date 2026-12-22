//! Builds the list of locations to clean from the environment.
//! Everything is derived from well-known Windows environment variables, so
//! the app works on any Windows install regardless of drive letter or
//! user-name. Locations that fail the safety gate are dropped later by the
//! cleaner engine itself (defence in depth).

use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::cleaner::{CleanMode, Target};
use crate::cli::{Category, Config};

fn env_path(var: &str) -> Option<PathBuf> {
    env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn windows_dir() -> PathBuf {
    env_path("WINDIR")
        .or_else(|| env_path("SystemRoot"))
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
}

fn system_drive() -> PathBuf {
    windows_dir()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from(r"C:\"))
}

fn local_app_data() -> Option<PathBuf> {
    env_path("LOCALAPPDATA")
        .or_else(|| env_path("USERPROFILE").map(|p| p.join("AppData").join("Local")))
}

fn program_data() -> PathBuf {
    env_path("ProgramData").unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
}

fn user_temp() -> Option<PathBuf> {
    env_path("TEMP")
        .or_else(|| env_path("TMP"))
        .or_else(|| local_app_data().map(|p| p.join("Temp")))
}

/// Direct sub-directories of `path`, sorted for deterministic output. Links
/// are skipped and read errors are ignored (the target simply is not added).
fn subdirs(path: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            let is_link = entry.file_type().map(|t| t.is_symlink()).unwrap_or(false);
            if is_link {
                continue;
            }
            let p = entry.path();
            if p.is_dir() {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// Profile folders that are not a real user's profile.
fn is_pseudo_profile(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "public" | "default" | "default user" | "all users" | "defaultuser0" | "wdagutilityaccount"
    )
}

/// Cache folders inside one Chromium profile directory.
const CHROMIUM_CACHES: &[&str] = &["Cache", "Code Cache", "GPUCache"];
/// Cache folders inside one Firefox profile directory.
const FIREFOX_CACHES: &[&str] = &["cache2", "startupCache"];

/// All candidate targets for the enabled categories. Missing folders are
/// kept in the list; the engine reports them as non-existent and moves on.
pub fn build_targets(cfg: &Config) -> Vec<Target> {
    let mut targets: Vec<Target> = Vec::new();
    let windir = windows_dir();
    let local = local_app_data();
    let progdata = program_data();

    if cfg.category_enabled(Category::UserTemp) {
        if let Some(t) = user_temp() {
            targets.push(Target::new(
                "User temp (%TEMP%)",
                Category::UserTemp,
                t,
                CleanMode::AllContents,
            ));
        }
    }

    if cfg.category_enabled(Category::SystemTemp) {
        targets.push(Target::new(
            "Windows temp",
            Category::SystemTemp,
            windir.join("Temp"),
            CleanMode::AllContents,
        ));
    }

    if cfg.category_enabled(Category::Prefetch) {
        targets.push(Target::new(
            "Prefetch",
            Category::Prefetch,
            windir.join("Prefetch"),
            CleanMode::AllContents,
        ));
    }

    if cfg.category_enabled(Category::Thumbnails) {
        if let Some(local) = &local {
            targets.push(Target::new(
                "Thumbnail & icon cache",
                Category::Thumbnails,
                local.join("Microsoft").join("Windows").join("Explorer"),
                CleanMode::Matching {
                    prefixes: vec!["thumbcache_".to_string(), "iconcache_".to_string()],
                    suffix: ".db".to_string(),
                },
            ));
            targets.push(Target::new(
                "Legacy icon cache",
                Category::Thumbnails,
                local.join("IconCache.db"),
                CleanMode::SingleFile,
            ));
        }
    }

    if cfg.category_enabled(Category::CrashDumps) {
        if let Some(local) = &local {
            targets.push(Target::new(
                "Per-app crash dumps",
                Category::CrashDumps,
                local.join("CrashDumps"),
                CleanMode::AllContents,
            ));
        }
        targets.push(Target::new(
            "Minidumps",
            Category::CrashDumps,
            windir.join("Minidump"),
            CleanMode::AllContents,
        ));
        targets.push(Target::new(
            "Full memory dump",
            Category::CrashDumps,
            windir.join("MEMORY.DMP"),
            CleanMode::SingleFile,
        ));
        let wer = progdata.join("Microsoft").join("Windows").join("WER");
        for sub in ["ReportArchive", "ReportQueue", "Temp"] {
            targets.push(Target::new(
                &format!("Error reports ({sub})"),
                Category::CrashDumps,
                wer.join(sub),
                CleanMode::AllContents,
            ));
        }
    }

    if cfg.category_enabled(Category::InetCache) {
        if let Some(local) = &local {
            let windows_cache = local.join("Microsoft").join("Windows");
            targets.push(Target::new(
                "Internet cache (INetCache)",
                Category::InetCache,
                windows_cache.join("INetCache"),
                CleanMode::AllContents,
            ));
            targets.push(Target::new(
                "Temporary Internet Files (legacy)",
                Category::InetCache,
                windows_cache.join("Temporary Internet Files"),
                CleanMode::AllContents,
            ));
        }
    }

    if cfg.category_enabled(Category::ShaderCache) {
        if let Some(local) = &local {
            targets.push(Target::new(
                "DirectX shader cache",
                Category::ShaderCache,
                local.join("D3DSCache"),
                CleanMode::AllContents,
            ));
        }
    }

    if cfg.category_enabled(Category::ServiceCache) {
        // Windows Update / Store peer-to-peer cache.
        targets.push(Target::new(
            "Delivery Optimization cache",
            Category::ServiceCache,
            windir
                .join("SoftwareDistribution")
                .join("DeliveryOptimization"),
            CleanMode::AllContents,
        ));
        let service_profiles = windir.join("ServiceProfiles");
        targets.push(Target::new(
            "Delivery Optimization cache (service)",
            Category::ServiceCache,
            service_profiles
                .join("NetworkService")
                .join("AppData")
                .join("Local")
                .join("Microsoft")
                .join("Windows")
                .join("DeliveryOptimization"),
            CleanMode::AllContents,
        ));
        // Rebuilt automatically by the FontCache service.
        targets.push(Target::new(
            "Font cache",
            Category::ServiceCache,
            service_profiles
                .join("LocalService")
                .join("AppData")
                .join("Local")
                .join("FontCache"),
            CleanMode::AllContents,
        ));
        // BranchCache local cache (only present when the feature is on).
        targets.push(Target::new(
            "BranchCache",
            Category::ServiceCache,
            service_profiles
                .join("NetworkService")
                .join("AppData")
                .join("Local")
                .join("PeerDistRepub"),
            CleanMode::AllContents,
        ));
    }

    if cfg.category_enabled(Category::PreviousWindows) {
        // Everything Disk Cleanup's "Previous Windows installation(s)"
        // handler removes. Opt-in: it is irreversible.
        for name in ["Windows.old", "$WINDOWS.~BT", "$WINDOWS.~WS"] {
            targets.push(Target::new(
                name,
                Category::PreviousWindows,
                system_drive().join(name),
                CleanMode::AllContents,
            ));
        }
    }

    if cfg.category_enabled(Category::WindowsUpdate) {
        targets.push(Target::new(
            "Windows Update downloads",
            Category::WindowsUpdate,
            windir.join("SoftwareDistribution").join("Download"),
            CleanMode::AllContents,
        ));
    }

    if cfg.category_enabled(Category::OtherUsersTemp) {
        let me = env::var("USERNAME").ok().map(|u| u.to_ascii_lowercase());
        for user_dir in subdirs(&system_drive().join("Users")) {
            let name = match user_dir.file_name().and_then(|s| s.to_str()) {
                Some(n) => n.to_string(),
                None => continue,
            };
            if is_pseudo_profile(&name) {
                continue;
            }
            if me.as_deref() == Some(name.to_ascii_lowercase().as_str()) {
                continue; // the current user is already covered by UserTemp
            }
            targets.push(Target::new(
                &format!("User temp ({name})"),
                Category::OtherUsersTemp,
                user_dir.join("AppData").join("Local").join("Temp"),
                CleanMode::AllContents,
            ));
        }
    }

    if cfg.category_enabled(Category::BrowserCache) {
        if let Some(local) = &local {
            // Chromium-based browsers: one "User Data" folder per browser,
            // one sub-folder per profile.
            let browsers: [(&str, [&str; 3]); 3] = [
                ("Chrome", ["Google", "Chrome", "User Data"]),
                ("Edge", ["Microsoft", "Edge", "User Data"]),
                ("Brave", ["BraveSoftware", "Brave-Browser", "User Data"]),
            ];
            for (browser, parts) in browsers {
                let mut base = local.clone();
                for part in parts {
                    base.push(part);
                }
                for profile in subdirs(&base) {
                    let pname = profile
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                        .to_string();
                    let lower = pname.to_ascii_lowercase();
                    let is_profile = lower == "default"
                        || lower.starts_with("profile ")
                        || lower == "guest profile"
                        || lower == "system profile";
                    if !is_profile {
                        continue;
                    }
                    for cache in CHROMIUM_CACHES {
                        let path = profile.join(cache);
                        if path.is_dir() {
                            targets.push(Target::new(
                                &format!("{browser} cache ({pname} / {cache})"),
                                Category::BrowserCache,
                                path,
                                CleanMode::AllContents,
                            ));
                        }
                    }
                }
            }
            // Firefox keeps its caches inside each profile folder.
            let ff_profiles = local.join("Mozilla").join("Firefox").join("Profiles");
            for profile in subdirs(&ff_profiles) {
                let pname = profile
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                for cache in FIREFOX_CACHES {
                    let path = profile.join(cache);
                    if path.is_dir() {
                        targets.push(Target::new(
                            &format!("Firefox cache ({pname} / {cache})"),
                            Category::BrowserCache,
                            path,
                            CleanMode::AllContents,
                        ));
                    }
                }
            }
        }
    }

    dedupe(targets)
}

/// `%TEMP%` and `%TMP%` usually point at the same folder — drop exact
/// duplicates (case-insensitive, as Windows paths are).
fn dedupe(targets: Vec<Target>) -> Vec<Target> {
    let mut seen: HashSet<String> = HashSet::new();
    targets
        .into_iter()
        .filter(|t| {
            seen.insert(
                t.path
                    .to_string_lossy()
                    .trim_end_matches(['\\', '/'])
                    .to_lowercase(),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedupe_drops_case_insensitive_duplicates() {
        let mk = |p: &str| {
            Target::new(
                "t",
                Category::UserTemp,
                PathBuf::from(p),
                CleanMode::AllContents,
            )
        };
        let out = dedupe(vec![
            mk(r"C:\Users\a\AppData\Local\Temp"),
            mk(r"c:\users\a\appdata\local\temp\"),
            mk(r"C:\Windows\Temp"),
        ]);
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn category_filtering_drives_targets() {
        let cfg = Config {
            only: Some(vec![Category::Prefetch]),
            ..Config::default()
        };
        let targets = build_targets(&cfg);
        assert!(!targets.is_empty());
        assert!(targets.iter().all(|t| t.category == Category::Prefetch));
    }

    #[test]
    fn opt_in_categories_add_targets_only_when_enabled() {
        let base = Config {
            only: Some(vec![Category::OtherUsersTemp]),
            ..Config::default()
        };
        // `--only other-users` implies the opt-in category, so this must not
        // panic and every target (if any) belongs to it.
        for t in build_targets(&base) {
            assert_eq!(t.category, Category::OtherUsersTemp);
        }
        let browsers = Config {
            only: Some(vec![Category::BrowserCache]),
            ..Config::default()
        };
        for t in build_targets(&browsers) {
            assert_eq!(t.category, Category::BrowserCache);
        }
    }

    #[test]
    fn pseudo_profiles_are_skipped() {
        assert!(is_pseudo_profile("Public"));
        assert!(is_pseudo_profile("Default"));
        assert!(is_pseudo_profile("defaultuser0"));
        assert!(!is_pseudo_profile("Alice"));
    }
}
