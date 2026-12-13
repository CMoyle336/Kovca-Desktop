use crm_core::CrmError;

/// Failures opening, migrating, or seeding the demo database.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("demo database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("couldn’t create the data directory: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid demo fixture: {0}")]
    Fixture(String),
    #[error(
        "the demo database was written by a newer version (schema {found}, supported {supported})"
    )]
    NewerSchema { found: i64, supported: i64 },
    #[error("unknown demo org “{0}”")]
    UnknownOrg(String),
}

/// Maps a storage failure to the provider error without leaking record data
/// into messages or logs.
pub(crate) fn storage(error: rusqlite::Error) -> CrmError {
    log::warn!("demo store operation failed: {}", sqlite_kind(&error));
    CrmError::Storage("The local database couldn’t complete the change.".into())
}

pub(crate) fn corrupt(what: &str) -> CrmError {
    log::warn!("demo store found unreadable {what}");
    CrmError::Storage(format!("The local database has an unreadable {what}."))
}

fn sqlite_kind(error: &rusqlite::Error) -> String {
    match error {
        rusqlite::Error::SqliteFailure(code, _) => format!("{:?}", code.code),
        other => format!("{:?}", std::mem::discriminant(other)),
    }
}
