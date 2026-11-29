//! Small Windows helpers (windows-sys). On other systems they return neutral values.

/// True while the workstation is locked (Win+L).
/// The input desktop is not switchable AND the lock screen (LogonUI.exe) is running —
/// so a UAC prompt (also a secure desktop) does not count as "locked".
pub fn session_locked() -> bool {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::StationsAndDesktops::{
            CloseDesktop, OpenInputDesktop, SwitchDesktop, DESKTOP_SWITCHDESKTOP,
        };
        let h = OpenInputDesktop(0, 0, DESKTOP_SWITCHDESKTOP);
        let switchable = if h.is_null() {
            false
        } else {
            let ok = SwitchDesktop(h) != 0;
            CloseDesktop(h);
            ok
        };
        !switchable && process_running("logonui.exe")
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(windows)]
fn process_running(name_lower: &str) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut pe: PROCESSENTRY32W = std::mem::zeroed();
        pe.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut found = false;
        if Process32FirstW(snap, &mut pe) != 0 {
            loop {
                let len = pe
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(pe.szExeFile.len());
                let exe = String::from_utf16_lossy(&pe.szExeFile[..len]).to_lowercase();
                if exe == name_lower {
                    found = true;
                    break;
                }
                if Process32NextW(snap, &mut pe) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
        found
    }
}

/// Milliseconds since the last keyboard or mouse input in this session.
pub fn idle_ms() -> u64 {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::SystemInformation::GetTickCount;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
        let mut lii = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        if GetLastInputInfo(&mut lii) == 0 {
            return 0;
        }
        GetTickCount().wrapping_sub(lii.dwTime) as u64
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// Bit mask of drive letters (bit 0 = A:).
pub fn logical_drives() -> u32 {
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::Storage::FileSystem::GetLogicalDrives()
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// Returns false if another FidoClavio is already running (named mutex).
pub fn single_instance() -> bool {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
        use windows_sys::Win32::System::Threading::CreateMutexW;
        let name: Vec<u16> = "Global\\FidoClavio-single-instance\0"
            .encode_utf16()
            .collect();
        let h = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if h.is_null() {
            return true;
        }
        // The handle is intentionally kept open for the life of the process.
        GetLastError() != ERROR_ALREADY_EXISTS
    }
    #[cfg(not(windows))]
    {
        true
    }
}

/// Window title — used to find our own window when eframe has stopped painting it (hidden).
pub const WINDOW_TITLE: &str = "FidoClavio — BitLocker + FIDO2";

/// Shows and focuses the main window directly through Win32. eframe may stop running frames
/// while the window is hidden in the tray, so viewport commands alone might not bring it back.
pub fn show_main_window() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
        };
        let title: Vec<u16> = WINDOW_TITLE
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
        if !hwnd.is_null() {
            ShowWindow(hwnd, SW_SHOW);
            ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd);
        }
    }
}
