use chrono::TimeDelta;
use funding_core::{
    UtcInstant,
    calculator::{
        BOOK_MAX_AGE_SECONDS, BookLevel, ContractRules, FUNDING_MAX_AGE_SECONDS, FillEstimate,
        FundingQuote, InputError, Issue, LegPlan, LegSnapshot, Plan, PlanRequest, QuoteBook, Side,
        calculate,
    },
    market::Venue,
};
use funding_exchanges::{AccountSnapshot, MarketSnapshot, market_snapshot};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::time::SystemTime;
use tauri::{AppHandle, State, async_runtime};

use super::{
    DesktopProfile,
    accounts::{AccountOperations, calculator_accounts},
    market::MarketCache,
};

pub(super) type CalculatorCache = async_runtime::Mutex<CalculatorSession>;

#[derive(Default)]
pub(super) struct CalculatorSession {
    id: u32,
    current: Option<Calculation>,
}

struct Calculation {
    example_time: Option<UtcInstant>,
    legs: [Source; 2],
}

struct Source {
    venue: Venue,
    instrument: String,
    attempted_at: UtcInstant,
    market: Result<MarketSnapshot, String>,
    account: Result<AccountSnapshot, String>,
    environment: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CandidateSelection {
    long_venue: String,
    short_venue: String,
    long_instrument: String,
    short_instrument: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CalculatorView {
    snapshot_id: u32,
    example: bool,
    legs: [LegSourceView; 2],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LegSourceView {
    venue: &'static str,
    instrument: String,
    source: &'static str,
    checked_at_ms: i64,
    funding_observed_at_ms: Option<i64>,
    book_observed_at_ms: Option<i64>,
    expires_at_ms: Option<i64>,
    funding_rate_pct: Option<String>,
    interval_minutes: Option<u32>,
    next_funding_ms: Option<i64>,
    account_available_usdt: Option<String>,
    account_max_leverage: Option<String>,
    account_leverage_source: Option<&'static str>,
    account_environment: Option<String>,
    taker_fee_pct: Option<String>,
    account_warning: Option<String>,
    error: Option<String>,
}

fn venue(value: &str) -> Result<Venue, String> {
    [Venue::Bybit, Venue::Okx]
        .into_iter()
        .find(|venue| venue.source_id() == value)
        .ok_or_else(|| "Биржа не поддерживается.".into())
}

fn venue_label(venue: Venue) -> &'static str {
    match venue {
        Venue::Bybit => "Bybit",
        Venue::Okx => "OKX",
    }
}

fn account_venue(venue: Venue) -> &'static str {
    match venue {
        Venue::Bybit => "bybit",
        Venue::Okx => "okx",
    }
}

fn now() -> UtcInstant {
    SystemTime::now().into()
}

fn decimal(value: Decimal) -> String {
    value.normalize().to_string()
}

fn pct(value: Decimal) -> String {
    decimal(value * Decimal::ONE_HUNDRED)
}

impl Source {
    fn view(&self, now: UtcInstant, example: bool) -> LegSourceView {
        let market = self.market.as_ref().ok();
        let book = market.and_then(|market| market.book.as_ref().ok());
        let account = self.account.as_ref().ok();
        let expires_at_ms = market.zip(book).filter(|_| !example).map(|(market, book)| {
            let funding = &market.funding;
            (funding.observed_at + TimeDelta::seconds(FUNDING_MAX_AGE_SECONDS))
                .min(funding.checked_at + TimeDelta::seconds(FUNDING_MAX_AGE_SECONDS))
                .min(book.observed_at + TimeDelta::seconds(BOOK_MAX_AGE_SECONDS))
                .min(funding.next_at)
                .timestamp_millis()
        });
        LegSourceView {
            venue: self.venue.source_id(),
            instrument: self.instrument.clone(),
            source: if example {
                "Учебные данные Paper"
            } else {
                MarketSnapshot::funding_source(self.venue)
            },
            checked_at_ms: market
                .map_or(self.attempted_at, |market| market.funding.checked_at)
                .timestamp_millis(),
            funding_observed_at_ms: market
                .map(|market| market.funding.observed_at.timestamp_millis()),
            book_observed_at_ms: book.map(|book| book.observed_at.timestamp_millis()),
            expires_at_ms,
            funding_rate_pct: market.map(|market| market.funding.period_rate.to_string()),
            interval_minutes: market.map(|market| market.funding.interval_minutes),
            next_funding_ms: market.map(|market| market.funding.next_at.timestamp_millis()),
            account_available_usdt: account
                .and_then(|account| account.available_usdt)
                .map(decimal),
            account_max_leverage: account
                .and_then(|account| account.max_leverage)
                .map(decimal),
            account_leverage_source: account.and_then(|account| account.leverage_source),
            account_environment: self.environment.clone(),
            taker_fee_pct: account.and_then(|account| account.taker_fee.ok()).map(pct),
            account_warning: self.account.as_ref().err().cloned().or_else(|| {
                account
                    .and_then(|account| account.taker_fee.err())
                    .map(|error| error.to_string())
            }),
            error: self.market_error(now),
        }
    }

    fn market_error(&self, now: UtcInstant) -> Option<String> {
        let market = match &self.market {
            Ok(market) => market,
            Err(error) => return Some(error.clone()),
        };
        if !market.funding.is_fresh(now) {
            return Some("Ставка или расписание выплат требуют обновления.".into());
        }
        match &market.book {
            Ok(book) if book.is_fresh(now) => None,
            Ok(_) => Some("Стакан устарел или имеет неверное время.".into()),
            Err(error) => Some(format!("Стакан недоступен. {error}")),
        }
    }
}

async fn read_market(
    venue: Venue,
    instrument: &str,
) -> (UtcInstant, Result<MarketSnapshot, String>) {
    let result = market_snapshot(venue, instrument)
        .await
        .map_err(|error| error.to_string());
    (now(), result)
}

async fn read_calculation(
    app: &AppHandle,
    accounts: &DesktopProfile,
    operations: &AccountOperations,
    selected: CandidateSelection,
    long: Venue,
    short: Venue,
) -> Calculation {
    let account_views = calculator_accounts(
        app,
        accounts,
        operations,
        [
            (account_venue(long), &selected.long_instrument),
            (account_venue(short), &selected.short_instrument),
        ],
    )
    .await;
    // Timestamp-sensitive public quotes are read together after private metadata.
    let (long_market, short_market) = tokio::join!(
        read_market(long, &selected.long_instrument),
        read_market(short, &selected.short_instrument),
    );
    let [
        (long_environment, long_account),
        (short_environment, short_account),
    ] = match account_views {
        Ok(views) => views.map(|(environment, account)| {
            (
                (!environment.is_empty()).then_some(environment),
                account.map_err(|error| error.to_string()),
            )
        }),
        Err(error) => [(None, Err(error.clone())), (None, Err(error))],
    };
    Calculation {
        example_time: None,
        legs: [
            Source {
                venue: long,
                instrument: selected.long_instrument,
                attempted_at: long_market.0,
                market: long_market.1,
                account: long_account,
                environment: long_environment,
            },
            Source {
                venue: short,
                instrument: selected.short_instrument,
                attempted_at: short_market.0,
                market: short_market.1,
                account: short_account,
                environment: short_environment,
            },
        ],
    }
}

#[tauri::command]
pub(super) async fn open_trade_calculator(
    app: AppHandle,
    cache: State<'_, CalculatorCache>,
    market: State<'_, MarketCache>,
    accounts: State<'_, DesktopProfile>,
    operations: State<'_, AccountOperations>,
    candidate: Option<CandidateSelection>,
) -> Result<CalculatorView, String> {
    let mut cache = cache.lock().await;
    cache.id = cache.id.checked_add(1).ok_or("Откройте терминал заново.")?;
    cache.current = None;
    let calculation = if let Some(selected) = candidate {
        let long = venue(&selected.long_venue)?;
        let short = venue(&selected.short_venue)?;
        if long == short
            || !market.lock().await.contains_pair(
                long,
                &selected.long_instrument,
                short,
                &selected.short_instrument,
            )
        {
            return Err("Связка больше недоступна. Выберите её из текущего списка.".into());
        }
        read_calculation(&app, &accounts, &operations, selected, long, short).await
    } else {
        example()
    };
    let example = calculation.example_time.is_some();
    let checked_at = calculation.example_time.unwrap_or_else(now);
    let view = CalculatorView {
        snapshot_id: cache.id,
        example,
        legs: std::array::from_fn(|index| calculation.legs[index].view(checked_at, example)),
    };
    cache.current = Some(calculation);
    Ok(view)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct FormRequest {
    long_balance: String,
    short_balance: String,
    notional: String,
    leverage: String,
    horizon_minutes: u32,
    long_fee_pct: Option<String>,
    short_fee_pct: Option<String>,
    long_account_cap: Option<String>,
    short_account_cap: Option<String>,
}

fn parse(value: &str) -> Result<Decimal, String> {
    if value.len() > 29 {
        return Err("Укажите число с разумной точностью.".into());
    }
    Decimal::from_str_exact(&value.trim().replace(',', "."))
        .map_err(|_| "Проверьте значения калькулятора.".into())
}

impl Source {
    fn snapshot(
        &self,
        fee_pct: Option<&str>,
        account_cap: Option<&str>,
    ) -> Result<LegSnapshot, String> {
        let market = self.market.as_ref().map_err(Clone::clone)?;
        let account = self.account.as_ref().ok();
        let taker_fee_rate = match account.and_then(|account| account.taker_fee.ok()) {
            Some(value) => value,
            None => {
                let fee = parse(fee_pct.ok_or_else(|| {
                    format!("Укажите комиссию {} для Paper.", venue_label(self.venue))
                })?)?;
                if !(Decimal::ZERO..=Decimal::ONE_HUNDRED).contains(&fee) {
                    return Err(format!(
                        "Укажите комиссию {} от 0 до 100%.",
                        venue_label(self.venue)
                    ));
                }
                fee / Decimal::ONE_HUNDRED
            }
        };
        let exchange_cap = account.and_then(|account| account.max_leverage);
        let paper_cap = account_cap.map(parse).transpose()?;
        if paper_cap.is_some_and(|cap| cap < Decimal::ONE) {
            return Err(format!(
                "Предел плеча {} должен быть не меньше 1×.",
                venue_label(self.venue)
            ));
        }
        let account_max_leverage = match (exchange_cap, paper_cap) {
            (Some(actual), Some(paper)) => Some(actual.min(paper)),
            (actual, paper) => actual.or(paper),
        };
        Ok(LegSnapshot {
            rules: market.rules.clone(),
            book: market
                .book
                .as_ref()
                .map_err(|error| error.to_string())?
                .clone(),
            funding: market.funding,
            taker_fee_rate,
            account_max_leverage,
            available_margin: account.and_then(|account| account.available_usdt),
        })
    }
}

#[tauri::command]
pub(super) async fn calculate_trade(
    cache: State<'_, CalculatorCache>,
    snapshot_id: u32,
    request: FormRequest,
) -> Result<PlanView, String> {
    let cache = cache.lock().await;
    let current = cache
        .current
        .as_ref()
        .filter(|_| cache.id == snapshot_id)
        .ok_or("Обновите данные связки перед расчётом.")?;
    let now = current.example_time.unwrap_or_else(now);
    let invalid = current
        .legs
        .iter()
        .filter(|source| source.market_error(now).is_some())
        .map(|source| venue_label(source.venue))
        .collect::<Vec<_>>();
    if !invalid.is_empty() {
        return Err(format!(
            "Обновите рыночные данные для {}.",
            invalid.join(" и ")
        ));
    }
    let long = current.legs[0].snapshot(
        request.long_fee_pct.as_deref(),
        request.long_account_cap.as_deref(),
    )?;
    let short = current.legs[1].snapshot(
        request.short_fee_pct.as_deref(),
        request.short_account_cap.as_deref(),
    )?;
    let request = PlanRequest {
        now,
        target_notional: parse(&request.notional)?,
        requested_leverage: parse(&request.leverage)?,
        horizon_minutes: request.horizon_minutes,
        long_balance: parse(&request.long_balance)?,
        short_balance: parse(&request.short_balance)?,
    };
    let plan = calculate(&long, &short, request).map_err(|error| match error {
        InputError::InvalidRequest => "Проверьте суммы, плечо, горизонт и допущения Paper.".into(),
        InputError::StaleFunding(side)
        | InputError::StaleBook(side)
        | InputError::InvalidMarketData(side) => {
            let index = usize::from(side == Side::Short);
            format!(
                "Обновите рыночные данные для {}.",
                venue_label(current.legs[index].venue)
            )
        }
        InputError::Arithmetic => "Значения выходят за пределы точности расчёта.".into(),
    })?;
    Ok(PlanView::new(plan, &long, &short))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PlanView {
    long: LegPlanView,
    short: LegPlanView,
    residual_base: String,
    residual_usdt: String,
    residual_above_limit: bool,
    funding_events: Vec<FundingEventView>,
    funding_total: String,
    fees_total: Option<String>,
    funding_after_fees: Option<String>,
    reference_price: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LegPlanView {
    quantity: String,
    base_quantity: String,
    leverage: String,
    available_margin: String,
    quantity_step: String,
    base_per_contract: String,
    min_quantity: String,
    min_notional: String,
    price_tick: String,
    taker_fee_pct: String,
    entry: Option<FillView>,
    exit: Option<FillView>,
    initial_margin: Option<String>,
    required_margin: Option<String>,
    issues: Vec<&'static str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FillView {
    average_price: String,
    notional: String,
    fee: String,
    impact_pct: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FundingEventView {
    side: &'static str,
    at_ms: i64,
    amount: String,
}

impl PlanView {
    fn new(plan: Plan, long: &LegSnapshot, short: &LegSnapshot) -> Self {
        Self {
            long: LegPlanView::new(plan.long, long),
            short: LegPlanView::new(plan.short, short),
            residual_base: decimal(plan.residual_base),
            residual_usdt: decimal(plan.residual_usdt),
            residual_above_limit: plan.residual_above_limit,
            funding_events: plan
                .funding_events
                .into_iter()
                .map(|event| FundingEventView {
                    side: match event.side {
                        Side::Long => "long",
                        Side::Short => "short",
                    },
                    at_ms: event.at.timestamp_millis(),
                    amount: decimal(event.amount),
                })
                .collect(),
            funding_total: decimal(plan.funding_total),
            fees_total: plan.fees_total.map(decimal),
            funding_after_fees: plan.funding_after_fees.map(decimal),
            reference_price: decimal(plan.reference_price),
        }
    }
}

impl LegPlanView {
    fn new(leg: LegPlan, snapshot: &LegSnapshot) -> Self {
        let rules = &snapshot.rules;
        Self {
            quantity: decimal(leg.quantity),
            base_quantity: decimal(leg.base_quantity),
            leverage: decimal(leg.leverage),
            available_margin: decimal(leg.available_margin),
            quantity_step: decimal(rules.quantity_step),
            base_per_contract: decimal(rules.base_per_contract),
            min_quantity: decimal(rules.min_quantity),
            min_notional: decimal(rules.min_notional),
            price_tick: decimal(rules.price_tick),
            taker_fee_pct: pct(snapshot.taker_fee_rate),
            entry: leg.entry.map(FillView::from),
            exit: leg.exit.map(FillView::from),
            initial_margin: leg.initial_margin.map(decimal),
            required_margin: leg.required_margin.map(decimal),
            issues: leg.issues.into_iter().map(issue_text).collect(),
        }
    }
}

impl From<FillEstimate> for FillView {
    fn from(fill: FillEstimate) -> Self {
        Self {
            average_price: decimal(fill.average_price),
            notional: decimal(fill.notional),
            fee: decimal(fill.fee),
            impact_pct: decimal(fill.impact_pct),
        }
    }
}

fn issue_text(issue: Issue) -> &'static str {
    match issue {
        Issue::BelowMinimumQuantity => "Объём ниже минимального ордера.",
        Issue::AboveMaximumQuantity => "Объём выше максимального ордера.",
        Issue::InsufficientEntryDepth => "В стакане не хватает объёма для входа.",
        Issue::InsufficientExitDepth => "В стакане не хватает объёма для выхода.",
        Issue::BelowMinimumNotional => "Номинал ниже минимального ордера.",
        Issue::InsufficientMargin => "Недостаточно маржи.",
        Issue::ImpactAboveLimit => "Проскальзывание выше 0,5%.",
    }
}

fn example() -> Calculation {
    let time = UtcInstant::from_timestamp_millis(1_795_687_200_000).expect("valid example time");
    let price = Decimal::from(2_000);
    let make_leg = |venue, instrument: &str, base_per_contract, quantity_step, next_hours, rate| {
        let level = |price| {
            vec![BookLevel {
                price,
                quantity: Decimal::from(10),
            }]
        };
        Source {
            venue,
            instrument: instrument.to_owned(),
            attempted_at: time,
            market: Ok(MarketSnapshot {
                rules: ContractRules {
                    base_per_contract,
                    quantity_step,
                    min_quantity: quantity_step,
                    min_notional: Decimal::ZERO,
                    price_tick: Decimal::new(5, 1),
                    max_leverage: Decimal::from(10),
                    max_quantity: Some(Decimal::from(100)),
                },
                book: Ok(QuoteBook {
                    observed_at: time,
                    bids: level(price - Decimal::new(5, 1)),
                    asks: level(price),
                }),
                funding: FundingQuote {
                    checked_at: time,
                    observed_at: time,
                    next_at: time + TimeDelta::hours(next_hours),
                    interval_minutes: 480,
                    period_rate: rate,
                    mark_price: price,
                },
            }),
            account: Ok(AccountSnapshot {
                available_usdt: None,
                max_leverage: Some(if venue == Venue::Okx {
                    Decimal::TWO
                } else {
                    Decimal::from(3)
                }),
                leverage_source: Some("Предел учебного аккаунта"),
                taker_fee: Ok(Decimal::new(5, 4)),
            }),
            environment: None,
        }
    };
    Calculation {
        example_time: Some(time),
        legs: [
            make_leg(
                Venue::Bybit,
                "ETHUSDT",
                Decimal::ONE,
                Decimal::new(1, 3),
                2,
                Decimal::new(-10, 2).into(),
            ),
            make_leg(
                Venue::Okx,
                "ETH-USDT-SWAP",
                Decimal::new(1, 2),
                Decimal::ONE,
                6,
                Decimal::new(15, 2).into(),
            ),
        ],
    }
}
