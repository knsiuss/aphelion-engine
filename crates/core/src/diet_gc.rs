//! BPE-calibrated token accounting for the trajectory diet.
//!
//! Historical reclamation lives in `crate::compaction`: collapsing middle turns requires the
//! atomic `PrefixLedger` epoch rollover that only `run_amortized_compaction` performs, so a
//! second in-place tombstone pass here could only rewrite bytes below the frozen prefix in the
//! same epoch and silently invalidate the upstream KV cache.

/// Cache amortization watermark calibrated in BPE tokens (never raw `bytes / 4`).
pub const CACHE_AMORTIZATION_WATERMARK_TOKENS: usize = 4_000;

/// Symbol-aware BPE token estimator calibrated to `cl100k_base` / `o200k_base`
/// for code, JSON punctuation, indentation runs, and natural prose.
pub fn estimate_calibrated_tokens(text: &str) -> usize {
    let mut tokens = 0usize;
    let mut word_len = 0usize;
    let mut ws_run = 0usize;

    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            if ws_run > 0 {
                tokens += ws_run.div_ceil(4);
                ws_run = 0;
            }
            word_len += 1;
            if word_len == 4 {
                tokens += 1;
                word_len = 0;
            }
        } else if ch.is_ascii_whitespace() {
            if word_len > 0 {
                tokens += 1;
                word_len = 0;
            }
            if ch == '\n' {
                if ws_run > 0 {
                    tokens += ws_run.div_ceil(4);
                    ws_run = 0;
                }
                tokens += 1;
            } else {
                ws_run += 1;
            }
        } else {
            if word_len > 0 {
                tokens += 1;
                word_len = 0;
            }
            if ws_run > 0 {
                tokens += ws_run.div_ceil(4);
                ws_run = 0;
            }
            tokens += if ch.is_ascii() { 1 } else { 2 };
        }
    }
    if word_len > 0 {
        tokens += 1;
    }
    if ws_run > 0 {
        tokens += ws_run.div_ceil(4);
    }
    tokens
}

/// Returns true when reclaiming `stale_tokens` pays for the cache rewrite it costs.
///
/// The predicate is the 10:1 asymmetric break-even inequality: re-prefilling the surviving
/// context must cost less than a tenth of the cache reads the reclaimed bytes would have
/// generated over the projected remaining turns. Integer-only, so no float rounding decides
/// whether a cache epoch is thrown away.
pub fn reclaim_is_amortized(
    total_tokens: usize,
    stale_tokens: usize,
    projected_future_turns: usize,
    breaker_tripped: bool,
) -> bool {
    if breaker_tripped || stale_tokens == 0 || total_tokens < CACHE_AMORTIZATION_WATERMARK_TOKENS {
        return false;
    }
    let re_prefill_tokens = total_tokens.saturating_sub(stale_tokens);
    let projected_saved_reads = stale_tokens.saturating_mul(projected_future_turns);
    re_prefill_tokens.saturating_mul(10) < projected_saved_reads
}
