//! Stable identifiers. Every record reference is scoped by org and user so that
//! data from one organization or session can never be addressed from another.

use std::fmt;

use serde::{Deserialize, Serialize};

macro_rules! string_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            pub fn new(value: impl Into<String>) -> Self {
                Self(value.into())
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }
    };
}

string_id!(
    /// An organization identifier. Demo orgs use readable ids such as `alpha`.
    OrgId
);
string_id!(
    /// The user a session acts as inside an organization.
    UserId
);
string_id!(
    /// An opaque record identifier. Never parse meaning out of it.
    RecordId
);
string_id!(
    /// An object API name such as `Opportunity` or `Renewal__c`.
    ObjectApiName
);

impl ObjectApiName {
    pub const ACCOUNT: &'static str = "Account";
    pub const CONTACT: &'static str = "Contact";
    pub const OPPORTUNITY: &'static str = "Opportunity";
    pub const TASK: &'static str = "Task";

    pub fn account() -> Self {
        Self::new(Self::ACCOUNT)
    }

    pub fn contact() -> Self {
        Self::new(Self::CONTACT)
    }

    pub fn opportunity() -> Self {
        Self::new(Self::OPPORTUNITY)
    }

    pub fn task() -> Self {
        Self::new(Self::TASK)
    }

    pub fn is(&self, api_name: &str) -> bool {
        self.0 == api_name
    }
}

/// The org and user a piece of state belongs to.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Scope {
    pub org: OrgId,
    pub user: UserId,
}

impl Scope {
    pub fn new(org: impl Into<OrgId>, user: impl Into<UserId>) -> Self {
        Self {
            org: org.into(),
            user: user.into(),
        }
    }

    pub fn record(&self, object: impl Into<ObjectApiName>, id: impl Into<RecordId>) -> RecordRef {
        RecordRef {
            scope: self.clone(),
            object: object.into(),
            id: id.into(),
        }
    }
}

impl From<String> for OrgId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<String> for UserId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<String> for RecordId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<String> for ObjectApiName {
    fn from(value: String) -> Self {
        Self(value)
    }
}

/// A stable reference to one record: org, user, object API name, and opaque id.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RecordRef {
    pub scope: Scope,
    pub object: ObjectApiName,
    pub id: RecordId,
}

impl RecordRef {
    /// A compact key that is unique across orgs, users, and objects. Used for
    /// UI element identity and persisted layouts, never shown to people.
    pub fn key(&self) -> String {
        format!(
            "{}/{}/{}/{}",
            self.scope.org, self.scope.user, self.object, self.id
        )
    }

    pub fn is_in(&self, scope: &Scope) -> bool {
        &self.scope == scope
    }
}

impl fmt::Display for RecordRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.object, self.id)
    }
}

/// A monotonically increasing record version used for optimistic concurrency.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Revision(pub u64);

impl Revision {
    pub fn next(self) -> Self {
        Self(self.0 + 1)
    }
}

impl fmt::Display for Revision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "r{}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_record_id_in_two_orgs_is_two_references() {
        let alpha = Scope::new("alpha", "u1").record("Opportunity", "006A");
        let beta = Scope::new("beta", "u1").record("Opportunity", "006A");
        assert_ne!(alpha, beta);
        assert_ne!(alpha.key(), beta.key());
    }
}
