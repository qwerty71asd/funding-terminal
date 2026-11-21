use rust_decimal::Decimal;
use std::{fmt, str::FromStr};

// Distinct types prevent accidentally treating a percent per hour as a payment.
macro_rules! decimal_unit {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
        pub struct $name(Decimal);

        impl $name {
            pub const fn value(self) -> Decimal {
                self.0
            }
        }

        impl FromStr for $name {
            type Err = rust_decimal::Error;

            fn from_str(text: &str) -> Result<Self, Self::Err> {
                Decimal::from_str_exact(text).map(Self)
            }
        }

        impl From<Decimal> for $name {
            fn from(value: Decimal) -> Self {
                Self(value)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0.normalize(), f)
            }
        }
    };
}

decimal_unit!(
    /// Signed amount denominated in USDT.
    UsdtAmount
);
decimal_unit!(
    /// Funding rate in percent per hour.
    HourlyRatePct
);
decimal_unit!(
    /// Funding rate in percent for one settlement period.
    PeriodRatePct
);
