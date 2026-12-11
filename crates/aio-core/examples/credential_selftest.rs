#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    use aio_core::{Backend, NativeBackend, platform::oauth::build_secret};
    use anyhow::{Context, ensure};

    let root = tempfile::tempdir()?;
    let backend = NativeBackend::discover(root.path().to_path_buf())?;
    let name = format!("_aio-selftest-{:032x}", rand::random::<u128>());
    ensure!(
        backend.read_vault(&name)?.is_none(),
        "Test adı zaten var; üzerine yazılmadı."
    );

    struct Cleanup<'a> {
        backend: &'a NativeBackend,
        name: &'a str,
        armed: bool,
    }
    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            if self.armed && self.backend.delete_vault(self.name).is_err() {
                eprintln!("Geçici test kaydı temizlenemedi: {}", self.name);
            }
        }
    }
    let mut cleanup = Cleanup {
        backend: &backend,
        name: &name,
        armed: true,
    };
    let sentinel = build_secret(
        "AIO_SELFTEST_NOT_A_REAL_ACCESS_TOKEN",
        "AIO_SELFTEST_NOT_A_REAL_REFRESH_TOKEN",
        300,
        "selftest@example.invalid",
    )?;
    backend
        .write_vault(&name, &sentinel)
        .context("Geçici WinCred test kaydı yazılamadı.")?;
    let read = backend
        .read_vault(&name)?
        .context("Geçici test kaydı geri okunamadı.")?;
    ensure!(
        read.expose() == sentinel.expose(),
        "WinCred test kaydı birebir dönmedi."
    );
    backend.delete_vault(&name)?;
    cleanup.armed = false;
    ensure!(
        backend.read_vault(&name)?.is_none(),
        "Geçici test kaydı silinmedi."
    );
    println!("WinCred native profil kasası: geçici kayıt yazıldı, birebir okundu ve silindi.");
    println!("Canlı gemini:antigravity kaydı ve gerçek hesap token'ları okunmadı/değiştirilmedi.");
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    println!("Bu native profil kasası smoke testi yalnız Windows içindir.");
}
