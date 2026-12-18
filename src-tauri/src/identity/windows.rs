use std::{
    ffi::c_void,
    fs::File,
    io,
    mem::size_of,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{
        GetLastError, LocalFree, ERROR_INSUFFICIENT_BUFFER, GENERIC_READ, GENERIC_WRITE,
        INVALID_HANDLE_VALUE,
    },
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            GetSecurityInfo, SDDL_REVISION_1, SE_FILE_OBJECT,
        },
        EqualSid, GetAce, GetSecurityDescriptorControl, GetTokenInformation, TokenUser,
        ACCESS_ALLOWED_ACE, ACE_HEADER, DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION,
        PSID, SECURITY_ATTRIBUTES, SE_DACL_PROTECTED, TOKEN_QUERY, TOKEN_USER,
    },
    Storage::FileSystem::{
        CreateFileW, CREATE_NEW, FILE_ALL_ACCESS, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_DELETE,
        FILE_SHARE_READ,
    },
    System::{
        SystemServices::ACCESS_ALLOWED_ACE_TYPE,
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
};

struct LocalMemory(*mut c_void);
impl Drop for LocalMemory {
    fn drop(&mut self) {
        // SAFETY: these buffers are allocated by the Windows security conversion APIs.
        unsafe {
            LocalFree(self.0);
        }
    }
}

pub(super) fn private_tempfile(parent: &Path) -> io::Result<tempfile::NamedTempFile> {
    // SAFETY: token storage is aligned, Windows-owned buffers outlive CreateFileW,
    // and successful handles are immediately transferred to owning Rust types.
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = OwnedHandle::from_raw_handle(token);
        let mut length = 0;
        GetTokenInformation(token.as_raw_handle(), TokenUser, null_mut(), 0, &mut length);
        if GetLastError() != ERROR_INSUFFICIENT_BUFFER || length < size_of::<TOKEN_USER>() as u32 {
            return Err(io::Error::last_os_error());
        }
        let mut user_buffer = vec![0usize; (length as usize).div_ceil(size_of::<usize>())];
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            user_buffer.as_mut_ptr().cast(),
            length,
            &mut length,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let user = &*user_buffer.as_ptr().cast::<TOKEN_USER>();
        let mut sid = null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut sid) == 0 {
            return Err(io::Error::last_os_error());
        }
        let sid_memory = LocalMemory(sid.cast());
        let mut length = 0;
        while *sid.add(length) != 0 {
            length += 1;
        }
        let sid = String::from_utf16(std::slice::from_raw_parts(sid, length))
            .map_err(|_| io::Error::other("Invalid current-user SID"))?;
        drop(sid_memory);
        // One current-user allow ACE, current-user owner, and no inherited ACEs.
        let sddl: Vec<u16> = format!("O:{sid}D:P(A;;FA;;;{sid})")
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let mut descriptor = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let descriptor = LocalMemory(descriptor);
        let security = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: 0,
        };
        let file = tempfile::Builder::new()
            .prefix(".screen-estate-key-")
            .make_in(parent, |path| {
                let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
                let handle = CreateFileW(
                    path.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    FILE_SHARE_READ | FILE_SHARE_DELETE,
                    &security,
                    CREATE_NEW,
                    FILE_ATTRIBUTE_NORMAL,
                    null_mut(),
                );
                if handle == INVALID_HANDLE_VALUE {
                    return Err(io::Error::last_os_error());
                }
                Ok(File::from_raw_handle(handle))
            })?;
        // Filesystems that ignore Windows ACLs must fail before any secret is written.
        verify_private(file.as_file(), user.User.Sid)?;
        Ok(file)
    }
}

fn verify_private(file: &File, user_sid: PSID) -> io::Result<()> {
    // SAFETY: GetSecurityInfo owns the descriptor and ACE/SID pointers until its
    // LocalMemory guard drops; the expected SID remains owned by the caller.
    unsafe {
        let mut owner = null_mut();
        let mut dacl = null_mut();
        let mut descriptor = null_mut();
        let status = GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut dacl,
            null_mut(),
            &mut descriptor,
        );
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        let descriptor = LocalMemory(descriptor);
        let mut control = 0;
        let mut revision = 0;
        let mut ace = null_mut();
        let invalid = || {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Key export requires a protected current-user-only Windows DACL",
            )
        };
        if owner.is_null()
            || dacl.is_null()
            || EqualSid(owner, user_sid) == 0
            || (*dacl).AceCount != 1
            || GetSecurityDescriptorControl(descriptor.0, &mut control, &mut revision) == 0
            || control & SE_DACL_PROTECTED == 0
            || GetAce(dacl, 0, &mut ace) == 0
            || ace.is_null()
        {
            return Err(invalid());
        }
        let header = &*ace.cast::<ACE_HEADER>();
        if u32::from(header.AceType) != ACCESS_ALLOWED_ACE_TYPE || header.AceFlags != 0 {
            return Err(invalid());
        }
        let ace = &*ace.cast::<ACCESS_ALLOWED_ACE>();
        if ace.Mask != FILE_ALL_ACCESS
            || EqualSid((&ace.SidStart as *const u32).cast_mut().cast(), user_sid) == 0
        {
            return Err(invalid());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn current_user_acl_is_preserved_when_replacing_an_existing_export() {
        use std::io::{Read, Write};
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("key.txt");
        std::fs::write(&target, b"previous copy").unwrap();
        let mut previous = File::open(&target).unwrap();
        let mut file = private_tempfile(directory.path()).unwrap();
        let mut owner = null_mut();
        let mut descriptor = null_mut();
        // SAFETY: the owner pointer is retained by the live descriptor guard.
        unsafe {
            assert_eq!(
                GetSecurityInfo(
                    file.as_file().as_raw_handle(),
                    SE_FILE_OBJECT,
                    OWNER_SECURITY_INFORMATION,
                    &mut owner,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    &mut descriptor
                ),
                0
            );
        }
        let _descriptor = LocalMemory(descriptor);
        file.write_all(b"replacement copy").unwrap();
        file.as_file().sync_all().unwrap();
        let file = file.persist(&target).unwrap();
        verify_private(&file, owner).unwrap();
        assert_eq!(std::fs::read(target).unwrap(), b"replacement copy");
        let mut old = String::new();
        previous.read_to_string(&mut old).unwrap();
        assert_eq!(old, "previous copy");
    }
}
