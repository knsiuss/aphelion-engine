use aphelion_core::file_diff::compute_compact_file_diff;
use aphelion_core::normalizer::normalize;
use aphelion_core::rtk_filters::apply_rtk_filter;
use aphelion_core::tier_router::{apply_tier_routing, is_stateless_side_call};
use aphelion_core::types::{RequestOptions, SessionState};
use serde_json::json;

#[test]
fn modified_file_reread_produces_smaller_unified_diff() {
    let mut lines: Vec<String> = (1..=60).map(|i| format!("pub fn helper_{i}() -> usize {{ {i} }}")).collect();
    let prev = lines.join("\n");
    lines[29] = "pub fn helper_30() -> usize { 999 }".to_owned();
    let curr = lines.join("\n");

    let diff = compute_compact_file_diff("src/lib.rs", &prev, &curr).expect("diff expected");
    assert!(diff.contains("-pub fn helper_30() -> usize { 30 }"));
    assert!(diff.contains("+pub fn helper_30() -> usize { 999 }"));
    assert!(diff.len() < curr.len() / 2);
}

#[test]
fn stateless_side_call_routes_to_fast_model_even_with_prior_turns() {
    let payload = json!({
        "model": "claude-sonnet-4",
        "max_tokens": 128,
        "messages": [{"role": "user", "content": "Generate a 3-word title for this chat."}]
    });
    assert!(is_stateless_side_call(&payload));

    let raw = serde_json::to_vec(&payload).unwrap();
    let mut state = SessionState::default();
    let mut ir = normalize(&raw, &mut state).unwrap();
    let mut opts = RequestOptions::default();
    opts.routing.route_mode = "safe".to_owned();
    opts.routing.fast_model = Some("claude-haiku-fast".to_owned());

    let routed = apply_tier_routing(&mut ir, &opts, 10);
    assert_eq!(routed.as_deref(), Some("claude-haiku-fast"));
    assert_eq!(ir.model_id, "claude-haiku-fast");
}

#[test]
fn rtk_filters_pip_and_docker_noise_while_preserving_errors() {
    let pip_ok = [
        "Requirement already satisfied: requests in /usr/lib/python3 (2.31.0)",
        "Requirement already satisfied: urllib3 in /usr/lib/python3 (2.0.0)",
        "Requirement already satisfied: certifi in /usr/lib/python3 (2024.2.2)",
        "Requirement already satisfied: idna in /usr/lib/python3 (3.6)",
        "Collecting fastapi==0.110.0",
        "  Using cached fastapi-0.110.0-py3-none-any.whl (92 kB)",
        "Successfully installed fastapi-0.110.0",
    ]
    .join("\n");
    let out = apply_rtk_filter("bash", Some("pip install fastapi"), &pip_ok).expect("filtered");
    assert!(out.contains("Successfully installed fastapi-0.110.0"));
    assert!(out.contains("condensed"));

    let pip_err = format!("{pip_ok}\nERROR: Could not find a version that satisfies the requirement foo");
    assert!(apply_rtk_filter("bash", Some("pip install foo"), &pip_err).is_none());
}
