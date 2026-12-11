//! Starting a chat: the request, its translation to SO `spawn_agent` params, and start failures
//! (CHAT-001, CHAT-009, CHAT-019, ACCT-009).

use serde::{Deserialize, Serialize};
use so_core::Harness;
use so_core::proto::{self, SpawnParams};
use so_core::{Isolation, resolve_model_ref};

/// Everything the user chose when starting a chat.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatStartRequest {
    /// Workspace directory; becomes the run's cwd.
    pub workspace_path: String,
    /// Harness name, or `None` / `"auto"` to let SO routing pick.
    pub harness: Option<String>,
    /// A model ref such as `codex/gpt-6.1-sol/high`, or a plain model name.
    pub model_ref: Option<String>,
    /// Account pinned in the chat header (ACCT-009); `None` lets SO pick.
    pub account: Option<String>,
    /// The first message.
    pub prompt: String,
    /// Optional short label shown by SO.
    pub name: Option<String>,
}

/// The harness, model and effort a chat pins; each `None` is left to SO routing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pins {
    /// Harness name for the spawn.
    pub harness: Option<String>,
    /// Model name for the spawn.
    pub model: Option<String>,
    /// Effort for the spawn.
    pub effort: Option<String>,
}

/// True for `None` and `"auto"` (any case, surrounding space ignored).
pub fn is_auto(harness: Option<&str>) -> bool {
    harness.is_none_or(|h| h.trim().is_empty() || h.trim().eq_ignore_ascii_case("auto"))
}

/// Resolves harness and model ref into the pins of a spawn using SO's own ref parser
/// (`so_core::resolve_model_ref`), so `codex/gpt-6.1-sol/high` pins codex, gpt-6.1-sol, high.
///
/// A ref that SO would refuse (contradicting the chosen harness, malformed) is passed through
/// untouched: SO answers `INVALID_PARAMS` and no run is created (CHAT-009, SO's job).
pub fn resolve_pins(harness: Option<&str>, model_ref: Option<&str>) -> Pins {
    let model = model_ref.map(str::trim).filter(|m| !m.is_empty());
    let raw_harness = if is_auto(harness) {
        None
    } else {
        harness.map(|h| h.trim().to_string())
    };
    let passthrough = || Pins {
        harness: raw_harness.clone(),
        model: model.map(String::from),
        effort: None,
    };
    let parsed = match raw_harness.as_deref() {
        None => None,
        Some(h) => match h.parse::<Harness>() {
            Ok(h) => Some(h),
            Err(_) => return passthrough(),
        },
    };
    match resolve_model_ref(parsed, model, None) {
        Ok((h, m, e)) => Pins {
            harness: h.map(|h| h.to_string()),
            model: m,
            effort: e,
        },
        Err(_) => passthrough(),
    }
}

/// Builds the `spawn_agent` params of a chat: cwd = workspace path, isolation none and
/// prose_result true (CHAT-001); the pinned account is passed through (ACCT-009).
pub fn to_spawn_params(req: &ChatStartRequest) -> SpawnParams {
    let pins = resolve_pins(req.harness.as_deref(), req.model_ref.as_deref());
    SpawnParams {
        prompt: Some(req.prompt.clone()),
        harness: pins.harness,
        account: req.account.clone().filter(|a| !a.trim().is_empty()),
        model: pins.model,
        effort: pins.effort,
        cwd: Some(req.workspace_path.clone()),
        isolation: Some(Isolation::None),
        prose_result: true,
        name: req.name.clone().filter(|n| !n.trim().is_empty()),
        ..SpawnParams::default()
    }
}

/// Why a chat could not start, ready to show in the error banner (CHAT-019).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartFailure {
    /// Text to show; for SO errors this is SO's own message.
    pub message: String,
    /// JSON-RPC error code when SO answered.
    pub code: Option<i64>,
    /// Offer a link to the accounts view (no account is eligible).
    pub open_accounts: bool,
}

/// Turns an SO JSON-RPC error of `spawn_agent` into a start failure. `UNAVAILABLE`
/// (no eligible account) shows SO's message with an accounts link; other codes (for example
/// `INVALID_PARAMS`) show SO's message only. No run id is recorded either way.
pub fn start_failure_from_rpc(code: i64, message: &str) -> StartFailure {
    StartFailure {
        message: message.to_string(),
        code: Some(code),
        open_accounts: code == proto::UNAVAILABLE,
    }
}

/// The SO daemon is not running and could not be started.
pub fn start_failure_unreachable(socket_path: &str) -> StartFailure {
    StartFailure {
        message: format!(
            "SO is unreachable: the daemon is not running and could not be started (socket {socket_path})"
        ),
        code: None,
        open_accounts: false,
    }
}
