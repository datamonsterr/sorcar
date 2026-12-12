//! Integration tests for RPC-002 transport security (Unix socket dir / Windows named pipe DACL).

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[cfg(unix)]
#[test]
fn rpc_002_unix_socket_dir_is_0700_and_refuses_open_dir() -> TestResult {
    use std::os::unix::fs::PermissionsExt;

    use sorcar_rpc::discovery::EndpointKind;
    use sorcar_rpc::profile::Profile;
    use sorcar_rpc::transport::Listener;

    let dir = tempfile::tempdir()?;
    let profile = Profile::at(dir.path());
    let runtime_id = uuid::Uuid::new_v4().to_string();
    let rt = tokio::runtime::Runtime::new()?;
    let _guard = rt.enter();

    let (listener, endpoint) = Listener::bind(&profile, &runtime_id)?;
    assert_eq!(endpoint.kind, EndpointKind::Unix);

    let sock_dir_mode = std::fs::metadata(profile.socket_dir())?
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(sock_dir_mode, 0o700);

    let sock_mode = std::fs::metadata(profile.socket_path())?
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(sock_mode, 0o600);

    drop(listener);

    // Group-readable socket directory must be refused and the error must name the directory.
    let bad_dir = tempfile::tempdir()?;
    let bad_profile = Profile::at(bad_dir.path());
    let sock_dir = bad_profile.socket_dir();
    std::fs::create_dir_all(&sock_dir)?;
    std::fs::set_permissions(&sock_dir, std::fs::Permissions::from_mode(0o750))?;

    let err = match Listener::bind(&bad_profile, &runtime_id) {
        Ok(_) => return Err("expected bind refusal for 0750 socket dir".into()),
        Err(e) => e,
    };
    let expected_path = sock_dir.display().to_string();
    assert!(
        err.message.contains(&expected_path),
        "error `{}` did not name `{expected_path}`",
        err.message
    );
    Ok(())
}

#[cfg(windows)]
fn parse_sddl_dacl(sddl: &str) -> Result<(&str, Vec<&str>), Box<dyn std::error::Error>> {
    let dacl_start = sddl
        .find("D:")
        .ok_or_else(|| format!("SDDL `{sddl}` missing D: DACL section"))?
        + 2;
    let after_d = &sddl[dacl_start..];
    let dacl_section = match after_d.find("S:") {
        Some(s_idx) => &after_d[..s_idx],
        None => after_d,
    };

    let first_ace = dacl_section
        .find('(')
        .ok_or_else(|| format!("DACL `{dacl_section}` has no ACEs"))?;
    let flags = &dacl_section[..first_ace];

    let mut aces = Vec::new();
    let mut rest = &dacl_section[first_ace..];
    while let Some(open) = rest.find('(') {
        let after_open = &rest[open + 1..];
        let close = after_open
            .find(')')
            .ok_or_else(|| format!("unterminated ACE in DACL `{dacl_section}`"))?;
        aces.push(&after_open[..close]);
        rest = &after_open[close + 1..];
    }

    Ok((flags, aces))
}

#[cfg(windows)]
#[test]
fn rpc_002_windows_pipe_dacl_grants_only_current_user() -> TestResult {
    use std::process::Command;

    use sorcar_rpc::discovery::EndpointKind;
    use sorcar_rpc::profile::Profile;
    use sorcar_rpc::transport::Listener;
    use win_security_identifier::{GetCurrentSid, SecurityIdentifier};

    let dir = tempfile::tempdir()?;
    let profile = Profile::at(dir.path());
    let runtime_id = uuid::Uuid::new_v4().to_string();
    let rt = tokio::runtime::Runtime::new()?;
    let _guard = rt.enter();

    let (listener, endpoint) = Listener::bind(&profile, &runtime_id)?;
    assert_eq!(endpoint.kind, EndpointKind::NamedPipe);

    // Read the DACL from a client connection: Get-Acl on a \\.\pipe\ path returns an empty SDDL
    // (PR #1 Windows CI), while PipeStream.GetAccessControl reads the pipe's own descriptor.
    let pipe_name = endpoint
        .path
        .strip_prefix(r"\\.\pipe\")
        .ok_or_else(|| format!("unexpected pipe path `{}`", endpoint.path))?
        .replace('\'', "''");
    let ps_cmd = format!(
        "$c = New-Object System.IO.Pipes.NamedPipeClientStream('.', '{pipe_name}', \
         [System.IO.Pipes.PipeDirection]::InOut); $c.Connect(5000); $acl = $c.GetAccessControl(); \
         $acl.GetSecurityDescriptorSddlForm([System.Security.AccessControl.AccessControlSections]::Access); \
         $acl.GetAccessRules($true, $true, [System.Security.Principal.SecurityIdentifier]) | \
         ForEach-Object {{ $_.IdentityReference.Value }}; $c.Dispose()"
    );
    // PSModulePath from a PowerShell 7 parent (the CI shell) points Windows PowerShell 5.1 at
    // modules it cannot load; let it build its own default.
    let output = Command::new("powershell.exe")
        .env_remove("PSModulePath")
        .args(["-NoProfile", "-NonInteractive", "-Command", &ps_cmd])
        .output()?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("PowerShell pipe ACL read failed: {stderr}").into());
    }

    // First line: the DACL in SDDL; then the full SID of each access rule (SDDL abbreviates
    // well-known accounts, e.g. `LA` for the built-in Administrator the CI runner uses).
    let stdout = String::from_utf8(output.stdout)?;
    let mut lines = stdout.lines().map(str::trim).filter(|l| !l.is_empty());
    let sddl = lines.next().unwrap_or_default().to_string();
    let rule_sids: Vec<&str> = lines.collect();
    let (flags, aces) = parse_sddl_dacl(&sddl)?;
    assert!(
        flags.contains('P'),
        "expected protected DACL (P flag) in SDDL `{sddl}`, got flags `{flags}`"
    );
    assert_eq!(
        aces.len(),
        1,
        "expected exactly one ACE in DACL `{sddl}`, got {aces:?}"
    );

    let ace_parts: Vec<&str> = aces[0].split(';').collect();
    assert_eq!(
        ace_parts.len(),
        6,
        "unexpected ACE format `{}` in `{sddl}`",
        aces[0]
    );
    assert_eq!(ace_parts[0], "A", "expected allow ACE in `{sddl}`");

    let current_sid = SecurityIdentifier::get_current_user_sid()?.to_string();
    assert_eq!(
        rule_sids,
        [current_sid.as_str()],
        "expected one rule for SID `{current_sid}` in `{sddl}`"
    );

    drop(listener);
    Ok(())
}

#[cfg(windows)]
#[tokio::test]
async fn rpc_002_windows_pipe_round_trip_status_get() -> TestResult {
    use std::sync::Arc;

    use serde_json::{Value, json};
    use sorcar_rpc::client::Client;
    use sorcar_rpc::discovery::RuntimeInfo;
    use sorcar_rpc::profile::Profile;
    use sorcar_rpc::proto::PROTOCOL_VERSION;
    use sorcar_rpc::server::{CallContext, Registry, Server, ServerConfig};
    use sorcar_rpc::transport::Listener;
    use tokio::sync::oneshot;

    let dir = tempfile::tempdir()?;
    let profile = Profile::at(dir.path());
    let runtime_id = uuid::Uuid::new_v4().to_string();
    let auth_token = "test-secret-token".to_string();

    let mut registry = Registry::new();
    registry.register("status.get", {
        let rid = runtime_id.clone();
        move |_ctx: CallContext, _params: Value| {
            let rid = rid.clone();
            async move {
                Ok(json!({
                    "runtimeId": rid,
                    "version": env!("CARGO_PKG_VERSION"),
                    "protocolVersion": PROTOCOL_VERSION,
                    "capabilities": ["events.v1"],
                }))
            }
        }
    })?;

    let (listener, endpoint) = Listener::bind(&profile, &runtime_id)?;
    let info = RuntimeInfo {
        runtime_id: runtime_id.clone(),
        pid: std::process::id(),
        endpoint,
        auth_token: auth_token.clone(),
        started_at: 1_700_000_000_000,
    };

    let config = ServerConfig::new(runtime_id.clone(), auth_token);
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        let _ = Server::serve(listener, Arc::new(registry), config, async move {
            let _ = shutdown_rx.await;
        })
        .await;
    });

    let client = Client::connect(&info).await?;
    let status = client.status().await?;
    assert_eq!(
        status.get("runtimeId").and_then(Value::as_str),
        Some(runtime_id.as_str())
    );

    drop(client);
    let _ = shutdown_tx.send(());
    task.await?;
    Ok(())
}
