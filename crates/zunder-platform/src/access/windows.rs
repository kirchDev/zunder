use super::require;
use std::{
    ffi::{CStr, CString, c_void},
    fs::File,
    io,
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{GENERIC_ALL, GENERIC_WRITE, LocalFree},
    Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER,
        Authorization::{
            ConvertSidToStringSidA, ConvertStringSecurityDescriptorToSecurityDescriptorA,
            GetSecurityInfo, SDDL_REVISION_1, SE_FILE_OBJECT,
        },
        DACL_SECURITY_INFORMATION, GetAce, GetTokenInformation, INHERIT_ONLY_ACE, IsValidAcl,
        OWNER_SECURITY_INFORMATION, PSID, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, CreateDirectoryW, DELETE, FILE_APPEND_DATA,
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DELETE_CHILD,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_ATTRIBUTES, FILE_WRITE_DATA, FILE_WRITE_EA,
        GetFileInformationByHandle, READ_CONTROL, WRITE_DAC, WRITE_OWNER,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

const REPLACE: u32 = DELETE | FILE_DELETE_CHILD | WRITE_DAC | WRITE_OWNER | GENERIC_ALL;
const CHANGE: u32 = REPLACE
    | FILE_APPEND_DATA
    | FILE_WRITE_DATA
    | FILE_WRITE_EA
    | FILE_WRITE_ATTRIBUTES
    | GENERIC_WRITE;

fn trusted(sid: &str, user: &str) -> bool {
    // Local System, Administrators and TrustedInstaller.
    sid == user
        || matches!(
            sid,
            "S-1-5-18"
                | "S-1-5-32-544"
                | "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464"
        )
}

struct Local(*mut c_void);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: each successful security API allocation has exactly one owner.
        unsafe { LocalFree(self.0) };
    }
}

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

// The caller keeps a validated token or descriptor alive for the conversion.
unsafe fn sid_text(sid: PSID) -> io::Result<String> {
    let mut text = null_mut();
    // SAFETY: the SID is valid for this call. Success returns a NUL-terminated
    // ASCII SID that stays allocated until after we copy it.
    unsafe {
        check(ConvertSidToStringSidA(sid, &mut text))?;
        let _owned = Local(text.cast());
        Ok(CStr::from_ptr(text.cast()).to_string_lossy().into_owned())
    }
}

fn current_user() -> io::Result<String> {
    let mut token = null_mut();
    let mut storage = [0u64; 32];
    let mut used = 0;
    // SAFETY: take ownership only after OpenProcessToken succeeds. The aligned
    // buffer holds both TOKEN_USER and its SID, or the query fails.
    unsafe {
        check(OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY,
            &mut token,
        ))?;
        let token = OwnedHandle::from_raw_handle(token);
        check(GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            storage.as_mut_ptr().cast(),
            size_of_val(&storage) as u32,
            &mut used,
        ))?;
        sid_text((*storage.as_ptr().cast::<TOKEN_USER>()).User.Sid)
    }
}

fn inspect(file: &File, rights: u32) -> io::Result<()> {
    let user = current_user()?;
    let (mut owner, mut acl, mut descriptor) = (null_mut(), null_mut(), null_mut());
    // SAFETY: the handle stays open. Owner and DACL borrow the returned
    // descriptor, which is held through the last ACE lookup.
    let code = unsafe {
        GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut acl,
            null_mut(),
            &mut descriptor,
        )
    };
    if code != 0 {
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    let _owned = Local(descriptor);
    require(!owner.is_null() && !acl.is_null())?;
    // SAFETY: these are non-null outputs of GetSecurityInfo. Only traverse
    // a valid ACL and interpret ordinary allow entries as ACCESS_ALLOWED_ACE.
    unsafe {
        require(trusted(&sid_text(owner)?, &user) && IsValidAcl(acl) != 0)?;
        for index in 0..u32::from((*acl).AceCount) {
            let mut entry = null_mut();
            check(GetAce(acl, index, &mut entry))?;
            let header = *entry.cast::<ACE_HEADER>();
            match header.AceType {
                1 | 6 | 10 | 12 => continue, // deny entries cannot grant access
                0 => (),
                _ => return Err(io::ErrorKind::PermissionDenied.into()),
            }
            // Ancestors need only protect existing entries. An installation
            // must also protect files created with inherited access.
            if rights == REPLACE && u32::from(header.AceFlags) & INHERIT_ONLY_ACE != 0 {
                continue;
            }
            let ace = entry.cast::<ACCESS_ALLOWED_ACE>();
            if (*ace).Mask & rights != 0 {
                let sid = sid_text((&raw mut (*ace).SidStart).cast())?;
                require(trusted(&sid, &user) || matches!(sid.as_str(), "S-1-3-0" | "S-1-3-4"))?;
            }
        }
    }
    Ok(())
}

fn validate(file: File, directory: bool, rights: u32) -> io::Result<File> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the open handle and writable output live through the call.
    check(unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) })?;
    require(
        info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0
            && (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0) == directory
            && (directory || info.nNumberOfLinks == 1),
    )?;
    inspect(&file, rights)?;
    Ok(file)
}

fn open_directory(path: &Path, rights: u32) -> io::Result<()> {
    let file = File::options()
        .access_mode(READ_CONTROL | FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    validate(file, true, rights)?;
    Ok(())
}

pub(super) fn directory(path: &Path, leaf: bool) -> io::Result<()> {
    open_directory(path, if leaf { CHANGE } else { REPLACE })
}

pub(super) fn open_file(path: &Path, lock: bool) -> io::Result<File> {
    let mut options = File::options();
    if lock {
        options
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE);
    }
    let file = options
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    validate(file, false, CHANGE)
}

pub(super) fn check_private(path: &Path) -> io::Result<()> {
    open_directory(path, u32::MAX)
}

pub(super) fn create_private(path: &Path) -> io::Result<()> {
    create(path, &format!("D:P(A;OICI;FA;;;{})", current_user()?))
}

fn create(path: &Path, sddl: &str) -> io::Result<()> {
    let name = super::wide(path)?;
    let sddl = CString::new(sddl)?;
    let mut descriptor = null_mut();
    // SAFETY: both strings are terminated. CreateDirectoryW borrows the
    // decoded descriptor only for the duration of this synchronous call.
    unsafe {
        check(ConvertStringSecurityDescriptorToSecurityDescriptorA(
            sddl.as_ptr().cast(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        ))?;
        let descriptor = Local(descriptor);
        let attrs = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: 0,
        };
        check(CreateDirectoryW(name.as_ptr(), &attrs))
    }
}

fn exposed(result: io::Result<()>) -> io::Result<bool> {
    match result {
        Ok(()) => Ok(false),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Ok(true),
        Err(e) => Err(e),
    }
}

pub(super) fn file_exposed(file: &File) -> io::Result<bool> {
    exposed(inspect(file, CHANGE))
}

pub(super) fn dir_exposed(path: &Path) -> io::Result<bool> {
    exposed(open_directory(path, CHANGE))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn read_is_distinct_from_change_and_inherited_write() {
        let temp = tempfile::tempdir().unwrap();
        let user = current_user().unwrap();
        assert!(!trusted("S-1-1-0", &user));
        for (ace, allowed) in [("OICI;FR", true), (";FW", false), ("OIIO;FW", false)] {
            let dir = temp.path().join(ace);
            create(&dir, &format!("D:P(A;OICI;FA;;;{user})(A;{ace};;;WD)")).unwrap();
            assert_eq!(directory(&dir, true).is_ok(), allowed);
            assert!(check_private(&dir).is_err());
            let file = dir.join("child");
            std::fs::write(&file, b"fixture").unwrap();
            assert_eq!(open_file(&file, false).is_err(), ace == "OIIO;FW");
        }
        let no_access = File::options()
            .access_mode(0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(temp.path())
            .unwrap();
        assert!(inspect(&no_access, CHANGE).is_err());
    }
}
