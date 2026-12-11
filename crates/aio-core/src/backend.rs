use crate::{
    cancellation::Cancellation,
    models::{AppInfo, AuthStatus, Check, StopResult, UserQuota},
};
use anyhow::{Result, bail};
use zeroize::Zeroizing;

#[derive(Clone)]
pub struct Secret(Zeroizing<String>);
impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(Zeroizing::new(value.into()))
    }
    pub fn expose(&self) -> &str {
        &self.0
    }
}
impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret([REDACTED])")
    }
}

pub trait Backend: Send + Sync {
    fn read_live(&self) -> Result<Option<Secret>>;
    fn write_live(&self, secret: Option<&Secret>) -> Result<()>;
    fn read_vault(&self, name: &str) -> Result<Option<Secret>>;
    fn write_vault(&self, name: &str, secret: &Secret) -> Result<()>;
    fn delete_vault(&self, name: &str) -> Result<()>;
    fn app_info(&self) -> Result<AppInfo>;
    fn stop_app(&self, force: bool) -> Result<StopResult>;
    fn start_app(&self) -> Result<()>;
    fn app_storage(&self) -> Result<Option<Vec<u8>>> {
        Ok(None)
    }
    fn update_last_login(&self, _email: &str) -> Result<()> {
        Ok(())
    }
    fn restore_app_storage(&self, _bytes: Option<&[u8]>) -> Result<()> {
        Ok(())
    }
    fn probe_quota(&self) -> Result<UserQuota>;
    fn supports_direct_quota(&self) -> bool {
        false
    }
    fn probe_quota_for_secret(
        &self,
        _secret: &Secret,
    ) -> Result<Option<(UserQuota, Option<Secret>)>> {
        Ok(None)
    }
    fn prepare_switch(&self) -> Result<UserQuota> {
        self.probe_quota()
    }
    fn auth_status(&self) -> Result<Option<AuthStatus>> {
        Ok(None)
    }
    fn login(&self, _publish_url: &mut dyn FnMut(&str)) -> Result<Secret> {
        bail!("OAuth bu backend tarafından desteklenmiyor.")
    }
    fn login_cancellable(
        &self,
        publish_url: &mut dyn FnMut(&str),
        cancellation: &Cancellation,
    ) -> Result<Secret> {
        cancellation.check()?;
        self.login(publish_url)
    }
    fn notify(&self, _title: &str, _body: &str) -> Result<()> {
        Ok(())
    }
    fn diagnostics(&self) -> Vec<Check> {
        vec![]
    }
}
