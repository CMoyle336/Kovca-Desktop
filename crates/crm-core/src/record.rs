//! Records and the read models built from them.

use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::{RecordId, RecordRef, Revision};
use crate::metadata::ObjectDescribe;
use crate::value::FieldValue;

/// One stored record. `fields` holds only fields that have a value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub rref: RecordRef,
    pub revision: Revision,
    pub name: String,
    pub fields: BTreeMap<String, FieldValue>,
    pub created_at: DateTime<Utc>,
    pub modified_at: DateTime<Utc>,
}

impl Record {
    pub fn get(&self, api_name: &str) -> Option<&FieldValue> {
        self.fields.get(api_name)
    }

    pub fn text(&self, api_name: &str) -> Option<&str> {
        self.get(api_name).and_then(FieldValue::as_text)
    }

    pub fn date(&self, api_name: &str) -> Option<NaiveDate> {
        self.get(api_name).and_then(FieldValue::as_date)
    }

    pub fn reference(&self, api_name: &str) -> Option<&RecordId> {
        self.get(api_name).and_then(FieldValue::as_reference)
    }

    /// A copy containing only fields the describe allows the user to read.
    pub fn redacted(&self, describe: &ObjectDescribe) -> Self {
        let mut record = self.clone();
        record
            .fields
            .retain(|api_name, _| describe.readable_field(api_name).is_some());
        record
    }
}

/// A resolved reference: what a lookup field points at and its display name.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RecordLabel {
    pub rref: RecordRef,
    pub name: String,
}

/// A record plus the names of the records its lookup fields point at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordRow {
    pub record: Record,
    /// Keyed by lookup field API name.
    pub references: BTreeMap<String, RecordLabel>,
}

impl RecordRow {
    pub fn reference_label(&self, api_name: &str) -> Option<&RecordLabel> {
        self.references.get(api_name)
    }
}

/// A search result. Contains only readable information.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    pub rref: RecordRef,
    pub object_label: String,
    pub title: String,
    /// The related account, when the record has one.
    pub account: Option<RecordLabel>,
    /// One short readable detail such as a stage or email address.
    pub detail: Option<String>,
}

/// A note attached to a parent record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub id: RecordId,
    pub parent: RecordRef,
    pub body: String,
    pub created_at: DateTime<Utc>,
    pub author: String,
}

/// A task as shown on Today, in task lists, and on related records.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskItem {
    pub rref: RecordRef,
    pub revision: Revision,
    pub subject: String,
    pub due: Option<NaiveDate>,
    pub status: String,
    pub completed: bool,
    pub priority: Option<String>,
    /// The record the task is about, typically an opportunity or account.
    pub related: Option<RecordLabel>,
}

/// The Today screen.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Agenda {
    pub today: Option<NaiveDate>,
    pub overdue: Vec<TaskItem>,
    pub due_today: Vec<TaskItem>,
    pub upcoming: Vec<TaskItem>,
    /// Open opportunities, most recently changed first.
    pub recent_deals: Vec<RecordRow>,
}

/// One entry in a record's activity history.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Activity {
    pub at: DateTime<Utc>,
    pub actor: String,
    pub kind: ActivityKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ActivityKind {
    Note {
        note: Note,
    },
    FieldChanged {
        field_label: String,
        from: Option<String>,
        to: Option<String>,
    },
    TaskCreated {
        task: RecordRef,
        subject: String,
    },
    TaskCompleted {
        task: RecordRef,
        subject: String,
    },
    TaskReopened {
        task: RecordRef,
        subject: String,
    },
}

/// Rows of one related list on a record page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelatedRows {
    pub label: String,
    pub describe: Arc<ObjectDescribe>,
    pub rows: Vec<RecordRow>,
}

/// Everything a record page shows, already filtered by field access.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordDetail {
    pub describe: Arc<ObjectDescribe>,
    pub row: RecordRow,
    pub related: Vec<RelatedRows>,
    /// Tasks linked to the record: open first, then recently completed.
    pub tasks: Vec<TaskItem>,
    /// Newest first.
    pub activity: Vec<Activity>,
}

impl RecordDetail {
    pub fn record(&self) -> &Record {
        &self.row.record
    }
}
