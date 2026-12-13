//! CRM Desktop core: records, metadata, validation, use cases, and the
//! provider contract. This crate has no UI, storage, or network dependencies.

pub mod dates;
pub mod error;
pub mod ids;
pub mod metadata;
pub mod provider;
pub mod record;
pub mod update;
pub mod usecases;
pub mod validation;
pub mod value;
pub mod view_model;

pub use error::{CrmError, CrmResult, FieldError, FieldErrorKind};
pub use ids::{ObjectApiName, OrgId, RecordId, RecordRef, Revision, Scope, UserId};
pub use metadata::{
    FieldDescribe, FieldType, LayoutSection, ObjectDescribe, OrgMetadata, OrgProfile,
    PicklistOption, ProfileKind, RelatedListDescribe,
};
pub use provider::{CrmProvider, ListQuery};
pub use record::{
    Activity, ActivityKind, Agenda, Note, Record, RecordDetail, RecordLabel, RecordRow,
    RelatedRows, SearchHit, TaskItem,
};
pub use update::{FieldChange, FieldEdit, NewNote, NewTask, RecordDraft, RecordUpdate};
pub use value::{CurrencyCode, FieldValue, Money};
