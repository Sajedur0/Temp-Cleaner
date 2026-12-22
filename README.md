# 🧹 Temp Cleaner

<div align="center">

<img src="https://raw.githubusercontent.com/Sajedur0/Temp-Cleaner/main/assets/icon.ico" alt="Temp Cleaner app icon" width="128">

**A fast, safety-minded temporary-file cleaner for Windows, written in Rust.**

[![Downloads](https://img.shields.io/github/downloads/Sajedur0/Temp-Cleaner/total?color=2f6feb)](https://github.com/Sajedur0/Temp-Cleaner/releases)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D6?logo=windows&logoColor=white)](https://www.microsoft.com/windows)
[![Built with Rust](https://img.shields.io/badge/built%20with-Rust-DEA584?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![License](https://img.shields.io/badge/license-Apache--2.0-green)](LICENSE)

</div>

Temp Cleaner scans common temporary-file locations and helps reclaim disk space. Use the graphical interface for a guided cleanup, or run the command-line options for previews, automation, and scheduled jobs.

## ✨ Features

- **Review before cleaning:** The graphical flow scans first and asks you to confirm; console runs also require an explicit `--yes` or `--silent` flag to delete files.
- **Keeps recent files by default:** Files modified in the last 24 hours are preserved unless you choose another age threshold.
- **Clear results:** See deleted, skipped, and reclaimed file totals.
- **Safety checks:** Protected system paths are refused, and symbolic links are removed without following their targets.
- **Useful cleanup categories:** Covers user and Windows temporary files, caches, crash dumps, and the Recycle Bin, with selected categories available as opt-ins.
- **Automation support:** Includes dry runs, JSON output, logging, configuration files, and Windows Task Scheduler integration.
- **Lightweight:** A native Windows executable with no separate runtime dependency.

## 🚀 Getting started

Download the executable from [GitHub Releases](https://github.com/Sajedur0/Temp-Cleaner/releases), then double-click it to open the guided cleanup.

1. Temp Cleaner scans supported locations and shows a category breakdown.
2. Review the results and choose which categories to clean.
3. Confirm the cleanup. The default choice is **No**.
4. Review the completion notification for the results.

Some Windows locations require running as Administrator. Without elevation, those locations may be skipped.

## 💻 Command-line use

Open PowerShell or Command Prompt in the folder containing `TempCleaner.exe`.

```powershell
# Preview the scan without deleting anything
.\TempCleaner.exe --dry-run

# Clean eligible files, preserving files modified in the last 24 hours
.\TempCleaner.exe --yes

# Include files of any age
.\TempCleaner.exe --yes --min-age 0

# Run without a GUI, for scripts or Task Scheduler
.\TempCleaner.exe --silent

# Print detailed information about skipped files
.\TempCleaner.exe --dry-run --verbose
```

Console mode does not delete files unless `--yes` or `--silent` is supplied. A dry run only reports what would be cleaned.

### Common options

| Option | Description |
| --- | --- |
| `--dry-run` | Scan and report without deleting files. |
| `--yes`, `-y` | Confirm deletion in console mode. |
| `--silent`, `-s` | Run without a GUI; implies `--yes`. |
| `--min-age <HOURS>` | Set the minimum file age to clean. The default is 24 hours; `0` includes all ages. |
| `--only <LIST>` | Clean only the comma-separated categories listed. |
| `--skip <LIST>` | Exclude the comma-separated categories listed. |
| `--exclude <PATH>` | Exclude a file or folder pattern. Can be repeated; supports `*` and `?`. |
| `--browser-cache` | Include supported browser caches. Profiles, passwords, and history are not touched. |
| `--windows-update` | Include the Windows Update download cache. |
| `--previous-windows` | Include previous Windows setup files. This removes the ability to roll back to the previous installation. |
| `--json` | Print scan or cleanup results as JSON. |
| `--list-categories` | Show available categories and their target locations. |
| `--help` | Show all command-line options. |

For the full option list, run:

```powershell
.\TempCleaner.exe --help
```

## 🕒 Schedule a daily cleanup

Create a daily Windows Task Scheduler job (the default time is 03:00):

```powershell
.\TempCleaner.exe --install-task
```

Set a different time using 24-hour `HH:MM` format:

```powershell
.\TempCleaner.exe --install-task --task-time 02:30
```

Remove the job when it is no longer needed:

```powershell
.\TempCleaner.exe --uninstall-task
```

## 🛡️ Safety notes

- Run `--dry-run` first to review what the scan finds.
- Recent files are kept by default. `--min-age 0` removes that age threshold.
- Windows Update downloads and previous Windows installation files are opt-in. Previous installation files cannot be restored after deletion.
- Administrator access may be needed to clean some Windows locations or other users' temporary folders.
- Files held open by Windows may be skipped unless the optional reboot-delete behavior is enabled.

## 👨‍💻 Development

Temp Cleaner is developed by [Sajedur0](https://github.com/Sajedur0).

- [Contributing guide](CONTRIBUTING.md)
- [Security policy](SECURITY.md)
- [Apache-2.0 license](LICENSE)

---

<div align="center">

If Temp Cleaner helped free up disk space, consider giving the repository a ⭐

</div>
