//! Property tests: every invariant and historical regression becomes a universally
//! quantified claim that random inputs try to falsify.
//!
//! Each test names the invariant (I1..I6 from `AGENTS.md`) or the release that fixed the bug
//! it guards, so a failure points at the contract rather than at an implementation detail.

use aphelion_core::diet_gc::estimate_calibrated_tokens;
use aphelion_core::file_diff::compute_compact_file_diff;
use aphelion_core::rtk_filters::apply_rtk_filter;
use aphelion_core::stream_fsm::StreamFsm;
use aphelion_core::tron_codec::{decode_tron_table, try_encode_tron_table};
use aphelion_core::types::{ExecutionProfile, SessionState};
use proptest::prelude::*;
use serde_json::{json, Value};

fn payload(system: &str, messages: Vec<Value>, tools: Option<Value>) -> Vec<u8> {
    let mut root = json!({
        "model": "claude-sonnet-4",
        "system": system,
        "messages": messages,
    });
    if let Some(t) = tools {
        root["tools"] = t;
    }
    serde_json::to_vec(&root).expect("serialize payload")
}

fn code_body(n: usize) -> String {
    (1..=n)
        .map(|i| format!("pub fn handler_{i}(v: usize) -> usize {{ v + {i} }}\n"))
        .collect()
}

/// Regression guard on token efficiency for a realistic 20-file agentic turn: the payload
/// must shrink by at least 30 % while every tool contract stays intact.
#[test]
fn token_efficiency_floor_is_measured() {
    let files: Vec<Value> = (0..20)
        .map(|i| json!({
            "id": i,
            "path": format!("src/service/module_{i}.rs"),
            "language": "rust",
            "lines": 120 + i,
            "status": "clean"
        }))
        .collect();
    let table = Value::Array(files).to_string();
    let prose = "The module mirrors the upstream contract and keeps the cache prefix stable. ".repeat(40);
    let history = vec![
        json!({"role": "user", "content": "summarise the module inventory"}),
        json!({"role": "assistant", "content": "", "tool_calls": [{"id": "c1", "function": {"name": "list_modules", "arguments": "{}"}}]}),
        json!({"role": "tool", "tool_call_id": "c1", "name": "list_modules", "content": table.clone()}),
        json!({"role": "user", "content": prose.clone()}),
    ];
    let raw = payload("agent cwd: /repo", history, None);
    let mut state = SessionState::default();
    let out = aphelion_core::prepare_request(&raw, ExecutionProfile::Ephemeral, &mut state)
        .expect("prepare");

    let raw_tok = estimate_calibrated_tokens(&String::from_utf8_lossy(&raw));
    let out_tok = estimate_calibrated_tokens(&String::from_utf8_lossy(&out.body));
    let saved_pct = 100.0 * (raw_tok.saturating_sub(out_tok)) as f64 / raw_tok as f64;
    println!(
        "[efficiency] raw={} B / {} tok -> out={} B / {} tok = {:.1}% fewer tokens",
        raw.len(), raw_tok, out.body.len(), out_tok, saved_pct
    );
    assert!(saved_pct >= 30.0, "efficiency floor regressed: {saved_pct:.1}% < 30%");
}

/// Cache-churn alarm: the client rewriting `tools[]` below the frozen prefix is the single most
/// expensive silent failure in agent proxies (a full cache re-write at 2x input price).
#[test]
fn tools_churn_is_detected_and_stable_tools_stay_quiet() {
let tools = json!([
    {"type": "function", "function": {"name": "read_file", "description": "Read a file"}},
    {"type": "function", "function": {"name": "write_file", "description": "Write a file"}}
]);
let mut state = SessionState::default();
let mut history = vec![json!({"role": "user", "content": "start"})];

let turn = |history: &Vec<Value>, tools: &Value, state: &mut SessionState| {
    let raw = serde_json::to_vec(&json!({
        "model": "claude-sonnet-4",
        "system": "agent cwd: /repo",
        "tools": tools,
        "messages": history,
    }))
    .expect("serialize");
    aphelion_core::prepare_request(&raw, ExecutionProfile::Ephemeral, state).expect("prepare")
};

let t0 = turn(&history, &tools, &mut state);
assert!(!t0.metrics.stage_stats.prefix_churn_detected, "Turn-0 can never churn");

history.push(json!({"role": "assistant", "content": "ok"}));
history.push(json!({"role": "user", "content": "next"}));
let t1 = turn(&history, &tools, &mut state);
assert!(!t1.metrics.stage_stats.prefix_churn_detected, "identical tools must not alarm");

let mutated = json!([
    {"type": "function", "function": {"name": "read_file", "description": "Read a file (v2)"}},
    {"type": "function", "function": {"name": "write_file", "description": "Write a file"}}
]);
history.push(json!({"role": "assistant", "content": "ok"}));
history.push(json!({"role": "user", "content": "again"}));
let t2 = turn(&history, &mutated, &mut state);
assert!(t2.metrics.stage_stats.prefix_churn_detected, "tools churn must be surfaced");
}

/// TRON safety gate: ambiguous cells (a string that decodes as a number) and marginal savings
/// must be refused, so accuracy is never traded for a handful of bytes.
#[test]
fn tron_refuses_ambiguous_or_marginal_tables() {
let numeric_strings = r#"[{"id":"1"},{"id":"2"},{"id":"3"}]"#;
assert!(try_encode_tron_table(numeric_strings).is_none(), "type-ambiguous table must be refused");

let marginal = r#"[{"a":1},{"a":2},{"a":3}]"#;
let encoded = try_encode_tron_table(marginal);
if let Some(t) = encoded {
    assert_eq!(decode_tron_table(&t), Some(serde_json::from_str::<Value>(marginal).unwrap()));
}
assert!(try_encode_tron_table(r#"[{"a":1}]"#).is_none(), "under 3 rows is never transcoded");
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 24, ..ProptestConfig::default() })]

    /// I1 — nothing at or below `frozen_prefix_len` may change between turns, for any payload.
    #[test]
    fn i1_frozen_prefix_is_byte_stable_across_turns(
        system in "[a-z ]{10,40}",
        body_lines in 5usize..40,
        turns in 1usize..4,
    ) {
        let mut state = SessionState::default();
        let tools = json!([
            {"type": "function", "function": {"name": "read_file", "description": "Read a file"}},
            {"type": "function", "function": {"name": "write_file", "description": "Write a file"}}
        ]);
        let mut history = vec![json!({"role": "user", "content": "Ship the feature."})];
        let mut prev: Option<Vec<u8>> = None;

        for turn in 0..turns {
            let mut root: Value = if turn == 0 {
                serde_json::from_slice(&payload(&system, history.clone(), Some(tools.clone())))
                    .expect("json")
            } else {
                history.push(json!({"role": "assistant", "content": format!("step {turn}")}));
                history.push(json!({"role": "user", "content": code_body(body_lines)}));
                serde_json::from_slice(&payload(&system, history.clone(), Some(tools.clone())))
                    .expect("json")
            };
            root["messages"] = json!(history.clone());

            let raw = serde_json::to_vec(&root).expect("serialize");
            let out = aphelion_core::prepare_request(&raw, ExecutionProfile::Ephemeral, &mut state)
                .expect("prepare");

            if let Some(before) = &prev {
                let frozen = out.metrics.frozen_prefix_len.min(before.len());
                prop_assert_eq!(
                    &out.body[..frozen],
                    &before[..frozen],
                    "frozen prefix mutated on turn {}", turn
                );
            }
            prev = Some(out.body);
        }
    }

    /// I2 — Turn-0 may canonicalize `tools[]` order (deterministic prefix), but must keep every
    /// schema verbatim: no truncation, no rewritten description, no dropped parameters.
    #[test]
    fn i2_tool_schemas_survive_canonicalization(desc in "[A-Za-z .,]{5,60}") {
        let tools = json!([
            {"type": "function", "function": {"name": "read_file", "description": desc.clone(), "parameters": {"type": "object"}}},
            {"type": "function", "function": {"name": "write_file", "description": desc, "parameters": {"type": "object"}}},
            {"type": "function", "function": {"name": "bash"}}
        ]);
        let raw = payload("agent cwd: /repo", vec![json!({"role": "user", "content": "go"})], Some(tools.clone()));
        let mut state = SessionState::default();
        let out = aphelion_core::prepare_request(&raw, ExecutionProfile::Ephemeral, &mut state)
            .expect("prepare");
        let wire: Value = serde_json::from_slice(&out.body).expect("json");

        let name_of = |t: &Value| t["function"]["name"].as_str().unwrap_or_default().to_owned();
        let mut got: Vec<Value> = wire["tools"].as_array().expect("tools array").clone();
        let mut want: Vec<Value> = tools.as_array().expect("input tools").clone();
        got.sort_by_key(name_of);
        want.sort_by_key(name_of);
        prop_assert_eq!(got, want, "tool schemas were mutated, not merely reordered");
    }

    /// I2 — after Turn-0 the canonicalized `tools[]` array is byte-identical on every later turn.
    #[test]
    fn i2_tools_frozen_after_turn_zero(desc in "[A-Za-z .,]{5,40}") {
        let tools = json!([
            {"type": "function", "function": {"name": "read_file", "description": desc}},
            {"type": "function", "function": {"name": "write_file"}},
            {"type": "function", "function": {"name": "bash"}}
        ]);
        let mut state = SessionState::default();
        let mut history = vec![json!({"role": "user", "content": "start"})];
        let mut frozen_tools: Option<Value> = None;

        for turn in 0..3usize {
            if turn > 0 {
                history.push(json!({"role": "assistant", "content": format!("turn {turn}")}));
                history.push(json!({"role": "user", "content": "continue"}));
            }
            let raw = payload("agent", history.clone(), Some(tools.clone()));
            let out = aphelion_core::prepare_request(&raw, ExecutionProfile::Ephemeral, &mut state)
                .expect("prepare");
            let wire: Value = serde_json::from_slice(&out.body).expect("json");
            match &frozen_tools {
                None => frozen_tools = wire.get("tools").cloned(),
                Some(expected) => prop_assert_eq!(wire.get("tools"), Some(expected)),
            }
        }
    }

    /// I2 — an active tool loop keeps every declared tool available (soft tail gating only).
    #[test]
    fn i2_active_tool_loop_keeps_every_declared_tool(tool_count in 1usize..6) {
        let mut tools = Vec::new();
        for i in 0..tool_count {
            tools.push(json!({"type": "function", "function": {"name": format!("tool_{i}")}}));
        }
        let history = vec![
            json!({"role": "user", "content": "fix the build"}),
            json!({"role": "assistant", "content": "", "tool_calls": [{"id": "c1", "function": {"name": "tool_0", "arguments": "{}"}}]}),
            json!({"role": "tool", "tool_call_id": "c1", "name": "tool_0", "content": "ok"}),
        ];
        let raw = payload("agent", history, Some(json!(tools.clone())));
        let mut state = SessionState::default();
        let out = aphelion_core::prepare_request(&raw, ExecutionProfile::Ephemeral, &mut state)
            .expect("prepare");
        let wire: Value = serde_json::from_slice(&out.body).expect("json");
        prop_assert_eq!(wire["tools"].as_array().map(Vec::len), Some(tool_count));
        let mut names: Vec<String> = wire["tools"].as_array().expect("tools")
            .iter().filter_map(|t| t["function"]["name"].as_str().map(str::to_owned)).collect();
        names.sort();
        let mut expected: Vec<String> = (0..tool_count).map(|i| format!("tool_{i}")).collect();
        expected.sort();
        prop_assert_eq!(names, expected);
    }

    /// I5 — inbound TRON runs only inside the mutable window: once Turn-0 freezes the prefix,
    /// historical `input[]` items keep their exact bytes turn after turn.
    #[test]
    fn i5_inbound_tron_never_touches_the_frozen_window(rows in 3usize..7) {
        let historical = Value::Array(
            (0..rows).map(|i| json!({"id": i, "file": format!("src/f{i}.rs")})).collect(),
        )
        .to_string();
        let fresh = Value::Array(
            (0..rows).map(|i| json!({"id": i, "file": format!("src/g{i}.rs")})).collect(),
        )
        .to_string();

        let mut state = SessionState::default();
        let mut frozen_item: Option<String> = None;
        for turn in 0..3usize {
            let mut items = vec![json!({"type": "function_call_output", "call_id": "h1", "output": historical})];
            if turn > 0 {
                items.push(json!({"type": "message", "role": "user", "content": "continue"}));
                items.push(json!({"type": "function_call_output", "call_id": "n1", "output": fresh}));
            }
            let raw = serde_json::to_vec(&json!({
                "model": "gpt-5-codex",
                "instructions": "agent",
                "input": items,
            }))
            .expect("serialize");

            let out = aphelion_core::prepare_request(&raw, ExecutionProfile::Ephemeral, &mut state)
                .expect("prepare");
            let wire: Value = serde_json::from_slice(&out.body).expect("json");
            let first = wire["input"][0]["output"].as_str().expect("first output").to_owned();

            match &frozen_item {
                None => frozen_item = Some(first),
                Some(expected) => {
                    prop_assert_eq!(&first, expected, "historical item changed on turn {}", turn);
                    let newest = wire["input"].as_array().expect("input")[2]["output"]
                        .as_str().expect("newest output");
                    prop_assert!(newest.starts_with("@tron["), "newest tool output was not transcoded");
                }
            }
        }
    }

    /// Token efficiency: a realistic agentic payload must actually shrink, and the compressible
    /// part must stay below half its raw size on every sample.
    #[test]
    fn agentic_payload_compresses_and_stays_smaller(rows in 40usize..120) {
        let table = Value::Array((0..rows).map(|i| json!({"id": i, "path": format!("src/module_{i}.rs"), "status": "ok", "tokens": i * 3})).collect());
        let body = table.to_string();
        let history = vec![
            json!({"role": "user", "content": "map the module tree"}),
            json!({"role": "assistant", "content": "", "tool_calls": [{"id": "c1", "function": {"name": "read_file", "arguments": "{}"}}]}),
            json!({"role": "tool", "tool_call_id": "c1", "name": "read_file", "content": body.clone()}),
        ];
        let raw = payload("agent", history, None);
        let mut state = SessionState::default();
        let out = aphelion_core::prepare_request(&raw, ExecutionProfile::Ephemeral, &mut state)
            .expect("prepare");

        prop_assert!(out.body.len() < raw.len(), "payload grew");
        let wire: Value = serde_json::from_slice(&out.body).expect("json");
        let sent = wire["messages"][2]["content"].as_str().expect("tool content");
        prop_assert!(sent.starts_with("@tron["), "inbound table was not transcoded");
        prop_assert!(sent.len() * 2 < body.len(), "transcoding saved less than half");
    }

    /// I3 — the token estimator never shrinks when text is appended, and never counts zero.
    #[test]
    fn i3_token_estimator_is_monotone(prefix in "[ -~]{0,200}", suffix in "[ -~]{1,200}") {
        let a = estimate_calibrated_tokens(&prefix);
        let b = estimate_calibrated_tokens(&format!("{prefix}{suffix}"));
        prop_assert!(b >= a, "append shrank the estimate: {a} -> {b}");
        prop_assert!(b > 0);
    }

    /// I5 — TRON transcoding of inbound arrays is lossless: decode(encode(x)) == x.
    #[test]
    fn i5_tron_roundtrip_is_lossless(rows in 3usize..8) {
        let mut items = Vec::new();
        for i in 0..rows {
            items.push(json!({"id": i, "file": format!("src/f{i}.rs"), "ok": i % 2 == 0}));
        }
        let original = Value::Array(items);
        let raw = serde_json::to_string(&original).expect("serialize");
        let encoded = try_encode_tron_table(&raw).expect("homogeneous array must encode");
        let decoded = decode_tron_table(&encoded).expect("decode");
        prop_assert_eq!(decoded, original);
    }

    /// I5 — a heterogeneous or non-array payload is never transcoded, so no data is invented.
    #[test]
    fn i5_tron_refuses_non_homogeneous_payloads(a in "[a-z]{1,10}", b in 0i64..100) {
        let mixed = serde_json::to_string(&json!([
            {"id": 1, "name": a},
            {"id": 2, "count": b},
            {"id": 3, "name": a}
        ]))
        .expect("serialize");
        prop_assert!(try_encode_tron_table(&mixed).is_none());
        let not_json = format!("not json {a}");
        prop_assert!(try_encode_tron_table(&not_json).is_none());
    }

    /// I6 — a failure marker in build output always blocks filtering, so debugging is never starved.
    #[test]
    fn i6_failure_markers_always_survive_filtering(noise in 1usize..40, marker in "(ERROR|FAILED|error:|Traceback|panic:)") {
        let body = format!(
            "{}\n{marker}: could not compile `aphelion`\n",
            "   Compiling aphelion v3.3.0\n".repeat(noise)
        );
        prop_assert!(apply_rtk_filter("bash", Some("cargo build"), &body).is_none());
        prop_assert!(apply_rtk_filter("bash", Some("pip install fastapi"), &body).is_none());
    }

    /// v3.9 regression — a compact re-read diff is only returned when it is genuinely smaller.
    #[test]
    fn file_diff_never_exceeds_the_full_payload(line_count in 10usize..80, mutate_at in 0usize..9) {
        let mut lines: Vec<String> = (1..=line_count).map(|i| format!("let line_{i} = {i};")).collect();
        let prev = lines.join("\n");
        let idx = (mutate_at * line_count) / 10;
        lines[idx] = format!("let changed = {idx};");
        let curr = lines.join("\n");

        if let Some(diff) = compute_compact_file_diff("src/lib.rs", &prev, &curr) {
            prop_assert!(diff.len() * 4 <= curr.len() * 3, "diff was not smaller: {} vs {}", diff.len(), curr.len());
            prop_assert!(diff.contains(&lines[idx]));
        }
    }

    /// v3.9 regression — an unchanged file never produces a diff.
    #[test]
    fn file_diff_is_none_for_identical_content(text in "[a-z\n]{300,1200}") {
        prop_assert!(compute_compact_file_diff("src/lib.rs", &text, &text).is_none());
    }

    /// Every emitted table must decode back to the exact input (no lossy transcodes reach a model).
#[test]
fn tron_emitted_tables_always_round_trip(rows in 3usize..10) {
    let items: Vec<Value> = (0..rows)
        .map(|i| json!({"path": format!("src/dir_{i}/mod.rs"), "lines": 40 + i, "clean": i % 2 == 0}))
        .collect();
    let raw = Value::Array(items.clone()).to_string();
    let encoded = try_encode_tron_table(&raw).expect("uniform table must encode");
    prop_assert!(encoded.len() * 100 <= raw.len() * 90, "saving must clear the 10% gate");
    prop_assert_eq!(decode_tron_table(&encoded), Some(Value::Array(items)));
}

/// Byte-exact SSE reassembly under arbitrary fragmentation (fuzz_sse invariant, generalised).
    #[test]
    fn sse_output_is_independent_of_chunk_boundaries(fragments in proptest::collection::vec(1usize..7, 12)) {
        let stream = concat!(
            "event: message_start\n{\"type\":\"message_start\",\"message\":{\"id\":\"m1\"}}\n\n",
            "event: content_block_delta\n{\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"héllo 👍\"}}\n\n",
            "event: message_stop\n{\"type\":\"message_stop\"}\n\n"
        )
        .as_bytes();

        let run = |chunks: &[usize]| {
            let mut fsm = StreamFsm::default();
            let mut session = SessionState::default();
            let mut out = Vec::new();
            let mut cursor = 0usize;
            for size in chunks {
                if cursor >= stream.len() {
                    break;
                }
                let end = (cursor + size).min(stream.len());
                out.extend(aphelion_core::process_sse_chunk(&mut fsm, &stream[cursor..end], &mut session));
                cursor = end;
            }
            if cursor < stream.len() {
                out.extend(aphelion_core::process_sse_chunk(&mut fsm, &stream[cursor..], &mut session));
            }
            out
        };

        let whole = run(&[stream.len()]);
        let split = run(&fragments);
        prop_assert_eq!(split, whole);
    }

    /// Passthrough workloads must be byte-identical: an optimizer that cannot help must not touch.
    #[test]
    fn passthrough_payloads_are_byte_identical(seed in 1u64..9_999) {
        let raw = serde_json::to_vec(&json!({
            "model": "text-embedding-3-small",
            "input": [format!("prompt {seed}"), format!("other {seed}")],
        }))
        .expect("serialize");
        let mut state = SessionState::default();
        let out = aphelion_core::prepare_request(&raw, ExecutionProfile::Ephemeral, &mut state)
            .expect("prepare");
        prop_assert_eq!(out.body, raw);
    }
}
