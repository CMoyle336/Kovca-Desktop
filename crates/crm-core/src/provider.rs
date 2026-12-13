//! The provider contract: the only way the application reads or writes CRM
//! data. M0 ships a local demo provider; M1 adds a Salesforce provider behind
//! the same interface.
//!
//! Methods are synchronous and may block on I/O. Callers run them on a
//! background executor, never on the UI thread.

use std::sync::Arc;

use chrono::NaiveDate;

use crate::error::CrmResult;
use crate::ids::{ObjectApiName, RecordRef};
use crate::metadata::{OrgMetadata, OrgProfile};
use crate::record::{Agenda, Note, Record, RecordDetail, RecordRow, SearchHit, TaskItem};
use crate::update::{NewNote, NewTask, RecordUpdate};

/// Which records of an object to list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListQuery {
    pub object: ObjectApiName,
    pub limit: usize,
}

impl ListQuery {
    pub fn new(object: ObjectApiName) -> Self {
        Self { object, limit: 500 }
    }
}

pub trait CrmProvider: Send + Sync {
    fn profile(&self) -> &OrgProfile;

    /// Object descriptions, layouts, and field access for the current user.
    fn metadata(&self) -> CrmResult<Arc<OrgMetadata>>;

    fn list(&self, query: &ListQuery) -> CrmResult<Vec<RecordRow>>;

    /// Searches accounts, contacts, and opportunities by name and the
    /// readable search fields of each object.
    fn search(&self, text: &str, limit: usize) -> CrmResult<Vec<SearchHit>>;

    /// A record with its layout-ready fields, related lists, open tasks, and
    /// activity history.
    fn record_detail(&self, record: &RecordRef) -> CrmResult<RecordDetail>;

    /// Applies the changed fields if the record is still at `base_revision`.
    /// Either every change is committed or none is.
    fn apply_changes(&self, update: &RecordUpdate) -> CrmResult<Record>;

    fn add_note(&self, note: &NewNote) -> CrmResult<Note>;

    fn create_task(&self, task: &NewTask) -> CrmResult<TaskItem>;

    fn set_task_completed(&self, task: &RecordRef, completed: bool) -> CrmResult<TaskItem>;

    fn agenda(&self, today: NaiveDate) -> CrmResult<Agenda>;
}
