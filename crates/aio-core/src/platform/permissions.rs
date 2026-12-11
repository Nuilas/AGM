use anyhow::{Context, Result, ensure};
use std::{fs, path::Path};

/// Başka kullanıcıya ait nesnelerin ve bağlantıların izinleri değiştirilemez.
pub fn secure_path(path: &Path, is_dir: bool) -> Result<()> {
    let metadata = fs::symlink_metadata(path)
        .with_context(|| format!("İzinleri korunacak yol bulunamadı: {}", path.display()))?;
    ensure!(
        !metadata.file_type().is_symlink(),
        "Güvenli dosya yolu sembolik bağlantı olamaz: {}",
        path.display()
    );
    ensure!(
        if is_dir {
            metadata.is_dir()
        } else {
            metadata.is_file()
        },
        "Dosya yolu türü beklenenden farklı: {}",
        path.display()
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        // SAFETY: geteuid ön koşul gerektirmez.
        ensure!(
            metadata.uid() == unsafe { libc::geteuid() },
            "Dosya geçerli kullanıcıya ait değil: {}",
            path.display()
        );
        fs::set_permissions(
            path,
            fs::Permissions::from_mode(if is_dir { 0o700 } else { 0o600 }),
        )
        .with_context(|| {
            format!(
                "Kullanıcıya özel dosya izinleri ayarlanamadı: {}",
                path.display()
            )
        })?;
    }
    #[cfg(target_os = "windows")]
    windows::secure(path, is_dir).with_context(|| {
        format!(
            "Windows özel dosya izinleri uygulanamadı: {}",
            path.display()
        )
    })?;
    #[cfg(not(any(unix, target_os = "windows")))]
    anyhow::bail!("Bu platformda güvenli dosya izinleri desteklenmiyor.");
    Ok(())
}

/// OAuth dosyası önceden özel olmalıdır; açığa çıkmış sırın izinleri sessizce düzeltilmez.
pub(crate) fn check_private_file(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path).context("oauth-client.local.json okunamadı.")?;
    ensure!(
        metadata.is_file() && !metadata.file_type().is_symlink(),
        "OAuth yapılandırması normal dosya olmalı; bağlantılar kabul edilmez."
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid ön koşul gerektirmez.
        ensure!(
            metadata.uid() == unsafe { libc::geteuid() },
            "OAuth yapılandırması geçerli kullanıcıya ait değil."
        );
        ensure!(
            metadata.mode() & 0o077 == 0,
            "oauth-client.local.json izinleri 0600 olmalı."
        );
    }
    #[cfg(target_os = "windows")]
    windows::check(path)
        .with_context(|| format!("OAuth dosya güvenliği doğrulanamadı: {}", path.display()))?;
    #[cfg(not(any(unix, target_os = "windows")))]
    anyhow::bail!("OAuth dosya izinleri bu platformda doğrulanamıyor.");
    Ok(())
}

#[cfg(target_os = "windows")]
#[path = "permissions_windows.rs"]
mod windows;
