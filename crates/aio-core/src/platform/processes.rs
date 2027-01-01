//! Süreç keşfi yalnız geçerli işletim sistemi kullanıcısını kapsar. Sadece süreç adı,
//! IDE'yi kapatmak veya language_server'a kimlik bilgisi göndermek için yeterli değildir.
use super::paths::AppPaths;
use crate::models::StopResult;
use anyhow::{Context, Result, ensure};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
#[cfg(unix)]
use std::{
    io::{Read, Write},
    process::ExitStatus,
};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
#[cfg(unix)]
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessKind {
    App,
    LanguageServer,
}

/// Yalnız doğrulanmış PID'den elde edilen, sır içermeyen runtime kanıtı.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RuntimeHint {
    #[default]
    Unknown,
    ElectronRunAsNode,
}

#[derive(Clone)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub start_time: u64,
    pub exe: Option<PathBuf>,
    pub command: Vec<OsString>,
    pub current_user: bool,
    pub runtime_hint: RuntimeHint,
}

pub(crate) struct AppProcess {
    pub identity: ProcessIdentity,
    pub kind: ProcessKind,
}

struct ProcessSnapshot {
    identity: ProcessIdentity,
    parent: Option<u32>,
    name: OsString,
    user_known: bool,
}

fn same_path(left: &Path, right: &Path) -> bool {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};
        fn normalized(path: &Path) -> Vec<u16> {
            let wide: Vec<_> = path
                .as_os_str()
                .encode_wide()
                .map(|unit| {
                    if unit == u16::from(b'/') {
                        u16::from(b'\\')
                    } else {
                        unit
                    }
                })
                .collect();
            let Some(rest) = wide.strip_prefix(&[92, 92, 63, 92]) else {
                return wide;
            };
            if matches!(rest, [85 | 117, 78 | 110, 67 | 99, 92, ..]) {
                let mut unc = vec![92, 92];
                unc.extend_from_slice(&rest[4..]);
                unc
            } else {
                rest.to_vec()
            }
        }
        let left = normalized(left);
        let right = normalized(right);
        let (Ok(left_len), Ok(right_len)) = (i32::try_from(left.len()), i32::try_from(right.len()))
        else {
            return false;
        };
        // Lossy UTF-8 dönüşümü farklı Windows yol kimliklerini birleştirebilir.
        unsafe {
            CompareStringOrdinal(left.as_ptr(), left_len, right.as_ptr(), right_len, 1)
                == CSTR_EQUAL
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        left == right
    }
}

pub fn is_isolated(command: &[OsString]) -> bool {
    command.iter().any(|a| {
        a.to_string_lossy()
            .split(['/', '\\'])
            .any(|part| part.starts_with("aio-probe-") || part.starts_with("aio-login-"))
    })
}

pub(crate) fn argument(command: &[OsString], flag: &str) -> Option<String> {
    for (i, arg) in command.iter().enumerate() {
        let arg = arg.to_str()?;
        if arg == flag {
            return command.get(i + 1)?.to_str().map(str::to_owned);
        }
        if let Some(value) = arg.strip_prefix(flag).and_then(|s| s.strip_prefix('=')) {
            return Some(value.to_owned());
        }
    }
    None
}

pub fn classify(
    identity: &ProcessIdentity,
    app: Option<&Path>,
    language_server: Option<&Path>,
) -> Option<ProcessKind> {
    if verified_node_host(identity, app, language_server) {
        return None;
    }
    classify_image(identity, app, language_server)
}

fn classify_image(
    identity: &ProcessIdentity,
    app: Option<&Path>,
    language_server: Option<&Path>,
) -> Option<ProcessKind> {
    if !identity.current_user
        || identity.pid == std::process::id()
        || is_isolated(&identity.command)
    {
        return None;
    }
    let exe = identity.exe.as_deref()?;
    if language_server.is_some_and(|p| same_path(exe, p)) {
        return Some(ProcessKind::LanguageServer);
    }
    let basename = exe.file_name()?.to_str()?.to_ascii_lowercase();
    let ls_name = [
        "language_server",
        "language_server.exe",
        "language_server_windows_x64.exe",
        "language_server_windows_arm64.exe",
        "language_server_linux_x64",
        "language_server_linux_arm",
        "language_server_macos_arm",
        "language_server_macos_x64",
    ]
    .contains(&basename.as_str());
    if ls_name
        && (argument(&identity.command, "--override_ide_name").as_deref() == Some("antigravity")
            || argument(&identity.command, "--app_data_dir").as_deref() == Some("antigravity"))
    {
        return Some(ProcessKind::LanguageServer);
    }
    if app.is_some_and(|p| same_path(exe, p)) {
        return Some(ProcessKind::App);
    }
    // macOS yardımcıları yalnız bu kurulumun bundle dizininden kabul edilir.
    #[cfg(target_os = "macos")]
    {
        if let Some(contents) = app.and_then(Path::parent).and_then(Path::parent)
            && exe.starts_with(contents.join("Frameworks"))
            && [
                "antigravity helper",
                "antigravity helper (gpu)",
                "antigravity helper (plugin)",
                "antigravity helper (renderer)",
            ]
            .contains(&basename.as_str())
        {
            return Some(ProcessKind::App);
        }
    }
    None
}

fn node_host_candidate(
    identity: &ProcessIdentity,
    app: Option<&Path>,
    language_server: Option<&Path>,
) -> bool {
    // LS kimliği her zaman önceliklidir. Bundle yardımcıları ve Electron --type
    // süreçleri, bir üst süreçten runtime işaretini miras alsalar da IDE olarak kalır.
    classify_image(identity, app, language_server) == Some(ProcessKind::App)
        && app.is_some_and(|app| {
            identity
                .exe
                .as_deref()
                .is_some_and(|exe| same_path(exe, app))
        })
        && identity.start_time != 0
        && !identity.command.is_empty()
        && identity.command.iter().all(|arg| {
            arg.to_str()
                .is_some_and(|arg| arg != "--type" && !arg.starts_with("--type="))
        })
}

fn verified_node_host(
    identity: &ProcessIdentity,
    app: Option<&Path>,
    language_server: Option<&Path>,
) -> bool {
    identity.runtime_hint == RuntimeHint::ElectronRunAsNode
        && node_host_candidate(identity, app, language_server)
}

fn runtime_hint(environment: &[OsString]) -> RuntimeHint {
    let mut enabled = None;
    for entry in environment {
        let Some(entry) = entry.to_str() else {
            return RuntimeHint::Unknown;
        };
        let Some((key, value)) = entry.split_once('=') else {
            continue;
        };
        let matches = if cfg!(windows) {
            key.eq_ignore_ascii_case("ELECTRON_RUN_AS_NODE")
        } else {
            key == "ELECTRON_RUN_AS_NODE"
        };
        if matches {
            // Yalnız açık "1" kanıttır; eksik, yinelenen veya belirsiz değerler
            // muafiyet sağlamaz. --import ve pencere yokluğu kanıt değildir.
            if enabled.is_some() {
                return RuntimeHint::Unknown;
            }
            enabled = Some(value == "1");
        }
    }
    if enabled == Some(true) {
        RuntimeHint::ElectronRunAsNode
    } else {
        RuntimeHint::Unknown
    }
}

fn system() -> Result<System> {
    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .with_exe(UpdateKind::Always)
            .with_cmd(UpdateKind::Always)
            .with_user(UpdateKind::Always),
    );
    ensure!(
        system
            .process(Pid::from_u32(std::process::id()))
            .and_then(|p| p.user_id())
            .is_some(),
        "Geçerli işletim sistemi kullanıcısı belirlenemedi; süreç taraması güvenlik nedeniyle durduruldu."
    );
    Ok(system)
}

fn identity(system: &System, process: &sysinfo::Process) -> ProcessIdentity {
    let own = system
        .process(Pid::from_u32(std::process::id()))
        .and_then(|p| p.user_id());
    ProcessIdentity {
        pid: process.pid().as_u32(),
        start_time: process.start_time(),
        exe: process.exe().map(Path::to_owned),
        command: process.cmd().to_vec(),
        current_user: own.is_some() && process.user_id() == own,
        runtime_hint: RuntimeHint::Unknown,
    }
}

fn same_identity(expected: &ProcessIdentity, actual: &ProcessIdentity) -> bool {
    actual.pid == expected.pid
        && actual.start_time == expected.start_time
        && actual.exe == expected.exe
        && expected.current_user
        && actual.current_user
}

fn bind_runtime_hint(
    expected: &ProcessIdentity,
    observed: &ProcessIdentity,
    after: &ProcessIdentity,
    hint: RuntimeHint,
) -> RuntimeHint {
    if same_identity(expected, observed)
        && same_identity(expected, after)
        && observed.command == expected.command
        && after.command == expected.command
    {
        hint
    } else {
        RuntimeHint::Unknown
    }
}

fn read_runtime_hint(system: &System, expected: &ProcessIdentity, paths: &AppPaths) -> RuntimeHint {
    if !node_host_candidate(
        expected,
        paths.binary.as_deref(),
        paths.language_server.as_deref(),
    ) {
        return RuntimeHint::Unknown;
    }
    // Global tarama environment okumaz. Yalnız önceden kullanıcı/kurulum exe'si
    // doğrulanmış PID burada okunur; ilk snapshot Windows süreç handle'ını tutar.
    // Geçici System bırakılınca ham environment da bırakılır; yalnız ipucu saklanır.
    let mut targeted = System::new();
    let updated = targeted.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[Pid::from_u32(expected.pid)]),
        true,
        ProcessRefreshKind::nothing()
            .with_exe(UpdateKind::Always)
            .with_cmd(UpdateKind::Always)
            .with_user(UpdateKind::Always)
            .with_environ(UpdateKind::Always),
    );
    let Some(process) = targeted.process(Pid::from_u32(expected.pid)) else {
        return RuntimeHint::Unknown;
    };
    let actual = identity(system, process);
    if updated != 1 || !same_identity(expected, &actual) || actual.command != expected.command {
        return RuntimeHint::Unknown;
    }
    let hint = runtime_hint(process.environ());
    if hint == RuntimeHint::Unknown {
        return hint;
    }
    let mut after = System::new();
    let updated = after.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[Pid::from_u32(expected.pid)]),
        true,
        ProcessRefreshKind::nothing()
            .with_exe(UpdateKind::Always)
            .with_cmd(UpdateKind::Always)
            .with_user(UpdateKind::Always),
    );
    let Some(after_process) = after.process(Pid::from_u32(expected.pid)) else {
        return RuntimeHint::Unknown;
    };
    if updated != 1 {
        return RuntimeHint::Unknown;
    }
    bind_runtime_hint(expected, &actual, &identity(system, after_process), hint)
}

fn snapshot(paths: &AppPaths) -> Result<Vec<ProcessSnapshot>> {
    let system = system()?;
    Ok(system
        .processes()
        .values()
        .map(|process| {
            let mut id = identity(&system, process);
            id.runtime_hint = read_runtime_hint(&system, &id, paths);
            ProcessSnapshot {
                identity: id,
                parent: process.parent().map(Pid::as_u32),
                name: process.name().to_owned(),
                user_known: process.user_id().is_some(),
            }
        })
        .collect())
}

#[derive(Debug, thiserror::Error)]
#[error(
    "Antigravity olabilecek bir süreç var ancak kurulum/kullanıcı kimliği doğrulanamadı; keyring işlemi durduruldu. Uygulamayı elle kapatın veya kurulum yolu override'larını düzeltin."
)]
struct UnverifiedProcess;

pub(crate) fn scan(paths: &AppPaths) -> Result<Vec<AppProcess>> {
    // Windows'ta kapanmakta olan (terminating) bir Antigravity veya sidecar süreci kısa süreliğine
    // exe/kullanıcı bilgisi okunmadan süreç tablosunda görünebilir; kalıcı yabancı süreçlerde
    // fail-closed korunur.
    scan_with_retry(paths, 8, Duration::from_millis(150), || snapshot(paths))
}

fn scan_with_retry<F>(
    paths: &AppPaths,
    attempts: usize,
    delay: Duration,
    mut take_snapshot: F,
) -> Result<Vec<AppProcess>>
where
    F: FnMut() -> Result<Vec<ProcessSnapshot>>,
{
    let attempts = attempts.max(1);
    for attempt in 0..attempts {
        match scan_snapshot(&take_snapshot()?, paths) {
            Ok(found) => return Ok(found),
            Err(error) if error.is::<UnverifiedProcess>() && attempt + 1 < attempts => {
                if !delay.is_zero() {
                    thread::sleep(delay);
                }
            }
            Err(error) => return Err(error),
        }
    }
    unreachable!("attempts >= 1")
}

/// Salt okunur keşif; ham argv/environment veya hesap verisi dışarı verilmez.
pub fn discovered_processes(paths: &AppPaths) -> Result<Vec<(u32, ProcessKind)>> {
    let mut found: Vec<_> = scan(paths)?
        .into_iter()
        .map(|process| (process.identity.pid, process.kind))
        .collect();
    found.sort_unstable_by_key(|(pid, _)| *pid);
    Ok(found)
}

fn scan_snapshot(snapshot: &[ProcessSnapshot], paths: &AppPaths) -> Result<Vec<AppProcess>> {
    let mut found = Vec::new();
    let mut unverified = false;
    for process in snapshot {
        let id = &process.identity;
        if let Some(kind) = classify(
            id,
            paths.binary.as_deref(),
            paths.language_server.as_deref(),
        ) {
            found.push(AppProcess {
                identity: id.clone(),
                kind,
            });
            continue;
        }
        if (id.current_user || !process.user_known)
            && !is_isolated(&id.command)
            && !verified_node_host(
                id,
                paths.binary.as_deref(),
                paths.language_server.as_deref(),
            )
        {
            let name = process.name.to_string_lossy();
            unverified |= name.eq_ignore_ascii_case("antigravity")
                || name.eq_ignore_ascii_case("antigravity.exe")
                || argument(&id.command, "--override_ide_name").as_deref() == Some("antigravity")
                || argument(&id.command, "--app_data_dir").as_deref() == Some("antigravity");
        }
    }
    if found.is_empty() && unverified {
        return Err(UnverifiedProcess.into());
    }
    Ok(found)
}

fn select_stop(snapshot: &[ProcessSnapshot], paths: &AppPaths) -> Vec<ProcessIdentity> {
    let mut selected = std::collections::BTreeMap::new();
    for process in snapshot {
        let id = &process.identity;
        if classify(
            id,
            paths.binary.as_deref(),
            paths.language_server.as_deref(),
        )
        .is_some()
        {
            selected.insert(id.pid, id.clone());
        }
    }
    // Yalnız sahip olunan alt süreçler kapsanır; doğrulanmış Node-host ağacı
    // IDE'nin çocuğu olsa da bu genişletmeye katılmaz. LS kökleri bağımsız tanınır.
    loop {
        let mut added = false;
        for process in snapshot {
            let id = &process.identity;
            if id.current_user
                && id.pid != std::process::id()
                && !is_isolated(&id.command)
                && !verified_node_host(
                    id,
                    paths.binary.as_deref(),
                    paths.language_server.as_deref(),
                )
                && !selected.contains_key(&id.pid)
                && process
                    .parent
                    .is_some_and(|parent| selected.contains_key(&parent))
            {
                selected.insert(id.pid, id.clone());
                added = true;
            }
        }
        if !added {
            break;
        }
    }
    selected.into_values().collect()
}

fn primary_stop_targets(snapshot: &[ProcessSnapshot], paths: &AppPaths) -> Vec<ProcessIdentity> {
    snapshot
        .iter()
        .filter(|process| {
            classify(
                &process.identity,
                paths.binary.as_deref(),
                paths.language_server.as_deref(),
            )
            .is_some()
        })
        .map(|process| process.identity.clone())
        .collect()
}

pub(crate) fn stop(paths: &AppPaths, force: bool) -> Result<StopResult> {
    let snap = snapshot(paths)?;
    let ids = select_stop(&snap, paths);
    if ids.is_empty() {
        return Ok(StopResult::default());
    }
    let primary = primary_stop_targets(&snap, paths);
    let live = remaining(&ids)?;
    #[cfg(unix)]
    {
        for pid in &live {
            // SAFETY: yalnız az önce doğrulanan kullanıcı kimlikleri ve pozitif PID'ler geçerlidir.
            let status = unsafe { libc::kill(*pid as libc::pid_t, libc::SIGTERM) };
            if status != 0 && std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH) {
                anyhow::bail!("Antigravity sürecine SIGTERM gönderilemedi.");
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        windows::close_windows(&live)?;
    }
    // Yalnızca Antigravity uygulaması ve language_server süreçlerinin çıkışı beklenir;
    // başsız alt süreçler (cmd.exe, conhost.exe, MCP sunucuları) WM_CLOSE almadığı
    // için kapanma kontrolünü ve hesap geçişini bloklamamalıdır.
    let deadline = Instant::now() + Duration::from_secs(12);
    let mut primary_live = remaining(&primary)?;
    while !primary_live.is_empty() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(150));
        primary_live = remaining(&primary)?;
    }
    let mut forced = false;
    if force && !primary_live.is_empty() {
        forced = true;
        for pid in &primary_live {
            #[cfg(unix)]
            unsafe {
                if libc::kill(*pid as libc::pid_t, libc::SIGKILL) != 0
                    && std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
                {
                    anyhow::bail!("Antigravity süreci zorla kapatılamadı.");
                }
            }
            #[cfg(target_os = "windows")]
            windows::terminate(*pid)?;
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            primary_live = remaining(&primary)?;
            if primary_live.is_empty() || Instant::now() >= deadline {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
    Ok(StopResult {
        stopped: primary
            .iter()
            .map(|p| p.pid)
            .filter(|pid| !primary_live.contains(pid))
            .collect(),
        remaining: primary_live,
        forced,
    })
}

fn remaining(ids: &[ProcessIdentity]) -> Result<Vec<u32>> {
    let system = system()?;
    let mut live = Vec::new();
    for expected in ids {
        if let Some(p) = system.process(Pid::from_u32(expected.pid)) {
            let actual = identity(&system, p);
            // PID reuse or changed owner never becomes a stop target.
            if actual.start_time == expected.start_time
                && actual.exe == expected.exe
                && actual.current_user
                && p.status() != sysinfo::ProcessStatus::Zombie
            {
                live.push(expected.pid);
            }
        }
    }
    Ok(live)
}

pub(crate) fn start(paths: &AppPaths) -> Result<()> {
    if !scan(paths)?.is_empty() {
        return Ok(());
    }
    let binary = paths
        .binary
        .as_ref()
        .context("Antigravity çalıştırılabilir dosyası bulunamadı.")?;
    let mut command = Command::new(binary);
    command
        .current_dir(&paths.home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0000_0208);
    }
    let mut child = command.spawn().context("Antigravity başlatılamadı.")?;
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(unix)]
pub(crate) struct Captured {
    pub status: ExitStatus,
    pub stdout: Zeroizing<Vec<u8>>,
    #[cfg(target_os = "linux")]
    pub stderr: Zeroizing<Vec<u8>>,
}

/// Bounded command execution without a shell. No stdout/stderr is ever formatted into an error.
#[cfg(unix)]
pub(crate) fn capture(
    command: &mut Command,
    input: Option<&[u8]>,
    limit: usize,
    timeout: Duration,
) -> Result<Captured> {
    command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut guard = ChildGuard::spawn(command)?;
    let stdout = guard
        .child
        .stdout
        .take()
        .context("Komut stdout kanalı yok.")?;
    let stderr = guard
        .child
        .stderr
        .take()
        .context("Komut stderr kanalı yok.")?;
    let out = thread::spawn(move || read_output(stdout, limit));
    let err = thread::spawn(move || read_output(stderr, 16 * 1024));
    let writer = input.map(|bytes| {
        let bytes = Zeroizing::new(bytes.to_owned());
        let stdin = guard.child.stdin.take();
        thread::spawn(move || {
            if let Some(mut stdin) = stdin {
                stdin.write_all(&bytes)
            } else {
                Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "stdin"))
            }
        })
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = guard.child.try_wait().context("Komut durumu okunamadı.")? {
            break Some(status);
        }
        if Instant::now() >= deadline {
            break None;
        }
        thread::sleep(Duration::from_millis(20));
    };
    // Also terminate inherited-pipe descendants even if the direct command has exited.
    guard.shutdown();
    let output = out
        .join()
        .map_err(|_| anyhow::anyhow!("Komut çıktısı okunamadı."))??;
    let error = err
        .join()
        .map_err(|_| anyhow::anyhow!("Komut hata kanalı okunamadı."))??;
    if let Some(writer) = writer {
        writer
            .join()
            .map_err(|_| anyhow::anyhow!("Komut stdin kanalı kapandı."))?
            .context("Komut stdin verisini kabul etmedi.")?;
    }
    #[cfg(not(target_os = "linux"))]
    drop(error);
    Ok(Captured {
        status: status.context("Yerel komut zaman aşımına uğradı; alt süreçler kapatıldı.")?,
        stdout: output,
        #[cfg(target_os = "linux")]
        stderr: error,
    })
}
#[cfg(unix)]
fn read_output(reader: impl Read, limit: usize) -> Result<Zeroizing<Vec<u8>>> {
    let mut bytes = Zeroizing::new(Vec::new());
    reader
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .context("Yerel komut çıktısı okunamadı.")?;
    ensure!(
        bytes.len() <= limit,
        "Yerel komut çıktı boyutu güvenli sınırı aşıyor; çıktı gizlendi."
    );
    Ok(bytes)
}

/// RAII owns the entire isolated helper tree, including failed/timeout launches.
pub(crate) struct ChildGuard {
    pub child: Child,
    closed: bool,
    #[cfg(target_os = "windows")]
    job: windows::Job,
}
impl ChildGuard {
    pub(crate) fn spawn(command: &mut Command) -> Result<Self> {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::process::CommandExt;
            let parent = unsafe { libc::getpid() };
            // Fork sonrasında yalnız async-signal-safe çağrılar yapılabilir.
            unsafe {
                command.pre_exec(move || {
                    if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    if libc::getppid() != parent {
                        return Err(std::io::Error::from_raw_os_error(libc::ESRCH));
                    }
                    Ok(())
                });
            }
        }
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            // Start suspended so no descendant can escape before the Job Object assignment.
            command.creation_flags(0x0800_0004); // CREATE_NO_WINDOW | CREATE_SUSPENDED
        }
        #[cfg(target_os = "windows")]
        let job = windows::Job::new()?;
        let mut child = command.spawn().context(
            "Yerel yardımcı program başlatılamadı; kurulum ve kullanıcı oturumunu kontrol edin.",
        )?;
        #[cfg(target_os = "windows")]
        {
            if let Err(error) = job.attach_and_resume(&child) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        }
        #[cfg(not(target_os = "windows"))]
        let _ = &mut child;
        Ok(Self {
            child,
            closed: false,
            #[cfg(target_os = "windows")]
            job,
        })
    }
    pub(crate) fn shutdown(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        #[cfg(unix)]
        unsafe {
            libc::kill(-(self.child.id() as libc::pid_t), libc::SIGTERM);
        }
        #[cfg(target_os = "windows")]
        self.job.terminate();
        let deadline = Instant::now() + Duration::from_millis(400);
        while self.child.try_wait().ok().flatten().is_none() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        #[cfg(unix)]
        unsafe {
            libc::kill(-(self.child.id() as libc::pid_t), libc::SIGKILL);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub(crate) fn listening_ports(pid: u32) -> Result<Vec<u16>> {
    #[cfg(target_os = "linux")]
    {
        linux_ports(pid)
    }
    #[cfg(target_os = "windows")]
    {
        windows::ports(pid)
    }
    #[cfg(target_os = "macos")]
    {
        let output = capture(
            Command::new("/usr/sbin/lsof").args([
                "-nP",
                "-a",
                "-p",
                &pid.to_string(),
                "-iTCP",
                "-sTCP:LISTEN",
                "-Fn",
            ]),
            None,
            128 * 1024,
            Duration::from_secs(2),
        )?;
        ensure!(
            output.status.success(),
            "PID dinleme portları lsof ile bulunamadı."
        );
        Ok(parse_lsof_ports(&String::from_utf8_lossy(&output.stdout)))
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        let _ = pid;
        anyhow::bail!("PID port keşfi desteklenmiyor.")
    }
}

/// lsof is invoked for one verified PID; accept only loopback/wildcard LISTEN addresses.
pub fn parse_lsof_ports(text: &str) -> Vec<u16> {
    let mut ports = std::collections::BTreeSet::new();
    for line in text.lines().take(4096) {
        let Some(address) = line.strip_prefix('n') else {
            continue;
        };
        let Some((host, port)) = address.rsplit_once(':') else {
            continue;
        };
        if !["127.0.0.1", "[::1]", "*", "0.0.0.0", "[::]"].contains(&host) {
            continue;
        }
        if let Ok(port) = port.parse::<u16>()
            && port != 0
        {
            ports.insert(port);
        }
    }
    ports.into_iter().take(32).collect()
}

#[cfg(target_os = "linux")]
fn linux_ports(pid: u32) -> Result<Vec<u16>> {
    use super::paths::read_bounded;
    use std::{collections::BTreeSet, fs};
    let mut inodes = BTreeSet::new();
    for entry in fs::read_dir(format!("/proc/{pid}/fd"))
        .context("PID soketleri okunamadı.")?
        .take(8192)
    {
        if let Ok(link) = entry.and_then(|e| fs::read_link(e.path()))
            && let Some(inode) = link
                .to_str()
                .and_then(|s| s.strip_prefix("socket:["))
                .and_then(|s| s.strip_suffix(']'))
        {
            inodes.insert(inode.to_owned());
        }
    }
    let mut ports = BTreeSet::new();
    for table in ["tcp", "tcp6"] {
        let Ok(bytes) = read_bounded(
            Path::new(&format!("/proc/{pid}/net/{table}")),
            2 * 1024 * 1024,
        ) else {
            continue;
        };
        for line in String::from_utf8_lossy(&bytes).lines().skip(1).take(32768) {
            let fields: Vec<_> = line.split_ascii_whitespace().take(12).collect();
            if fields.len() < 10 || fields[3] != "0A" || !inodes.contains(fields[9]) {
                continue;
            }
            let Some((address, port)) = fields[1].split_once(':') else {
                continue;
            };
            if ![
                "0100007F",
                "00000000",
                "00000000000000000000000000000000",
                "00000000000000000000000001000000",
            ]
            .contains(&address)
            {
                continue;
            }
            if let Ok(port) = u16::from_str_radix(port, 16)
                && port != 0
            {
                ports.insert(port);
            }
        }
    }
    Ok(ports.into_iter().take(32).collect())
}

#[cfg(target_os = "windows")]
#[path = "processes_windows.rs"]
mod windows;

#[cfg(test)]
#[path = "processes_tests.rs"]
mod tests;
