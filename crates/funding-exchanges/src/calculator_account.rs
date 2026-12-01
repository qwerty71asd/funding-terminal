use crate::{
    account::{okx_access, signed_get, AccountAccess, OkxAccount},
    credentials::read_credentials,
    instruments::{
        bybit_matches, canonical_asset, okx_matches, BybitInstrument, BybitInstruments,
        CanonicalAsset, OkxInstrument,
    },
    market::{decimal, only, positive, BybitLeverage},
    transport, Credentials, Environment, Error, Route, Venue,
};
use reqwest::Client;
use rust_decimal::Decimal;
use serde::Deserialize;
use std::time::SystemTime;

pub struct AccountSnapshot {
    /// Exact per-currency available equity when the authenticated venue reports it.
    pub available_usdt: Option<Decimal>,
    /// Taker cost as a fraction of notional. Retains an independent read failure.
    pub taker_fee: Result<Decimal, Error>,
    pub max_leverage: Option<Decimal>,
    pub leverage_source: Option<&'static str>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BybitFee {
    symbol: String,
    taker_fee_rate: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BybitAccountRules {
    #[serde(flatten)]
    instrument: BybitInstrument,
    leverage_filter: BybitLeverage,
}

#[derive(Deserialize)]
struct BybitPosition {
    symbol: String,
    leverage: String,
}

#[derive(Deserialize)]
struct BybitFees {
    list: Vec<BybitFee>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OkxAccountInstrument {
    #[serde(flatten)]
    instrument: OkxInstrument,
    group_id: String,
    lever: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OkxFees {
    inst_type: String,
    fee_group: Vec<OkxFeeGroup>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OkxFeeGroup {
    group_id: String,
    taker: String,
}

#[derive(Deserialize)]
struct OkxBalance {
    details: Vec<OkxEquity>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OkxEquity {
    ccy: String,
    avail_eq: String,
}

fn fee_cost(value: Decimal) -> Result<Decimal, Error> {
    if !(Decimal::ZERO..Decimal::ONE).contains(&value) {
        return Err(Error::InvalidResponse);
    }
    Ok(value)
}

fn bybit_fee(response: &BybitFees, symbol: &str) -> Result<Decimal, Error> {
    let fee = only(&response.list)?;
    if fee.symbol != symbol {
        return Err(Error::InvalidResponse);
    }
    fee_cost(decimal(&fee.taker_fee_rate)?)
}

fn okx_fee(response: &[OkxFees], group: &str) -> Result<Decimal, Error> {
    let fee = only(response)?;
    if fee.inst_type != "SWAP" {
        return Err(Error::InvalidResponse);
    }
    let mut groups = fee.fee_group.iter().filter(|fee| fee.group_id == group);
    let applicable = groups.next().ok_or(Error::InvalidResponse)?;
    if groups.next().is_some() {
        return Err(Error::InvalidResponse);
    }
    // OKX reports a taker fee debit as a negative rate.
    fee_cost(-decimal(&applicable.taker)?)
}

fn okx_available_usdt(response: &[OkxBalance]) -> Result<Decimal, Error> {
    let detail = only(&only(response)?.details)?;
    if detail.ccy != "USDT" {
        return Err(Error::InvalidResponse);
    }
    Ok(decimal(&detail.avail_eq)?.max(Decimal::ZERO))
}

fn demo_bybit_leverage(
    response: &BybitInstruments<BybitPosition>,
    symbol: &str,
) -> Result<Decimal, Error> {
    if response.category != "linear" || response.list.iter().any(|row| row.symbol != symbol) {
        return Err(Error::InvalidResponse);
    }
    response
        .list
        .iter()
        .map(|position| positive(&position.leverage))
        .try_fold(None, |minimum: Option<Decimal>, value| {
            let value = value?;
            Ok(minimum.map_or(Some(value), |cap| Some(cap.min(value))))
        })?
        .ok_or(Error::InvalidResponse)
}

async fn get_signed<T: for<'de> Deserialize<'de>>(
    client: &Client,
    route: Route,
    credentials: &Credentials,
    path: &str,
    query: &str,
) -> Result<T, Error> {
    let request = signed_get(
        client,
        route,
        credentials,
        SystemTime::now().into(),
        path,
        query,
    )?;
    transport::get(client, request, route.venue).await
}

async fn bybit_leverage(
    client: &Client,
    route: Route,
    credentials: &Credentials,
    asset: CanonicalAsset,
    query: &str,
) -> Result<(Decimal, &'static str), Error> {
    match route.environment {
        Environment::Demo => {
            let result = get_signed(client, route, credentials, "/v5/position/list", query).await?;
            let leverage = demo_bybit_leverage(&result, asset.bybit_symbol)?;
            Ok((leverage, "Текущее плечо Bybit Demo"))
        }
        Environment::Testnet => {
            let result: BybitInstruments<BybitAccountRules> = get_signed(
                client,
                route,
                credentials,
                "/v5/account/instruments-info",
                query,
            )
            .await?;
            let rule = only(&result.list)?;
            if result.category != "linear" || !bybit_matches(&rule.instrument, asset) {
                return Err(Error::InvalidResponse);
            }
            let leverage = positive(&rule.leverage_filter.max_leverage)?;
            Ok((leverage, "Лимит аккаунта Bybit Testnet"))
        }
    }
}

async fn read_bybit(
    client: &Client,
    route: Route,
    credentials: &Credentials,
    asset: CanonicalAsset,
) -> AccountSnapshot {
    let query = format!("category=linear&symbol={}", asset.bybit_symbol);
    let (fee, leverage) = tokio::join!(
        get_signed(client, route, credentials, "/v5/account/fee-rate", &query),
        bybit_leverage(client, route, credentials, asset, &query),
    );
    let leverage = leverage.ok();
    AccountSnapshot {
        // totalAvailableBalance is denominated in USD across collateral. Neither
        // USDT wallet balance nor transferable amount gives free USDT margin.
        available_usdt: None,
        taker_fee: fee.and_then(|fee| bybit_fee(&fee, asset.bybit_symbol)),
        max_leverage: leverage.map(|(value, _)| value),
        leverage_source: leverage.map(|(_, source)| source),
    }
}

async fn read_okx(
    client: &Client,
    route: Route,
    credentials: &Credentials,
    asset: CanonicalAsset,
) -> Result<AccountSnapshot, Error> {
    let instrument_query = format!("instType=SWAP&instId={}", asset.okx_symbol);
    let fee_query = format!("instType=SWAP&instFamily={}", asset.okx_family);
    let (instruments, fees, balance, config) = tokio::join!(
        get_signed::<Vec<OkxAccountInstrument>>(
            client,
            route,
            credentials,
            "/api/v5/account/instruments",
            &instrument_query,
        ),
        get_signed::<Vec<OkxFees>>(
            client,
            route,
            credentials,
            "/api/v5/account/trade-fee",
            &fee_query
        ),
        get_signed::<Vec<OkxBalance>>(
            client,
            route,
            credentials,
            "/api/v5/account/balance",
            "ccy=USDT"
        ),
        get_signed::<Vec<OkxAccount>>(client, route, credentials, "/api/v5/account/config", ""),
    );
    let config = config?;
    if okx_access(&config)? != AccountAccess::Connected {
        return Err(Error::Restricted);
    }
    let instrument = instruments
        .as_ref()
        .map_err(|error| *error)
        .and_then(|rows| {
            let instrument = only(rows)?;
            if !okx_matches(&instrument.instrument, asset) {
                return Err(Error::InvalidResponse);
            }
            Ok(instrument)
        });
    let max_leverage = instrument.and_then(|row| positive(&row.lever)).ok();
    Ok(AccountSnapshot {
        available_usdt: balance
            .and_then(|response| okx_available_usdt(&response))
            .ok(),
        taker_fee: instrument.and_then(|row| {
            if row.group_id.is_empty() {
                return Err(Error::InvalidResponse);
            }
            fees.and_then(|response| okx_fee(&response, &row.group_id))
        }),
        max_leverage,
        leverage_source: max_leverage.map(|_| "Лимит аккаунта OKX Demo"),
    })
}

/// Reads the bound Demo or Testnet account. Public production endpoints never
/// receive these credentials.
pub async fn account_snapshot(
    route: Route,
    reference: &str,
    symbol: &str,
) -> Result<AccountSnapshot, Error> {
    let asset = canonical_asset(route.venue, symbol)?;
    let reference = reference.to_owned();
    let credentials = tokio::task::spawn_blocking(move || read_credentials(route, &reference))
        .await
        .map_err(|_| Error::CredentialUnavailable)??;
    let client = transport::client()?;
    match route.venue {
        Venue::Bybit => Ok(read_bybit(&client, route, &credentials, asset).await),
        Venue::Okx => read_okx(&client, route, &credentials, asset).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::DateTime;
    use reqwest::Method;

    #[test]
    fn calculator_signs_exact_read_queries_in_bound_test_environments() {
        let client = transport::client().unwrap();
        let time = DateTime::from_timestamp_millis(1_706_057_959_000).unwrap();
        let bybit = Credentials::new("qa-key".into(), "qa-secret".into(), None);
        let okx = Credentials::new(
            "qa-key".into(),
            "qa-secret".into(),
            Some("qa-phrase".into()),
        );
        for (route, credentials, path, query, url, signature_header, signature) in [
            (
                Route::new(Venue::Bybit, Environment::Demo).unwrap(),
                &bybit,
                "/v5/account/fee-rate",
                "category=linear&symbol=BTCUSDT",
                "https://api-demo.bybit.com/v5/account/fee-rate?category=linear&symbol=BTCUSDT",
                "X-BAPI-SIGN",
                "0a4c0de066ecaa70fd614e1d2abed409ce3e3080ea3a6a2464b09bdd22ea315f",
            ),
            (
                Route::new(Venue::Okx, Environment::Demo).unwrap(),
                &okx,
                "/api/v5/account/trade-fee",
                "instType=SWAP&instFamily=BTC-USDT",
                "https://openapi.okx.com/api/v5/account/trade-fee?instType=SWAP&instFamily=BTC-USDT",
                "OK-ACCESS-SIGN",
                "uU/897atY3Prj4irRG9w2vB1XdU7e4ddfCm/iRUuiJw=",
            ),
        ] {
            let request = signed_get(&client, route, credentials, time, path, query).unwrap();
            assert_eq!(request.url().as_str(), url);
            assert_eq!(request.method(), Method::GET);
            assert!(request.body().is_none());
            assert_eq!(request.headers()[signature_header], signature);
            assert!(request.headers()[signature_header].is_sensitive());
            if route.venue == Venue::Okx {
                assert_eq!(request.headers()["x-simulated-trading"], "1");
            }
            assert!(!format!("{request:?}").contains("qa-"));
        }
    }

    #[test]
    fn fees_match_contract_group_and_preserve_debit_sign_convention() {
        let bybit: BybitFees =
            serde_json::from_str(r#"{"list":[{"symbol":"BTCUSDT","takerFeeRate":"0.00055"}]}"#)
                .unwrap();
        assert_eq!(bybit_fee(&bybit, "BTCUSDT"), decimal("0.00055"));
        assert_eq!(bybit_fee(&bybit, "ETHUSDT"), Err(Error::InvalidResponse));

        let groups = r#"[{"instType":"SWAP","takerU":"-0.01","feeGroup":[
            {"groupId":"3","taker":"-0.0004"},{"groupId":"4","taker":"-0.0005"}
        ]}]"#;
        let okx: Vec<OkxFees> = serde_json::from_str(groups).unwrap();
        assert_eq!(okx_fee(&okx, "4"), decimal("0.0005"));
        assert_eq!(okx_fee(&okx, "5"), Err(Error::InvalidResponse));
        let duplicate: Vec<OkxFees> =
            serde_json::from_str(&groups.replace("\"3\"", "\"4\"")).unwrap();
        assert_eq!(okx_fee(&duplicate, "4"), Err(Error::InvalidResponse));
    }

    #[test]
    fn only_available_usdt_equity_and_known_demo_leverage_are_used() {
        let json = r#"[{"details":[{"ccy":"USDT","availEq":"15.0123456","cashBal":"100"}]}]"#;
        let balance: Vec<OkxBalance> = serde_json::from_str(json).unwrap();
        assert_eq!(okx_available_usdt(&balance), decimal("15.0123456"));
        let other_coin: Vec<OkxBalance> =
            serde_json::from_str(&json.replace("USDT", "USDC")).unwrap();
        assert_eq!(okx_available_usdt(&other_coin), Err(Error::InvalidResponse));
        let negative: Vec<OkxBalance> =
            serde_json::from_str(&json.replace("15.0123456", "-2")).unwrap();
        assert_eq!(okx_available_usdt(&negative), Ok(Decimal::ZERO));

        let positions = r#"{"category":"linear","list":[
            {"symbol":"BTCUSDT","leverage":"7"},{"symbol":"BTCUSDT","leverage":"2"}
        ]}"#;
        let values = serde_json::from_str(positions).unwrap();
        assert_eq!(
            demo_bybit_leverage(&values, "BTCUSDT"),
            Ok(Decimal::from(2))
        );
        let empty_leverage = serde_json::from_str(&positions.replace("\"2\"", "\"\"")).unwrap();
        assert_eq!(
            demo_bybit_leverage(&empty_leverage, "BTCUSDT"),
            Err(Error::InvalidResponse)
        );
    }
}
