//! Typed SO calls. Thin: each one is a single JSON-RPC request with `so_core::proto` types.
//!
//! Everything but [`SoConnection::spawn`] goes over the Operator connection.

use so_core::proto::{
    AcceptParams, AcceptResult, AccountAddParams, AccountFlagParams, AccountLoginRef,
    AccountLoginStart, AccountLoginStatus, AccountNameParams, AccountRemoveParams,
    AccountRemoveResult, AccountView, AccountsListResult, AckResult, EmptyParams, GetRunParams,
    HarnessesView, ListHarnessesParams, ListRunsParams, ListRunsResult, METHOD_ACCEPT_RUN,
    METHOD_ACCOUNT_ADD, METHOD_ACCOUNT_DISABLE, METHOD_ACCOUNT_ENABLE, METHOD_ACCOUNT_FLAG,
    METHOD_ACCOUNT_LIST, METHOD_ACCOUNT_LOGIN_CANCEL, METHOD_ACCOUNT_LOGIN_POLL,
    METHOD_ACCOUNT_LOGIN_START, METHOD_ACCOUNT_REMOVE, METHOD_CANCEL_AGENT, METHOD_GET_RUN,
    METHOD_LIST_HARNESSES, METHOD_LIST_RUNS, METHOD_READ_MESSAGES, METHOD_REJECT_RUN, METHOD_ROUTE,
    METHOD_SEND_MESSAGE, METHOD_SPAWN_AGENT, METHOD_STATUS, ReadMessagesResult, RejectParams,
    RouteParams, RouteResult, RunRef, RunView, SendMessageParams, SpawnParams, SpawnResult,
    StatusResult,
};

use crate::connection::Role::{Operator, Session};
use crate::{SoConnection, SoError};

impl SoConnection {
    /// Live driver commands are single-use. Never retry on connection loss.
    pub async fn native_control(
        &self,
        command: so_core::proto::NativeControl,
    ) -> Result<(), SoError> {
        self.rpc(
            Operator,
            so_core::proto::METHOD_NATIVE_CONTROL,
            &command,
            false,
        )
        .await
    }

    /// Daemon status (pid, version, uptime, active runs).
    pub async fn status(&self) -> Result<StatusResult, SoError> {
        self.rpc(Operator, METHOD_STATUS, &EmptyParams {}, true)
            .await
    }

    /// Harnesses, accounts and routing choices; `free_models` adds the free-model catalog.
    pub async fn list_harnesses(&self, free_models: bool) -> Result<HarnessesView, SoError> {
        let p = ListHarnessesParams { free_models };
        self.rpc(Operator, METHOD_LIST_HARNESSES, &p, true).await
    }

    /// Asks the router which harness/account/model would take `prompt`.
    pub async fn route(&self, prompt: impl Into<String>) -> Result<RouteResult, SoError> {
        self.route_with(RouteParams {
            prompt: prompt.into(),
            ..RouteParams::default()
        })
        .await
    }

    /// [`SoConnection::route`] with every routing parameter.
    pub async fn route_with(&self, params: RouteParams) -> Result<RouteResult, SoError> {
        self.rpc(Operator, METHOD_ROUTE, &params, true).await
    }

    /// Starts a run. Uses the session connection: Operator connections cannot spawn.
    pub async fn spawn(&self, params: SpawnParams) -> Result<SpawnResult, SoError> {
        self.rpc(Session, METHOD_SPAWN_AGENT, &params, false).await
    }

    /// Sends a message to a run (as `operator`).
    pub async fn send_message(&self, params: SendMessageParams) -> Result<AckResult, SoError> {
        self.rpc(Operator, METHOD_SEND_MESSAGE, &params, false)
            .await
    }

    /// Cancels a run (id or unique prefix) and returns its final view.
    pub async fn cancel(&self, run: &str) -> Result<RunView, SoError> {
        let p = RunRef { run: run.into() };
        self.rpc(Operator, METHOD_CANCEL_AGENT, &p, true).await
    }

    /// One run's full view, optionally with its diff.
    pub async fn get_run(&self, params: GetRunParams) -> Result<RunView, SoError> {
        self.rpc(Operator, METHOD_GET_RUN, &params, true).await
    }

    /// Messages addressed to a run.
    pub async fn read_messages(&self, run: &str) -> Result<ReadMessagesResult, SoError> {
        let p = RunRef { run: run.into() };
        self.rpc(Operator, METHOD_READ_MESSAGES, &p, false).await
    }

    /// Accepts (optionally merging) a run that is in review.
    pub async fn accept(&self, params: AcceptParams) -> Result<AcceptResult, SoError> {
        self.rpc(Operator, METHOD_ACCEPT_RUN, &params, false).await
    }

    /// Rejects a run in review with feedback.
    pub async fn reject(&self, params: RejectParams) -> Result<AckResult, SoError> {
        self.rpc(Operator, METHOD_REJECT_RUN, &params, false).await
    }

    /// Persisted runs, filtered and keyset-paginated (newest first).
    pub async fn list_runs(&self, params: ListRunsParams) -> Result<ListRunsResult, SoError> {
        self.rpc(Operator, METHOD_LIST_RUNS, &params, true).await
    }

    /// All accounts with sign-in state, cap and `active_runs`.
    pub async fn account_list(&self) -> Result<AccountsListResult, SoError> {
        self.rpc(Operator, METHOD_ACCOUNT_LIST, &EmptyParams {}, true)
            .await
    }

    /// Adds an account.
    pub async fn account_add(&self, params: AccountAddParams) -> Result<AccountView, SoError> {
        self.rpc(Operator, METHOD_ACCOUNT_ADD, &params, false).await
    }

    /// Enables an account for routing.
    pub async fn account_enable(&self, name: &str) -> Result<AccountView, SoError> {
        let p = AccountNameParams { name: name.into() };
        self.rpc(Operator, METHOD_ACCOUNT_ENABLE, &p, true).await
    }

    /// Disables an account for routing.
    pub async fn account_disable(&self, name: &str) -> Result<AccountView, SoError> {
        let p = AccountNameParams { name: name.into() };
        self.rpc(Operator, METHOD_ACCOUNT_DISABLE, &p, true).await
    }

    /// Flags (cools down) an account.
    pub async fn account_flag(&self, params: AccountFlagParams) -> Result<AccountView, SoError> {
        self.rpc(Operator, METHOD_ACCOUNT_FLAG, &params, false)
            .await
    }

    /// Removes an account; `purge` also deletes its credential home.
    pub async fn account_remove(
        &self,
        name: &str,
        purge: bool,
    ) -> Result<AccountRemoveResult, SoError> {
        let p = AccountRemoveParams {
            name: name.into(),
            purge,
        };
        self.rpc(Operator, METHOD_ACCOUNT_REMOVE, &p, false).await
    }

    /// Starts a sign-in for an account.
    pub async fn account_login_start(&self, name: &str) -> Result<AccountLoginStart, SoError> {
        let p = AccountNameParams { name: name.into() };
        self.rpc(Operator, METHOD_ACCOUNT_LOGIN_START, &p, false)
            .await
    }

    /// Polls a sign-in started with [`SoConnection::account_login_start`].
    pub async fn account_login_poll(&self, login_id: &str) -> Result<AccountLoginStatus, SoError> {
        let p = AccountLoginRef {
            login_id: login_id.into(),
        };
        self.rpc(Operator, METHOD_ACCOUNT_LOGIN_POLL, &p, true)
            .await
    }

    /// Cancels a sign-in.
    pub async fn account_login_cancel(
        &self,
        login_id: &str,
    ) -> Result<AccountLoginStatus, SoError> {
        let p = AccountLoginRef {
            login_id: login_id.into(),
        };
        self.rpc(Operator, METHOD_ACCOUNT_LOGIN_CANCEL, &p, true)
            .await
    }
}
impl SoConnection {
    /// Forward the SO mesh_machines contract on the operator connection.
    pub async fn settings_mesh_machines(
        &self,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, SoError> {
        self.rpc(
            Operator,
            so_core::proto::METHOD_MESH_MACHINES,
            &params,
            false,
        )
        .await
    }
    /// Forward the SO mesh_invite contract on the operator connection.
    pub async fn settings_mesh_invite(
        &self,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, SoError> {
        self.rpc(Operator, so_core::proto::METHOD_MESH_INVITE, &params, false)
            .await
    }
    /// Forward the SO mesh_join contract on the operator connection.
    pub async fn settings_mesh_join(
        &self,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, SoError> {
        self.rpc(Operator, so_core::proto::METHOD_MESH_JOIN, &params, false)
            .await
    }
    /// Forward the SO machine_set contract on the operator connection.
    pub async fn settings_machine_set(
        &self,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, SoError> {
        self.rpc(Operator, so_core::proto::METHOD_MACHINE_SET, &params, false)
            .await
    }
    /// Forward the SO levels_get contract on the operator connection.
    pub async fn settings_levels_get(
        &self,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, SoError> {
        self.rpc(Operator, so_core::proto::METHOD_LEVELS_GET, &params, false)
            .await
    }
    /// Forward the SO levels_put contract on the operator connection.
    pub async fn settings_levels_put(
        &self,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, SoError> {
        self.rpc(Operator, so_core::proto::METHOD_LEVELS_PUT, &params, false)
            .await
    }
}

impl SoConnection {
    /// System One configuration with no credentials.
    pub async fn provider(&self) -> Result<serde_json::Value, SoError> {
        self.rpc(
            Operator,
            so_core::proto::METHOD_SYSTEM_ONE_GET,
            &EmptyParams {},
            true,
        )
        .await
    }
    /// The patch has a redacted Debug implementation. Return only the public projection.
    pub async fn save_provider(
        &self,
        patch: so_core::proto::SystemOnePatch,
    ) -> Result<serde_json::Value, SoError> {
        let result: so_core::proto::SystemOneView = self
            .rpc(
                Operator,
                so_core::proto::METHOD_SYSTEM_ONE_SET,
                &patch,
                false,
            )
            .await?;
        Ok(serde_json::json!(result))
    }
}

impl SoConnection {
    /// Move only to the connected supervisor. The desktop never requests a forced takeover.
    pub async fn move_here(
        &self,
        name: String,
    ) -> Result<so_core::proto::MeshAccountMoveResult, SoError> {
        use so_core::proto::{
            METHOD_MESH_ACCOUNT_MOVE, METHOD_MESH_MACHINES, MachineRow, MeshAccountMove,
            UNAVAILABLE,
        };
        let rows: Vec<MachineRow> = self
            .rpc(Operator, METHOD_MESH_MACHINES, &EmptyParams {}, true)
            .await?;
        let machine = rows
            .into_iter()
            .find(|r| r.is_self)
            .ok_or_else(|| SoError::rpc(UNAVAILABLE, "not_joined"))?
            .name;
        self.rpc(
            Operator,
            METHOD_MESH_ACCOUNT_MOVE,
            &MeshAccountMove {
                name,
                machine,
                force: false,
                verified_fencing: false,
            },
            false,
        )
        .await
    }
}
