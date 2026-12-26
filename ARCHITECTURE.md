# Kawai Architecture

Desktop/mobile app (Tauri) with a React frontend and Rust backend.
The backend also ships as a standalone web server (`kawai-web` crate, Axum, independent deploy — zero Tauri/WebView, `kawai = {default-features=false,features=["web"]}`).

## Goals

- Product: **an AI agents app** — a catalog of specialized agents; each agent = LLM persona + curated toolset from domain crates, composed through `AgentDefinition` tool builders. UI: the **Kawai Workbench** — landing goal-composer hero, then a two-pane run view (left sidebar: progress rail with the goal composer pinned below | deliverable viewer; post-run the composer becomes a follow-up composer — chips + opt-in previous-deliverable quote).
- End state: **desktop + mobile + web from one core**; app logic is 100% shared, only transport and launcher differ per target.
- Current phase: **MVP, desktop-first** (macOS, on-device LLM, remote worker auth: email+password). Scope and priorities live in `AGENTS.md` → "Current phase" + "Roadmap"; the phase defers work, never architecture — the invariants in AGENTS.md are what keeps mobile/web cheap later.
- Frontend: React 19 + TypeScript + Vite + Tailwind v4, in `frontend/` (built to `dist/`, Tauri `frontendDist: "../dist"`). UI components vendored from the main `web/` SPA (markdown renderer, prompt-input, ai-elements). **No AI SDK** — stream events are mapped to UIMessage-part shapes by hand (`features/chat/hooks/use-supervisor-plan.ts` + `lib/ai-types.ts`).
- Backend: Rust, single core logic. Built-in agent composition is owned by the application root (`src-tauri/src/agent_registry.rs`); the reusable orchestration engine consumes an injected `AgentRegistry`.
- Auth: remote email+password against the kawai-server worker (Cloudflare D1 `kawai-auth`) — the client sends only `SHA-256(salt + kawai_vault::encode_string(password))` (the local vault logic stays the derivation core; server never sees the password) and receives an Ed25519 bearer token (7-day) persisted at `<user_data_dir>/auth.token`. Desktop session auto-restores from the token at startup; web sessions are the token in an HttpOnly cookie, verified against the worker with a 60-second in-memory cache (bounded so worker-side revocations — logout, password-reset epoch bump — never outlive it). Login UI in the React frontend (`auth-gate.tsx`).
- LLM: **on-device Gemma 4 via LiteRT-LM is the orchestrator** (decision 2026-08-16). Cloud subagents stream through the hand-rolled OpenAI-compatible SSE client in `crates/foundation/remote-llm` (provider pool with health-aware failover); remote providers are optional configuration. The local model delegates heavy synthesis to cloud subagent tools (`deep_write`, `draft_document`) when a remote LLM is configured. Agent toolsets come from domain crates and are composed by the application root.
- Persistence: local SQLite via `libsql` crate (desktop MVP). Post-MVP: sqld for multi-device sync.

## Layer diagram

```
┌───────────────────────────────────────────────────────────┐
│  REACT 19 + VITE (frontend/ → dist/) — Tailwind v4        │
│  App.tsx → use-supervisor-plan → lib/api.call() /          │
│                            lib/stream.streamOperation()   │
├───────────────────────────────────────────────────────────┤
│  FRONTEND ABSTRACTION (Tauri-only, no platform branching) │
│  @tauri-apps/api/core.invoke  (RPC)                       │
│  @tauri-apps/api/core.Channel (streaming)                 │
│  ai-types.ts : local UIMessage/part type shim (no ai-sdk) │
├───────────────────────┬───────────────────────────────────┤
│  Desktop / Mobile     │  Web (kawai-web, independent)     │
│  Tauri Channel+invoke │  HTTP fetch + SSE (cookie auth)   │
├───────────────────────┴───────────────────────────────────┤
│  BACKEND WRAPPERS (Rust, thin, no business logic)         │
│  commands.rs #[tauri::command]  │  web.rs Axum routes     │
│  (resolve identity at the edge → pass user_id into logic) │
│  desktop feature: tauri/*       │  web feature: axum/*    │
├───────────────────────────────────────────────────────────┤
│  CORE LOGIC (Rust, pure, platform-agnostic)               │
│  logic.rs : fn() -> T  |  fn() -> Stream<Event>           │
│  auth.rs  : bearer-token session + dotenv loader          │
├───────────────────────────────────────────────────────────┤
│  per-user local SQLite (libsql Builder::new_local)         │
└───────────────────────────────────────────────────────────┘
```

## Request flow — Supervisor end-to-end

What happens when a user sends a prompt. The Supervisor (`kawai-router`) is the **sole desktop execution path**: every plan is executed by a deterministic Rust scheduler against the tool registry. A plan has **three possible authors**: the deterministic template router (`crates/router/src/route.rs` + `crates/engines/desk` — a goal claimed by a registered pipeline, e.g. a single-ticker market analysis, resolves to a Rust-authored `TaskPlan` with zero planner rounds, stamped `TaskPlan.template` and dispatched against the pipeline's own registry via `build_registry_for_plan`), the **static reply path** (a goal whose every token is greeting or self-identity vocabulary — `kawai_router::static_reply_intent` — resolves to a pre-authored localized one-step `direct_reply` plan stamped `direct_greeting`/`direct_identity`, final answer via `WRITER_RAW`: zero LLM calls), or the LLM planner (`plan_task`'s bounded search loop — the default and the fallback). Chat runs end-to-end through the supervisor plan flow (`plan_task` → `execute_supervisor_plan`); conversation history persists via `append_chat_message`.

### Tool discovery — the shared catalog

The planner prompt never carries the catalog. `plan_task` discovers tools in
≤2 bounded search rounds against the **shared tool catalog** — a self-hosted
sqld instance (`toolcatalog`, `127.0.0.1:8084`, data under
`~/.kawai/sqld/toolcatalog/`, managed by `scripts/sqld/run-local.sh`), read
through a per-device embedded replica so discovery also works offline; the
replica is refreshed by `sync_shared_catalog` (`supervisor.rs`). Each hit is
fused vector-cosine + FTS5/BM25 via RRF, then filtered against the toolset
this build can actually dispatch.

- **Auth is one shared Ed25519 JWT key** (`SQLD_AUTH_JWT_KEY_FILE`, raw
  base64url). sqld has no per-token permissions: any valid token grants full
  read/write. This is an accepted risk — the catalog DB can be reseeded in
  full from the repo, so no catalog write is irreversible.
- **The catalog is a curation layer, not the dispatch source of truth.** Which
  tools run is always decided by the local `ToolSet` built per install
  (feature-gated, per-user context); the catalog supplies descriptions,
  schemas and embeddings.
- **One vector space, on-device.** Rows are embedded by the local LiteRT
  embedder (`build_litert_embedder`, EmbeddingGemma, 768-dim) and plan-time
  queries embed with the same engine; any cloud embedding provider would make
  cosine similarity noise.

```mermaid
sequenceDiagram
    autonumber
    actor U as User
    participant FE as Frontend (use-supervisor-plan)
    participant PLAN as commands.rs::plan_task
    participant REG as supervisor::ToolRegistry
    participant EXEC as commands.rs::execute_supervisor_plan
    participant SCHED as kawai-router::run_plan_with_cancel
    participant TOOLS as ToolSet::execute

    U->>FE: type goal, send
    FE->>PLAN: call("plan_task", {goal, sessionId})
    PLAN->>REG: build_supervisor_registry(user, session)
    PLAN->>PLAN: plan_prompt_with_tools(registry) → RemoteLlm
    PLAN->>PLAN: parse_supervisor_plan (extract JSON + validate against registry)
    PLAN-->>FE: validated TaskPlan
    FE->>EXEC: streamOperation("execute_supervisor_plan", {plan, sessionId, streamId})
    EXEC->>SCHED: run_plan_with_cancel(plan, dispatch, limits, cancel)
    loop per wave (max_parallel steps, default 4)
        SCHED->>TOOLS: dispatch(step, resolved_args, inputs)
        TOOLS-->>SCHED: StepResult (+ typed Artifacts)
        SCHED-->>FE: SchedulerEvent (stepStarted/Completed/Failed/Skipped)
    end
    opt side-effect step
        SCHED-->>FE: confirmationRequested (streamId + stepId)
        U->>FE: approve / reject
        FE->>EXEC: respond_supervisor_confirmation
    end
    SCHED-->>FE: PlanCompleted / PlanFailed
    FE->>FE: persist user + assistant messages (append_chat_message)
```

1. **Frontend capture & invoke.** The Workbench's goal composer routes every submission through `features/workbench/hooks/use-workbench.ts` → `features/chat/hooks/use-supervisor-plan.ts`: `plan_task` streams live planning progress and returns a validated `TaskPlan`, then `streamOperation("execute_supervisor_plan", …)` runs it. Events arrive over a Tauri `Channel` as `SupervisorEvent`s (`planStarted`, `stepStarted`, `confirmationRequested`, `stepCompleted`, `stepFailed`, `stepSkipped`, `planCompleted`, `planFailed`) and are folded into `UIMessage[]` parts. There is exactly one execution path.

2. **Planner.** `supervisor::plan_task` renders `plan_prompt_with_tools(registry)` (tool name/kind/description/input-schema per registered tool), streams one completion from the remote pool (`RemoteLlm`), then `parse_supervisor_plan` extracts the JSON and validates it: structural invariants (caps, deps, acyclicity), every step's dispatch key against the `ToolRegistry`, the registry-owned confirmation policy, and each step's `arguments` against the tool's `input_schema` (lightweight JSON-Schema subset — type/required/properties/items — so bad arguments fail at planning time and feed the corrective round instead of surfacing mid-execution). Invalid plans never reach execution. The submit gate (`logic::topup::billing_gate`) runs first: online it is fail-closed (worker balance ≤ 0 or unreadable blocks); offline it grants bounded credit from the last successful snapshot (`billing_cache`, 6 h TTL) minus locally-ledgered spend. The planner itself never hard-requires the vault — a no-vault build falls back to `RemoteLlm::local_only()` (the on-device engine plans; quality drops, goals still resolve offline), and once every cloud candidate fails at the TRANSPORT layer the pool skips them outright for 90 s (`CLOUD_SKIP_UNTIL`) and serves from the engine.

2b. **Offline usage replay.** Every billable call lands in the append-only local `usage_ledger` regardless of connectivity. When the network returns, the submit gate settles the replay debt BEFORE reading the balance (`logic::topup::flush_usage_replay`, rate-limited per user) — so the snapshot it persists already includes the backlog debit — then pushes pending rows to `POST /billing/usage-replay`. Per-row idempotent refs (`replay:<email>:<at>:<seq>`) make retries free; invalid rows (clock skew, >90-day-old) are skipped per-row (`rejected` count) so one garbage row can never wedge the cursor; rows whose `at` the recap cursor already covers are recorded as a trail WITHOUT a debit (the recap lane billed them — replaying would double-charge). The recap cron stays the primary biller (Grafana telemetry); `handleRecap` offsets each window by the replayed rows inside it, so usage whose telemetry survived a short outage is charged exactly once. The cursor bootstraps at the ledger head: replay covers only usage recorded after the first flush. Accepted tradeoff (decision 2026-11-06): covered rows whose telemetry did NOT survive the outage are unbilled — replay never double-charges a user; the vendor eats the rare loss rather than risk double-debiting `balance_ledger`.

3. **Execution.** `commands.rs::execute_supervisor_plan` validates session ownership, builds the session-bound registry, and runs `kawai-router::run_plan_with_cancel`: wave-based deterministic scheduling (max parallel, per-step timeout/retries/`onError`), argument resolution with artifact references (`{fromStep, output}`), confirmation gates parked on oneshot channels keyed by `streamId + stepId`, and live `SchedulerEvent`s bridged to `SupervisorEvent`s. Tool output is promoted to typed artifacts (`Text`/`File`/`Structured`). Full step outputs stay in the scheduler, the `ExecutionMemo`, and `supervisor_step_results`; the wire carries a bounded preview — `StepCompleted.output` is capped at 2000 chars (`STEP_EVENT_OUTPUT_MAX_CHARS`), while `PlanCompleted.final_output` (the user-visible answer) is uncapped.

4. **Confirmation.** Side-effect steps with `requiresConfirmation` emit `confirmationRequested` and pause; the frontend approves/rejects via `respond_supervisor_confirmation` (Tauri command + Axum route). Stale pending gates are swept when the plan stream ends.

5. **Persistence.** The frontend appends the user goal and the plan's final output to session history via the existing `append_chat_message` op; per-step progress renders from live supervisor state.

## Agent catalog & toolset map

Eight catalog agents are composed by `src-tauri/src/agent_registry.rs` (`builtin()`): **office, presentation, binance, analytics, entertainment, monad, accounting, security** — each as an `AgentDefinition` containing persona, metadata, a per-turn tool builder, and capability resolvers. Domain definitions live in `crates/engines/office/src/agent.rs`, `crates/toolsets/binance/src/agent.rs`, and `crates/toolsets/analytics-tools/src/agent.rs`; the remaining toolsets come from `crates/generated-tools/entertainment`, `crates/toolsets/monad-tools`, `crates/toolsets/accounting`, and `crates/toolsets/security-tools`. On top of the per-agent toolsets, the Supervisor merges additional domain toolsets into its registry (`supervisor.rs`): finance, weather_geo, news_media, sports, food_drink, geospace, knowledge, religion, utility, coinmarketcap, composio. Tools that require runtime resources (webread engines, SQL profiles, Binance credentials) are registered only when available (capability-probe rule). Cross-cutting `codegraph_explore`/`codegraph_status` (feature `codegraph`, sidecar cached) are added to every agent when `litert` + `codegraph` are on.

### `builtin.office` — Office

Document assistant for docx/xlsx/pptx/pdf/HTML decks/YouTube transcripts. It owns document editing, PDF operations, and general file workflows; presentation authoring is focused in `builtin.presentation`.

| Tool | Source | Notes |
|------|--------|-------|
| `office_list_files` | `office::tools` | List all stored files |
| `knowledge_search` | `office::tools` | Hybrid retrieval (vector + BM25) over session-scoped indexed chunks |
| `office_create_document` | `office::tools` | Create docx/xlsx/pptx from markdown blocks (exact-content only) |
| `office_create_deck` | `office::tools` | Compatibility: create a reveal.js HTML deck; dedicated presentation authoring lives in `builtin.presentation` |
| `office_export_deck` | `office::tools` | Compatibility: deterministic deck → `.pptx` conversion (parse → PptxWriter, no LLM) |
| `office_read_document` | `office::tools` | Read docx/xlsx/pptx/html-decks as markdown |
| `office_document_info` | `office::tools` | File metadata + structure |
| `office_edit_document` | `office::tools` | In-place edits (declarative ops, pure Rust) |
| `office_restore_backup` | `office::tools` | Undo last edit (swap pre-edit snapshot) |
| `pdf_extract_text` | `office::tools` | PDF → page-separated markdown |
| `pdf_search_text` | `office::tools` | Regex search across PDF text |
| `pdf_replace_text` | `office::tools` | Regex find-replace in PDF (DOM-based) |
| `pdf_merge` | `office::tools` | Merge multiple PDFs |
| `pdf_split` | `office::tools` | Split PDF by page range |
| `pdf_info` | `office::tools` | PDF metadata |
| `web_read` | `webread` | Read a URL → markdown *(capability-probe: engine must exist)* |
| `web_search` | `webread` | DuckDuckGo/Brave/Wikipedia SERP → enriched hits *(capability-probe: engine must exist)* |
| `artifact_recall` | `agent.rs` | Page through oversized tool results from this turn |
| `deep_write` | `agent.rs` | **Subagent only.** Cloud long-form synthesis — streamed to user as final answer *(remote only)* |
| `draft_document` | `agent.rs` | **Subagent only.** Cloud document composition → file created in-process *(remote only)* |

Persona rules: the Office definition in `crates/engines/office/src/agent.rs`; remote writing rules are appended by the runtime when the definition advertises the document-drafter capability.

### `builtin.presentation` — Presentation

Focused deck-authoring agent for presentations, pitch decks, and speaker decks. It shares the office file store and source-reading tools, but does not receive document-editing or PDF-mutation tools.

| Tool | Source | Notes |
|------|--------|-------|
| `office_list_files` | `office::tools` | Discover source files and existing decks |
| `office_read_document` | `office::tools` | Read source documents and existing decks |
| `office_document_info` | `office::tools` | Inspect source structure before reading |
| `office_create_deck` | `office::tools` | Create a sanitized, self-contained reveal.js HTML deck |
| `office_export_deck` | `office::tools` | Deterministic deck → `.pptx` conversion when explicitly requested |
| `knowledge_search` | `knowledge` | Search session-scoped source material |
| `web_read` / `web_search` | `webread` | Optional research tools when an engine is available |
| `artifact_recall` / `deep_write` | `agent.rs` | Runtime memory and optional cloud narrative synthesis |

The Presentation persona emphasizes audience, narrative structure, one idea per slide, concise content, and local deck authoring. It never uses `draft_document` for a presentation.

### `builtin.binance` — Binance

Crypto market data and technical analysis on Binance spot, plus US-stock
quotes and symbol metadata on Binance Stocks. Every REST call on this agent
resolves DNS through DoH (`kawai_http_client::doh`, injected via the SDK's
`HttpAgent` hook), so an ISP-poisoned system answer for `api.binance.com`
cannot redirect a tool to a block page — same anti-hijack approach as
webread's DuckDuckGo tier.

| Tool | Source | Notes |
|------|--------|-------|
| `crypto_price` | `crates/toolsets/binance` | 24h price stats |
| `crypto_depth` | `crates/toolsets/binance` | Order book + derived spread/mid |
| `crypto_klines` | `crates/toolsets/binance` | Raw OHLCV candle data |
| `crypto_ta_analyze` | `crates/toolsets/binance` | Fetches klines + runs the 44-indicator TA suite in-process — preset names or custom `{kind, period, fast, slow, signal, multiplier, alias}` windows |
| `crypto_market_structure` | `crates/toolsets/binance` | Confirmed swing pivots → clustered support/resistance levels, trend regime and the last structural break. The ONE pivot scan, shared with the stop policy (`swing_stop_candidate`): strict both sides, never repainting, lagged by the confirmation width |
| `crypto_balances` | `crates/toolsets/binance` | Signed read-only spot balances *(baked kawai-vault read-only pair)* |
| `crypto_open_orders` | `crates/toolsets/binance` | Signed read-only open orders *(baked kawai-vault read-only pair)* |
| `stock_quote` | `crates/toolsets/binance` | Binance Stocks US-equity bid/ask quote + derived mid *(baked kawai-vault pair)* |
| `stock_info` | `crates/toolsets/binance` | US symbol tradability / order limits / listing dates *(baked kawai-vault pair)* |
| `web_read` | `webread` | Read a URL → markdown *(capability-probe: engine must exist)* |
| `web_search` | `webread` | DuckDuckGo/Brave/Wikipedia SERP → enriched hits *(capability-probe: engine must exist)* |
| `artifact_recall` | `agent.rs` | Page through oversized tool results from this turn |
| `deep_write` | `agent.rs` | **Subagent only.** Cloud long-form synthesis *(remote only)* |

No `draft_document` — this agent does not create files.

Persona: the Binance definition in `crates/toolsets/binance/src/agent.rs` (binance + not-android).

The order-writing side is not an agent toolset: direct ops
(`logic::binance_trade.rs`, both wrappers) back the offer panels —
`binance_auto_protect_positions` (place a stop where there is none),
`binance_auto_take_profit_positions` (place the R-ladder where none rests),
`binance_auto_tighten_stops` (MOVE an existing stop to the level the
policy recommends once it grades `tighten` — the break-even lock, valid from
1×ATR of profit), and the screener's entry pair:
`binance_open_screened_positions` (open the approved hits — the engine
derives the side from each screen, refuses any entry whose protective-stop
level fails the guards, and by default places the standard-style R-ladder
take-profit off the just-attached stop; rungs that cannot rest are reported
in the result's `noTakeProfit` count, never retried) and
`binance_screened_stop_preview` (the keyless pre-approval read: per hit, the
stop level the same guard policy folds over fresh public candles and its
distance in % — what the offer panel shows before any order exists). The
stop move is place-then-cancel, because Binance has no atomic amend for a
conditional order and an unprotected window is the one state that costs
money. Full rationale: TOOL-MAP.md §5.3a.

### `builtin.analytics` — Analytics

Structured queries over tabular data files (csv/parquet/Excel) and SQL sources.

| Tool | Source | Notes |
|------|--------|-------|
| `data_schema` | `logic::analytics` | Discover columns, dtypes, sample rows, sheet names (for xlsx) |
| `data_query` | `logic::analytics` | AST queries: filters → groupBy → aggregations → sort → limit |
| `data_ta` | `logic::analytics` | Time-series TA over one file: 41 indicator kinds folded, final value per indicator returned (+ warm-up skips) |
| `data_fetch` | `logic::analytics` | Binance public klines → typed csv in the office store, returns `fileId` (keyless, DoH) — chain entry for crypto TA |
| `office_list_files` | `office::tools` | Shared with office agent — list stored files |
| `data_tables` | `logic::analytics` | List tables from configured SQL sources *(only when SQL profiles exist)* |
| `data_import` | `logic::analytics` | Snapshot a SQL table → csv in office store *(only when SQL profiles exist)* |
| `artifact_recall` | `agent.rs` | Page through oversized tool results from this turn |
| `deep_write` | `agent.rs` | **Subagent only.** Cloud long-form synthesis *(remote only)* |

No `draft_document` — analytics produces data answers, not documents.

Persona: the Analytics definition in `crates/toolsets/analytics-tools/src/agent.rs` (always compiled; SQL-source snapshot gated behind `analytics-sql` feature).

### Subagent wiring

Subagents are tools whose implementation calls a cloud LLM. They are **registered in the ToolSet for manifest visibility** but **intercepted by the loop before dispatch** — the cloud streams tokens directly to the user; the local model never sees their raw output.

| Subagent | Agents that get it | When registered | Behavior |
|----------|-------------------|-----------------|----------|
| `deep_write` | all three | `remote.is_some()` | Streams completion from cloud (default: zai/glm-5.3); result is the final answer token stream to the user. Materials rendered from `TurnMemory` on demand. |
| `draft_document` | office only | `remote.is_some()` | Cloud writes structured JSON `blocks` → file created in-process by Rust (`ooxml::create_document_from_blocks`). Local only sees a short receipt; cloud JSON never enters local K/V context. |
| `artifact_recall` | all three | always (all agents with tools) | Pages the session's persistent process log (`TurnMemory`, backed by the `session_artifacts` table) for oversized tool results — dispatched by the loop, not the ToolSet. |

**Failure handling:** cloud timeout or error → local degrades to answering from its own knowledge; the turn never dies. `draft_document` JSON parse failure → one automatic correction round with the cloud, then falls back.

## Web read + search tiering (`web_read`, `web_search`)

Agent tools backed by an engine chain in `crates/toolsets/webread/src/scrape.rs` — the backend picks the cheapest engine that succeeds:

1. **Cache** — 15-min LRU (64/user) keyed by normalized URL, cross-engine.
2. **Reader tier (`omp-web`, free)** — the vendored pure-Rust reader state machine (`crates/vendor/omp-web`: no headless browser, no remote reader) over a direct HTTP fetch through kawai's shared PQ-TLS client. Tried FIRST on every surface (desktop, Android, web), so a hit is a Cloudflare/webview call that never happens — on the web build, which has no webview at all, this tier is what keeps static reads off the Cloudflare budget. Thin serves (<500 chars: block pages, bot stubs, JS shells) and challenge pages are rejected and fall through. Headless probe: `cargo run -p webread --example reader_tier_probe`.
3. **Cloudflare `/markdown`** — the generated `browser` crate tool (vault key pool). Bounded by `KAWAI_CF_PER_USER_DAILY` (25) + `KAWAI_CF_GLOBAL_DAILY` (300); exhaustion/walls fall through. Guidance-carrying results, never errors.
4. **Plain HTTP + readability** — direct `reqwest` fetch converted with the in-process HTML→markdown converter; no slot, no budget. Thin serves (<500 chars: block pages, bot stubs, JS shells) are rejected by `usable_text`. A page read tries Cloudflare before HTTP; search enrichment reads are http-first.
5. **Tavily `/extract`** — cloud content extraction (no JS rendering, no bot-gating; vault key), catching what Cloudflare/HTTP missed before the webview.
6. **On-device webview (last resort)** — `webview_engine.rs` renders the page in a hidden `WebviewWindow` (`WebviewUrl::External`, `visible(false)`), polls `readyState`, harvests text via `eval_with_callback` (external pages have no Tauri IPC — the eval callback is the only return channel), always tears the window down. Free, device-native TLS; catches heavy bot-walls and JS-only shells.

`web_search` runs its own chain per query: **DuckDuckGo over DoH** (primary — POST form path, single-flight gate, one 3s backoff retry on anomaly pages; DoH resolves via Cloudflare's JSON API with a `1.1.1.1` bootstrap-free fallback, so ISP DNS hijacking — Indonesia's Internet Positif — cannot starve it) → **hidden webview rendering Brave Search** (stable-class DOM extractor, direct result URLs) → **MediaWiki** (`id` then `en` editions, language-detected via the vendored `whatlang`; mis-detections still fall back to the defaults). No Cloudflare tier in search: datacenter SERP renders are junk-served 100% of the time. Every outcome passes per-hit + set-level relevance gates (required token echoes scale with query length), a dictionary-host denylist, and cross-step URL dedup (2-min window per user); the whole chain is bounded by a 25s deadline inside the supervisor's 30s step budget. Top 5 hits auto-enrich full page content through the read chain (http-first variant) so the model never needs a follow-up read. Supervisor steps log per-step telemetry (tool, latency, outcome) to `turn_log`.

Purity: `crates/toolsets/webread/src/scrape.rs` defines the `WebViewFetch` trait; the tauri shell injects the implementation at startup (`lib.rs`). `kawai-web` registers nothing and degrades to Cloudflare-only reads; no engine anywhere ⇒ the tools are not registered (capability-probe rule). Content is capped at 12k chars per read. The tools are reusable by any agent: office and binance both register them under `any_engine()`.

## CodeGraph bridge (`codegraph_explore`, `codegraph` feature)

Surgical code context for frequent agent invocations — the model asks how code works, the backend returns verbatim source + call paths + blast radius in one call (`crates/toolsets/codegraph/src/lib.rs`):

1. **Sidecar** — `codegraph explore --json` via `tokio::process::Command` (`CODEGRAPH_BIN` override, default `codegraph` on PATH). Full pipeline (extract + resolution + graph + search) runs in the external CLI; results are guidance-shaped on not-indexed.
2. **Cache** — 15-min LRU (64 entries, global) + single-flight dedup. Repeat queries (1-5 explores/turn is typical) coelesce; hits are free and bypass the 12/min budget on cache misses. `explore_with_cache` is shared by the AgentTool and the Tauri `logic/codegraph.rs` wrapper.
3. **Wiring** — `crates/toolsets/codegraph` provides `CodegraphExploreTool`/`CodegraphStatusTool` (`kawai_tools::AgentTool`). `src-tauri/src/agent_registry.rs` adds both to every agent when `litert` + `codegraph` are on. Tauri `codegraph_explore/status/is_available/init` + Axum `/api/codegraph_*` are thin wrappers (auth at edge, `user_id` first arg). `codegraph_init` registers a repo (runs `codegraph init` — long-running on large repos) and returns the status shape. Frontend `CodeAssetPage` (`frontend/src/features/codegraph/components/code-page.tsx`) shows status + Register-repo (init) + explore input + result view; `frontend/src/lib/api.ts` exposes `codegraphExplore`/`codegraphStatus`/`codegraphInit`. Zero cost when feature off.

## Kawai wallet (Monad device hot-wallet, `monad` feature)

In-app EVM wallet over Monad — `crates/integrations/monad` + `src-tauri/src/logic/monad_wallet.rs` (logic), `frontend/src/features/wallet/` (UI: Assets rail → KAWAI Wallet):

1. **Keys** — one device-scoped hot wallet. The CSPRNG key is generated in-process and persists ONLY in the OS keychain (`monad-wallet/device`); it never reaches the frontend or disk. Signing happens in the backend: the frontend sends plaintext and receives the 65-byte EIP-191 `personal_sign` signature. `monad_wallet_create` is idempotent; `monad_wallet_delete` permanently drops the key (address and funds become unrecoverable locally). The wallet surface is Tauri-only and is not served by the multi-user web transport.
2. **Read chain** (both wrappers) — `get_token_balance` / `get_token_info` (ERC-20 `eth_call`), `estimate_gas`, `check_monad_balance`, `monad_chain_status` — plain JSON-RPC over alloy's HTTP provider. These read-only operations are public on web.
3. **Fund-moving** (Tauri only) — `transfer_native` (plain value tx), `transfer_token` / `transfer_usdt` (ERC-20 `transfer`), `deposit_to_vault` (`approve` then `PaymentVault.deposit`). Every successful broadcast is recorded device-side in a local `wallet_history.json` (newest-first, cap 200, atomic write) served by `monad_wallet_history`; on-chain truth stays the explorer. The worker's `POST /transfer` (payout/faucet) signs with a SEPARATE server hot wallet (`PRIVATE_KEY`, mainnet `MONAD_RPC_URL`) — it never touches the user's device key.
4. **Network** — active network + contract addresses live in `src-tauri/src/logic/monad_contracts.rs` (`TESTNET = true` today — Monad testnet, chain 10143, Round 8 deployment), mirrored by `frontend/src/features/wallet/lib/network-config.ts` and the worker's `KAWAI_TOKEN_ADDRESS`. **`NETWORKS.md` at the repo root is the source of truth** — its "Mirror points" list names every file to keep in sync. The `monad` feature is opt-in: release CI builds a second `kawai-mono` variant with `--features litert,tts,binance,monad`; without the feature the ops serve guidance stubs.
5. **Verification** — `src-tauri/examples/monad_wallet_smoke.rs` exercises the exact logic ops the wallet page calls against the live network: read-only probes (chain id, USDT/KAWAI metadata, gas, vault balances, device history log) run as a CI gate (linux-smoke); `--with-wallet` (keychain create/sign roundtrip, never deletes a pre-existing wallet) and `--self-transfer` (1-wei testnet broadcast + receipt poll + history-log assertion) are local opt-in flags.

## Directory layout

```
kawai/
├── package.json              # bun; react, vite, tailwind, vendored-component deps
├── vite.config.ts            # root=frontend/, outDir=dist/, @ → frontend/src, port 1420 strictPort
├── tsconfig{,.app,.node}.json
├── components.json           # shadcn config (aliases @/components, @/lib, @/hooks)
├── frontend/                 # React SPA (vite root)
│   ├── index.html            # entry (dark theme)
│   └── src/
│       ├── main.tsx          # React root
│       ├── App.tsx           # the Kawai Workbench (only surface) + assets rail + asset workspace pages
│       ├── features/          # feature-organized domain code (auth, agents, chat, knowledge, memory, skills, analytics, codegraph, tools, assets)
│       ├── lib/
│       │   ├── ai-types.ts   # LOCAL UIMessage/part type shim — NO ai-sdk runtime
│       │   ├── api.ts        # call() RPC + errText + payload types
│       │   ├── stream.ts     # streamOperation(): Channel + cancel_stream
│       │   └── streamdown/   # vendored markdown/streaming renderer (from web/)
│       ├── features/
│       │   └── chat/hooks/
│       │       └── use-supervisor-plan.ts  # SupervisorEvent → UIMessage parts; plan runs; confirmations
│       ├── components/
│       │   ├── ai-elements/  # vendored chat components (from web/, trimmed)
│       │   └── ui/           # shadcn primitives (from web/)
│       └── platform/         # slim capability adapter (browser APIs only)
├── crates/                     # agent crates (kawai_tools::AgentTool) — auth/remote-llm/db/skills/memory/office/knowledge/analytics-tools/agent/codegraph + analytics/graph/webread/ragloader + per-category tools/*
├── local-llm/                  # on-device LLM engine bindings (litert feature; KAWAI_LLM_MAX_TOKENS)
├── cognee-litert-lm/           # Rust bindings for the LiteRT-LM C API (+ vendored upstream submodule)
├── office_oxide/               # submodule: pure-Rust docx/xlsx/pptx create/read/edit
├── scripts/
│   ├── dev.sh                  # tauri dev launcher (litert rpath + profraw off)
│   ├── tauri.sh                # wraps the tauri npm script
│   ├── kv_sweep.sh             # K/V budget sweep wrapper
│   └── bundle-litert-dylibs.sh  # prep LiteRT dylibs into native/ for .app bundling
├── .env                      # KAWAI_AUTH_* + KAWAI_DB_* (gitignored)
├── .env.local                # reserved for future auth config (gitignored; reference only)
├── kawai-web/                 # standalone Axum server (independent deploy, no Tauri)
│   ├── Cargo.toml            # kawai = {path="../src-tauri", default-features=false, features=["web"]} + patch office_oxide
│   ├── src/main.rs           # KAWAI_WEB_ADDR + dist discovery, calls kawai_lib::web::serve
│   ├── Dockerfile            # cargo-chef + bun frontend + distroless runtime
│   └── README.md             # build/run/deploy + gating notes
└── src-tauri/
     ├── Cargo.toml            # tauri/* behind "desktop" (default); axum/tower-http behind "web"; litert/analytics/graph/binance/tts/codegraph optional; office stack always compiled
     ├── tauri.conf.json       # devUrl :1420, frontendDist ../dist, beforeBuildCommand "bun run build"
     ├── build.rs              # tauri_build (desktop only, early-return without desktop) + rpath for litert+macOS
     ├── migrations/           # versioned SQLite schema (now also in crates/foundation/db/migrations/, include_str! via kawai-db)
     ├── examples/             # headless dev tools (all require litert feature)
     └── src/
         ├── main.rs           # desktop binary entry (required-features = ["desktop"])
         ├── lib.rs            # Tauri builder + module decls (run/commands/webview_engine gated desktop)
         ├── logic.rs          # PURE helpers (greet/whoami/generate_activity, resolve_model_path/ensure_model, generate_session_title → kawai-db)
         ├── logic/            # thin shims → crates/* (pub use kawai_*::*): db/db_migrations/skills/memory/office/knowledge/rag/graph/analytics/sql_remote/agent/evidence_cache + domain logic (topup, connector, tts, civitai, mexc_trade, monad_wallet, risk_guard, dyntoken, tool_pricing, binance_trade, binance_credentials, mexc_credentials, email, onboarding, experience, local_auth, monad, codegraph)
         ├── auth.rs           # shim → kawai-auth (pure auth; Session + dotenv loader)
         ├── supervisor.rs     # Supervisor orchestration: registry assembly, planner loop, tool discovery, catalog sync
         ├── agent_registry.rs # built-in AgentDefinition catalog (8 agents) + per-agent tool builders
         ├── templates.rs      # TaskPlan template catalog (the composition root's instance of the kawai-router template contract)
         ├── keychain.rs       # OS keychain access (device wallet key)
         ├── logging.rs        # tracing init for both shells
         ├── commands.rs       # #[tauri::command] wrappers (#[cfg(feature="desktop")])
         ├── web.rs            # Axum router + auth_middleware (#[cfg(feature="web")])
         ├── webview_engine.rs # on-device webview fetch engine (#[cfg(feature="desktop")])
         └── bin/
             └── web.rs        # workspace web entry (required-features = ["web"]; local dev server)
```

## Layers

1. **`logic.rs`** — the only place for business logic. Pure async fns, no Tauri/Axum imports. Returns `T` (RPC) or `impl Stream<Item = Event>` (streaming). Events tagged `#[serde(tag = "type")]`. Home of `libsql` (per-user DB), the remote SSE client (`remote.rs`), and `mint_db_token` (EdDSA token sqld accepts).
2. **`auth.rs`** — pure auth. The session credential is an Ed25519 bearer token (7-day) issued and verified by the kawai-server worker; desktop persists it at `<user_data_dir>/auth.token`, web carries it in the `kawai_session` HttpOnly cookie. The in-process `Session` state holds the worker-resolved identity. Login/duplicate-email rules live in `kawai-auth`. No transport imports.
3. **`commands.rs`** — thin wrappers. Each core fn → one `#[tauri::command]`. Streaming commands take a `Channel<E>` plus the business args. Auth-required commands read `State<Session>` and pass the email as `user_id`.
4. **`web.rs`** — thin wrappers. Each core fn → one Axum route. `auth_middleware` reads the `kawai_session` HttpOnly cookie, resolves the Ed25519 bearer token to the worker-verified user email (60-second in-memory cache), and injects `Extension<String>`. Serves the prebuilt frontend from `dist/`.
5. **Launcher**:
   - Desktop/Mobile (`main.rs` → `lib.rs::run()`): Tauri builder, registers commands + `.manage(Session)`. **Does NOT run Axum.** Gated `desktop` feature; `tauri`/`wry`/`tao` not linked in web binaries (`cargo tree --manifest-path kawai-web/Cargo.toml | grep tauri` empty).
   - Web: two entry points over the same `kawai_lib::web::serve` router — the `kawai-web/` crate (independent deploy; Dockerfile, distroless) and the workspace bin `src-tauri/src/bin/web.rs` (`cargo run --bin kawai-web --features web`, local dev). Both bind `0.0.0.0:3000`, serve `/api/*` + `dist/`. Not a Tauri app; both build the SAME lean shape (`kawai = {default-features=false,features=["web"]}`), so `cargo check -p kawai --no-default-features --features web`, `cargo check --manifest-path kawai-web/Cargo.toml`, and release CI's `build-web` all prove it without desktop (`cargo tree | grep tauri` shows only `tauri-build`, never the runtime). The per-surface capability matrix and the runtime-off-tier rule live in AGENTS.md → **"Build surfaces — what ships where"**; runtime-off tiers (`tts`, `manimgx`, `jolteon`, `neurosploit`) gate their ops and toolsets through one availability predicate each, never through the Cargo feature alone.
6. **Frontend** — React SPA (`frontend/`), bundled by Vite into `dist/` and served by Tauri. RPC via `@tauri-apps/api/core.invoke`; streaming via `Channel` + `cancel_stream`. Run state lives in `features/chat/hooks/use-supervisor-plan.ts` (wrapped by `features/workbench/hooks/use-workbench.ts`), which folds supervisor stream events (`planningRound`/`planStarted`/`stepStarted`/`stepCompleted`/`stepFailed`/`stepSkipped`/terminals) into the Workbench's plan steps + deliverable; `lib/ai-types.ts` defines those shapes locally (no `ai` npm package — field names stay AI-SDK-v5-compatible so the vendored `ai-elements` components render them unmodified).

## Core dependencies (in `logic.rs` / `auth.rs`)

- **`reqwest`** — remote tier transport: the OpenAI-compatible SSE client in `crates/foundation/remote-llm` (provider pool, health-aware failover). rustls-only; on Android the rustls verifier is initialized with the JNI context in the Tauri shell setup (`lib.rs`, android-gated deps in `src-tauri/Cargo.toml`, Kotlin verifier component vendored in `gen/android`) — see AGENTS.md Landmines. Local Gemma 4 via LiteRT-LM is the model (decision 2026-08-16); remote providers are optional configuration, not a requirement.
- **`libsql`** — per-user local SQLite via `Builder::new_local`; connections are per-op and migrations run on every open. Post-MVP: sqld embedded replicas.
- **`jsonwebtoken`** — EdDSA only (future sqld token mint in `logic.rs`).
- All compile clean across desktop, android arm64, and ios arm64 (default/web/litert feature combos). One rustls (0.23) across the graph — libsql runs core-only (`Builder::new_local` everywhere; re-add its `remote` feature with sqld sync).
- **Frontend**: `@types/hast` pinned to 3.0.4 via `resolutions` (3.0.5 breaks the vendored streamdown — see AGENTS.md Landmines).
