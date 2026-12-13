//! Typed errors shared by the core, providers, and the UI.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::ids::{ObjectApiName, RecordRef, Revision};

/// Why a single field was rejected.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FieldErrorKind {
    Required,
    ReadOnly,
    InvalidChoice { value: String },
    InvalidDate,
    InvalidAmount { reason: String },
    TooLong { max: usize },
    WrongType { expected: String },
    Rejected { reason: String },
}

/// A field-specific validation message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldError {
    pub field: String,
    pub label: String,
    pub kind: FieldErrorKind,
}

impl FieldError {
    pub fn new(field: impl Into<String>, label: impl Into<String>, kind: FieldErrorKind) -> Self {
        Self {
            field: field.into(),
            label: label.into(),
            kind,
        }
    }

    /// Text shown next to the field.
    pub fn message(&self) -> String {
        match &self.kind {
            FieldErrorKind::Required => format!("{} is required.", self.label),
            FieldErrorKind::ReadOnly => format!("{} is read-only for you.", self.label),
            FieldErrorKind::InvalidChoice { value } => {
                format!("“{value}” isn’t an allowed {}.", self.label.to_lowercase())
            }
            FieldErrorKind::InvalidDate => {
                "Enter a date such as 2027-01-15, 1/15, tomorrow, or fri.".to_owned()
            }
            FieldErrorKind::InvalidAmount { reason } => reason.clone(),
            FieldErrorKind::TooLong { max } => format!("Use {max} characters or fewer."),
            FieldErrorKind::WrongType { expected } => {
                format!("{} must be a {expected}.", self.label)
            }
            FieldErrorKind::Rejected { reason } => reason.clone(),
        }
    }
}

impl fmt::Display for FieldError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message())
    }
}

/// Errors from application operations. Messages never include record contents.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
pub enum CrmError {
    #[error("{} field(s) need attention", .0.len())]
    Validation(Vec<FieldError>),
    #[error("You don’t have access to {}", describe_denied(.object, .field.as_deref()))]
    AccessDenied {
        object: ObjectApiName,
        field: Option<String>,
    },
    #[error("This record changed since you opened it ({expected} → {actual})")]
    StaleRevision {
        record: RecordRef,
        expected: Revision,
        actual: Revision,
    },
    #[error("The record no longer exists or isn’t available")]
    NotFound(RecordRef),
    #[error("Couldn’t save locally: {0}")]
    Storage(String),
}

fn describe_denied(object: &ObjectApiName, field: Option<&str>) -> String {
    match field {
        Some(field) => format!("{object}.{field}"),
        None => object.to_string(),
    }
}

impl CrmError {
    pub fn field_errors(&self) -> &[FieldError] {
        match self {
            Self::Validation(errors) => errors,
            _ => &[],
        }
    }

    /// Whether retrying the same request may succeed.
    pub fn is_retryable(&self) -> bool {
        matches!(self, Self::Storage(_))
    }

    /// One sentence for a status line, with a recovery hint where useful.
    pub fn user_message(&self) -> String {
        match self {
            Self::Validation(errors) if errors.len() == 1 => errors[0].message(),
            Self::Validation(errors) => format!("Fix {} fields, then save again.", errors.len()),
            Self::AccessDenied { .. } => {
                "You don’t have access to change that. Nothing was saved.".to_owned()
            }
            Self::StaleRevision { .. } => {
                "This record changed elsewhere. Review the latest version, then reapply your edits."
                    .to_owned()
            }
            Self::NotFound(_) => "This record is no longer available.".to_owned(),
            Self::Storage(_) => {
                "Couldn’t save locally. Your changes are still here—try again.".to_owned()
            }
        }
    }
}

pub type CrmResult<T> = Result<T, CrmError>;
