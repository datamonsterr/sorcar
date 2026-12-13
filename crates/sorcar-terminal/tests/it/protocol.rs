//! Length-prefixed framing and local IPC transport tests.

use std::io;

use sorcar_terminal::protocol::{
    ClientMessage, Endpoint, Event, Listener, MAX_FRAME_BYTES, PROTOCOL_VERSION, Request, Response,
    ServerMessage, connect, read_frame, write_frame,
};
use tokio::io::{AsyncWriteExt, duplex};

fn non_utf8_bytes() -> Vec<u8> {
    vec![
        0x00, 0x80, 0xff, 0xfe, 0xc3, 0x28, 0xf0, 0x9f, 0x1b, 0x5b, 0x33, 0x31, 0x6d, 0x0a,
    ]
}

#[cfg(unix)]
fn unique_endpoint(dir: &tempfile::TempDir, name: &str) -> Endpoint {
    Endpoint::from_path(dir.path().join(format!("{name}.sock")))
}

#[cfg(windows)]
fn unique_endpoint(_dir: &tempfile::TempDir, name: &str) -> Endpoint {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    Endpoint::from_name(format!(
        "sorcar-ptyd-test-{}-{n}-{name}",
        std::process::id()
    ))
}

#[tokio::test]
async fn frame_rejects_oversized_read_and_write() {
    let oversized_len = u32::try_from(MAX_FRAME_BYTES + 1).unwrap();
    let mut wire = Vec::new();
    wire.extend_from_slice(&oversized_len.to_le_bytes());
    wire.extend_from_slice(b"{}");

    let mut cursor = io::Cursor::new(wire);
    let err = read_frame::<ClientMessage>(&mut cursor).await.unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);

    let oversized_payload = vec![b'a'; MAX_FRAME_BYTES + 1];
    let mut sink = Vec::new();
    let err = write_frame(&mut sink, &oversized_payload)
        .await
        .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
}

#[tokio::test]
async fn frame_eof_and_truncation_handling() {
    // Clean EOF at frame boundary before any bytes.
    let mut empty = io::Cursor::new(Vec::<u8>::new());
    assert_eq!(read_frame::<ClientMessage>(&mut empty).await.unwrap(), None);

    // Clean EOF right after a complete frame.
    let msg = ClientMessage::Request {
        id: 1,
        request: Request::List,
    };
    let mut buf = Vec::new();
    write_frame(&mut buf, &msg).await.unwrap();
    let mut reader = io::Cursor::new(buf.clone());
    assert_eq!(
        read_frame::<ClientMessage>(&mut reader).await.unwrap(),
        Some(msg)
    );
    assert_eq!(
        read_frame::<ClientMessage>(&mut reader).await.unwrap(),
        None
    );

    // Partial 2-byte header before EOF -> UnexpectedEof.
    let mut partial_header = io::Cursor::new(vec![0x05, 0x00]);
    let err = read_frame::<ClientMessage>(&mut partial_header)
        .await
        .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);

    // Truncated body before EOF -> UnexpectedEof.
    let mut truncated_body = io::Cursor::new(buf[..buf.len() - 1].to_vec());
    let err = read_frame::<ClientMessage>(&mut truncated_body)
        .await
        .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);

    // Malformed JSON -> InvalidData.
    let (mut writer, mut pipe_reader) = duplex(128);
    writer.write_all(&2u32.to_le_bytes()).await.unwrap();
    writer.write_all(b"{{").await.unwrap();
    drop(writer);
    let err = read_frame::<ClientMessage>(&mut pipe_reader)
        .await
        .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "QUAL-010: existing long function; split it when it next changes"
)]
async fn term_009_transport_roundtrip_over_local_socket() {
    let dir = tempfile::tempdir().unwrap();
    let endpoint = unique_endpoint(&dir, "roundtrip");
    let mut listener = Listener::bind(&endpoint).await.unwrap();

    let raw_bytes = non_utf8_bytes();
    let expected_bytes = raw_bytes.clone();

    let server_task = tokio::spawn(async move {
        let conn = listener.accept().await.unwrap();
        let (mut reader, mut writer) = conn.into_split();

        let hello = read_frame::<ClientMessage>(&mut reader)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            hello,
            ClientMessage::Request {
                id: 1,
                request: Request::Hello {
                    protocol: PROTOCOL_VERSION,
                },
            }
        );

        write_frame(
            &mut writer,
            &ServerMessage::Response {
                id: 1,
                result: Ok(Response::Hello {
                    protocol: PROTOCOL_VERSION,
                    daemon_pid: std::process::id(),
                }),
            },
        )
        .await
        .unwrap();

        let write_req = read_frame::<ClientMessage>(&mut reader)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            write_req,
            ClientMessage::Request {
                id: 2,
                request: Request::Write {
                    handle: "term-1".to_owned(),
                    data: expected_bytes.clone(),
                },
            }
        );

        write_frame(
            &mut writer,
            &ServerMessage::Event {
                handle: "term-1".to_owned(),
                event: Event::Output {
                    cursor: 0,
                    data: expected_bytes,
                },
            },
        )
        .await
        .unwrap();

        write_frame(
            &mut writer,
            &ServerMessage::Response {
                id: 2,
                result: Ok(Response::Written { bytes_written: 14 }),
            },
        )
        .await
        .unwrap();

        // Client closes connection cleanly -> server observes EOF.
        assert_eq!(
            read_frame::<ClientMessage>(&mut reader).await.unwrap(),
            None
        );
    });

    let client_conn = connect(&endpoint).await.unwrap();
    let (mut client_reader, mut client_writer) = client_conn.into_split();

    write_frame(
        &mut client_writer,
        &ClientMessage::Request {
            id: 1,
            request: Request::Hello {
                protocol: PROTOCOL_VERSION,
            },
        },
    )
    .await
    .unwrap();

    let hello_resp = read_frame::<ServerMessage>(&mut client_reader)
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        hello_resp,
        ServerMessage::Response {
            id: 1,
            result: Ok(Response::Hello {
                protocol: PROTOCOL_VERSION,
                ..
            }),
        }
    ));

    write_frame(
        &mut client_writer,
        &ClientMessage::Request {
            id: 2,
            request: Request::Write {
                handle: "term-1".to_owned(),
                data: raw_bytes.clone(),
            },
        },
    )
    .await
    .unwrap();

    let event = read_frame::<ServerMessage>(&mut client_reader)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        event,
        ServerMessage::Event {
            handle: "term-1".to_owned(),
            event: Event::Output {
                cursor: 0,
                data: raw_bytes,
            },
        }
    );

    let write_resp = read_frame::<ServerMessage>(&mut client_reader)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        write_resp,
        ServerMessage::Response {
            id: 2,
            result: Ok(Response::Written { bytes_written: 14 }),
        }
    );

    drop(client_writer);
    drop(client_reader);
    server_task.await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_stale_socket_is_replaced_and_live_socket_returns_addr_in_use() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let nested_dir = dir.path().join("nested");
    let sock_path = nested_dir.join("ptyd.sock");
    let endpoint = Endpoint::from_path(&sock_path);

    // Create a stale socket file by binding a raw UnixListener and dropping it.
    std::fs::create_dir_all(&nested_dir).unwrap();
    let stale_listener = std::os::unix::net::UnixListener::bind(&sock_path).unwrap();
    drop(stale_listener);
    assert!(sock_path.exists());

    // Binding replaces the stale socket and accepts new connections.
    let mut live_listener = Listener::bind(&endpoint).await.unwrap();
    let mode = std::fs::metadata(&nested_dir).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o700);

    // Binding again while a live daemon listens must fail with AddrInUse.
    let err = Listener::bind(&endpoint).await.unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::AddrInUse);

    // The existing live listener still works after the failed second bind.
    // The bind probe opened and closed a connection, so loop past EOF probes.
    let accept_task = tokio::spawn(async move {
        loop {
            let mut conn = live_listener.accept().await.unwrap();
            if let Some(msg) = read_frame::<ClientMessage>(&mut conn).await.unwrap() {
                assert_eq!(
                    msg,
                    ClientMessage::Request {
                        id: 9,
                        request: Request::List,
                    }
                );
                break;
            }
        }
    });

    let mut client = connect(&endpoint).await.unwrap();
    write_frame(
        &mut client,
        &ClientMessage::Request {
            id: 9,
            request: Request::List,
        },
    )
    .await
    .unwrap();
    drop(client);
    accept_task.await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_listener_creates_missing_parent_dir_with_0700_perms() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().join("sorcar-run");
    let endpoint = Endpoint::from_path(parent.join("ptyd.sock"));

    let _listener = Listener::bind(&endpoint).await.unwrap();
    let mode = std::fs::metadata(&parent).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o700);
}

#[test]
fn default_for_user_and_endpoint_constructors() {
    let endpoint = Endpoint::default_for_user();
    #[cfg(unix)]
    {
        let path = endpoint.path();
        assert_eq!(path.file_name().and_then(|s| s.to_str()), Some("ptyd.sock"));
    }
    #[cfg(windows)]
    {
        assert!(endpoint.name().starts_with(r"\\.\pipe\sorcar-ptyd-"));
        assert_eq!(
            Endpoint::from_name("custom-pipe").name(),
            r"\\.\pipe\custom-pipe"
        );
        assert_eq!(
            Endpoint::from_name(r"\\.\pipe\full-pipe").name(),
            r"\\.\pipe\full-pipe"
        );
    }
}
