//! Windows processes that die with the engine, and memory readings.
use std::ffi::OsString;
use std::fs::File;
use std::io::{Error, Result};
use std::mem::{size_of, zeroed};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr::null;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

pub const NO_WINDOW: u32 = 0x0800_0000;
pub const NEW_CONSOLE: u32 = 0x10;
const SUSPENDED: u32 = 0x4;
const GB: f64 = 1073741824.0;

#[link(name = "ntdll")]
extern "system" {
    fn NtResumeProcess(process: HANDLE) -> i32;
}

/// How a program ended.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum End {
    Exit(i32),
    Timeout,
    Cancelled,
}

pub struct Ran {
    pub end: End,
    pub peak_mb: i64,
    pub seconds: f64,
}

/// A job: everything started inside it ends when it is dropped, or when Fusion itself ends.
struct Job(HANDLE);

impl Job {
    fn new(memory_gb: Option<f64>) -> Result<Job> {
        unsafe {
            let job = Job(CreateJobObjectW(null(), null()));
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if let Some(gb) = memory_gb {
                limits.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_JOB_MEMORY;
                limits.JobMemoryLimit = (gb * GB) as usize;
            }
            let size = size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
            if job.0.is_null()
                || SetInformationJobObject(job.0, JobObjectExtendedLimitInformation, &limits as *const _ as _, size) == 0
            {
                return Err(Error::last_os_error());
            }
            Ok(job)
        }
    }

    fn used_mb(&self) -> f64 {
        #[repr(C)]
        struct Pids {
            assigned: u32,
            count: u32,
            ids: [usize; 256],
        }
        unsafe {
            let mut pids: Pids = zeroed();
            let size = size_of::<Pids>() as u32;
            QueryInformationJobObject(self.0, JobObjectBasicProcessIdList, &mut pids as *mut _ as _, size, std::ptr::null_mut());
            let mut total = 0;
            for pid in &pids.ids[..(pids.count as usize).min(256)] {
                let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, *pid as u32);
                if !h.is_null() {
                    let mut c: PROCESS_MEMORY_COUNTERS = zeroed();
                    c.cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
                    if K32GetProcessMemoryInfo(h, &mut c, c.cb) != 0 {
                        total += c.WorkingSetSize;
                    }
                    CloseHandle(h);
                }
            }
            total as f64 / 1048576.0
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            if !self.0.is_null() {
                TerminateJobObject(self.0, 1);
                CloseHandle(self.0);
            }
        }
    }
}

/// (free, total) physical memory in GB.
pub fn memory() -> (f64, f64) {
    unsafe {
        let mut m: MEMORYSTATUSEX = zeroed();
        m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        GlobalMemoryStatusEx(&mut m);
        (m.ullAvailPhys as f64 / GB, m.ullTotalPhys as f64 / GB)
    }
}

/// The full path of a program, looked up like Windows does, but never in the current folder.
pub fn which(name: &str) -> Option<PathBuf> {
    if Path::new(name).is_absolute() {
        return Some(PathBuf::from(name)).filter(|p| p.is_file());
    }
    let path = std::env::var_os("PATH")?;
    // Programs installed while Fusion is open are not in its PATH yet.
    let new = [("ProgramFiles", "GitHub CLI"), ("LOCALAPPDATA", "Programs/Ollama")]
        .into_iter().filter_map(|(v, p)| Some(PathBuf::from(std::env::var_os(v)?).join(p)));
    std::env::split_paths(&path)
        .chain(new)
        .filter(|d| d.is_absolute())
        .flat_map(|d| [".exe", ".cmd", ".bat"].map(|e| d.join(format!("{name}{e}"))))
        .find(|p| p.is_file())
}

/// Programs installed while Fusion is open are only in the PATH that Windows keeps for new programs. Add what is new there.
pub fn refresh_path() {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;
    let places = [(HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment"), (HKEY_CURRENT_USER, "Environment")];
    let mut path: Vec<PathBuf> = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect();
    let before = path.len();
    for (root, key) in places {
        let Ok(kept) = RegKey::predef(root).open_subkey(key).and_then(|k| k.get_value::<String, _>("Path")) else { continue };
        for folder in std::env::split_paths(&expand(&kept)) {
            if folder.is_absolute() && !path.contains(&folder) {
                path.push(folder);
            }
        }
    }
    if path.len() > before {
        if let Ok(all) = std::env::join_paths(path) {
            std::env::set_var("PATH", all);
        }
    }
}

/// Fill in names like %SystemRoot%.
pub fn expand(text: &str) -> String {
    let mut out = String::new();
    let mut parts = text.split('%');
    out += parts.next().unwrap_or("");
    let mut rest = parts.peekable();
    while let Some(name) = rest.next() {
        match std::env::var(name) {
            Ok(value) if !name.is_empty() && rest.peek().is_some() => {
                out += &value;
                out += rest.next().unwrap_or("");
            }
            _ => {
                out.push('%');
                out += name;
            }
        }
    }
    out
}

pub struct Job_<'a> {
    pub cmd: &'a [String],
    pub cwd: &'a Path,
    /// None keeps the environment of Fusion.
    pub env: Option<Vec<(OsString, OsString)>>,
    pub out: &'a Path,
    pub input: Option<&'a Path>,
    pub timeout: Duration,
    pub memory_gb: Option<f64>,
}

/// Run a program and everything it starts inside one job. Output goes straight to disk.
pub fn run(j: Job_, cancelled: &dyn Fn() -> bool) -> Result<Ran> {
    let job = Job::new(j.memory_gb)?;
    let out = File::create(j.out)?;
    let mut c = Command::new(&j.cmd[0]);
    c.args(&j.cmd[1..])
        .current_dir(j.cwd)
        .stdin(match j.input {
            Some(p) => Stdio::from(File::open(p)?),
            None => Stdio::null(),
        })
        .stdout(out.try_clone()?)
        .stderr(out)
        // Suspended until it is in the job, so that no child can escape it.
        .creation_flags(SUSPENDED | NO_WINDOW);
    if let Some(env) = j.env {
        c.env_clear().envs(env);
    }
    let start = Instant::now();
    let mut child = c.spawn()?;
    drop(c); // it holds the output file open
    let handle = child.as_raw_handle() as HANDLE;
    unsafe {
        if AssignProcessToJobObject(job.0, handle) == 0 {
            let e = Error::last_os_error();
            let _ = child.kill();
            return Err(e);
        }
        NtResumeProcess(handle);
    }
    let (mut peak, mut measured) = (0.0_f64, Instant::now());
    let end = loop {
        if let Some(status) = child.try_wait()? {
            break End::Exit(status.code().unwrap_or(-1));
        }
        std::thread::sleep(Duration::from_millis(50));
        if measured.elapsed() >= Duration::from_millis(500) {
            measured = Instant::now();
            peak = peak.max(job.used_mb());
            if cancelled() {
                break End::Cancelled;
            }
            if start.elapsed() > j.timeout {
                break End::Timeout;
            }
        }
    };
    drop(job);
    let _ = child.wait();
    Ok(Ran { end, peak_mb: peak.round() as i64, seconds: (start.elapsed().as_secs_f64() * 10.0).round() / 10.0 })
}
