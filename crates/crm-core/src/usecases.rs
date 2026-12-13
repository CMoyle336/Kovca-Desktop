//! Application operations invoked by the UI. Each validates locally for
//! immediate feedback and then delegates to the provider, which validates again.

use chrono::NaiveDate;

use crate::dates::parse_date_input;
use crate::error::{CrmError, CrmResult, FieldError, FieldErrorKind};
use crate::ids::RecordRef;
use crate::provider::CrmProvider;
use crate::record::{Note, Record, RecordDetail, TaskItem};
use crate::update::{NewNote, NewTask, RecordUpdate};
use crate::validation::{validate_new_note, validate_new_task, validate_update};

/// Saves an edit made on a record page.
pub fn save_record(
    provider: &dyn CrmProvider,
    detail: &RecordDetail,
    update: &RecordUpdate,
) -> CrmResult<Record> {
    if update.is_empty() {
        return Ok(detail.record().clone());
    }
    validate_update(&detail.describe, detail.record(), update)?;
    provider.apply_changes(update)
}

pub fn add_note(provider: &dyn CrmProvider, parent: &RecordRef, body: &str) -> CrmResult<Note> {
    let note = NewNote {
        parent: parent.clone(),
        body: body.to_owned(),
    };
    validate_new_note(&note)?;
    provider.add_note(&note)
}

/// Creates a task from what was typed into the subject and due-date fields.
pub fn create_task(
    provider: &dyn CrmProvider,
    subject: &str,
    due_text: &str,
    today: NaiveDate,
    related: Option<&RecordRef>,
) -> CrmResult<TaskItem> {
    let due = if due_text.trim().is_empty() {
        None
    } else {
        Some(parse_date_input(due_text, today).ok_or_else(|| {
            CrmError::Validation(vec![FieldError::new(
                "ActivityDate",
                "Due date",
                FieldErrorKind::InvalidDate,
            )])
        })?)
    };
    let task = validate_new_task(&NewTask {
        subject: subject.to_owned(),
        due,
        related: related.cloned(),
    })?;
    provider.create_task(&task)
}

pub fn set_task_completed(
    provider: &dyn CrmProvider,
    task: &RecordRef,
    completed: bool,
) -> CrmResult<TaskItem> {
    provider.set_task_completed(task, completed)
}
