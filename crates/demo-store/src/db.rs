//! Parameterized row access shared by seeding and provider operations. Every
//! function takes a connection (or open transaction) and an explicit scope.

use std::collections::BTreeMap;

use chrono::{DateTime, SecondsFormat, Utc};
use crm_core::metadata::{FieldType, ObjectDescribe, OrgMetadata};
use crm_core::record::{Activity, ActivityKind, Note, Record, RecordLabel, RecordRow};
use crm_core::view_model::display_value;
use crm_core::{CrmResult, FieldValue, ObjectApiName, RecordId, RecordRef, Revision, Scope};
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::error::{corrupt, storage};

pub(crate) fn timestamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Micros, true)
}

fn parse_timestamp(text: &str) -> CrmResult<DateTime<Utc>> {
    text.parse().map_err(|_| corrupt("timestamp"))
}

const RECORD_COLUMNS: &str =
    "object, record_id, revision, name, fields_json, created_at, modified_at";

fn record_from_row(scope: &Scope, row: &Row<'_>) -> rusqlite::Result<CrmResult<Record>> {
    let object: String = row.get(0)?;
    let id: String = row.get(1)?;
    let revision: i64 = row.get(2)?;
    let name: String = row.get(3)?;
    let fields_json: String = row.get(4)?;
    let created_at: String = row.get(5)?;
    let modified_at: String = row.get(6)?;
    Ok((|| {
        Ok(Record {
            rref: scope.record(ObjectApiName::new(object), RecordId::new(id)),
            revision: Revision(revision.max(0) as u64),
            name,
            fields: serde_json::from_str(&fields_json).map_err(|_| corrupt("record"))?,
            created_at: parse_timestamp(&created_at)?,
            modified_at: parse_timestamp(&modified_at)?,
        })
    })())
}

pub(crate) fn load_record(conn: &Connection, rref: &RecordRef) -> CrmResult<Option<Record>> {
    let sql = format!(
        "SELECT {RECORD_COLUMNS} FROM records
         WHERE org_id = ?1 AND user_id = ?2 AND object = ?3 AND record_id = ?4"
    );
    let mut stmt = conn.prepare_cached(&sql).map_err(storage)?;
    let scope = &rref.scope;
    stmt.query_row(
        params![
            scope.org.as_str(),
            scope.user.as_str(),
            rref.object.as_str(),
            rref.id.as_str()
        ],
        |row| record_from_row(scope, row),
    )
    .optional()
    .map_err(storage)?
    .transpose()
}

/// All records of an object, ordered by name.
pub(crate) fn list_records(
    conn: &Connection,
    scope: &Scope,
    object: &ObjectApiName,
    limit: usize,
) -> CrmResult<Vec<Record>> {
    let sql = format!(
        "SELECT {RECORD_COLUMNS} FROM records
         WHERE org_id = ?1 AND user_id = ?2 AND object = ?3
         ORDER BY name COLLATE NOCASE, record_id LIMIT ?4"
    );
    query_records(
        conn,
        scope,
        &sql,
        params![
            scope.org.as_str(),
            scope.user.as_str(),
            object.as_str(),
            limit as i64
        ],
    )
}

/// Records of an object, most recently changed first.
pub(crate) fn recent_records(
    conn: &Connection,
    scope: &Scope,
    object: &ObjectApiName,
    limit: usize,
) -> CrmResult<Vec<Record>> {
    let sql = format!(
        "SELECT {RECORD_COLUMNS} FROM records
         WHERE org_id = ?1 AND user_id = ?2 AND object = ?3
         ORDER BY modified_at DESC LIMIT ?4"
    );
    query_records(
        conn,
        scope,
        &sql,
        params![
            scope.org.as_str(),
            scope.user.as_str(),
            object.as_str(),
            limit as i64
        ],
    )
}

/// Records of `object` whose `field` points at `target`.
pub(crate) fn linked_records(
    conn: &Connection,
    target: &RecordRef,
    object: &ObjectApiName,
    field: Option<&str>,
    limit: usize,
) -> CrmResult<Vec<Record>> {
    let sql = "SELECT r.object, r.record_id, r.revision, r.name, r.fields_json, r.created_at, r.modified_at
         FROM record_links l
         JOIN records r ON r.org_id = l.org_id AND r.user_id = l.user_id
                       AND r.object = l.object AND r.record_id = l.record_id
         WHERE l.org_id = ?1 AND l.user_id = ?2 AND l.target_object = ?3 AND l.target_id = ?4
           AND l.object = ?5 AND (?6 IS NULL OR l.field = ?6)
         GROUP BY r.object, r.record_id
         ORDER BY r.modified_at DESC LIMIT ?7";
    let scope = &target.scope;
    query_records(
        conn,
        scope,
        sql,
        params![
            scope.org.as_str(),
            scope.user.as_str(),
            target.object.as_str(),
            target.id.as_str(),
            object.as_str(),
            field,
            limit as i64
        ],
    )
}

fn query_records(
    conn: &Connection,
    scope: &Scope,
    sql: &str,
    params: impl rusqlite::Params,
) -> CrmResult<Vec<Record>> {
    let mut stmt = conn.prepare_cached(sql).map_err(storage)?;
    let rows = stmt
        .query_map(params, |row| record_from_row(scope, row))
        .map_err(storage)?;
    let mut records = Vec::new();
    for row in rows {
        records.push(row.map_err(storage)??);
    }
    Ok(records)
}

pub(crate) fn insert_record(conn: &Connection, record: &Record) -> CrmResult<()> {
    let scope = &record.rref.scope;
    conn.prepare_cached(
        "INSERT INTO records (org_id, user_id, object, record_id, revision, name, fields_json, created_at, modified_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
    )
    .and_then(|mut stmt| {
        stmt.execute(params![
            scope.org.as_str(),
            scope.user.as_str(),
            record.rref.object.as_str(),
            record.rref.id.as_str(),
            record.revision.0 as i64,
            record.name,
            fields_json(record)?,
            timestamp(record.created_at),
            timestamp(record.modified_at),
        ])
    })
    .map_err(storage)?;
    Ok(())
}

/// Writes a new revision, guarded by the expected previous revision.
pub(crate) fn update_record(
    conn: &Connection,
    record: &Record,
    previous: Revision,
) -> CrmResult<bool> {
    let scope = &record.rref.scope;
    let changed = conn
        .prepare_cached(
            "UPDATE records SET revision = ?5, name = ?6, fields_json = ?7, modified_at = ?8
             WHERE org_id = ?1 AND user_id = ?2 AND object = ?3 AND record_id = ?4 AND revision = ?9",
        )
        .and_then(|mut stmt| {
            stmt.execute(params![
                scope.org.as_str(),
                scope.user.as_str(),
                record.rref.object.as_str(),
                record.rref.id.as_str(),
                record.revision.0 as i64,
                record.name,
                fields_json(record)?,
                timestamp(record.modified_at),
                previous.0 as i64,
            ])
        })
        .map_err(storage)?;
    Ok(changed == 1)
}

fn fields_json(record: &Record) -> rusqlite::Result<String> {
    serde_json::to_string(&record.fields)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
}

/// Finds which of `candidates` holds `id` in this scope.
pub(crate) fn find_target(
    conn: &Connection,
    scope: &Scope,
    candidates: &[ObjectApiName],
    id: &RecordId,
) -> CrmResult<Option<(ObjectApiName, String)>> {
    let mut stmt = conn
        .prepare_cached(
            "SELECT object, name FROM records WHERE org_id = ?1 AND user_id = ?2 AND record_id = ?3",
        )
        .map_err(storage)?;
    let rows = stmt
        .query_map(
            params![scope.org.as_str(), scope.user.as_str(), id.as_str()],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .map_err(storage)?;
    for row in rows {
        let (object, name) = row.map_err(storage)?;
        if candidates.iter().any(|c| c.is(&object)) {
            return Ok(Some((ObjectApiName::new(object), name)));
        }
    }
    Ok(None)
}

/// Rewrites the lookup index for a record from its reference field values.
pub(crate) fn write_links(
    conn: &Connection,
    describe: &ObjectDescribe,
    record: &Record,
) -> CrmResult<()> {
    let scope = &record.rref.scope;
    conn.prepare_cached(
        "DELETE FROM record_links WHERE org_id = ?1 AND user_id = ?2 AND object = ?3 AND record_id = ?4",
    )
    .and_then(|mut stmt| {
        stmt.execute(params![
            scope.org.as_str(),
            scope.user.as_str(),
            record.rref.object.as_str(),
            record.rref.id.as_str()
        ])
    })
    .map_err(storage)?;
    for field in &describe.fields {
        let FieldType::Reference { reference_to } = &field.field_type else {
            continue;
        };
        let Some(id) = record.reference(&field.api_name) else {
            continue;
        };
        let Some((target_object, _)) = find_target(conn, scope, reference_to, id)? else {
            continue;
        };
        conn.prepare_cached(
            "INSERT INTO record_links (org_id, user_id, object, record_id, field, target_object, target_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )
        .and_then(|mut stmt| {
            stmt.execute(params![
                scope.org.as_str(),
                scope.user.as_str(),
                record.rref.object.as_str(),
                record.rref.id.as_str(),
                field.api_name,
                target_object.as_str(),
                id.as_str()
            ])
        })
        .map_err(storage)?;
    }
    Ok(())
}

/// The targets of a record's lookup fields, readable or not. Used for
/// writing history onto parents; never returned to the UI directly.
pub(crate) fn link_targets(
    conn: &Connection,
    rref: &RecordRef,
) -> CrmResult<Vec<(String, RecordRef)>> {
    let scope = &rref.scope;
    let mut stmt = conn
        .prepare_cached(
            "SELECT field, target_object, target_id FROM record_links
             WHERE org_id = ?1 AND user_id = ?2 AND object = ?3 AND record_id = ?4 ORDER BY field",
        )
        .map_err(storage)?;
    let rows = stmt
        .query_map(
            params![
                scope.org.as_str(),
                scope.user.as_str(),
                rref.object.as_str(),
                rref.id.as_str()
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )
        .map_err(storage)?;
    let mut targets = Vec::new();
    for row in rows {
        let (field, object, id) = row.map_err(storage)?;
        targets.push((
            field,
            scope.record(ObjectApiName::new(object), RecordId::new(id)),
        ));
    }
    Ok(targets)
}

/// Resolves the names behind a record's readable lookup fields and redacts
/// fields the user may not read.
pub(crate) fn to_row(
    conn: &Connection,
    metadata: &OrgMetadata,
    describe: &ObjectDescribe,
    record: &Record,
) -> CrmResult<RecordRow> {
    let mut references = BTreeMap::new();
    for field in describe.readable_fields() {
        let FieldType::Reference { reference_to } = &field.field_type else {
            continue;
        };
        let Some(id) = record.reference(&field.api_name) else {
            continue;
        };
        // Only targets whose object the user can see are resolved.
        let visible: Vec<ObjectApiName> = reference_to
            .iter()
            .filter(|object| metadata.object(object).is_some())
            .cloned()
            .collect();
        if let Some((object, name)) = find_target(conn, &record.rref.scope, &visible, id)? {
            references.insert(
                field.api_name.clone(),
                RecordLabel {
                    rref: record.rref.scope.record(object, id.clone()),
                    name,
                },
            );
        }
    }
    Ok(RecordRow {
        record: record.redacted(describe),
        references,
    })
}

/// Replaces a record's search entry with its readable name and search fields.
pub(crate) fn index_record(
    conn: &Connection,
    describe: &ObjectDescribe,
    record: &Record,
) -> CrmResult<()> {
    unindex_record(conn, &record.rref)?;
    if !describe.searchable {
        return Ok(());
    }
    let body = describe
        .search_fields
        .iter()
        .filter_map(|api_name| describe.readable_field(api_name))
        .filter(|field| !field.field_type.is_reference())
        .map(|field| display_value(field, record.get(&field.api_name), None))
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(" \u{2022} ");
    let scope = &record.rref.scope;
    let doc_id: i64 = conn
        .prepare_cached(
            "INSERT INTO search_docs (org_id, user_id, object, record_id) VALUES (?1, ?2, ?3, ?4) RETURNING doc_id",
        )
        .and_then(|mut stmt| {
            stmt.query_row(
                params![
                    scope.org.as_str(),
                    scope.user.as_str(),
                    record.rref.object.as_str(),
                    record.rref.id.as_str()
                ],
                |row| row.get(0),
            )
        })
        .map_err(storage)?;
    conn.prepare_cached("INSERT INTO search_index (rowid, title, body) VALUES (?1, ?2, ?3)")
        .and_then(|mut stmt| stmt.execute(params![doc_id, record.name, body]))
        .map_err(storage)?;
    Ok(())
}

pub(crate) fn unindex_record(conn: &Connection, rref: &RecordRef) -> CrmResult<()> {
    let scope = &rref.scope;
    let doc_id: Option<i64> = conn
        .prepare_cached(
            "DELETE FROM search_docs WHERE org_id = ?1 AND user_id = ?2 AND object = ?3 AND record_id = ?4
             RETURNING doc_id",
        )
        .and_then(|mut stmt| {
            stmt.query_row(
                params![scope.org.as_str(), scope.user.as_str(), rref.object.as_str(), rref.id.as_str()],
                |row| row.get(0),
            )
            .optional()
        })
        .map_err(storage)?;
    if let Some(doc_id) = doc_id {
        conn.prepare_cached("DELETE FROM search_index WHERE rowid = ?1")
            .and_then(|mut stmt| stmt.execute(params![doc_id]))
            .map_err(storage)?;
    }
    Ok(())
}

pub(crate) fn clear_search_scope(conn: &Connection, scope: &Scope) -> CrmResult<()> {
    conn.execute(
        "DELETE FROM search_index WHERE rowid IN
           (SELECT doc_id FROM search_docs WHERE org_id = ?1 AND user_id = ?2)",
        params![scope.org.as_str(), scope.user.as_str()],
    )
    .map_err(storage)?;
    conn.execute(
        "DELETE FROM search_docs WHERE org_id = ?1 AND user_id = ?2",
        params![scope.org.as_str(), scope.user.as_str()],
    )
    .map_err(storage)?;
    Ok(())
}

/// Matching `(object, record_id)` pairs, best first.
pub(crate) fn search_ids(
    conn: &Connection,
    scope: &Scope,
    fts_query: &str,
    title_prefix: &str,
    limit: usize,
) -> CrmResult<Vec<(String, String)>> {
    let mut stmt = conn
        .prepare_cached(
            "SELECT d.object, d.record_id
             FROM search_index
             JOIN search_docs d ON d.doc_id = search_index.rowid
             WHERE search_index MATCH ?1 AND d.org_id = ?2 AND d.user_id = ?3
             ORDER BY (search_index.title LIKE ?4 ESCAPE '\\') DESC,
                      bm25(search_index, 10.0, 1.0),
                      search_index.title COLLATE NOCASE
             LIMIT ?5",
        )
        .map_err(storage)?;
    let rows = stmt
        .query_map(
            params![
                fts_query,
                scope.org.as_str(),
                scope.user.as_str(),
                title_prefix,
                limit as i64
            ],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .map_err(storage)?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(storage)
}

pub(crate) fn insert_note(conn: &Connection, note: &Note) -> CrmResult<()> {
    let scope = &note.parent.scope;
    conn.prepare_cached(
        "INSERT INTO notes (org_id, user_id, note_id, parent_object, parent_id, body, author, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )
    .and_then(|mut stmt| {
        stmt.execute(params![
            scope.org.as_str(),
            scope.user.as_str(),
            note.id.as_str(),
            note.parent.object.as_str(),
            note.parent.id.as_str(),
            note.body,
            note.author,
            timestamp(note.created_at),
        ])
    })
    .map_err(storage)?;
    Ok(())
}

pub(crate) fn notes_for(conn: &Connection, parent: &RecordRef) -> CrmResult<Vec<Note>> {
    let scope = &parent.scope;
    let mut stmt = conn
        .prepare_cached(
            "SELECT note_id, body, author, created_at FROM notes
             WHERE org_id = ?1 AND user_id = ?2 AND parent_object = ?3 AND parent_id = ?4
             ORDER BY created_at DESC",
        )
        .map_err(storage)?;
    let rows = stmt
        .query_map(
            params![
                scope.org.as_str(),
                scope.user.as_str(),
                parent.object.as_str(),
                parent.id.as_str()
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            },
        )
        .map_err(storage)?;
    let mut notes = Vec::new();
    for row in rows {
        let (id, body, author, created_at) = row.map_err(storage)?;
        notes.push(Note {
            id: RecordId::new(id),
            parent: parent.clone(),
            body,
            created_at: parse_timestamp(&created_at)?,
            author,
        });
    }
    Ok(notes)
}

/// A history entry to append to a record's timeline.
pub(crate) enum HistoryEntry<'a> {
    FieldChanged {
        field: &'a str,
        from: Option<String>,
        to: Option<String>,
    },
    Task {
        kind: TaskEvent,
        task: &'a RecordRef,
        subject: &'a str,
    },
}

#[derive(Clone, Copy)]
pub(crate) enum TaskEvent {
    Created,
    Completed,
    Reopened,
}

impl TaskEvent {
    fn as_str(self) -> &'static str {
        match self {
            Self::Created => "task_created",
            Self::Completed => "task_completed",
            Self::Reopened => "task_reopened",
        }
    }
}

pub(crate) fn insert_history(
    conn: &Connection,
    on: &RecordRef,
    at: DateTime<Utc>,
    actor: &str,
    entry: HistoryEntry<'_>,
) -> CrmResult<()> {
    let scope = &on.scope;
    let (kind, field, from, to, task_object, task_id, subject) = match entry {
        HistoryEntry::FieldChanged { field, from, to } => {
            ("field_changed", Some(field), from, to, None, None, None)
        }
        HistoryEntry::Task {
            kind,
            task,
            subject,
        } => (
            kind.as_str(),
            None,
            None,
            None,
            Some(task.object.as_str()),
            Some(task.id.as_str()),
            Some(subject),
        ),
    };
    conn.prepare_cached(
        "INSERT INTO history (org_id, user_id, object, record_id, at, actor, kind, field, from_text, to_text,
                              task_object, task_id, subject)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
    )
    .and_then(|mut stmt| {
        stmt.execute(params![
            scope.org.as_str(),
            scope.user.as_str(),
            on.object.as_str(),
            on.id.as_str(),
            timestamp(at),
            actor,
            kind,
            field,
            from,
            to,
            task_object,
            task_id,
            subject,
        ])
    })
    .map_err(storage)?;
    Ok(())
}

/// History for a record, with field changes filtered and relabelled by the
/// current metadata so restricted fields never appear.
pub(crate) fn history_for(
    conn: &Connection,
    metadata: &OrgMetadata,
    describe: &ObjectDescribe,
    rref: &RecordRef,
) -> CrmResult<Vec<Activity>> {
    let scope = &rref.scope;
    let mut stmt = conn
        .prepare_cached(
            "SELECT at, actor, kind, field, from_text, to_text, task_object, task_id, subject FROM history
             WHERE org_id = ?1 AND user_id = ?2 AND object = ?3 AND record_id = ?4
             ORDER BY at DESC, id DESC",
        )
        .map_err(storage)?;
    type HistoryRow = (
        String,
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    );
    let rows = stmt
        .query_map(
            params![
                scope.org.as_str(),
                scope.user.as_str(),
                rref.object.as_str(),
                rref.id.as_str()
            ],
            |row| -> rusqlite::Result<HistoryRow> {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                    row.get(8)?,
                ))
            },
        )
        .map_err(storage)?;
    let mut activity = Vec::new();
    for row in rows {
        let (at, actor, kind, field, from, to, task_object, task_id, subject) =
            row.map_err(storage)?;
        let kind = match kind.as_str() {
            "field_changed" => {
                let Some(field) = field.as_deref().and_then(|f| describe.readable_field(f)) else {
                    continue;
                };
                ActivityKind::FieldChanged {
                    field_label: field.label.clone(),
                    from,
                    to,
                }
            }
            "task_created" | "task_completed" | "task_reopened" => {
                let (Some(object), Some(id), Some(subject)) = (task_object, task_id, subject)
                else {
                    continue;
                };
                let object = ObjectApiName::new(object);
                if metadata.object(&object).is_none() {
                    continue;
                }
                let task = scope.record(object, RecordId::new(id));
                match kind.as_str() {
                    "task_created" => ActivityKind::TaskCreated { task, subject },
                    "task_completed" => ActivityKind::TaskCompleted { task, subject },
                    _ => ActivityKind::TaskReopened { task, subject },
                }
            }
            _ => continue,
        };
        activity.push(Activity {
            at: parse_timestamp(&at)?,
            actor,
            kind,
        });
    }
    Ok(activity)
}

/// A new opaque ID such as `00TD00000000012`.
pub(crate) fn next_id(conn: &Connection, prefix: &str) -> CrmResult<RecordId> {
    let value: i64 = conn
        .prepare_cached(
            "INSERT INTO id_sequence (name, value) VALUES (?1, 1)
             ON CONFLICT (name) DO UPDATE SET value = value + 1 RETURNING value",
        )
        .and_then(|mut stmt| stmt.query_row(params![prefix], |row| row.get(0)))
        .map_err(storage)?;
    Ok(RecordId::new(format!("{prefix}D{value:011}")))
}

/// Text for a value in history entries.
pub(crate) fn history_text(
    describe: &ObjectDescribe,
    api_name: &str,
    value: Option<&FieldValue>,
) -> Option<String> {
    let field = describe.field(api_name)?;
    let text = display_value(field, value, None);
    (!text.is_empty()).then_some(text)
}
