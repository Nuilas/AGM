use anyhow::{Result, ensure};
use std::{
    mem::{size_of, zeroed},
    os::windows::io::AsRawHandle,
    process::Child,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_INSUFFICIENT_BUFFER, GetLastError, HANDLE, HWND, INVALID_HANDLE_VALUE,
    },
    NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCP_STATE_LISTEN, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID,
        TCP_TABLE_OWNER_PID_LISTENER,
    },
    Networking::WinSock::{AF_INET, AF_INET6},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
        },
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject, TerminateJobObject,
        },
        Threading::{
            OpenProcess, OpenThread, PROCESS_TERMINATE, ResumeThread, THREAD_SUSPEND_RESUME,
            TerminateProcess,
        },
    },
    UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, PostMessageW, WM_CLOSE},
};

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
struct CloseContext<'a> {
    pids: &'a [u32],
    failed: bool,
}
unsafe extern "system" fn close_window(window: HWND, data: isize) -> i32 {
    // EnumWindows eşzamanlı çağırır; context bu çağrının tamamı boyunca yaşar.
    let context = unsafe { &mut *(data as *mut CloseContext<'_>) };
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(window, &mut pid);
    }
    if context.pids.contains(&pid)
        && unsafe { PostMessageW(window, WM_CLOSE, 0, 0) } == 0
        && unsafe { GetLastError() } == 5
    {
        context.failed = true;
    }
    1
}
pub(super) fn close_windows(pids: &[u32]) -> Result<()> {
    let mut context = CloseContext {
        pids,
        failed: false,
    };
    let result = unsafe {
        EnumWindows(
            Some(close_window),
            (&mut context as *mut CloseContext<'_>) as isize,
        )
    };
    ensure!(
        result != 0 && !context.failed,
        "Antigravity penceresine WM_CLOSE gönderilemedi; yönetici oturumu farklı olabilir."
    );
    Ok(())
}
pub(super) fn terminate(pid: u32) -> Result<()> {
    unsafe {
        let raw = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if raw.is_null() && GetLastError() == 87 {
            return Ok(());
        }
        ensure!(
            !raw.is_null(),
            "Zorla kapatılacak süreç açılamadı (Windows {}).",
            GetLastError()
        );
        let handle = Handle(raw);
        ensure!(
            TerminateProcess(handle.0, 1) != 0,
            "Süreç zorla kapatılamadı (Windows {}).",
            GetLastError()
        );
    }
    Ok(())
}
pub(super) struct Job(Handle);
impl Job {
    pub(super) fn new() -> Result<Self> {
        unsafe {
            let raw = CreateJobObjectW(null(), null());
            ensure!(
                !raw.is_null(),
                "Yardımcı süreç Job Object oluşturulamadı (Windows {}).",
                GetLastError()
            );
            let job = Self(Handle(raw));
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            ensure!(
                SetInformationJobObject(
                    job.0.0,
                    JobObjectExtendedLimitInformation,
                    (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32
                ) != 0,
                "Job Object alt süreç koruması ayarlanamadı (Windows {}).",
                GetLastError()
            );
            Ok(job)
        }
    }
    pub(super) fn attach_and_resume(&self, child: &Child) -> Result<()> {
        unsafe {
            ensure!(
                AssignProcessToJobObject(self.0.0, child.as_raw_handle()) != 0,
                "Yardımcı süreç Job Object içine alınamadı; askıdaki süreç kapatıldı (Windows {}).",
                GetLastError()
            );
            let raw = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
            ensure!(
                raw != INVALID_HANDLE_VALUE,
                "Askıdaki yardımcı süreç thread listesi okunamadı."
            );
            let snapshot = Handle(raw);
            let mut entry: THREADENTRY32 = zeroed();
            entry.dwSize = size_of::<THREADENTRY32>() as u32;
            let mut found = Thread32First(snapshot.0, &mut entry);
            while found != 0 {
                if entry.th32OwnerProcessID == child.id() {
                    let raw = OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID);
                    ensure!(!raw.is_null(), "Yardımcı süreç thread erişimi reddedildi.");
                    let thread = Handle(raw);
                    ensure!(
                        ResumeThread(thread.0) != u32::MAX,
                        "Yardımcı süreç güvenli başlatılamadı."
                    );
                    return Ok(());
                }
                found = Thread32Next(snapshot.0, &mut entry);
            }
        }
        anyhow::bail!("Askıdaki yardımcı süreç thread bulunamadı; süreç kapatıldı.")
    }
    pub(super) fn terminate(&self) {
        unsafe {
            TerminateJobObject(self.0.0, 1);
        }
    }
}

pub(super) fn ports(pid: u32) -> Result<Vec<u16>> {
    let mut ports = std::collections::BTreeSet::new();
    let mut succeeded = false;
    for family in [AF_INET, AF_INET6] {
        unsafe {
            let mut size = 0;
            let status = GetExtendedTcpTable(
                null_mut(),
                &mut size,
                0,
                u32::from(family),
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            );
            if status != ERROR_INSUFFICIENT_BUFFER && status != 0 {
                continue;
            }
            ensure!(
                (4..=8 * 1024 * 1024).contains(&size),
                "PID TCP tablo boyutu güvenli sınırı aşıyor."
            );
            let mut words = vec![0u32; (size as usize).div_ceil(4)];
            let capacity = words.len() * 4;
            let status = GetExtendedTcpTable(
                words.as_mut_ptr().cast(),
                &mut size,
                0,
                u32::from(family),
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            );
            if status != 0 {
                continue;
            }
            ensure!(
                (4..=capacity).contains(&(size as usize)),
                "PID TCP tablo boyutu değişti; tekrar deneyin."
            );
            let count = words[0] as usize;
            let row_size = if family == AF_INET {
                size_of::<MIB_TCPROW_OWNER_PID>()
            } else {
                size_of::<MIB_TCP6ROW_OWNER_PID>()
            };
            ensure!(
                count <= (size as usize - 4) / row_size,
                "PID TCP tablosu geçersiz."
            );
            let data = words.as_ptr().cast::<u8>().add(4);
            for index in 0..count {
                let port = if family == AF_INET {
                    let row = std::ptr::read_unaligned(
                        data.add(index * row_size).cast::<MIB_TCPROW_OWNER_PID>(),
                    );
                    if row.dwOwningPid != pid
                        || row.dwState != MIB_TCP_STATE_LISTEN as u32
                        || (row.dwLocalAddr != 0
                            && row.dwLocalAddr != u32::from_ne_bytes([127, 0, 0, 1]))
                    {
                        continue;
                    }
                    u16::from_be(row.dwLocalPort as u16)
                } else {
                    let row = std::ptr::read_unaligned(
                        data.add(index * row_size).cast::<MIB_TCP6ROW_OWNER_PID>(),
                    );
                    let mut loopback = [0; 16];
                    loopback[15] = 1;
                    if row.dwOwningPid != pid
                        || row.dwState != MIB_TCP_STATE_LISTEN as u32
                        || (row.ucLocalAddr != [0; 16] && row.ucLocalAddr != loopback)
                    {
                        continue;
                    }
                    u16::from_be(row.dwLocalPort as u16)
                };
                if port != 0 {
                    ports.insert(port);
                }
            }
            succeeded = true;
        }
    }
    ensure!(
        succeeded,
        "PID TCP dinleme tablosu okunamadı; sınırlı günlük keşfi gerekli."
    );
    Ok(ports.into_iter().take(32).collect())
}
