use aio_core::{Secret, Service, Snapshot, SwitchOptions};
use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use std::{
    io::{self, BufRead, Write},
    path::PathBuf,
    process::Command,
    time::Duration,
};

#[derive(Parser, Debug)]
#[command(
    name = "agm",
    version,
    about = "Antigravity Manager (AGM) · Hesap ve kota merkezi"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}
#[derive(Subcommand, Debug)]
enum Commands {
    /// Canlı Antigravity hesabını ana profil olarak kaydet.
    Init,
    /// Oturum, uygulama ve profil durumunu göster.
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Hesap profillerini yönet.
    Accounts {
        #[command(subcommand)]
        command: AccountsCommand,
    },
    /// Google OAuth ile canlı hesabı değiştirmeden profil ekle.
    Login,
    /// Bir profile geç.
    Use(SwitchArgs),
    /// Önbellekteki kotaları göster veya canlı yenile.
    Quota {
        name: Option<String>,
        #[arg(long)]
        all: bool,
        #[arg(long)]
        refresh: bool,
        #[arg(long)]
        json: bool,
    },
    /// Yerel Rune masaüstü arayüzünü aç; HTTP sunucusu başlatılmaz.
    Ui {
        #[arg(long)]
        demo: bool,
    },
    /// Kotaları izle ve eşik bildirimlerini gönder.
    Watch {
        #[arg(long,value_parser=clap::value_parser!(u64).range(30..=86400))]
        interval: Option<u64>,
        #[arg(long)]
        all: bool,
        #[arg(long)]
        once: bool,
        #[arg(long)]
        no_notify: bool,
    },
    /// Antigravity süreçlerini yönet.
    App {
        #[command(subcommand)]
        command: AppCommand,
    },
    /// Ortamı ve isteğe bağlı olarak canlı kota erişimini denetle.
    Doctor {
        #[arg(long)]
        json: bool,
        #[arg(long)]
        probe: bool,
    },
    /// GitHub Releases üzerinden yeni sürümü denetle ve tek adımda güncelle.
    Update {
        #[arg(long)]
        check: bool,
        #[arg(long)]
        json: bool,
    },
}
#[derive(Subcommand, Debug)]
enum AccountsCommand {
    List {
        #[arg(long)]
        json: bool,
    },
    Login,
    Capture(CaptureArgs),
    Add(CaptureArgs),
    Use(SwitchArgs),
    Rename {
        old: String,
        new: String,
    },
    Delete {
        name: String,
        #[arg(long)]
        yes: bool,
    },
    Primary {
        name: String,
    },
    /// Hesap profillerini şifreli paket olarak dışa aktar.
    Export(ExportArgs),
    /// Şifreli hesap paketini içe aktar.
    Import(ImportArgs),
}
#[derive(Args, Debug)]
struct ExportArgs {
    path: PathBuf,
    #[arg(long, conflicts_with = "passphrase_env")]
    passphrase_stdin: bool,
    #[arg(long)]
    passphrase_env: Option<String>,
    #[arg(long)]
    json: bool,
}
#[derive(Args, Debug)]
struct ImportArgs {
    path: PathBuf,
    #[arg(long)]
    overwrite: bool,
    #[arg(long, conflicts_with = "passphrase_env")]
    passphrase_stdin: bool,
    #[arg(long)]
    passphrase_env: Option<String>,
    #[arg(long)]
    json: bool,
}
#[derive(Args, Debug)]
struct CaptureArgs {
    name: String,
    #[arg(long)]
    label: Option<String>,
    #[arg(long)]
    overwrite: bool,
    #[arg(long)]
    primary: bool,
}
#[derive(Args, Debug)]
struct SwitchArgs {
    name: String,
    #[arg(long)]
    stop: bool,
    #[arg(long, conflicts_with = "no_launch")]
    launch: bool,
    #[arg(long)]
    no_launch: bool,
    #[arg(long)]
    restart: bool,
    #[arg(long)]
    no_validate: bool,
    #[arg(long)]
    force: bool,
}
#[derive(Subcommand, Debug)]
enum AppCommand {
    Status,
    Start,
    Stop {
        #[arg(long)]
        force: bool,
    },
}

fn main() {
    if let Err(error) = run(Cli::parse()) {
        eprintln!("Hata: {}", aio_core::util::redact(&format!("{error:#}")));
        std::process::exit(1);
    }
}
fn run(cli: Cli) -> Result<()> {
    let command = cli.command.unwrap_or(Commands::Ui { demo: false });
    if let Commands::Ui { demo } = command {
        return launch_ui(demo);
    }
    if let Commands::Update { check, json } = command {
        let info = aio_core::updater::check_update()?;
        if json {
            print_json(&info)?;
        } else if info.update_available {
            println!(
                "Yeni sürüm mevcut: v{} (mevcut: v{})",
                info.latest_version, info.current_version
            );
            println!("Sürüm sayfası: {}", info.release_url);
        } else {
            println!("Uygulama güncel (v{}).", info.current_version);
        }
        if !check && info.update_available {
            println!("Kurulum paketi indiriliyor ve SHA-256 doğrulanıyor…");
            let path = aio_core::updater::download_and_launch_update(&info)?;
            println!("Kurulum başlatıldı: {}", path.display());
        }
        return Ok(());
    }
    if matches!(
        command,
        Commands::App {
            command: AppCommand::Status
        }
    ) {
        let backend = aio_core::NativeBackend::discover(std::env::current_dir()?)?;
        return print_json(&aio_core::Backend::app_info(&backend)?);
    }
    let cancellation = aio_core::Cancellation::default();
    let signal = cancellation.clone();
    ctrlc::set_handler(move || signal.cancel())
        .context("Güvenli iptal işleyicisi kurulamadı; hesap işlemi başlatılmadı.")?;
    let svc = Service::native_with_cancellation(cancellation)?;
    match command {
        Commands::Init => {
            let state = svc.bootstrap()?;
            if state.profiles.is_empty() {
                bail!("Canlı oturum yok. Antigravity’de giriş yapıp tekrar deneyin.");
            }
            println!(
                "{} hesap hazır. Aktif: {}. Ana hesap: {}.",
                state.profiles.len(),
                state.active.as_deref().unwrap_or("yok"),
                state.primary.as_deref().unwrap_or("yok")
            );
        }
        Commands::Status { json } => print_snapshot(&svc.snapshot_fresh()?, json)?,
        Commands::Accounts { command } => match command {
            AccountsCommand::List { json } => {
                let s = svc.snapshot_fresh()?;
                if json {
                    print_json(&s.accounts)?
                } else {
                    print_accounts(&s, false)
                }
            }
            AccountsCommand::Login => login(&svc)?,
            AccountsCommand::Capture(a) | AccountsCommand::Add(a) => {
                let r = svc.capture(&a.name, a.label.as_deref(), a.overwrite, a.primary)?;
                println!("{}", r.message);
            }
            AccountsCommand::Use(a) => switch(&svc, a)?,
            AccountsCommand::Rename { old, new } => {
                svc.rename(&old, &new)?;
                println!("Profil yeniden adlandırıldı: {old} → {new}");
            }
            AccountsCommand::Delete { name, yes } => {
                if !yes && !confirm(&format!("'{name}' profili ve kasadaki token silinsin mi?"))? {
                    bail!("Silme iptal edildi.");
                }
                svc.delete(&name)?;
                println!("Profil silindi: {name}");
            }
            AccountsCommand::Primary { name } => {
                let p = svc.set_primary(&name)?;
                println!("Ana hesap: {} ({})", p.label, p.email);
            }
            AccountsCommand::Export(a) => export_accounts(&svc, a)?,
            AccountsCommand::Import(a) => import_accounts(&svc, a)?,
        },
        Commands::Login => login(&svc)?,
        Commands::Use(a) => switch(&svc, a)?,
        Commands::Quota {
            name,
            all,
            refresh,
            json,
        } => {
            let mut failed = 0;
            if refresh {
                svc.bootstrap()?;
                if all || name.is_none() {
                    let results = svc.refresh_all(true)?;
                    if results.is_empty() {
                        bail!("Yenilenecek kayıtlı hesap yok.");
                    }
                    failed = results.iter().filter(|q| !q.ok).count();
                } else if let Some(ref name) = name {
                    failed = usize::from(!svc.refresh_one(name, true)?.ok);
                }
            }
            let mut s = svc.snapshot_fresh()?;
            if let Some(name) = name {
                if !s.accounts.iter().any(|a| a.profile.name == name) {
                    bail!("'{name}' profili bulunamadı.");
                }
                s.accounts.retain(|a| a.profile.name == name);
            }
            if json {
                print_json(&s.accounts)?
            } else {
                print_accounts(&s, true)
            }
            if failed > 0 {
                bail!(
                    "{failed} hesabın kotası yenilenemedi; hata ayrıntıları hesap çıktısında gösterildi."
                );
            }
        }
        Commands::Watch {
            interval,
            all,
            once,
            no_notify,
        } => {
            svc.bootstrap()?;
            while !svc.is_cancelled() {
                let result = if all {
                    svc.refresh_all(true).and_then(|quotas| quotas_ok(&quotas))
                } else {
                    svc.refresh_active(true)
                        .and_then(|quota| quotas_ok(quota.as_slice()))
                };
                if svc.is_cancelled() {
                    return result.and_then(|()| svc.check_cancelled());
                }
                if let Err(ref e) = result
                    && !once
                {
                    eprintln!("Yenileme: {}", aio_core::util::redact(&e.to_string()));
                }
                for alert in svc.evaluate_alerts(!no_notify)? {
                    println!("{}", alert.message);
                }
                let snap = svc.snapshot_fresh()?;
                println!(
                    "{} kontrol tamamlandı.",
                    chrono::Local::now().format("%H:%M:%S")
                );
                if once {
                    result?;
                    break;
                }
                let delay = interval
                    .unwrap_or(snap.settings.poll_seconds)
                    .clamp(30, 86400);
                for _ in 0..delay {
                    if svc.is_cancelled() {
                        break;
                    }
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
        }
        Commands::App { command } => match command {
            AppCommand::Status => print_json(&svc.snapshot_fresh()?.app)?,
            AppCommand::Start => {
                svc.start_app()?;
                println!("Antigravity başlatıldı.");
            }
            AppCommand::Stop { force } => {
                let result = svc.stop_app(force)?;
                if !result.remaining.is_empty() {
                    bail!("Kapanmayan Antigravity süreçleri: {:?}", result.remaining);
                }
                println!("Antigravity durduruldu.");
            }
        },
        Commands::Doctor { json, probe } => {
            let checks = svc.doctor(probe)?;
            if json {
                print_json(&checks)?
            } else {
                for c in &checks {
                    println!(
                        "{} {:<22} {}",
                        if c.ok { "OK  " } else { "HATA" },
                        c.name,
                        c.detail
                    );
                    if let Some(h) = &c.hint {
                        println!("     {h}");
                    }
                }
            }
            if checks.iter().any(|c| !c.ok) {
                std::process::exit(2);
            }
        }
        Commands::Ui { .. } | Commands::Update { .. } => unreachable!(),
    }
    svc.check_cancelled()
}
fn quotas_ok(quotas: &[aio_core::UserQuota]) -> Result<()> {
    if quotas.is_empty() {
        bail!("Yenilenecek canlı/kayıtlı hesap yok.");
    }
    let failed = quotas.iter().filter(|quota| !quota.ok).count();
    if failed > 0 {
        bail!("{failed} hesabın kotası okunamadı; hesapların hata ayrıntılarını kontrol edin.");
    }
    Ok(())
}
fn login(svc: &Service) -> Result<()> {
    println!("Google girişini tarayıcıda tamamlayın. Mevcut canlı hesap değişmez.");
    let worker_service = svc.clone();
    let worker = std::thread::spawn(move || worker_service.login());
    let mut printed_url = false;
    while !worker.is_finished() {
        if !printed_url
            && let Ok(snapshot) = svc.snapshot()
            && let Some(url) = snapshot.login.auth_url
        {
            println!("Tarayıcı açılmadıysa bu bağlantıyı açın (bağlantıyı paylaşmayın):\n{url}");
            printed_url = true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let result = worker
        .join()
        .map_err(|_| anyhow::anyhow!("Giriş işçisi beklenmedik biçimde kapandı."))??;
    println!("{}", result.message);
    Ok(())
}
fn switch(svc: &Service, a: SwitchArgs) -> Result<()> {
    let launch = if a.no_launch {
        Some(false)
    } else if a.launch || a.restart {
        Some(true)
    } else {
        None
    };
    let result = svc.switch(
        &a.name,
        SwitchOptions {
            stop: a.stop || a.restart,
            launch,
            validate: !a.no_validate,
            force: a.force,
        },
    )?;
    println!("Geçiş yapıldı: {} ({})", result.profile, result.email);
    if let Some(warning) = result.warning {
        eprintln!("Uyarı: {warning}");
    }
    Ok(())
}
fn export_accounts(svc: &Service, args: ExportArgs) -> Result<()> {
    let passphrase =
        resolve_passphrase(args.passphrase_env.as_deref(), args.passphrase_stdin, true)?;
    let result = svc.export_accounts(&args.path, passphrase.expose())?;
    if args.json {
        return print_json(&result);
    }
    println!(
        "{} hesap şifreli olarak dışa aktarıldı: {}",
        result.exported, result.path
    );
    if !result.skipped.is_empty() {
        println!(
            "Atlanan (kasasız) profiller ({}): {}",
            result.skipped.len(),
            result.skipped.join(", ")
        );
    }
    Ok(())
}
fn import_accounts(svc: &Service, args: ImportArgs) -> Result<()> {
    let passphrase =
        resolve_passphrase(args.passphrase_env.as_deref(), args.passphrase_stdin, false)?;
    let result = svc.import_accounts(&args.path, passphrase.expose(), args.overwrite)?;
    if args.json {
        return print_json(&result);
    }
    println!(
        "İçe aktarma tamamlandı: {} yeni, {} güncellendi, {} atlandı.",
        result.imported.len(),
        result.updated.len(),
        result.skipped.len()
    );
    if !result.imported.is_empty() {
        println!("Yeni: {}", result.imported.join(", "));
    }
    if !result.updated.is_empty() {
        println!("Güncellenen: {}", result.updated.join(", "));
    }
    if !result.skipped.is_empty() {
        println!("Atlanan: {}", result.skipped.join(", "));
    }
    if let Some(primary) = &result.primary {
        println!("Ana hesap: {primary}");
    }
    Ok(())
}
fn resolve_passphrase(
    passphrase_env: Option<&str>,
    passphrase_stdin: bool,
    confirm_twice: bool,
) -> Result<Secret> {
    if passphrase_env.is_none() && !passphrase_stdin {
        let first = aio_core::platform::read_secret_tty_line("Parola (en az 8 karakter): ")?;
        if first.expose().is_empty() {
            bail!("Parola boş olamaz.");
        }
        if confirm_twice {
            let second = aio_core::platform::read_secret_tty_line("Parola (tekrar): ")?;
            if first.expose() != second.expose() {
                bail!("Girilen parolalar uyuşmuyor.");
            }
        }
        return Ok(first);
    }
    let stdin = io::stdin();
    let mut reader = stdin.lock();
    let mut stderr = io::stderr();
    resolve_passphrase_with(
        passphrase_env,
        passphrase_stdin,
        confirm_twice,
        |name| std::env::var(name).ok(),
        &mut reader,
        &mut stderr,
    )
}
fn resolve_passphrase_with<F, R, W>(
    passphrase_env: Option<&str>,
    passphrase_stdin: bool,
    confirm_twice: bool,
    env_lookup: F,
    reader: &mut R,
    prompt_out: &mut W,
) -> Result<Secret>
where
    F: FnOnce(&str) -> Option<String>,
    R: BufRead,
    W: Write,
{
    if let Some(var_name) = passphrase_env {
        if var_name.trim().is_empty() {
            bail!("Parola ortam değişkeni adı boş olamaz.");
        }
        let mut value = env_lookup(var_name).with_context(|| {
            format!("'{var_name}' ortam değişkeni tanımlı değil veya okunamadı.")
        })?;
        trim_trailing_newlines(&mut value);
        let secret = Secret::new(value);
        if secret.expose().is_empty() {
            bail!("'{var_name}' ortam değişkeni boş.");
        }
        return Ok(secret);
    }
    if passphrase_stdin {
        let secret = read_passphrase_line(reader)?;
        if secret.expose().is_empty() {
            bail!("Standart girdiden parola okunamadı.");
        }
        return Ok(secret);
    }
    write!(prompt_out, "Parola (en az 8 karakter): ")?;
    prompt_out.flush()?;
    let first = read_passphrase_line(reader)?;
    if first.expose().is_empty() {
        bail!("Parola boş olamaz.");
    }
    if confirm_twice {
        write!(prompt_out, "Parola (tekrar): ")?;
        prompt_out.flush()?;
        let second = read_passphrase_line(reader)?;
        if first.expose() != second.expose() {
            bail!("Girilen parolalar uyuşmuyor.");
        }
    }
    Ok(first)
}
fn read_passphrase_line<R: BufRead>(reader: &mut R) -> Result<Secret> {
    let mut line = String::new();
    reader.read_line(&mut line)?;
    trim_trailing_newlines(&mut line);
    Ok(Secret::new(line))
}
fn trim_trailing_newlines(value: &mut String) {
    while value.ends_with(['\r', '\n']) {
        value.pop();
    }
}
fn confirm(question: &str) -> Result<bool> {
    print!("{question} [e/H] ");
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    Ok(matches!(
        line.trim().to_lowercase().as_str(),
        "e" | "evet" | "y" | "yes"
    ))
}
fn print_json<T: serde::Serialize>(value: &T) -> Result<()> {
    output_json(value)
}
fn print_snapshot(s: &Snapshot, json: bool) -> Result<()> {
    if json {
        return output_json(s);
    }
    println!("all-in-one v{} ({})", s.version, s.platform);
    println!(
        "Antigravity: {} · {}",
        if s.app.running { "açık" } else { "kapalı" },
        s.app.version
    );
    println!("Canlı oturum: {}", s.live.email.as_deref().unwrap_or("yok"));
    println!("Veri dizini: {}", s.storage_root);
    if let Some(err) = &s.live.error {
        eprintln!("Keyring: {err}");
    }
    for warning in &s.warnings {
        eprintln!("Uyarı: {warning}");
    }
    print_accounts(s, false);
    Ok(())
}
fn output_json<T: serde::Serialize>(value: &T) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}
fn print_accounts(s: &Snapshot, groups: bool) {
    println!(
        "\n{:<22} {:<34} {:<18} {:>12}  Durum",
        "Profil", "E-posta", "Plan", "En düşük"
    );
    for a in &s.accounts {
        let p = &a.profile;
        let pct = a
            .quota
            .as_ref()
            .and_then(|q| q.worst_remaining)
            .map(|v| v * 100.0);
        let plan = a
            .quota
            .as_ref()
            .and_then(|q| q.plan_name.as_deref())
            .or(p.plan_name.as_deref())
            .unwrap_or("—");
        let flags = format!(
            "{}{}{}{}",
            if p.primary { "Ana " } else { "" },
            if a.active { "Aktif " } else { "" },
            if p.needs_login { "Giriş gerekli " } else { "" },
            if a.quota_stale { "Önbellek" } else { "" }
        );
        println!(
            "{:<22} {:<34} {:<18} {:>12}  {}",
            p.name,
            p.email,
            plan,
            aio_core::util::format_percent(pct),
            flags
        );
        if let Some(q) = &a.quota {
            if let Some(e) = &q.error {
                println!("  Hata: {e}");
            }
            if groups {
                for g in &q.groups {
                    println!(
                        "  {:<42} {:>12}  Yenilenme: {}",
                        g.name,
                        aio_core::util::format_percent(g.remaining_percent),
                        g.reset_at.as_deref().unwrap_or("bildirilmedi")
                    );
                }
            }
        }
    }
    if s.accounts.is_empty() {
        println!("Hesap yok. Antigravity’de giriş yaptıktan sonra `agm init` kullanın.");
    }
}
fn launch_ui(demo: bool) -> Result<()> {
    let path = std::env::var_os("AGM_DESKTOP_BINARY")
        .or_else(|| std::env::var_os("AIO_DESKTOP_BINARY"))
        .map(PathBuf::from)
        .unwrap_or(std::env::current_exe()?.with_file_name(if cfg!(windows) {
            "agm-desktop.exe"
        } else {
            "agm-desktop"
        }));
    if !path.is_file() {
        bail!(
            "Rune arayüzü bulunamadı. `cargo build --release --workspace` ile her iki uygulamayı derleyin veya AIO_DESKTOP_BINARY tanımlayın."
        );
    }
    let mut cmd = Command::new(path);
    if demo {
        cmd.arg("--demo");
    }
    cmd.spawn()
        .context("Rune masaüstü uygulaması başlatılamadı.")?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_legacy_switch_flags() {
        let c = Cli::try_parse_from(["aio", "use", "work", "--restart", "--force", "--no-launch"])
            .unwrap();
        assert!(matches!(c.command, Some(Commands::Use(_))));
    }
    #[test]
    fn watch_rejects_short_poll() {
        assert!(Cli::try_parse_from(["aio", "watch", "--interval", "0"]).is_err());
    }
    #[test]
    fn launch_flags_are_exclusive() {
        assert!(Cli::try_parse_from(["aio", "use", "work", "--launch", "--no-launch"]).is_err());
    }
    #[test]
    fn help_needs_no_keyring() {
        assert_eq!(
            Cli::try_parse_from(["aio", "--help"]).unwrap_err().kind(),
            clap::error::ErrorKind::DisplayHelp
        );
    }
    #[test]
    fn accounts_export_parses_stdin_and_json() {
        let cli = Cli::try_parse_from([
            "aio",
            "accounts",
            "export",
            "backup.aio",
            "--passphrase-stdin",
            "--json",
        ])
        .unwrap();
        match cli.command {
            Some(Commands::Accounts {
                command: AccountsCommand::Export(args),
            }) => {
                assert_eq!(args.path, PathBuf::from("backup.aio"));
                assert!(args.passphrase_stdin);
                assert!(args.passphrase_env.is_none());
                assert!(args.json);
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }
    #[test]
    fn accounts_import_parses_overwrite_and_env() {
        let cli = Cli::try_parse_from([
            "aio",
            "accounts",
            "import",
            "backup.aio",
            "--overwrite",
            "--passphrase-env",
            "AIO_PASS",
        ])
        .unwrap();
        match cli.command {
            Some(Commands::Accounts {
                command: AccountsCommand::Import(args),
            }) => {
                assert_eq!(args.path, PathBuf::from("backup.aio"));
                assert!(args.overwrite);
                assert!(!args.passphrase_stdin);
                assert_eq!(args.passphrase_env.as_deref(), Some("AIO_PASS"));
                assert!(!args.json);
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }
    #[test]
    fn accounts_transfer_passphrase_sources_are_exclusive() {
        assert!(
            Cli::try_parse_from([
                "aio",
                "accounts",
                "export",
                "backup.aio",
                "--passphrase-stdin",
                "--passphrase-env",
                "AIO_PASS",
            ])
            .is_err()
        );
        assert!(
            Cli::try_parse_from([
                "aio",
                "accounts",
                "import",
                "backup.aio",
                "--passphrase-stdin",
                "--passphrase-env",
                "AIO_PASS",
            ])
            .is_err()
        );
    }
    #[test]
    fn accounts_transfer_rejects_cleartext_passphrase_flag() {
        assert!(
            Cli::try_parse_from([
                "aio",
                "accounts",
                "export",
                "backup.aio",
                "--passphrase",
                "supersecret",
            ])
            .is_err()
        );
        assert!(
            Cli::try_parse_from([
                "aio",
                "accounts",
                "import",
                "backup.aio",
                "--passphrase",
                "supersecret",
            ])
            .is_err()
        );
    }
    #[test]
    fn passphrase_resolution_env_trims_newlines_and_rejects_empty() {
        let mut reader = io::Cursor::new(b"" as &[u8]);
        let mut prompt = Vec::new();
        let secret = resolve_passphrase_with(
            Some("AIO_PASS"),
            false,
            true,
            |_| Some("s3cret-pass\r\n".to_owned()),
            &mut reader,
            &mut prompt,
        )
        .unwrap();
        assert_eq!(secret.expose(), "s3cret-pass");
        assert!(prompt.is_empty());

        let err = resolve_passphrase_with(
            Some("AIO_PASS"),
            false,
            false,
            |_| Some("\r\n".to_owned()),
            &mut reader,
            &mut prompt,
        )
        .unwrap_err();
        assert!(err.to_string().contains("AIO_PASS"));
        assert!(!err.to_string().contains("s3cret-pass"));
    }
    #[test]
    fn passphrase_resolution_stdin_and_interactive_confirm() {
        let mut stdin = io::Cursor::new(b"my-pass-123\r\n" as &[u8]);
        let mut prompt = Vec::new();
        let secret =
            resolve_passphrase_with(None, true, true, |_| None, &mut stdin, &mut prompt).unwrap();
        assert_eq!(secret.expose(), "my-pass-123");
        assert!(prompt.is_empty());

        let mut matching = io::Cursor::new(b"export-pass\nexport-pass\n" as &[u8]);
        let mut prompt = Vec::new();
        let secret =
            resolve_passphrase_with(None, false, true, |_| None, &mut matching, &mut prompt)
                .unwrap();
        assert_eq!(secret.expose(), "export-pass");
        let prompt_text = String::from_utf8(prompt).unwrap();
        assert!(prompt_text.contains("Parola (en az 8 karakter): "));
        assert!(prompt_text.contains("Parola (tekrar): "));

        let mut mismatched = io::Cursor::new(b"export-pass\nother-pass\n" as &[u8]);
        let mut prompt = Vec::new();
        let err =
            resolve_passphrase_with(None, false, true, |_| None, &mut mismatched, &mut prompt)
                .unwrap_err();
        assert!(!err.to_string().contains("export-pass"));
        assert!(!err.to_string().contains("other-pass"));
    }
    #[test]
    fn update_parses_check_and_json_flags() {
        let cli = Cli::try_parse_from(["aio", "update", "--check", "--json"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Commands::Update {
                check: true,
                json: true
            })
        ));
    }
}
