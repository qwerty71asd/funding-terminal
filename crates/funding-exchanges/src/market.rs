use crate::{
    instruments::{
        bybit_matches, canonical_asset, okx_matches, public_spec_request, BybitInstrument,
        BybitInstruments, CanonicalAsset, OkxInstrument,
    },
    transport, Error, Venue,
};
use chrono::DateTime;
use funding_core::{
    calculator::{BookLevel, ContractRules, FundingQuote, QuoteBook},
    UtcInstant,
};
use rust_decimal::Decimal;
use serde::Deserialize;
use std::time::SystemTime;

pub struct MarketSnapshot {
    pub rules: ContractRules,
    pub book: Result<QuoteBook, Error>,
    pub funding: FundingQuote,
}

impl MarketSnapshot {
    pub fn funding_source(venue: Venue) -> &'static str {
        match venue {
            Venue::Bybit => "api.bybit.com/v5/market/tickers",
            Venue::Okx => "www.okx.com/api/v5/public/funding-rate",
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BybitRules {
    #[serde(flatten)]
    instrument: BybitInstrument,
    price_filter: BybitPriceFilter,
    lot_size_filter: BybitLots,
    leverage_filter: BybitLeverage,
    funding_interval: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BybitPriceFilter {
    tick_size: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BybitLots {
    qty_step: String,
    min_order_qty: String,
    min_notional_value: String,
    max_mkt_order_qty: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct BybitLeverage {
    pub max_leverage: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BybitFunding {
    symbol: String,
    funding_rate: String,
    next_funding_time: String,
    mark_price: String,
    #[serde(default)]
    funding_interval_hour: String,
}

#[derive(Deserialize)]
struct BybitBook {
    s: String,
    b: Vec<[String; 2]>,
    a: Vec<[String; 2]>,
    ts: i64,
    cts: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OkxRules {
    #[serde(flatten)]
    instrument: OkxInstrument,
    lever: String,
    tick_sz: String,
    lot_sz: String,
    min_sz: String,
    max_mkt_sz: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OkxFunding {
    inst_type: String,
    inst_id: String,
    funding_rate: String,
    funding_time: String,
    next_funding_time: String,
    ts: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OkxMark {
    inst_type: String,
    inst_id: String,
    mark_px: String,
    ts: String,
}

#[derive(Deserialize)]
struct OkxBook {
    bids: Vec<[String; 4]>,
    asks: Vec<[String; 4]>,
    ts: String,
}

pub(super) fn decimal(text: &str) -> Result<Decimal, Error> {
    Decimal::from_str_exact(text).map_err(|_| Error::InvalidResponse)
}

pub(super) fn positive(text: &str) -> Result<Decimal, Error> {
    let value = decimal(text)?;
    if value <= Decimal::ZERO {
        return Err(Error::InvalidResponse);
    }
    Ok(value)
}

pub(super) fn only<T>(rows: &[T]) -> Result<&T, Error> {
    match rows {
        [row] => Ok(row),
        _ => Err(Error::InvalidResponse),
    }
}

fn timestamp(ms: i64) -> Result<UtcInstant, Error> {
    if ms <= 0 {
        return Err(Error::InvalidResponse);
    }
    DateTime::from_timestamp_millis(ms).ok_or(Error::InvalidResponse)
}

fn parse_timestamp(text: &str) -> Result<UtcInstant, Error> {
    timestamp(text.parse::<i64>().map_err(|_| Error::InvalidResponse)?)
}

fn levels<const WIDTH: usize>(rows: Vec<[String; WIDTH]>) -> Result<Vec<BookLevel>, Error> {
    rows.into_iter()
        .map(|row| {
            Ok(BookLevel {
                price: positive(&row[0])?,
                quantity: positive(&row[1])?,
            })
        })
        .collect()
}

fn period_pct(rate: &str) -> Result<funding_core::PeriodRatePct, Error> {
    decimal(rate)?
        .checked_mul(Decimal::ONE_HUNDRED)
        .map(Into::into)
        .ok_or(Error::InvalidResponse)
}

fn bybit_snapshot(
    asset: CanonicalAsset,
    specs: BybitInstruments<BybitRules>,
    tickers: BybitInstruments<BybitFunding>,
    observed_ms: Option<i64>,
    checked_at: UtcInstant,
    book: Result<BybitBook, Error>,
) -> Result<MarketSnapshot, Error> {
    let spec = only(&specs.list)?;
    let funding = only(&tickers.list)?;
    if specs.category != "linear"
        || tickers.category != "linear"
        || !bybit_matches(&spec.instrument, asset)
        || funding.symbol != asset.bybit_symbol
        || spec.funding_interval == 0
    {
        return Err(Error::InvalidResponse);
    }
    if !funding.funding_interval_hour.is_empty()
        && positive(&funding.funding_interval_hour)?.checked_mul(Decimal::from(60u32))
            != Some(Decimal::from(spec.funding_interval))
    {
        return Err(Error::InvalidResponse);
    }
    Ok(MarketSnapshot {
        rules: ContractRules {
            base_per_contract: Decimal::ONE,
            quantity_step: positive(&spec.lot_size_filter.qty_step)?,
            min_quantity: positive(&spec.lot_size_filter.min_order_qty)?,
            max_quantity: Some(positive(&spec.lot_size_filter.max_mkt_order_qty)?),
            min_notional: positive(&spec.lot_size_filter.min_notional_value)?,
            price_tick: positive(&spec.price_filter.tick_size)?,
            max_leverage: positive(&spec.leverage_filter.max_leverage)?,
        },
        book: book.and_then(|book| {
            if book.s != asset.bybit_symbol {
                return Err(Error::InvalidResponse);
            }
            Ok(QuoteBook {
                observed_at: timestamp(book.cts.unwrap_or(book.ts).min(book.ts))?,
                bids: levels(book.b)?,
                asks: levels(book.a)?,
            })
        }),
        funding: FundingQuote {
            observed_at: timestamp(observed_ms.ok_or(Error::InvalidResponse)?)?,
            checked_at,
            next_at: parse_timestamp(&funding.next_funding_time)?,
            interval_minutes: spec.funding_interval,
            period_rate: period_pct(&funding.funding_rate)?,
            mark_price: positive(&funding.mark_price)?,
        },
    })
}

fn okx_snapshot(
    asset: CanonicalAsset,
    specs: Vec<OkxRules>,
    funding: Vec<OkxFunding>,
    mark: Vec<OkxMark>,
    checked_at: UtcInstant,
    books: Result<Vec<OkxBook>, Error>,
) -> Result<MarketSnapshot, Error> {
    let spec = only(&specs)?;
    let funding = only(&funding)?;
    let mark = only(&mark)?;
    if !okx_matches(&spec.instrument, asset)
        || funding.inst_type != "SWAP"
        || mark.inst_type != "SWAP"
        || funding.inst_id != asset.okx_symbol
        || mark.inst_id != asset.okx_symbol
    {
        return Err(Error::InvalidResponse);
    }
    let funding_at = parse_timestamp(&funding.funding_time)?;
    let next_period_at = parse_timestamp(&funding.next_funding_time)?;
    let interval_ms = (next_period_at - funding_at).num_milliseconds();
    if interval_ms <= 0 || interval_ms % 60_000 != 0 {
        return Err(Error::InvalidResponse);
    }
    Ok(MarketSnapshot {
        rules: ContractRules {
            base_per_contract: positive(&spec.instrument.ct_val)?
                .checked_mul(positive(&spec.instrument.ct_mult)?)
                .filter(|quantity| *quantity > Decimal::ZERO)
                .ok_or(Error::InvalidResponse)?,
            quantity_step: positive(&spec.lot_sz)?,
            min_quantity: positive(&spec.min_sz)?,
            max_quantity: Some(positive(&spec.max_mkt_sz)?),
            // The linear SWAP specifications report the minimum in contracts.
            min_notional: Decimal::ZERO,
            price_tick: positive(&spec.tick_sz)?,
            max_leverage: positive(&spec.lever)?,
        },
        book: books.and_then(|books| {
            let [book] = <[OkxBook; 1]>::try_from(books).map_err(|_| Error::InvalidResponse)?;
            Ok(QuoteBook {
                observed_at: parse_timestamp(&book.ts)?,
                bids: levels(book.bids)?,
                asks: levels(book.asks)?,
            })
        }),
        funding: FundingQuote {
            // Treat the older reading as the as-of of the priced funding projection.
            observed_at: parse_timestamp(&funding.ts)?.min(parse_timestamp(&mark.ts)?),
            checked_at,
            next_at: funding_at,
            interval_minutes: (interval_ms / 60_000)
                .try_into()
                .map_err(|_| Error::InvalidResponse)?,
            period_rate: period_pct(&funding.funding_rate)?,
            mark_price: positive(&mark.mark_px)?,
        },
    })
}

/// Paper observes the production public markets matching discovery.
/// These requests use no credentials, including when the bound account is Testnet.
pub async fn market_snapshot(venue: Venue, symbol: &str) -> Result<MarketSnapshot, Error> {
    let asset = canonical_asset(venue, symbol)?;
    let client = transport::client()?;
    let specs = public_spec_request(&client, venue, asset)?;
    match venue {
        Venue::Bybit => {
            let ticker = client
                .get(format!(
                    "https://{}?category=linear&symbol={symbol}",
                    MarketSnapshot::funding_source(venue)
                ))
                .build()
                .map_err(|_| Error::Unavailable)?;
            let book = client
                .get(format!("https://api.bybit.com/v5/market/orderbook?category=linear&symbol={symbol}&limit=50"))
                .build()
                .map_err(|_| Error::Unavailable)?;
            let (specs, funding, book) = tokio::join!(
                transport::get(&client, specs, venue),
                async {
                    let (value, time) = transport::get_with_time(&client, ticker, venue).await?;
                    Ok::<_, Error>((value, time, SystemTime::now().into()))
                },
                transport::get(&client, book, venue),
            );
            let (funding, observed_at, checked_at) = funding?;
            bybit_snapshot(asset, specs?, funding, observed_at, checked_at, book)
        }
        Venue::Okx => {
            let funding = client
                .get(format!(
                    "https://{}?instId={symbol}",
                    MarketSnapshot::funding_source(venue)
                ))
                .build()
                .map_err(|_| Error::Unavailable)?;
            let mark = client
                .get(format!(
                    "https://www.okx.com/api/v5/public/mark-price?instType=SWAP&instId={symbol}"
                ))
                .build()
                .map_err(|_| Error::Unavailable)?;
            let book = client
                .get(format!(
                    "https://www.okx.com/api/v5/market/books?instId={symbol}&sz=50"
                ))
                .build()
                .map_err(|_| Error::Unavailable)?;
            let (specs, funding, mark, book) = tokio::join!(
                transport::get(&client, specs, venue),
                async {
                    let value = transport::get(&client, funding, venue).await?;
                    Ok::<_, Error>((value, SystemTime::now().into()))
                },
                transport::get(&client, mark, venue),
                transport::get(&client, book, venue),
            );
            let (funding, checked_at) = funding?;
            okx_snapshot(asset, specs?, funding, mark?, checked_at, book)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::StatusCode;

    const NOW: i64 = 1_795_716_317_564;
    const BYBIT_SPEC: &str = r#"{"retCode":0,"result":{"category":"linear","list":[{
        "symbol":"BTCUSDT","contractType":"LinearPerpetual","status":"Trading","baseCoin":"BTC",
        "quoteCoin":"USDT","settleCoin":"USDT","deliveryTime":"0","isPreListing":false,
        "priceFilter":{"tickSize":"0.10"},"leverageFilter":{"maxLeverage":"100"},
        "lotSizeFilter":{"qtyStep":"0.001","minOrderQty":"0.001","minNotionalValue":"5","maxMktOrderQty":"100"},
        "fundingInterval":480
    }]}}"#;
    const BYBIT_TICKER: &str = r#"{"retCode":0,"time":1795716317564,"result":{"category":"linear","list":[{
        "symbol":"BTCUSDT","fundingRate":"-0.00008543","nextFundingTime":"1795737600000",
        "markPrice":"60533.11","fundingIntervalHour":"8"
    }]}}"#;
    const BYBIT_BOOK: &str = r#"{"retCode":0,"result":{
        "s":"BTCUSDT","b":[["60532.2","1.534"],["60532.1","2"]],"a":[["60532.3","6.749"]],
        "ts":1795716317561,"cts":1795716317459
    }}"#;
    const OKX_SPEC: &str = r#"{"code":"0","data":[{
        "instType":"SWAP","instId":"BTC-USDT-SWAP","instFamily":"BTC-USDT","uly":"BTC-USDT",
        "ctType":"linear","ctVal":"0.005","ctValCcy":"BTC","ctMult":"2","settleCcy":"USDT",
        "state":"live","expTime":"","lever":"100","tickSz":"0.1","lotSz":"0.01","minSz":"0.01",
        "maxMktSz":"35000"
    }]}"#;
    const OKX_FUNDING: &str = r#"{"code":"0","data":[{
        "instType":"SWAP","instId":"BTC-USDT-SWAP","fundingRate":"0.0000533546985294",
        "fundingTime":"1795737600000","nextFundingTime":"1795752000000","ts":"1795716317562"
    }]}"#;
    const OKX_MARK: &str = r#"{"code":"0","data":[{
        "instType":"SWAP","instId":"BTC-USDT-SWAP","markPx":"60560.0134","ts":"1795716317530"
    }]}"#;
    const OKX_BOOK: &str = r#"{"code":"0","data":[{
        "asks":[["60560.1","2532.9","0","120"]],"bids":[["60560","304.69","0","17"]],
        "ts":"1795716317500"
    }]}"#;

    fn decode<T: for<'de> Deserialize<'de>>(venue: Venue, json: &str) -> T {
        transport::decode(venue, StatusCode::OK, json.as_bytes()).unwrap()
    }

    fn bybit(spec: &str, ticker: &str, book: &str) -> Result<MarketSnapshot, Error> {
        let (ticker, observed) =
            transport::decode_with_time(Venue::Bybit, StatusCode::OK, ticker.as_bytes())?;
        bybit_snapshot(
            canonical_asset(Venue::Bybit, "BTCUSDT")?,
            decode(Venue::Bybit, spec),
            ticker,
            observed,
            timestamp(NOW + 60)?,
            transport::decode(Venue::Bybit, StatusCode::OK, book.as_bytes()),
        )
    }

    fn okx(spec: &str, funding: &str, mark: &str, book: &str) -> Result<MarketSnapshot, Error> {
        okx_snapshot(
            canonical_asset(Venue::Okx, "BTC-USDT-SWAP")?,
            decode(Venue::Okx, spec),
            decode(Venue::Okx, funding),
            decode(Venue::Okx, mark),
            timestamp(NOW + 60)?,
            transport::decode(Venue::Okx, StatusCode::OK, book.as_bytes()),
        )
    }

    #[test]
    fn bybit_period_is_in_minutes_and_sizes_are_in_base_units() {
        let result = bybit(BYBIT_SPEC, BYBIT_TICKER, BYBIT_BOOK).unwrap();
        assert_eq!(
            result.funding.period_rate.value(),
            decimal("-0.008543").unwrap()
        );
        assert_eq!(result.funding.interval_minutes, 480);
        assert_eq!(result.funding.next_at.timestamp_millis(), 1_795_737_600_000);
        assert_eq!(result.funding.observed_at.timestamp_millis(), NOW);
        assert_eq!(result.funding.checked_at.timestamp_millis(), NOW + 60);
        assert_eq!(result.funding.mark_price, decimal("60533.11").unwrap());
        let book = result.book.unwrap();
        assert_eq!(book.observed_at.timestamp_millis(), 1_795_716_317_459);
        assert_eq!(book.bids[0].quantity, decimal("1.534").unwrap());
        assert_eq!(result.rules.base_per_contract, Decimal::ONE);
        assert_eq!(result.rules.min_notional, Decimal::from(5));
        assert_eq!(result.rules.quantity_step, decimal("0.001").unwrap());
        assert_eq!(result.rules.max_quantity, Some(Decimal::from(100)));
    }

    #[test]
    fn okx_rate_uses_funding_time_and_contracts_use_value_times_multiplier() {
        let result = okx(OKX_SPEC, OKX_FUNDING, OKX_MARK, OKX_BOOK).unwrap();
        assert_eq!(
            result.funding.period_rate.value(),
            decimal("0.00533546985294").unwrap()
        );
        assert_eq!(result.funding.interval_minutes, 240);
        assert_eq!(result.funding.next_at.timestamp_millis(), 1_795_737_600_000);
        assert_eq!(result.funding.observed_at.timestamp_millis(), NOW - 34);
        assert_eq!(
            result.book.unwrap().asks[0].quantity,
            decimal("2532.9").unwrap()
        );
        assert_eq!(result.rules.base_per_contract, decimal("0.01").unwrap());
        assert_eq!(result.rules.quantity_step, decimal("0.01").unwrap());
        assert_eq!(result.rules.price_tick, decimal("0.1").unwrap());
    }

    #[test]
    fn changed_schedule_wrong_market_and_invalid_sizes_are_rejected() {
        for ticker in [
            BYBIT_TICKER.replace("\"8\"", "\"4\""),
            BYBIT_TICKER.replace("BTCUSDT", "ETHUSDT"),
            BYBIT_TICKER.replace("\"time\":1795716317564,", ""),
        ] {
            assert!(matches!(
                bybit(BYBIT_SPEC, &ticker, BYBIT_BOOK),
                Err(Error::InvalidResponse)
            ));
        }
        assert!(matches!(
            okx(
                OKX_SPEC,
                &OKX_FUNDING.replace("1795752000000", "1795737600000"),
                OKX_MARK,
                OKX_BOOK
            ),
            Err(Error::InvalidResponse)
        ));
        assert!(matches!(
            okx(
                OKX_SPEC,
                OKX_FUNDING,
                &OKX_MARK.replace("BTC-USDT-SWAP", "ETH-USDT-SWAP"),
                OKX_BOOK
            ),
            Err(Error::InvalidResponse)
        ));
        assert!(canonical_asset(Venue::Bybit, "BTCUSDT&limit=1").is_err());
    }

    #[test]
    fn funding_survives_an_independent_book_failure() {
        for result in [
            bybit(BYBIT_SPEC, BYBIT_TICKER, &BYBIT_BOOK.replace("6.749", "0")).unwrap(),
            okx(OKX_SPEC, OKX_FUNDING, OKX_MARK, r#"{"code":"0","data":[]}"#).unwrap(),
            bybit(BYBIT_SPEC, BYBIT_TICKER, r#"{"retCode":10006}"#).unwrap(),
        ] {
            assert!(result.book.is_err());
            assert_eq!(result.funding.next_at.timestamp_millis(), 1_795_737_600_000);
        }
    }
}
