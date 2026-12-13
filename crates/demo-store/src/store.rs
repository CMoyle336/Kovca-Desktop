//! The demo database: one SQLite file shared by every demo org, with all
//! rows scoped by org and user.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration as StdDuration;

use chrono::{DateTime, Duration, Local, NaiveDate, Utc};
use crm_core::metadata::OrgMetadata;
use crm_core::record::{Note, Record};
use crm_core::{CrmError, CrmResult, FieldValue, Revision};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use crate::db;
use crate::error::StoreError;
use crate::fixtures::{Fixture, fixture_value, relative_instant};
use crate::provider::DemoProvider;
use crate::schema;

/// Source of the current time. Tests pin it; the app uses the system clock.
pub type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

/// The demo database file under an app data directory.
pub fn demo_database_path(data_dir: &Path) -> PathBuf {
    data_dir.join("demo").join("demo.sqlite3")
}

/// A handle to the demo database. Cheap to clone; all clones share one
/// connection guarded by a mutex. Callers run operations off the UI thread.
#[derive(Clone)]
pub struct DemoStore {
    inner: Arc<Inner>,
}

struct Inner {
    conn: Mutex<Connection>,
    clock: Clock,
    failing_writes: AtomicU32,
}

impl DemoStore {
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        Self::open_with_clock(path, Arc::new(Utc::now))
    }

    pub fn open_with_clock(path: &Path, clock: Clock) -> Result<Self, StoreError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        Self::from_connection(conn, clock)
    }

    pub fn open_in_memory(clock: Clock) -> Result<Self, StoreError> {
        Self::from_connection(Connection::open_in_memory()?, clock)
    }

    fn from_connection(mut conn: Connection, clock: Clock) -> Result<Self, StoreError> {
        conn.busy_timeout(StdDuration::from_secs(5))?;
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.set_prepared_statement_cache_capacity(64);
        schema::migrate(&mut conn)?;
        Ok(Self {
            inner: Arc::new(Inner {
                conn: Mutex::new(conn),
                clock,
                failing_writes: AtomicU32::new(0),
            }),
        })
    }

    pub fn now(&self) -> DateTime<Utc> {
        (self.inner.clock)()
    }

    /// The user's calendar date.
    pub fn today(&self) -> NaiveDate {
        self.now().with_timezone(&Local).date_naive()
    }

    /// Makes the next `count` write operations fail before committing. Used by
    /// tests and the demo's failure-recovery walkthrough.
    pub fn fail_next_writes(&self, count: u32) {
        self.inner.failing_writes.store(count, Ordering::SeqCst);
    }

    pub(crate) fn take_injected_failure(&self) -> CrmResult<()> {
        let take = self
            .inner
            .failing_writes
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
        match take {
            Ok(_) => Err(CrmError::Storage(
                "Simulated storage failure (demo). Nothing was saved.".into(),
            )),
            Err(_) => Ok(()),
        }
    }

    pub(crate) fn lock(&self) -> CrmResult<MutexGuard<'_, Connection>> {
        self.inner
            .conn
            .lock()
            .map_err(|_| CrmError::Storage("The local database is unavailable.".into()))
    }

    /// Installs an org: refreshes its metadata from the fixture and seeds its
    /// records the first time. Safe to call on every launch.
    pub fn install(&self, fixture: &Fixture) -> Result<DemoProvider, StoreError> {
        let now = self.now();
        let today = self.today();
        let scope = fixture.scope().clone();
        let metadata_json = serde_json::to_string(&fixture.metadata)
            .map_err(|e| StoreError::Fixture(e.to_string()))?;

        let mut conn = self
            .inner
            .conn
            .lock()
            .map_err(|_| StoreError::Fixture("database lock poisoned".into()))?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing: Option<String> = tx
            .query_row(
                "SELECT metadata_json FROM orgs WHERE org_id = ?1 AND user_id = ?2",
                params![scope.org.as_str(), scope.user.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        match existing {
            None => {
                seed(&tx, fixture, now, today)?;
                tx.execute(
                    "INSERT INTO orgs (org_id, user_id, fixture_version, metadata_json, seeded_at)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        scope.org.as_str(),
                        scope.user.as_str(),
                        fixture.version,
                        metadata_json,
                        db::timestamp(now)
                    ],
                )?;
                log::info!("seeded demo org {}", scope.org);
            }
            Some(stored) if stored != metadata_json => {
                // Metadata changed (e.g. a fixture label or field access). Keep
                // user data, adopt the new describe, and rebuild the search
                // index so it reflects current field access.
                tx.execute(
                    "UPDATE orgs SET fixture_version = ?3, metadata_json = ?4 WHERE org_id = ?1 AND user_id = ?2",
                    params![scope.org.as_str(), scope.user.as_str(), fixture.version, metadata_json],
                )?;
                reindex(&tx, &fixture.metadata).map_err(crm_to_store)?;
                log::info!("refreshed metadata for demo org {}", scope.org);
            }
            Some(_) => {}
        }
        tx.commit()?;
        drop(conn);
        Ok(DemoProvider::new(
            self.clone(),
            Arc::new(fixture.metadata.clone()),
        ))
    }
}

fn crm_to_store(error: CrmError) -> StoreError {
    StoreError::Fixture(error.to_string())
}

fn seed(
    conn: &Connection,
    fixture: &Fixture,
    now: DateTime<Utc>,
    today: NaiveDate,
) -> Result<(), StoreError> {
    let metadata = &fixture.metadata;
    let scope = fixture.scope();
    let currency = &metadata.profile.default_currency;
    let mut seeded = Vec::with_capacity(fixture.records.len());
    for item in &fixture.records {
        let describe = metadata.object(&item.object).ok_or_else(|| {
            StoreError::Fixture(format!(
                "record {} uses unknown object {}",
                item.id, item.object
            ))
        })?;
        let mut fields = std::collections::BTreeMap::new();
        for (api_name, raw) in &item.fields {
            if raw.is_null() {
                continue;
            }
            fields.insert(
                api_name.clone(),
                fixture_value(describe, api_name, raw, today, currency)?,
            );
        }
        let name = match fields.get(&describe.name_field) {
            Some(FieldValue::Text(name)) => name.clone(),
            _ => {
                return Err(StoreError::Fixture(format!(
                    "record {} has no {}",
                    item.id, describe.name_field
                )));
            }
        };
        let modified_at = relative_instant(item.modified.as_deref(), now);
        let record = Record {
            rref: scope.record(item.object.clone(), item.id.clone()),
            revision: Revision(1),
            name,
            fields,
            created_at: modified_at - Duration::days(30),
            modified_at,
        };
        db::insert_record(conn, &record).map_err(crm_to_store)?;
        seeded.push((describe.clone(), record));
    }
    // Links resolve against every seeded record, so they are written after all inserts.
    for (describe, record) in &seeded {
        db::write_links(conn, describe, record).map_err(crm_to_store)?;
        db::index_record(conn, describe, record).map_err(crm_to_store)?;
    }
    for item in &fixture.notes {
        let note = Note {
            id: item.id.clone(),
            parent: scope.record(item.parent.object.clone(), item.parent.id.clone()),
            body: item.body.clone(),
            created_at: relative_instant(Some(&item.created), now),
            author: metadata.profile.user_name.clone(),
        };
        if db::load_record(conn, &note.parent)
            .map_err(crm_to_store)?
            .is_none()
        {
            return Err(StoreError::Fixture(format!(
                "note {} has a missing parent",
                item.id
            )));
        }
        db::insert_note(conn, &note).map_err(crm_to_store)?;
    }
    Ok(())
}

fn reindex(conn: &Connection, metadata: &OrgMetadata) -> CrmResult<()> {
    let scope = &metadata.profile.scope;
    db::clear_search_scope(conn, scope)?;
    for describe in metadata.objects() {
        for record in db::list_records(conn, scope, &describe.api_name, usize::MAX >> 1)? {
            db::index_record(conn, describe, &record)?;
        }
    }
    Ok(())
}
