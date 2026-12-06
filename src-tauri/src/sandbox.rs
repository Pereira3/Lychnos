//! A Windows sandbox (AppContainer) for the helper that reads attached files.
//!
//! The helper runs in an AppContainer with no capabilities, which Windows enforces:
//! - no network at all;
//! - no access to the user's files and folders (or other apps' data). It can only use what is explicitly
//!   granted to it: reading and running its own program file, and the one folder holding the file to read
//!   (where it also writes the result);
//! - low integrity, so it can't change anything belonging to normal programs.
//!
//! On top of that it runs in a Windows job: limited memory, no other programs, ended if Lychnos ends.
//! The process is created suspended and only resumed once all of this is in place.
//!
//! If the sandbox can't be set up, nothing runs (the caller refuses the file).

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Security::Authorization::{
    GetNamedSecurityInfoW, SetEntriesInAclW, SetNamedSecurityInfoW, EXPLICIT_ACCESS_W, GRANT_ACCESS, SE_FILE_OBJECT,
    TRUSTEE_IS_SID, TRUSTEE_IS_WELL_KNOWN_GROUP, TRUSTEE_W,
};
use windows::Win32::Security::Isolation::{
    CreateAppContainerProfile, DeleteAppContainerProfile, DeriveAppContainerSidFromAppContainerName,
};
use windows::Win32::Security::{
    FreeSid, ACE_FLAGS, ACL, DACL_SECURITY_INFORMATION, NO_INHERITANCE, PSECURITY_DESCRIPTOR, PSID, SECURITY_CAPABILITIES,
    SUB_CONTAINERS_AND_OBJECTS_INHERIT,
};
use windows::Win32::Storage::FileSystem::{FILE_ALL_ACCESS, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
    TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
};
use windows::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess, InitializeProcThreadAttributeList, ResumeThread,
    UpdateProcThreadAttribute, WaitForSingleObject, CREATE_NO_WINDOW, CREATE_SUSPENDED, EXTENDED_STARTUPINFO_PRESENT,
    LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, STARTUPINFOEXW,
};

/// The sandbox's name (a per-user Windows profile; removed with `remove_profile`).
const NAME: &str = "Lychnos.FileReader";

/// How a sandboxed run ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Exited(u32),
    TimedOut,
}

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// One sandbox, used for a single run: its own identity, so two helpers running at the same time
/// can't reach each other (or each other's files). Its Windows profile is deleted when dropped.
struct Container {
    sid: PSID,
    name: Vec<u16>,
}

impl Drop for Container {
    fn drop(&mut self) {
        unsafe {
            let _ = FreeSid(self.sid);
            let _ = DeleteAppContainerProfile(PCWSTR(self.name.as_ptr()));
        }
    }
}

fn new_container() -> Result<Container> {
    let mut r = [0u8; 8];
    getrandom::fill(&mut r).map_err(|e| anyhow!("{e}"))?;
    let suffix: String = r.iter().map(|b| format!("{b:02x}")).collect();
    let name = wide(OsStr::new(&format!("{NAME}.{suffix}")));
    let display = wide(OsStr::new("Lychnos file reader"));
    let about = wide(OsStr::new("Reads one file attached in Lychnos, with no network and no access to your files"));
    unsafe {
        let sid = match CreateAppContainerProfile(PCWSTR(name.as_ptr()), PCWSTR(display.as_ptr()), PCWSTR(about.as_ptr()), None) {
            Ok(sid) => sid,
            // A leftover with the same random name (practically impossible): reuse it.
            Err(e) if e.code().0 as u32 == 0x8007_00B7 => DeriveAppContainerSidFromAppContainerName(PCWSTR(name.as_ptr()))?,
            Err(e) => return Err(e.into()),
        };
        Ok(Container { sid, name })
    }
}

/// Removes the sandbox profile an earlier version created (used when Lychnos's data is removed).
pub fn remove_profile() {
    let name = wide(OsStr::new(NAME));
    unsafe {
        let _ = DeleteAppContainerProfile(PCWSTR(name.as_ptr()));
    }
}

/// Lets sandboxes read and run Lychnos's own program file (granted to "all application packages",
/// as Windows does for programs in Program Files), once per app run. A sandbox gets nothing else.
fn allow_sandboxes_to_run(exe: &Path) -> Result<()> {
    static DONE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    if DONE.get().is_some() {
        return Ok(());
    }
    let all_packages = wide(OsStr::new("S-1-15-2-1"));
    let mut sid = PSID::default();
    unsafe {
        windows::Win32::Security::Authorization::ConvertStringSidToSidW(PCWSTR(all_packages.as_ptr()), &mut sid)?;
    }
    let r = grant(exe, sid, FILE_GENERIC_READ.0 | FILE_GENERIC_EXECUTE.0, false);
    unsafe {
        let _ = LocalFree(Some(HLOCAL(sid.0)));
    }
    r?;
    let _ = DONE.set(());
    Ok(())
}

/// Adds one entry to a file's or folder's access list: `access` for the sandbox (other entries are kept).
fn grant(path: &Path, sid: PSID, access: u32, inherit: bool) -> Result<()> {
    let name = wide(path.as_os_str());
    let mut old: *mut ACL = std::ptr::null_mut();
    let mut sd = PSECURITY_DESCRIPTOR::default();
    unsafe {
        let err = GetNamedSecurityInfoW(
            PCWSTR(name.as_ptr()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(&mut old),
            None,
            &mut sd,
        );
        if err.0 != 0 {
            bail!("cannot read the access list of {} (error {})", path.display(), err.0);
        }
        let entry = EXPLICIT_ACCESS_W {
            grfAccessPermissions: access,
            grfAccessMode: GRANT_ACCESS,
            grfInheritance: if inherit { SUB_CONTAINERS_AND_OBJECTS_INHERIT } else { ACE_FLAGS(NO_INHERITANCE.0) },
            Trustee: TRUSTEE_W {
                TrusteeForm: TRUSTEE_IS_SID,
                TrusteeType: TRUSTEE_IS_WELL_KNOWN_GROUP,
                ptstrName: PWSTR(sid.0 as *mut u16),
                ..Default::default()
            },
        };
        let mut new: *mut ACL = std::ptr::null_mut();
        let err = SetEntriesInAclW(Some(&[entry]), Some(old), &mut new);
        let result = if err.0 != 0 {
            Err(anyhow!("cannot build the access list (error {})", err.0))
        } else {
            let err = SetNamedSecurityInfoW(PCWSTR(name.as_ptr()), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, None, None, Some(new), None);
            if err.0 != 0 { Err(anyhow!("cannot set the access list of {} (error {})", path.display(), err.0)) } else { Ok(()) }
        };
        if !new.is_null() {
            let _ = LocalFree(Some(HLOCAL(new as _)));
        }
        if !sd.0.is_null() {
            let _ = LocalFree(Some(HLOCAL(sd.0)));
        }
        result
    }
}

/// A handle closed when dropped.
struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Quotes one command-line argument the way Windows programs (and Rust) parse it back.
fn quote(arg: &OsStr) -> Vec<u16> {
    let s: Vec<u16> = arg.encode_wide().collect();
    let needs = s.is_empty() || s.iter().any(|&c| c == b' ' as u16 || c == b'\t' as u16 || c == b'"' as u16);
    if !needs {
        return s;
    }
    let mut out = vec![b'"' as u16];
    let mut backslashes = 0;
    for &c in &s {
        if c == b'\\' as u16 {
            backslashes += 1;
        } else {
            if c == b'"' as u16 {
                out.extend(std::iter::repeat_n(b'\\' as u16, backslashes + 1));
            }
            backslashes = 0;
        }
        out.push(c);
    }
    out.extend(std::iter::repeat_n(b'\\' as u16, backslashes));
    out.push(b'"' as u16);
    out
}

/// Runs `exe args…` in the sandbox and waits for it (blocking). `work_dir` is the only folder it can use.
pub fn run(exe: &Path, args: &[&OsStr], work_dir: &Path, memory: usize, timeout: Duration) -> Result<Outcome> {
    // Its own program file: read and run. Its working folder: full access (and to what is created in it).
    // If the program file can't be granted (e.g. a locked-down install), the start below simply fails.
    let _ = allow_sandboxes_to_run(exe);
    let container = new_container().context("cannot create the sandbox")?;
    grant(work_dir, container.sid, FILE_ALL_ACCESS.0, true).context("cannot prepare the sandbox")?;

    let mut cmdline: Vec<u16> = quote(exe.as_os_str());
    for a in args {
        cmdline.push(b' ' as u16);
        cmdline.extend(quote(a));
    }
    cmdline.push(0);
    let app = wide(exe.as_os_str());
    let cwd = wide(work_dir.as_os_str());

    unsafe {
        // Job first: memory cap, a single process, ended when the handle closes.
        let job = Owned(CreateJobObjectW(None, PCWSTR::null())?);
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_PROCESS_MEMORY | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
        info.BasicLimitInformation.ActiveProcessLimit = 1;
        info.ProcessMemoryLimit = memory;
        SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const std::ffi::c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )?;

        // The AppContainer, with no capabilities (so no network). (Starting other programs is already
        // blocked by the job's one-process limit; Windows' separate "no child processes" policy is not
        // used: it makes a system library fail to start in this sandbox.)
        let caps = SECURITY_CAPABILITIES { AppContainerSid: container.sid, ..Default::default() };
        let mut size = 0usize;
        let _ = InitializeProcThreadAttributeList(None, 1, None, &mut size);
        // usize elements: the list holds pointers, so it must be pointer-aligned.
        let mut attr_buf = vec![0usize; size.div_ceil(std::mem::size_of::<usize>())];
        let attrs = LPPROC_THREAD_ATTRIBUTE_LIST(attr_buf.as_mut_ptr().cast());
        InitializeProcThreadAttributeList(Some(attrs), 1, None, &mut size)?;
        let updated = UpdateProcThreadAttribute(
            attrs,
            0,
            PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES as usize,
            Some(&caps as *const _ as *const std::ffi::c_void),
            std::mem::size_of::<SECURITY_CAPABILITIES>(),
            None,
            None,
        );
        if let Err(e) = updated {
            DeleteProcThreadAttributeList(attrs);
            return Err(e.into());
        }

        let mut si = STARTUPINFOEXW::default();
        si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
        si.lpAttributeList = attrs;
        let mut pi = PROCESS_INFORMATION::default();
        let created = CreateProcessW(
            PCWSTR(app.as_ptr()),
            Some(PWSTR(cmdline.as_mut_ptr())),
            None,
            None,
            false, // no handles are passed on
            CREATE_SUSPENDED | EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW,
            None,
            PCWSTR(cwd.as_ptr()),
            &si.StartupInfo,
            &mut pi,
        );
        DeleteProcThreadAttributeList(attrs);
        created.context("cannot start the sandboxed file reader")?;
        let process = Owned(pi.hProcess);
        let thread = Owned(pi.hThread);

        // Into the job before it runs a single instruction; if that fails, it never runs.
        if let Err(e) = AssignProcessToJobObject(job.0, process.0) {
            let _ = TerminateJobObject(job.0, 1);
            let _ = windows::Win32::System::Threading::TerminateProcess(process.0, 1);
            return Err(anyhow!(e).context("cannot limit the file reader"));
        }
        if ResumeThread(thread.0) == u32::MAX {
            let _ = TerminateJobObject(job.0, 1);
            bail!("cannot start the file reader");
        }
        drop(thread);

        let ms = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
        let waited = WaitForSingleObject(process.0, ms);
        if waited == WAIT_TIMEOUT {
            // Ending is asynchronous: wait until it is really gone before its folder is touched.
            let _ = TerminateJobObject(job.0, 1);
            let _ = WaitForSingleObject(process.0, 5000);
            return Ok(Outcome::TimedOut);
        }
        if waited != WAIT_OBJECT_0 {
            let _ = TerminateJobObject(job.0, 1);
            let _ = WaitForSingleObject(process.0, 5000);
            bail!("lost track of the file reader");
        }
        let mut code = 0u32;
        GetExitCodeProcess(process.0, &mut code)?;
        Ok(Outcome::Exited(code))
    }
}

#[cfg(test)]
mod tests {
    use super::quote;
    use std::ffi::OsStr;

    #[test]
    fn command_line_quoting() {
        let q = |s: &str| String::from_utf16(&quote(OsStr::new(s))).unwrap();
        assert_eq!(q(r"C:\simple\path"), r"C:\simple\path");
        assert_eq!(q(r"C:\Users\x\Desktop\-\Projects\a b\c"), r#""C:\Users\x\Desktop\-\Projects\a b\c""#);
        assert_eq!(q(r"C:\dir with space\"), r#""C:\dir with space\\""#);
        assert_eq!(q(""), r#""""#);
    }
}
