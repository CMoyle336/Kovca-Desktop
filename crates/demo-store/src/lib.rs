//! Local demo data for CRM Desktop: versioned fixtures, SQLite migrations,
//! parameterized queries, a full-text search index, and transactional writes
//! behind the [`crm_core::CrmProvider`] contract.

mod db;
mod error;
mod fixtures;
mod provider;
mod schema;
mod search;
mod store;

pub use error::StoreError;
pub use fixtures::{DemoOrg, Fixture, NoteFixture, ParentFixture, RecordFixture};
pub use provider::DemoProvider;
pub use schema::SCHEMA_VERSION;
pub use store::{Clock, DemoStore, demo_database_path};
