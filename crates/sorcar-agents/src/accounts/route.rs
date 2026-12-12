//! The route preview a user sees before dispatching (ACCT-011): SO's `route` answer reduced to
//! harness, account, model, rationale and the alternatives. SO's `route` creates no run.

use serde::{Deserialize, Serialize};
use so_core::Harness;
use so_core::proto::RouteResult;

/// Another choice SO considered, in routing order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteChoice {
    /// SO's id of the choice (`harness/model/effort`).
    pub choice_id: String,
    /// The account it would run on, when SO named one.
    pub account: Option<String>,
}

/// What SO would pick for a task prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutePreview {
    /// Chosen harness.
    pub harness: Harness,
    /// Chosen account.
    pub account: String,
    /// Chosen model.
    pub model: String,
    /// Chosen effort, when the choice has one.
    pub effort: Option<String>,
    /// SO's explanation of the choice.
    pub rationale: String,
    /// Other choices, in routing order.
    pub alternatives: Vec<RouteChoice>,
}

impl From<RouteResult> for RoutePreview {
    fn from(r: RouteResult) -> Self {
        Self {
            harness: r.harness,
            account: r.account,
            model: r.model,
            effort: r.effort,
            rationale: r.rationale,
            alternatives: r
                .alternatives
                .into_iter()
                .map(|a| RouteChoice {
                    choice_id: a.choice_id,
                    account: a.account,
                })
                .collect(),
        }
    }
}
