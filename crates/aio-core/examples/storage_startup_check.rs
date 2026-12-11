use aio_core::{NativeBackend, Service, Storage};
use anyhow::Result;
use std::sync::Arc;

fn main() -> Result<()> {
    let storage = match std::env::args_os().nth(1) {
        Some(path) => Storage::new(path.into())?,
        None => Storage::discover()?,
    };
    let backend = NativeBackend::discover(storage.root().to_path_buf())?;
    let _service = Service::new(storage.clone(), Arc::new(backend))?;
    println!("AIO veri deposu ve native Service başlangıcı: OK");
    println!("Veri kökü: {}", storage.root().display());
    println!(
        "Bootstrap, giriş, gerçek hesap/token okuması veya uygulama başlatma/durdurma yapılmadı."
    );
    Ok(())
}
