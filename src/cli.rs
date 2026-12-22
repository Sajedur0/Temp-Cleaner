//! Command-line parsing and configuration-file support. Pure `std` code so
//! it can be unit-tested anywhere.
//!
//! Design notes:
//! * Running with **no arguments** starts the GUI flow (scan → choose → clean
//!   → toast).
//! * Running with **any argument** switches to console mode. In console mode
//!   nothing is deleted unless `--yes` (or `--silent`, which implies `--yes`)
//!   is given — otherwise the run behaves like a dry run. This makes the CLI
//!   safe to explore.
//! * A small `key = value` configuration file (`%APPDATA%\TempCleaner\config.ini`)
//!   provides defaults; command-line flags always override it.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

/// A group of locations that are cleaned together.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    UserTemp,
    SystemTemp,
    Prefetch,
    Thumbnails,
    CrashDumps,
    RecycleBin,
    /// Temporary Internet Files (the legacy IE / Edge cache that Windows
    /// Disk Cleanup clears).
    InetCache,
    /// DirectX / D3D shader cache.
    ShaderCache,
    /// Windows service caches: Delivery Optimization, font cache, BranchCache.
    ServiceCache,
    /// `C:\Windows.old` and leftover setup folders (opt-in: irreversible).
    PreviousWindows,
    WindowsUpdate,
    /// `%TEMP%` of the *other* user profiles on this machine (opt-in).
    OtherUsersTemp,
    /// Browser HTTP / GPU caches for Chrome, Edge, Brave and Firefox (opt-in).
    BrowserCache,
}

/// Every category, in display order.
pub const ALL_CATEGORIES: &[Category] = &[
    Category::UserTemp,
    Category::SystemTemp,
    Category::Prefetch,
    Category::Thumbnails,
    Category::CrashDumps,
    Category::RecycleBin,
    Category::InetCache,
    Category::ShaderCache,
    Category::ServiceCache,
    Category::WindowsUpdate,
    Category::PreviousWindows,
    Category::OtherUsersTemp,
    Category::BrowserCache,
];

impl Category {
    pub fn label(&self) -> &'static str {
        match self {
            Category::UserTemp => "User temp files",
            Category::SystemTemp => "Windows temp files",
            Category::Prefetch => "Prefetch files",
            Category::Thumbnails => "Thumbnail & icon cache",
            Category::CrashDumps => "Crash dumps & error reports",
            Category::RecycleBin => "Recycle Bin",
            Category::InetCache => "Temporary Internet Files",
            Category::ShaderCache => "DirectX shader cache",
            Category::ServiceCache => "Windows service caches",
            Category::PreviousWindows => "Previous Windows installation",
            Category::WindowsUpdate => "Windows Update cache",
            Category::OtherUsersTemp => "Other users' temp files",
            Category::BrowserCache => "Browser cache files",
        }
    }

    /// Stable machine-readable name (used by `--json`, config files and
    /// `--list-categories`).
    pub fn cli_name(&self) -> &'static str {
        match self {
            Category::UserTemp => "user-temp",
            Category::SystemTemp => "system-temp",
            Category::Prefetch => "prefetch",
            Category::Thumbnails => "thumbnails",
            Category::CrashDumps => "crash-dumps",
            Category::RecycleBin => "recycle-bin",
            Category::InetCache => "inet-cache",
            Category::ShaderCache => "shader-cache",
            Category::ServiceCache => "service-cache",
            Category::PreviousWindows => "previous-windows",
            Category::WindowsUpdate => "windows-update",
            Category::OtherUsersTemp => "other-users",
            Category::BrowserCache => "browser-cache",
        }
    }

    /// Categories that are off by default and must be requested explicitly.
    pub fn is_opt_in(&self) -> bool {
        matches!(
            self,
            Category::WindowsUpdate
                | Category::PreviousWindows
                | Category::OtherUsersTemp
                | Category::BrowserCache
        )
    }

    /// Parse a category name (several friendly aliases are accepted).
    pub fn parse(raw: &str) -> Option<Category> {
        match raw.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "temp" | "user-temp" | "usertemp" => Some(Category::UserTemp),
            "system-temp" | "systemtemp" | "windows-temp" => Some(Category::SystemTemp),
            "prefetch" => Some(Category::Prefetch),
            "thumbnails" | "thumbnail" | "icons" | "icon-cache" | "thumbcache" => {
                Some(Category::Thumbnails)
            }
            "crash-dumps" | "crashdumps" | "dumps" | "wer" => Some(Category::CrashDumps),
            "recycle-bin" | "recyclebin" | "recycle" | "bin" => Some(Category::RecycleBin),
            "windows-update" | "windowsupdate" | "update" | "wu" => Some(Category::WindowsUpdate),
            "inet-cache" | "inetcache" | "internet" | "internet-cache" | "iecache" | "cache" => {
                Some(Category::InetCache)
            }
            "shader-cache" | "shadercache" | "shaders" | "d3dscache" | "dxcache" => {
                Some(Category::ShaderCache)
            }
            "service-cache"
            | "servicecache"
            | "services"
            | "delivery"
            | "delivery-optimization"
            | "font-cache"
            | "fonts"
            | "branch-cache"
            | "branchcache" => Some(Category::ServiceCache),
            "previous-windows" | "previouswindows" | "windows-old" | "windowsold"
            | "old-windows" | "windows.old" => Some(Category::PreviousWindows),
            "other-users" | "other-users-temp" | "otherusers" | "all-users-temp" => {
                Some(Category::OtherUsersTemp)
            }
            "browser-cache" | "browsercache" | "browser" | "browsers" | "chrome" | "edge"
            | "firefox" => Some(Category::BrowserCache),
            _ => None,
        }
    }
}

/// Default: files touched within the last day are kept. Temp files that are
/// still fresh often belong to installers / running apps.
pub const DEFAULT_MIN_AGE_HOURS: u64 = 24;

/// Upper bound for `--min-age` (ten years) to keep the duration arithmetic
/// obviously safe.
pub const MAX_MIN_AGE_HOURS: u64 = 24 * 365 * 10;

#[derive(Clone, Debug)]
pub struct Config {
    /// Scan only, never delete.
    pub dry_run: bool,
    /// Do not ask for confirmation (console mode requires this to delete).
    pub yes: bool,
    /// No GUI at all; implies `yes`. For Task Scheduler / scripts.
    pub silent: bool,
    /// Only clean these categories (None = default set).
    pub only: Option<Vec<Category>>,
    /// Categories to exclude.
    pub skip: Vec<Category>,
    /// Also clean the Windows Update download cache (off by default).
    pub include_windows_update: bool,
    /// Also delete `C:\Windows.old` and leftover setup folders (off by
    /// default: it removes the ability to roll back to the old Windows).
    pub include_previous_windows: bool,
    /// Also clean other users' `%TEMP%` folders (off by default).
    pub include_other_users: bool,
    /// Also clean browser profile caches (off by default).
    pub include_browser_cache: bool,
    /// Empty the Recycle Bin as part of the run.
    pub empty_recycle_bin: bool,
    /// Only delete files whose last modification is at least this old.
    pub min_age_hours: u64,
    /// True when the user passed `--min-age` explicitly (rather than relying
    /// on the default). Some categories opt out of the *default* rule only.
    pub min_age_explicit: bool,
    /// Queue files that are locked by Windows for deletion at the next boot.
    pub reboot_delete: bool,
    /// Append a timestamped log to this file.
    pub log_path: Option<PathBuf>,
    /// Extra console output (every skipped file, every folder).
    pub verbose: bool,
    /// Folders / file patterns that must never be touched.
    pub excludes: Vec<String>,
    /// Print the scan/clean result as JSON instead of human-readable text.
    pub json: bool,
    /// Print every category and its target folders, then exit.
    pub list_categories: bool,
    /// Create a daily Task Scheduler job, then exit.
    pub install_task: bool,
    /// Remove the scheduled task, then exit.
    pub uninstall_task: bool,
    /// Daily run time for `--install-task`, `HH:MM`.
    pub task_time: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            dry_run: false,
            yes: false,
            silent: false,
            only: None,
            skip: Vec::new(),
            include_windows_update: false,
            include_previous_windows: false,
            include_other_users: false,
            include_browser_cache: false,
            empty_recycle_bin: true,
            min_age_hours: DEFAULT_MIN_AGE_HOURS,
            min_age_explicit: false,
            reboot_delete: false,
            log_path: None,
            verbose: false,
            excludes: Vec::new(),
            json: false,
            list_categories: false,
            install_task: false,
            uninstall_task: false,
            task_time: "03:00".to_string(),
        }
    }
}

impl Config {
    pub fn min_age(&self) -> Duration {
        // min_age_hours is validated during parsing, so this cannot overflow.
        Duration::from_secs(self.min_age_hours.saturating_mul(3600))
    }

    /// Minimum age that applies to one category.
    ///
    /// Prefetch records are a pure cache: Windows rewrites `.pf` files
    /// constantly (every launch, plus during automatic maintenance), so the
    /// default "keep the last 24 hours" rule would very often leave the whole
    /// folder behind. Windows regenerates anything deleted, so the category
    /// ignores the *default* rule. An explicit `--min-age` is always honoured,
    /// and `--skip prefetch` keeps it untouched.
    pub fn min_age_for(&self, cat: Category) -> Duration {
        if cat == Category::Prefetch && !self.min_age_explicit {
            Duration::ZERO
        } else {
            self.min_age()
        }
    }

    /// Is this opt-in category enabled by the current flags?
    fn opt_in_enabled(&self, cat: Category) -> bool {
        match cat {
            Category::WindowsUpdate => self.include_windows_update,
            Category::PreviousWindows => self.include_previous_windows,
            Category::OtherUsersTemp => self.include_other_users,
            Category::BrowserCache => self.include_browser_cache,
            _ => true,
        }
    }

    /// Is this category part of the current run?
    pub fn category_enabled(&self, cat: Category) -> bool {
        // Destructive / risky categories are opt-in, even if `--only`
        // mentions others.
        if !self.opt_in_enabled(cat) {
            // ...unless the user explicitly asked for *only* this category.
            let explicitly_only = matches!(&self.only, Some(list) if list.contains(&cat));
            if !explicitly_only {
                return false;
            }
        }
        if let Some(only) = &self.only {
            if !only.contains(&cat) {
                return false;
            }
        }
        !self.skip.contains(&cat)
    }
}

pub enum ParseOutcome {
    Run(Config),
    Help,
    Version,
    Error(String),
}

/// Default configuration file location: `%APPDATA%\TempCleaner\config.ini`.
pub fn default_config_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .map(|p| PathBuf::from(p).join("AppData").join("Roaming"))
        })
        .map(|p| p.join("TempCleaner").join("config.ini"))
}

/// Sample configuration written by `--init-config`.
pub const SAMPLE_CONFIG: &str = "\
# Temp Cleaner configuration (key = value, one per line)
# Copy this file to %APPDATA%\\TempCleaner\\config.ini or pass --config <path>.
# Command-line flags always override these settings.

# Keep files modified in the last N hours (0 = delete everything)
#min-age = 24

# Categories to always skip (comma separated)
#skip = prefetch, recycle-bin

# Exclude a folder or file pattern (repeat the line for more)
#exclude = C:\\Users\\me\\AppData\\Local\\Temp\\my-app
#exclude = *.log

# Opt-in categories
#windows-update = false
#previous-windows = false
#other-users = false
#browser-cache = false

# Empty the Recycle Bin
#recycle-bin = true

# Queue locked files for deletion at the next boot
#reboot-delete = false

# Write a log file
#log = C:\\Logs\\TempCleaner.log
";

fn parse_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" | "1" => Some(true),
        "false" | "no" | "off" | "0" => Some(false),
        _ => None,
    }
}

/// Apply the contents of a `key = value` configuration file on top of `cfg`.
pub fn apply_config_text(cfg: &mut Config, text: &str) -> Result<(), String> {
    for (idx, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        let (key, value) = match line.split_once('=') {
            Some((k, v)) => (k.trim().to_ascii_lowercase().replace('_', "-"), v.trim()),
            None => return Err(format!("line {}: expected 'key = value'", idx + 1)),
        };
        apply_config_key(cfg, &key, value).map_err(|e| format!("line {}: {}", idx + 1, e))?;
    }
    Ok(())
}

fn apply_config_key(cfg: &mut Config, key: &str, value: &str) -> Result<(), String> {
    match key {
        "min-age" => {
            let hours: u64 = value
                .parse()
                .map_err(|_| format!("invalid min-age '{value}' (expected hours)"))?;
            if hours > MAX_MIN_AGE_HOURS {
                return Err(format!("min-age '{value}' is too large"));
            }
            cfg.min_age_hours = hours;
            cfg.min_age_explicit = true;
        }
        "skip" => cfg.skip = parse_category_list(value, "skip")?,
        "only" => cfg.only = Some(parse_category_list(value, "only")?),
        "exclude" => {
            if value.is_empty() {
                return Err("exclude needs a path or pattern".to_string());
            }
            cfg.excludes.push(value.to_string());
        }
        "recycle-bin" => {
            cfg.empty_recycle_bin =
                parse_bool(value).ok_or_else(|| format!("invalid boolean '{value}'"))?;
        }
        "windows-update" => {
            cfg.include_windows_update =
                parse_bool(value).ok_or_else(|| format!("invalid boolean '{value}'"))?;
        }
        "previous-windows" => {
            cfg.include_previous_windows =
                parse_bool(value).ok_or_else(|| format!("invalid boolean '{value}'"))?;
        }
        "other-users" => {
            cfg.include_other_users =
                parse_bool(value).ok_or_else(|| format!("invalid boolean '{value}'"))?;
        }
        "browser-cache" => {
            cfg.include_browser_cache =
                parse_bool(value).ok_or_else(|| format!("invalid boolean '{value}'"))?;
        }
        "reboot-delete" => {
            cfg.reboot_delete =
                parse_bool(value).ok_or_else(|| format!("invalid boolean '{value}'"))?;
        }
        "verbose" => {
            cfg.verbose = parse_bool(value).ok_or_else(|| format!("invalid boolean '{value}'"))?;
        }
        "log" => {
            if value.is_empty() {
                return Err("log needs a file path".to_string());
            }
            cfg.log_path = Some(PathBuf::from(value));
        }
        _ => return Err(format!("unknown key '{key}'")),
    }
    Ok(())
}

fn take_value_os(
    args: &[OsString],
    i: &mut usize,
    inline: Option<&str>,
    flag: &str,
) -> Result<OsString, String> {
    if let Some(v) = inline {
        if v.is_empty() {
            return Err(format!("Option {flag} needs a value, e.g. {flag}=24"));
        }
        return Ok(OsString::from(v));
    }
    *i += 1;
    match args.get(*i) {
        Some(v) if !v.to_string_lossy().starts_with("--") => Ok(v.clone()),
        _ => Err(format!("Option {flag} needs a value, e.g. {flag} 24")),
    }
}

fn take_value(
    args: &[OsString],
    i: &mut usize,
    inline: Option<&str>,
    flag: &str,
) -> Result<String, String> {
    take_value_os(args, i, inline, flag).map(|v| v.to_string_lossy().into_owned())
}

fn parse_category_list(value: &str, flag: &str) -> Result<Vec<Category>, String> {
    let mut out = Vec::new();
    for part in value.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        match Category::parse(part) {
            Some(c) => {
                if !out.contains(&c) {
                    out.push(c);
                }
            }
            None => {
                let names: Vec<&str> = ALL_CATEGORIES.iter().map(|c| c.cli_name()).collect();
                return Err(format!(
                    "Unknown category '{part}' in {flag}. Valid categories: {}",
                    names.join(", ")
                ));
            }
        }
    }
    if out.is_empty() {
        return Err(format!("{flag} needs at least one category"));
    }
    Ok(out)
}

fn parse_task_time(value: &str) -> Option<String> {
    let (h, m) = value.trim().split_once(':')?;
    if h.is_empty() || h.len() > 2 || m.len() != 2 {
        return None;
    }
    let hour: u32 = h.parse().ok()?;
    let minute: u32 = m.parse().ok()?;
    if hour < 24 && minute < 60 {
        Some(format!("{:02}:{:02}", hour, minute))
    } else {
        None
    }
}

/// Parse arguments that are known UTF-8 strings (convenient for tests).
#[cfg(test)]
pub fn parse_args(args: &[String]) -> ParseOutcome {
    let os: Vec<OsString> = args.iter().map(OsString::from).collect();
    parse_args_os(&os, Config::default())
}

/// Parse raw OS arguments on top of `base` (which may already carry settings
/// loaded from a configuration file).
pub fn parse_args_os(args: &[OsString], base: Config) -> ParseOutcome {
    let mut cfg = base;
    let mut only: Vec<Category> = Vec::new();
    let mut i = 0usize;

    while i < args.len() {
        let raw = args[i].to_string_lossy().into_owned();
        // Support --flag=value as well as --flag value.
        let (flag, inline) = match raw.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
            _ => (raw.as_str(), None),
        };

        match flag {
            "--help" | "-h" | "/?" | "help" => return ParseOutcome::Help,
            "--version" | "-V" | "version" => return ParseOutcome::Version,
            "--dry-run" => cfg.dry_run = true,
            "--yes" | "-y" => cfg.yes = true,
            "--silent" | "-s" => cfg.silent = true,
            "--verbose" | "-v" => cfg.verbose = true,
            "--windows-update" => cfg.include_windows_update = true,
            "--previous-windows" => cfg.include_previous_windows = true,
            "--other-users" => cfg.include_other_users = true,
            "--browser-cache" => cfg.include_browser_cache = true,
            // One shot: every opt-in category except the irreversible
            // previous-Windows deletion, which must be requested explicitly.
            "--all" => {
                cfg.include_windows_update = true;
                cfg.include_other_users = true;
                cfg.include_browser_cache = true;
            }
            "--no-recycle-bin" => cfg.empty_recycle_bin = false,
            "--json" => cfg.json = true,
            "--list-categories" => cfg.list_categories = true,
            "--install-task" => cfg.install_task = true,
            "--uninstall-task" => cfg.uninstall_task = true,
            "--task-time" => {
                let v = match take_value(args, &mut i, inline.as_deref(), "--task-time") {
                    Ok(v) => v,
                    Err(e) => return ParseOutcome::Error(e),
                };
                match parse_task_time(&v) {
                    Some(t) => cfg.task_time = t,
                    None => {
                        return ParseOutcome::Error(format!(
                            "Invalid --task-time value '{v}' (expected HH:MM, e.g. 03:30)"
                        ))
                    }
                }
            }
            "--min-age" => {
                let v = match take_value(args, &mut i, inline.as_deref(), "--min-age") {
                    Ok(v) => v,
                    Err(e) => return ParseOutcome::Error(e),
                };
                match v.parse::<u64>() {
                    Ok(h) if h <= MAX_MIN_AGE_HOURS => {
                        cfg.min_age_hours = h;
                        cfg.min_age_explicit = true;
                    }
                    _ => {
                        return ParseOutcome::Error(format!(
                            "Invalid --min-age value '{v}' (expected hours, 0 = delete everything)"
                        ))
                    }
                }
            }
            "--reboot-delete" | "--delete-on-reboot" => cfg.reboot_delete = true,
            "--only" => {
                let v = match take_value(args, &mut i, inline.as_deref(), "--only") {
                    Ok(v) => v,
                    Err(e) => return ParseOutcome::Error(e),
                };
                match parse_category_list(&v, "--only") {
                    Ok(mut list) => only.append(&mut list),
                    Err(e) => return ParseOutcome::Error(e),
                }
            }
            "--skip" => {
                let v = match take_value(args, &mut i, inline.as_deref(), "--skip") {
                    Ok(v) => v,
                    Err(e) => return ParseOutcome::Error(e),
                };
                match parse_category_list(&v, "--skip") {
                    Ok(mut list) => cfg.skip.append(&mut list),
                    Err(e) => return ParseOutcome::Error(e),
                }
            }
            "--exclude" => {
                let v = match take_value(args, &mut i, inline.as_deref(), "--exclude") {
                    Ok(v) => v,
                    Err(e) => return ParseOutcome::Error(e),
                };
                if v.trim().is_empty() {
                    return ParseOutcome::Error(
                        "Option --exclude needs a path or pattern".to_string(),
                    );
                }
                cfg.excludes.push(v);
            }
            "--log" => {
                let v = match take_value_os(args, &mut i, inline.as_deref(), "--log") {
                    Ok(v) => v,
                    Err(e) => return ParseOutcome::Error(e),
                };
                cfg.log_path = Some(PathBuf::from(v));
            }
            // These are extracted before parsing (see main.rs); accept them
            // here too so direct callers and tests behave sensibly.
            "--config" => {
                if let Err(e) = take_value_os(args, &mut i, inline.as_deref(), "--config") {
                    return ParseOutcome::Error(e);
                }
            }
            "--no-config" | "--init-config" => {}
            other => {
                return ParseOutcome::Error(format!(
                    "Unknown option: {other}\nRun with --help to see usage."
                ));
            }
        }
        i += 1;
    }

    if !only.is_empty() {
        cfg.only = Some(only);
    }
    // Recycle Bin participates in --only/--skip like every other category.
    if !cfg.category_enabled(Category::RecycleBin) {
        cfg.empty_recycle_bin = false;
    }
    ParseOutcome::Run(cfg)
}

pub const HELP: &str = "\
Temp Cleaner — free up disk space by deleting temporary files (Windows)

USAGE:
    TempCleaner.exe                  GUI mode: scan, choose, clean, show a toast
    TempCleaner.exe [OPTIONS]        Console mode (see below)

OPTIONS:
    -h, --help               Show this help
    -V, --version            Show version
        --dry-run            Scan only; report what *would* be freed
    -y, --yes                Actually delete (console mode deletes nothing
                             without --yes or --silent)
    -s, --silent             No GUI at all, implies --yes. For scheduled tasks.
                             Writes TempCleaner.log next to the .exe (or under
                             %LOCALAPPDATA%\\TempCleaner when that is read-only).
    -v, --verbose            Detailed output (every skipped file / folder)
        --min-age <HOURS>    Only delete files not modified for HOURS
                             (default: 24; 0 = delete everything)
        --only <LIST>        Only clean these categories (comma separated)
        --skip <LIST>        Exclude these categories (comma separated)
        --exclude <PATH>     Skip a folder or file pattern (repeatable; * and
                             ? wildcards are supported, e.g. --exclude *.log)
        --windows-update     Also clean the Windows Update download cache
        --previous-windows   Also delete C:\\Windows.old and leftover setup
                             folders ($WINDOWS.~BT, $WINDOWS.~WS). Irreversible
                             (you can no longer roll back to the old Windows).
        --other-users        Also clean other users' %TEMP% folders (needs
                             Administrator; the current user is skipped)
        --browser-cache      Also clean Chrome / Edge / Brave / Firefox caches
                             (opt-in: profiles, passwords and history are not
                             touched)
        --all                Enable every opt-in category except
                             --previous-windows, which is irreversible and must
                             always be requested explicitly
        --no-recycle-bin     Do not empty the Recycle Bin
        --reboot-delete      Files Windows keeps open (Prefetch records, locked
                             caches) are queued for deletion at the next boot
                             instead of being skipped. Needs Administrator.
        --log <PATH>         Append a timestamped log to PATH (rotated at 1 MB)
        --json               Print the scan/clean result as JSON
        --list-categories    Show every category and its target folders
        --config <PATH>      Read settings from PATH instead of the default
                             %APPDATA%\\TempCleaner\\config.ini
        --no-config          Ignore the configuration file
        --init-config        Write a commented sample configuration file
        --install-task       Create a daily Task Scheduler job (\"TempCleaner\")
        --uninstall-task     Remove the scheduled task
        --task-time <HH:MM>  Time for --install-task (default 03:00)

CATEGORIES:
    user-temp, system-temp, prefetch, thumbnails, crash-dumps,
    inet-cache, shader-cache, service-cache, recycle-bin,
    windows-update (opt-in), previous-windows (opt-in),
    other-users (opt-in), browser-cache (opt-in)

    Prefetch is a cache Windows rewrites constantly, so the default 24h
    \"keep recent files\" rule does not apply to it. Pass --min-age to
    override, or --skip prefetch to leave it alone.

EXAMPLES:
    TempCleaner.exe --dry-run
    TempCleaner.exe --yes --min-age 0
    TempCleaner.exe --silent --skip prefetch --log C:\\Logs\\clean.log
    TempCleaner.exe --yes --only user-temp,recycle-bin
    TempCleaner.exe --yes --exclude \"C:\\Users\\me\\AppData\\Local\\Temp\\keep\"
    TempCleaner.exe --dry-run --json
    TempCleaner.exe --install-task --task-time 04:30
    TempCleaner.exe --yes --only prefetch --reboot-delete

EXIT CODES:
    0 = success (or dry run)
    1 = cleaned, but some files were locked/denied or the Recycle Bin failed
    2 = usage error
    3 = nothing could be scanned

SAFETY:
    Files in use, files newer than --min-age, symlinks / junctions and
    protected system locations are never followed or deleted. The root
    folder of every target (e.g. C:\\Windows\\Temp itself) is always kept.
    Files created or modified while the confirmation dialog is open are
    also left alone: only what the scan saw is ever deleted.
";

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(v: &[&str]) -> ParseOutcome {
        parse_args(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    fn run(v: &[&str]) -> Config {
        match parse(v) {
            ParseOutcome::Run(c) => c,
            _ => panic!("expected Run"),
        }
    }

    #[test]
    fn empty_args_give_defaults() {
        let c = run(&[]);
        assert_eq!(c.min_age_hours, DEFAULT_MIN_AGE_HOURS);
        assert!(c.empty_recycle_bin);
        assert!(!c.silent && !c.yes && !c.dry_run);
        assert!(!c.json && !c.list_categories);
    }

    #[test]
    fn flags_and_values_parse() {
        let c = run(&["--yes", "--min-age", "0", "--skip", "prefetch,thumbnails"]);
        assert!(c.yes);
        assert_eq!(c.min_age_hours, 0);
        assert!(!c.category_enabled(Category::Prefetch));
        assert!(!c.category_enabled(Category::Thumbnails));
        assert!(c.category_enabled(Category::UserTemp));
    }

    #[test]
    fn equals_form_and_only() {
        let c = run(&["--min-age=48", "--only=user-temp,recycle"]);
        assert_eq!(c.min_age_hours, 48);
        assert!(c.category_enabled(Category::UserTemp));
        assert!(!c.category_enabled(Category::Prefetch));
        assert!(c.empty_recycle_bin);
    }

    #[test]
    fn windows_update_is_opt_in() {
        assert!(!run(&["--yes"]).category_enabled(Category::WindowsUpdate));
        assert!(
            run(&["--yes", "--only", "windows-update"]).category_enabled(Category::WindowsUpdate)
        );
    }

    #[test]
    fn previous_windows_is_opt_in() {
        assert!(!run(&["--yes"]).category_enabled(Category::PreviousWindows));
        assert!(
            run(&["--yes", "--only", "windows-old"]).category_enabled(Category::PreviousWindows)
        );
    }

    #[test]
    fn new_opt_in_categories() {
        let c = run(&["--yes"]);
        assert!(!c.category_enabled(Category::OtherUsersTemp));
        assert!(!c.category_enabled(Category::BrowserCache));
        assert!(c.category_enabled(Category::UserTemp));
        let c = run(&["--yes", "--other-users", "--browser-cache"]);
        assert!(c.category_enabled(Category::OtherUsersTemp));
        assert!(c.category_enabled(Category::BrowserCache));
        assert!(Category::parse("browser-cache").is_some());
        assert!(Category::parse("other-users").is_some());
    }

    #[test]
    fn all_enables_opt_in_categories_but_not_previous_windows() {
        let c = run(&["--all"]);
        assert!(c.category_enabled(Category::WindowsUpdate));
        assert!(!c.category_enabled(Category::PreviousWindows));
        assert!(c.category_enabled(Category::Prefetch));
        assert!(c.category_enabled(Category::ServiceCache));
        assert!(c.category_enabled(Category::OtherUsersTemp));
        assert!(c.category_enabled(Category::BrowserCache));
    }

    #[test]
    fn new_cache_categories_parse() {
        for name in [
            "inet-cache",
            "shader-cache",
            "d3dscache",
            "service-cache",
            "delivery-optimization",
            "font-cache",
            "branch-cache",
            "previous-windows",
            "windows.old",
            "other-users",
            "browser-cache",
            "firefox",
        ] {
            assert!(Category::parse(name).is_some(), "{name} should parse");
        }
    }

    #[test]
    fn excludes_accumulate_and_json_flags() {
        let c = run(&[
            "--exclude",
            r"C:\Temp\keep",
            "--exclude=*.log",
            "--json",
            "--list-categories",
        ]);
        assert_eq!(c.excludes.len(), 2);
        assert!(c.json);
        assert!(c.list_categories);
    }

    #[test]
    fn task_flags_parse() {
        let c = run(&["--install-task", "--task-time", "4:05"]);
        assert!(c.install_task);
        assert_eq!(c.task_time, "04:05");
        assert!(matches!(
            parse(&["--install-task", "--task-time", "25:00"]),
            ParseOutcome::Error(_)
        ));
        assert!(matches!(
            parse(&["--task-time", "noon"]),
            ParseOutcome::Error(_)
        ));
    }

    #[test]
    fn config_text_applies() {
        let mut cfg = Config::default();
        apply_config_text(
            &mut cfg,
            "# comment\nmin-age = 48\nskip = prefetch, recycle-bin\nexclude = C:\\Temp\\keep\nexclude = *.tmp\nbrowser-cache = yes\nrecycle-bin = false\n",
        )
        .unwrap();
        assert_eq!(cfg.min_age_hours, 48);
        assert!(cfg.min_age_explicit);
        assert!(!cfg.category_enabled(Category::Prefetch));
        assert!(!cfg.empty_recycle_bin);
        assert!(cfg.include_browser_cache);
        assert_eq!(cfg.excludes, vec!["C:\\Temp\\keep", "*.tmp"]);
    }

    #[test]
    fn config_errors_are_reported() {
        let mut cfg = Config::default();
        assert!(apply_config_text(&mut cfg, "nonsense").is_err());
        assert!(apply_config_text(&mut cfg, "unknown-key = 1").is_err());
        assert!(apply_config_text(&mut cfg, "min-age = soon").is_err());
        assert!(apply_config_text(&mut cfg, "browser-cache = maybe").is_err());
    }

    #[test]
    fn cli_overrides_config_base() {
        let mut base = Config::default();
        apply_config_text(&mut base, "min-age = 48\nskip = prefetch\n").unwrap();
        let out = parse_args_os(
            &[
                OsString::from("--min-age"),
                OsString::from("12"),
                OsString::from("--skip"),
                OsString::from("thumbnails"),
            ],
            base,
        );
        match out {
            ParseOutcome::Run(c) => {
                assert_eq!(c.min_age_hours, 12);
                assert!(!c.category_enabled(Category::Prefetch));
                assert!(!c.category_enabled(Category::Thumbnails));
            }
            _ => panic!("expected Run"),
        }
    }

    #[test]
    fn bad_input_is_an_error() {
        assert!(matches!(parse(&["--nope"]), ParseOutcome::Error(_)));
        assert!(matches!(parse(&["--min-age"]), ParseOutcome::Error(_)));
        assert!(matches!(
            parse(&["--min-age", "abc"]),
            ParseOutcome::Error(_)
        ));
        assert!(matches!(
            parse(&["--only", "bogus"]),
            ParseOutcome::Error(_)
        ));
        assert!(matches!(parse(&["--exclude"]), ParseOutcome::Error(_)));
    }
}
