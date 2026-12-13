//! Presentation snapshots built from metadata. Views render these and never
//! inspect org names or hard-coded field lists, so every org shares one path.

use chrono::NaiveDate;

use crate::dates::{date_input_text, format_date};
use crate::metadata::{FieldDescribe, FieldType, ObjectDescribe, PicklistOption};
use crate::record::{RecordLabel, RecordRow, TaskItem};
use crate::value::FieldValue;

/// How a field should be edited.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorKind {
    SingleLine,
    MultiLine,
    Choice,
    Date,
    Amount,
    /// Not editable here: read-only access, lookups, timestamps, unknown types.
    None,
}

/// One field ready to render.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldView {
    pub api_name: String,
    pub label: String,
    pub value: Option<FieldValue>,
    /// Formatted for reading, e.g. `$1,250,000.00` or `Dec 18, 2026`.
    pub display: String,
    /// The editable text form, e.g. `1250000.00` or `2026-12-18`.
    pub input_text: String,
    pub editor: EditorKind,
    pub required: bool,
    pub options: Vec<PicklistOption>,
    pub reference: Option<RecordLabel>,
    pub help: Option<String>,
    /// The org reported a type this client does not support.
    pub unsupported: bool,
}

impl FieldView {
    pub fn is_editable(&self) -> bool {
        self.editor != EditorKind::None
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SectionView {
    pub label: String,
    pub fields: Vec<FieldView>,
}

/// A record laid out for its page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordView {
    pub title: String,
    pub object_label: String,
    pub highlights: Vec<FieldView>,
    pub sections: Vec<SectionView>,
}

impl RecordView {
    pub fn fields(&self) -> impl Iterator<Item = &FieldView> {
        self.sections
            .iter()
            .flat_map(|section| section.fields.iter())
    }

    pub fn field(&self, api_name: &str) -> Option<&FieldView> {
        self.fields().find(|field| field.api_name == api_name)
    }

    pub fn editable_fields(&self) -> impl Iterator<Item = &FieldView> {
        self.fields().filter(|field| field.is_editable())
    }
}

/// Builds the page model for a record. Restricted fields are left out
/// entirely; empty sections are dropped.
pub fn record_view(describe: &ObjectDescribe, row: &RecordRow) -> RecordView {
    let field_view = |api_name: &str| {
        describe
            .readable_field(api_name)
            .map(|field| build_field_view(field, row))
    };
    let sections = describe
        .layout
        .iter()
        .map(|section| SectionView {
            label: section.label.clone(),
            fields: section
                .fields
                .iter()
                .filter_map(|f| field_view(f))
                .collect(),
        })
        .filter(|section| !section.fields.is_empty())
        .collect();
    let highlights = describe
        .highlights
        .iter()
        .filter_map(|f| field_view(f))
        .collect();
    RecordView {
        title: row.record.name.clone(),
        object_label: describe.label.clone(),
        highlights,
        sections,
    }
}

fn build_field_view(field: &FieldDescribe, row: &RecordRow) -> FieldView {
    let value = row.record.get(&field.api_name).cloned();
    let reference = row.reference_label(&field.api_name).cloned();
    let unsupported = matches!(field.field_type, FieldType::Unknown(_));
    let editor = if !field.is_writable() {
        EditorKind::None
    } else {
        match field.field_type {
            FieldType::Text { .. } => EditorKind::SingleLine,
            FieldType::TextArea { .. } => EditorKind::MultiLine,
            FieldType::Picklist => EditorKind::Choice,
            FieldType::Date => EditorKind::Date,
            FieldType::Currency => EditorKind::Amount,
            _ => EditorKind::None,
        }
    };
    FieldView {
        api_name: field.api_name.clone(),
        label: field.label.clone(),
        display: display_value(field, value.as_ref(), reference.as_ref()),
        input_text: input_text(value.as_ref()),
        value,
        editor,
        required: field.required,
        options: field.picklist.clone(),
        reference,
        help: field.help.clone(),
        unsupported,
    }
}

/// Human-readable text for a value; empty string when missing.
pub fn display_value(
    field: &FieldDescribe,
    value: Option<&FieldValue>,
    reference: Option<&RecordLabel>,
) -> String {
    let Some(value) = value else {
        return String::new();
    };
    match value {
        FieldValue::Text(text) | FieldValue::Unknown(text) => text.clone(),
        FieldValue::Picklist(choice) => field
            .picklist_option(choice)
            .map(|option| option.label.clone())
            .unwrap_or_else(|| choice.clone()),
        FieldValue::Date(date) => format_date(*date),
        FieldValue::DateTime(at) => at.format("%b %-d, %Y %H:%M UTC").to_string(),
        FieldValue::Currency(money) => money.format(),
        FieldValue::Boolean(true) => "Yes".to_owned(),
        FieldValue::Boolean(false) => "No".to_owned(),
        FieldValue::Reference(id) => reference
            .map(|label| label.name.clone())
            .unwrap_or_else(|| id.to_string()),
    }
}

/// The text an editor starts with for a value.
pub fn input_text(value: Option<&FieldValue>) -> String {
    match value {
        None => String::new(),
        Some(FieldValue::Text(text) | FieldValue::Picklist(text) | FieldValue::Unknown(text)) => {
            text.clone()
        }
        Some(FieldValue::Date(date)) => date_input_text(*date),
        Some(FieldValue::Currency(money)) => money.to_input_text(),
        Some(FieldValue::Boolean(value)) => value.to_string(),
        Some(FieldValue::DateTime(at)) => at.to_rfc3339(),
        Some(FieldValue::Reference(id)) => id.to_string(),
    }
}

/// One cell of a list row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub api_name: String,
    pub label: String,
    pub display: String,
    pub numeric: bool,
}

/// The readable list columns for a row, in metadata order.
pub fn list_cells(describe: &ObjectDescribe, row: &RecordRow) -> Vec<Cell> {
    describe
        .list_columns
        .iter()
        .filter_map(|api_name| describe.readable_field(api_name))
        .map(|field| Cell {
            api_name: field.api_name.clone(),
            label: field.label.clone(),
            display: display_value(
                field,
                row.record.get(&field.api_name),
                row.reference_label(&field.api_name),
            ),
            numeric: matches!(field.field_type, FieldType::Currency),
        })
        .collect()
}

/// Reads a Task row into the task model using its status picklist metadata.
pub fn task_item(describe: &ObjectDescribe, row: &RecordRow) -> TaskItem {
    let record = &row.record;
    let status_field = describe.status_field();
    let status = status_field
        .and_then(|field| record.text(&field.api_name))
        .unwrap_or_default()
        .to_owned();
    let completed = status_field
        .and_then(|field| field.picklist_option(&status))
        .is_some_and(|option| option.closed);
    let related = describe
        .readable_fields()
        .filter(|field| field.field_type.is_reference())
        .find_map(|field| row.reference_label(&field.api_name))
        .cloned();
    TaskItem {
        rref: record.rref.clone(),
        revision: record.revision,
        subject: record.name.clone(),
        due: record.date("ActivityDate"),
        status,
        completed,
        priority: record.text("Priority").map(str::to_owned),
        related,
    }
}

/// Sorts open tasks first, then by due date (undated last), then subject.
pub fn sort_tasks(tasks: &mut [TaskItem]) {
    tasks.sort_by(|a, b| {
        a.completed
            .cmp(&b.completed)
            .then_with(|| match (a.due, b.due) {
                (Some(x), Some(y)) => x.cmp(&y),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            })
            .then_with(|| a.subject.cmp(&b.subject))
    });
}

/// `Overdue`, `Due today`, or `Upcoming` relative to `today`.
pub fn task_due_state(task: &TaskItem, today: NaiveDate) -> DueState {
    match task.due {
        _ if task.completed => DueState::Done,
        Some(due) if due < today => DueState::Overdue,
        Some(due) if due == today => DueState::Today,
        Some(_) => DueState::Upcoming,
        None => DueState::Someday,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DueState {
    Overdue,
    Today,
    Upcoming,
    Someday,
    Done,
}
