//! Replays Orca's incremental porcelain parser through the Rust stream parser.
use serde_json::{Value, json};
use sorcar_git::status::{StatusParser, StatusRecord};

const CASES: &str = include_str!("../../../../parity/GIT-001/cases.jsonl");

fn chunks_as_utf8(chunks: &[Value]) -> Vec<Vec<u8>> {
    let utf16: Vec<Vec<u16>> = chunks
        .iter()
        .map(|chunk| {
            if let Some(text) = chunk.as_str() {
                text.encode_utf16().collect()
            } else {
                chunk["$utf16"]
                    .as_array()
                    .map_or(&[][..], Vec::as_slice)
                    .iter()
                    .map(|unit| unit.as_u64().unwrap_or_default() as u16)
                    .collect()
            }
        })
        .collect();
    let mut bytes = Vec::with_capacity(utf16.len());
    let mut carry = Vec::new();
    let mut previous_pair = false;
    for (index, units) in utf16.iter().enumerate() {
        let mut current = std::mem::take(&mut carry);
        let start = usize::from(previous_pair);
        let crossing_pair = units.last().is_some_and(|u| (0xD800..=0xDBFF).contains(u))
            && utf16
                .get(index + 1)
                .and_then(|next| next.first())
                .is_some_and(|u| (0xDC00..=0xDFFF).contains(u));
        let end = if crossing_pair {
            units.len() - 1
        } else {
            units.len()
        };
        let owned = &units[start..end];
        current.extend(String::from_utf16_lossy(owned).as_bytes());
        if crossing_pair {
            let high = units.last().copied().unwrap_or_default() as u32 - 0xD800;
            let low = utf16[index + 1].first().copied().unwrap_or_default() as u32 - 0xDC00;
            let scalar = char::from_u32(0x10000 + (high << 10) + low).unwrap_or('�');
            let mut buffer = [0; 4];
            let encoded = scalar.encode_utf8(&mut buffer).as_bytes().to_vec();
            current.push(encoded[0]);
            carry.extend_from_slice(&encoded[1..]);
        }
        previous_pair = crossing_pair;
        bytes.push(current);
    }
    if !carry.is_empty() {
        bytes.push(carry);
    }
    bytes
}

fn rust_output(chunks: &[Value], limit: usize) -> Value {
    let mut parser = StatusParser::new(0);
    let mut exceeded = false;
    for chunk in chunks_as_utf8(chunks) {
        exceeded |= parser.update(&chunk, limit);
    }
    parser.finish();

    let mut branch = serde_json::Map::new();
    if let Some(v) = &parser.branch.head {
        branch.insert("head".into(), json!(v));
    }
    if let Some(v) = &parser.branch.branch {
        branch.insert("branch".into(), json!(v));
    }
    if let Some(v) = &parser.branch.upstream_name {
        branch.insert("upstreamName".into(), json!(v));
    }
    if let (Some(ahead), Some(behind)) = (parser.branch.ahead, parser.branch.behind) {
        branch.insert(
            "upstreamAheadBehind".into(),
            json!({"ahead":ahead,"behind":behind}),
        );
    }
    let records: Vec<Value> = parser
        .records
        .iter()
        .map(|record| match record {
            StatusRecord::Entry(entry) => json!({"type":"entry","entry":entry}),
            StatusRecord::Unmerged(line) => json!({"type":"unmerged","line":line}),
        })
        .collect();
    json!({
        "entries": parser.entries,
        "statusRecords": records,
        "branch": branch,
        "statusLength": parser.status_length,
        "exceeded": exceeded
    })
}

#[test]
fn git_001_oracle_replay_incremental_status_parser() {
    let mut mismatches = Vec::new();
    let mut n = 0;
    for line in CASES.lines().filter(|l| !l.trim().is_empty()) {
        let case: Value = serde_json::from_str(line).unwrap_or(Value::Null);
        assert_eq!(case["fn"], "parseChunks");
        let args = case["args"].as_array().map_or(&[][..], Vec::as_slice);
        let chunks = args
            .first()
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        let limit = args.get(1).and_then(Value::as_u64).unwrap_or_default() as usize;
        let got = rust_output(chunks, limit);
        let want = &case["ok"];
        n += 1;
        if got != *want {
            mismatches.push(format!(
                "case {n} input {:?}: orca {want}, rust {got}",
                args
            ));
        }
    }
    assert_eq!(n, 20, "all recorded cases replayed");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
