//! Forward-only schema migrations tracked with `PRAGMA user_version`.
//! Every table is scoped by `(org_id, user_id)` so orgs that reuse record IDs
//! never collide.

use rusqlite::Connection;

use crate::error::StoreError;

const MIGRATIONS: &[&str] = &[
    // 1: initial schema.
    r#"
    CREATE TABLE orgs (
        org_id TEXT NOT NULL,
        user_id TEXT NOT NULL,
        fixture_version INTEGER NOT NULL,
        metadata_json TEXT NOT NULL,
        seeded_at TEXT NOT NULL,
        PRIMARY KEY (org_id, user_id)
    );

    CREATE TABLE records (
        org_id TEXT NOT NULL,
        user_id TEXT NOT NULL,
        object TEXT NOT NULL,
        record_id TEXT NOT NULL,
        revision INTEGER NOT NULL,
        name TEXT NOT NULL,
        fields_json TEXT NOT NULL,
        created_at TEXT NOT NULL,
        modified_at TEXT NOT NULL,
        PRIMARY KEY (org_id, user_id, object, record_id)
    );
    CREATE INDEX records_by_modified ON records (org_id, user_id, object, modified_at DESC);
    CREATE INDEX records_by_id ON records (org_id, user_id, record_id);

    CREATE TABLE record_links (
        org_id TEXT NOT NULL,
        user_id TEXT NOT NULL,
        object TEXT NOT NULL,
        record_id TEXT NOT NULL,
        field TEXT NOT NULL,
        target_object TEXT NOT NULL,
        target_id TEXT NOT NULL,
        PRIMARY KEY (org_id, user_id, object, record_id, field)
    );
    CREATE INDEX record_links_by_target ON record_links (org_id, user_id, target_object, target_id);

    CREATE TABLE notes (
        org_id TEXT NOT NULL,
        user_id TEXT NOT NULL,
        note_id TEXT NOT NULL,
        parent_object TEXT NOT NULL,
        parent_id TEXT NOT NULL,
        body TEXT NOT NULL,
        author TEXT NOT NULL,
        created_at TEXT NOT NULL,
        PRIMARY KEY (org_id, user_id, note_id)
    );
    CREATE INDEX notes_by_parent ON notes (org_id, user_id, parent_object, parent_id, created_at);

    CREATE TABLE history (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        org_id TEXT NOT NULL,
        user_id TEXT NOT NULL,
        object TEXT NOT NULL,
        record_id TEXT NOT NULL,
        at TEXT NOT NULL,
        actor TEXT NOT NULL,
        kind TEXT NOT NULL,
        field TEXT,
        from_text TEXT,
        to_text TEXT,
        task_object TEXT,
        task_id TEXT,
        subject TEXT
    );
    CREATE INDEX history_by_record ON history (org_id, user_id, object, record_id, at);

    CREATE TABLE id_sequence (
        name TEXT PRIMARY KEY,
        value INTEGER NOT NULL
    );

    -- One row per searchable record; its rowid is the FTS rowid.
    CREATE TABLE search_docs (
        doc_id INTEGER PRIMARY KEY,
        org_id TEXT NOT NULL,
        user_id TEXT NOT NULL,
        object TEXT NOT NULL,
        record_id TEXT NOT NULL,
        UNIQUE (org_id, user_id, object, record_id)
    );

    -- Only readable values are ever written here.
    CREATE VIRTUAL TABLE search_index USING fts5 (
        title,
        body,
        tokenize = 'unicode61 remove_diacritics 2',
        prefix = '2 3'
    );
    "#,
];

pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

pub fn migrate(conn: &mut Connection) -> Result<(), StoreError> {
    let current: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if current > SCHEMA_VERSION {
        return Err(StoreError::NewerSchema {
            found: current,
            supported: SCHEMA_VERSION,
        });
    }
    for (index, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", index as i64 + 1)?;
        tx.commit()?;
        log::info!("demo store migrated to schema {}", index + 1);
    }
    Ok(())
}
