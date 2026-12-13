//! `account.*` and `so.status` handlers.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Value, json};
use so_core::Harness;
use so_core::proto::{AccountLoginMode, AccountLoginState, SignInState};
use sorcar_agents::accounts::{ImportableLogin, SignInProgress};
use sorcar_rpc::{CallContext, ErrorCode, Registry, RpcError};

use crate::errors::{
    CONFIRMATION_MISMATCH, account_error, domain_error, invalid_argument, so_error,
};
use crate::params::Params;
use crate::route;
use crate::state::{Shared, publish_account, to_json};

pub(crate) fn register(reg: &mut Registry, shared: &Arc<Shared>) -> Result<(), RpcError> {
    register_settings(reg, shared)?;
    route(
        reg,
        shared,
        "account.moveHere",
        |shared, _, params| async move {
            let name = Params::new(params)?.str("account")?;
            to_json(
                &shared
                    .accounts()
                    .await?
                    .connection()
                    .move_here(name)
                    .await
                    .map_err(|e| so_error(&e))?,
            )
        },
    )?;
    route(reg, shared, "account.list", list)?;
    route(reg, shared, "account.add", add)?;
    route(reg, shared, "account.login", login)?;
    route(reg, shared, "account.loginPoll", login_poll)?;
    route(reg, shared, "account.loginCancel", login_cancel)?;
    route(reg, shared, "account.enable", enable)?;
    route(reg, shared, "account.disable", disable)?;
    route(reg, shared, "account.remove", remove)?;
    route(reg, shared, "account.flag", flag)?;
    route(reg, shared, "account.routePreview", route_preview)?;
    route(reg, shared, "account.importScan", import_scan)?;
    route(reg, shared, "account.import", import)?;
    route(reg, shared, "so.status", so_status)
}

fn parse_harness(name: &str) -> Result<Harness, RpcError> {
    name.parse()
        .map_err(|_| invalid_argument(format!("unknown harness `{name}`")))
}

async fn list(shared: Arc<Shared>, _ctx: CallContext, params: Value) -> Result<Value, RpcError> {
    let p = Params::new(params)?;
    let harness = p.opt_str("harness")?;
    let mut view = shared
        .accounts()
        .await?
        .accounts()
        .await
        .map_err(|e| account_error(&e))?;
    let suggested = if p.flag("suggestions")? {
        let names = view
            .rows
            .iter()
            .map(|row| row.name.clone())
            .collect::<Vec<_>>();
        let path = shared.account_options.path_var.clone();
        Some(
            tokio::task::spawn_blocking(move || suggestions(&names, path.as_deref()))
                .await
                .map_err(|_| RpcError::new(ErrorCode::Internal, "cannot suggest account names"))?,
        )
    } else {
        None
    };
    if let Some(h) = harness {
        view.rows
            .retain(|r| r.harness.to_string().eq_ignore_ascii_case(h.trim()));
    }
    let mut result = to_json(&view)?;
    if let Some(names) = suggested {
        result["suggestions"] = names;
    }
    Ok(result)
}

fn suggestions(names: &[String], path: Option<&std::ffi::OsStr>) -> Value {
    use sorcar_agents::accounts::{next_account_name, shadows_command};
    let existing = names.iter().map(String::as_str).collect::<Vec<_>>();
    let mut names = json!({});
    for harness in [
        Harness::Codex,
        Harness::Claude,
        Harness::Agy,
        Harness::Opencode,
    ] {
        names[harness.as_str()] = json!(next_account_name(harness, &existing, &|name| path
            .is_some_and(|p| shadows_command(name, p, &std::path::Path::is_file))));
    }
    names
}

async fn add(shared: Arc<Shared>, ctx: CallContext, params: Value) -> Result<Value, RpcError> {
    let p = Params::new(params)?;
    let harness = parse_harness(&p.str("harness")?)?;
    let row = shared
        .accounts()
        .await?
        .add(harness, p.opt_str("account")?, p.opt_str("home")?)
        .await
        .map_err(|e| account_error(&e))?;
    publish_account(&ctx, "added", &row.name);
    to_json(&row)
}

/// Starts a sign-in. The reply names the login (`loginId`), how it runs (`mode`), the URL if
/// SO already saw one and, in manual mode, the `terminal` command to run.
async fn login(shared: Arc<Shared>, ctx: CallContext, params: Value) -> Result<Value, RpcError> {
    let p = Params::new(params)?;
    let account = p.str("account")?;
    let sign_in = shared
        .accounts()
        .await?
        .sign_in(&account)
        .await
        .map_err(|e| account_error(&e))?;
    let reply = json!({
        "loginId": sign_in.login_id(),
        "account": account,
        "mode": to_json(&sign_in.mode())?,
        "url": sign_in.url(),
        "terminal": to_json(&sign_in.terminal_request())?,
    });
    shared
        .sign_ins()
        .insert(sign_in.login_id().to_string(), sign_in);
    publish_account(&ctx, "loginStarted", &account);
    Ok(reply)
}

/// A login is over once SO's own process ended, or (manual mode) the account signed in.
fn login_done(p: &SignInProgress) -> bool {
    match p.state {
        AccountLoginState::Running => {
            p.mode == AccountLoginMode::Manual && p.signed_in == Some(SignInState::SignedIn)
        }
        _ => true,
    }
}

fn unknown_login(id: &str) -> RpcError {
    RpcError::new(ErrorCode::NotFound, format!("unknown sign-in {id}"))
}

async fn login_poll(
    shared: Arc<Shared>,
    ctx: CallContext,
    params: Value,
) -> Result<Value, RpcError> {
    let id = Params::new(params)?.str("loginId")?;
    let sign_in = shared
        .sign_ins()
        .get(&id)
        .cloned()
        .ok_or_else(|| unknown_login(&id))?;
    let progress = sign_in.poll().await.map_err(|e| so_error(&e))?;
    let done = login_done(&progress);
    if done {
        shared.sign_ins().remove(&id);
        publish_account(&ctx, "updated", sign_in.account());
    }
    let mut reply = to_json(&progress)?;
    reply["loginId"] = json!(id);
    reply["done"] = json!(done);
    Ok(reply)
}

async fn login_cancel(
    shared: Arc<Shared>,
    ctx: CallContext,
    params: Value,
) -> Result<Value, RpcError> {
    let id = Params::new(params)?.str("loginId")?;
    let sign_in = shared
        .sign_ins()
        .remove(&id)
        .ok_or_else(|| unknown_login(&id))?;
    let progress = sign_in.cancel().await.map_err(|e| so_error(&e))?;
    publish_account(&ctx, "updated", sign_in.account());
    let mut reply = to_json(&progress)?;
    reply["loginId"] = json!(id);
    Ok(reply)
}

async fn enable(shared: Arc<Shared>, ctx: CallContext, params: Value) -> Result<Value, RpcError> {
    let account = Params::new(params)?.str("account")?;
    let row = shared
        .accounts()
        .await?
        .enable(&account)
        .await
        .map_err(|e| account_error(&e))?;
    publish_account(&ctx, "updated", &account);
    to_json(&row)
}

async fn disable(shared: Arc<Shared>, ctx: CallContext, params: Value) -> Result<Value, RpcError> {
    let account = Params::new(params)?.str("account")?;
    let row = shared
        .accounts()
        .await?
        .disable(&account)
        .await
        .map_err(|e| account_error(&e))?;
    publish_account(&ctx, "updated", &account);
    to_json(&row)
}

/// Removes an account after a typed confirmation: `confirm` must equal the account name;
/// `force` (the CLI's `--force`) confirms with the name itself. `purge` also deletes the
/// credential home.
async fn remove(shared: Arc<Shared>, ctx: CallContext, params: Value) -> Result<Value, RpcError> {
    let p = Params::new(params)?;
    let account = p.str("account")?;
    let confirmation = if p.flag("force")? {
        account.clone()
    } else {
        p.opt_str("confirm")?.ok_or_else(|| {
            domain_error(
                ErrorCode::InvalidArgument,
                CONFIRMATION_MISMATCH,
                format!("type the account name `{account}` to confirm removal"),
                json!({ "expected": account }),
            )
        })?
    };
    let removed = shared
        .accounts()
        .await?
        .remove(&account, &confirmation, p.flag("purge")?)
        .await
        .map_err(|e| account_error(&e))?;
    if removed {
        publish_account(&ctx, "removed", &account);
    }
    Ok(json!({ "account": account, "removed": removed }))
}

/// Cools an account down for `hours`, or clears the cooldown with `clear`.
async fn flag(shared: Arc<Shared>, ctx: CallContext, params: Value) -> Result<Value, RpcError> {
    let p = Params::new(params)?;
    let account = p.str("account")?;
    let svc = shared.accounts().await?;
    let row = if p.flag("clear")? {
        svc.clear_flag(&account).await
    } else {
        let hours = p
            .opt_u64("hours")?
            .ok_or_else(|| invalid_argument("`hours` or `clear` is required"))?;
        let hours = u32::try_from(hours).map_err(|_| invalid_argument("`hours` is too large"))?;
        svc.flag(&account, hours).await
    }
    .map_err(|e| account_error(&e))?;
    publish_account(&ctx, "updated", &account);
    to_json(&row)
}

async fn route_preview(
    shared: Arc<Shared>,
    _ctx: CallContext,
    params: Value,
) -> Result<Value, RpcError> {
    let prompt = Params::new(params)?.str("prompt")?;
    let result = shared
        .accounts()
        .await?
        .route_preview(prompt)
        .await
        .map_err(|e| account_error(&e))?;
    to_json(&result)
}

async fn import_scan(
    shared: Arc<Shared>,
    _ctx: CallContext,
    _params: Value,
) -> Result<Value, RpcError> {
    let scan = shared
        .accounts()
        .await?
        .import_scan_default()
        .await
        .map_err(|e| account_error(&e))?;
    to_json(&scan)
}

/// Links one login from `account.importScan` (`name`, `harness`, `home`) as an SO account.
async fn import(shared: Arc<Shared>, ctx: CallContext, params: Value) -> Result<Value, RpcError> {
    let p = Params::new(params)?;
    let login = ImportableLogin {
        name: p.str("name")?,
        harness: parse_harness(&p.str("harness")?)?,
        home: PathBuf::from(p.str("home")?),
    };
    let row = shared
        .accounts()
        .await?
        .import(&login)
        .await
        .map_err(|e| account_error(&e))?;
    publish_account(&ctx, "added", &login.name);
    to_json(&row)
}

/// The status bar (daemon state, accounts, warnings). Never fails: an unreachable daemon is
/// part of the answer.
async fn so_status(
    shared: Arc<Shared>,
    _ctx: CallContext,
    _params: Value,
) -> Result<Value, RpcError> {
    to_json(&shared.accounts().await?.status_bar().await)
}

fn add_holders<'a>(
    machines: &mut Value,
    rows: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
) {
    let mut held = std::collections::BTreeMap::<_, Vec<_>>::new();
    for (name, holder) in rows {
        if let Some(host) = holder {
            held.entry(host).or_default().push(name);
        }
    }
    for machine in machines.as_array_mut().into_iter().flatten() {
        if let Some(name) = machine["name"].as_str() {
            machine["held_names"] = json!(held.remove(name).unwrap_or_default());
        }
    }
}

fn register_settings(reg: &mut Registry, shared: &Arc<Shared>) -> Result<(), RpcError> {
    route(
        reg,
        shared,
        "settings.machines",
        |shared, _, params| async move {
            let accounts = shared.accounts().await?;
            let mut machines = accounts
                .connection()
                .settings_mesh_machines(params)
                .await
                .map_err(|e| so_error(&e))?;
            // A degraded account service must not hide the machine status snapshot.
            if machines.as_array().is_some_and(|m| !m.is_empty())
                && let Ok(view) = accounts.accounts().await
            {
                add_holders(
                    &mut machines,
                    view.rows
                        .iter()
                        .map(|r| (r.name.as_str(), r.holder.as_deref())),
                );
            }
            Ok(machines)
        },
    )?;
    route(
        reg,
        shared,
        "settings.invite",
        |shared, _, params| async move {
            shared
                .accounts()
                .await?
                .connection()
                .settings_mesh_invite(params)
                .await
                .map_err(|e| so_error(&e))
        },
    )?;
    route(
        reg,
        shared,
        "settings.join",
        |shared, _, params| async move {
            shared
                .accounts()
                .await?
                .connection()
                .settings_mesh_join(params)
                .await
                .map_err(|e| so_error(&e))
        },
    )?;
    route(
        reg,
        shared,
        "settings.machineSet",
        |shared, _, params| async move {
            shared
                .accounts()
                .await?
                .connection()
                .settings_machine_set(params)
                .await
                .map_err(|e| so_error(&e))
        },
    )?;
    register_routing(reg, shared)
}

fn register_routing(reg: &mut Registry, shared: &Arc<Shared>) -> Result<(), RpcError> {
    route(
        reg,
        shared,
        "settings.levels",
        |shared, _, params| async move {
            shared
                .accounts()
                .await?
                .connection()
                .settings_levels_get(params)
                .await
                .map_err(|e| so_error(&e))
        },
    )?;
    route(
        reg,
        shared,
        "settings.saveLevels",
        |shared, _, params| async move {
            shared
                .accounts()
                .await?
                .connection()
                .settings_levels_put(params)
                .await
                .map_err(|e| so_error(&e))
        },
    )?;
    route(
        reg,
        shared,
        "settings.provider",
        |shared, _, _| async move {
            shared
                .accounts()
                .await?
                .connection()
                .provider()
                .await
                .map_err(|e| so_error(&e))
        },
    )?;
    route(
        reg,
        shared,
        "settings.providerSave",
        |shared, _, params| async move {
            let patch = serde_json::from_value(params)
                .map_err(|_| invalid_argument("invalid system one settings"))?;
            shared
                .accounts()
                .await?
                .connection()
                .save_provider(patch)
                .await
                .map_err(|_| invalid_argument("SO rejected the provider settings"))
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn acct_015_suggestions_skip_existing_names_and_path_commands() {
        let bin = tempfile::tempdir().unwrap();
        std::fs::write(bin.path().join("codex-1"), "test").unwrap();
        let names = suggestions(&["codex-2".to_owned()], Some(bin.path().as_os_str()));
        assert_eq!(names["codex"], "codex-3");
    }

    #[test]
    fn mesh_002_held_names_only_match_the_reported_holder() {
        let mut machines = json!([{"name":"desk"},{"name":"offline","status":"unreachable"}]);
        add_holders(
            &mut machines,
            [
                ("codex-1", Some("desk")),
                ("none", None),
                ("other", Some("third")),
            ],
        );
        assert_eq!(machines[0]["held_names"], json!(["codex-1"]));
        assert_eq!(machines[1]["held_names"], json!([]));
        assert_eq!(machines[1]["status"], "unreachable");
    }
}
