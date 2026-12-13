//! Field values. Money is an exact scaled integer with a currency; date-only
//! values are kept apart from UTC timestamps.

use std::fmt;

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::RecordId;

/// An ISO 4217 currency code such as `USD`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CurrencyCode(String);

impl CurrencyCode {
    pub fn new(code: impl Into<String>) -> Self {
        Self(code.into().to_ascii_uppercase())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Number of minor-unit digits for the currency.
    pub fn scale(&self) -> u32 {
        match self.0.as_str() {
            "JPY" | "KRW" | "VND" | "CLP" | "ISK" => 0,
            "BHD" | "KWD" | "OMR" | "JOD" | "TND" => 3,
            _ => 2,
        }
    }

    pub fn symbol(&self) -> Option<&'static str> {
        Some(match self.0.as_str() {
            "USD" => "$",
            "EUR" => "€",
            "GBP" => "£",
            "JPY" => "¥",
            "CAD" => "CA$",
            "AUD" => "A$",
            "CHF" => "CHF ",
            _ => return None,
        })
    }
}

impl fmt::Display for CurrencyCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// An exact monetary amount: integer minor units plus currency.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Money {
    minor_units: i64,
    currency: CurrencyCode,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MoneyParseError {
    #[error("Enter an amount such as 125000 or 125,000.50.")]
    Invalid,
    #[error("Use at most {0} decimal places for this currency.")]
    TooPrecise(u32),
    #[error("The amount is too large.")]
    Overflow,
}

impl Money {
    pub fn from_minor_units(minor_units: i64, currency: CurrencyCode) -> Self {
        Self {
            minor_units,
            currency,
        }
    }

    /// Whole major units, e.g. dollars.
    pub fn from_major(major: i64, currency: CurrencyCode) -> Option<Self> {
        let factor = 10_i64.checked_pow(currency.scale())?;
        Some(Self {
            minor_units: major.checked_mul(factor)?,
            currency,
        })
    }

    pub fn minor_units(&self) -> i64 {
        self.minor_units
    }

    pub fn currency(&self) -> &CurrencyCode {
        &self.currency
    }

    /// Parses user or fixture input. Accepts digits with optional thousands
    /// separators, an optional leading currency symbol, and an optional sign.
    pub fn parse(input: &str, currency: CurrencyCode) -> Result<Self, MoneyParseError> {
        let scale = currency.scale();
        let mut text: String = input
            .trim()
            .chars()
            .filter(|c| !matches!(c, ',' | ' ' | '_' | '\u{a0}'))
            .collect();
        if let Some(symbol) = currency.symbol() {
            text = text.replace(symbol.trim(), "");
        }
        let text = text.trim_start_matches(currency.as_str());
        let (negative, digits) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        if digits.is_empty() {
            return Err(MoneyParseError::Invalid);
        }
        let (whole, fraction) = match digits.split_once('.') {
            Some((whole, fraction)) => (whole, fraction),
            None => (digits, ""),
        };
        let all_digits = |s: &str| s.chars().all(|c| c.is_ascii_digit());
        if !all_digits(whole) || !all_digits(fraction) || (whole.is_empty() && fraction.is_empty())
        {
            return Err(MoneyParseError::Invalid);
        }
        if fraction.len() as u32 > scale {
            return Err(MoneyParseError::TooPrecise(scale));
        }
        let factor = 10_i64.pow(scale);
        let whole: i64 = if whole.is_empty() {
            0
        } else {
            whole.parse().map_err(|_| MoneyParseError::Overflow)?
        };
        let mut fraction_units: i64 = if fraction.is_empty() {
            0
        } else {
            fraction.parse().map_err(|_| MoneyParseError::Invalid)?
        };
        fraction_units *= 10_i64.pow(scale - fraction.len() as u32);
        let magnitude = whole
            .checked_mul(factor)
            .and_then(|v| v.checked_add(fraction_units))
            .ok_or(MoneyParseError::Overflow)?;
        Ok(Self {
            minor_units: if negative { -magnitude } else { magnitude },
            currency,
        })
    }

    /// Formats with grouping, e.g. `$1,250,000.00` or `EUR 980` for unknown symbols.
    pub fn format(&self) -> String {
        let scale = self.currency.scale();
        let factor = 10_i64.pow(scale).unsigned_abs();
        let magnitude = self.minor_units.unsigned_abs();
        let whole = group_thousands(magnitude / factor);
        let mut out = String::new();
        if self.minor_units < 0 {
            out.push('-');
        }
        match self.currency.symbol() {
            Some(symbol) => out.push_str(symbol),
            None => {
                out.push_str(self.currency.as_str());
                out.push(' ');
            }
        }
        out.push_str(&whole);
        if scale > 0 {
            out.push('.');
            out.push_str(&format!(
                "{:0width$}",
                magnitude % factor,
                width = scale as usize
            ));
        }
        out
    }

    /// Plain editable text without symbol or grouping, e.g. `1250000.00`.
    pub fn to_input_text(&self) -> String {
        let scale = self.currency.scale();
        let factor = 10_i64.pow(scale).unsigned_abs();
        let magnitude = self.minor_units.unsigned_abs();
        let sign = if self.minor_units < 0 { "-" } else { "" };
        if scale == 0 {
            format!("{sign}{magnitude}")
        } else {
            format!(
                "{sign}{}.{:0width$}",
                magnitude / factor,
                magnitude % factor,
                width = scale as usize
            )
        }
    }
}

impl fmt::Display for Money {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.format())
    }
}

fn group_thousands(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (ix, ch) in digits.chars().enumerate() {
        if ix > 0 && (digits.len() - ix).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// A typed field value. Absence of a value is represented by the field being
/// missing from a record, never by an empty variant.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum FieldValue {
    Text(String),
    Date(NaiveDate),
    DateTime(DateTime<Utc>),
    Picklist(String),
    Currency(Money),
    Boolean(bool),
    Reference(RecordId),
    /// A readable value of a type this client does not understand. Rendered
    /// as read-only text and never written back.
    Unknown(String),
}

impl FieldValue {
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(text) | Self::Picklist(text) | Self::Unknown(text) => Some(text),
            _ => None,
        }
    }

    pub fn as_date(&self) -> Option<NaiveDate> {
        match self {
            Self::Date(date) => Some(*date),
            _ => None,
        }
    }

    pub fn as_reference(&self) -> Option<&RecordId> {
        match self {
            Self::Reference(id) => Some(id),
            _ => None,
        }
    }

    pub fn as_money(&self) -> Option<&Money> {
        match self {
            Self::Currency(money) => Some(money),
            _ => None,
        }
    }

    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Text(_) => "text",
            Self::Date(_) => "date",
            Self::DateTime(_) => "date/time",
            Self::Picklist(_) => "picklist",
            Self::Currency(_) => "currency",
            Self::Boolean(_) => "checkbox",
            Self::Reference(_) => "lookup",
            Self::Unknown(_) => "unknown",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usd() -> CurrencyCode {
        CurrencyCode::new("USD")
    }

    #[test]
    fn money_round_trips_exactly() {
        let money = Money::parse("$1,250,000.5", usd()).unwrap();
        assert_eq!(money.minor_units(), 125_000_050);
        assert_eq!(money.format(), "$1,250,000.50");
        assert_eq!(money.to_input_text(), "1250000.50");
        assert_eq!(Money::parse(&money.to_input_text(), usd()).unwrap(), money);
    }

    #[test]
    fn money_respects_currency_scale() {
        let yen = Money::parse("98000", CurrencyCode::new("JPY")).unwrap();
        assert_eq!(yen.format(), "¥98,000");
        assert_eq!(
            Money::parse("1.5", CurrencyCode::new("JPY")),
            Err(MoneyParseError::TooPrecise(0))
        );
        let euros = Money::parse("-980.25", CurrencyCode::new("EUR")).unwrap();
        assert_eq!(euros.format(), "-€980.25");
        let unknown = Money::from_major(42, CurrencyCode::new("SEK")).unwrap();
        assert_eq!(unknown.format(), "SEK 42.00");
    }

    #[test]
    fn money_rejects_garbage() {
        assert_eq!(Money::parse("12a", usd()), Err(MoneyParseError::Invalid));
        assert_eq!(Money::parse("", usd()), Err(MoneyParseError::Invalid));
        assert_eq!(
            Money::parse("1.234", usd()),
            Err(MoneyParseError::TooPrecise(2))
        );
    }

    #[test]
    fn values_serialize_with_explicit_types() {
        let value = FieldValue::Date(NaiveDate::from_ymd_opt(2026, 12, 18).unwrap());
        let json = serde_json::to_string(&value).unwrap();
        assert_eq!(json, r#"{"type":"date","value":"2026-12-18"}"#);
        assert_eq!(serde_json::from_str::<FieldValue>(&json).unwrap(), value);
    }
}
