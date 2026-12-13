//! The CLI resolves the login environment. Never paste a command from an RPC response.
use serde_json::Value;

pub(crate) struct ManualLogin(pub String);

pub(super) fn interactive(v: &Value) -> Option<ManualLogin> {
    let account = v["terminal"]["account"].as_str()?;
    if v["mode"] != "manual" || v["account"] != account {
        return None;
    }
    sorcar_agents::accounts::check_account_name(account).ok()?;
    Some(ManualLogin(format!("so account login {account}\r")))
}

/// Only the short device code may be copied out of a redacted terminal tail.
pub(super) fn device_code(output: &str) -> Option<&str> {
    output.split_whitespace().find(|word| {
        let Some((left, right)) = word.split_once('-') else {
            return false;
        };
        [left, right].into_iter().all(|half| {
            (4..=5).contains(&half.len())
                && half
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn acct_015_manual_login_uses_validated_name_and_ignores_command() {
        let fixture = |name: &str| json!({"mode":"manual","account":name,"terminal":{"account":name,"command":"never execute output"}});
        assert_eq!(
            interactive(&fixture("codex-2")).unwrap().0,
            "so account login codex-2\r"
        );
        assert!(interactive(&fixture("bad;exit")).is_none());
        assert_eq!(
            device_code("Visit the page and type A3C5-CDEC\n"),
            Some("A3C5-CDEC")
        );
        assert_eq!(
            device_code("/private/credentials.json sk-something-long"),
            None
        );
    }
}
