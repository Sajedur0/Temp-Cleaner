# 🧹 Temp Cleaner

<div align="center">

<img src="https://raw.githubusercontent.com/Sajedur0/Temp-Cleaner/main/assets/icon.ico" alt="Temp Cleaner" width="128" style="filter: drop-shadow(0 0 10px rgba(0,0,0,0.3)); margin: 10px 0;">

**A fast, safe temporary-file cleaner for Windows — written in Rust.**

[![Release](https://img.shields.io/github/v/release/Sajedur0/Temp-Cleaner?label=%20&color=2f6feb)](https://github.com/Sajedur0/Temp-Cleaner/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/Sajedur0/Temp-Cleaner/total?color=2f6feb)](https://github.com/Sajedur0/Temp-Cleaner/releases)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D6?logo=windows&logoColor=white)](https://www.microsoft.com/windows)
[![Built with Rust](https://img.shields.io/badge/built%20with-Rust-DEA584?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![License](https://img.shields.io/badge/license-Apache--2.0-green)](LICENSE)

</div>

---

## ✨ Features

- 📊 Smart Scan - Detects all cleanable locations with one pass
- 🛡️ Safe by Default - Keeps files modified within 24 hours
- 💾 Honest Reporting - Exact counts of deleted, freed, and skipped files
- 🔒 Protected Paths - Refuses system folders and drive roots
- 🔗 Symlink Safe - Removes links without following targets
- 📢 Toast Notifications - Summary pops up after each run
- ⚡ CLI Power - Full command-line interface for automation
- 📦 Zero Footprint - Single native binary, no runtime dependencies
- 🕒 Scheduled Cleaning - Task Scheduler integration ready
- 🌐 Windows Only - Optimized for Windows 10/11

---

## ⚡ How to Use

### GUI Mode (recommended)

```
TempCleaner.exe
```

1. **Scan** - A dialog shows per-category breakdown
2. **Confirm** - Default is **No**; press **Yes** to clean
3. **Summary** - Toast notification appears with results

### Console Mode

```
TempCleaner.exe --dry-run    # Scan only, see what would be freed
TempCleaner.exe --yes        # Clean everything (24h rule)
TempCleaner.exe --yes --min-age 0  # Clean everything, any age
TempCleaner.exe --silent     # Silent mode for Task Scheduler
```

### Quick Start

```powershell
# Look, don't touch
TempCleaner.exe --dry-run

# Happy with the list? Clean it
TempCleaner.exe --yes

# Or just double-click and press Yes
```

---

## 👨‍💻 Developer

**Temp Cleaner** ❤️ developed by **Sajedur0**

- GitHub: [https://github.com/Sajedur0/Temp-Cleaner](https://github.com/Sajedur0/Temp-Cleaner)
- License: Apache-2.0
- Version: 1.1.0

---

<div align="center">

<p>If Temp Cleaner freed some space for you, consider giving the repo a ⭐</p>

</div>