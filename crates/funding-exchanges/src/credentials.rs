use crate::{Environment, Error, Route, Venue};
use zeroize::Zeroizing;

// HMAC credentials are printable ASCII and fit well below Windows' 2560-byte blob limit.
const MAX_FIELD_BYTES: usize = 256;

pub struct Credentials {
    pub(super) api_key: Zeroizing<String>,
    pub(super) api_secret: Zeroizing<String>,
    pub(super) passphrase: Option<Zeroizing<String>>,
}

impl Credentials {
    pub fn new(api_key: String, api_secret: String, passphrase: Option<String>) -> Self {
        Self {
            api_key: Zeroizing::new(api_key),
            api_secret: Zeroizing::new(api_secret),
            passphrase: passphrase.map(Zeroizing::new),
        }
    }

    pub fn validate_for(&self, route: Route) -> Result<(), Error> {
        let valid = |field: &str| {
            (1..=MAX_FIELD_BYTES).contains(&field.len())
                && field.bytes().all(|byte| byte.is_ascii_graphic())
        };
        let passphrase_valid = match (route.venue, self.passphrase.as_deref()) {
            (Venue::Bybit, None) => true,
            (Venue::Okx, Some(passphrase)) => valid(passphrase),
            _ => false,
        };
        if valid(&self.api_key) && valid(&self.api_secret) && passphrase_valid {
            Ok(())
        } else {
            Err(Error::InvalidCredentials)
        }
    }

    #[cfg(windows)]
    fn encode(&self) -> Zeroizing<Vec<u8>> {
        let mut secret = Zeroizing::new(Vec::with_capacity(MAX_FIELD_BYTES * 3 + 2));
        secret.extend_from_slice(self.api_key.as_bytes());
        secret.push(b'\n');
        secret.extend_from_slice(self.api_secret.as_bytes());
        if let Some(passphrase) = &self.passphrase {
            secret.push(b'\n');
            secret.extend_from_slice(passphrase.as_bytes());
        }
        secret
    }

    #[cfg(windows)]
    fn decode(route: Route, secret: &[u8]) -> Result<Self, Error> {
        let secret = std::str::from_utf8(secret).map_err(|_| Error::InvalidCredentials)?;
        let mut fields = secret.split('\n');
        let api_key = fields.next().ok_or(Error::InvalidCredentials)?;
        let api_secret = fields.next().ok_or(Error::InvalidCredentials)?;
        let passphrase = fields.next();
        if fields.next().is_some() {
            return Err(Error::InvalidCredentials);
        }
        let credentials = Self::new(
            api_key.to_owned(),
            api_secret.to_owned(),
            passphrase.map(str::to_owned),
        );
        credentials.validate_for(route)?;
        Ok(credentials)
    }
}

fn target(route: Route, reference: &str) -> Result<String, Error> {
    if reference.len() != 32
        || !reference
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(Error::CredentialUnavailable);
    }
    let venue = match route.venue {
        Venue::Bybit => "bybit",
        Venue::Okx => "okx",
    };
    let environment = match route.environment {
        Environment::Demo => "demo",
        Environment::Testnet => "testnet",
    };
    Ok(format!(
        "FundingTerminal/Exchange/{venue}/{environment}/{reference}"
    ))
}

#[cfg(windows)]
fn entry(route: Route, reference: &str) -> Result<keyring::Entry, Error> {
    keyring::Entry::new_with_target(&target(route, reference)?, "FundingTerminal", "Exchange")
        .map_err(|_| Error::CredentialUnavailable)
}

pub fn credentials_present(route: Route, reference: &str) -> Result<bool, Error> {
    #[cfg(windows)]
    match entry(route, reference)?.get_attributes() {
        Ok(_) => Ok(true),
        Err(keyring::Error::NoEntry) => Ok(false),
        Err(_) => Err(Error::CredentialUnavailable),
    }
    #[cfg(not(windows))]
    {
        target(route, reference)?;
        Err(Error::CredentialUnavailable)
    }
}

pub fn save_credentials(
    route: Route,
    reference: &str,
    credentials: Credentials,
) -> Result<(), Error> {
    credentials.validate_for(route)?;
    #[cfg(windows)]
    {
        let entry = entry(route, reference)?;
        let expected = credentials.encode();
        entry
            .set_secret(&expected)
            .map_err(|_| Error::CredentialUnavailable)?;
        confirm_written_secret(&expected, entry.get_secret())
    }
    #[cfg(not(windows))]
    {
        target(route, reference)?;
        Err(Error::CredentialUnavailable)
    }
}

#[cfg(windows)]
fn confirm_written_secret(expected: &[u8], secret: keyring::Result<Vec<u8>>) -> Result<(), Error> {
    let saved = Zeroizing::new(secret.map_err(|_| Error::CredentialVerificationFailed)?);
    if saved.as_slice() == expected {
        Ok(())
    } else {
        Err(Error::CredentialVerificationFailed)
    }
}

/// Read and validate this profile's credentials locally without making a request to the exchange.
pub fn verify_credentials(route: Route, reference: &str) -> Result<(), Error> {
    read_credentials(route, reference).map(drop)
}

pub(super) fn read_credentials(route: Route, reference: &str) -> Result<Credentials, Error> {
    #[cfg(windows)]
    {
        let secret =
            Zeroizing::new(
                entry(route, reference)?
                    .get_secret()
                    .map_err(|error| match error {
                        keyring::Error::NoEntry => Error::CredentialMissing,
                        _ => Error::CredentialUnavailable,
                    })?,
            );
        Credentials::decode(route, &secret)
    }
    #[cfg(not(windows))]
    {
        target(route, reference)?;
        Err(Error::CredentialUnavailable)
    }
}

pub fn delete_credentials(route: Route, reference: &str) -> Result<(), Error> {
    #[cfg(windows)]
    match entry(route, reference)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(_) => Err(Error::CredentialUnavailable),
    }
    #[cfg(not(windows))]
    {
        target(route, reference)?;
        Err(Error::CredentialUnavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_are_opaque_and_namespaced_by_venue_and_environment() {
        let reference = "0123456789abcdef0123456789abcdef";
        let demo = Route::new(Venue::Bybit, Environment::Demo).unwrap();
        let testnet = Route::new(Venue::Bybit, Environment::Testnet).unwrap();
        let okx = Route::new(Venue::Okx, Environment::Demo).unwrap();
        assert_eq!(
            target(demo, reference).unwrap(),
            format!("FundingTerminal/Exchange/bybit/demo/{reference}")
        );
        assert_ne!(target(demo, reference), target(testnet, reference));
        assert_ne!(target(demo, reference), target(okx, reference));
        assert_eq!(
            target(okx, "../../HookScreener"),
            Err(Error::CredentialUnavailable)
        );
    }

    #[test]
    fn validates_shape_and_limits_before_any_store_operation() {
        let bybit = Route::new(Venue::Bybit, Environment::Demo).unwrap();
        let okx = Route::new(Venue::Okx, Environment::Demo).unwrap();
        assert_eq!(
            Credentials::new("key".into(), "secret".into(), None).validate_for(bybit),
            Ok(())
        );
        assert_eq!(
            Credentials::new("key".into(), "secret".into(), None).validate_for(okx),
            Err(Error::InvalidCredentials)
        );
        assert_eq!(
            Credentials::new("key\r\n".into(), "secret".into(), None).validate_for(bybit),
            Err(Error::InvalidCredentials)
        );
        assert_eq!(
            Credentials::new("key".into(), "s".repeat(257), Some("phrase".into()))
                .validate_for(okx),
            Err(Error::InvalidCredentials)
        );
    }

    #[cfg(windows)]
    #[test]
    fn verifies_every_written_field_and_safely_reports_a_read_failure() {
        let expected = b"qa-key\nqa-secret\nqa-phrase";
        assert_eq!(
            confirm_written_secret(expected, Ok(expected.to_vec())),
            Ok(())
        );
        for altered in [
            b"qa-changed\nqa-secret\nqa-phrase".as_slice(),
            b"qa-key\nqa-changed\nqa-phrase".as_slice(),
            b"qa-key\nqa-secret\nqa-changed".as_slice(),
            b"qa-key\nqa-secret".as_slice(),
        ] {
            assert_eq!(
                confirm_written_secret(expected, Ok(altered.to_vec())),
                Err(Error::CredentialVerificationFailed),
            );
        }
        assert_eq!(
            confirm_written_secret(expected, Err(keyring::Error::NoEntry)),
            Err(Error::CredentialVerificationFailed),
        );
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "uses an isolated entry in the current Windows Credential Manager"]
    fn windows_keeps_the_three_fields_in_one_entry_and_removes_it_on_disconnect() {
        let route = Route::new(Venue::Okx, Environment::Demo).unwrap();
        let moment = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        let reference = format!(
            "{:032x}",
            (moment.as_nanos() << 24) ^ u128::from(std::process::id())
        );
        struct Cleanup(Route, String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = delete_credentials(self.0, &self.1);
            }
        }
        let _cleanup = Cleanup(route, reference.clone());
        assert!(!credentials_present(route, &reference).unwrap());
        assert_eq!(
            verify_credentials(route, &reference),
            Err(Error::CredentialMissing)
        );
        save_credentials(
            route,
            &reference,
            Credentials::new(
                "qa-key".into(),
                "qa-secret".into(),
                Some("qa-phrase".into()),
            ),
        )
        .unwrap();
        assert!(credentials_present(route, &reference).unwrap());
        assert_eq!(verify_credentials(route, &reference), Ok(()));
        let saved = read_credentials(route, &reference).unwrap();
        // Avoid asserting on secret values with output formatting.
        assert!(saved.api_key.as_str() == "qa-key");
        assert!(saved.api_secret.as_str() == "qa-secret");
        assert!(saved
            .passphrase
            .as_deref()
            .is_some_and(|phrase| phrase == "qa-phrase"));
        assert_eq!(
            save_credentials(
                route,
                &reference,
                Credentials::new(
                    "invalid\nkey".into(),
                    "qa-secret".into(),
                    Some("qa-phrase".into())
                ),
            ),
            Err(Error::InvalidCredentials),
        );
        assert!(
            read_credentials(route, &reference)
                .unwrap()
                .api_key
                .as_str()
                == "qa-key"
        );
        save_credentials(
            route,
            &reference,
            Credentials::new(
                "qa-key-2".into(),
                "qa-secret-2".into(),
                Some("qa-phrase-2".into()),
            ),
        )
        .unwrap();
        let updated = read_credentials(route, &reference).unwrap();
        assert!(updated.api_key.as_str() == "qa-key-2");
        assert!(updated.api_secret.as_str() == "qa-secret-2");
        assert!(updated
            .passphrase
            .as_deref()
            .is_some_and(|phrase| phrase == "qa-phrase-2"));
        delete_credentials(route, &reference).unwrap();
        delete_credentials(route, &reference).unwrap();
        assert!(!credentials_present(route, &reference).unwrap());

        let bybit = Route::new(Venue::Bybit, Environment::Testnet).unwrap();
        let _cleanup = Cleanup(bybit, reference.clone());
        save_credentials(
            bybit,
            &reference,
            Credentials::new("qa-key".into(), "qa-secret".into(), None),
        )
        .unwrap();
        assert_eq!(verify_credentials(bybit, &reference), Ok(()));
        assert_eq!(
            verify_credentials(route, &reference),
            Err(Error::CredentialMissing)
        );
        entry(bybit, &reference)
            .unwrap()
            .set_secret(b"incomplete")
            .unwrap();
        assert_eq!(
            verify_credentials(bybit, &reference),
            Err(Error::InvalidCredentials)
        );
        delete_credentials(bybit, &reference).unwrap();
        assert_eq!(
            verify_credentials(bybit, &reference),
            Err(Error::CredentialMissing)
        );
    }
}
