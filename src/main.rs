// No console window for GUI use; console mode attaches to the parent
// console on demand (see `platform::attach_console`).
#![windows_subsystem = "windows"]

mod cleaner;
mod cli;
mod platform;
mod report;
mod targets;

use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::SystemTime;

use cleaner::{clean_target, scan_target, Excludes, Report, Totals};
use cli::{Category, Config, ParseOutcome, HELP};
use report::{format_number, format_size, json_escape, Logger};

const EXIT_OK: u8 = 0;
const EXIT_PARTIAL: u8 = 1;
const EXIT_USAGE: u8 = 2;
const EXIT_NOTHING_SCANNED: u8 = 3;

const TASK_NAME: &str = "TempCleaner";

fn main() -> ExitCode {
    install_panic_hook();

    let raw_args: Vec<OsString> = std::env::args_os().skip(1).collect();
    // No arguments at all = double-clicked: friendly GUI flow.
    // Any argument = console mode.
    let gui_requested = raw_args.is_empty();

    // --config / --no-config / --init-config are resolved before the CLI
    // parser so the configuration file can serve as the parser's defaults.
    let mut args = raw_args;
    let (no_config, explicit_config, init_config) = match extract_config_flags(&mut args) {
        Ok(v) => v,
        Err(msg) => {
            print_error(&msg);
            return ExitCode::from(EXIT_USAGE);
        }
    };

    if init_config {
        let path = explicit_config.clone().or_else(cli::default_config_path);
        return match path {
            Some(p) => match write_sample_config(&p) {
                Ok(()) => {
                    let msg = format!("Wrote sample configuration to {}", p.display());
                    if platform::attach_console() {
                        println!("{}", msg);
                    } else {
                        platform::info_box("Temp Cleaner", &msg);
                    }
                    ExitCode::from(EXIT_OK)
                }
                Err(e) => {
                    print_error(&e);
                    ExitCode::from(EXIT_USAGE)
                }
            },
            None => {
                print_error("Could not determine the configuration folder.");
                ExitCode::from(EXIT_USAGE)
            }
        };
    }

    // Load the configuration file (default location unless --no-config).
    let mut base = Config::default();
    let cfg_path = if no_config {
        None
    } else {
        explicit_config.clone().or_else(cli::default_config_path)
    };
    if let Some(p) = &cfg_path {
        match fs::read_to_string(p) {
            Ok(text) => {
                if let Err(e) = cli::apply_config_text(&mut base, &text) {
                    print_error(&format!("{}: {}", p.display(), e));
                    return ExitCode::from(EXIT_USAGE);
                }
            }
            Err(e) => {
                if explicit_config.is_some() {
                    print_error(&format!(
                        "Could not read config file {}: {}",
                        p.display(),
                        e
                    ));
                    return ExitCode::from(EXIT_USAGE);
                }
                // A missing default configuration file is perfectly normal.
            }
        }
    }

    match cli::parse_args_os(&args, base) {
        ParseOutcome::Help => {
            if platform::attach_console() {
                print!("{}", HELP);
            } else {
                platform::info_box("Temp Cleaner — Help", HELP);
            }
            ExitCode::from(EXIT_OK)
        }
        ParseOutcome::Version => {
            if platform::attach_console() {
                println!("Temp Cleaner {}", env!("CARGO_PKG_VERSION"));
            } else {
                platform::info_box(
                    "Temp Cleaner",
                    &format!("Temp Cleaner version {}", env!("CARGO_PKG_VERSION")),
                );
            }
            ExitCode::from(EXIT_OK)
        }
        ParseOutcome::Error(msg) => {
            print_error(&msg);
            ExitCode::from(EXIT_USAGE)
        }
        ParseOutcome::Run(cfg) => {
            if cfg.install_task || cfg.uninstall_task {
                return ExitCode::from(run_scheduled_task(&cfg));
            }
            if cfg.list_categories {
                return ExitCode::from(list_categories(&cfg));
            }

            // Deleting files inside protected system folders (Prefetch,
            // C:\Windows\Temp…) needs the backup/restore rights an elevated
            // token already holds but keeps switched off by default.
            platform::enable_cleanup_privileges();

            // Double-clicked, yet not elevated (manifest is asInvoker, UAC
            // off, standard account): restart through a UAC prompt so the
            // run really has Administrator power. Console runs are left
            // alone — a scheduled task must never wait for a prompt, and a
            // CLI process must keep its own output and exit code.
            if gui_requested && !platform::is_elevated() && platform::relaunch_as_admin() {
                return ExitCode::from(EXIT_OK);
            }

            let code = if gui_requested {
                gui_mode(&cfg)
            } else {
                console_mode(&cfg)
            };
            ExitCode::from(code)
        }
    }
}

// ---------------------------------------------------------------- helpers

fn print_error(msg: &str) {
    if platform::attach_console() {
        eprintln!("Error: {}", msg);
    } else {
        platform::info_box("Temp Cleaner — Error", msg);
    }
}

fn env_path(var: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// `%LOCALAPPDATA%\TempCleaner` — where GUI/silent logs and panic reports go.
fn fallback_log_dir() -> Option<PathBuf> {
    env_path("LOCALAPPDATA")
        .or_else(|| env_path("USERPROFILE").map(|p| p.join("AppData").join("Local")))
        .map(|p| p.join("TempCleaner"))
}

fn can_create_file(path: &Path) -> bool {
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .is_ok()
}

/// Resolve where the log file goes:
/// * an explicit `--log` path, when given;
/// * in silent mode `TempCleaner.log` next to the executable, falling back
///   to `%LOCALAPPDATA%\TempCleaner` when that folder is read-only;
/// * in GUI mode `%LOCALAPPDATA%\TempCleaner\TempCleaner.log` (so a
///   double-click run is auditable and the dialog can open the log);
/// * in a plain console run: no file unless `--log` was passed.
fn log_path_for(cfg: &Config, gui: bool) -> Option<PathBuf> {
    if let Some(p) = &cfg.log_path {
        return Some(p.clone());
    }
    if cfg.silent {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                let candidate = dir.join("TempCleaner.log");
                if can_create_file(&candidate) {
                    return Some(candidate);
                }
            }
        }
        return fallback_log_dir().map(|d| d.join("TempCleaner.log"));
    }
    if gui {
        return fallback_log_dir().map(|d| d.join("TempCleaner.log"));
    }
    None
}

/// Remove `--config <path>`, `--no-config` and `--init-config` from the
/// argument list, returning what they asked for.
fn extract_config_flags(args: &mut Vec<OsString>) -> Result<(bool, Option<PathBuf>, bool), String> {
    let mut no_config = false;
    let mut config_path = None;
    let mut init_config = false;
    let mut kept: Vec<OsString> = Vec::with_capacity(args.len());
    let mut i = 0;
    while i < args.len() {
        let raw = args[i].to_string_lossy().into_owned();
        if raw == "--no-config" {
            no_config = true;
        } else if raw == "--init-config" {
            init_config = true;
        } else if raw == "--config" {
            i += 1;
            match args.get(i) {
                Some(v) if !v.to_string_lossy().starts_with("--") => {
                    config_path = Some(PathBuf::from(v))
                }
                _ => {
                    return Err(
                        "Option --config needs a path, e.g. --config C:\\Tools\\tc.ini".to_string(),
                    )
                }
            }
        } else if let Some(v) = raw.strip_prefix("--config=") {
            if v.is_empty() {
                return Err("Option --config needs a path".to_string());
            }
            config_path = Some(PathBuf::from(v));
        } else {
            kept.push(args[i].clone());
        }
        i += 1;
    }
    *args = kept;
    Ok((no_config, config_path, init_config))
}

fn write_sample_config(path: &Path) -> Result<(), String> {
    if path.exists() {
        return Err(format!(
            "{} already exists — not overwritten",
            path.display()
        ));
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(path, cli::SAMPLE_CONFIG).map_err(|e| e.to_string())
}

fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(dir) = fallback_log_dir() {
            let _ = fs::create_dir_all(&dir);
            if let Ok(mut f) = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join("panic.log"))
            {
                let _ = writeln!(
                    f,
                    "[{}] Temp Cleaner panicked: {}",
                    report::format_timestamp(SystemTime::now()),
                    info
                );
            }
        }
        default_hook(info);
    }));
}

// ------------------------------------------------------------ scan / clean

type ScanResult = (Vec<Report>, Totals, u64);

fn scan_all(cfg: &Config, logger: &mut Logger, now: SystemTime, excludes: &Excludes) -> ScanResult {
    let targets = targets::build_targets(cfg);

    let mut reports = Vec::new();
    let mut totals = Totals::default();
    for t in &targets {
        // Per category: Prefetch is a cache Windows rewrites constantly, so
        // the default 24h rule does not apply to it (see Config::min_age_for).
        let r = scan_target(t, cfg.min_age_for(t.category), now, excludes);
        if r.exists {
            logger.detail(&format!(
                "Found {} ({}) in {}",
                format_number(r.files_found),
                format_size(r.bytes_found),
                t.label
            ));
            totals.add(&r);
        } else {
            logger.detail(&format!(
                "Skipped (not found / unsafe): {}",
                t.path.display()
            ));
        }
        reports.push(r);
    }

    let recycle_bytes = if cfg.empty_recycle_bin {
        let b = platform::recycle_bin_size();
        if b > 0 {
            logger.detail(&format!("Recycle Bin holds about {}", format_size(b)));
        }
        b
    } else {
        0
    };

    (reports, totals, recycle_bytes)
}

/// `plan_time` is the moment the scan ran. It is passed to `clean_target` so
/// files created or modified while the user was deciding are kept.
fn clean_all(
    cfg: &Config,
    logger: &mut Logger,
    plan_time: SystemTime,
    excludes: &Excludes,
) -> Totals {
    let targets = targets::build_targets(cfg);

    let mut totals = Totals::default();
    for t in &targets {
        let r = {
            let mut on_log = |line: &str| logger.detail(line);
            clean_target(
                t,
                cfg.min_age_for(t.category),
                plan_time,
                cfg.reboot_delete,
                excludes,
                &mut on_log,
            )
        };
        if r.exists {
            logger.detail(&format!(
                "{}: deleted {} files, freed {} ({} skipped)",
                r.label,
                format_number(r.files_deleted),
                format_size(r.bytes_freed),
                format_number(r.files_skipped)
            ));
        }
        totals.add(&r);
    }
    totals
}

struct CatSummary {
    category: Category,
    files: u64,
    bytes: u64,
    unreadable: u64,
}

/// Aggregate per-target reports into per-category totals (order preserved).
fn summarize_by_category(reports: &[Report]) -> Vec<CatSummary> {
    let mut out: Vec<CatSummary> = Vec::new();
    for r in reports {
        let Some(cat) = r.category else { continue };
        if !r.exists || (r.files_found == 0 && r.dirs_unreadable == 0) {
            continue;
        }
        if let Some(entry) = out.iter_mut().find(|e| e.category == cat) {
            entry.files += r.files_found;
            entry.bytes += r.bytes_found;
            entry.unreadable += r.dirs_unreadable;
        } else {
            out.push(CatSummary {
                category: cat,
                files: r.files_found,
                bytes: r.bytes_found,
                unreadable: r.dirs_unreadable,
            });
        }
    }
    out
}

fn age_note(cfg: &Config) -> String {
    let mut note = if cfg.min_age_hours == 0 {
        "Files of any age will be deleted.".to_string()
    } else {
        format!(
            "Files modified in the last {}h are kept (use --min-age 0 to remove everything).",
            cfg.min_age_hours
        )
    };
    if cfg.category_enabled(Category::Prefetch) && !cfg.min_age_explicit {
        note.push_str("\nPrefetch is a cache, so this rule does not apply to it.");
    }
    note
}

struct BinOutcome {
    freed: u64,
    failed: bool,
}

/// Empty the Recycle Bin and report what was genuinely freed. Re-queries the
/// size afterwards: the Shell happily reports success while leaving items
/// behind, and reporting the estimate would claim space that was never freed.
fn empty_bin(logger: &mut Logger) -> BinOutcome {
    let (before, after) = platform::empty_recycle_bin();
    if after < before {
        let freed = before - after;
        logger.info(&format!(
            "Recycle Bin emptied ({} freed).",
            format_size(freed)
        ));
        BinOutcome {
            freed,
            failed: false,
        }
    } else if before > 0 {
        logger.info(
            "Recycle Bin could not be emptied (files in use, or items owned by another user).",
        );
        BinOutcome {
            freed: 0,
            failed: true,
        }
    } else {
        logger.info("Recycle Bin was already empty.");
        BinOutcome {
            freed: 0,
            failed: false,
        }
    }
}

// -------------------------------------------------------------- GUI mode

fn gui_mode(cfg: &Config) -> u8 {
    let log_path = log_path_for(cfg, true);
    let mut logger = Logger::new(log_path.as_deref(), false, false);
    logger.info("Temp Cleaner started (GUI mode)");

    let excludes = Excludes::new(&cfg.excludes);
    let now = SystemTime::now();
    let free_before = platform::free_space_bytes(&std::env::temp_dir());

    // 1) Scan on a worker thread while a small busy window stays responsive.
    let busy = platform::show_busy("Temp Cleaner — scanning for temporary files…");
    let (reports, totals, recycle_bytes): ScanResult = {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let result = scan_all(cfg, &mut logger, now, &excludes);
                let _ = tx.send(result);
            });
            loop {
                match rx.try_recv() {
                    Ok(result) => break result,
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        platform::pump_messages();
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        break (Vec::new(), Totals::default(), 0);
                    }
                }
            }
        })
    };
    drop(busy);

    let scanned_any = reports.iter().any(|r| r.exists);
    if totals.files_found == 0 && recycle_bytes == 0 {
        let msg = if scanned_any {
            "Temp Cleaner\nNothing to clean — your temp folders are already tidy."
        } else {
            "Temp Cleaner\nNo cleanable locations were found."
        };
        logger.info(msg);
        platform::show_toast(msg, false);
        return EXIT_OK;
    }

    // 2) Let the user choose which categories to clean. The Recycle Bin is
    // unchecked by default — emptying it is the one thing users rarely
    // expect a temp-file cleaner to do on its own.
    let summaries = summarize_by_category(&reports);
    let mut choices: Vec<platform::Choice> = Vec::new();
    let mut choice_cats: Vec<Category> = Vec::new();
    for s in &summaries {
        let mut detail = if s.files > 0 {
            format!(
                "{} files — {}",
                format_number(s.files),
                format_size(s.bytes)
            )
        } else {
            String::new()
        };
        if s.unreadable > 0 {
            if !detail.is_empty() {
                detail.push_str("; ");
            }
            detail.push_str("some folders could not be read");
        }
        choices.push(platform::Choice {
            label: s.category.label().to_string(),
            detail,
            checked: true,
        });
        choice_cats.push(s.category);
    }
    if recycle_bytes > 0 {
        choices.push(platform::Choice {
            label: Category::RecycleBin.label().to_string(),
            detail: format!("about {}", format_size(recycle_bytes)),
            checked: false,
        });
        choice_cats.push(Category::RecycleBin);
    }

    let mut intro = String::from("Choose what to clean:");
    intro.push_str("\r\n");
    intro.push_str(&age_note(cfg).replace('\n', "\r\n"));
    if !platform::is_elevated() {
        intro.push_str(
            "\r\n\r\nNot running as Administrator: Windows temp, Prefetch and crash dumps will be skipped.",
        );
    }

    let selected =
        match platform::choose_categories("Temp Cleaner", &intro, &choices, log_path.as_deref()) {
            platform::ChoiceOutcome::Confirmed(values) => values,
            platform::ChoiceOutcome::Cancelled => {
                logger.info("User cancelled at the confirmation dialog.");
                return EXIT_OK;
            }
        };

    let mut chosen = cfg.clone();
    let mut any = false;
    for (i, ok) in selected.iter().enumerate() {
        let Some(cat) = choice_cats.get(i).copied() else {
            continue;
        };
        if *ok {
            any = true;
        } else if cat == Category::RecycleBin {
            chosen.empty_recycle_bin = false;
        } else if !chosen.skip.contains(&cat) {
            chosen.skip.push(cat);
        }
    }
    if !any {
        logger.info("Nothing was selected in the dialog.");
        platform::show_toast("Temp Cleaner\nNothing was selected.", false);
        return EXIT_OK;
    }

    // 3) Clean
    let done = clean_all(&chosen, &mut logger, now, &excludes);
    let mut freed = done.bytes_freed;
    let mut bin_failed = false;
    if chosen.empty_recycle_bin {
        let bin = empty_bin(&mut logger);
        freed += bin.freed;
        bin_failed = bin.failed;
    }
    if done.dirs_unreadable > 0 {
        logger.info(&format!(
            "{} folders could not be read (access denied — try running as Administrator).",
            format_number(done.dirs_unreadable)
        ));
    }

    let free_after = platform::free_space_bytes(&std::env::temp_dir());
    let mut summary = format!(
        "Temp Cleaner ✓\nDeleted {} files\nFreed {}",
        format_number(done.files_deleted),
        format_size(freed)
    );
    if let (Some(b), Some(a)) = (free_before, free_after) {
        summary.push_str(&format!(
            "\nDisk free: {} → {}",
            format_size(b),
            format_size(a)
        ));
    }
    if done.files_skipped > 0 {
        summary.push_str(&format!(
            "\nSkipped {} — {} in use, {} no access, {} recent",
            format_number(done.files_skipped),
            format_number(done.skipped_in_use),
            format_number(done.skipped_denied),
            format_number(done.skipped_recent)
        ));
    }
    if done.scheduled_reboot > 0 {
        summary.push_str(&format!(
            "\n{} queued for deletion at next boot",
            format_number(done.scheduled_reboot)
        ));
    } else if done.skipped_in_use > 0 {
        summary.push_str("\nRestart or use --reboot-delete for locked files");
    }
    if bin_failed {
        summary.push_str("\nRecycle Bin could not be emptied");
    }
    logger.info(&summary.replace('\n', " | "));
    logger.flush();
    platform::show_toast(&summary, true);

    if done.skipped_failures() > 0 || bin_failed {
        EXIT_PARTIAL
    } else {
        EXIT_OK
    }
}

// ---------------------------------------------------------- console mode

fn console_mode(cfg: &Config) -> u8 {
    let has_console = platform::attach_console();
    // Printing without a console (e.g. --silent under Task Scheduler)
    // would panic on the invalid stdout handle, so gate every print.
    let human = has_console && !cfg.json;
    macro_rules! outln {
        () => {
            if human {
                println!()
            }
        };
        ($($arg:tt)*) => {
            if human {
                println!($($arg)*)
            }
        };
    }
    let log_path = log_path_for(cfg, false);
    let mut logger = Logger::new(log_path.as_deref(), human, cfg.verbose);
    let excludes = Excludes::new(&cfg.excludes);
    let now = SystemTime::now();
    let elevated = platform::is_elevated();
    let free_before = platform::free_space_bytes(&std::env::temp_dir());

    logger.info(&format!(
        "Temp Cleaner {} — console mode",
        env!("CARGO_PKG_VERSION")
    ));
    logger.info(&age_note(cfg));

    if !elevated {
        outln!("Warning: not running as Administrator — Windows temp, Prefetch and");
        outln!("crash dumps will be reported as \"access denied\".");
        if cfg.reboot_delete {
            outln!("--reboot-delete also needs Administrator rights.");
        }
        logger.info("Not elevated: system locations cannot be cleaned.");
    }

    // 1) Scan and show the plan
    let (reports, totals, recycle_bytes) = scan_all(cfg, &mut logger, now, &excludes);
    let scanned_any = reports.iter().any(|r| r.exists) || cfg.empty_recycle_bin;
    if !scanned_any && recycle_bytes == 0 {
        logger.info("Nothing could be scanned (no target folders exist).");
        if has_console && cfg.json {
            println!(
                "{}",
                build_json(&JsonInput {
                    cfg,
                    reports: &reports,
                    totals: &totals,
                    recycle_bytes,
                    done: None,
                    freed: 0,
                    bin_failed: false,
                    free_before,
                    free_after: None,
                    elevated,
                    mode: "scan",
                })
            );
        }
        logger.flush();
        return EXIT_NOTHING_SCANNED;
    }

    outln!();
    outln!("Scan results:");
    for s in summarize_by_category(&reports) {
        if s.files == 0 {
            continue;
        }
        outln!(
            "  {:<32} {:>10} files  {:>12}",
            s.category.label(),
            format_number(s.files),
            format_size(s.bytes)
        );
    }
    for r in &reports {
        if r.dirs_unreadable > 0 {
            outln!("  {}: folder could not be read (access denied)", r.label);
        }
    }
    if cfg.empty_recycle_bin {
        outln!(
            "  {:<32} {:>10}        {:>12}",
            Category::RecycleBin.label(),
            "—",
            if recycle_bytes > 0 {
                format_size(recycle_bytes)
            } else {
                "(empty)".to_string()
            }
        );
    }
    outln!(
        "  {:<32} {:>10} files  {:>12}",
        "TOTAL",
        format_number(totals.files_found),
        format_size(totals.bytes_found + recycle_bytes)
    );

    // 2) Decide whether we may delete
    let may_delete = !cfg.dry_run && (cfg.yes || cfg.silent);
    if !may_delete {
        outln!();
        if cfg.dry_run {
            outln!("Dry run: nothing was deleted.");
        } else {
            outln!("Nothing was deleted. Re-run with --yes to clean,");
            outln!("or use --dry-run to only scan.");
        }
        logger.info("Finished without deleting (dry run / no --yes).");
        if has_console && cfg.json {
            println!(
                "{}",
                build_json(&JsonInput {
                    cfg,
                    reports: &reports,
                    totals: &totals,
                    recycle_bytes,
                    done: None,
                    freed: 0,
                    bin_failed: false,
                    free_before,
                    free_after: None,
                    elevated,
                    mode: "scan",
                })
            );
        }
        logger.flush();
        return EXIT_OK;
    }

    if totals.files_found == 0 && recycle_bytes == 0 && !cfg.empty_recycle_bin {
        outln!("\nNothing to delete.");
        logger.info("Nothing to delete.");
        if has_console && cfg.json {
            println!(
                "{}",
                build_json(&JsonInput {
                    cfg,
                    reports: &reports,
                    totals: &totals,
                    recycle_bytes,
                    done: Some(&totals),
                    freed: 0,
                    bin_failed: false,
                    free_before,
                    free_after: None,
                    elevated,
                    mode: "clean",
                })
            );
        }
        logger.flush();
        return EXIT_OK;
    }

    // 3) Clean
    outln!("\nCleaning...");
    let done = clean_all(cfg, &mut logger, now, &excludes);

    let mut freed = done.bytes_freed;
    let mut bin_failed = false;
    if cfg.empty_recycle_bin {
        let bin = empty_bin(&mut logger);
        freed += bin.freed;
        bin_failed = bin.failed;
        if bin_failed {
            outln!(
                "  Recycle Bin   : could not be emptied (files in use or owned by another user)"
            );
        }
    }
    let free_after = platform::free_space_bytes(&std::env::temp_dir());

    outln!();
    outln!("Done:");
    outln!("  Files deleted : {}", format_number(done.files_deleted));
    outln!("  Space freed   : {}", format_size(freed));
    outln!(
        "  Files skipped : {} (in use or too recent)",
        format_number(done.files_skipped)
    );
    if done.files_skipped > 0 {
        outln!("    too recent  : {}", format_number(done.skipped_recent));
        outln!("    in use      : {}", format_number(done.skipped_in_use));
        outln!("    access denied: {}", format_number(done.skipped_denied));
        outln!("    other       : {}", format_number(done.skipped_other));
        if done.skipped_denied > 0 {
            outln!("    → run as Administrator to clean those");
        }
    }
    outln!("  Folders removed: {}", format_number(done.dirs_removed));
    if done.dirs_unreadable > 0 {
        outln!(
            "  Folders unreadable: {} (access denied)",
            format_number(done.dirs_unreadable)
        );
    }
    if done.scheduled_reboot > 0 {
        outln!(
            "  Queued for next boot: {} (deleted by Windows at startup)",
            format_number(done.scheduled_reboot)
        );
    } else if done.skipped_in_use > 0 {
        outln!(
            "  → {} files are held open by Windows; run again with",
            format_number(done.skipped_in_use)
        );
        outln!("    --reboot-delete to remove them at the next startup,");
        outln!("    or restart the PC and clean while nothing is running.");
    }
    if let (Some(b), Some(a)) = (free_before, free_after) {
        outln!("  Disk free     : {} → {}", format_size(b), format_size(a));
    }
    logger.info(&format!(
        "Finished: deleted {} files, freed {}, skipped {} ({} recent, {} in use, {} denied), {} queued for next boot.",
        done.files_deleted,
        freed,
        done.files_skipped,
        done.skipped_recent,
        done.skipped_in_use,
        done.skipped_denied,
        done.scheduled_reboot
    ));

    if has_console && cfg.json {
        println!(
            "{}",
            build_json(&JsonInput {
                cfg,
                reports: &reports,
                totals: &totals,
                recycle_bytes,
                done: Some(&done),
                freed,
                bin_failed,
                free_before,
                free_after,
                elevated,
                mode: "clean",
            })
        );
    }
    logger.flush();

    if done.skipped_failures() > 0 || bin_failed {
        EXIT_PARTIAL
    } else {
        EXIT_OK
    }
}

// ---------------------------------------------------------------- JSON output

struct JsonInput<'a> {
    cfg: &'a Config,
    reports: &'a [Report],
    totals: &'a Totals,
    recycle_bytes: u64,
    done: Option<&'a Totals>,
    freed: u64,
    bin_failed: bool,
    free_before: Option<u64>,
    free_after: Option<u64>,
    elevated: bool,
    mode: &'a str,
}

fn json_opt(value: Option<u64>) -> String {
    match value {
        Some(v) => v.to_string(),
        None => "null".to_string(),
    }
}

fn build_json(i: &JsonInput) -> String {
    let mut s = String::new();
    s.push_str("{\n");
    s.push_str(&format!(
        "  \"version\": \"{}\",\n",
        env!("CARGO_PKG_VERSION")
    ));
    s.push_str(&format!("  \"mode\": \"{}\",\n", i.mode));
    s.push_str(&format!("  \"elevated\": {},\n", i.elevated));
    s.push_str(&format!("  \"min_age_hours\": {},\n", i.cfg.min_age_hours));
    s.push_str(&format!("  \"recycle_bin_bytes\": {},\n", i.recycle_bytes));
    s.push_str("  \"categories\": [\n");
    let mut first = true;
    for r in i.reports.iter().filter(|r| r.exists) {
        if !first {
            s.push_str(",\n");
        }
        first = false;
        let cat = r.category.map(|c| c.cli_name()).unwrap_or("unknown");
        s.push_str(&format!(
            "    {{\"category\": \"{}\", \"label\": \"{}\", \"files\": {}, \"bytes\": {}, \"deleted\": {}, \"freed\": {}, \"skipped\": {}, \"skipped_recent\": {}, \"skipped_in_use\": {}, \"skipped_denied\": {}, \"skipped_other\": {}, \"unreadable_dirs\": {}, \"queued_for_reboot\": {}}}",
            json_escape(cat),
            json_escape(&r.label),
            r.files_found,
            r.bytes_found,
            r.files_deleted,
            r.bytes_freed,
            r.files_skipped,
            r.skipped_recent,
            r.skipped_in_use,
            r.skipped_denied,
            r.skipped_other,
            r.dirs_unreadable,
            r.scheduled_reboot
        ));
    }
    s.push_str("\n  ],\n");
    let t = i.done.unwrap_or(i.totals);
    s.push_str(&format!(
        "  \"totals\": {{\"files\": {}, \"bytes\": {}, \"deleted\": {}, \"freed\": {}, \"skipped\": {}, \"skipped_recent\": {}, \"skipped_in_use\": {}, \"skipped_denied\": {}, \"skipped_other\": {}, \"queued_for_reboot\": {}}},\n",
        t.files_found,
        t.bytes_found,
        t.files_deleted,
        i.freed,
        t.files_skipped,
        t.skipped_recent,
        t.skipped_in_use,
        t.skipped_denied,
        t.skipped_other,
        t.scheduled_reboot
    ));
    s.push_str(&format!(
        "  \"free_space_before\": {},\n",
        json_opt(i.free_before)
    ));
    s.push_str(&format!(
        "  \"free_space_after\": {},\n",
        json_opt(i.free_after)
    ));
    s.push_str(&format!("  \"bin_failed\": {}\n", i.bin_failed));
    s.push_str("}\n");
    s
}

// --------------------------------------------------- category listing / tasks

fn list_categories(cfg: &Config) -> u8 {
    let mut all = cfg.clone();
    all.only = None;
    all.skip.clear();
    all.include_windows_update = true;
    all.include_previous_windows = true;
    all.include_other_users = true;
    all.include_browser_cache = true;
    all.empty_recycle_bin = true;
    let targets = targets::build_targets(&all);

    let mut text = String::from("Temp Cleaner — categories and locations\n\n");
    for cat in cli::ALL_CATEGORIES {
        text.push_str(&format!(
            "{} ({}){}\n",
            cat.label(),
            cat.cli_name(),
            if cat.is_opt_in() { " [opt-in]" } else { "" }
        ));
        if *cat == Category::RecycleBin {
            text.push_str("  all fixed drives (emptied through the Windows Shell)\n");
        } else {
            let mut found = false;
            for t in targets.iter().filter(|t| t.category == *cat) {
                text.push_str(&format!("  {}\n", t.path.display()));
                found = true;
            }
            if !found {
                text.push_str("  (no locations found on this machine)\n");
            }
        }
        text.push('\n');
    }

    if platform::attach_console() {
        print!("{}", text);
    } else {
        platform::info_box("Temp Cleaner — Categories", &text);
    }
    EXIT_OK
}

fn install_task(time: &str) -> Result<String, String> {
    let exe =
        std::env::current_exe().map_err(|e| format!("could not locate the executable: {e}"))?;
    let tr = format!("\"{}\" --silent", exe.display());
    let out = Command::new("schtasks")
        .args([
            "/Create", "/TN", TASK_NAME, "/TR", &tr, "/SC", "DAILY", "/ST", time, "/RL", "HIGHEST",
            "/F",
        ])
        .output()
        .map_err(|e| format!("could not run schtasks: {e}"))?;
    if out.status.success() {
        Ok(format!(
            "Scheduled task '{}' installed: runs daily at {} (as \"{}\" --silent).",
            TASK_NAME,
            time,
            exe.display()
        ))
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let std_out = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Err(if err.is_empty() { std_out } else { err })
    }
}

fn uninstall_task() -> Result<String, String> {
    let out = Command::new("schtasks")
        .args(["/Delete", "/TN", TASK_NAME, "/F"])
        .output()
        .map_err(|e| format!("could not run schtasks: {e}"))?;
    if out.status.success() {
        Ok(format!("Scheduled task '{}' removed.", TASK_NAME))
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let std_out = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Err(if err.is_empty() { std_out } else { err })
    }
}

fn run_scheduled_task(cfg: &Config) -> u8 {
    let result = if cfg.install_task {
        install_task(&cfg.task_time)
    } else {
        uninstall_task()
    };
    let (ok, msg) = match result {
        Ok(m) => (true, m),
        Err(e) => (false, e),
    };
    if platform::attach_console() {
        if ok {
            println!("{}", msg);
        } else {
            eprintln!("Error: {}", msg);
        }
    } else {
        platform::info_box("Temp Cleaner — Scheduled task", &msg);
    }
    if ok {
        EXIT_OK
    } else {
        EXIT_PARTIAL
    }
}
