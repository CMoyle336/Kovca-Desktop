//! Validation rules. The UI runs them before saving for immediate,
//! field-specific feedback; providers run them again at their boundary so a
//! crafted payload cannot bypass permissions.

use std::collections::BTreeMap;

use chrono::NaiveDate;

use crate::dates::parse_date_input;
use crate::error::{CrmError, CrmResult, FieldError, FieldErrorKind};
use crate::metadata::{FieldDescribe, FieldType, ObjectDescribe};
use crate::record::Record;
use crate::update::{FieldChange, FieldEdit, NewNote, NewTask, RecordUpdate};
use crate::value::{CurrencyCode, FieldValue, Money};

pub const NOTE_MAX_LENGTH: usize = 32_000;
pub const TASK_SUBJECT_MAX_LENGTH: usize = 255;

/// Checks an update against field access and type rules, and returns the
/// field values the record would have after it is applied.
pub fn validate_update(
    describe: &ObjectDescribe,
    current: &Record,
    update: &RecordUpdate,
) -> CrmResult<BTreeMap<String, FieldValue>> {
    if update.record != current.rref || !describe.api_name.is(current.rref.object.as_str()) {
        return Err(CrmError::NotFound(update.record.clone()));
    }

    // Access first: a payload naming a restricted field is rejected as a
    // whole, without revealing anything about the field.
    for field in update.changes.keys() {
        if describe.readable_field(field).is_none() {
            return Err(CrmError::AccessDenied {
                object: describe.api_name.clone(),
                field: Some(field.clone()),
            });
        }
    }

    let mut errors = Vec::new();
    let mut merged = current.fields.clone();
    for (api_name, change) in &update.changes {
        let Some(field) = describe.readable_field(api_name) else {
            continue;
        };
        if !field.is_writable() {
            errors.push(error(field, FieldErrorKind::ReadOnly));
            continue;
        }
        match change {
            FieldChange::Clear => {
                merged.remove(api_name);
            }
            FieldChange::Set(value) => match check_value(field, value, current.get(api_name)) {
                Ok(()) => {
                    merged.insert(api_name.clone(), value.clone());
                }
                Err(kind) => errors.push(error(field, kind)),
            },
        }
    }

    for field in describe.readable_fields().filter(|field| field.required) {
        let reported = errors.iter().any(|e| e.field == field.api_name);
        if !reported && !merged.contains_key(&field.api_name) {
            errors.push(error(field, FieldErrorKind::Required));
        }
    }

    if errors.is_empty() {
        Ok(merged)
    } else {
        Err(CrmError::Validation(order_by_layout(describe, errors)))
    }
}

fn error(field: &FieldDescribe, kind: FieldErrorKind) -> FieldError {
    FieldError::new(&field.api_name, &field.label, kind)
}

fn order_by_layout(describe: &ObjectDescribe, mut errors: Vec<FieldError>) -> Vec<FieldError> {
    let position = |api_name: &str| {
        describe
            .fields
            .iter()
            .position(|f| f.api_name == api_name)
            .unwrap_or(usize::MAX)
    };
    errors.sort_by_key(|e| position(&e.field));
    errors
}

fn check_value(
    field: &FieldDescribe,
    value: &FieldValue,
    current: Option<&FieldValue>,
) -> Result<(), FieldErrorKind> {
    let wrong_type = |expected: &str| FieldErrorKind::WrongType {
        expected: expected.to_owned(),
    };
    match (&field.field_type, value) {
        (
            FieldType::Text { max_length } | FieldType::TextArea { max_length },
            FieldValue::Text(text),
        ) => match max_length {
            Some(max) if text.chars().count() > *max => Err(FieldErrorKind::TooLong { max: *max }),
            _ if text.trim().is_empty() && field.required => Err(FieldErrorKind::Required),
            _ => Ok(()),
        },
        (FieldType::Picklist, FieldValue::Picklist(choice)) => {
            if field.picklist_option(choice).is_some() {
                Ok(())
            } else {
                Err(FieldErrorKind::InvalidChoice {
                    value: choice.clone(),
                })
            }
        }
        (FieldType::Date, FieldValue::Date(_)) => Ok(()),
        (FieldType::DateTime, FieldValue::DateTime(_)) => Ok(()),
        (FieldType::Boolean, FieldValue::Boolean(_)) => Ok(()),
        (FieldType::Reference { .. }, FieldValue::Reference(_)) => Ok(()),
        (FieldType::Currency, FieldValue::Currency(money)) => {
            match current.and_then(FieldValue::as_money) {
                Some(existing) if existing.currency() != money.currency() => {
                    Err(FieldErrorKind::InvalidAmount {
                        reason: format!("Amounts must stay in {}.", existing.currency()),
                    })
                }
                _ => Ok(()),
            }
        }
        (FieldType::Text { .. } | FieldType::TextArea { .. }, _) => Err(wrong_type("text value")),
        (FieldType::Picklist, _) => Err(wrong_type("choice from the list")),
        (FieldType::Date, _) => Err(FieldErrorKind::InvalidDate),
        (FieldType::DateTime, _) => Err(wrong_type("date and time")),
        (FieldType::Boolean, _) => Err(wrong_type("checkbox value")),
        (FieldType::Reference { .. }, _) => Err(wrong_type("record")),
        (FieldType::Currency, _) => Err(wrong_type("amount")),
        (FieldType::Unknown(_), _) => Err(FieldErrorKind::ReadOnly),
    }
}

/// Converts text typed into an editor into a draft edit for that field.
/// Empty input clears the field.
pub fn parse_field_input(
    field: &FieldDescribe,
    raw: &str,
    today: NaiveDate,
    currency: &CurrencyCode,
) -> Result<FieldEdit, FieldError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(FieldEdit::Clear);
    }
    let value = match &field.field_type {
        FieldType::Text { .. } => FieldValue::Text(trimmed.to_owned()),
        // Keep interior line breaks and indentation; drop only trailing whitespace.
        FieldType::TextArea { .. } => FieldValue::Text(raw.trim_end().to_owned()),
        FieldType::Picklist => {
            let option = field
                .picklist
                .iter()
                .find(|o| o.value == trimmed || o.label.eq_ignore_ascii_case(trimmed))
                .ok_or_else(|| {
                    error(
                        field,
                        FieldErrorKind::InvalidChoice {
                            value: trimmed.to_owned(),
                        },
                    )
                })?;
            FieldValue::Picklist(option.value.clone())
        }
        FieldType::Date => FieldValue::Date(
            parse_date_input(trimmed, today)
                .ok_or_else(|| error(field, FieldErrorKind::InvalidDate))?,
        ),
        FieldType::Currency => {
            FieldValue::Currency(Money::parse(trimmed, currency.clone()).map_err(|e| {
                error(
                    field,
                    FieldErrorKind::InvalidAmount {
                        reason: e.to_string(),
                    },
                )
            })?)
        }
        FieldType::Boolean => match trimmed.to_ascii_lowercase().as_str() {
            "true" | "yes" | "1" | "on" => FieldValue::Boolean(true),
            "false" | "no" | "0" | "off" => FieldValue::Boolean(false),
            _ => {
                return Err(error(
                    field,
                    FieldErrorKind::WrongType {
                        expected: "yes or no".into(),
                    },
                ));
            }
        },
        FieldType::DateTime | FieldType::Reference { .. } | FieldType::Unknown(_) => {
            return Err(error(field, FieldErrorKind::ReadOnly));
        }
    };
    if let Some(max) = field.field_type.max_length()
        && let FieldValue::Text(text) = &value
        && text.chars().count() > max
    {
        return Err(error(field, FieldErrorKind::TooLong { max }));
    }
    Ok(FieldEdit::Set(value))
}

pub fn validate_new_note(note: &NewNote) -> CrmResult<String> {
    let body = note.body.trim_end();
    let body = body.trim_start_matches(['\n', '\r']);
    if body.trim().is_empty() {
        return Err(CrmError::Validation(vec![FieldError::new(
            "Body",
            "Note",
            FieldErrorKind::Required,
        )]));
    }
    if body.chars().count() > NOTE_MAX_LENGTH {
        return Err(CrmError::Validation(vec![FieldError::new(
            "Body",
            "Note",
            FieldErrorKind::TooLong {
                max: NOTE_MAX_LENGTH,
            },
        )]));
    }
    Ok(body.to_owned())
}

pub fn validate_new_task(task: &NewTask) -> CrmResult<NewTask> {
    let subject = task.subject.trim();
    let mut errors = Vec::new();
    if subject.is_empty() {
        errors.push(FieldError::new(
            "Subject",
            "Subject",
            FieldErrorKind::Required,
        ));
    } else if subject.chars().count() > TASK_SUBJECT_MAX_LENGTH {
        errors.push(FieldError::new(
            "Subject",
            "Subject",
            FieldErrorKind::TooLong {
                max: TASK_SUBJECT_MAX_LENGTH,
            },
        ));
    }
    if task.due.is_none() {
        errors.push(FieldError::new(
            "ActivityDate",
            "Due date",
            FieldErrorKind::Required,
        ));
    }
    if errors.is_empty() {
        Ok(NewTask {
            subject: subject.to_owned(),
            ..task.clone()
        })
    } else {
        Err(CrmError::Validation(errors))
    }
}
