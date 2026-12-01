// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fs::File;
use std::io;
use std::mem::size_of;
use std::os::windows::io::AsRawHandle;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_NOT_SUPPORTED, GENERIC_WRITE, HANDLE};
use windows_sys::Win32::Security::Authorization::{SE_FILE_OBJECT, SetSecurityInfo};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACL, ACL_REVISION, AddAccessAllowedAce, CopySid, CreateWellKnownSid,
    DACL_SECURITY_INFORMATION, GetLengthSid, GetTokenInformation, InitializeAcl,
    PROTECTED_DACL_SECURITY_INFORMATION, PSID, SECURITY_MAX_SID_SIZE, TOKEN_QUERY, TOKEN_USER,
    TokenUser, WELL_KNOWN_SID_TYPE, WinBuiltinAdministratorsSid, WinLocalSystemSid,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ALL_ACCESS, FILE_READ_ATTRIBUTES, GetVolumeInformationByHandleW, WRITE_DAC,
};
use windows_sys::Win32::System::SystemServices::FILE_PERSISTENT_ACLS;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

pub const ACCESS: u32 = GENERIC_WRITE | WRITE_DAC | FILE_READ_ATTRIBUTES;

#[derive(Debug)]
pub struct Sid(Vec<u32>);

impl Sid {
    fn current_user() -> io::Result<Self> {
        let mut token: HANDLE = null_mut();
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut length = 0;
        unsafe { GetTokenInformation(token, TokenUser, null_mut(), 0, &mut length) };
        let mut buffer = vec![0u64; (length as usize).div_ceil(size_of::<u64>())];
        let read = unsafe {
            GetTokenInformation(
                token,
                TokenUser,
                buffer.as_mut_ptr().cast(),
                length,
                &mut length,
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
        if unsafe { CreateWellKnownSid(kind, null_mut(), words.as_mut_ptr().cast(), &mut size) }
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
}

fn trusted() -> io::Result<[Sid; 3]> {
    Ok([
        Sid::current_user()?,
        Sid::well_known(WinLocalSystemSid)?,
        Sid::well_known(WinBuiltinAdministratorsSid)?,
    ])
}

pub fn protect(file: &File) -> io::Result<()> {
    let handle = file.as_raw_handle();
    let mut flags = 0;
    if unsafe {
        GetVolumeInformationByHandleW(
            handle,
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            &mut flags,
            null_mut(),
            0,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if flags & FILE_PERSISTENT_ACLS == 0 {
        return Err(io::Error::from_raw_os_error(ERROR_NOT_SUPPORTED as i32));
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
        if unsafe { AddAccessAllowedAce(acl, ACL_REVISION, FILE_ALL_ACCESS, sid.as_psid()) } == 0 {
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
        return Err(io::Error::from_raw_os_error(result as i32));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::mem::zeroed;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};

    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::GetNamedSecurityInfoW;
    use windows_sys::Win32::Security::{
        ACE_HEADER, ACL_SIZE_INFORMATION, AclSizeInformation, EqualSid, GetAce, GetAclInformation,
        INHERITED_ACE, PSECURITY_DESCRIPTOR,
    };
    use windows_sys::Win32::System::SystemServices::ACCESS_ALLOWED_ACE_TYPE;

    use super::*;
    use crate::config::{create_new, replace};

    #[derive(Debug)]
    struct Entry {
        allowed: bool,
        mask: u32,
        inherited: bool,
        sid: Sid,
    }

    fn entries(path: &Path) -> Vec<Entry> {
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
                &mut dacl,
                null_mut(),
                &mut descriptor,
            )
        };
        assert_eq!(result, 0, "no se pudieron leer los permisos");
        assert!(!dacl.is_null(), "el archivo no tiene lista de permisos");
        let mut info: ACL_SIZE_INFORMATION = unsafe { zeroed() };
        let read = unsafe {
            GetAclInformation(
                dacl,
                (&raw mut info).cast(),
                size_of::<ACL_SIZE_INFORMATION>() as u32,
                AclSizeInformation,
            )
        };
        assert_ne!(read, 0);
        let mut entries = Vec::new();
        for index in 0..info.AceCount {
            let mut ace = null_mut();
            assert_ne!(unsafe { GetAce(dacl, index, &mut ace) }, 0);
            let header = unsafe { &*ace.cast::<ACE_HEADER>() };
            let body = unsafe { &*ace.cast::<ACCESS_ALLOWED_ACE>() };
            entries.push(Entry {
                allowed: u32::from(header.AceType) == ACCESS_ALLOWED_ACE_TYPE,
                mask: body.Mask,
                inherited: u32::from(header.AceFlags) & INHERITED_ACE != 0,
                sid: Sid::copy((&raw const body.SidStart).cast_mut().cast()).unwrap(),
            });
        }
        unsafe { LocalFree(descriptor) };
        entries
    }

    fn temp_path(name: &str) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("ateneo-acl-{name}-{}.toml", std::process::id()));
        let _ = fs::remove_file(&path);
        path
    }

    fn assert_private(path: &Path) {
        let entries = entries(path);
        let trusted = trusted().unwrap();
        assert_eq!(entries.len(), trusted.len(), "{entries:?}");
        for sid in &trusted {
            let entry = entries
                .iter()
                .find(|entry| unsafe { EqualSid(entry.sid.as_psid(), sid.as_psid()) } != 0)
                .unwrap_or_else(|| panic!("falta {sid:?} en {entries:?}"));
            assert!(entry.allowed, "{entry:?}");
            assert_eq!(entry.mask, FILE_ALL_ACCESS);
            assert!(!entry.inherited, "{entry:?}");
        }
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
        assert!(entries(&path).iter().any(|entry| entry.inherited));

        replace(&path, "domain = \"otro.edu\"\n").unwrap();

        assert_private(&path);
        fs::remove_file(&path).unwrap();
    }
}
