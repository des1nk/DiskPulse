use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;

use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_BAD_NETPATH, ERROR_BAD_NET_NAME, ERROR_LOGON_FAILURE,
    ERROR_MORE_DATA, ERROR_SESSION_CREDENTIAL_CONFLICT, MAX_PATH, NO_ERROR,
};
use windows_sys::Win32::NetworkManagement::NetManagement::{
    NetApiBufferFree, NetServerEnum, NERR_Success, SERVER_INFO_100, SV_TYPE_SERVER,
    SV_TYPE_WORKSTATION,
};
use windows_sys::Win32::NetworkManagement::WNet::{
    WNetAddConnection2W, WNetCancelConnection2W, NETRESOURCEW, RESOURCETYPE_DISK,
};
use windows_sys::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDiskFreeSpaceW, GetDriveTypeW, GetLogicalDrives,
    GetVolumeInformationW, NetShareEnum,
};

use super::shell::to_wide_null;

const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const DRIVE_REMOTE: u32 = 4;
const DRIVE_CDROM: u32 = 5;
const DRIVE_RAMDISK: u32 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveKind {
    Fixed,
    Removable,
    Network,
    Optical,
    RamDisk,
    Other,
}

impl DriveKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Fixed => "Локальный",
            Self::Removable => "Съёмный",
            Self::Network => "Сетевой",
            Self::Optical => "Оптический",
            Self::RamDisk => "RAM-диск",
            Self::Other => "Диск",
        }
    }
}

#[derive(Clone, Debug)]
pub struct DriveInfo {
    pub letter: char,
    pub root: String,
    pub label: String,
    pub filesystem: String,
    pub kind: DriveKind,
    pub total_bytes: u64,
    pub free_bytes: u64,
}

impl DriveInfo {
    pub fn used_bytes(&self) -> u64 {
        self.total_bytes.saturating_sub(self.free_bytes)
    }

    pub fn used_ratio(&self) -> f32 {
        if self.total_bytes == 0 {
            0.0
        } else {
            (self.used_bytes() as f64 / self.total_bytes as f64) as f32
        }
    }

    pub fn is_ntfs(&self) -> bool {
        self.filesystem.eq_ignore_ascii_case("NTFS")
    }
}

#[derive(Clone, Debug)]
pub struct RemoteShareInfo {
    pub name: String,
    pub remark: String,
    pub is_admin_drive: bool,
}

#[derive(Clone, Debug, Default)]
pub struct RemoteCredentials {
    /// Empty means use current Windows Domain session (Kerberos / NTLM SSO).
    pub username: String,
    pub password: String,
}

impl RemoteCredentials {
    pub fn is_empty(&self) -> bool {
        self.username.trim().is_empty()
    }
}

/// Enumerate all ready local and mapped drives with capacity and filesystem metadata.
pub fn enumerate_local_drives() -> Vec<DriveInfo> {
    let mut drives = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for bit in 0..26u32 {
        if (mask & (1 << bit)) == 0 {
            continue;
        }
        let letter = (b'A' + bit as u8) as char;
        let root = format!("{letter}:\\");
        let wide_root = to_wide_null(&root);

        let raw_type = unsafe { GetDriveTypeW(wide_root.as_ptr()) };
        let kind = match raw_type {
            DRIVE_FIXED => DriveKind::Fixed,
            DRIVE_REMOVABLE => DriveKind::Removable,
            DRIVE_REMOTE => DriveKind::Network,
            DRIVE_CDROM => DriveKind::Optical,
            DRIVE_RAMDISK => DriveKind::RamDisk,
            _ => DriveKind::Other,
        };

        // Skip empty optical drives that report no capacity
        let (total_bytes, free_bytes) = get_disk_space(&root).unwrap_or((0, 0));
        if kind == DriveKind::Optical && total_bytes == 0 {
            continue;
        }

        let mut vol_name = [0u16; MAX_PATH as usize + 1];
        let mut fs_name = [0u16; MAX_PATH as usize + 1];
        let mut serial: u32 = 0;
        let mut max_comp: u32 = 0;
        let mut fs_flags: u32 = 0;

        let ok = unsafe {
            GetVolumeInformationW(
                wide_root.as_ptr(),
                vol_name.as_mut_ptr(),
                vol_name.len() as u32,
                &mut serial,
                &mut max_comp,
                &mut fs_flags,
                fs_name.as_mut_ptr(),
                fs_name.len() as u32,
            )
        };

        let (label, filesystem) = if ok != 0 {
            (wide_slice_to_string(&vol_name), wide_slice_to_string(&fs_name))
        } else {
            (String::new(), String::new())
        };

        drives.push(DriveInfo {
            letter,
            root,
            label,
            filesystem,
            kind,
            total_bytes,
            free_bytes,
        });
    }
    drives
}

/// Query `(total_bytes, free_bytes)` for a local drive (`C:\`), local folder, or remote UNC share (`\\HOST\C$`).
pub fn get_disk_space(path: &str) -> Option<(u64, u64)> {
    let mut normalized = path.trim().to_owned();
    if normalized.len() == 2 && normalized.ends_with(':') {
        normalized.push('\\');
    }
    let wide = to_wide_null(&normalized);
    let mut avail: u64 = 0;
    let mut total: u64 = 0;
    let mut free: u64 = 0;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut avail,
            &mut total,
            &mut free,
        )
    };
    if ok != 0 && total > 0 {
        Some((total, free))
    } else {
        None
    }
}

/// Query cluster size in bytes for accurate allocated-size rounding (defaults to 4096 if unavailable).
pub fn get_cluster_size(path: &str) -> u64 {
    let root = extract_volume_root(path);
    let wide = to_wide_null(&root);
    let mut sectors_per_cluster: u32 = 0;
    let mut bytes_per_sector: u32 = 0;
    let mut free_clusters: u32 = 0;
    let mut total_clusters: u32 = 0;
    let ok = unsafe {
        GetDiskFreeSpaceW(
            wide.as_ptr(),
            &mut sectors_per_cluster,
            &mut bytes_per_sector,
            &mut free_clusters,
            &mut total_clusters,
        )
    };
    if ok != 0 {
        let cluster = (sectors_per_cluster as u64) * (bytes_per_sector as u64);
        if cluster >= 512 && cluster <= 64 * 1024 * 1024 {
            return cluster;
        }
    }
    4096
}

fn extract_volume_root(path: &str) -> String {
    let p = path.trim();
    if p.starts_with(r"\\") {
        // UNC: \\HOST\SHARE\... -> \\HOST\SHARE\
        let rest = &p[2..];
        let mut parts = rest.split('\\').filter(|s| !s.is_empty());
        if let (Some(host), Some(share)) = (parts.next(), parts.next()) {
            return format!(r"\\{host}\{share}\");
        }
    } else if p.len() >= 2 && p.as_bytes()[1] == b':' {
        return format!("{}:\\", &p[..1]);
    }
    p.to_owned()
}

/// Normalize host input (strips leading `\\` or trailing slashes/spaces).
pub fn sanitize_host(raw: &str) -> String {
    raw.trim().trim_start_matches('\\').trim_end_matches('\\').to_owned()
}

/// Build canonical UNC path `\\HOST\SHARE` (or `\\HOST\C$\subpath`).
pub fn build_unc_path(host: &str, share_or_drive: &str, subpath: &str) -> String {
    let h = sanitize_host(host);
    let mut s = share_or_drive.trim().trim_matches('\\').to_owned();
    if s.len() == 1 && s.as_bytes()[0].is_ascii_alphabetic() {
        s.push('$');
    } else if s.len() == 2 && s.ends_with(':') {
        s.pop();
        s.push('$');
    }
    let sub = subpath.trim().trim_matches('\\');
    if sub.is_empty() {
        format!(r"\\{h}\{s}")
    } else {
        format!(r"\\{h}\{s}\{sub}")
    }
}

/// Establish an authenticated SMB connection to `\\HOST\SHARE` (or `\\HOST\IPC$`) if explicit credentials are given.
/// If `creds.is_empty()`, relies on current Windows Domain Kerberos/NTLM single sign-on.
pub fn ensure_remote_connection(unc_root: &str, creds: &RemoteCredentials) -> Result<(), String> {
    if creds.is_empty() {
        return Ok(());
    }
    let mut remote_name = to_wide_null(unc_root);
    let user_w = to_wide_null(creds.username.trim());
    let pass_w = to_wide_null(&creds.password);

    let mut nr: NETRESOURCEW = unsafe { std::mem::zeroed() };
    nr.dwType = RESOURCETYPE_DISK;
    nr.lpRemoteName = remote_name.as_mut_ptr();

    let err = unsafe {
        WNetAddConnection2W(
            &nr,
            pass_w.as_ptr(),
            user_w.as_ptr(),
            0,
        )
    };
    if err == NO_ERROR {
        return Ok(());
    }
    if err == ERROR_SESSION_CREDENTIAL_CONFLICT {
        // Drop existing session to this UNC root and retry once cleanly
        let _ = unsafe { WNetCancelConnection2W(remote_name.as_ptr(), 0, 1) };
        let retry = unsafe {
            WNetAddConnection2W(&nr, pass_w.as_ptr(), user_w.as_ptr(), 0)
        };
        if retry == NO_ERROR {
            return Ok(());
        }
        return Err(format_win32_error(retry, unc_root));
    }
    Err(format_win32_error(err, unc_root))
}

/// Disconnect a previously opened SMB connection (best effort).
pub fn disconnect_remote(unc_root: &str) {
    let remote_name = to_wide_null(unc_root);
    unsafe {
        WNetCancelConnection2W(remote_name.as_ptr(), 0, 0);
    }
}

/// SHARE_INFO_1 layout (level 1 for `NetShareEnum`).
#[repr(C)]
struct ShareInfo1 {
    shi1_netname: *mut u16,
    shi1_type: u32,
    shi1_remark: *mut u16,
}

const STYPE_DISKTREE: u32 = 0;
const STYPE_SPECIAL: u32 = 0x8000_0000;
const STYPE_MASK: u32 = 0x0FFF_FFFF;

/// Enumerate disk & admin shares (`C$`, `D$`, etc.) on a remote domain computer using `NetShareEnum`.
pub fn enumerate_remote_shares(
    host: &str,
    creds: &RemoteCredentials,
) -> Result<Vec<RemoteShareInfo>, String> {
    let clean_host = sanitize_host(host);
    if clean_host.is_empty() {
        return Err("Введите имя компьютера или IP-адрес.".to_owned());
    }
    if !creds.is_empty() {
        let ipc = format!(r"\\{clean_host}\IPC$");
        ensure_remote_connection(&ipc, creds)?;
    }

    let server_w = to_wide_null(&format!(r"\\{clean_host}"));
    let mut buf_ptr: *mut u8 = std::ptr::null_mut();
    let mut entries_read: u32 = 0;
    let mut total_entries: u32 = 0;
    let mut resume_handle: u32 = 0;

    let status = unsafe {
        NetShareEnum(
            server_w.as_ptr(),
            1,
            &mut buf_ptr,
            u32::MAX, // MAX_PREFERRED_LENGTH
            &mut entries_read,
            &mut total_entries,
            &mut resume_handle,
        )
    };

    if status != NERR_Success && status != ERROR_MORE_DATA {
        if !buf_ptr.is_null() {
            unsafe {
                NetApiBufferFree(buf_ptr.cast());
            }
        }
        return Err(format_win32_error(status, &format!(r"\\{clean_host}")));
    }

    let mut result = Vec::new();
    if !buf_ptr.is_null() {
        if entries_read > 0 {
            unsafe {
                let slice = std::slice::from_raw_parts(
                    buf_ptr as *const ShareInfo1,
                    entries_read as usize,
                );
                for item in slice {
                    let base_type = item.shi1_type & STYPE_MASK;
                    if base_type != STYPE_DISKTREE {
                        continue;
                    }
                    let name = wide_ptr_to_string(item.shi1_netname);
                    if name.eq_ignore_ascii_case("IPC$") || name.eq_ignore_ascii_case("PRINT$") {
                        continue;
                    }
                    let remark = wide_ptr_to_string(item.shi1_remark);
                    let is_admin_drive = (item.shi1_type & STYPE_SPECIAL) != 0
                        && name.len() == 2
                        && name.ends_with('$')
                        && name.as_bytes()[0].is_ascii_alphabetic();
                    result.push(RemoteShareInfo {
                        name,
                        remark,
                        is_admin_drive,
                    });
                }
            }
        }
        unsafe {
            NetApiBufferFree(buf_ptr.cast());
        }
    }

    // Sort admin drives (C$, D$, ...) first, then alphabetical shares
    result.sort_by(|a, b| {
        b.is_admin_drive
            .cmp(&a.is_admin_drive)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    Ok(result)
}

/// Discover visible computers in the current Windows domain / workgroup via `NetServerEnum`.
pub fn discover_domain_computers() -> Result<Vec<String>, String> {
    let mut buf_ptr: *mut u8 = std::ptr::null_mut();
    let mut entries_read: u32 = 0;
    let mut total_entries: u32 = 0;
    let mut resume_handle: u32 = 0;

    let status = unsafe {
        NetServerEnum(
            std::ptr::null(),
            100,
            &mut buf_ptr,
            u32::MAX,
            &mut entries_read,
            &mut total_entries,
            SV_TYPE_WORKSTATION | SV_TYPE_SERVER,
            std::ptr::null(),
            &mut resume_handle,
        )
    };

    if status != NERR_Success && status != ERROR_MORE_DATA {
        if !buf_ptr.is_null() {
            unsafe {
                NetApiBufferFree(buf_ptr.cast());
            }
        }
        return Err(format!(
            "Служба обзора домена недоступна (код {status}). Введите имя ПК или IP вручную."
        ));
    }

    let mut hosts = Vec::new();
    if !buf_ptr.is_null() {
        if entries_read > 0 {
            unsafe {
                let slice = std::slice::from_raw_parts(
                    buf_ptr as *const SERVER_INFO_100,
                    entries_read as usize,
                );
                for entry in slice {
                    let name = wide_ptr_to_string(entry.sv100_name);
                    if !name.is_empty() {
                        hosts.push(name);
                    }
                }
            }
        }
        unsafe {
            NetApiBufferFree(buf_ptr.cast());
        }
    }
    hosts.sort_unstable();
    hosts.dedup();
    Ok(hosts)
}

/// Translate common Windows / SMB / Domain error codes into clear Russian diagnostics.
pub fn format_win32_error(code: u32, target: &str) -> String {
    match code {
        ERROR_ACCESS_DENIED => format!(
            "Отказано в доступе к {target} (код 5). Проверьте права администратора домена или укажите логин/пароль."
        ),
        ERROR_BAD_NETPATH => format!(
            "Компьютер {target} недоступен в сети (код 53). Проверьте имя ПК, DNS и порт SMB 445."
        ),
        ERROR_BAD_NET_NAME => format!(
            "Сетевой ресурс {target} не найден (код 67). Проверьте, включены ли административные шары (C$)."
        ),
        ERROR_LOGON_FAILURE => format!(
            "Ошибка входа на {target} (код 1326): неверное имя пользователя (DOMAIN\\User) или пароль."
        ),
        ERROR_SESSION_CREDENTIAL_CONFLICT => format!(
            "Конфликт активной SMB-сессии с {target} (код 1219). Закройте подключения к этому ПК или оставьте поля входа пустыми для доменного SSO."
        ),
        _ => format!("Сетевая ошибка Windows при обращении к {target} (код {code})."),
    }
}

fn wide_slice_to_string(slice: &[u16]) -> String {
    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    OsString::from_wide(&slice[..end])
        .to_string_lossy()
        .into_owned()
}

unsafe fn wide_ptr_to_string(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while *ptr.add(len) != 0 && len < 1024 {
        len += 1;
    }
    OsString::from_wide(std::slice::from_raw_parts(ptr, len))
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unc_path_normalization() {
        assert_eq!(build_unc_path(r"  \\WS-FIN01\ ", "C", ""), r"\\WS-FIN01\C$");
        assert_eq!(build_unc_path("WS-FIN01", "D:", "Users\\Admin"), r"\\WS-FIN01\D$\Users\Admin");
        assert_eq!(build_unc_path("192.168.1.50", "C$", ""), r"\\192.168.1.50\C$");
        assert_eq!(build_unc_path("filesrv", "SharedDocs", "2026"), r"\\filesrv\SharedDocs\2026");
    }

    #[test]
    fn enumerates_local_drives_with_c() {
        let drives = enumerate_local_drives();
        assert!(drives.iter().any(|d| d.letter == 'C' && d.total_bytes > 0));
    }
}
