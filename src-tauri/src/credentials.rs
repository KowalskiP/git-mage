#[cfg(target_os = "linux")]
use keyring::credential::CredentialApi;
#[cfg(target_os = "linux")]
use std::sync::Mutex;

#[cfg(target_os = "linux")]
static CREDENTIAL_ACCESS: Mutex<()> = Mutex::new(());

pub struct Entry {
    inner: keyring::Entry,
    #[cfg(target_os = "linux")]
    legacy: Option<keyring::keyutils::KeyutilsCredential>,
}

impl Entry {
    pub fn new(service: &str, user: &str) -> keyring::Result<Self> {
        #[cfg(target_os = "linux")]
        {
            let persistent =
                keyring::secret_service::SsCredential::new_with_target(None, service, user)?;
            let legacy =
                keyring::keyutils::KeyutilsCredential::new_with_target(None, service, user).ok();
            Ok(Self {
                inner: keyring::Entry::new_with_credential(Box::new(persistent)),
                legacy,
            })
        }
        #[cfg(not(target_os = "linux"))]
        Ok(Self {
            inner: keyring::Entry::new(service, user)?,
        })
    }

    pub fn get_password(&self) -> keyring::Result<String> {
        #[cfg(target_os = "linux")]
        let _access = CREDENTIAL_ACCESS.lock().unwrap();
        let result = self.inner.get_password();
        #[cfg(target_os = "linux")]
        if let (Err(error), Some(legacy)) = (&result, &self.legacy) {
            if matches!(
                error,
                keyring::Error::NoEntry
                    | keyring::Error::PlatformFailure(_)
                    | keyring::Error::NoStorageAccess(_)
            ) {
                if let Ok(password) = legacy.get_password() {
                    if matches!(error, keyring::Error::NoEntry)
                        && self.inner.set_password(&password).is_ok()
                    {
                        let _ = legacy.delete_credential();
                    }
                    return Ok(password);
                }
            }
        }
        result
    }

    pub fn set_password(&self, password: &str) -> keyring::Result<()> {
        #[cfg(target_os = "linux")]
        let _access = CREDENTIAL_ACCESS.lock().unwrap();
        self.inner.set_password(password)?;
        #[cfg(target_os = "linux")]
        if let Some(legacy) = &self.legacy {
            let _ = legacy.delete_credential();
        }
        Ok(())
    }

    pub fn delete_credential(&self) -> keyring::Result<()> {
        #[cfg(target_os = "linux")]
        let _access = CREDENTIAL_ACCESS.lock().unwrap();
        let result = self.inner.delete_credential();
        #[cfg(target_os = "linux")]
        if matches!(&result, Ok(()) | Err(keyring::Error::NoEntry)) {
            if let Some(legacy) = &self.legacy {
                match legacy.delete_credential() {
                    Ok(()) => return Ok(()),
                    Err(keyring::Error::NoEntry) => {}
                    Err(error) => return Err(error),
                }
            }
        }
        result
    }
}
