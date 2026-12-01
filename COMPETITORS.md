# COMPETITORS.md — where Aphelion stands, measured against primary sources

Research method: three parallel scouts searched official docs, GitHub READMEs, release notes and
issue trackers for (a) LLM gateways/proxies, (b) token/context compression and semantic caching,
(c) coding-agent harnesses and their user complaints. Every claim below carries its source.
Nothing here is a marketing comparison; unverified numbers are marked as claims, not facts.

---

## 1. The landscape

### LLM gateways / proxies

| Product | What it does | Differentiator | What it does not do (vs Aphelion) |
| :--- | :--- | :--- | :--- |
| [LiteLLM](https://docs.litellm.ai/docs/proxy/caching_semantic) | 100+ providers, spend logs, virtual keys, Redis cooldowns | Provider breadth, team spend control | No prefix/KV preservation; own docs call semantic cache unfit for agents; no tool-result transcoding or gating |
| [Bifrost](https://github.com/maximhq/bifrost) | Go gateway, 23+ providers, failover/LB, MCP gateway | ~11 µs overhead at 5k RPS, single binary | Routing only: no compaction, no cache-aware failover, no tool gating |
| [Portkey](https://portkey.ai/docs/product/ai-gateway/cache-simple-and-semantic) | Node gateway + hosted plane, guardrails | Config/guardrail model | Semantic cache limited to "<8,191 tokens and ≤4 messages", needs a vector DB |
| [Helicone](https://github.com/Helicone/ai-gateway) | Rust gateway + observability | Logging-first, zero markup | In maintenance mode; no context optimization |
| [Kong AI Gateway](https://developer.konghq.com/plugins/ai-semantic-cache/) | Nginx/Lua: AI proxy, semantic cache, token limits | Enterprise API governance | Semantic cache is Enterprise-only; no token reduction |
| [OpenRouter](https://openrouter.ai/docs/guides/best-practices/prompt-caching) | SaaS router, provider fallback | Uptime routing, one bill | SaaS only, no local prefix control, TTL not translated |
| [Cloudflare AI Gateway](https://developers.cloudflare.com/ai-gateway/features/caching/) | Edge proxy, SHA-256 exact cache | Zero infra | Exact match only; Anthropic Messages can 400 on dynamic routes |
| [Envoy AI Gateway](https://aigateway.envoyproxy.io/docs/) | K8s CRDs on Envoy, token rate limits | Standards-grade data plane | Explicitly: no budgets, no dashboard, no semantic cache |

### Compression / caching

| Product | Technique | Measured result |
| :--- | :--- | :--- |
| [LLMLingua / LongLLMLingua / LLMLingua-2](https://llmlingua.com/llmlingua.html), [arXiv 2403.12968](https://arxiv.org/abs/2403.12968) | Small-LM perplexity + budget controller; v2 is a distilled token classifier | 20x compression at −1.5% GSM8K; +21.4% RAG at ¼ tokens; 1.6–2.9x faster |
| [GPTCache](https://github.com/zilliztech/GPTCache) | Embedding + vector-store semantic cache | Reuses answers; sensitive to thresholds |
| [Redis LangCache](https://redis.io/blog/fall-release-2025/) | Managed semantic cache | Claimed 70% hit rate, 4x faster |
| [TOON](https://github.com/toon-format/toon) | JSON → indentation + CSV-style tables | 43.6% fewer tokens (weather), 42.6% at ~parity accuracy — but "only useful when serializing an array of unnested objects" |
| [TRON](https://arxiv.org/abs/2605.29676) | JSON superset with class definitions | −27% tokens, but −14pp accuracy in agentic loops |

### Coding-agent proxies

| Product | What it does | Gap Aphelion can exploit |
| :--- | :--- | :--- |
| [claude-code-router](https://github.com/musistudio/claude-code-router) | Local gateway, profiles per harness, header/body routing, retries | No prefix/KV preservation, no transcoding, no per-harness learning |
| [9Router](https://github.com/decolua/9router) | Router + heuristic "token saver" on git diff/grep/ls, 3-tier fallback, multi-account | Compression is lossy heuristics; no BPE budget, no cache-safe rewrite |
| [ccusage](https://github.com/ryoppippi/ccusage) | Offline cost analysis of 20+ CLIs' JSONL | Read-only: measures cost, never prevents it |
| [ccflare](https://github.com/snipeship/ccflare) · [claude-rotate](https://github.com/dragonflyuk/claude-rotate) | Multi-account OAuth proxies, quota-based switching | Rotation is time-based (`SESSION_DURATION_MS=18000000`), not prefix-aware |
| [mcp-tool-filter](https://github.com/Portkey-AI/mcp-tool-filter) | Filters which tools an MCP server exposes | Mutates `tools[]`, which invalidates the prompt cache |

---

## 2. What users actually complain about (verbatim, from issue trackers)

1. **Tool-list churn destroys the cache**: "mid-conversation changes to the tool/MCP/agent list … multiple full-price cache rewrites (each ~780K-860K tokens, billed at the 2x cache-write rate)". Aphelion already forbids this (I2) — but until v3.12 it did not *report* it when the client caused it.
2. **Billing-hash substitution breaks the prefix**: "`cch=XXXXX` billing hash values across all message content … Once broken, never self-heals."
3. **Gateways report zero cache usage**: "cache_creation_input_tokens and cache_read_input_tokens are always 0 in every API response" (0.23% hit rate) — the breakage was invisible until a token audit.
4. **Semantic cache corrupts agents**: "every turn matches the previous turn's cached entry and the client replays a stale response… an agent repeating the same tool call over and over."
5. **Tool-schema 400s and dilution**: "tools.17.custom.input_schema … must match JSON Schema draft 2020-12"; "server exposes 8 tools, `/mcp` panel shows 160".
6. **Compaction can bust the cache**: "A compacted context … completely busts your token cache anyway since your prefix no longer matches."

---

## 3. Where Aphelion is already ahead

* **Prefix immutability is enforced and property-tested** (`INVARIANTS.md` I1), while every gateway
  above merely *hopes* caching works. Complaint #3 cannot happen here: the prefix is replayed from
  `PrefixLedger` and verified byte-for-byte every turn.
* **Soft tool-gating instead of schema mutation** (I2) — the failure mode of `mcp-tool-filter`.
* **Nothing lossy leaves the process**: TRON emission now requires an exact round-trip *and* a ≥10%
  byte win, which is exactly the −14pp accuracy trap TRON's own paper reports.
* **Cache-safe combos**: sticky session-model pinning (v3.9) already prevents round-robin from
  thrashing the cache, which ccflare/claude-rotate still do by design.
* **Six-stage pipeline in a sans-I/O core** with a `<3ms` p50 gate on 50 KB, versus Python gateways.

## 4. Where Aphelion is behind (ranked)

| # | Gap | Why it matters | Effort |
| :-- | :--- | :--- | :--- |
| G1 | **Cache accounting in the dashboard** (cache_read vs cache_creation, hit %, prefix-diff alarms, $ per turn) | Complaint #3 is the top invisible failure; we detect churn now but do not chart it | S |
| G2 | **Prefix-affinity failover** — pin provider/account by prefix fingerprint, migrate only at an epoch boundary | Failover lands on a cold cache and silently re-bills the suffix | M |
| G3 | **Tool-budget governor + JSON-Schema 2020-12 sanitizer** | Fixes 400s (#5) and dilution; needs *soft* gating to stay cache-safe | S |
| G4 | **Spend attribution / 5-hour block burn projection** | ccusage-style visibility without interception | S |
| G5 | **Pre-flight admission control** (token budget + loop breaker before dispatch, not after) | Bifrost/Envoy enforce post-hoc; research asks for pre-request | M |
| G6 | **Dialect cache-directive translation** (`cache_control` ↔ `prompt_cache_breakpoint` ↔ `cachePoint`) with a ≤4-breakpoint budget | Cross-dialect caching is inconsistent today | M |
| G7 | **Line-level pruner on incoming observations only** (−23–54% tokens, SWE-Bench Verified) | Larger compression win than TRON, without touching the prefix | L |

## 5. Counter-evidence worth taking seriously

The compression literature (arXiv 2609.22114) reports that **tool-schema filtering is the only
unambiguously positive lever** (21K–57K tokens/turn) while content compression saves ~2% of the
cached prefix per turn but compounds quadratically. Aphelion's invariant I2 forbids mutating
`tools[]`, which is right for *mid-session* safety, but the Turn-0 side of that invariant is where
the winning move lives: pruning provably impossible tool domains **before** the freeze. That is the
one place where the roadmap should consider going further than the current design.

---

## 6. Implemented from this research (v3.12)

1. **Cache-churn alarm** (G1, first half): `tools_fingerprint()` is captured at freeze time and
   compared on every later turn; a client rewriting `tools[]` sets `StageStats::prefix_churn_detected`,
   which surfaces as a `PREFIX_CHURN` badge in telemetry and is persisted with the prefix record, so
   the signal survives a restart. Tests: `tools_churn_is_detected_and_stable_tools_stay_quiet`.
2. **TRON emit gate** (research item 4): `try_encode_tron_table` now decodes its own output and
   requires an exact round-trip *and* ≥10% byte saving, otherwise it falls back to plain JSON.
   Type-ambiguous cells (`"123"` decoding as a number) are refused. Tests:
   `tron_refuses_ambiguous_or_marginal_tables`, `tron_emitted_tables_always_round_trip`.

Next, in order: G1 (dashboard charts), G2 (prefix-affinity failover), G4 (spend attribution),
G3 (schema sanitizer), then G5.
