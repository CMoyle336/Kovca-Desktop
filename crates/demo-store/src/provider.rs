//! [`CrmProvider`] over the demo database. Reads are filtered by field access;
//! writes are validated again here and applied in a single transaction.

use std::sync::Arc;

use chrono::{Duration, NaiveDate};
use crm_core::metadata::{ObjectDescribe, OrgMetadata, OrgProfile};
use crm_core::provider::{CrmProvider, ListQuery};
use crm_core::record::{
    Activity, ActivityKind, Agenda, Note, Record, RecordDetail, RecordRow, RelatedRows, SearchHit,
    TaskItem,
};
use crm_core::update::{NewNote, NewTask, RecordUpdate};
use crm_core::validation::{validate_new_note, validate_new_task, validate_update};
use crm_core::view_model::{display_value, sort_tasks, task_item};
use crm_core::{CrmError, CrmResult, FieldValue, ObjectApiName, RecordId, RecordRef};
use rusqlite::{Connection, TransactionBehavior};

use crate::db::{self, HistoryEntry, TaskEvent};
use crate::error::storage;
use crate::search::{fts_query, title_prefix_pattern};
use crate::store::DemoStore;

/// Days ahead shown as upcoming on Today.
const UPCOMING_DAYS: i64 = 14;
const RECENT_DEALS: usize = 6;
const RELATED_LIMIT: usize = 50;
/// Standard Salesforce task field for the due date.
const TASK_DUE_FIELD: &str = "ActivityDate";
const TASK_PRIORITY_FIELD: &str = "Priority";

/// The demo provider for one org and user.
#[derive(Clone)]
pub struct DemoProvider {
    store: DemoStore,
    metadata: Arc<OrgMetadata>,
}

impl DemoProvider {
    pub(crate) fn new(store: DemoStore, metadata: Arc<OrgMetadata>) -> Self {
        Self { store, metadata }
    }

    pub fn store(&self) -> &DemoStore {
        &self.store
    }

    pub fn today(&self) -> NaiveDate {
        self.store.today()
    }

    fn describe(&self, object: &ObjectApiName) -> CrmResult<&Arc<ObjectDescribe>> {
        self.metadata
            .object(object)
            .ok_or_else(|| CrmError::AccessDenied {
                object: object.clone(),
                field: None,
            })
    }

    fn check_scope(&self, rref: &RecordRef) -> CrmResult<()> {
        if rref.is_in(&self.metadata.profile.scope) {
            Ok(())
        } else {
            Err(CrmError::NotFound(rref.clone()))
        }
    }

    fn row(&self, conn: &Connection, record: &Record) -> CrmResult<RecordRow> {
        let describe = self.describe(&record.rref.object)?;
        db::to_row(conn, &self.metadata, describe, record)
    }

    fn task_describe(&self) -> CrmResult<&Arc<ObjectDescribe>> {
        self.describe(&ObjectApiName::task())
    }

    fn task_items(&self, conn: &Connection, records: &[Record]) -> CrmResult<Vec<TaskItem>> {
        let describe = self.task_describe()?;
        records
            .iter()
            .map(|record| Ok(task_item(describe, &self.row(conn, record)?)))
            .collect()
    }

    fn actor(&self) -> &str {
        &self.metadata.profile.user_name
    }

    /// Runs a write in an immediate transaction. The injected-failure check
    /// happens after all statements and before commit, so a failed write
    /// leaves no partial mutation.
    fn write<T>(&self, op: impl FnOnce(&Connection) -> CrmResult<T>) -> CrmResult<T> {
        let mut conn = self.store.lock()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage)?;
        let value = op(&tx)?;
        self.store.take_injected_failure()?;
        tx.commit().map_err(storage)?;
        Ok(value)
    }
}

impl CrmProvider for DemoProvider {
    fn profile(&self) -> &OrgProfile {
        &self.metadata.profile
    }

    fn metadata(&self) -> CrmResult<Arc<OrgMetadata>> {
        Ok(self.metadata.clone())
    }

    fn list(&self, query: &ListQuery) -> CrmResult<Vec<RecordRow>> {
        self.describe(&query.object)?;
        let conn = self.store.lock()?;
        let records = db::list_records(
            &conn,
            &self.metadata.profile.scope,
            &query.object,
            query.limit,
        )?;
        records
            .iter()
            .map(|record| self.row(&conn, record))
            .collect()
    }

    fn search(&self, text: &str, limit: usize) -> CrmResult<Vec<SearchHit>> {
        let Some(query) = fts_query(text) else {
            return Ok(Vec::new());
        };
        let scope = &self.metadata.profile.scope;
        let conn = self.store.lock()?;
        let ids = db::search_ids(&conn, scope, &query, &title_prefix_pattern(text), limit)?;
        let mut hits = Vec::with_capacity(ids.len());
        for (object, id) in ids {
            let object = ObjectApiName::new(object);
            let Some(describe) = self.metadata.object(&object) else {
                continue;
            };
            let rref = scope.record(object, RecordId::new(id));
            let Some(record) = db::load_record(&conn, &rref)? else {
                continue;
            };
            let row = db::to_row(&conn, &self.metadata, describe, &record)?;
            hits.push(search_hit(describe, &row));
        }
        Ok(hits)
    }

    fn record_detail(&self, rref: &RecordRef) -> CrmResult<RecordDetail> {
        self.check_scope(rref)?;
        let describe = self.describe(&rref.object)?.clone();
        let conn = self.store.lock()?;
        let record =
            db::load_record(&conn, rref)?.ok_or_else(|| CrmError::NotFound(rref.clone()))?;
        let row = db::to_row(&conn, &self.metadata, &describe, &record)?;

        let mut related = Vec::new();
        for list in &describe.related_lists {
            let Some(child) = self.metadata.object(&list.object) else {
                continue;
            };
            if child.readable_field(&list.field).is_none() {
                continue;
            }
            let records =
                db::linked_records(&conn, rref, &list.object, Some(&list.field), RELATED_LIMIT)?;
            let rows = records
                .iter()
                .map(|r| db::to_row(&conn, &self.metadata, child, r))
                .collect::<CrmResult<Vec<_>>>()?;
            related.push(RelatedRows {
                label: list.label.clone(),
                describe: child.clone(),
                rows,
            });
        }

        let mut tasks = Vec::new();
        if let Ok(task_describe) = self.task_describe() {
            let records =
                db::linked_records(&conn, rref, &task_describe.api_name, None, RELATED_LIMIT)?;
            tasks = self.task_items(&conn, &records)?;
            sort_tasks(&mut tasks);
        }

        let mut activity: Vec<Activity> = db::notes_for(&conn, rref)?
            .into_iter()
            .map(|note| Activity {
                at: note.created_at,
                actor: note.author.clone(),
                kind: ActivityKind::Note { note },
            })
            .collect();
        activity.extend(db::history_for(&conn, &self.metadata, &describe, rref)?);
        activity.sort_by_key(|a| std::cmp::Reverse(a.at));

        Ok(RecordDetail {
            describe,
            row,
            related,
            tasks,
            activity,
        })
    }

    fn apply_changes(&self, update: &RecordUpdate) -> CrmResult<Record> {
        self.check_scope(&update.record)?;
        let describe = self.describe(&update.record.object)?.clone();
        let now = self.store.now();
        self.write(|conn| {
            let current = db::load_record(conn, &update.record)?
                .ok_or_else(|| CrmError::NotFound(update.record.clone()))?;
            if current.revision != update.base_revision {
                return Err(CrmError::StaleRevision {
                    record: update.record.clone(),
                    expected: update.base_revision,
                    actual: current.revision,
                });
            }
            let merged = validate_update(&describe, &current, update)?;
            let name = match merged.get(&describe.name_field) {
                Some(FieldValue::Text(name)) => name.clone(),
                _ => current.name.clone(),
            };
            let next = Record {
                revision: current.revision.next(),
                name,
                fields: merged,
                modified_at: now,
                ..current.clone()
            };
            if !db::update_record(conn, &next, current.revision)? {
                return Err(CrmError::StaleRevision {
                    record: update.record.clone(),
                    expected: update.base_revision,
                    actual: current.revision,
                });
            }
            db::write_links(conn, &describe, &next)?;
            db::index_record(conn, &describe, &next)?;
            for api_name in update.changes.keys() {
                let from = db::history_text(&describe, api_name, current.get(api_name));
                let to = db::history_text(&describe, api_name, next.get(api_name));
                if from == to {
                    continue;
                }
                db::insert_history(
                    conn,
                    &next.rref,
                    now,
                    self.actor(),
                    HistoryEntry::FieldChanged {
                        field: api_name,
                        from,
                        to,
                    },
                )?;
            }
            Ok(next.redacted(&describe))
        })
    }

    fn add_note(&self, note: &NewNote) -> CrmResult<Note> {
        self.check_scope(&note.parent)?;
        self.describe(&note.parent.object)?;
        let body = validate_new_note(note)?;
        let now = self.store.now();
        self.write(|conn| {
            if db::load_record(conn, &note.parent)?.is_none() {
                return Err(CrmError::NotFound(note.parent.clone()));
            }
            let saved = Note {
                id: db::next_id(conn, "002")?,
                parent: note.parent.clone(),
                body,
                created_at: now,
                author: self.actor().to_owned(),
            };
            db::insert_note(conn, &saved)?;
            Ok(saved)
        })
    }

    fn create_task(&self, task: &NewTask) -> CrmResult<TaskItem> {
        let task = validate_new_task(task)?;
        let describe = self.task_describe()?.clone();
        if !describe
            .readable_field(&describe.name_field)
            .is_some_and(|f| f.is_writable())
        {
            return Err(CrmError::AccessDenied {
                object: describe.api_name.clone(),
                field: Some(describe.name_field.clone()),
            });
        }
        let link_field = match &task.related {
            Some(related) => {
                self.check_scope(related)?;
                self.describe(&related.object)?;
                Some(
                    describe
                        .reference_field_to(related.object.as_str())
                        .ok_or_else(|| CrmError::AccessDenied {
                            object: describe.api_name.clone(),
                            field: None,
                        })?
                        .api_name
                        .clone(),
                )
            }
            None => None,
        };
        let now = self.store.now();
        let scope = self.metadata.profile.scope.clone();
        self.write(|conn| {
            let mut fields = std::collections::BTreeMap::new();
            fields.insert(
                describe.name_field.clone(),
                FieldValue::Text(task.subject.clone()),
            );
            if let Some(due) = task.due
                && describe.readable_field(TASK_DUE_FIELD).is_some()
            {
                fields.insert(TASK_DUE_FIELD.to_owned(), FieldValue::Date(due));
            }
            if let Some(status) = describe.status_field()
                && let Some(open) = status
                    .picklist
                    .iter()
                    .find(|o| o.default && !o.closed)
                    .or_else(|| status.picklist.iter().find(|o| !o.closed))
            {
                fields.insert(
                    status.api_name.clone(),
                    FieldValue::Picklist(open.value.clone()),
                );
            }
            if let Some(priority) = describe.readable_field(TASK_PRIORITY_FIELD)
                && let Some(default) = priority.picklist.iter().find(|o| o.default)
            {
                fields.insert(
                    priority.api_name.clone(),
                    FieldValue::Picklist(default.value.clone()),
                );
            }
            if let (Some(field), Some(related)) = (&link_field, &task.related) {
                if db::load_record(conn, related)?.is_none() {
                    return Err(CrmError::NotFound(related.clone()));
                }
                fields.insert(field.clone(), FieldValue::Reference(related.id.clone()));
            }
            let record = Record {
                rref: scope.record(describe.api_name.clone(), db::next_id(conn, "00T")?),
                revision: crm_core::Revision(1),
                name: task.subject.clone(),
                fields,
                created_at: now,
                modified_at: now,
            };
            db::insert_record(conn, &record)?;
            db::write_links(conn, &describe, &record)?;
            db::index_record(conn, &describe, &record)?;
            if let Some(related) = &task.related {
                db::insert_history(
                    conn,
                    related,
                    now,
                    self.actor(),
                    HistoryEntry::Task {
                        kind: TaskEvent::Created,
                        task: &record.rref,
                        subject: &record.name,
                    },
                )?;
            }
            Ok(task_item(&describe, &self.row(conn, &record)?))
        })
    }

    fn set_task_completed(&self, task: &RecordRef, completed: bool) -> CrmResult<TaskItem> {
        self.check_scope(task)?;
        let describe = self.task_describe()?.clone();
        if !describe.api_name.is(task.object.as_str()) {
            return Err(CrmError::NotFound(task.clone()));
        }
        let status = describe
            .status_field()
            .filter(|field| field.is_writable())
            .ok_or_else(|| CrmError::AccessDenied {
                object: describe.api_name.clone(),
                field: None,
            })?
            .clone();
        let now = self.store.now();
        self.write(|conn| {
            let current =
                db::load_record(conn, task)?.ok_or_else(|| CrmError::NotFound(task.clone()))?;
            let before = task_item(&describe, &self.row(conn, &current)?);
            if before.completed == completed {
                return Ok(before);
            }
            let target = if completed {
                status.picklist.iter().find(|o| o.closed)
            } else {
                status
                    .picklist
                    .iter()
                    .find(|o| o.default && !o.closed)
                    .or_else(|| status.picklist.iter().find(|o| !o.closed))
            }
            .ok_or_else(|| CrmError::Storage("The task status has no matching choice.".into()))?;
            let update = RecordUpdate::new(task.clone(), current.revision)
                .set(&status.api_name, FieldValue::Picklist(target.value.clone()));
            let merged = validate_update(&describe, &current, &update)?;
            let next = Record {
                revision: current.revision.next(),
                fields: merged,
                modified_at: now,
                ..current.clone()
            };
            if !db::update_record(conn, &next, current.revision)? {
                return Err(CrmError::StaleRevision {
                    record: task.clone(),
                    expected: current.revision,
                    actual: current.revision,
                });
            }
            let event = if completed {
                TaskEvent::Completed
            } else {
                TaskEvent::Reopened
            };
            for (_, parent) in db::link_targets(conn, task)? {
                db::insert_history(
                    conn,
                    &parent,
                    now,
                    self.actor(),
                    HistoryEntry::Task {
                        kind: event,
                        task,
                        subject: &next.name,
                    },
                )?;
            }
            Ok(task_item(&describe, &self.row(conn, &next)?))
        })
    }

    fn agenda(&self, today: NaiveDate) -> CrmResult<Agenda> {
        let scope = &self.metadata.profile.scope;
        let conn = self.store.lock()?;
        let mut agenda = Agenda {
            today: Some(today),
            ..Agenda::default()
        };
        if let Ok(describe) = self.task_describe() {
            let records = db::list_records(&conn, scope, &describe.api_name, usize::MAX >> 1)?;
            let horizon = today + Duration::days(UPCOMING_DAYS);
            for task in self.task_items(&conn, &records)? {
                match task.due {
                    _ if task.completed => {}
                    Some(due) if due < today => agenda.overdue.push(task),
                    Some(due) if due == today => agenda.due_today.push(task),
                    Some(due) if due <= horizon => agenda.upcoming.push(task),
                    _ => {}
                }
            }
            sort_tasks(&mut agenda.overdue);
            sort_tasks(&mut agenda.due_today);
            sort_tasks(&mut agenda.upcoming);
        }
        if let Ok(describe) = self.describe(&ObjectApiName::opportunity()) {
            let status = describe.status_field();
            let is_open = |record: &Record| {
                let Some(field) = status else { return true };
                record
                    .text(&field.api_name)
                    .and_then(|value| field.picklist_option(value))
                    .is_none_or(|option| !option.closed)
            };
            for record in db::recent_records(&conn, scope, &describe.api_name, 200)? {
                if agenda.recent_deals.len() >= RECENT_DEALS {
                    break;
                }
                if is_open(&record) {
                    agenda
                        .recent_deals
                        .push(db::to_row(&conn, &self.metadata, describe, &record)?);
                }
            }
        }
        Ok(agenda)
    }
}

/// A search result built only from readable fields.
fn search_hit(describe: &ObjectDescribe, row: &RecordRow) -> SearchHit {
    let account = if describe.api_name.is(ObjectApiName::ACCOUNT) {
        None
    } else {
        describe
            .reference_field_to(ObjectApiName::ACCOUNT)
            .and_then(|field| row.reference_label(&field.api_name))
            .cloned()
    };
    let detail = describe
        .highlights
        .iter()
        .filter_map(|api_name| describe.readable_field(api_name))
        .filter(|field| !field.field_type.is_reference())
        .map(|field| display_value(field, row.record.get(&field.api_name), None))
        .filter(|text| !text.is_empty())
        .take(2)
        .collect::<Vec<_>>();
    SearchHit {
        rref: row.record.rref.clone(),
        object_label: describe.label.clone(),
        title: row.record.name.clone(),
        account,
        detail: (!detail.is_empty()).then(|| detail.join(" · ")),
    }
}
