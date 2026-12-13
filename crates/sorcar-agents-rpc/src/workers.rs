//! Resolve worker visibility from this profile's persisted chat roots on each request.
use crate::{
    errors::{chat_error, invalid_argument, so_error},
    params::Params,
    state::Shared,
};
use serde_json::{Value, json};
use so_core::proto::{
    AcceptParams, GetRunParams, ListRunsParams, RejectParams, RunSummary, SendMessageParams,
};
use sorcar_rpc::{CallContext, RpcError};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

fn ordered<'a>(
    tree: &BTreeMap<&'a str, Option<&'a str>>,
    roots: &BTreeSet<&'a str>,
) -> Vec<(&'a str, usize)> {
    let mut children = BTreeMap::<&str, Vec<&str>>::new();
    for (id, parent) in tree {
        if let Some(parent) = parent {
            children.entry(parent).or_default().push(id);
        }
    }
    let mut stack: Vec<_> = roots
        .iter()
        .rev()
        .filter(|id| tree.contains_key(**id))
        .map(|id| (*id, 0))
        .collect();
    let mut seen = BTreeSet::new();
    let mut rows = Vec::new();
    while let Some((id, depth)) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        rows.push((id, depth));
        if let Some(list) = children.get(id) {
            stack.extend(list.iter().rev().map(|child| (*child, depth + 1)));
        }
    }
    rows
}

pub(crate) async fn snapshot(
    shared: Arc<Shared>,
    ctx: CallContext,
    params: Value,
) -> Result<Value, RpcError> {
    let p = Params::new(params)?;
    let selected = p.opt_str("run")?;
    let chat = p.opt_str("chat")?;
    let chats = shared
        .chats(&ctx)
        .await?
        .list_async(None, None)
        .await
        .map_err(|e| chat_error(&e))?;
    let board = if chat.is_none() {
        sorcar_agents::store::board_roots(&shared.chat_db)
            .await
            .map_err(|e| chat_error(&e.into()))?
    } else {
        Vec::new()
    };
    let roots = chats
        .iter()
        .filter(|r| chat.as_ref().is_none_or(|c| *c == r.id))
        .filter_map(|r| r.run_id.as_deref())
        .chain(board.iter().map(String::as_str))
        .collect::<BTreeSet<_>>();
    if roots.is_empty() {
        return Ok(json!({"rows":[]}));
    }
    let conn = shared.accounts().await?.connection();
    let mut cursor = None;
    let mut all = BTreeMap::<String, RunSummary>::new();
    loop {
        let page = conn
            .list_runs(ListRunsParams {
                limit: Some(500),
                cursor,
                ..Default::default()
            })
            .await
            .map_err(|e| so_error(&e))?;
        for r in page.runs {
            all.insert(r.id.clone(), r);
        }
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    let tree = all
        .values()
        .map(|r| (r.id.as_str(), r.parent_run.as_deref()))
        .collect();
    let mut rows = Vec::new();
    let mut detail = Value::Null;
    for (id, depth) in ordered(&tree, &roots) {
        let Some(row) = all.get(id) else { continue };
        let focused = selected.as_deref() == Some(id);
        if focused && let Some(action) = p.opt_str("action")? {
            act(conn, id, &action, &p).await?;
        }
        let mut item = json!({"run":row,"depth":depth});
        if let Ok(view) = conn
            .get_run(GetRunParams {
                run: id.to_owned(),
                diff: focused && row.review,
                diff_stat: false,
                verbose: focused,
            })
            .await
        {
            item["machine"] = json!(view.machine);
            item["attempts"] = json!(view.machine_attempts);
            item["events"] = json!(
                view.recent_events
                    .iter()
                    .filter(|e| e.run_id.as_deref() == Some(id))
                    .map(|e| &e.event_type)
                    .collect::<Vec<_>>()
            );
            if focused {
                detail = json!({"events":view.recent_events.iter().filter(|e|e.run_id.as_deref()==Some(id)).collect::<Vec<_>>(),"result":view.result,"diff":view.diff,"messages":view.messages});
            }
        }
        rows.push(item);
    }
    Ok(json!({"rows":rows,"detail":detail}))
}

async fn act(
    conn: &sorcar_so::SoConnection,
    id: &str,
    action: &str,
    p: &Params,
) -> Result<(), RpcError> {
    let run = id.to_owned();
    match action {
        "send" => {
            conn.send_message(SendMessageParams {
                run,
                text: p.str("text")?,
                kind: None,
            })
            .await
            .map_err(|e| so_error(&e))?;
        }
        "cancel" => {
            conn.cancel(id).await.map_err(|e| so_error(&e))?;
        }
        "accept" => {
            conn.accept(AcceptParams { run, merge: true })
                .await
                .map_err(|e| so_error(&e))?;
        }
        "reject" => {
            conn.reject(RejectParams {
                run,
                feedback: p.str("text")?,
            })
            .await
            .map_err(|e| so_error(&e))?;
        }
        _ => return Err(invalid_argument("unknown worker action")),
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn orch_033_excludes_foreign_roots_even_in_shared_session() {
        let hierarchy = BTreeMap::from([
            ("c", None),
            ("a", Some("c")),
            ("b", Some("c")),
            ("a1", Some("a")),
            ("other", None),
            ("private", Some("other")),
        ]);
        assert_eq!(
            ordered(&hierarchy, &BTreeSet::from(["c"])),
            [("c", 0), ("a", 1), ("a1", 2), ("b", 1)]
        );
    }
    #[test]
    fn orch_032_cycles_terminate_and_each_node_is_unique() {
        let hierarchy = BTreeMap::from([("a", Some("b")), ("b", Some("a"))]);
        assert_eq!(
            ordered(&hierarchy, &BTreeSet::from(["a"])),
            [("a", 0), ("b", 1)]
        );
    }
}
