//! Keeps secrets in the operating system's credential store instead of in
//! config.json. On Windows that is Credential Manager. Other systems have no
//! store here yet, and their tokens stay in config.json as before.

/// A store of secrets by name.
pub(crate) trait Vault: Send + Sync {
    /// `Ok(None)` when no secret has this name.
    fn read(&self, name: &str) -> Result<Option<String>, String>;
    fn write(&self, name: &str, secret: &str) -> Result<(), String>;
    /// Removing a name that is not stored succeeds.
    fn delete(&self, name: &str) -> Result<(), String>;
}

/// The system's credential store, if this app has one for it.
pub(crate) fn system() -> Option<std::sync::Arc<dyn Vault>> {
    #[cfg(windows)]
    {
        Some(std::sync::Arc::new(windows::CredentialManager))
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Where the system keeps the secrets, for messages.
pub(crate) const SYSTEM_NAME: &str = "Windows Credential Manager";

#[cfg(windows)]
mod windows {
    use ::windows::Win32::Foundation::ERROR_NOT_FOUND;
    use ::windows::Win32::Security::Credentials::{
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
        CredReadW, CredWriteW,
    };
    use ::windows::core::{HRESULT, HSTRING, PWSTR};

    /// Generic credentials of the signed-in Windows user. They stay on this
    /// computer and are not copied to other devices.
    pub(super) struct CredentialManager;

    fn not_found(error: &::windows::core::Error) -> bool {
        error.code() == HRESULT::from_win32(ERROR_NOT_FOUND.0)
    }

    impl super::Vault for CredentialManager {
        fn read(&self, name: &str) -> Result<Option<String>, String> {
            let target = HSTRING::from(name);
            let mut credential: *mut CREDENTIALW = std::ptr::null_mut();
            // SAFETY: CredReadW fills `credential` on success, and it is freed below.
            match unsafe { CredReadW(&target, CRED_TYPE_GENERIC, None, &mut credential) } {
                Ok(()) => {}
                Err(error) if not_found(&error) => return Ok(None),
                Err(error) => return Err(error.message()),
            }
            // SAFETY: on success `credential` points at a valid CREDENTIALW whose
            // blob has CredentialBlobSize bytes.
            let bytes = unsafe {
                let found = &*credential;
                let bytes = if found.CredentialBlob.is_null() {
                    Vec::new()
                } else {
                    std::slice::from_raw_parts(
                        found.CredentialBlob,
                        found.CredentialBlobSize as usize,
                    )
                    .to_vec()
                };
                CredFree(credential as *const _);
                bytes
            };
            String::from_utf8(bytes)
                .map(Some)
                .map_err(|_| format!("{name} is not text"))
        }

        fn write(&self, name: &str, secret: &str) -> Result<(), String> {
            let mut target: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
            let mut user: Vec<u16> = "auth_token".encode_utf16().chain(Some(0)).collect();
            let mut blob = secret.as_bytes().to_vec();
            let credential = CREDENTIALW {
                Type: CRED_TYPE_GENERIC,
                TargetName: PWSTR(target.as_mut_ptr()),
                UserName: PWSTR(user.as_mut_ptr()),
                CredentialBlobSize: blob.len() as u32,
                CredentialBlob: blob.as_mut_ptr(),
                Persist: CRED_PERSIST_LOCAL_MACHINE,
                ..Default::default()
            };
            // SAFETY: every pointer in `credential` stays valid for this call.
            unsafe { CredWriteW(&credential, 0) }.map_err(|error| error.message())
        }

        fn delete(&self, name: &str) -> Result<(), String> {
            let target = HSTRING::from(name);
            // SAFETY: `target` is a valid wide string for this call.
            match unsafe { CredDeleteW(&target, CRED_TYPE_GENERIC, None) } {
                Ok(()) => Ok(()),
                Err(error) if not_found(&error) => Ok(()),
                Err(error) => Err(error.message()),
            }
        }
    }
}

/// A vault in memory, for tests. `fail` makes every call fail.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct Memory {
    pub secrets: std::sync::Mutex<std::collections::BTreeMap<String, String>>,
    pub fail: std::sync::atomic::AtomicBool,
}

#[cfg(test)]
impl Memory {
    fn check(&self) -> Result<(), String> {
        if self.fail.load(std::sync::atomic::Ordering::Relaxed) {
            Err("vault unavailable".into())
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
impl Vault for Memory {
    fn read(&self, name: &str) -> Result<Option<String>, String> {
        self.check()?;
        Ok(self.secrets.lock().unwrap().get(name).cloned())
    }
    fn write(&self, name: &str, secret: &str) -> Result<(), String> {
        self.check()?;
        self.secrets
            .lock()
            .unwrap()
            .insert(name.into(), secret.into());
        Ok(())
    }
    fn delete(&self, name: &str) -> Result<(), String> {
        self.check()?;
        self.secrets.lock().unwrap().remove(name);
        Ok(())
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    #[test]
    fn credential_manager_round_trip() {
        let vault = system().unwrap();
        let name = format!(
            "TwitterXMediaBatchDownloader-test/{}/{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        assert_eq!(vault.read(&name).unwrap(), None);
        vault.write(&name, "secret-ü").unwrap();
        assert_eq!(vault.read(&name).unwrap().as_deref(), Some("secret-ü"));
        vault.write(&name, "second").unwrap();
        assert_eq!(vault.read(&name).unwrap().as_deref(), Some("second"));
        vault.delete(&name).unwrap();
        assert_eq!(vault.read(&name).unwrap(), None);
        vault.delete(&name).unwrap();
    }
}
