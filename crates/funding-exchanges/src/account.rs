use crate::{
    credentials::read_credentials, transport, Credentials, Environment, Error, Route, Venue,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use chrono::{DateTime, SecondsFormat, Utc};
use hmac::{Hmac, Mac};
use reqwest::{header::HeaderValue, Client, Request};
use serde::Deserialize;
use sha2::Sha256;
use std::time::SystemTime;
use zeroize::Zeroizing;

const BYBIT_DEMO: &str = "https://api-demo.bybit.com";
const BYBIT_TESTNET: &str = "https://api-testnet.bybit.com";
const BYBIT_INFO_PATH: &str = "/v5/account/info";
const OKX_DEMO: &str = "https://openapi.okx.com";
const OKX_CONFIG_PATH: &str = "/api/v5/account/config";
const BYBIT_RECV_WINDOW: &str = "5000";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AccountAccess {
    Connected,
    Restricted,
}

impl AccountAccess {
    pub fn code(self) -> &'static str {
        match self {
            Self::Connected => "connected",
            Self::Restricted => "restricted",
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BybitAccount {
    unified_margin_status: u8,
}

impl BybitAccount {
    fn access(&self) -> Result<AccountAccess, Error> {
        match self.unified_margin_status {
            3..=6 => Ok(AccountAccess::Connected),
            1 => Ok(AccountAccess::Restricted),
            _ => Err(Error::InvalidResponse),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct OkxAccount {
    pub acct_lv: String,
    perm: String,
}

pub(super) fn okx_access(accounts: &[OkxAccount]) -> Result<AccountAccess, Error> {
    let [account] = accounts else {
        return Err(Error::InvalidResponse);
    };
    let read = account
        .perm
        .split(',')
        .any(|permission| permission.trim() == "read_only");
    match account.acct_lv.as_str() {
        "2" | "3" | "4" if read => Ok(AccountAccess::Connected),
        "1" | "2" | "3" | "4" => Ok(AccountAccess::Restricted),
        _ => Err(Error::InvalidResponse),
    }
}

pub async fn check_account(route: Route, reference: &str) -> Result<AccountAccess, Error> {
    let reference = reference.to_owned();
    let credentials = tokio::task::spawn_blocking(move || read_credentials(route, &reference))
        .await
        .map_err(|_| Error::CredentialUnavailable)??;
    let client = transport::client()?;
    let request = signed_account_request(&client, route, credentials, SystemTime::now().into())?;
    match route.venue {
        Venue::Bybit => transport::get::<BybitAccount>(&client, request, route.venue)
            .await?
            .access(),
        Venue::Okx => {
            okx_access(&transport::get::<Vec<OkxAccount>>(&client, request, route.venue).await?)
        }
    }
}

fn signed_account_request(
    client: &Client,
    route: Route,
    credentials: Credentials,
    time: DateTime<Utc>,
) -> Result<Request, Error> {
    let path = match route.venue {
        Venue::Bybit => BYBIT_INFO_PATH,
        Venue::Okx => OKX_CONFIG_PATH,
    };
    signed_get(client, route, &credentials, time, path, "")
}

/// Build a read-only request for the route before signing the exact URL query.
pub(super) fn signed_get(
    client: &Client,
    route: Route,
    credentials: &Credentials,
    time: DateTime<Utc>,
    path: &str,
    query: &str,
) -> Result<Request, Error> {
    credentials.validate_for(route)?;
    if time.timestamp_millis() <= 0 {
        return Err(Error::Clock);
    }
    let request = match (route.venue, route.environment) {
        (Venue::Bybit, environment) => {
            let host = match environment {
                Environment::Demo => BYBIT_DEMO,
                Environment::Testnet => BYBIT_TESTNET,
            };
            let millis = time.timestamp_millis().to_string();
            let message = Zeroizing::new(format!(
                "{millis}{}{BYBIT_RECV_WINDOW}{query}",
                credentials.api_key.as_str()
            ));
            let signature =
                Zeroizing::new(format!("{:x}", sign(&credentials.api_secret, &message)?));
            client
                .get(endpoint(host, path, query))
                .header("X-BAPI-API-KEY", sensitive(&credentials.api_key)?)
                .header("X-BAPI-SIGN", sensitive(&signature)?)
                .header("X-BAPI-TIMESTAMP", millis)
                .header("X-BAPI-RECV-WINDOW", BYBIT_RECV_WINDOW)
        }
        (Venue::Okx, Environment::Demo) => {
            let timestamp = time.to_rfc3339_opts(SecondsFormat::Millis, true);
            let message = format!("{timestamp}GET{}", endpoint("", path, query));
            let signature =
                Zeroizing::new(STANDARD.encode(sign(&credentials.api_secret, &message)?));
            let passphrase = credentials
                .passphrase
                .as_deref()
                .ok_or(Error::InvalidCredentials)?;
            client
                .get(endpoint(OKX_DEMO, path, query))
                .header("OK-ACCESS-KEY", sensitive(&credentials.api_key)?)
                .header("OK-ACCESS-SIGN", sensitive(&signature)?)
                .header("OK-ACCESS-TIMESTAMP", timestamp)
                .header("OK-ACCESS-PASSPHRASE", sensitive(passphrase)?)
                .header("x-simulated-trading", "1")
        }
        (Venue::Okx, Environment::Testnet) => return Err(Error::WrongEnvironment),
    };
    request.build().map_err(|_| Error::Unavailable)
}

fn endpoint(host: &str, path: &str, query: &str) -> String {
    if query.is_empty() {
        format!("{host}{path}")
    } else {
        format!("{host}{path}?{query}")
    }
}

fn sign(secret: &str, message: &str) -> Result<hmac::digest::Output<Hmac<Sha256>>, Error> {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(secret.as_bytes()).map_err(|_| Error::InvalidCredentials)?;
    mac.update(message.as_bytes());
    Ok(mac.finalize().into_bytes())
}

fn sensitive(value: &str) -> Result<HeaderValue, Error> {
    let mut header = HeaderValue::from_str(value).map_err(|_| Error::InvalidCredentials)?;
    header.set_sensitive(true);
    Ok(header)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::{Method, StatusCode};

    #[test]
    fn signed_requests_are_read_only_and_environment_is_fixed_before_signing() {
        let client = transport::client().unwrap();
        let time = DateTime::from_timestamp_millis(1_706_057_959_000).unwrap();
        for (environment, host) in [
            (Environment::Demo, "api-demo.bybit.com"),
            (Environment::Testnet, "api-testnet.bybit.com"),
        ] {
            let route = Route::new(Venue::Bybit, environment).unwrap();
            let credentials = Credentials::new("qa-key".into(), "qa-secret".into(), None);
            let request = signed_account_request(&client, route, credentials, time).unwrap();
            assert_eq!(request.url().host_str(), Some(host));
            assert_eq!(request.url().path(), "/v5/account/info");
            assert_eq!(request.method(), Method::GET);
            assert!(request.body().is_none());
            assert!(request.headers()["X-BAPI-API-KEY"].is_sensitive());
            assert!(request.headers()["X-BAPI-SIGN"].is_sensitive());
            assert!(
                request.headers()["X-BAPI-SIGN"]
                    == "03f5ed7cfdf982a143a480ae1d1b4d85f17a78a18786bbb271e98cee4959dbe0"
            );
        }

        let route = Route::new(Venue::Okx, Environment::Demo).unwrap();
        let credentials = Credentials::new(
            "qa-key".into(),
            "qa-secret".into(),
            Some("qa-phrase".into()),
        );
        let request = signed_account_request(&client, route, credentials, time).unwrap();
        assert_eq!(request.url().host_str(), Some("openapi.okx.com"));
        assert_eq!(request.url().path(), OKX_CONFIG_PATH);
        assert_eq!(request.method(), Method::GET);
        assert!(request.body().is_none());
        assert_eq!(request.headers()["x-simulated-trading"], "1");
        for name in ["OK-ACCESS-KEY", "OK-ACCESS-SIGN", "OK-ACCESS-PASSPHRASE"] {
            assert!(request.headers()[name].is_sensitive());
        }
        assert!(
            request.headers()["OK-ACCESS-SIGN"] == "TUNP29wODV9geuKXUlNadcLs/wJEiXbEgZF7IkatGeY="
        );
        assert_eq!(
            Route::new(Venue::Okx, Environment::Testnet),
            Err(Error::WrongEnvironment)
        );
        assert!(!format!("{request:?}").contains("qa-"));
    }

    #[test]
    fn reports_a_capability_only_after_a_well_formed_authenticated_reply() {
        let classic = transport::decode::<BybitAccount>(
            Venue::Bybit,
            StatusCode::OK,
            br#"{"retCode":0,"result":{"unifiedMarginStatus":1}}"#,
        )
        .unwrap();
        assert_eq!(classic.access(), Ok(AccountAccess::Restricted));
        let unified = transport::decode::<BybitAccount>(
            Venue::Bybit,
            StatusCode::OK,
            br#"{"retCode":0,"result":{"unifiedMarginStatus":5}}"#,
        )
        .unwrap();
        assert_eq!(unified.access(), Ok(AccountAccess::Connected));
        assert!(matches!(
            transport::decode::<BybitAccount>(
                Venue::Bybit,
                StatusCode::OK,
                br#"{"retCode":0,"result":{}}"#
            ),
            Err(Error::InvalidResponse)
        ));

        for (mode, permissions, expected) in [
            ("1", "read_only", AccountAccess::Restricted),
            ("2", "trade", AccountAccess::Restricted),
            ("3", "read_only", AccountAccess::Connected),
        ] {
            let body =
                format!(r#"{{"code":"0","data":[{{"acctLv":"{mode}","perm":"{permissions}"}}]}}"#);
            let accounts =
                transport::decode::<Vec<OkxAccount>>(Venue::Okx, StatusCode::OK, body.as_bytes())
                    .unwrap();
            assert_eq!(okx_access(&accounts), Ok(expected));
        }
        assert_eq!(okx_access(&[]), Err(Error::InvalidResponse));
    }

    #[test]
    fn classifies_venue_failures_without_exposing_details() {
        for (venue, status, body, expected) in [
            (
                Venue::Bybit,
                StatusCode::OK,
                r#"{"retCode":10003,"retMsg":"qa-secrets","result":{}}"#,
                Error::Rejected,
            ),
            (
                Venue::Bybit,
                StatusCode::OK,
                r#"{"retCode":10005,"result":{}}"#,
                Error::Restricted,
            ),
            (
                Venue::Bybit,
                StatusCode::FORBIDDEN,
                "edge rejection",
                Error::IpRestricted,
            ),
            (
                Venue::Okx,
                StatusCode::UNAUTHORIZED,
                r#"{"code":"50101","msg":"qa-secrets"}"#,
                Error::WrongEnvironment,
            ),
            (
                Venue::Okx,
                StatusCode::UNAUTHORIZED,
                r#"{"code":"50119","msg":"qa-secrets"}"#,
                Error::Rejected,
            ),
            (
                Venue::Okx,
                StatusCode::UNAUTHORIZED,
                r#"{"code":"50102"}"#,
                Error::Clock,
            ),
            (
                Venue::Okx,
                StatusCode::TOO_MANY_REQUESTS,
                "",
                Error::RateLimited,
            ),
            (Venue::Okx, StatusCode::BAD_GATEWAY, "", Error::Unavailable),
        ] {
            let actual =
                transport::decode::<serde_json::Value>(venue, status, body.as_bytes()).unwrap_err();
            assert_eq!(actual, expected);
            assert!(!actual.to_string().contains("qa-secrets"));
        }
    }
}
