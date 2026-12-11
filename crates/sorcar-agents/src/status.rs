//! Chat status values and their mapping from SO run states (CHAT-008).

use serde::{Deserialize, Serialize};
use so_core::RunState;

/// What the chat header shows for the conversation as a whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatStatus {
    /// The run waits for an account slot.
    Queued,
    /// The agent is starting or running a turn.
    Working,
    /// The agent asked a question (or needs a decision) and waits for the user.
    Waiting,
    /// SO saw no progress and is nudging or escalating.
    Stalled,
    /// The run failed.
    Failed,
    /// The turn finished successfully; the chat can take a follow-up.
    Done,
    /// The user stopped the turn locally; nothing runs and queued cards stay unsent.
    Idle,
    /// The run was cancelled (for example by deleting the chat from another client).
    Cancelled,
}

impl ChatStatus {
    /// Maps an SO run state to a chat status.
    ///
    /// `queued→queued`, `starting|running→working`, `waiting→waiting`, `stalled→stalled`,
    /// `failed→failed`, `succeeded→done` (CHAT-008). The remaining SO states:
    /// `escalated→stalled` (SO escalates a stalled run, the user still needs to look),
    /// `pending_review→waiting` (the run awaits a human decision) and `cancelled→cancelled`.
    pub fn from_run_state(state: RunState) -> Self {
        match state {
            RunState::Queued => Self::Queued,
            RunState::Starting | RunState::Running => Self::Working,
            RunState::Waiting | RunState::PendingReview => Self::Waiting,
            RunState::Stalled | RunState::Escalated => Self::Stalled,
            RunState::Failed => Self::Failed,
            RunState::Succeeded => Self::Done,
            RunState::Cancelled => Self::Cancelled,
        }
    }

    /// Snake-case name, as stored and shown in history.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Stalled => "stalled",
            Self::Failed => "failed",
            Self::Done => "done",
            Self::Idle => "idle",
            Self::Cancelled => "cancelled",
        }
    }

    /// A turn is in flight: new messages queue instead of being sent as a follow-up.
    pub fn is_busy(self) -> bool {
        matches!(self, Self::Queued | Self::Working)
    }

    /// The run holds a live agent, so a message is delivered to it directly.
    pub fn is_live(self) -> bool {
        matches!(
            self,
            Self::Queued | Self::Working | Self::Waiting | Self::Stalled
        )
    }

    /// The turn is over; queued cards may flush (only after `Done`).
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Failed | Self::Done | Self::Idle | Self::Cancelled
        )
    }
}
