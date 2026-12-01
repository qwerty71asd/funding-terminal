#![forbid(unsafe_code)]

mod account;
mod calculator_account;
mod credentials;
mod instruments;
mod market;
mod transport;

pub use account::{check_account, AccountAccess};
pub use calculator_account::{account_snapshot, AccountSnapshot};
pub use credentials::{
    credentials_present, delete_credentials, save_credentials, verify_credentials, Credentials,
};
pub use funding_core::market::Venue;
pub use instruments::{public_instruments, PublicCatalog, VerifiedInstrument};
pub use market::{market_snapshot, MarketSnapshot};

use std::fmt;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Environment {
    Demo,
    Testnet,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Route {
    venue: Venue,
    environment: Environment,
}

impl Route {
    pub fn new(venue: Venue, environment: Environment) -> Result<Self, Error> {
        if venue == Venue::Okx && environment == Environment::Testnet {
            return Err(Error::WrongEnvironment);
        }
        Ok(Self { venue, environment })
    }
}

/// Fixed diagnostics. The error type holds no provider, OS, or request values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidCredentials,
    CredentialUnavailable,
    CredentialMissing,
    CredentialVerificationFailed,
    Restricted,
    Rejected,
    WrongEnvironment,
    IpRestricted,
    Clock,
    RateLimited,
    Unavailable,
    InvalidResponse,
}

impl Error {
    pub fn code(self) -> &'static str {
        match self {
            Self::InvalidCredentials => "invalidCredentials",
            Self::CredentialUnavailable => "credentialUnavailable",
            Self::CredentialMissing => "credentialMissing",
            Self::CredentialVerificationFailed => "credentialVerificationFailed",
            Self::Restricted => "restricted",
            Self::Rejected => "rejected",
            Self::WrongEnvironment => "wrongEnvironment",
            Self::IpRestricted => "ipRestricted",
            Self::Clock => "clock",
            Self::RateLimited => "rateLimited",
            Self::Unavailable => "unavailable",
            Self::InvalidResponse => "invalidResponse",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidCredentials => "Проверьте формат ключа, секрета и кодовой фразы.",
            Self::CredentialUnavailable => "Не удалось открыть хранилище учётных данных Windows.",
            Self::CredentialMissing => "У профиля нет сохранённого ключа.",
            Self::CredentialVerificationFailed => {
                "Не удалось подтвердить запись реквизитов в хранилище Windows."
            }
            Self::Restricted => "Биржа ограничила чтение данных этого аккаунта или ключа.",
            Self::Rejected => "Биржа отклонила доступ. Проверьте ключ, секрет и среду.",
            Self::WrongEnvironment => "Среда не поддерживается или не совпадает со средой ключа.",
            Self::IpRestricted => "Биржа ограничила доступ по IP-адресу.",
            Self::Clock => "Проверьте дату и время Windows и повторите проверку.",
            Self::RateLimited => "Биржа ограничила частоту запросов. Повторите позже.",
            Self::Unavailable => "Не удалось получить ответ от биржи. Повторите позже.",
            Self::InvalidResponse => "Биржа вернула ответ неподдерживаемого формата.",
        })
    }
}

impl std::error::Error for Error {}
