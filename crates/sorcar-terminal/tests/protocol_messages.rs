//! Wire message serialization and base64 binary payload tests.

use std::collections::BTreeMap;
use std::fmt::Debug;
use std::path::PathBuf;

use serde::Serialize;
use serde::de::DeserializeOwned;
use sorcar_terminal::protocol::{
    ClientMessage, ErrorBody, ErrorCode, Event, PROTOCOL_VERSION, Request, Response, ServerMessage,
    SpawnRequest, TerminalInfo, TerminalState,
};

fn sample_info(state: TerminalState) -> TerminalInfo {
    TerminalInfo {
        handle: "term-1".to_owned(),
        pid: Some(4242),
        foreground_pid: Some(4243),
        cwd: PathBuf::from("/tmp/work"),
        cols: 120,
        rows: 40,
        state,
        title: Some("shell".to_owned()),
    }
}

fn non_utf8_bytes() -> Vec<u8> {
    vec![
        0x00, 0x80, 0xff, 0xfe, 0xc3, 0x28, 0xf0, 0x9f, 0x1b, 0x5b, 0x33, 0x31, 0x6d, 0x0a,
    ]
}

fn assert_json_roundtrip<T>(value: &T) -> Result<(), serde_json::Error>
where
    T: Serialize + DeserializeOwned + PartialEq + Debug,
{
    let json = serde_json::to_string(value)?;
    let decoded: T = serde_json::from_str(&json)?;
    assert_eq!(&decoded, value);
    Ok(())
}

#[test]
fn serde_roundtrip_all_client_requests() {
    let mut env = BTreeMap::new();
    env.insert("FOO".to_owned(), "bar".to_owned());

    let requests = vec![
        Request::Hello {
            protocol: PROTOCOL_VERSION,
        },
        Request::Spawn(SpawnRequest {
            handle: "h1".to_owned(),
            program: Some("/bin/zsh".to_owned()),
            args: Some(vec!["-l".to_owned()]),
            cwd: PathBuf::from("/workspace"),
            env,
            cols: 88,
            rows: 26,
            startup_command: Some("echo ready".to_owned()),
        }),
        Request::Spawn(SpawnRequest {
            handle: "h2".to_owned(),
            program: None,
            args: None,
            cwd: PathBuf::from("/workspace"),
            env: BTreeMap::new(),
            cols: 80,
            rows: 24,
            startup_command: None,
        }),
        Request::Attach {
            handle: "h1".to_owned(),
            cursor: Some(128),
        },
        Request::Attach {
            handle: "h1".to_owned(),
            cursor: None,
        },
        Request::Detach {
            handle: "h1".to_owned(),
        },
        Request::Write {
            handle: "h1".to_owned(),
            data: b"ls -la\r".to_vec(),
        },
        Request::Send {
            handle: "h1".to_owned(),
            text: Some("pwd".to_owned()),
            enter: true,
        },
        Request::Send {
            handle: "h1".to_owned(),
            text: None,
            enter: false,
        },
        Request::Resize {
            handle: "h1".to_owned(),
            cols: 132,
            rows: 45,
        },
        Request::Read {
            handle: "h1".to_owned(),
            cursor: Some(0),
        },
        Request::Close {
            handle: "h1".to_owned(),
            grace_ms: 1500,
        },
        Request::List,
        Request::Snapshot {
            handle: "h1".to_owned(),
        },
        Request::Shutdown { kill_all: true },
    ];

    for (idx, req) in requests.into_iter().enumerate() {
        let msg = ClientMessage::Request {
            id: idx as u64 + 1,
            request: req,
        };
        assert_json_roundtrip(&msg).unwrap();
    }
}

#[test]
fn serde_roundtrip_all_server_responses_events_and_errors() {
    let responses = vec![
        Response::Hello {
            protocol: PROTOCOL_VERSION,
            daemon_pid: 999,
        },
        Response::Spawned {
            info: sample_info(TerminalState::Running),
        },
        Response::Attached {
            info: sample_info(TerminalState::Exited { code: Some(3) }),
            scrollback: b"hello\r\n".to_vec(),
            next_cursor: 7,
            truncated: false,
        },
        Response::Ok,
        Response::Written { bytes_written: 42 },
        Response::Read {
            data: b"world".to_vec(),
            next_cursor: 12,
            truncated: true,
        },
        Response::List {
            terminals: vec![
                sample_info(TerminalState::Running),
                sample_info(TerminalState::Exited { code: None }),
            ],
        },
        Response::Snapshot {
            snapshot: serde_json::json!({"cols": 80, "rows": 24, "alt_screen": false}),
        },
    ];

    for (idx, response) in responses.into_iter().enumerate() {
        let msg = ServerMessage::Response {
            id: idx as u64 + 1,
            result: Ok(response),
        };
        let value = serde_json::to_value(&msg).unwrap();
        assert_eq!(value["type"], "response");
        assert!(value["result"].get("ok").is_some());
        assert!(value["result"].get("error").is_none());
        assert_json_roundtrip(&msg).unwrap();
    }

    let codes = [
        ErrorCode::NotFound,
        ErrorCode::Exited,
        ErrorCode::Closed,
        ErrorCode::AlreadyExists,
        ErrorCode::InvalidRequest,
        ErrorCode::SpawnFailed,
        ErrorCode::Internal,
    ];
    for (idx, code) in codes.into_iter().enumerate() {
        let msg = ServerMessage::Response {
            id: idx as u64 + 100,
            result: Err(ErrorBody::new(code, format!("err {code}"))),
        };
        let value = serde_json::to_value(&msg).unwrap();
        assert_eq!(value["type"], "response");
        assert!(value["result"].get("error").is_some());
        assert!(value["result"].get("ok").is_none());
        assert_json_roundtrip(&msg).unwrap();
    }

    let events = vec![
        Event::Output {
            cursor: 512,
            data: b"chunk".to_vec(),
        },
        Event::Exit { code: Some(0) },
        Event::Exit { code: None },
        Event::Title {
            title: "vim".to_owned(),
        },
        Event::Cwd {
            cwd: PathBuf::from("/tmp/sub"),
        },
    ];
    for event in events {
        let msg = ServerMessage::Event {
            handle: "term-1".to_owned(),
            event,
        };
        let value = serde_json::to_value(&msg).unwrap();
        assert_eq!(value["type"], "event");
        assert_json_roundtrip(&msg).unwrap();
    }
}

#[test]
fn serde_wire_tag_base64_and_invalid_payloads() {
    let req = ClientMessage::Request {
        id: 7,
        request: Request::Spawn(SpawnRequest {
            handle: "term-x".to_owned(),
            program: None,
            args: None,
            cwd: PathBuf::from("/repo"),
            env: BTreeMap::new(),
            cols: 80,
            rows: 24,
            startup_command: None,
        }),
    };
    let v = serde_json::to_value(&req).unwrap();
    assert_eq!(v["type"], "request");
    assert_eq!(v["request"]["type"], "spawn");
    assert_eq!(v["request"]["handle"], "term-x");

    let write = ClientMessage::Request {
        id: 8,
        request: Request::Write {
            handle: "term-x".to_owned(),
            data: vec![0xff, 0x00, 0xfe],
        },
    };
    let wv = serde_json::to_value(&write).unwrap();
    assert_eq!(wv["request"]["data"], "/wD+");

    let bad_b64 = r#"{"type":"request","id":1,"request":{"type":"write","handle":"h","data":"not!valid!b64"}}"#;
    assert!(serde_json::from_str::<ClientMessage>(bad_b64).is_err());
}

#[test]
fn binary_payloads_survive_non_utf8_roundtrip() {
    let raw = non_utf8_bytes();
    assert!(std::str::from_utf8(&raw).is_err());

    assert_json_roundtrip(&ClientMessage::Request {
        id: 1,
        request: Request::Write {
            handle: "h".to_owned(),
            data: raw.clone(),
        },
    })
    .unwrap();
    assert_json_roundtrip(&ServerMessage::Response {
        id: 2,
        result: Ok(Response::Attached {
            info: sample_info(TerminalState::Running),
            scrollback: raw.clone(),
            next_cursor: raw.len() as u64,
            truncated: false,
        }),
    })
    .unwrap();
    assert_json_roundtrip(&ServerMessage::Response {
        id: 3,
        result: Ok(Response::Read {
            data: raw.clone(),
            next_cursor: raw.len() as u64,
            truncated: false,
        }),
    })
    .unwrap();
    assert_json_roundtrip(&ServerMessage::Event {
        handle: "h".to_owned(),
        event: Event::Output {
            cursor: 0,
            data: raw,
        },
    })
    .unwrap();
}
