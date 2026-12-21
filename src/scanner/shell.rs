use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
use windows_sys::Win32::System::Com::{
    CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED,
};
use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::UI::Shell::{
    ILCreateFromPathW, ILFree, SHFileOperationW, SHOpenFolderAndSelectItems, ShellExecuteExW,
    ShellExecuteW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_SILENT, FO_DELETE,
    SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW, SHFILEOPSTRUCTW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const DRIVE_REMOTE: u32 = 4;

/// Encode a Rust `&str` as null-terminated UTF-16 (`Vec<u16>`).
pub fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

/// Encode a Rust `&str` as double-null-terminated UTF-16 (required by `SHFileOperationW`).
fn to_wide_double_null(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain([0u16, 0u16])
        .collect()
}

/// Returns `true` if the current process has Administrator privileges (required for direct NTFS `$MFT` reads).
pub fn is_elevated() -> bool {
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut ret_len: u32 = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        );
        CloseHandle(token);
        ok != 0 && elevation.TokenIsElevated != 0
    }
}

/// Relaunch the current executable with UAC elevation (`runas`), optionally forwarding a scan path.
pub fn relaunch_as_admin(initial_path: Option<&str>) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("Не удалось определить путь к exe: {e}"))?;
    let exe_str = exe.to_string_lossy();
    let verb = to_wide_null("runas");
    let file = to_wide_null(&exe_str);
    let params_str = initial_path
        .map(|p| format!("\"{}\"", p.replace('"', "")))
        .unwrap_or_default();
    let params = to_wide_null(&params_str);

    let res = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            if params_str.is_empty() {
                std::ptr::null()
            } else {
                params.as_ptr()
            },
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if (res as isize) <= 32 {
        Err("Запуск от имени администратора отменён или завершился ошибкой.".to_owned())
    } else {
        Ok(())
    }
}

/// Open Windows Explorer at the exact parent folder with the specified file or folder selected.
/// Uses native Win32 `SHOpenFolderAndSelectItems` (works even with spaces, Cyrillic, commas, and UNC paths!)
/// with a `CommandExt::raw_arg` fallback (`explorer.exe /select,"<path>"`) that never escapes quotes.
pub fn reveal_in_explorer(path: &str) {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return;
    }

    // Drive root (`C:` / `C:\`) or UNC share root (`\\HOST\C$`) -> open folder directly
    let clean = trimmed.trim_end_matches('\\');
    if clean.len() == 2 && clean.ends_with(':') {
        let _ = Command::new("explorer.exe").arg(format!("{clean}\\")).spawn();
        return;
    }
    if let Some(unc_rest) = clean.strip_prefix(r"\\") {
        if unc_rest.split('\\').filter(|s| !s.is_empty()).count() <= 2 {
            let _ = Command::new("explorer.exe").arg(clean).spawn();
            return;
        }
    }

    let owned = clean.to_owned();
    std::thread::spawn(move || {
        let wide = to_wide_null(&owned);
        let ok = unsafe {
            let hr_init = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
            let pidl = ILCreateFromPathW(wide.as_ptr());
            let selected = if !pidl.is_null() {
                let hr = SHOpenFolderAndSelectItems(pidl, 0, std::ptr::null(), 0);
                ILFree(pidl);
                hr >= 0
            } else {
                false
            };
            if hr_init >= 0 {
                CoUninitialize();
            }
            selected
        };

        if !ok {
            // Unescaped raw argument fallback so Windows Explorer parses `/select,"C:\...\item"` accurately
            let _ = Command::new("explorer.exe")
                .raw_arg(format!("/select,\"{owned}\""))
                .spawn();
        }
    });
}

/// Open a terminal (Windows Terminal `wt.exe`, fallback to PowerShell) at `path`.
pub fn open_in_terminal(path: &str, is_dir: bool) {
    let dir = if is_dir {
        path.to_owned()
    } else {
        Path::new(path)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_owned())
    };
    if Command::new("wt.exe").args(["-d", &dir]).spawn().is_err() {
        let escaped = dir.replace('\'', "''");
        let _ = Command::new("powershell.exe")
            .args(["-NoExit", "-Command", &format!("Set-Location -LiteralPath '{escaped}'")])
            .spawn();
    }
}

/// Open the native Windows Properties dialog for a file or folder.
pub fn show_properties(path: &str) {
    let verb = to_wide_null("properties");
    let file = to_wide_null(path);
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_INVOKEIDLIST;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.nShow = SW_SHOWNORMAL;
        ShellExecuteExW(&mut info);
    }
}

/// Returns `true` if `path` resides on a remote SMB share (UNC path `\\...` or a mapped
/// network drive `DRIVE_REMOTE`). On remote paths Windows has NO Recycle Bin — deletion is permanent!
pub fn is_remote_path(path: &str) -> bool {
    let trimmed = path.trim();
    if trimmed.starts_with(r"\\") {
        // Long-path local prefix `\\?\C:\...` is local; `\\?\UNC\...` and `\\HOST\...` are remote!
        if let Some(rest) = trimmed.strip_prefix(r"\\?\") {
            return rest.len() >= 4 && rest[..4].eq_ignore_ascii_case(r"UNC\");
        }
        return true;
    }
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        let root = format!("{}:\\", (bytes[0] as char).to_ascii_uppercase());
        let wide = to_wide_null(&root);
        let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
        return kind == DRIVE_REMOTE;
    }
    false
}

/// Safely move a local file/folder to the Windows Recycle Bin (`FOF_ALLOWUNDO`), OR perform
/// explicit permanent deletion for remote SMB paths (where Windows does not support a Recycle Bin).
pub fn delete_path(path: &str, is_remote: bool) -> Result<(), String> {
    let wide = to_wide_double_null(path);
    unsafe {
        let mut op: SHFILEOPSTRUCTW = std::mem::zeroed();
        op.wFunc = FO_DELETE;
        op.pFrom = wide.as_ptr();
        op.fFlags = if is_remote {
            (FOF_NOCONFIRMATION | FOF_SILENT) as u16
        } else {
            (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT) as u16
        };
        let code = SHFileOperationW(&mut op);
        if code == 0 && op.fAnyOperationsAborted == 0 {
            Ok(())
        } else if is_remote {
            Err(format!(
                "Не удалось удалить сетевой объект (код {code}). Проверьте права записи и не занят ли файл."
            ))
        } else {
            Err(format!("Не удалось переместить в корзину (код {code})."))
        }
    }
}

/// Native folder picker dialog.
pub fn pick_folder_dialog() -> Option<String> {
    rfd::FileDialog::new()
        .set_title("Выберите папку для анализа")
        .pick_folder()
        .map(|p| p.to_string_lossy().into_owned())
}

/// Save interactive HTML report dialog.
pub fn save_html_dialog(default_name: &str, content: &str) -> Result<Option<String>, String> {
    let Some(path) = rfd::FileDialog::new()
        .set_title("Сохранить интерактивный HTML-отчёт DiskPulse")
        .set_file_name(default_name)
        .add_filter("Интерактивный отчёт HTML", &["html", "htm"])
        .save_file()
    else {
        return Ok(None);
    };
    std::fs::write(&path, content.as_bytes()).map_err(|e| format!("Ошибка записи HTML: {e}"))?;
    Ok(Some(path.to_string_lossy().into_owned()))
}

/// Save CSV export dialog.
pub fn save_csv_dialog(default_name: &str, content: &str) -> Result<Option<String>, String> {
    let Some(path) = rfd::FileDialog::new()
        .set_title("Экспорт отчёта DiskPulse (CSV)")
        .set_file_name(default_name)
        .add_filter("CSV таблица", &["csv"])
        .save_file()
    else {
        return Ok(None);
    };
    // Write UTF-8 with BOM so Excel on Windows opens Cyrillic seamlessly!
    let mut bytes = Vec::with_capacity(content.len() + 3);
    bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    bytes.extend_from_slice(content.as_bytes());
    std::fs::write(&path, bytes).map_err(|e| format!("Ошибка записи CSV: {e}"))?;
    Ok(Some(path.to_string_lossy().into_owned()))
}

/// Current working set memory of this process in bytes (for live footprint telemetry).
pub fn current_process_memory_bytes() -> u64 {
    unsafe {
        let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) != 0 {
            pmc.WorkingSetSize as u64
        } else {
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_unc_and_local_paths_accurately() {
        assert!(is_remote_path(r"\\PC-01\C$\Users\Ivan\backup.vhdx"));
        assert!(is_remote_path(r"\\192.168.1.45\D$\Archive.zip"));
        assert!(is_remote_path(r"\\?\UNC\FILESRV\Share\doc.pdf"));
        assert!(!is_remote_path(r"C:\Users\Ivan\backup.vhdx"));
        assert!(!is_remote_path(r"\\?\C:\Windows\Temp\a.tmp"));
    }
}
