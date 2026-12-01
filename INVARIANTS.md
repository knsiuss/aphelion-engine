# INVARIANTS.md — what Aphelion guarantees, and how each claim is checked

Six hard invariants are declared in `AGENTS.md`. This file records, for every one of them and for
the ones that were only implicit, **where the guarantee is enforced, what proves it, and which
counterexample was found**. "Proved" here means: a universally quantified property test
(`tests/properties_v40.rs`, `proptest`) plus a structural argument for why no other code path can
break it. Anything weaker is labelled a gap, not a guarantee.

Run the whole evidence set with:

```
cargo test --workspace                 # includes properties_v40 and the historical suites
cargo bench --bench core_latency       # latency budget for I-1..I-6 at 10/50/200 KB
```

---

## I1 — Frozen-prefix byte immutability

**Claim.** Bytes at offsets `< frozen_prefix_len`, and anything inside a `cache_control`
breakpoint, never change for the life of a session epoch.

**Enforcement.** `canonicalizer::apply_prefix_lock` freezes `frozen_prefix_bytes` on Turn-0 and
replays them verbatim on Turn-N. Every mutating stage bounds itself by
`NormalizedRequest::mutable_ingress_start()` (`ingress_opt`, `compressor`,
`verifier`). The only sanctioned way to rewrite history is `compaction::run_amortized_compaction`,
which increments `compaction_epoch` and re-commits — i.e. it starts a *new* epoch instead of
mutating the current one.

**Proof.** `i1_frozen_prefix_is_byte_stable_across_turns` asserts
`out[..frozen] == prev[..frozen]` over random system prompts, body sizes and turn counts;
`tests/prefix_invariance.rs::fifteen_turn_append_only_prefix_byte_invariance` covers the
15-turn trajectory.

**Counterexample found.** `tron_codec::transcode_inbound_tool_results` walked *every* item of an
OpenAI Responses `input[]` array, including items already inside the frozen prefix. It was dead
code, so nothing broke yet; wiring it naively would have mutated the prefix in the middle of an
epoch. It now takes an explicit `mutable_start` window, and
`i5_inbound_tron_never_touches_the_frozen_window` pins the behaviour.

## I2 — No `tools[]` mutation after Turn-0

**Claim.** Outbound `tools[]` schemas and descriptions are never truncated or deleted after
Turn-0; the active tool space narrows only through RoPE-tail prose.

**Enforcement.** Turn-0 canonicalization sorts keys and sorts the `tools[]` array
deterministically (`sort_tools_deterministically`) — a permutation, not an edit. Afterwards
`composer` re-emits the frozen array unchanged, and `economizer` emits a
`[Active Tool Scope: ...]` tail directive instead of touching the schemas.

**Proof.** `i2_tool_schemas_survive_canonicalization` (schema content preserved under
reordering), `i2_tools_frozen_after_turn_zero` (byte-stable from Turn-1 on),
`i2_active_tool_loop_keeps_every_declared_tool` (every declared tool still present during a tool
loop).

**Counterexample found.** The first version of the property asserted input *order* and failed:
Turn-0 legitimately sorts `tools[]`. The invariant is about content, not order — the test now
encodes that distinction instead of weakening the check.

## I3 — BPE-calibrated, amortized reclamation only

**Claim.** Compaction never runs on `bytes / 4` heuristics, and only when the reclaimed tokens pay
for the cache rewrite they invalidate.

**Enforcement.** `diet_gc::estimate_calibrated_tokens` is the single estimator for thresholds.
`diet_gc::reclaim_is_amortized` is the single break-even predicate:
`(total - stale) * 10 < stale * projected_turns`, integer-only so no float rounding decides
whether an epoch is thrown away. `compaction::should_compact_with_tail` is the only caller.

**Proof.** `i3_token_estimator_is_monotone` (appending text never shrinks the count);
`tests/fuzz_sse.rs::invariant_3_and_5_diet_watermark_syntax_mask_and_tron` for the watermark.

**Counterexample found.** Two divergent implementations of the same inequality existed: a float
version in `compaction` and an integer version in `prefix_ledger::should_run_macro_compaction`
that nothing called. Drift between them was undetectable because the dead one never ran. They are
now one function.

**Gap (documented, not a regression).** The `AgentDiet` in-place tombstone pass described in
`ARCHITECTURE.md` §3.2 was never reachable: by construction it could only rewrite messages below
`last_cached_msg_idx`, and rewriting historical turns without an epoch rollover violates I1.
Historical reclamation is therefore delivered exclusively by the checkpoint rollover. The dead
duplicate was removed rather than wired, because wiring it as written would have broken I1.

## I4 — Lifecycle cold-start guard

**Claim.** `ExecutionProfile::Ephemeral` (`cli_wrap`) never loads ONNX Runtime sessions.

**Evidence.** **Vacuously true today.** There is no ONNX/`ort` code in the tree: `slm-onnx` is a
feature flag on `aphelion-core` with no implementation behind it. The guard cannot be violated
because the loader does not exist. `grep -rn "ort::\|onnxruntime" crates` returns nothing.

**Gap.** The compiled-SLM path is decision-only: `economizer::evaluate_compiled_slm_route` sets
`ir.slm_route = CompiledSlm { .. }` and telemetry records `slm_routed`, but nothing dispatches to
a sidecar. `economizer::validate_slm_output` guarded a caller that never existed; it was removed
with the rest of the dead surface. Until a caller lands, I4 stays satisfied and unexercised.

## I5 — Syntax masking and format-safe compression only

**Claim.** Code fences, inline code, JSON/XML, stacktraces and `tools[]` are `Protected`.
`tron_codec` transcodes **only** inbound homogeneous JSON arrays inside `tool_result` payloads;
outbound `tool_calls` stay standard JSON.

**Enforcement.** `compressor` masks protected spans before rewriting; `tron_codec` refuses any
array that is not homogeneous with identical keys or that sits below the mutable window.

**Proof.** `i5_tron_roundtrip_is_lossless` (`decode(encode(x)) == x` for arbitrary homogeneous
arrays), `i5_tron_refuses_non_homogeneous_payloads` (heterogeneous arrays and non-JSON are left
alone), plus the existing `invariant_3_and_5_*` and `sse_one_byte_and_random_fragmentation_*`
tests.

**Counterexample found.** `transcode_inbound_tool_results` — the function that implements the
`tool_result` and Responses `input[]` half of this invariant — had **zero call sites**. Inbound
tables were therefore transcoded only when they happened to look like a `File:` payload, so
Anthropic `tool_result` blocks and Responses `function_call_output` items were sent verbatim. It
is now wired in the `AgenticLoop` stage behind `PipelineFlags::tron_codec`, bounded by the
mutable window.

## I6 — Never starve debugging

**Claim.** Stacktraces, failing test output and circuit-breaker trips escalate to `DEEP` and
disable thought-stream priming; filtering never hides a failure.

**Enforcement.** `rtk_filters` bails out (`None`) on any failure marker;
`economizer::check_error_loop` and `verifier::analyze_and_anchor` set `Complexity::Deep`;
`composer` suppresses prefill/priming when `complexity_deep`; the proxy escalates the combo to the
frontier model from `complexity_deep || circuit_breaker_tripped`.

**Proof.** `i6_failure_markers_always_survive_filtering` — for any amount of build noise, a
payload containing `ERROR`, `FAILED`, `error:`, `Traceback` or `panic:` is returned unfiltered.

**Counterexample found (documentation drift).** `tier_router::should_escalate_to_frontier` also
checked the failure marker in the tail, but was never called; the live escalation path already
covers the same ground through `economizer`/`verifier` → `complexity_deep`. The dead duplicate was
removed so the enforced rule has exactly one expression.

---

## Implicit invariants (previously unstated, now pinned)

| # | Invariant | Where | Test |
| :-- | :--- | :--- | :--- |
| P1 | Passthrough workloads are byte-identical | `workload::is_passthrough_path` → `composer` | `passthrough_payloads_are_byte_identical` |
| P2 | SSE output is independent of chunk boundaries | `stream_fsm` | `sse_output_is_independent_of_chunk_boundaries`, `fuzz_sse` |
| P3 | A re-read diff is only emitted when strictly smaller (< 75 %) | `file_diff::compute_compact_file_diff` | `file_diff_never_exceeds_the_full_payload`, `file_diff_is_none_for_identical_content` |
| P4 | Token compression must actually reduce bytes | `ingress_opt`, `tron_codec` | `agentic_payload_compresses_and_stays_smaller` |
| P5 | A stateless side-call never warms or forks a session | `tier_router::is_stateless_side_call` | `tests/improvements_v39.rs` |
| P6 | A pinned session model never rotates under round-robin | `combo_pool::pin_session_model` | `tests/sticky_cache_v39.rs` |

---

## Dead surface removed in this pass

Every item below had zero call sites (verified by static reachability over `crates/`, `tests/`,
`bench/`), so removal is behaviour-preserving: `diet_gc::compact_if_amortized` and its exclusive
helpers, `prefix_ledger::should_run_macro_compaction`, `defaults::DEFAULT_SSE_LOOP_MIN_REPS`,
`prefix_ledger::LedgerKey::active_key`, `headers::decode_incoming_body`,
`combo_pool::{resolve_slots, resolve_slots_with_vault}`, `compaction::should_compact`,
`tier_router::should_escalate_to_frontier`, `economizer::validate_slm_output`,
`cli_audit::run_audit_summary`, and the `reasoning_to_action_ratio` / `ast_bloat_delta` /
`cost_savings_pct` telemetry accessors.

---

## Removed in v3.11 (product-scope reduction)

| Removed | Lines | Why |
| :--- | ---: | :--- |
| `crates/core/src/optical_history.rs` (`AgentOCR` rasterizer) | 203 | Required `fontdue` + `png` inside the Sans-I/O core; only paid off on vision backends, and no fixture ever exercised it in CI. |
| `bench/harness` (9-stage ablation runner) | 663 | Reproduced the published tables in `BENCHMARKS.md`; `benches/core_latency.rs` remains as the enforced latency gate. |
| `crates/distill` (LoRA/SFT exporter) | 136 | Exported a dataset nothing consumed; the compiled-SLM path it fed had no dispatcher. |
| `bench/vllm_probe` (Prometheus GPU probe) | 87 | White-box vLLM verification only; no CI job ran it. |
| `crates/adapters/ffi_wasm` (`cdylib`/`staticlib`) | 109 | No consumer in the repo; the shipped integration is `packages/middleware-js`. |

Consequences, stated plainly:

* `PipelineFlags::optical_history` is gone, so the safe-mode matrix has six stages, not seven.
* The compiled-SLM route stays decision-plus-telemetry only. Nothing regressed, but nothing was
  gained either — there is still no executor.
* `fontdue` and `png` left the dependency graph entirely.
* Invariant 5 loses its rasterization clause; the masking clauses for prose, TRON and `tools[]`
  are unchanged and still property-tested.

Net source change across v3.10 + v3.11: **12,586 → 11,064 lines of `src` (−12.1 %)**, with
`cargo test --workspace` at 28 suites / 88 tests and `cargo clippy --workspace --all-targets --
-D warnings` clean. Static reachability now reports **zero** unreferenced public items.

---

## v3.12 — two guarantees promoted from prose to code

**Cache-churn alarm (`prefix_churn_detected`).** `FrozenSessionRecord::frozen_tools_hash` captures
XXH3 of the outbound `tools[]` at freeze time and persists it with the prefix record. Any later turn
whose `tools[]` fingerprint differs sets `StageStats::prefix_churn_detected`, which lands in the
telemetry badges as `PREFIX_CHURN`. This does not prevent the churn — the client did it — but it
turns the single most expensive silent failure in agent proxies into an observable event.
Proof: `tools_churn_is_detected_and_stable_tools_stay_quiet`.

**TRON emit gate.** A table is emitted only when `decode(encode(x)) == x` *and* the encoded form is
at least 10% smaller than the input. Type-ambiguous cells (the string `"123"`, `"true"`, `"null"`)
are refused because the decoder would coerce them; the payload stays plain JSON. This converts the
documented −14pp accuracy risk of tabular transcoding into an impossible state.
Proof: `tron_refuses_ambiguous_or_marginal_tables`, `tron_emitted_tables_always_round_trip`.
