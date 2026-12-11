use aio_core::platform::oauth::OAuthFlow;
use anyhow::{Context, Result, ensure};
use reqwest::{blocking::Client, redirect::Policy};
use std::{io::Read, time::Duration};
use url::Url;

fn main() -> Result<()> {
    let root = tempfile::tempdir()?;
    let flow = OAuthFlow::bind(root.path(), Duration::from_secs(60))?;
    ensure!(
        !root.path().join("oauth-client.local.json").exists(),
        "Test özel ayar kullanmamalı."
    );
    let http = Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(25))
        .build()?;
    let response = http
        .get(flow.authorization_url())
        .send()
        .map_err(|_| anyhow::anyhow!("Google yetkilendirme başlangıcına ulaşılamadı."))?;
    let status = response.status();
    if status.is_redirection() {
        let location = response
            .headers()
            .get(reqwest::header::LOCATION)
            .context("Google yönlendirme başlığı eksik.")?
            .to_str()?;
        let location = Url::parse(location)?;
        ensure!(
            location.scheme() == "https" && location.host_str() == Some("accounts.google.com"),
            "Google dışında bir başlangıç yönlendirmesi alındı."
        );
        ensure!(
            location.path().contains("signin")
                && !location.path().contains("error")
                && !location.query_pairs().any(|(key, _)| matches!(
                    key.to_ascii_lowercase().as_str(),
                    "autherror" | "error" | "error_code"
                )),
            "Google giriş başlangıcı hesap seçimi yerine OAuth hata sayfasına yönlendirdi."
        );
        println!(
            "Google yetkilendirme başlangıcı: HTTP {}, hesap seçimi yolu {} doğrulandı.",
            status.as_u16(),
            location.path()
        );
    } else {
        ensure!(
            status.is_success(),
            "Google yetkilendirme başlangıcı HTTP {} döndürdü.",
            status.as_u16()
        );
        let mut body = String::new();
        response.take(2 * 1024 * 1024).read_to_string(&mut body)?;
        for error in [
            "invalid_client",
            "invalid_scope",
            "redirect_uri_mismatch",
            "unauthorized_client",
            "deleted_client",
        ] {
            ensure!(
                !body.contains(error),
                "Google yetkilendirme başlangıcı istemciyi reddetti: {error}"
            );
        }
        ensure!(
            body.contains("accounts.google.com")
                && (body.contains("Sign in") || body.contains("signin")),
            "Google hesap seçimi sayfası doğrulanamadı."
        );
        println!(
            "Google yetkilendirme başlangıcı: HTTP {}, hesap seçimi sayfası doğrulandı.",
            status.as_u16()
        );
    }
    println!("Özel istemci dosyası, kullanıcı hesabı, keyring veya tarayıcı profili kullanılmadı.");
    Ok(())
}
