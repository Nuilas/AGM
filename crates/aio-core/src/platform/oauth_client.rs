use super::{credentials::SensitiveJson, permissions::check_private_file};
use crate::Secret;
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::{fs::File, io::Read, path::Path};
use zeroize::Zeroizing;

const DESKTOP_CLIENT_ID: &str =
    "1071006060591-tmhssin2h21lcre235vtolojh4g403ep.apps.googleusercontent.com";
const DESKTOP_CLIENT_SECRET: &str = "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";
const UNIFIED_CLIENT_ID: &str =
    "884354919052-36trc1jjb3tguiac32ov6cod268c5blh.apps.googleusercontent.com";
const UNIFIED_CLIENT_SECRET: &str = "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";

pub(super) struct OAuthClient {
    pub id: String,
    pub secret: Secret,
    builtin: bool,
}

impl OAuthClient {
    pub(super) fn builtin() -> Self {
        Self {
            id: DESKTOP_CLIENT_ID.into(),
            secret: Secret::new(DESKTOP_CLIENT_SECRET),
            builtin: true,
        }
    }

    pub(super) fn builtin_unified() -> Self {
        Self {
            id: UNIFIED_CLIENT_ID.into(),
            secret: Secret::new(UNIFIED_CLIENT_SECRET),
            builtin: true,
        }
    }

    pub(super) fn for_secret(root: &Path, secret: &Secret) -> Result<Self> {
        let client = Self::read(root)?;
        if client.builtin && super::credentials::is_unified_secret(secret) {
            return Ok(Self::builtin_unified());
        }
        Ok(client)
    }

    pub fn read(root: &Path) -> Result<Self> {
        let path = root.join("oauth-client.local.json");
        match std::fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::builtin());
            }
            Err(_) => bail!("Özel OAuth istemci ayarının izinleri okunamadı."),
            Ok(_) => (),
        }
        // Açıkça tanımlanan özel ayar bozuksa sessizce başka istemciye geçilemez.
        check_private_file(&path).context("Özel OAuth istemci dosyasının güvenli izinleri yok.")?;
        let mut file = File::open(&path).context("Özel OAuth istemci dosyası açılamadı.")?;
        let mut raw = Zeroizing::new(Vec::new());
        Read::by_ref(&mut file).take(16385).read_to_end(&mut raw)?;
        if raw.len() > 16384 {
            bail!("Özel OAuth istemci dosyası boyut sınırını aştı.");
        }
        check_private_file(&path)?;
        let mut value = SensitiveJson(
            serde_json::from_slice(&raw)
                .map_err(|_| anyhow::anyhow!("Özel OAuth istemci dosyası geçerli JSON değil."))?,
        );
        let object = if value.get("installed").is_some() {
            value
                .get_mut("installed")
                .context("Özel OAuth istemci nesnesi eksik.")?
        } else {
            &mut *value
        };
        let id = take_string(object, "client_id")?;
        let secret = take_string(object, "client_secret")?;
        if id.trim().is_empty()
            || id.len() > 512
            || id.chars().any(char::is_control)
            || secret.trim().is_empty()
            || secret.len() > 4096
            || secret.chars().any(char::is_control)
        {
            bail!("Özel OAuth client_id/client_secret alanları boş veya geçersiz.");
        }
        Ok(Self {
            id: id.trim().into(),
            secret: Secret::new(secret.trim()),
            builtin: false,
        })
    }

    pub fn description(root: &Path) -> Result<&'static str> {
        Ok(if Self::read(root)?.builtin {
            "Yerleşik Antigravity masaüstü istemcisi hazır; ek kurulum gerekmiyor."
        } else {
            "Kullanıcıya özel OAuth istemci ayarı geçerli."
        })
    }
}

fn take_string(value: &mut Value, key: &str) -> Result<Zeroizing<String>> {
    match value.get_mut(key).map(Value::take) {
        Some(Value::String(text)) => Ok(Zeroizing::new(text)),
        _ => bail!("Özel OAuth istemci ayarının gerekli metin alanı eksik."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_install_works_without_user_configuration() {
        let root = tempfile::tempdir().unwrap();
        let client = OAuthClient::read(root.path()).unwrap();
        assert!(client.builtin);
        assert!(client.id.ends_with(".apps.googleusercontent.com"));
        assert!(!client.secret.expose().is_empty());
        assert!(!root.path().join("oauth-client.local.json").exists());
        assert!(
            OAuthClient::description(root.path())
                .unwrap()
                .contains("ek kurulum gerekmiyor")
        );
    }

    #[test]
    fn explicit_invalid_override_never_falls_back_or_leaks_values() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("oauth-client.local.json");
        std::fs::write(
            &path,
            br#"{"client_id":" ","client_secret":"TEST_ONLY_SECRET"}"#,
        )
        .unwrap();
        super::super::secure_path(&path, false).unwrap();
        let error = OAuthClient::read(root.path()).err().unwrap();
        assert!(!error.to_string().contains("TEST_ONLY_SECRET"));
    }

    #[test]
    fn standard_desktop_download_format_is_accepted_as_optional_override() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("oauth-client.local.json");
        std::fs::write(
            &path,
            br#"{"installed":{"client_id":"fixture-client","client_secret":"fixture-secret"}}"#,
        )
        .unwrap();
        super::super::secure_path(&path, false).unwrap();
        let client = OAuthClient::read(root.path()).unwrap();
        assert!(!client.builtin);
        assert_eq!(client.id, "fixture-client");
    }
}
