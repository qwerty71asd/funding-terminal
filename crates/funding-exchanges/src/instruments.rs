use crate::{transport, Error, Venue};
use funding_core::market::{ContractBinding, ContractKind, PerpetualSpec};
use reqwest::Client;
use rust_decimal::Decimal;
use serde::Deserialize;

// HookScreener uses a coin and venue tag rather than an exchange instrument ID.
// Match only these canonical linear USDT instruments and confirm both specifications.
const ASSETS: [CanonicalAsset; 2] = [
    CanonicalAsset {
        asset: "BTC",
        bybit_symbol: "BTCUSDT",
        okx_family: "BTC-USDT",
        okx_symbol: "BTC-USDT-SWAP",
    },
    CanonicalAsset {
        asset: "ETH",
        bybit_symbol: "ETHUSDT",
        okx_family: "ETH-USDT",
        okx_symbol: "ETH-USDT-SWAP",
    },
];

const BYBIT_PUBLIC: &str = "https://api.bybit.com/v5/market/instruments-info";
const OKX_PUBLIC: &str = "https://www.okx.com/api/v5/public/instruments";

#[derive(Clone, Copy)]
pub(super) struct CanonicalAsset {
    pub asset: &'static str,
    pub bybit_symbol: &'static str,
    pub okx_family: &'static str,
    pub okx_symbol: &'static str,
}

pub(super) fn canonical_asset(venue: Venue, symbol: &str) -> Result<CanonicalAsset, Error> {
    ASSETS
        .into_iter()
        .find(|asset| match venue {
            Venue::Bybit => asset.bybit_symbol == symbol,
            Venue::Okx => asset.okx_symbol == symbol,
        })
        .ok_or(Error::InvalidResponse)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VerifiedInstrument {
    venue: Venue,
    asset: &'static str,
    symbol: &'static str,
}

impl VerifiedInstrument {
    pub fn binding(&self) -> ContractBinding<'_> {
        ContractBinding {
            venue: self.venue,
            source_coin: self.asset,
            exchange_instrument: self.symbol,
            spec: PerpetualSpec {
                underlying_id: self.asset,
                quote: "USDT",
                settlement: "USDT",
                kind: ContractKind::Linear,
                // A price in USDT per base unit. Contract lot size is checked at preflight.
                price_unit_multiplier: Decimal::ONE,
            },
        }
    }
}

#[derive(Deserialize)]
pub(super) struct BybitInstruments<T = BybitInstrument> {
    pub category: String,
    pub list: Vec<T>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct BybitInstrument {
    symbol: String,
    contract_type: String,
    status: String,
    base_coin: String,
    quote_coin: String,
    settle_coin: String,
    delivery_time: String,
    #[serde(default)]
    is_pre_listing: bool,
}

pub(super) fn bybit_matches(instrument: &BybitInstrument, asset: CanonicalAsset) -> bool {
    instrument.symbol == asset.bybit_symbol
        && instrument.contract_type == "LinearPerpetual"
        && instrument.status == "Trading"
        && instrument.base_coin == asset.asset
        && instrument.quote_coin == "USDT"
        && instrument.settle_coin == "USDT"
        && instrument.delivery_time == "0"
        && !instrument.is_pre_listing
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct OkxInstrument {
    inst_type: String,
    inst_id: String,
    inst_family: String,
    uly: String,
    ct_type: String,
    pub ct_val: String,
    ct_val_ccy: String,
    pub ct_mult: String,
    settle_ccy: String,
    state: String,
    exp_time: String,
}

pub(super) fn okx_matches(instrument: &OkxInstrument, asset: CanonicalAsset) -> bool {
    instrument.inst_type == "SWAP"
        && instrument.inst_id == asset.okx_symbol
        && instrument.inst_family == asset.okx_family
        && instrument.uly == asset.okx_family
        && instrument.ct_type == "linear"
        && instrument.ct_val_ccy == asset.asset
        && instrument
            .ct_val
            .parse::<Decimal>()
            .is_ok_and(|amount| amount > Decimal::ZERO)
        && instrument
            .ct_mult
            .parse::<Decimal>()
            .is_ok_and(|amount| amount > Decimal::ZERO)
        && instrument.settle_ccy == "USDT"
        && instrument.state == "live"
        && instrument.exp_time.is_empty()
}

pub(super) fn public_spec_request(
    client: &Client,
    venue: Venue,
    asset: CanonicalAsset,
) -> Result<reqwest::Request, Error> {
    let url = match venue {
        Venue::Bybit => format!(
            "{BYBIT_PUBLIC}?category=linear&symbol={}",
            asset.bybit_symbol
        ),
        Venue::Okx => format!("{OKX_PUBLIC}?instType=SWAP&instId={}", asset.okx_symbol),
    };
    client.get(url).build().map_err(|_| Error::Unavailable)
}

async fn check_instrument(
    client: &Client,
    venue: Venue,
    asset: CanonicalAsset,
) -> Result<Option<VerifiedInstrument>, Error> {
    let request = public_spec_request(client, venue, asset)?;
    let (matches, symbol) = match venue {
        Venue::Bybit => {
            let result: BybitInstruments<BybitInstrument> =
                transport::get(client, request, venue).await?;
            (
                result.category == "linear"
                    && matches!(result.list.as_slice(), [instrument] if bybit_matches(instrument, asset)),
                asset.bybit_symbol,
            )
        }
        Venue::Okx => {
            let result: Vec<OkxInstrument> = transport::get(client, request, venue).await?;
            (
                matches!(result.as_slice(), [instrument] if okx_matches(instrument, asset)),
                asset.okx_symbol,
            )
        }
    };
    Ok(matches.then_some(VerifiedInstrument {
        venue,
        asset: asset.asset,
        symbol,
    }))
}

pub struct PublicCatalog {
    pub instruments: Vec<VerifiedInstrument>,
    pub incomplete: bool,
}

/// Fetch unsigned public instruments used to compare the public funding feed.
pub async fn public_instruments(venue: Venue) -> Result<PublicCatalog, Error> {
    let client = transport::client()?;
    let (btc, eth) = tokio::join!(
        check_instrument(&client, venue, ASSETS[0]),
        check_instrument(&client, venue, ASSETS[1])
    );
    match (btc, eth) {
        (Ok(btc), Ok(eth)) => Ok(PublicCatalog {
            instruments: btc.into_iter().chain(eth).collect(),
            incomplete: false,
        }),
        (Ok(Some(verified)), Err(_)) | (Err(_), Ok(Some(verified))) => Ok(PublicCatalog {
            instruments: vec![verified],
            incomplete: true,
        }),
        (Err(error), _) | (_, Err(error)) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::{Method, StatusCode};

    const BYBIT_BTC: &str = r#"{"retCode":0,"result":{"category":"linear","list":[{
        "symbol":"BTCUSDT","contractType":"LinearPerpetual","status":"Trading","baseCoin":"BTC",
        "quoteCoin":"USDT","settleCoin":"USDT","deliveryTime":"0","isPreListing":false
    }]}}"#;
    const OKX_BTC: &str = r#"{"code":"0","data":[{
        "instType":"SWAP","instId":"BTC-USDT-SWAP","instFamily":"BTC-USDT","uly":"BTC-USDT",
        "ctType":"linear","ctVal":"0.01","ctValCcy":"BTC","ctMult":"1","settleCcy":"USDT",
        "state":"live","expTime":""
    }]}"#;

    #[test]
    fn public_requests_are_unsigned_and_use_exact_symbols() {
        let client = transport::client().unwrap();
        let bybit = public_spec_request(&client, Venue::Bybit, ASSETS[0]).unwrap();
        let okx = public_spec_request(&client, Venue::Okx, ASSETS[1]).unwrap();
        assert_eq!(
            bybit.url().as_str(),
            "https://api.bybit.com/v5/market/instruments-info?category=linear&symbol=BTCUSDT"
        );
        assert_eq!(
            okx.url().as_str(),
            "https://www.okx.com/api/v5/public/instruments?instType=SWAP&instId=ETH-USDT-SWAP"
        );
        for request in [bybit, okx] {
            assert_eq!(request.method(), Method::GET);
            assert!(request.headers().is_empty());
        }
    }

    #[test]
    fn only_unambiguous_linear_usdt_perpetuals_match() {
        let bybit = |body: &str| {
            let result: BybitInstruments<BybitInstrument> =
                transport::decode(Venue::Bybit, StatusCode::OK, body.as_bytes()).unwrap();
            result.category == "linear"
                && matches!(result.list.as_slice(), [instrument] if bybit_matches(instrument, ASSETS[0]))
        };
        assert!(bybit(BYBIT_BTC));
        assert!(!bybit(&BYBIT_BTC.replace("BTCUSDT", "1000BTCUSDT")));
        assert!(!bybit(
            &BYBIT_BTC.replace("LinearPerpetual", "LinearFutures")
        ));
        assert!(!bybit(
            &BYBIT_BTC.replace("USDT\",\"delivery", "USDC\",\"delivery")
        ));
        assert!(!bybit(&BYBIT_BTC.replace("false", "true")));

        let okx = |body: &str| {
            let result: Vec<OkxInstrument> =
                transport::decode(Venue::Okx, StatusCode::OK, body.as_bytes()).unwrap();
            matches!(result.as_slice(), [instrument] if okx_matches(instrument, ASSETS[0]))
        };
        assert!(okx(OKX_BTC));
        assert!(!okx(&OKX_BTC.replace("BTC-USDT-SWAP", "BTC-USD-SWAP")));
        assert!(!okx(&OKX_BTC.replace("linear", "inverse")));
        assert!(okx(
            &OKX_BTC.replace("\"ctMult\":\"1\"", "\"ctMult\":\"1000\"")
        ));
        assert!(!okx(
            &OKX_BTC.replace("\"ctMult\":\"1\"", "\"ctMult\":\"0\"")
        ));
        assert!(!okx(&OKX_BTC.replace("live", "suspend")));
        assert!(!okx(&OKX_BTC.replace("0.01", "0")));
        assert!(!okx(r#"{"code":"0","data":[]}"#));
    }
}
