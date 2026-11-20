#![forbid(unsafe_code)]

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
