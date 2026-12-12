//! IDs shared across the orchestration, SO, and application boundaries.

use std::borrow::Borrow;
use std::fmt::{self, Display};
use std::ops::Deref;

use rusqlite::ToSql;
use rusqlite::types::{FromSql, FromSqlResult, ToSqlOutput, ValueRef};
use serde::{Deserialize, Serialize};

macro_rules! string_ids {
    ($($(#[$attr:meta])* $name:ident),+ $(,)?) => {
        $(
            $(#[$attr])*
            #[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
            #[serde(transparent)]
            pub struct $name(String);

            impl $name {
                /// Wraps an ID from a wire value or another text source.
                pub fn new(value: impl Into<String>) -> Self {
                    Self(value.into())
                }

                /// Borrows the ID as text.
                pub fn as_str(&self) -> &str {
                    self.0.as_str()
                }

                /// Returns the underlying string.
                pub fn into_string(self) -> String {
                    self.0
                }
            }

            impl Display for $name {
                fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str(self.as_str())
                }
            }

            impl From<String> for $name {
                fn from(value: String) -> Self {
                    Self::new(value)
                }
            }

            impl From<&str> for $name {
                fn from(value: &str) -> Self {
                    Self::new(value)
                }
            }

            impl From<$name> for String {
                fn from(value: $name) -> Self {
                    value.into_string()
                }
            }

            impl AsRef<str> for $name {
                fn as_ref(&self) -> &str {
                    self.as_str()
                }
            }

            impl Borrow<str> for $name {
                fn borrow(&self) -> &str {
                    self.as_str()
                }
            }

            impl Deref for $name {
                type Target = str;

                fn deref(&self) -> &Self::Target {
                    self.as_str()
                }
            }

            impl PartialEq<str> for $name {
                fn eq(&self, other: &str) -> bool {
                    self.as_str() == other
                }
            }

            impl PartialEq<&str> for $name {
                fn eq(&self, other: &&str) -> bool {
                    self.as_str() == *other
                }
            }

            impl PartialEq<String> for $name {
                fn eq(&self, other: &String) -> bool {
                    self.as_str() == other.as_str()
                }
            }

            impl PartialEq<$name> for str {
                fn eq(&self, other: &$name) -> bool {
                    self == other.as_str()
                }
            }

            impl PartialEq<$name> for &str {
                fn eq(&self, other: &$name) -> bool {
                    *self == other.as_str()
                }
            }

            impl PartialEq<$name> for String {
                fn eq(&self, other: &$name) -> bool {
                    self.as_str() == other.as_str()
                }
            }

            impl ToSql for $name {
                fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
                    self.0.to_sql()
                }
            }

            impl FromSql for $name {
                fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
                    String::column_result(value).map(Self)
                }
            }
        )+
    };
}

string_ids!(
    /// Sorcar orchestration run ID.
    RunId,
    /// Task ID within a sorcar orchestration run.
    ///
    /// QUAL-004: a run ID cannot be passed to a function expecting a task ID.
    ///
    /// ```compile_fail,E0308
    /// use sorcar_core::{RunId, TaskId};
    ///
    /// fn qual_004_takes_task_id(_: TaskId) {}
    /// qual_004_takes_task_id(RunId::new("run-1"));
    /// ```
    TaskId,
    /// Decision gate ID.
    GateId,
    /// Worker dispatch ID.
    DispatchId,
    /// Message ID, including a question or its reply.
    MessageId,
    /// Client-supplied idempotency request ID.
    RequestId,
    /// SO worker run ID.
    SoRunId,
    /// SO session ID.
    SoSessionId,
    /// SO event ID used for deduplication.
    SoEventId,
    /// Agent chat ID.
    ChatId,
    /// Terminal handle.
    TerminalHandle,
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qual_004_ids_serialize_as_bare_string() -> serde_json::Result<()> {
        fn round_trip<T>(value: T, expected: &str) -> serde_json::Result<()>
        where
            T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
        {
            let json = serde_json::to_string(&value)?;
            assert_eq!(json, expected);
            assert_eq!(serde_json::from_str::<T>(&json)?, value);
            Ok(())
        }

        round_trip(RunId::new("run-1"), r#""run-1""#)?;
        round_trip(TaskId::new("task-1"), r#""task-1""#)?;
        round_trip(GateId::new("gate-1"), r#""gate-1""#)?;
        round_trip(DispatchId::new("dispatch-1"), r#""dispatch-1""#)?;
        round_trip(MessageId::new("message-1"), r#""message-1""#)?;
        round_trip(RequestId::new("request-1"), r#""request-1""#)?;
        round_trip(SoRunId::new("so-1"), r#""so-1""#)?;
        round_trip(SoEventId::new("event-1"), r#""event-1""#)?;
        round_trip(SoSessionId::new("session-1"), r#""session-1""#)?;
        round_trip(ChatId::new("chat-1"), r#""chat-1""#)?;
        round_trip(TerminalHandle::new("terminal-1"), r#""terminal-1""#)?;
        Ok(())
    }
}
