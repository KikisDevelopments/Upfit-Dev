//! What the update needs from Windows: is this process elevated, a folder nobody else can write to, a file that nobody can
//! change while it is open. Elsewhere everything refuses.

use std::path::{Path, PathBuf};

use crate::Failure;

/// Names of the folders the updater makes: this and 16 hex digits.
const PREFIX: &str = "try-";

pub(crate) fn is_own_name(name: &str) -> bool {
    name.strip_prefix(PREFIX).is_some_and(|rest| rest.len() == 16 && rest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

/// A folder, and not a link to one.
pub(crate) fn is_plain_folder(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && !is_link(&m))
}

#[cfg(windows)]
fn is_link(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    // any reparse point: links, junctions, mounted folders
    meta.file_attributes() & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_link(meta: &std::fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

/// The folder for everything about updates, made if it is not there.
pub(crate) fn updates_folder(path: &Path) -> Result<(), Failure> {
    std::fs::create_dir_all(path).map_err(|_| Failure::Folder)?;
    if is_plain_folder(path) {
        Ok(())
    } else {
        Err(Failure::Folder)
    }
}

/// A new folder with a random name in `updates`, for one download. Only this user, the system and administrators can
/// write to it, whatever the folder above allows.
#[cfg(windows)]
pub(crate) fn new_folder(updates: &Path) -> Result<PathBuf, Failure> {
    let sid = win::user_sid().ok_or(Failure::Folder)?;
    new_folder_with(updates, &format!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;{sid})"))
}

#[cfg(windows)]
fn new_folder_with(updates: &Path, permissions: &str) -> Result<PathBuf, Failure> {
    updates_folder(updates)?;
    let name: String = win::random().ok_or(Failure::Folder)?.iter().map(|b| format!("{b:02x}")).collect();
    let folder = updates.join(format!("{PREFIX}{name}"));
    if !win::create(&folder, permissions) {
        return Err(Failure::Folder);
    }
    // a drive without permissions (FAT) ignores them
    if win::only_we_write(&folder) == Some(true) {
        Ok(folder)
    } else {
        let _ = std::fs::remove_dir(&folder);
        Err(Failure::Folder)
    }
}

#[cfg(not(windows))]
pub(crate) fn new_folder(_: &Path) -> Result<PathBuf, Failure> {
    Err(Failure::WindowsOnly)
}

#[cfg(windows)]
pub(crate) use win::{elevated, lock};

/// Nothing is known here, so: yes, which refuses.
#[cfg(not(windows))]
pub(crate) fn elevated() -> bool {
    true
}

#[cfg(not(windows))]
pub(crate) fn lock(_: &Path) -> Result<(std::fs::File, PathBuf), Failure> {
    Err(Failure::WindowsOnly)
}

/// Runs `change` again for up to two seconds while another program, usually a virus scanner, holds the file.
pub(crate) fn patiently<T>(mut change: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    const DENIED: i32 = 5;
    const IN_USE: i32 = 32;
    for _ in 0..20 {
        match change() {
            Err(e) if cfg!(windows) && matches!(e.raw_os_error(), Some(DENIED | IN_USE)) => std::thread::sleep(std::time::Duration::from_millis(100)),
            other => return other,
        }
    }
    change()
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::fs::{File, OpenOptions};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::{Path, PathBuf};
    use std::ptr::{null_mut, NonNull};

    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, HANDLE};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1, SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
    use windows_sys::Win32::Security::{
        EqualSid, GetAce, GetTokenInformation, IsWellKnownSid, TokenElevation, TokenUser, WinBuiltinAdministratorsSid, WinLocalSystemSid, ACCESS_ALLOWED_ACE,
        ACL, DACL_SECURITY_INFORMATION, PSID, SECURITY_ATTRIBUTES, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateDirectoryW, GetFileInformationByHandle, GetFinalPathNameByHandleW, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY,
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_SHARE_READ,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    use crate::Failure;

    /// Memory that Windows allocated for us.
    struct Local(*mut c_void);

    impl Drop for Local {
        fn drop(&mut self) {
            // SAFETY: the pointer came from a call that says to free it with LocalFree, and is freed only here.
            unsafe { LocalFree(self.0) };
        }
    }

    struct Token(HANDLE);

    impl Token {
        fn new() -> Option<Self> {
            let mut token = null_mut();
            // SAFETY: the pseudo handle of this process is always valid; `token` is a valid place for a handle.
            let ok = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) };
            (ok != 0).then_some(Self(token))
        }

        /// The user of this process: a TOKEN_USER, with the SID it points to behind it. u64 for the alignment.
        fn user(&self) -> Option<Vec<u64>> {
            // a SID has at most 68 bytes
            let mut buffer = vec![0_u64; 32];
            let mut size = 0;
            // SAFETY: the buffer is as long as said, and `size` is a valid u32.
            let ok = unsafe { GetTokenInformation(self.0, TokenUser, buffer.as_mut_ptr().cast(), (buffer.len() * 8) as u32, &raw mut size) };
            (ok != 0).then_some(buffer)
        }
    }

    impl Drop for Token {
        fn drop(&mut self) {
            // SAFETY: opened in `new` and closed only here.
            unsafe { CloseHandle(self.0) };
        }
    }

    fn sid(user: &[u64]) -> PSID {
        // SAFETY: `Token::user` filled the buffer with a TOKEN_USER; u64 is aligned for it.
        unsafe { (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid }
    }

    /// Does this process have administrator rights? If Windows does not say: yes, because then nothing is installed.
    pub(crate) fn elevated() -> bool {
        let mut answer = TOKEN_ELEVATION { TokenIsElevated: 1 };
        let mut size = 0;
        let Some(token) = Token::new() else { return true };
        // SAFETY: `answer` is a TOKEN_ELEVATION of the length given, and `size` is a valid u32.
        let ok = unsafe { GetTokenInformation(token.0, TokenElevation, (&raw mut answer).cast(), size_of::<TOKEN_ELEVATION>() as u32, &raw mut size) };
        ok == 0 || answer.TokenIsElevated != 0
    }

    pub(super) fn random() -> Option<[u8; 8]> {
        let mut bytes = [0; 8];
        // SAFETY: the buffer has the length given; with this flag no algorithm handle is needed.
        let status = unsafe { BCryptGenRandom(null_mut(), bytes.as_mut_ptr(), bytes.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
        (status == 0).then_some(bytes)
    }

    pub(super) fn user_sid() -> Option<String> {
        let user = Token::new()?.user()?;
        let mut text = null_mut();
        // SAFETY: the SID is in `user`, which lives on; `text` is a valid place for a pointer.
        if unsafe { ConvertSidToStringSidW(sid(&user), &raw mut text) } == 0 {
            return None;
        }
        let _free = Local(text.cast());
        // SAFETY: a zero-terminated text that is freed only after this.
        let units = unsafe { std::slice::from_raw_parts(text, (0..).take_while(|i| *text.add(*i) != 0).count()) };
        String::from_utf16(units).ok()
    }

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain([0]).collect()
    }

    /// A new folder with these permissions. `false` also when it was there already.
    pub(super) fn create(path: &Path, permissions: &str) -> bool {
        let text: Vec<u16> = permissions.encode_utf16().chain([0]).collect();
        let mut descriptor = null_mut();
        // SAFETY: the text is zero-terminated; `descriptor` is a valid place for a pointer, a null size is allowed.
        if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(text.as_ptr(), SDDL_REVISION_1, &raw mut descriptor, null_mut()) } == 0 {
            return false;
        }
        let _free = Local(descriptor);
        let attributes = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: descriptor, bInheritHandle: 0 };
        // SAFETY: the path is zero-terminated, and the attributes with their descriptor live until after the call.
        unsafe { CreateDirectoryW(wide(path).as_ptr(), &raw const attributes) != 0 }
    }

    /// Reads the permissions back from the disk. `None`: Windows does not say.
    pub(super) fn only_we_write(folder: &Path) -> Option<bool> {
        const READ: u32 = FILE_GENERIC_READ | FILE_GENERIC_EXECUTE;
        const ALLOW: u8 = 0;
        const DENY: u8 = 1;
        let handle = OpenOptions::new().read(true).custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).open(folder).ok()?;
        let user = Token::new()?.user()?;
        let (mut list, mut descriptor): (*mut ACL, _) = (null_mut(), null_mut());
        // SAFETY: the handle is open with read rights, null is allowed for the parts that are not asked for.
        let error = unsafe {
            GetSecurityInfo(
                handle.as_raw_handle(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                &raw mut list,
                null_mut(),
                &raw mut descriptor,
            )
        };
        if error != 0 {
            return None;
        }
        let _free = Local(descriptor);
        // no list means that everybody may do everything
        let Some(list) = NonNull::new(list) else { return Some(false) };
        // SAFETY: the list is inside `descriptor`, which is freed after this function.
        let count = unsafe { list.as_ref() }.AceCount;
        for i in 0..u32::from(count) {
            let mut entry = null_mut();
            // SAFETY: `i` is below the number of entries; `entry` is a valid place for a pointer.
            if unsafe { GetAce(list.as_ptr(), i, &raw mut entry) } == 0 {
                return None;
            }
            let entry = entry.cast::<ACCESS_ALLOWED_ACE>();
            // SAFETY: every entry starts with a header. The rest is read only from one of type ALLOW, which is an
            // ACCESS_ALLOWED_ACE.
            let kind = unsafe { (*entry).Header.AceType };
            match kind {
                DENY => continue,
                ALLOW => {}
                _ => return Some(false),
            }
            // SAFETY: as above. The SID begins where the structure has `SidStart`, and all three calls only read it.
            let (mask, ours) = unsafe {
                let who: PSID = (&raw mut (*entry).SidStart).cast();
                let ours =
                    EqualSid(who, sid(&user)) != 0 || IsWellKnownSid(who, WinLocalSystemSid) != 0 || IsWellKnownSid(who, WinBuiltinAdministratorsSid) != 0;
                ((*entry).Mask, ours)
            };
            if !ours && mask & !READ != 0 {
                return Some(false);
            }
        }
        Some(true)
    }

    /// Opens a file so that until it is closed everybody can read and start it, and nobody can change, rename, replace or
    /// delete it. Also returns its real path, without links on the way. A link instead of a file is refused, and a file
    /// with a second name.
    pub(crate) fn lock(path: &Path) -> Result<(File, PathBuf), Failure> {
        let open = || OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(path);
        let file = super::patiently(open).map_err(|_| Failure::Disk)?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the handle is open, `info` is a valid structure.
        let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &raw mut info) };
        if ok == 0 || info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY) != 0 || info.nNumberOfLinks != 1 {
            return Err(Failure::Folder);
        }
        let real = real_path(&file).ok_or(Failure::Folder)?;
        Ok((file, real))
    }

    /// `C:\...`. `None` for a file on another computer.
    fn real_path(file: &File) -> Option<PathBuf> {
        let mut text = vec![0_u16; 32 * 1024];
        // SAFETY: the handle is open, and the buffer has the length given. 0: the usual form with a drive letter.
        let length = unsafe { GetFinalPathNameByHandleW(file.as_raw_handle(), text.as_mut_ptr(), text.len() as u32, 0) };
        // longer than the buffer: the number is the length that would be needed
        let text = text.get(..length as usize).filter(|t| !t.is_empty())?;
        let prefix: Vec<u16> = r"\\?\".encode_utf16().collect();
        let plain = text.strip_prefix(prefix.as_slice()).filter(|t| t.get(1) == Some(&u16::from(b':')))?;
        Some(std::ffi::OsString::from_wide(plain).into())
    }
}

#[cfg(all(test, windows))]
pub(crate) mod tests {
    use super::*;
    use crate::test_server::folder;

    /// `mklink` makes junctions without administrator rights.
    pub fn junction(link: &Path, to: &Path) {
        let done = std::process::Command::new("cmd").args(["/d", "/c", "mklink", "/j"]).arg(link).arg(to).output().unwrap();
        assert!(done.status.success(), "{done:?}");
    }

    #[test]
    fn a_new_folder_is_private_and_has_a_new_name() {
        let updates = folder().join("a").join("updates");
        let (one, two) = (new_folder(&updates).unwrap(), new_folder(&updates).unwrap());
        assert_ne!(one, two);
        assert!(is_own_name(one.file_name().unwrap().to_str().unwrap()));
        assert_eq!(win::only_we_write(&one), Some(true));
        std::fs::write(one.join("x"), "x").unwrap();
    }

    #[test]
    fn a_folder_others_can_write_to_is_noticed() {
        let base = folder();
        for (name, permissions, good) in [
            ("everyone", "D:P(A;OICI;FA;;;WD)", false),
            ("users may add files", "D:P(A;OICI;FA;;;SY)(A;OICI;0x1301bf;;;BU)", false),
            ("no list", "D:NO_ACCESS_CONTROL", false),
            ("users may read", "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FRFX;;;BU)", true),
        ] {
            let path = base.join(name);
            assert!(win::create(&path, permissions));
            assert_eq!(win::only_we_write(&path), Some(good), "{name}");
        }
        // as on a drive that does not keep permissions: refused, and nothing stays
        let updates = base.join("updates");
        assert_eq!(new_folder_with(&updates, "D:P(A;OICI;FA;;;WD)"), Err(Failure::Folder));
        assert_eq!(std::fs::read_dir(updates).unwrap().count(), 0);
        // inherited from above, but not into ours
        assert_eq!(new_folder(&base.join("everyone")).map(|f| win::only_we_write(&f)), Ok(Some(true)));
    }

    #[test]
    fn links_are_refused() {
        let base = folder();
        let real = base.join("real");
        std::fs::create_dir(&real).unwrap();
        junction(&base.join("updates"), &real);
        assert_eq!(new_folder(&base.join("updates")), Err(Failure::Folder));
        assert_eq!(std::fs::read_dir(&real).unwrap().count(), 0);
        // a file with two names could be changed under the other one before it is opened
        std::fs::write(real.join("a.exe"), "x").unwrap();
        assert!(lock(&real.join("a.exe")).is_ok());
        std::fs::hard_link(real.join("a.exe"), real.join("b.exe")).unwrap();
        assert_eq!(lock(&real.join("a.exe")).map(|_| ()), Err(Failure::Folder));
        junction(&base.join("c.exe"), &real);
        assert!(lock(&base.join("c.exe")).is_err());
    }

    /// Making a link to a file needs rights that a normal user may not have. Windows itself has files that are links: the
    /// aliases of Store programs, which are only opened here.
    #[test]
    fn a_link_to_a_file_is_refused() {
        let (base, mut tried) = (folder(), 0);
        std::fs::write(base.join("real.exe"), "x").unwrap();
        let mut links: Vec<PathBuf> =
            std::os::windows::fs::symlink_file(base.join("real.exe"), base.join("link.exe")).map(|()| base.join("link.exe")).into_iter().collect();
        let aliases = std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join("Microsoft").join("WindowsApps"));
        links.extend(
            aliases
                .and_then(|a| std::fs::read_dir(a).ok())
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "exe")),
        );
        for link in links {
            if std::fs::symlink_metadata(&link).is_ok_and(|m| is_link(&m)) {
                tried += 1;
                assert_eq!(lock(&link).map(|_| ()), Err(Failure::Folder), "{link:?}");
            }
        }
        if tried == 0 {
            eprintln!("LEFT OUT: no link to a file on this PC, and none can be made");
        }
    }

    /// A folder further up may be a link; the program is started by the real path.
    #[test]
    fn the_real_path_has_no_links() {
        let base = folder();
        let real = base.join("real");
        std::fs::create_dir(&real).unwrap();
        std::fs::write(real.join("a.exe"), "x").unwrap();
        junction(&base.join("link"), &real);
        let (_file, path) = lock(&base.join("link").join("a.exe")).unwrap();
        assert!(path.ends_with(r"real\a.exe") && path.is_absolute(), "{path:?}");
        assert!(!path.to_str().unwrap().starts_with(r"\\"), "{path:?}");
    }

    #[test]
    fn a_file_open_for_writing_is_not_taken() {
        let path = folder().join("a.exe");
        let writer = std::fs::File::create(&path).unwrap();
        assert_eq!(lock(&path).map(|_| ()), Err(Failure::Disk));
        drop(writer);
        assert!(lock(&path).is_ok());
    }

    /// Asks Windows a second way: only an administrator can open this for writing. Both answers are possible on a PC.
    #[test]
    fn elevation_is_what_windows_says() {
        let elevated = std::process::Command::new("fltmc").output().is_ok_and(|o| o.status.success());
        assert_eq!(super::elevated(), elevated);
    }

    #[test]
    fn only_own_names() {
        assert!(is_own_name("try-0123456789abcdef"));
        for bad in ["try-", "try-0123456789abcde", "try-0123456789abcdeg", "try-0123456789ABCDEF", "0123456789abcdef", "try-0123456789abcdef0", "settings"] {
            assert!(!is_own_name(bad), "{bad}");
        }
    }
}
