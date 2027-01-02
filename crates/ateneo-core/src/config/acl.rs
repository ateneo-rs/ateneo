// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![expect(
    unsafe_code,
    reason = "calls the Windows security APIs for the ACL of ateneo.toml and the data folder"
)]

use std::fs::{File, OpenOptions};
use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_NOT_SUPPORTED, GENERIC_ALL, GENERIC_READ, GENERIC_WRITE, HANDLE, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, GetNamedSecurityInfoW, SE_FILE_OBJECT, SetSecurityInfo,
};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_FLAGS, ACE_HEADER, ACL, ACL_REVISION, ACL_SIZE_INFORMATION,
    AclSizeInformation, AddAccessAllowedAceEx, CONTAINER_INHERIT_ACE, CopySid, CreateWellKnownSid,
    DACL_SECURITY_INFORMATION, EqualSid, GetAce, GetAclInformation, GetLengthSid,
    GetTokenInformation, InitializeAcl, LookupAccountSidW, OBJECT_INHERIT_ACE,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_MAX_SID_SIZE,
    TOKEN_QUERY, TOKEN_USER, TokenUser, WELL_KNOWN_SID_TYPE, WinBuiltinAdministratorsSid,
    WinLocalSystemSid,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ALL_ACCESS, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_READ_ATTRIBUTES, FILE_READ_DATA, GetVolumeInformationByHandleW, WRITE_DAC,
};
use windows_sys::Win32::System::SystemServices::{
    ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE, FILE_PERSISTENT_ACLS,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::core::PWSTR;

use super::{FileAccess, Reader};

pub const ACCESS: u32 = GENERIC_WRITE | WRITE_DAC | FILE_READ_ATTRIBUTES;

const READ_RIGHTS: u32 = FILE_READ_DATA | GENERIC_READ | GENERIC_ALL;

#[derive(Debug)]
pub struct Sid(Vec<u32>);

impl Sid {
    fn current_user() -> io::Result<Self> {
        let mut token: HANDLE = null_mut();
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut length = 0;
        unsafe { GetTokenInformation(token, TokenUser, null_mut(), 0, &raw mut length) };
        let mut buffer = vec![0u64; (length as usize).div_ceil(size_of::<u64>())];
        let read = unsafe {
            GetTokenInformation(
                token,
                TokenUser,
                buffer.as_mut_ptr().cast(),
                length,
                &raw mut length,
            )
        };
        let error = io::Error::last_os_error();
        unsafe { CloseHandle(token) };
        if read == 0 {
            return Err(error);
        }
        let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
        Self::copy(user.User.Sid)
    }

    fn well_known(kind: WELL_KNOWN_SID_TYPE) -> io::Result<Self> {
        let mut size = SECURITY_MAX_SID_SIZE;
        let mut words = vec![0u32; (size as usize).div_ceil(size_of::<u32>())];
        if unsafe { CreateWellKnownSid(kind, null_mut(), words.as_mut_ptr().cast(), &raw mut size) }
            == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(words))
    }

    fn copy(sid: PSID) -> io::Result<Self> {
        let length = unsafe { GetLengthSid(sid) };
        let mut words = vec![0u32; (length as usize).div_ceil(size_of::<u32>())];
        if unsafe { CopySid(length, words.as_mut_ptr().cast(), sid) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(words))
    }

    fn as_psid(&self) -> PSID {
        self.0.as_ptr().cast_mut().cast()
    }

    fn len(&self) -> usize {
        unsafe { GetLengthSid(self.as_psid()) as usize }
    }

    fn name(&self) -> String {
        self.account().or_else(|| self.text()).unwrap_or_default()
    }

    fn account(&self) -> Option<String> {
        let mut name_length = 0;
        let mut domain_length = 0;
        let mut kind = 0;
        unsafe {
            LookupAccountSidW(
                null(),
                self.as_psid(),
                null_mut(),
                &raw mut name_length,
                null_mut(),
                &raw mut domain_length,
                &raw mut kind,
            )
        };
        if name_length == 0 {
            return None;
        }
        let mut name = vec![0u16; name_length as usize];
        domain_length = domain_length.max(1);
        let mut domain = vec![0u16; domain_length as usize];
        let found = unsafe {
            LookupAccountSidW(
                null(),
                self.as_psid(),
                name.as_mut_ptr(),
                &raw mut name_length,
                domain.as_mut_ptr(),
                &raw mut domain_length,
                &raw mut kind,
            )
        };
        if found == 0 {
            return None;
        }
        name.truncate(name_length as usize);
        domain.truncate(domain_length as usize);
        let name = String::from_utf16_lossy(&name);
        let domain = String::from_utf16_lossy(&domain);
        Some(if domain.is_empty() {
            name
        } else {
            format!("{domain}\\{name}")
        })
    }

    fn text(&self) -> Option<String> {
        let mut text: PWSTR = null_mut();
        if unsafe { ConvertSidToStringSidW(self.as_psid(), &raw mut text) } == 0 {
            return None;
        }
        #[expect(
            clippy::maybe_infinite_iter,
            reason = "Windows ends the text with a zero"
        )]
        let length = (0..)
            .take_while(|&index| unsafe { *text.add(index) } != 0)
            .count();
        let value = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, length) });
        unsafe { LocalFree(text.cast()) };
        Some(value)
    }
}

impl PartialEq for Sid {
    fn eq(&self, other: &Self) -> bool {
        unsafe { EqualSid(self.as_psid(), other.as_psid()) != 0 }
    }
}

fn trusted() -> io::Result<[Sid; 3]> {
    Ok([
        Sid::current_user()?,
        Sid::well_known(WinLocalSystemSid)?,
        Sid::well_known(WinBuiltinAdministratorsSid)?,
    ])
}

pub fn protect(file: &File) -> io::Result<()> {
    protect_with(file, 0)
}

pub fn protect_folder(path: &Path) -> io::Result<()> {
    let folder = OpenOptions::new()
        .access_mode(ACCESS)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    protect_with(&folder, OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE)
}

fn protect_with(file: &File, inherit: ACE_FLAGS) -> io::Result<()> {
    let handle = file.as_raw_handle();
    let mut flags = 0;
    if unsafe {
        GetVolumeInformationByHandleW(
            handle,
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            &raw mut flags,
            null_mut(),
            0,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if flags & FILE_PERSISTENT_ACLS == 0 {
        return Err(io::Error::from_raw_os_error(
            ERROR_NOT_SUPPORTED.cast_signed(),
        ));
    }

    let sids = trusted()?;
    let ace = size_of::<ACCESS_ALLOWED_ACE>() - size_of::<u32>();
    let size = size_of::<ACL>() + sids.iter().map(|sid| ace + sid.len()).sum::<usize>();
    let mut words = vec![0u32; size.div_ceil(size_of::<u32>())];
    let acl = words.as_mut_ptr().cast::<ACL>();
    let size = u32::try_from(words.len() * size_of::<u32>()).map_err(io::Error::other)?;
    if unsafe { InitializeAcl(acl, size, ACL_REVISION) } == 0 {
        return Err(io::Error::last_os_error());
    }
    for sid in &sids {
        if unsafe {
            AddAccessAllowedAceEx(acl, ACL_REVISION, inherit, FILE_ALL_ACCESS, sid.as_psid())
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    let result = unsafe {
        SetSecurityInfo(
            handle,
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            acl,
            null(),
        )
    };
    if result != 0 {
        return Err(io::Error::from_raw_os_error(result.cast_signed()));
    }
    Ok(())
}

pub fn access(path: &Path) -> io::Result<FileAccess> {
    let trusted = trusted()?;
    let user = trusted[0].name();
    let Some(entries) = entries(path)? else {
        return Ok(FileAccess::Open {
            readers: Vec::new(),
            user,
        });
    };
    let mut readers = Vec::new();
    for entry in &entries {
        let Some(sid) = &entry.sid else {
            continue;
        };
        if grants_read(entry.kind, trusted.contains(sid), entry.mask) {
            let reader = Reader {
                name: sid.name(),
                sid: sid.text().unwrap_or_default(),
            };
            if !readers.contains(&reader) {
                readers.push(reader);
            }
        }
    }
    Ok(if readers.is_empty() {
        FileAccess::Private
    } else {
        FileAccess::Open { readers, user }
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AceKind {
    Allow,
    Deny,
    Other,
}

#[derive(Debug)]
struct Entry {
    kind: AceKind,
    mask: u32,
    #[cfg(test)]
    inherited: bool,
    sid: Option<Sid>,
}

fn grants_read(kind: AceKind, trusted: bool, mask: u32) -> bool {
    kind == AceKind::Allow && !trusted && mask & READ_RIGHTS != 0
}

fn entries(path: &Path) -> io::Result<Option<Vec<Entry>>> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut dacl: *mut ACL = null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    let result = unsafe {
        GetNamedSecurityInfoW(
            wide.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            &raw mut dacl,
            null_mut(),
            &raw mut descriptor,
        )
    };
    if result != 0 {
        return Err(io::Error::from_raw_os_error(result.cast_signed()));
    }
    let entries = if dacl.is_null() {
        Ok(None)
    } else {
        read_entries(dacl).map(Some)
    };
    unsafe { LocalFree(descriptor) };
    entries
}

fn read_entries(dacl: *const ACL) -> io::Result<Vec<Entry>> {
    let mut info: ACL_SIZE_INFORMATION = unsafe { zeroed() };
    let size = u32::try_from(size_of::<ACL_SIZE_INFORMATION>()).map_err(io::Error::other)?;
    if unsafe { GetAclInformation(dacl, (&raw mut info).cast(), size, AclSizeInformation) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut entries = Vec::new();
    for index in 0..info.AceCount {
        let mut ace = null_mut();
        if unsafe { GetAce(dacl, index, &raw mut ace) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let header = unsafe { &*ace.cast::<ACE_HEADER>() };
        let kind = match u32::from(header.AceType) {
            ACCESS_ALLOWED_ACE_TYPE => AceKind::Allow,
            ACCESS_DENIED_ACE_TYPE => AceKind::Deny,
            _ => AceKind::Other,
        };
        let (mask, sid) = if kind == AceKind::Other {
            (0, None)
        } else {
            let body = unsafe { &*ace.cast::<ACCESS_ALLOWED_ACE>() };
            let sid = Sid::copy((&raw const body.SidStart).cast_mut().cast())?;
            (body.Mask, Some(sid))
        };
        entries.push(Entry {
            kind,
            mask,
            #[cfg(test)]
            inherited: u32::from(header.AceFlags) & windows_sys::Win32::Security::INHERITED_ACE
                != 0,
            sid,
        });
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::process::Command;

    use windows_sys::Win32::Storage::FileSystem::FILE_WRITE_DATA;

    use super::*;
    use crate::config::{create_new, file_access, replace};

    const USERS_SID: &str = "*S-1-5-32-545";

    fn temp_path(name: &str) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("ateneo-acl-{name}-{}.toml", std::process::id()));
        let _ = fs::remove_file(&path);
        path
    }

    fn entries_of(path: &Path) -> Vec<Entry> {
        entries(path)
            .unwrap()
            .expect("el archivo no tiene lista de permisos")
    }

    fn assert_private(path: &Path) {
        let entries = entries_of(path);
        let trusted = trusted().unwrap();
        assert_eq!(entries.len(), trusted.len(), "{entries:?}");
        for sid in &trusted {
            let entry = entries
                .iter()
                .find(|entry| entry.sid.as_ref() == Some(sid))
                .unwrap_or_else(|| panic!("falta {sid:?} en {entries:?}"));
            assert_eq!(entry.kind, AceKind::Allow);
            assert_eq!(entry.mask, FILE_ALL_ACCESS);
            assert!(!entry.inherited, "{entry:?}");
        }
        assert_eq!(file_access(path).unwrap(), Some(FileAccess::Private));
    }

    fn grant_read_to_users(path: &Path) {
        let status = Command::new("icacls")
            .arg(path)
            .args(["/grant", &format!("{USERS_SID}:R")])
            .output()
            .expect("no se pudo ejecutar icacls")
            .status;
        assert!(status.success());
    }

    #[test]
    fn create_new_and_replace_allow_only_the_user_system_and_administrators() {
        let path = temp_path("private");

        create_new(&path, "domain = \"demo.edu\"\n").unwrap();
        assert_private(&path);

        replace(&path, "domain = \"otro.edu\"\n").unwrap();
        assert_private(&path);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "domain = \"otro.edu\"\n"
        );
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn replace_makes_an_inherited_file_private() {
        let path = temp_path("inherited");
        fs::write(&path, "domain = \"demo.edu\"\n").unwrap();
        assert!(entries_of(&path).iter().any(|entry| entry.inherited));

        replace(&path, "domain = \"otro.edu\"\n").unwrap();

        assert_private(&path);
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_file_readable_by_users_is_reported_with_their_name_and_the_current_user() {
        let path = temp_path("open");
        create_new(&path, "domain = \"demo.edu\"\n").unwrap();
        grant_read_to_users(&path);

        let Some(FileAccess::Open { readers, user }) = file_access(&path).unwrap() else {
            panic!("el archivo debería verse abierto");
        };
        let users = Sid::well_known(windows_sys::Win32::Security::WinBuiltinUsersSid)
            .unwrap()
            .name();
        assert_eq!(
            readers,
            vec![Reader {
                name: users,
                sid: USERS_SID.trim_start_matches('*').to_string(),
            }]
        );
        assert_eq!(user, trusted().unwrap()[0].name());
        assert!(user.contains('\\'), "{user}");

        replace(&path, "domain = \"demo.edu\"\n").unwrap();
        assert_private(&path);
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_missing_file_has_no_access_to_report() {
        assert_eq!(file_access(&temp_path("missing")).unwrap(), None);
    }

    #[test]
    fn only_allowed_reads_by_untrusted_accounts_open_the_file() {
        assert!(grants_read(AceKind::Allow, false, FILE_READ_DATA));
        assert!(grants_read(AceKind::Allow, false, GENERIC_READ));
        assert!(grants_read(AceKind::Allow, false, GENERIC_ALL));
        assert!(grants_read(AceKind::Allow, false, FILE_ALL_ACCESS));
        assert!(!grants_read(AceKind::Allow, true, FILE_ALL_ACCESS));
        assert!(!grants_read(AceKind::Deny, false, FILE_ALL_ACCESS));
        assert!(!grants_read(AceKind::Other, false, FILE_ALL_ACCESS));
        assert!(!grants_read(AceKind::Allow, false, FILE_WRITE_DATA));
    }
}
