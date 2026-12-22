//! OS integration: console attachment, message boxes, the toast popup, the
//! category chooser, the scanning indicator, free-space queries and the
//! Recycle Bin. The real implementation is Windows-only; on other platforms
//! these become harmless stubs so the crate compiles and its unit tests run
//! anywhere.

use std::path::Path;
#[cfg(windows)]
use std::path::PathBuf;
#[cfg(windows)]
use std::ptr::null_mut;
#[cfg(windows)]
use std::sync::Mutex;

#[cfg(windows)]
use winapi::shared::basetsd::LONG_PTR;
#[cfg(windows)]
use winapi::shared::minwindef::{DWORD, LPARAM, LRESULT, UINT, WPARAM};
#[cfg(windows)]
use winapi::shared::ntdef::LUID;
#[cfg(windows)]
use winapi::shared::windef::{HBRUSH, HFONT, HMENU, HWND, POINT, RECT};
#[cfg(windows)]
use winapi::um::fileapi::{
    CreateFileW, GetDiskFreeSpaceExW, GetDriveTypeW, GetFileAttributesW, GetLogicalDrives,
    SetFileAttributesW, INVALID_FILE_ATTRIBUTES, OPEN_EXISTING,
};
#[cfg(windows)]
use winapi::um::handleapi::{CloseHandle, INVALID_HANDLE_VALUE};
#[cfg(windows)]
use winapi::um::libloaderapi::GetModuleHandleW;
#[cfg(windows)]
use winapi::um::processenv::{GetStdHandle, SetStdHandle};
#[cfg(windows)]
use winapi::um::processthreadsapi::{GetCurrentProcess, OpenProcessToken};
#[cfg(windows)]
use winapi::um::securitybaseapi::{AdjustTokenPrivileges, GetTokenInformation};
#[cfg(windows)]
use winapi::um::shellapi::{
    SHEmptyRecycleBinW, SHQueryRecycleBinW, ShellExecuteW, SHERB_NOCONFIRMATION,
    SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHQUERYRBINFO,
};
#[cfg(windows)]
use winapi::um::winbase::{
    LookupPrivilegeValueW, MoveFileExW, DRIVE_FIXED, MOVEFILE_DELAY_UNTIL_REBOOT, STD_ERROR_HANDLE,
    STD_OUTPUT_HANDLE,
};
#[cfg(windows)]
use winapi::um::wincon::{AttachConsole, ATTACH_PARENT_PROCESS};
#[cfg(windows)]
use winapi::um::wingdi::*;
#[cfg(windows)]
use winapi::um::winnt::{
    TokenElevation, TokenElevationType, TokenElevationTypeDefault, FILE_ATTRIBUTE_READONLY,
    FILE_SHARE_WRITE, GENERIC_WRITE, HANDLE, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_ELEVATION, TOKEN_ELEVATION_TYPE, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
#[cfg(windows)]
use winapi::um::winreg::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
#[cfg(windows)]
use winapi::um::winuser::*;

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

// ------------------------------------------------------- privileges / admin

/// Privileges that let an elevated process delete files whose ACL would
/// otherwise refuse it (classic backup/cleanup technique). They are only
/// granted if the token already holds them — this never escalates rights, it
/// only *enables* ones the user already has.
#[cfg(windows)]
const CLEANUP_PRIVILEGES: [&str; 3] = [
    "SeBackupPrivilege",
    "SeRestorePrivilege",
    "SeTakeOwnershipPrivilege",
];

/// Enable the privileges above for this process. Best effort: silently does
/// nothing when the process is not elevated (a limited token does not hold
/// them at all) or when the API calls fail.
#[cfg(windows)]
pub fn enable_cleanup_privileges() {
    unsafe {
        let mut token: HANDLE = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token) == 0 {
            return;
        }
        for name in CLEANUP_PRIVILEGES {
            let mut luid: LUID = std::mem::zeroed();
            if LookupPrivilegeValueW(std::ptr::null(), wide(name).as_ptr(), &mut luid) == 0 {
                continue;
            }
            let mut tp: TOKEN_PRIVILEGES = std::mem::zeroed();
            tp.PrivilegeCount = 1;
            tp.Privileges[0] = LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            };
            AdjustTokenPrivileges(
                token,
                0,
                &mut tp,
                std::mem::size_of::<TOKEN_PRIVILEGES>() as DWORD,
                null_mut(),
                null_mut(),
            );
        }
        CloseHandle(token);
    }
}

#[cfg(not(windows))]
pub fn enable_cleanup_privileges() {}

/// Is this process running with a full administrator token? Used to warn
/// the user: without elevation `C:\Windows\Temp` and `C:\Windows\Prefetch`
/// cannot be cleaned and every file there is reported as "access denied".
#[cfg(windows)]
pub fn is_elevated() -> bool {
    unsafe {
        let mut token: HANDLE = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        // TokenIsElevated is 0 when UAC is off (there is no split token to
        // elevate), so a "default" elevation type counts as running with full
        // rights too.
        let mut elevation: TOKEN_ELEVATION = std::mem::zeroed();
        let mut returned: DWORD = 0;
        let queried = GetTokenInformation(
            token,
            TokenElevation,
            &mut elevation as *mut _ as *mut _,
            std::mem::size_of::<TOKEN_ELEVATION>() as DWORD,
            &mut returned,
        );
        let mut kind: TOKEN_ELEVATION_TYPE = 0;
        let mut kind_len: DWORD = 0;
        let kind_queried = GetTokenInformation(
            token,
            TokenElevationType,
            &mut kind as *mut _ as *mut _,
            std::mem::size_of::<TOKEN_ELEVATION_TYPE>() as DWORD,
            &mut kind_len,
        );
        CloseHandle(token);
        (queried != 0 && elevation.TokenIsElevated != 0)
            || (kind_queried != 0 && kind == TokenElevationTypeDefault)
    }
}

#[cfg(not(windows))]
pub fn is_elevated() -> bool {
    true
}

/// Relaunch ourselves with the `runas` verb, i.e. through a UAC prompt, and
/// return true if the elevated copy was started (the caller should then
/// exit).
///
/// The embedded manifest is `asInvoker` so `--help`, `--dry-run` and unit
/// tests never trigger UAC; the double-click GUI flow calls this to obtain
/// the Administrator rights that `C:\Windows\Temp` and `Prefetch` need. It is
/// deliberately **not** used for console/`--silent` runs: a scheduled task
/// has nobody to answer a UAC prompt, and a CLI process must not lose its
/// output and exit code to a new process.
#[cfg(windows)]
pub fn relaunch_as_admin() -> bool {
    unsafe {
        let exe = match std::env::current_exe() {
            Ok(p) => p,
            Err(_) => return false,
        };
        let file = wide(&exe.to_string_lossy());
        let verb = wide("runas");
        // ShellExecute returns a value > 32 when the new process started.
        // Anything else means failure — including the user cancelling UAC,
        // in which case we simply carry on un-elevated.
        ShellExecuteW(
            null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        ) as isize
            > 32
    }
}

#[cfg(not(windows))]
pub fn relaunch_as_admin() -> bool {
    false
}

/// Clear the read-only attribute so a file can be deleted. Returns true when
/// an attribute was actually changed.
#[cfg(windows)]
pub fn clear_readonly_attribute(path: &Path) -> bool {
    unsafe {
        let wide_path = wide(&path.to_string_lossy());
        let attrs = GetFileAttributesW(wide_path.as_ptr());
        if attrs == INVALID_FILE_ATTRIBUTES || attrs & FILE_ATTRIBUTE_READONLY == 0 {
            return false;
        }
        SetFileAttributesW(wide_path.as_ptr(), attrs & !FILE_ATTRIBUTE_READONLY) != 0
    }
}

#[cfg(not(windows))]
pub fn clear_readonly_attribute(_path: &std::path::Path) -> bool {
    false
}

/// Queue a file for deletion at the next system start.
///
/// This is the **only** way to remove a file another process holds open
/// without delete sharing — which is exactly the case for Windows' own
/// Prefetch records, some thumbnail databases and locked service caches.
/// `MoveFileEx` never opens the file itself: it only writes the name into
/// `HKLM\...\Session Manager\PendingFileRenameOperations`, so a sharing
/// violation cannot stop it. That also means it needs Administrator rights,
/// and nothing is removed until the machine restarts.
///
/// Returns true when the deletion was queued.
#[cfg(windows)]
pub fn schedule_delete_on_reboot(path: &Path) -> bool {
    // MoveFileEx refuses to queue a read-only file, so clear the attribute
    // first (harmless: we are about to delete it anyway).
    clear_readonly_attribute(path);
    unsafe {
        let wide_path = wide(&path.to_string_lossy());
        MoveFileExW(
            wide_path.as_ptr(),
            std::ptr::null(),
            MOVEFILE_DELAY_UNTIL_REBOOT,
        ) != 0
    }
}

#[cfg(not(windows))]
pub fn schedule_delete_on_reboot(_path: &std::path::Path) -> bool {
    false
}

// ------------------------------------------------------------ console I/O

/// Attach to the parent process console (needed because this is a
/// `windows_subsystem = "windows"` binary: it starts with no console and
/// invalid std handles). Returns true when printing to stdout will work.
/// Must be called before the first `println!`.
#[cfg(windows)]
pub fn attach_console() -> bool {
    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            // Maybe a console is already attached (launched from a shell
            // that gave us valid handles).
            let h = GetStdHandle(STD_OUTPUT_HANDLE);
            return !h.is_null() && h != INVALID_HANDLE_VALUE;
        }
        // Point Rust's stdout/stderr at the console we just attached to.
        let conout = CreateFileW(
            wide("CONOUT$").as_ptr(),
            GENERIC_WRITE,
            FILE_SHARE_WRITE,
            null_mut(),
            OPEN_EXISTING,
            0,
            null_mut(),
        );
        if !conout.is_null() && conout != INVALID_HANDLE_VALUE {
            SetStdHandle(STD_OUTPUT_HANDLE, conout);
            SetStdHandle(STD_ERROR_HANDLE, conout);
        }
        true
    }
}

#[cfg(not(windows))]
pub fn attach_console() -> bool {
    true
}

// ------------------------------------------------------------- dialog box

/// Simple OK information box.
#[cfg(windows)]
pub fn info_box(title: &str, text: &str) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(text).as_ptr(),
            wide(title).as_ptr(),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

#[cfg(not(windows))]
pub fn info_box(_title: &str, text: &str) {
    println!("{}", text);
}

/// One selectable row in the GUI chooser.
#[derive(Clone, Debug)]
pub struct Choice {
    pub label: String,
    pub detail: String,
    pub checked: bool,
}

/// What the user did in the chooser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChoiceOutcome {
    /// One bool per `Choice`, in the same order.
    Confirmed(Vec<bool>),
    Cancelled,
}

#[cfg(windows)]
const DLG_ID_CLEAN: usize = 1001;
#[cfg(windows)]
const DLG_ID_LOG: usize = 1003;
#[cfg(windows)]
const DLG_ID_CANCEL: usize = 2; // IDCANCEL
#[cfg(windows)]
const DLG_CHECKBOX_BASE: usize = 100;

#[cfg(windows)]
struct DialogState {
    checkboxes: Vec<HWND>,
    result: Option<Vec<bool>>,
    font: HFONT,
    log_path: Option<PathBuf>,
}

#[cfg(windows)]
fn scale_for_dpi(value: i32) -> i32 {
    let dpi = unsafe { GetDpiForSystem() } as i32;
    let dpi = if dpi <= 0 { 96 } else { dpi };
    (value * dpi + 48) / 96
}

#[cfg(windows)]
fn work_area_near_cursor() -> RECT {
    unsafe {
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        if !monitor.is_null() {
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<MONITORINFO>() as DWORD;
            if GetMonitorInfoW(monitor, &mut info) != 0 {
                return info.rcWork;
            }
        }
        let mut work: RECT = std::mem::zeroed();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut work as *mut _ as *mut _, 0);
        work
    }
}

#[cfg(windows)]
unsafe fn create_ui_font(pixel_size: i32) -> HFONT {
    CreateFontW(
        -pixel_size,
        0,
        0,
        0,
        FW_NORMAL as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32,
        CLIP_DEFAULT_PRECIS as u32,
        CLEARTYPE_QUALITY as u32,
        DEFAULT_PITCH as u32,
        wide("Segoe UI").as_ptr(),
    )
}

#[cfg(windows)]
unsafe fn register_class(
    class_name: &[u16],
    proc: unsafe extern "system" fn(HWND, UINT, WPARAM, LPARAM) -> LRESULT,
    background: HBRUSH,
) {
    let hinst = GetModuleHandleW(null_mut());
    let wc = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: null_mut(),
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hbrBackground: background,
        lpszMenuName: null_mut(),
        lpszClassName: class_name.as_ptr(),
    };
    RegisterClassW(&wc);
}

#[cfg(windows)]
unsafe fn open_path(path: &Path) {
    let file = wide(&path.to_string_lossy());
    let verb = wide("open");
    ShellExecuteW(
        null_mut(),
        verb.as_ptr(),
        file.as_ptr(),
        std::ptr::null(),
        std::ptr::null(),
        SW_SHOWNORMAL,
    );
}

/// Modal chooser with one checkbox per cleaning category. "Cancel" is the
/// default button, so deleting always stays a deliberate choice.
#[cfg(windows)]
pub fn choose_categories(
    title: &str,
    intro: &str,
    choices: &[Choice],
    log_path: Option<&Path>,
) -> ChoiceOutcome {
    unsafe {
        let class_name = wide("TempCleanerChoices");
        register_class(&class_name, choose_proc, GetSysColorBrush(COLOR_BTNFACE));
        let hinst = GetModuleHandleW(null_mut());

        let margin = scale_for_dpi(16);
        let width = scale_for_dpi(560);
        let intro_h = scale_for_dpi(100);
        let row_h = scale_for_dpi(26);
        let button_h = scale_for_dpi(30);
        let button_w = scale_for_dpi(96);
        let gap = scale_for_dpi(8);
        let footer_gap = scale_for_dpi(14);
        let footer_y = margin + intro_h + row_h * choices.len() as i32 + footer_gap;
        let client_h = footer_y + button_h + margin + scale_for_dpi(4);

        let style = WS_POPUP | WS_CAPTION | WS_SYSMENU;
        let ex_style = WS_EX_DLGMODALFRAME | WS_EX_TOPMOST;
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: client_h,
        };
        AdjustWindowRectEx(&mut rc, style, 0, ex_style);
        let outer_w = rc.right - rc.left;
        let outer_h = rc.bottom - rc.top;
        let work = work_area_near_cursor();
        let x = work.left + ((work.right - work.left) - outer_w).max(0) / 2;
        let y = work.top + ((work.bottom - work.top) - outer_h).max(0) / 2;

        let font = create_ui_font(scale_for_dpi(15));
        let state = Box::new(DialogState {
            checkboxes: Vec::with_capacity(choices.len()),
            result: None,
            font,
            log_path: log_path.map(Path::to_path_buf),
        });
        let state_ptr = Box::into_raw(state);

        let hwnd = CreateWindowExW(
            ex_style,
            class_name.as_ptr(),
            wide(title).as_ptr(),
            style,
            x,
            y,
            outer_w,
            outer_h,
            null_mut(),
            null_mut(),
            hinst,
            state_ptr as *mut _,
        );
        if hwnd.is_null() {
            let state = Box::from_raw(state_ptr);
            DeleteObject(state.font as _);
            return ChoiceOutcome::Cancelled;
        }
        let state = &mut *state_ptr;

        let intro_ctrl = CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            wide(intro).as_ptr(),
            WS_CHILD | WS_VISIBLE | SS_LEFT,
            margin,
            margin,
            width - 2 * margin,
            intro_h,
            hwnd,
            null_mut(),
            hinst,
            null_mut(),
        );
        if !intro_ctrl.is_null() {
            SendMessageW(intro_ctrl, WM_SETFONT, state.font as usize, 1);
        }

        for (i, choice) in choices.iter().enumerate() {
            let label = if choice.detail.is_empty() {
                choice.label.clone()
            } else {
                format!("{}  —  {}", choice.label, choice.detail)
            };
            let cb = CreateWindowExW(
                0,
                wide("BUTTON").as_ptr(),
                wide(&label).as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX,
                margin,
                margin + intro_h + row_h * i as i32,
                width - 2 * margin,
                row_h,
                hwnd,
                (DLG_CHECKBOX_BASE + i) as usize as HMENU,
                hinst,
                null_mut(),
            );
            if !cb.is_null() {
                SendMessageW(cb, WM_SETFONT, state.font as usize, 1);
                SendMessageW(
                    cb,
                    BM_SETCHECK,
                    if choice.checked {
                        BST_CHECKED as WPARAM
                    } else {
                        BST_UNCHECKED as WPARAM
                    },
                    0,
                );
                state.checkboxes.push(cb);
            }
        }

        let cancel_x = width - margin - button_w;
        let clean_x = cancel_x - gap - button_w;
        let make_button = |text: &str, id: usize, bx: i32, default: bool| -> HWND {
            let btn_style = if default {
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON
            } else {
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON
            };
            let h = CreateWindowExW(
                0,
                wide("BUTTON").as_ptr(),
                wide(text).as_ptr(),
                btn_style,
                bx,
                footer_y,
                button_w,
                button_h,
                hwnd,
                id as usize as HMENU,
                hinst,
                null_mut(),
            );
            if !h.is_null() {
                SendMessageW(h, WM_SETFONT, state.font as usize, 1);
            }
            h
        };
        make_button("Cancel", DLG_ID_CANCEL, cancel_x, true);
        make_button("Clean", DLG_ID_CLEAN, clean_x, false);
        if state.log_path.is_some() {
            make_button("Open log", DLG_ID_LOG, margin, false);
        }

        let focus = GetDlgItem(hwnd, DLG_ID_CANCEL as i32);
        if !focus.is_null() {
            SetFocus(focus);
        }
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
        SetForegroundWindow(hwnd);

        let mut msg: MSG = std::mem::zeroed();
        loop {
            let r = GetMessageW(&mut msg, null_mut(), 0, 0);
            if r <= 0 {
                break;
            }
            if IsDialogMessageW(hwnd, &mut msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        let result = (*state_ptr).result.take();
        let state = Box::from_raw(state_ptr);
        DeleteObject(state.font as _);
        match result {
            Some(values) => ChoiceOutcome::Confirmed(values),
            None => ChoiceOutcome::Cancelled,
        }
    }
}

#[cfg(windows)]
unsafe extern "system" fn choose_proc(hwnd: HWND, msg: UINT, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = lp as *const CREATESTRUCTW;
        if !cs.is_null() {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*cs).lpCreateParams as LONG_PTR);
        }
    }
    let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut DialogState;
    match msg {
        WM_COMMAND => {
            let id = (wp & 0xFFFF) as usize;
            if !state.is_null() {
                let state = &mut *state;
                if id == DLG_ID_CLEAN {
                    let values: Vec<bool> = state
                        .checkboxes
                        .iter()
                        .map(|cb| SendMessageW(*cb, BM_GETCHECK, 0, 0) != 0)
                        .collect();
                    state.result = Some(values);
                    DestroyWindow(hwnd);
                } else if id == DLG_ID_CANCEL {
                    state.result = None;
                    DestroyWindow(hwnd);
                } else if id == DLG_ID_LOG {
                    if let Some(path) = &state.log_path {
                        open_path(path);
                    }
                }
            }
            0
        }
        WM_CLOSE => {
            if !state.is_null() {
                (*state).result = None;
            }
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[cfg(not(windows))]
pub fn choose_categories(
    _title: &str,
    intro: &str,
    choices: &[Choice],
    _log_path: Option<&Path>,
) -> ChoiceOutcome {
    println!("{}", intro);
    for c in choices {
        println!(
            "  [{}] {}{}",
            if c.checked { "x" } else { " " },
            c.label,
            if c.detail.is_empty() {
                String::new()
            } else {
                format!(" — {}", c.detail)
            }
        );
    }
    ChoiceOutcome::Cancelled
}

// -------------------------------------------------------- scanning indicator

/// Small "working…" window shown while the scan runs. Dropping it closes the
/// window.
#[cfg(windows)]
pub struct Busy {
    hwnd: HWND,
    font: HFONT,
    class_name: Vec<u16>,
}

#[cfg(windows)]
impl Drop for Busy {
    fn drop(&mut self) {
        unsafe {
            if !self.hwnd.is_null() {
                DestroyWindow(self.hwnd);
            }
            if !self.font.is_null() {
                DeleteObject(self.font as _);
            }
            UnregisterClassW(self.class_name.as_ptr(), GetModuleHandleW(null_mut()));
        }
    }
}

#[cfg(not(windows))]
pub struct Busy;

#[cfg(windows)]
unsafe extern "system" fn busy_proc(hwnd: HWND, msg: UINT, wp: WPARAM, lp: LPARAM) -> LRESULT {
    DefWindowProcW(hwnd, msg, wp, lp)
}

#[cfg(windows)]
pub fn show_busy(text: &str) -> Busy {
    unsafe {
        let class_name = wide("TempCleanerBusy");
        register_class(&class_name, busy_proc, GetSysColorBrush(COLOR_BTNFACE));
        let hinst = GetModuleHandleW(null_mut());
        let width = scale_for_dpi(340);
        let height = scale_for_dpi(76);
        let work = work_area_near_cursor();
        let x = work.left + ((work.right - work.left) - width).max(0) / 2;
        let y = work.top + ((work.bottom - work.top) - height).max(0) / 2;
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class_name.as_ptr(),
            wide("Temp Cleaner").as_ptr(),
            WS_POPUP | WS_BORDER,
            x,
            y,
            width,
            height,
            null_mut(),
            null_mut(),
            hinst,
            null_mut(),
        );
        let mut font: HFONT = null_mut();
        if !hwnd.is_null() {
            font = create_ui_font(scale_for_dpi(15));
            let ctrl = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                wide(text).as_ptr(),
                WS_CHILD | WS_VISIBLE | SS_CENTER,
                scale_for_dpi(10),
                scale_for_dpi(14),
                width - scale_for_dpi(20),
                height - scale_for_dpi(24),
                hwnd,
                null_mut(),
                hinst,
                null_mut(),
            );
            if !ctrl.is_null() {
                SendMessageW(ctrl, WM_SETFONT, font as usize, 1);
            }
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            UpdateWindow(hwnd);
        }
        Busy {
            hwnd,
            font,
            class_name,
        }
    }
}

#[cfg(not(windows))]
pub fn show_busy(_text: &str) -> Busy {
    Busy
}

/// Process pending window messages (keeps the busy window responsive while
/// the scan runs on a worker thread).
#[cfg(windows)]
pub fn pump_messages() {
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

#[cfg(not(windows))]
pub fn pump_messages() {}

// ------------------------------------------------------------------- toast

#[cfg(windows)]
const TOAST_DURATION_MS: u32 = 7000;
#[cfg(windows)]
const TOAST_WIDTH_DIP: i32 = 360;
#[cfg(windows)]
const MARGIN_DIP: i32 = 12;

#[cfg(windows)]
struct ToastState {
    text: String,
    success: bool,
    dark: bool,
}

#[cfg(windows)]
static TOAST_STATE: Mutex<Option<ToastState>> = Mutex::new(None);

#[cfg(windows)]
fn toast_snapshot() -> (String, bool, bool) {
    match TOAST_STATE.lock() {
        Ok(guard) => match guard.as_ref() {
            Some(s) => (s.text.clone(), s.success, s.dark),
            None => (String::new(), true, false),
        },
        Err(_) => (String::new(), true, false),
    }
}

/// Does Windows use the dark app theme (`AppsUseLightTheme == 0`)?
#[cfg(windows)]
fn system_uses_dark_theme() -> bool {
    unsafe {
        let subkey = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
        let value = wide("AppsUseLightTheme");
        let mut data: DWORD = 1;
        let mut size: DWORD = std::mem::size_of::<DWORD>() as DWORD;
        let status = RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            &mut data as *mut DWORD as *mut _,
            &mut size,
        );
        status == 0 && data == 0
    }
}

/// Height a block of text needs when word-wrapped to `width` pixels.
#[cfg(windows)]
unsafe fn measure_text_height(text: &str, width: i32, font: HFONT) -> i32 {
    let hdc = GetDC(null_mut());
    if hdc.is_null() {
        return 0;
    }
    let old = SelectObject(hdc, font as _);
    let mut text_wide = wide(text);
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: 0,
    };
    DrawTextW(
        hdc,
        text_wide.as_mut_ptr(),
        -1,
        &mut rect,
        DT_LEFT | DT_WORDBREAK | DT_CALCRECT | DT_NOPREFIX,
    );
    SelectObject(hdc, old);
    ReleaseDC(null_mut(), hdc);
    rect.bottom - rect.top
}

#[cfg(windows)]
unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: UINT, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);

            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let (text, success, dark) = toast_snapshot();

            let (bg, fg): ((u8, u8, u8), (u8, u8, u8)) = if dark {
                ((32, 33, 36), (255, 255, 255))
            } else {
                ((244, 244, 244), (32, 33, 36))
            };
            let bg_brush = CreateSolidBrush(RGB(bg.0, bg.1, bg.2));
            FillRect(hdc, &rc, bg_brush);
            DeleteObject(bg_brush as _);

            // Accent bar on the left: green = cleaned, blue = nothing to do
            let (r, g, b) = if success {
                (76, 175, 80)
            } else {
                (66, 133, 244)
            };
            let accent = CreateSolidBrush(RGB(r, g, b));
            let bar = RECT {
                left: 0,
                top: 0,
                right: scale_for_dpi(5),
                bottom: rc.bottom,
            };
            FillRect(hdc, &bar, accent);
            DeleteObject(accent as _);

            let font = create_ui_font(scale_for_dpi(16));
            let old = SelectObject(hdc, font as _);
            SetBkMode(hdc, TRANSPARENT as i32);
            SetTextColor(hdc, RGB(fg.0, fg.1, fg.2));

            let text_wide = wide(&text);
            let mut tr = RECT {
                left: scale_for_dpi(20),
                top: scale_for_dpi(14),
                right: rc.right - scale_for_dpi(12),
                bottom: rc.bottom - scale_for_dpi(12),
            };
            DrawTextW(
                hdc,
                text_wide.as_ptr(),
                -1,
                &mut tr,
                DT_LEFT | DT_WORDBREAK | DT_NOPREFIX,
            );

            SelectObject(hdc, old);
            DeleteObject(font as _);
            EndPaint(hwnd, &ps);
            0
        }
        WM_TIMER => {
            KillTimer(hwnd, 1);
            DestroyWindow(hwnd);
            0
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Show the auto-dismissing toast on the monitor under the mouse pointer.
/// `success = false` renders a blue "nothing to clean" variant. The height
/// grows to fit the summary and everything scales with the system DPI; the
/// colours follow the Windows light/dark app theme.
#[cfg(windows)]
pub fn show_toast(text: &str, success: bool) {
    let dark = system_uses_dark_theme();
    if let Ok(mut slot) = TOAST_STATE.lock() {
        *slot = Some(ToastState {
            text: text.to_string(),
            success,
            dark,
        });
    }

    unsafe {
        let class_name = wide("TempCleanerToast");
        register_class(&class_name, wnd_proc, null_mut());

        let width = scale_for_dpi(TOAST_WIDTH_DIP);
        let pad_left = scale_for_dpi(20);
        let pad_right = scale_for_dpi(12);
        let pad_y = scale_for_dpi(14);
        let text_width = (width - pad_left - pad_right).max(scale_for_dpi(120));

        let font = create_ui_font(scale_for_dpi(16));
        let text_height = measure_text_height(text, text_width, font);
        DeleteObject(font as _);
        let height = (text_height + pad_y * 2).clamp(scale_for_dpi(92), scale_for_dpi(520));
        let work = work_area_near_cursor();
        let margin = scale_for_dpi(MARGIN_DIP);
        let x = (work.right - width - margin).max(work.left);
        let y = (work.bottom - height - margin).max(work.top);

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class_name.as_ptr(),
            wide("Temp Cleaner").as_ptr(),
            WS_POPUP,
            x,
            y,
            width,
            height,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null_mut()),
            null_mut(),
        );
        if hwnd.is_null() {
            return;
        }

        // Rounded corners
        let rounded = scale_for_dpi(14);
        let rgn = CreateRoundRectRgn(0, 0, width + 1, height + 1, rounded, rounded);
        SetWindowRgn(hwnd, rgn, 1);

        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        UpdateWindow(hwnd);
        SetTimer(hwnd, 1, TOAST_DURATION_MS, None);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

#[cfg(not(windows))]
pub fn show_toast(text: &str, _success: bool) {
    println!("{}", text);
}

// ------------------------------------------------------------- free space

/// Bytes available to the current user on the volume holding `path`.
#[cfg(windows)]
pub fn free_space_bytes(path: &Path) -> Option<u64> {
    unsafe {
        let mut available: u64 = 0;
        let wide_path = wide(&path.to_string_lossy());
        let ok = GetDiskFreeSpaceExW(
            wide_path.as_ptr(),
            &mut available as *mut u64 as *mut _,
            null_mut(),
            null_mut(),
        );
        if ok != 0 {
            Some(available)
        } else {
            None
        }
    }
}

#[cfg(not(windows))]
pub fn free_space_bytes(_path: &Path) -> Option<u64> {
    None
}

// ------------------------------------------------------------ recycle bin

/// Root paths (`C:\`) of every *fixed* drive on this machine.
///
/// Only fixed drives take part in the Recycle Bin work. Counting removable
/// drives and empty card readers was the old behaviour and it produced a
/// phantom "Recycle Bin" size that could never be emptied (a CD-ROM drive has
/// no bin at all, and `SHEmptyRecycleBin` cannot clear one).
#[cfg(windows)]
fn fixed_drive_roots() -> Vec<String> {
    let mut roots = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26u32 {
        if mask & (1u32 << i) == 0 {
            continue;
        }
        let root = format!("{}:\\", (b'A' + i as u8) as char);
        let wide_root = wide(&root);
        let kind = unsafe { GetDriveTypeW(wide_root.as_ptr()) };
        if kind == DRIVE_FIXED {
            roots.push(root);
        }
    }
    roots
}

/// Size of one drive's Recycle Bin, as reported by the Shell itself — the
/// same number Explorer shows. Returns `None` when the Shell call fails.
#[cfg(windows)]
fn query_recycle_bin(root: &str) -> Option<u64> {
    unsafe {
        let mut info: SHQUERYRBINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHQUERYRBINFO>() as DWORD;
        if SHQueryRecycleBinW(wide(root).as_ptr(), &mut info) < 0 {
            return None;
        }
        Some(if info.i64Size > 0 {
            info.i64Size as u64
        } else {
            0
        })
    }
}

/// Fallback: sum the real files under `<drive>:\$Recycle.Bin`, used only when
/// the Shell refuses to answer (it needs a logged-on interactive session).
#[cfg(windows)]
fn recycle_bin_size_by_walking() -> u64 {
    fn dir_size(path: &Path) -> u64 {
        let mut total = 0u64;
        let mut stack = vec![path.to_path_buf()];
        while let Some(dir) = stack.pop() {
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    if let Ok(meta) = std::fs::symlink_metadata(entry.path()) {
                        if meta.is_dir() && !meta.file_type().is_symlink() {
                            stack.push(entry.path());
                        } else {
                            total += meta.len();
                        }
                    }
                }
            }
        }
        total
    }

    fixed_drive_roots()
        .iter()
        .map(|root| dir_size(&Path::new(root).join("$Recycle.Bin")))
        .sum()
}

/// How much space the Recycle Bin of every fixed drive is using.
///
/// Querying the Shell (instead of walking `$Recycle.Bin` ourselves) matters:
/// the walk sees *every* user's bin plus orphaned SID folders left behind by
/// deleted accounts, while `SHEmptyRecycleBin` only removes what the Shell
/// considers recyclable. That mismatch is why the bin used to keep showing a
/// size no matter how often it was cleaned.
#[cfg(windows)]
pub fn recycle_bin_size() -> u64 {
    let mut total = 0u64;
    let mut queried_any = false;
    for root in fixed_drive_roots() {
        if let Some(bytes) = query_recycle_bin(&root) {
            queried_any = true;
            total += bytes;
        }
    }
    if queried_any {
        total
    } else {
        recycle_bin_size_by_walking()
    }
}

#[cfg(not(windows))]
pub fn recycle_bin_size() -> u64 {
    0
}

/// Combined flags for `SHEmptyRecycleBinW`: no prompt, no progress, no sound.
#[cfg(windows)]
const EMPTY_FLAGS: DWORD = SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND;

/// Empty the Recycle Bin, without confirmation or progress UI.
///
/// Returns the size `(before, after)` so the caller can report what was
/// genuinely freed. The size is re-queried afterwards because
/// `SHEmptyRecycleBinW` happily returns success while leaving items behind
/// (files in use, or a bin owned by another user), and because it reports
/// failure when the bin was already empty.
///
/// Drives are emptied one at a time in addition to the "all drives" call: on
/// some systems the `NULL` root silently skips drives.
#[cfg(windows)]
pub fn empty_recycle_bin() -> (u64, u64) {
    let before = recycle_bin_size();
    unsafe {
        SHEmptyRecycleBinW(null_mut(), std::ptr::null(), EMPTY_FLAGS);
        for root in fixed_drive_roots() {
            SHEmptyRecycleBinW(null_mut(), wide(&root).as_ptr(), EMPTY_FLAGS);
        }
    }
    let after = recycle_bin_size();
    (before, after)
}

#[cfg(not(windows))]
pub fn empty_recycle_bin() -> (u64, u64) {
    (0, 0)
}
