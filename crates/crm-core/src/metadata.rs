//! Org metadata: object descriptions, ordered layouts, field-level access, and
//! picklist choices. The UI renders records only through these descriptions,
//! so two orgs with different configuration share one rendering path.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::ids::{ObjectApiName, Scope};
use crate::value::CurrencyCode;

/// Data types the client understands. Anything else is carried as
/// [`FieldType::Unknown`] and rendered read-only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "RawFieldType", into = "RawFieldType")]
pub enum FieldType {
    Text { max_length: Option<usize> },
    TextArea { max_length: Option<usize> },
    Date,
    DateTime,
    Picklist,
    Currency,
    Boolean,
    Reference { reference_to: Vec<ObjectApiName> },
    Unknown(UnknownType),
}

/// A field type reported by an org that this client does not support.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnknownType {
    pub name: String,
}

/// Wire shape of a field type: `{"type": "text", "max_length": 80}`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct RawFieldType {
    #[serde(rename = "type")]
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    max_length: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    reference_to: Vec<ObjectApiName>,
}

impl From<RawFieldType> for FieldType {
    fn from(raw: RawFieldType) -> Self {
        match raw.name.as_str() {
            "text" | "string" | "email" | "phone" | "url" => Self::Text {
                max_length: raw.max_length,
            },
            "textarea" => Self::TextArea {
                max_length: raw.max_length,
            },
            "date" => Self::Date,
            "datetime" => Self::DateTime,
            "picklist" => Self::Picklist,
            "currency" => Self::Currency,
            "boolean" => Self::Boolean,
            "reference" => Self::Reference {
                reference_to: raw.reference_to,
            },
            _ => Self::Unknown(UnknownType { name: raw.name }),
        }
    }
}

impl From<FieldType> for RawFieldType {
    fn from(field_type: FieldType) -> Self {
        let simple = |name: &str| RawFieldType {
            name: name.to_owned(),
            ..Default::default()
        };
        match field_type {
            FieldType::Text { max_length } => RawFieldType {
                max_length,
                ..simple("text")
            },
            FieldType::TextArea { max_length } => RawFieldType {
                max_length,
                ..simple("textarea")
            },
            FieldType::Date => simple("date"),
            FieldType::DateTime => simple("datetime"),
            FieldType::Picklist => simple("picklist"),
            FieldType::Currency => simple("currency"),
            FieldType::Boolean => simple("boolean"),
            FieldType::Reference { reference_to } => RawFieldType {
                reference_to,
                ..simple("reference")
            },
            FieldType::Unknown(unknown) => simple(&unknown.name),
        }
    }
}

impl FieldType {
    pub fn is_reference(&self) -> bool {
        matches!(self, Self::Reference { .. })
    }

    pub fn max_length(&self) -> Option<usize> {
        match self {
            Self::Text { max_length } | Self::TextArea { max_length } => *max_length,
            _ => None,
        }
    }
}

/// One allowed value of a picklist field.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PicklistOption {
    pub value: String,
    pub label: String,
    /// The value used for new records.
    #[serde(default)]
    pub default: bool,
    /// The value closes the record, e.g. `Closed Won` or a completed task status.
    #[serde(default)]
    pub closed: bool,
    /// The value marks a won opportunity.
    #[serde(default)]
    pub won: bool,
}

/// Field description combined with the current user's field-level access.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldDescribe {
    pub api_name: String,
    pub label: String,
    #[serde(flatten)]
    pub field_type: FieldType,
    /// The user may read the field. Unreadable fields are excluded from view
    /// models, search results, and update payloads.
    #[serde(default = "default_true")]
    pub readable: bool,
    /// The user may change the field.
    #[serde(default)]
    pub editable: bool,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub picklist: Vec<PicklistOption>,
    #[serde(default)]
    pub help: Option<String>,
}

fn default_true() -> bool {
    true
}

impl FieldDescribe {
    /// Readable, editable, and of a type the client can write.
    pub fn is_writable(&self) -> bool {
        self.readable && self.editable && !matches!(self.field_type, FieldType::Unknown(_))
    }

    pub fn picklist_option(&self, value: &str) -> Option<&PicklistOption> {
        self.picklist.iter().find(|option| option.value == value)
    }

    pub fn default_picklist_value(&self) -> Option<&PicklistOption> {
        self.picklist
            .iter()
            .find(|option| option.default)
            .or_else(|| self.picklist.first())
    }
}

/// An ordered section of a record layout.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayoutSection {
    pub label: String,
    pub fields: Vec<String>,
}

/// A related list shown on a parent record, e.g. Contacts on an Account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelatedListDescribe {
    pub label: String,
    pub object: ObjectApiName,
    /// The reference field on `object` that points at the parent.
    pub field: String,
    pub columns: Vec<String>,
}

/// Everything the client needs to list, search, display, and edit an object.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectDescribe {
    pub api_name: ObjectApiName,
    pub label: String,
    pub label_plural: String,
    /// The field that names a record, e.g. `Name` or `Subject`.
    pub name_field: String,
    pub fields: Vec<FieldDescribe>,
    /// Highlights shown beside the record name, in order.
    #[serde(default)]
    pub highlights: Vec<String>,
    pub layout: Vec<LayoutSection>,
    #[serde(default)]
    pub list_columns: Vec<String>,
    #[serde(default)]
    pub related_lists: Vec<RelatedListDescribe>,
    /// Fields indexed for search in addition to the name. Unreadable fields
    /// listed here are never indexed.
    #[serde(default)]
    pub search_fields: Vec<String>,
    /// Records of this object appear in global search.
    #[serde(default = "default_true")]
    pub searchable: bool,
}

impl ObjectDescribe {
    pub fn field(&self, api_name: &str) -> Option<&FieldDescribe> {
        self.fields.iter().find(|field| field.api_name == api_name)
    }

    /// A field the user may read; `None` for missing or restricted fields.
    pub fn readable_field(&self, api_name: &str) -> Option<&FieldDescribe> {
        self.field(api_name).filter(|field| field.readable)
    }

    pub fn readable_fields(&self) -> impl Iterator<Item = &FieldDescribe> {
        self.fields.iter().filter(|field| field.readable)
    }

    /// The first reference field pointing at `parent`, used to resolve the
    /// related account shown in lists and search results.
    pub fn reference_field_to(&self, parent: &str) -> Option<&FieldDescribe> {
        self.readable_fields()
            .find(|field| match &field.field_type {
                FieldType::Reference { reference_to } => reference_to.iter().any(|o| o.is(parent)),
                _ => false,
            })
    }

    /// The picklist that drives open/closed status, if any (`StageName`, `Status`).
    pub fn status_field(&self) -> Option<&FieldDescribe> {
        self.readable_fields().find(|field| {
            matches!(field.field_type, FieldType::Picklist)
                && field.picklist.iter().any(|option| option.closed)
        })
    }
}

/// Identity and presentation of an org profile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgProfile {
    pub scope: Scope,
    pub org_name: String,
    pub user_name: String,
    pub default_currency: CurrencyCode,
    pub kind: ProfileKind,
}

impl OrgProfile {
    pub fn is_demo(&self) -> bool {
        self.kind == ProfileKind::Demo
    }

    /// The short status wording for where committed changes live.
    pub fn saved_label(&self) -> &'static str {
        match self.kind {
            ProfileKind::Demo => "Saved locally",
            ProfileKind::Connected => "Saved to Salesforce",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileKind {
    /// Synthetic fixture data stored only on this computer.
    Demo,
    /// A real organization. Not implemented in M0.
    Connected,
}

/// All metadata for one org, keyed by object API name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgMetadata {
    pub profile: OrgProfile,
    objects: BTreeMap<ObjectApiName, Arc<ObjectDescribe>>,
}

impl OrgMetadata {
    pub fn new(profile: OrgProfile, objects: impl IntoIterator<Item = ObjectDescribe>) -> Self {
        Self {
            profile,
            objects: objects
                .into_iter()
                .map(|describe| (describe.api_name.clone(), Arc::new(describe)))
                .collect(),
        }
    }

    pub fn object(&self, api_name: &ObjectApiName) -> Option<&Arc<ObjectDescribe>> {
        self.objects.get(api_name)
    }

    pub fn objects(&self) -> impl Iterator<Item = &Arc<ObjectDescribe>> {
        self.objects.values()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_field_types_survive_deserialization() {
        let json = r#"{"api_name":"Geo__c","label":"Location","type":"location","editable":true}"#;
        let field: FieldDescribe = serde_json::from_str(json).unwrap();
        assert_eq!(
            field.field_type,
            FieldType::Unknown(UnknownType {
                name: "location".into()
            })
        );
        assert!(field.readable);
        assert!(!field.is_writable(), "unknown types are never written");
    }

    #[test]
    fn reference_fields_deserialize_targets() {
        let json = r#"{"api_name":"AccountId","label":"Account","type":"reference","reference_to":["Account"]}"#;
        let field: FieldDescribe = serde_json::from_str(json).unwrap();
        assert!(field.field_type.is_reference());
        assert!(!field.editable);
    }
}
