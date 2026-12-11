use anyhow::{Result, bail};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, NaiveDateTime, SecondsFormat, Utc};
use regex::Regex;
use serde::{Deserialize, Deserializer};
use std::sync::OnceLock;
use zeroize::Zeroizing;

pub fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, false)
}

pub fn parse_iso(value: &str) -> Option<DateTime<Utc>> {
    let text = value.trim();
    DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|date| date.with_timezone(&Utc))
        .or_else(|| {
            ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f"]
                .iter()
                .find_map(|format| NaiveDateTime::parse_from_str(text, format).ok())
                .map(|date| date.and_utc())
        })
}

/// Profil adları taşınabilir dosya adlarıdır; yol veya Windows aygıt adı olamaz.
pub fn safe_name(value: &str) -> Result<String> {
    let value = value.trim();
    if value.is_empty() {
        bail!("Profil adı boş olamaz.");
    }
    if value.len() > 64 {
        bail!("Profil adı çok uzun (en fazla 64 karakter).");
    }
    if value == "." || value == ".." || value.ends_with('.') {
        bail!("Profil adı nokta ile bitemez; '.' ve '..' kullanılamaz.");
    }
    if !value
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
    {
        bail!("Profil adı yalnızca ASCII harf, rakam, '.', '_' ve '-' içerebilir.");
    }
    let stem = value
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|suffix| {
                suffix.len() == 1 && matches!(suffix.as_bytes()[0], b'1'..=b'9')
            })
        });
    if device {
        bail!("Profil adı işletim sisteminin ayrılmış aygıt adı olamaz.");
    }
    Ok(value.to_owned())
}

/// Girdi yüzde cinsindedir (0..100); kısmi kota 0/100'e yuvarlanamaz.
pub fn format_percent(value: Option<f64>) -> String {
    let Some(value) = value.filter(|value| value.is_finite()) else {
        return "—".into();
    };
    let value = value.clamp(0.0, 100.0);
    if value == 0.0 {
        return "0%".into();
    }
    if value == 100.0 {
        return "100%".into();
    }
    let precise = format!("{value:.4}");
    if precise == "100.0000" {
        return ">99.9999%".into();
    }
    if precise == "0.0000" {
        return "<0.0001%".into();
    }
    format!("{}%", precise.trim_end_matches('0').trim_end_matches('.'))
}

pub fn human_duration(seconds: Option<i64>) -> String {
    let Some(seconds) = seconds else {
        return "—".into();
    };
    let seconds = seconds.max(0);
    if seconds < 60 {
        return format!("{seconds} sn");
    }
    let minutes = seconds / 60;
    if minutes < 60 {
        return format!("{minutes} dk");
    }
    let hours = minutes / 60;
    if hours < 48 {
        return if minutes % 60 == 0 {
            format!("{hours} sa")
        } else {
            format!("{hours} sa {} dk", minutes % 60)
        };
    }
    if hours % 24 == 0 {
        format!("{} gün", hours / 24)
    } else {
        format!("{} gün {} sa", hours / 24, hours % 24)
    }
}

/// Kesmeden önce maskeler; çıktı sınırındaki sırın bir parçası görünür kalamaz.
pub fn redact(text: &str) -> String {
    static PATTERNS: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    let patterns = PATTERNS.get_or_init(|| {
        [
            (r#"(?i)((?:access_token|refresh_token|id_token|client_secret|csrf_token|authorization|api_key)[\"']?\s*[:=]\s*[\"']?)[^\s\"'&,}]+"#, "$1<redacted>"),
            (r"(?i)(bearer\s+)[A-Za-z0-9_./+~=-]+", "$1<redacted>"),
            (r"ya29\.[A-Za-z0-9_./-]+", "ya29.<redacted>"),
            (r"1//[A-Za-z0-9_./-]+", "1//<redacted>"),
            (r"GOCSPX-[A-Za-z0-9_-]+", "GOCSPX-<redacted>"),
            (r"eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+", "<jwt-redacted>"),
        ]
        .into_iter()
        .map(|(pattern, replacement)| (Regex::new(pattern).expect("constant redaction regex"), replacement))
        .collect()
    });
    let mut clean = text.to_owned();
    for (pattern, replacement) in patterns {
        clean = pattern.replace_all(&clean, *replacement).into_owned();
    }
    if clean.chars().count() > 400 {
        clean = clean.chars().take(399).collect();
        clean.push('…');
    }
    clean
}

fn sensitive<'de, D>(deserializer: D) -> std::result::Result<Option<Zeroizing<String>>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(|value| value.map(Zeroizing::new))
}

// Ham OAuth alanları çıktıya giremez; Debug ve Serialize uygulanmaz.
#[derive(Default, Deserialize)]
#[serde(default)]
struct TokenFields {
    #[serde(deserialize_with = "sensitive")]
    access_token: Option<Zeroizing<String>>,
    #[serde(deserialize_with = "sensitive")]
    refresh_token: Option<Zeroizing<String>>,
    #[serde(deserialize_with = "sensitive")]
    id_token: Option<Zeroizing<String>>,
    expiry: Option<String>,
    expiry_date: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct TokenDocument {
    token: Option<TokenFields>,
    #[serde(flatten)]
    direct: TokenFields,
    id_token_email: Option<String>,
    name: Option<String>,
    auth_method: Option<String>,
}

/// Yalnız sır içermeyen yerel metadata. Çözümleme Google'a bağlanamaz veya JWT'den uygunluk çıkaramaz.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct TokenInfo {
    pub email: Option<String>,
    pub expiry: Option<String>,
    pub account_name: Option<String>,
    pub has_refresh_token: bool,
    pub auth_method: Option<String>,
}

impl TokenInfo {
    pub fn decode(raw: &str) -> Result<Self> {
        let document: TokenDocument = serde_json::from_str(raw.trim_end_matches(['\r', '\n']))
            .map_err(|_| anyhow::anyhow!("Keyring kaydı desteklenen OAuth JSON biçiminde değil; Antigravity'de yeniden giriş yapın."))?;
        let token = document.token.as_ref().unwrap_or(&document.direct);
        if token
            .access_token
            .as_ref()
            .is_none_or(|value| value.trim().is_empty())
        {
            bail!("Keyring kaydında access_token bulunamadı; Antigravity'de yeniden giriş yapın.");
        }
        let mut email = document
            .id_token_email
            .filter(|value| !value.trim().is_empty());
        if email.is_none()
            && let Some(jwt) = token.id_token.as_ref()
        {
            let segments: Vec<_> = jwt.split('.').collect();
            if segments.len() == 3 {
                let decoded = URL_SAFE_NO_PAD.decode(segments[1].trim_end_matches('='));
                if let Ok(bytes) = decoded {
                    // Yalnız görüntüleme kimliğidir; imza veya uygunluk doğrulaması değildir.
                    #[derive(Deserialize)]
                    struct Claims {
                        email: Option<String>,
                    }
                    let bytes = Zeroizing::new(bytes);
                    if let Ok(claims) = serde_json::from_slice::<Claims>(&bytes) {
                        email = claims.email.filter(|value| !value.trim().is_empty());
                    }
                }
            }
        }
        let expiry = token.expiry.as_deref().and_then(parse_iso).or_else(|| {
            let milliseconds = match token.expiry_date.as_ref()? {
                serde_json::Value::Number(value) => value.as_f64(),
                serde_json::Value::String(value) => value.parse::<f64>().ok(),
                _ => None,
            }?;
            if !milliseconds.is_finite()
                || milliseconds < i64::MIN as f64
                || milliseconds >= i64::MAX as f64
            {
                return None;
            }
            DateTime::<Utc>::from_timestamp_millis(milliseconds as i64)
        });
        Ok(Self {
            email: email.map(|value| value.trim().to_owned()),
            expiry: expiry.map(|value| value.to_rfc3339()),
            account_name: document.name,
            has_refresh_token: token
                .refresh_token
                .as_ref()
                .is_some_and(|value| !value.is_empty()),
            auth_method: document.auth_method,
        })
    }

    pub fn expired(&self) -> Option<bool> {
        self.expiry
            .as_deref()
            .and_then(parse_iso)
            .map(|expiry| expiry <= Utc::now() + chrono::Duration::seconds(30))
    }
}

pub fn same_email(left: &str, right: &str) -> bool {
    left.trim().eq_ignore_ascii_case(right.trim())
}
