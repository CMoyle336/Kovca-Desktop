//! Update payloads and drafts.
//!
//! A field in an update is in exactly one of four states:
//! - **missing**: not part of the draft at all (not on the layout or not loaded);
//! - **unchanged**: on the draft, but the user did not change it;
//! - **set**: the user entered a new value;
//! - **cleared**: the user explicitly removed the value.
//!
//! Only `set` and `cleared` fields are sent to a provider.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::ids::{RecordRef, Revision};
use crate::value::FieldValue;

/// The state of one field in a draft.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FieldEdit {
    Unchanged,
    Set(FieldValue),
    Clear,
}

/// A change submitted to a provider.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FieldChange {
    Set(FieldValue),
    Clear,
}

/// The intended changes to one record, made against a known revision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordUpdate {
    pub record: RecordRef,
    pub base_revision: Revision,
    pub changes: BTreeMap<String, FieldChange>,
}

impl RecordUpdate {
    pub fn new(record: RecordRef, base_revision: Revision) -> Self {
        Self {
            record,
            base_revision,
            changes: BTreeMap::new(),
        }
    }

    pub fn set(mut self, field: impl Into<String>, value: FieldValue) -> Self {
        self.changes.insert(field.into(), FieldChange::Set(value));
        self
    }

    pub fn clear(mut self, field: impl Into<String>) -> Self {
        self.changes.insert(field.into(), FieldChange::Clear);
        self
    }

    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }
}

/// Local edits against one loaded revision of a record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordDraft {
    record: RecordRef,
    base_revision: Revision,
    originals: BTreeMap<String, Option<FieldValue>>,
    edits: BTreeMap<String, FieldEdit>,
}

impl RecordDraft {
    /// Starts a draft for the given editable fields and their current values.
    pub fn new(
        record: RecordRef,
        base_revision: Revision,
        originals: impl IntoIterator<Item = (String, Option<FieldValue>)>,
    ) -> Self {
        let originals: BTreeMap<_, _> = originals.into_iter().collect();
        let edits = originals
            .keys()
            .map(|field| (field.clone(), FieldEdit::Unchanged))
            .collect();
        Self {
            record,
            base_revision,
            originals,
            edits,
        }
    }

    pub fn record(&self) -> &RecordRef {
        &self.record
    }

    pub fn base_revision(&self) -> Revision {
        self.base_revision
    }

    /// Records an edit. Setting a field back to its original value makes it
    /// unchanged again. Returns `false` for fields missing from the draft.
    pub fn edit(&mut self, field: &str, edit: FieldEdit) -> bool {
        let Some(original) = self.originals.get(field) else {
            return false;
        };
        let normalized = match (&edit, original) {
            (FieldEdit::Set(value), Some(original)) if value == original => FieldEdit::Unchanged,
            (FieldEdit::Clear, None) => FieldEdit::Unchanged,
            _ => edit,
        };
        self.edits.insert(field.to_owned(), normalized);
        true
    }

    pub fn field_edit(&self, field: &str) -> Option<&FieldEdit> {
        self.edits.get(field)
    }

    pub fn contains(&self, field: &str) -> bool {
        self.originals.contains_key(field)
    }

    pub fn is_dirty(&self) -> bool {
        self.edits
            .values()
            .any(|edit| !matches!(edit, FieldEdit::Unchanged))
    }

    pub fn dirty_fields(&self) -> impl Iterator<Item = &str> {
        self.edits
            .iter()
            .filter(|(_, edit)| !matches!(edit, FieldEdit::Unchanged))
            .map(|(field, _)| field.as_str())
    }

    pub fn reset(&mut self) {
        for edit in self.edits.values_mut() {
            *edit = FieldEdit::Unchanged;
        }
    }

    /// The payload to submit: only fields that are set or cleared.
    pub fn to_update(&self) -> RecordUpdate {
        let changes = self
            .edits
            .iter()
            .filter_map(|(field, edit)| match edit {
                FieldEdit::Unchanged => None,
                FieldEdit::Set(value) => Some((field.clone(), FieldChange::Set(value.clone()))),
                FieldEdit::Clear => Some((field.clone(), FieldChange::Clear)),
            })
            .collect();
        RecordUpdate {
            record: self.record.clone(),
            base_revision: self.base_revision,
            changes,
        }
    }
}

/// Input for a new note.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewNote {
    pub parent: RecordRef,
    pub body: String,
}

/// Input for a new task.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewTask {
    pub subject: String,
    pub due: Option<NaiveDate>,
    /// The record the task is about.
    pub related: Option<RecordRef>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::Scope;

    fn draft() -> RecordDraft {
        RecordDraft::new(
            Scope::new("alpha", "u").record("Opportunity", "006"),
            Revision(3),
            [
                (
                    "StageName".to_owned(),
                    Some(FieldValue::Picklist("Discovery".into())),
                ),
                ("NextStep".to_owned(), Some(FieldValue::Text("Call".into()))),
                ("Description".to_owned(), None),
            ],
        )
    }

    #[test]
    fn distinguishes_missing_unchanged_set_and_cleared() {
        let mut draft = draft();
        assert!(!draft.is_dirty());
        assert!(draft.edit(
            "StageName",
            FieldEdit::Set(FieldValue::Picklist("Proposal".into()))
        ));
        assert!(draft.edit("NextStep", FieldEdit::Clear));
        assert!(!draft.edit("Amount", FieldEdit::Clear), "missing field");
        let update = draft.to_update();
        assert_eq!(update.base_revision, Revision(3));
        assert_eq!(update.changes.len(), 2);
        assert_eq!(update.changes["NextStep"], FieldChange::Clear);
        assert!(!update.changes.contains_key("Description"), "unchanged");
        assert!(!update.changes.contains_key("Amount"), "missing");
    }

    #[test]
    fn returning_to_the_original_value_is_unchanged() {
        let mut draft = draft();
        draft.edit("NextStep", FieldEdit::Set(FieldValue::Text("Email".into())));
        assert!(draft.is_dirty());
        draft.edit("NextStep", FieldEdit::Set(FieldValue::Text("Call".into())));
        draft.edit("Description", FieldEdit::Clear);
        assert!(!draft.is_dirty());
        assert!(draft.to_update().is_empty());
    }
}
