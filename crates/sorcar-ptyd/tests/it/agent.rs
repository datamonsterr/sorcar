//! Agent TUIs launched as a shell's startup command, against a real `sorcar-ptyd`.

use crate::common::{Fixture, eventually, request, wait_until_async};
use sorcar_terminal::protocol::SpawnRequest;

/// A shell whose startup command is `startup`, with a throwaway HOME.
fn agent_shell(handle: &str, startup: &str, ws: &std::path::Path) -> SpawnRequest {
    let program = if cfg!(windows) {
        "powershell.exe"
    } else {
        "bash"
    };
    let mut req = request(handle, Some(program), &[], ws);
    req.env
        .insert("HOME".to_owned(), ws.to_string_lossy().into_owned());
    req.startup_command = Some(startup.to_owned());
    req
}

#[cfg(unix)]
#[tokio::test]
async fn term_013_stub_codex_launches_titles_and_gets_shift_enter_without_submit() {
    use sorcar_terminal::agent::{AgentKind, AgentLaunch, agent_command_line, agent_display_name};
    use sorcar_terminal::input::{InputMode, Key, Modifiers, encode_key};
    use sorcar_terminal::title::{TitleInputs, resolve_title};
    use std::os::unix::fs::PermissionsExt;

    let (fixture, client) = Fixture::start().await;
    let ws = fixture.workspace();
    // The stub reads 23 raw bytes (hello + CSI-u Shift+Enter + "second line") and prints them.
    let stub = ws.join("codex-stub");
    std::fs::write(
        &stub,
        "#!/bin/sh\nprintf 'codex-stub-ready\\n'\nstty raw -echo\n\
         bytes=$(dd bs=1 count=23 2>/dev/null | od -An -tx1 | tr -d ' \\n')\n\
         stty sane\nprintf 'got:%s:end\\n' \"$bytes\"\nsleep 600\n",
    )
    .expect("write stub");
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).expect("chmod");

    let argv = agent_command_line(&AgentLaunch {
        agent: AgentKind::Codex,
        account: None,
        extra_args: Vec::new(),
        command_override: Some(stub.to_string_lossy().into_owned()),
    });
    let info = client
        .spawn(agent_shell("codex", &argv.join(" "), &ws))
        .await
        .expect("spawn");
    eventually(&client, "codex", "codex-stub-ready").await;

    let title = resolve_title(&TitleInputs {
        user_rename: None,
        agent_title: Some(agent_display_name(AgentKind::Codex).to_owned()),
        osc_title: info.title.clone(),
        startup_cwd: ws.to_string_lossy().into_owned(),
    });
    assert!(title.contains("Codex"), "tab title {title:?}");

    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    let mut keys = b"hello".to_vec();
    keys.extend(encode_key(Key::Enter, shift, InputMode::CsiU));
    keys.extend(b"second line");
    assert_eq!(keys.len(), 23);
    client.write("codex", &keys).await.expect("type");
    let output = eventually(&client, "codex", ":end").await;
    let hex: String = keys.iter().map(|b| format!("{b:02x}")).collect();
    assert!(output.contains(&format!("got:{hex}:end")), "{output:?}");
    assert!(!keys.contains(&b'\r'), "no submit byte was sent");
    client.shutdown(true).await.expect("shutdown");
}

#[tokio::test]
async fn term_015_shell_is_usable_after_the_agent_exits() {
    let (fixture, client) = Fixture::start().await;
    let ws = fixture.workspace();
    let agent = if cfg!(windows) {
        "cmd /c echo agent-ran"
    } else {
        "sh -c 'echo agent-ran; exit 0'"
    };
    client
        .spawn(agent_shell("pane", agent, &ws))
        .await
        .expect("spawn agent pane");
    eventually(&client, "pane", "agent-ran").await;

    // The same pane is a live shell again.
    client
        .send("pane", Some("echo after-agent"), true)
        .await
        .expect("send");
    wait_until_async("pane prints after-agent", async || {
        let read = client.read("pane", None).await.expect("read");
        String::from_utf8_lossy(&read.data)
            .matches("after-agent")
            .count()
            >= 2
    })
    .await;

    // Opening a new terminal adds exactly one, and it works.
    let before = client.list().await.expect("list").len();
    client
        .spawn(crate::common::shell("tab2", &ws))
        .await
        .expect("new tab");
    assert_eq!(client.list().await.expect("list").len(), before + 1);
    client
        .send("tab2", Some("echo after-agent"), true)
        .await
        .expect("send");
    eventually(&client, "tab2", "after-agent").await;
    client.shutdown(true).await.expect("shutdown");
}
