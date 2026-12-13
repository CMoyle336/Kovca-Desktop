//! Versioned demo fixtures. Each org has an `org.json` (profile and metadata)
//! and a `records.json` (synthetic data). Dates are written relative to the
//! day the database is seeded so Today stays meaningful on every install.

use std::collections::BTreeMap;
use std::fmt;

use chrono::{DateTime, Duration, NaiveDate, Utc};
use crm_core::metadata::{FieldType, ObjectDescribe, OrgMetadata, OrgProfile, ProfileKind};
use crm_core::{CurrencyCode, FieldValue, Money, ObjectApiName, OrgId, RecordId, Scope, UserId};
use serde::Deserialize;

use crate::error::StoreError;

/// The bundled demo orgs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DemoOrg {
    Alpha,
    Beta,
}

impl DemoOrg {
    pub const ALL: [DemoOrg; 2] = [DemoOrg::Alpha, DemoOrg::Beta];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Alpha => "alpha",
            Self::Beta => "beta",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|org| org.as_str().eq_ignore_ascii_case(name.trim()))
    }

    pub fn fixture(self) -> Result<Fixture, StoreError> {
        let (org, records) = match self {
            Self::Alpha => (
                include_str!("../../../fixtures/alpha/org.json"),
                include_str!("../../../fixtures/alpha/records.json"),
            ),
            Self::Beta => (
                include_str!("../../../fixtures/beta/org.json"),
                include_str!("../../../fixtures/beta/records.json"),
            ),
        };
        Fixture::from_json(org, records)
    }
}

impl fmt::Display for DemoOrg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A parsed fixture pair.
#[derive(Clone, Debug)]
pub struct Fixture {
    pub version: u32,
    pub metadata: OrgMetadata,
    pub records: Vec<RecordFixture>,
    pub notes: Vec<NoteFixture>,
}

#[derive(Deserialize)]
struct OrgFile {
    fixture_version: u32,
    profile: ProfileFile,
    objects: Vec<ObjectDescribe>,
}

#[derive(Deserialize)]
struct ProfileFile {
    org_id: OrgId,
    user_id: UserId,
    org_name: String,
    user_name: String,
    default_currency: CurrencyCode,
}

#[derive(Deserialize)]
struct RecordsFile {
    fixture_version: u32,
    records: Vec<RecordFixture>,
    #[serde(default)]
    notes: Vec<NoteFixture>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct RecordFixture {
    pub object: ObjectApiName,
    pub id: RecordId,
    /// Age of the last change, e.g. `-3d`.
    #[serde(default)]
    pub modified: Option<String>,
    pub fields: BTreeMap<String, serde_json::Value>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct NoteFixture {
    pub id: RecordId,
    pub parent: ParentFixture,
    pub created: String,
    pub body: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ParentFixture {
    pub object: ObjectApiName,
    pub id: RecordId,
}

impl Fixture {
    pub fn from_json(org_json: &str, records_json: &str) -> Result<Self, StoreError> {
        let org: OrgFile = serde_json::from_str(org_json)
            .map_err(|e| StoreError::Fixture(format!("org metadata: {e}")))?;
        let records: RecordsFile = serde_json::from_str(records_json)
            .map_err(|e| StoreError::Fixture(format!("records: {e}")))?;
        if org.fixture_version != records.fixture_version {
            return Err(StoreError::Fixture(format!(
                "metadata is version {} but records are version {}",
                org.fixture_version, records.fixture_version
            )));
        }
        let profile = OrgProfile {
            scope: Scope::new(org.profile.org_id, org.profile.user_id),
            org_name: org.profile.org_name,
            user_name: org.profile.user_name,
            default_currency: org.profile.default_currency,
            kind: ProfileKind::Demo,
        };
        Ok(Self {
            version: org.fixture_version,
            metadata: OrgMetadata::new(profile, org.objects),
            records: records.records,
            notes: records.notes,
        })
    }

    pub fn scope(&self) -> &Scope {
        &self.metadata.profile.scope
    }
}

/// Converts a fixture JSON value to a typed field value using the field's
/// metadata. `@+3` means three days after `today`.
pub(crate) fn fixture_value(
    describe: &ObjectDescribe,
    api_name: &str,
    raw: &serde_json::Value,
    today: NaiveDate,
    currency: &CurrencyCode,
) -> Result<FieldValue, StoreError> {
    let bad = |what: &str| {
        StoreError::Fixture(format!("{}.{api_name}: expected {what}", describe.api_name))
    };
    let field = describe
        .field(api_name)
        .ok_or_else(|| bad("a field defined in metadata"))?;
    let text = || {
        raw.as_str()
            .map(str::to_owned)
            .ok_or_else(|| bad("a string"))
    };
    Ok(match &field.field_type {
        FieldType::Text { .. } | FieldType::TextArea { .. } => FieldValue::Text(text()?),
        FieldType::Picklist => FieldValue::Picklist(text()?),
        FieldType::Reference { .. } => FieldValue::Reference(RecordId::new(text()?)),
        FieldType::Unknown(_) => FieldValue::Unknown(text()?),
        FieldType::Boolean => {
            FieldValue::Boolean(raw.as_bool().ok_or_else(|| bad("true or false"))?)
        }
        FieldType::Date => {
            FieldValue::Date(relative_date(&text()?, today).ok_or_else(|| bad("a date like @+3"))?)
        }
        FieldType::DateTime => FieldValue::DateTime(
            text()?
                .parse::<DateTime<Utc>>()
                .map_err(|_| bad("an RFC 3339 timestamp"))?,
        ),
        FieldType::Currency => {
            let money = match raw {
                serde_json::Value::Number(n) => n
                    .as_i64()
                    .and_then(|major| Money::from_major(major, currency.clone())),
                serde_json::Value::String(s) => Money::parse(s, currency.clone()).ok(),
                _ => None,
            };
            FieldValue::Currency(money.ok_or_else(|| bad("an amount"))?)
        }
    })
}

fn relative_date(text: &str, today: NaiveDate) -> Option<NaiveDate> {
    match text.strip_prefix('@') {
        Some(offset) => today.checked_add_signed(Duration::days(offset.parse().ok()?)),
        None => NaiveDate::parse_from_str(text, "%Y-%m-%d").ok(),
    }
}

/// `-3d` → three days before `now`; `-4h` → four hours before.
pub(crate) fn relative_instant(text: Option<&str>, now: DateTime<Utc>) -> DateTime<Utc> {
    let Some(text) = text.map(str::trim).filter(|t| !t.is_empty()) else {
        return now;
    };
    let (amount, unit) = text.split_at(text.len() - 1);
    let Ok(amount) = amount.parse::<i64>() else {
        return now;
    };
    let delta = match unit {
        "d" => Duration::days(amount),
        "h" => Duration::hours(amount),
        "m" => Duration::minutes(amount),
        _ => Duration::zero(),
    };
    now + delta
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_fixtures_parse() {
        for org in DemoOrg::ALL {
            let fixture = org.fixture().unwrap();
            assert_eq!(fixture.scope().org.as_str(), org.as_str());
            assert!(!fixture.records.is_empty());
        }
    }

    #[test]
    fn relative_dates_resolve_against_today() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap();
        assert_eq!(relative_date("@+1", today), today.succ_opt());
        assert_eq!(
            relative_date("@-2", today),
            NaiveDate::from_ymd_opt(2026, 12, 11)
        );
        assert_eq!(
            relative_date("2027-01-05", today),
            NaiveDate::from_ymd_opt(2027, 1, 5)
        );
        assert_eq!(relative_date("soon", today), None);
    }
}
