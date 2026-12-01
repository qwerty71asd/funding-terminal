#![forbid(unsafe_code)]

pub mod calculator;
pub mod market;
mod units;

pub use units::{HourlyRatePct, PeriodRatePct, UsdtAmount};

/// UTC instant at a financial or storage boundary.
pub type UtcInstant = chrono::DateTime<chrono::Utc>;

/// Execution environment supported by the terminal.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TradingMode {
    #[default]
    Paper,
}

impl TradingMode {
    /// Stable identifier used by the desktop adapter.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Paper => "paper",
        }
    }
}
