# Tool Map — Kawai

> Every agent tool registered in the supervisor era: where it lives, which agent gets it, and
> how the planner discovers it — plus how a tool's output reaches the frontend (§11). Companion
> to `AGENTS.md` (architecture) and `KNOWLEDGE_MAP.md` (retrieval internals). Present tense
> only — when a tool ships or moves, update this file in the same commit.

**TL;DR:** One tool = one `AgentTool` impl (`const NAME`, `Args`, `Output`, `Error`) in a
per-category crate. Agent definitions (`builtin.office`, `builtin.presentation`,
`builtin.analytics`, `builtin.binance`) build their toolsets via `build_tools`; the merged
`auto` registry (first-wins per name) is what the supervisor actually dispatches against. The
planner never sees the full catalog — it discovers tools through ≤2 search rounds against the
tool catalog DB (shared sqld), with a small core whitelist always visible.

---

## 0. How a tool becomes callable

```
AgentTool impl (crates/*)               →  kawai_tools::ToolSet (type-erased, name-keyed)
build_tools(context, remote_configured) →  per-agent ToolSet (agent_registry.rs composes)
ToolRegistry (crates/router)            →  merged `auto` catalog, first-wins per NAME
supervisor.rs build_supervisor_registry →  what plan_task validates & execute dispatches
tool-catalog (sqld + embedded replica)   →  planner discovery (vector+BM25/RRF search)
```

Rules that hold for every tool:

- `requires_confirmation()` defaults to `false` (read-only); side-effecting tools override —
  the planner cannot disable this gate.
- Identity-carrying tools (`user_id`/`session_id`) are bound **server-side at toolset build**;
  the model can never supply them.
- Errors are content: `ToolResult::error` text feeds back into the agent loop (guidance style).

## 1. Core runtime tools (added to every agent — `add_runtime_tools`)

Source: `src-tauri/src/agent_registry.rs` → `add_runtime_tools`.

| Tool | Crate | Gate | Purpose |
|---|---|---|---|
| `memory_search` | `kawai-memory` (`memory::tools`) | always | hybrid semantic recall over L1 memories |
| `memory_graph_search` | `kawai-memory` | always | entity lookup over `memory_entities` mentions |
| `memory_save` | `kawai-memory` (`memory::tools`) | always | explicit write path into L1: store ONE durable item (`kind`, `title`, `content`, `namespace`, `pinned`), source `"chat"`, embedded + entity-extracted on write |
| `memory_forget` | `kawai-memory` | always | delete one stored memory by id; its embedding, entity mentions and scene links go with it. Confirmation-gated (destructive); a missing id answers as a miss, not an error |
| `session_step_results` | `kawai-agent` (`session_history.rs`) | always | cross-run memory: read earlier runs' persisted step outputs (incl. each run's `deliverable_writer` answer) in the same session — user+session bound at toolset build |
| `artifact_recall` | `kawai-agent` | always | page back oversized TurnMemory results (`handle, offset`) |
| `codegraph_explore` / `codegraph_status` | `kawai-codegraph` (`crates/toolsets/codegraph`) | feature `codegraph` | surgical code context via sidecar (15m LRU, 12/min) |
| `deep_write` | `kawai-agent` | remote configured | cloud long-form synthesis subagent |
| `plan_task` / `plan_revise` | `kawai-agent` | remote configured | planner subagents (multi-step decomposition / revision) |
| `draft_document` | `kawai-agent` | remote configured **and** agent capability (`document_drafter`) | cloud document drafting; office only, presentation explicitly opts out |

Planner core whitelist (always visible to `plan_task`, no search needed — `supervisor::plan_core_tools`):
`memory_search`, `memory_save`, `memory_forget`, `web_search`, `session_step_results`, `cli_run`,
plus `speech_synthesize` where `tts::available()`. Names the build does not carry (a non-desktop
host, a feature-gated domain) are filtered out of the registry downstream.

## 2. Office + PDF (`builtin.office`) — `kawai-office`

Source: `crates/engines/office/src/lib.rs` (`office_toolset`) + `agent_registry.rs::office_tools`
(which adds `knowledge_search`, graph tools, then runtime tools). `document_drafter: true` →
gets `draft_document`.

| Tool | Purpose |
|---|---|
| `office_list_files` | list files in the per-user docs store |
| `office_create_document` | create docx/xlsx/pptx (office_oxide) |
| `office_read_document` | read back as markdown |
| `office_document_info` | metadata / structure info |
| `office_edit_document` | in-place declarative edit (oxml surgery) |
| `office_restore_backup` | restore prior version from backup store |
| `pdf_extract_text` | text extraction (OCR fallback on empty native text) |
| `pdf_search_text` | regex search over PDF |
| `pdf_replace_text` | DOM-based token substitution (no reflow) |
| `pdf_merge` / `pdf_split` / `pdf_info` | structural PDF ops |
| `pdf_create_from_markdown` | markdown → PDF |
| `knowledge_search` | RAG over session files (`hybrid`/`semantic`/`keyword`, model picks mode) |
| `graph_search` | GraphRAG 5 arms (`naive`/`local`/`global`/`mix`/`hybrid`) — **RPC-only by design; not registered in the chat toolset** (see `KNOWLEDGE_MAP.md` §0) |

## 3. Presentation (`builtin.presentation`) — `presentation_toolset`

Deck-only subset + reading; no document editing, no PDF mutation. `document_drafter: false` →
no `draft_document`. Also gets `knowledge_search` + webread (when any engine) + runtime tools.

| Tool | Purpose |
|---|---|
| `office_create_deck` | template-seeded reveal.js deck (SYSTEM-owned rotating pack; `probe_deck` gate); `office_apply_template` re-themes a stored deck in place |
| `office_export_deck` | deck → `.pptx` (deterministic, no LLM) |
| `office_list_files` / `office_read_document` / `office_document_info` | source reading |
| `pdf_extract_text` / `pdf_info` | read-only PDF |

## 4. Analytics (`builtin.analytics`) — `kawai-analytics-tools`

Source: `crates/toolsets/analytics-tools/src/lib.rs::toolset`. Gets runtime tools but not
webread/knowledge.

| Tool | Purpose |
|---|---|
| `data_schema` | columns, dtypes, samples, sheet list (required before first `data_query`) |
| `data_query` | structured filter→group→aggregate→sort→limit over a stored file |
| `data_query_nl` | plain-English → structured query (LLM translated) |
| `data_ta` | TA indicator folds (SMA/EMA/RSI/MACD/BBands), final values only; output marked `kind:"ta"` + `_meta.lastClose`/`_meta.source` |
| `data_fetch` | Binance public klines → typed csv in the office store, returns `fileId` (keyless, DoH) — the chain entry for crypto TA |
| `data_chart` | charton SVG render; saved into the office store as session-associated svg |
| `data_export` | persist a structured query's FULL result (same AST as `data_query`) as a new stored file: `csv`/`parquet` when it is input to a next analysis step, `xlsx` when a person opens or sends it (typed cells, bold header, clamped column widths). Row cap 1,000,000 |
| `office_list_files` | id discovery (same tool as office) |
| `data_tables` | registered SQL source → typed parquet snapshot (only when `sql_profiles` non-empty) |
| `data_import` | snapshot a validated SQL source into the office store (same gate) |

## 5. Binance (`builtin.binance`) — `crates/toolsets/binance` (feature `binance`) — and the venue-generic fill history

Keyless public spot market data + in-process TA. Signed reads (spot account,
US-stocks, futures) resolve credentials PER USER: the user's own keys from
Settings → Credentials (stored in their local DB, migration 0027) with the
product-baked kawai-vault pair as fallback; a user with neither gets a
guidance error naming Settings, and the tools register unconditionally (an
invisible tool can't tell the user what to do — a guidance error can). Also
gets webread + runtime tools (`supports_draft_document: false`). The
advisory tools (stop-loss / take-profit / audit klines) ride a KEYLESS fapi
client — only the mirror sync needs credentials at all.

`crypto_price` is tiered — Binance REST first, then a CoinMarketCap quotes
tier (vault Pro key, same pattern as web_search's tiers) when Binance is
unreachable; `_source` names the serving tier. `crypto_klines` is
Binance-only: its CMC OHLCV endpoint is plan-gated on the key's current plan
(403/1006) and is excluded from generation (`PLAN_GATED` in
`coinmarketcap/tools/gen.py`), so an unreachable Binance fails the step with
the reason.

| Tool | Purpose |
|---|---|
| `crypto_price` | current price / 24hr ticker |
| `crypto_klines` | OHLCV candles |
| `crypto_depth` | order book |
| `crypto_ta_analyze` | indicator suite over klines |
| `crypto_market_structure` | confirmed swing pivots, clustered support/resistance levels, trend regime and the last structural break |
| `crypto_balances` / `crypto_open_orders` | read-only account tools — signed via the baked kawai-vault read-only pair (never trade permission) |
| `stock_quote` / `stock_info` | Binance Stocks US-equity bid/ask quote + symbol metadata — same baked kawai-vault pair |
| `binance_futures_positions` | open futures positions + their open orders incl. stop-losses / take-profits, mirrored into `binance_futures_positions` / `binance_futures_open_orders` — BOTH markets: USDⓈ-M (`fapi`) AND COIN-M (`dapi`) — see §5.1 |
| `crypto_futures_stop_loss` / `crypto_futures_take_profit` | per-position advisory stop (CE/Donchian/Keltner + ratchet vs the advice history table) and R-multiple TP ladder, graded against the resting orders |
| `binance_futures_risk_audit` | ONE-call portfolio risk review: sync → grade the biggest USDⓈ-M positions with the SAME stop policy → TP coverage → summary (naked positions, naked notional, R:R) — see §5.2 |
| `crypto_screener` | market-wide setup scan: top-liquidity USDT pairs (spot or USDⓈ-M) folded over candles for ONE named screen (`oversold_rebound`, `macd_golden_cross`/`macd_death_cross`, `midband_reclaim`, `uptrend_pullback`, `squeeze_watch`, `rsi_overbought_uptrend`) — conviction-ranked hits with per-hit reasons AND each hit's structure (trend, nearest confirmed level with touches + signed distance, last break), optionally narrowed by `structure_side` / `max_distance_pct` / `min_touches` or ordered by that level (`rank_by: "structure"`) — see §5.3 |
| `crypto_futures_trade_stats` | REALIZED trading performance over your closed fills: win rate, avg win/loss, expectancy, profit factor, largest win/loss, total realized PnL (per market, optionally one symbol) — see §5.4 |

### 5.1 `binance_futures_positions` — the local futures mirror

The one Binance tool that WRITES. Signed reads on both market families —
`/fapi/v3/positionRisk` + `/fapi/v1/openOrders` (USDⓈ-M, USDT-settled) and
`/dapi/v1/positionRisk` + `/dapi/v1/openOrders` (COIN-M, coin-settled) —
mirror the OPEN set into two per-user SQLite tables,
`binance_futures_positions` (migrations 0022 + 0025) and
`binance_futures_open_orders`, then report both. Every row carries a
`margin` tag (`USDM` | `COINM`).

- **Why the local copy.** The live APIs only ever answer "what is open right
  now". Without a mirror, every question about a position's mark/entry drift
  is unanswerable the moment the next sync overwrites it — and the agent has
  no other way to see futures exposure at all (spot tools do not carry it).
- **Exact mirror, not append-only.** Each sync stamps the rows it wrote with
  the current unix second and deletes every row carrying an older stamp, so a
  position or order closed on the exchange disappears locally with no
  tombstone table. Both tables are written in ONE transaction: a failed write
  can never leave a half-pruned set behind.
- **Rerun semantics.** A rerun NEVER reuses the DB to skip the exchange —
  every sync re-fetches the full open set (4 signed reads) because the mirror
  answers "what is open RIGHT NOW"; reusing stale rows to save calls would
  produce wrong answers, which defeats the mirror's purpose. Reuse happens at
  the ROW level instead: the upsert updates still-open rows in place (same
  PK, no duplicates) and overwrites their values with fresh data. Reruns are
  idempotent (verified live: identical counts, zero duplicate rows). Edge
  case, accepted: the stamp is second-granular, so two syncs inside the same
  unix second leave rows from the first sync un-pruned until the next sync —
  delayed pruning by at most one cycle, never corruption.
- **Rate budget (per-process): 6 syncs/min.** Each sync spends 4 signed
  exchange reads (2 markets × position + orders), and the mirror re-fetches
  the FULL open set by design — so a stuck agent retry loop would burn reads
  without bound. Same sliding-window shape as the codegraph tool's limiter;
  attempts are counted (a failed sync spends the reads too), the check runs
  BEFORE the fetches, and a poisoned lock fails CLOSED. The budget lives on
  `sync_mirror`, so the stop-loss advisory tool is bounded by the same pool —
  and deterministic callers (examples, cron-style binaries) inherit it for
  free. The rejection is guidance, not a dead end: the local mirror stays
  readable and the next window flows.
- **Positions are keyed `(margin, symbol, positionSide)`** — hedge mode
  reports LONG and SHORT for one symbol, one-way mode reports BOTH.
  Zero-`positionAmt` rows are dropped: `positionRisk` answers with every
  tradable symbol, and only the non-zero ones are positions.
- **Orders are keyed `(margin, orderId)`** — exchange-assigned and stable
  across amends, unlike the (symbol, side, price) triple, which collides when
  two orders rest at the same level. The `margin` half of the key is
  load-bearing: dapi and fapi order ids are independent counters and DO
  collide numerically. `positionSide` is carried so an order joins to its
  position.
- **Stop-losses and take-profits are the reason the orders table exists.**
  They are not fields on a position — they are resting `STOP_MARKET` /
  `TAKE_PROFIT_MARKET` orders, so "what is my protection?" is unanswerable
  from `positionRisk` alone. `orderType` alone still does not say whether a
  LIMIT adds risk or cuts it, so each row stores a derived `intent`
  (`classify_intent`): `ENTRY` (same side as the position, not
  reduce-only), `STOP_LOSS`, `TAKE_PROFIT`, `EXIT` (opposite side or
  reduce-only), `CLOSE` (closePosition).
- **COIN-M specifics** (`dapi`, coin-settled): the dapi position model has no
  `notional` / `isolatedWallet` / `adl` / `marginAsset` — the first three are
  stored as 0, and `marginAsset` is derived from the symbol prefix
  (`BTCUSD_PERP` → BTC). PnL is denominated in the settlement coin, NOT
  USDT: `totalUnrealizedPnl` in the report stays USDⓈ-M-only (summing across
  units is meaningless), and COIN-M PnL lands in
  `coinmUnrealizedPnlByAsset` ({BTC: …, ETH: …}). Migration 0025 rebuilt the
  two tables around the `margin` column — safe because they are exact
  mirrors, fully rewritten by the next sync.
- **Storage is the existing per-user DB**, not a second SQLite file:
  `kawai_db::db_connection(user_id)` is what a toolset crate already uses
  (`crates/toolsets/analytics-tools`), it inherits the migration runner and
  the structural per-user isolation (no `user_id` column), and the sqld
  multi-device roadmap targets that file — a new database would be orphaned
  by both.
- **`user_id` is bound at toolset build** from `AgentContext`, never supplied
  by the model, so a sync can only ever write into the caller's own database.

### 5.2 `binance_futures_risk_audit` — the one-call risk review

The workflow wrapper over everything in §5.1 + the advisory tools: sync the
mirror, grade the biggest USDⓈ-M positions with the SAME stop policy
(`stop_advice` + the advice-history ratchet — one policy, not a second
opinion), check take-profit coverage from the resting `TAKE_PROFIT` intents,
and roll up a portfolio summary. Deterministic end-to-end: the LLM (or a cron
binary — it is a plain Rust call) makes ONE call and gets the whole risk
picture, so there is no multi-tool choreography to get wrong.

- **Coverage is direction-aware.** A resting stop on the wrong side of the
  mark (already crossed) is a ghost order that protects nothing — it does not
  count as coverage, and neither does a stop closer than 0.2% to the mark
  (at-market is a fill waiting to happen). R:R = TP distance / SL distance
  from the mark, using the NEAREST resting TP; `null` when either leg is
  missing, never a faked number.
- **A locked stop is named, not just graded `ok`.** When the resting stop
  already sits at/beyond entry the verdict is `ok` — the same verdict a stop
  that merely happens to align with the recommendation gets — so the audit
  emits `advice.profitLocked` alongside it, and `advice.alternatives` (every
  other valid candidate) so the structural level the engine deliberately
  refused to roll back to is visible rather than silently dropped. The UI
  renders both: a `profit locked` chip plus the declined level, because the
  remaining decision on such a position is to trail it, never to loosen it.
- **Top-N by notional, honestly.** A klines fold per position is a real
  cost, so the audit grades `limit` (default 25, max 50) LARGEST exposures
  first and says exactly how many it skipped; skipped positions are still
  COUNTED in the coverage summary from the resting orders alone. One
  position's klines failure degrades to an error row — it never aborts the
  audit.
- **COIN-M grades through the same audit.** The dapi kline path is wired
  (`candles::Market::Coinm`, keyless `/dapi/v1/klines`); a COIN-M row's
  notional derives from its dapi `contractSize` (positionRisk carries no
  notional field), positions rank together with USDⓈ-M by |notional|, and
  each COIN-M row carries verdicts like any other. Coin PnL stays
  denominated per settlement asset in `coinmUnrealizedPnlByAsset` — never
  summed with the USDT figures; the card labels COIN-M units per row and
  `summary.usdm` / `summary.coinm` carry the per-family rollups the
  decision card breaks down by market. The audit ships as TWO
  sibling tools — `binance_futures_risk_audit` (USDⓈ-M) and
  `binance_coinm_risk_audit` (COIN-M) — so the run view renders a SEPARATE
  step report per family (`see report` twice); the fixed pipeline runs the
  fetch step then both grading steps in ONE wave (one phase, two step
  reports); a `market` form scope picks which grading steps exist, their
  DB writes are serialized by the process-wide write gate, and the risk
  guard runs both siblings merged into one whole-book report.
- **Two phases in the fixed pipeline**: `audit_plan.rs` runs
  `binance_futures_audit_data` first (mirror sync + the graded set's candles
  pulled in PARALLEL into the shared `candles.rs` cache), then the audit
  step, which grades from warm candles instead of one awaited klines fetch
  per position. The portfolio matrix AND its deterministic rollup stay in
  the single Rust call — phasing the EXECUTION never fragments the report
  or moves money arithmetic into the writer.
- **Advice history is shared** with the stop-loss/take-profit tools (same
  `binance_futures_advice` table, `kind = 'stop_loss'`), so the monotonic
  ratchet carries across entry points.

### 5.3 `crypto_screener` — the market-wide setup scan

The screener flips the direction of the advisory tools: instead of grading a
KNOWN book, it searches the WHOLE market for setups. Ranks the top-liquidity
USDT pairs (24h quote volume, spot mirror or fapi), folds indicators per
symbol in-process (`ta` crate), and evaluates ONE setup or SEVERAL — a
deterministic predicate with a conviction score (0-100) and per-hit reasons,
hits tagged per screen (`perScreen` counts; the bare `screen` request stays
valid as the single-setup shorthand). Read-only keyless public data;
self-bounded (12 runs/min, 6-way parallel klines, 45s deadline →
`partial: true`, fail-soft error rows).

- **Screens are pure policy** (`screener.rs::evaluate`), the same split as
  `stop_advice`: seven shipped (`oversold_rebound`, `macd_golden_cross`,
  `macd_death_cross`, `midband_reclaim`, `uptrend_pullback`, `squeeze_watch`,
  `rsi_overbought_uptrend`), each unit-tested hit/miss/gates without network.
- **Every hit carries its structure**, read from the SAME candles the screen
  just folded and the SAME pivot scan the stop policy uses
  (`futures_risk::structure`) — no second detector, no extra fetch. The block
  is `{trend, nearestLevel:{price, side, distancePct, touches, lastTouchAge},
  lastBreak:{direction, level, barsAgo}}`, where `distancePct` is SIGNED
  (positive = the level sits above price): CLUSDT's nearest "resistance" at
  `-1.62%` is a pivot-high cluster the market has already closed above, and
  the card prints the sign rather than re-labeling it. Computed only for
  symbols that fired at least one screen.
- **Structural narrowing** (`structure_side`, `max_distance_pct`,
  `min_touches` — all `crypto_screener` args, validated BEFORE the scan so a
  typo fails the call instead of quietly returning the unfiltered book):
  `resistance` = a pivot-high cluster ABOVE the close, `support` = a
  pivot-low cluster BELOW it; the distance/touch conditions then apply to the
  nearest level on that side. The output reports how many hits the filter
  removed (`structureFiltered`) plus the applied values (`structureFilter`),
  so a narrowed pass never reads as "the market has no signals". The fixed
  pipeline takes the same three knobs from the Workbench form's Structure row
  (`run_crypto_screener` → `normalize_screener_args`, which validates through
  the scan's OWN resolver, so a plan can never carry a filter the tool would
  reject); the filter is then stated in the plan goal, in every screen step's
  task, and in the writer's `userGoal` — a three-hit report from a narrowed
  run cannot be read as an empty market. The `userGoal` also ASKS the writer
  for each hit's nearest level (price, side, SIGNED distance, touches), so the
  report a user reads carries the same structure the card shows; a negative
  distance must be printed as negative, never relabelled as support.
- **Structure ranking** (`rank_by: "structure"`): hits are ordered by the
  level they would actually be defended against — the SMALLEST absolute
  distance to `structure.nearestLevel` first, the level with more touches
  breaking a tie, and a hit whose series produced no level last (structure was
  asked for and cannot be claimed for it). It reads the SAME `nearest()` the
  row prints, so the order can never disagree with the level beside it, and it
  needs no fill ledger: unlike `myPerformance` it works for a user with no
  trade history. Remaining ties fall through to score then liquidity, exactly
  as the other modes do.
- **The fetches are shared** by `crypto_screener_data` — the phase-1 tool:
  it resolves the universe, pulls every candle ONCE into a process-wide
  klines cache (market+symbol+interval, TTL 90s — long enough to cover the
  whole phase-2 wave, short enough that the still-forming last candle never
  goes materially stale), and emits `universeData` as its binding contract.
- **The fixed workflow** (`screener_plan.rs`, op `run_crypto_screener`, both
  wrappers, the "Crypto Screener" landing template) is TWO PHASES: one
  `crypto_screener_data` step, then ONE PARALLEL `crypto_screener` step per
  selected screen bound to its `universeData` (`fromStep` — the progress
  rail renders the phase split) — the run view shows a per-screen report
  each; the built-in deliverable writer turns the hit lists into one
  summary, cross-screen symbols called out first. No planning round, and NO
  credential gate: the pipeline never touches a signed endpoint.

### 5.3a The placement actions — protect, take-profit, MOVE a stop

Direct ops (both wrappers, no planner round — the post-audit offer's
armed click IS the confirmation) over the §5.2 matrix. All three take the
audit's own `params` and an approved `symbols` list, and all three compute
levels with the SAME policy the audit grades with, so the user approves an
action, never a hand-typed number:

| Op | Population it touches | What it does |
|---|---|---|
| `binance_auto_protect_positions` | positions with NO resting stop | places the recommended reduce-only stop (`auto_protect_naked`) |
| `binance_auto_take_profit_positions` | positions with NO resting TP | places the advised R-ladder rungs (`auto_take_profit_naked`) |
| `binance_auto_tighten_stops` | positions whose resting stop grades `tighten` | MOVES that stop to the recommended level (`auto_tighten_stops`) |

The screener's entry pair lives on the same seam (`trade.rs`):

- **`binance_screened_stop_preview`** — the PRE-approval half. Per approved
  (symbol, screen), folds `pre_entry_stop_advice` — the same guard policy the
  entry runs — over fresh public candles and returns the stop level, its
  method, and the distance in % (= 1R at the preset). Keyless and read-only:
  no signed call, no advice-history write, no order; a hit whose guards find
  no level previews as `ok: false` ("would be refused at execution").
  Bounded (100 picks/call engine-side, the panel asks for the top 50,
  6-way parallel klines); failures are per-pick rows, never aborts.
- **`binance_open_screened_positions`** — opens the approved hits (side
  derived from each screen, no entry without a surviving stop — the
  fail-closed guard that makes a naked entry unreachable), and by default
  (`takeProfit`, UI checkbox) places the **entry-time take-profit ladder**:
  the standard-style `tp_advice` over the candles the stop folded, R
  measured from the stop that is NOW resting. `entry_tp_orders` turns the
  shape into orders — band exit closes the whole position, un-passed rungs
  go through the same `coalesce_tp_rungs` merge the audit batch uses — and
  they run under `Budget::Batch`. A position whose rungs all failed to rest
  is counted in the result's `noTakeProfit` / surfaced amber in the panel —
  one notch below a missing stop, but a reported gap, never a silent
  success; `trailing_only` shapes legitimately place no fixed order.

The third is the break-even lock, and it is the population the other two
cannot reach by construction: `auto_protect_naked` skips any position that
already carries a stop, which is exactly the set this action exists for. The
`breakeven_lock` candidate (`stop_loss.rs`) becomes valid once a position is
in profit by ≥1×ATR, and from that moment the stop advice's own verdict turns
`tighten` — so the trigger is the engine's policy, never a UI-side guess.

- **A move is place-then-cancel.** Binance offers no atomic amend for a
  conditional order (`/fapi/v1/algoOrder` takes POST/DELETE/GET only), so the
  new stop is submitted FIRST and the old one cancelled second. The window
  where the position is unprotected is the one state this pipeline treats as
  actually costing money; two reduce-only stops resting for a few hundred
  milliseconds is the harmless version of the same trade, because a second
  one firing finds nothing to reduce and the venue rejects it instead of
  opening a reverse position.
- **The gate is the verdict, plus two structural checks** (`tighten_decision`,
  pure + unit-tested): `verdict == "tighten"`, the level on the protective
  side of the live mark, and strictly tighter than EVERY resting stop it
  supersedes. So the action can only ever tighten — `ok`, `loosen` and
  `missing` are no-ops, and a position already locked in profit keeps its
  locked stop (`profit_locked` in `stop_advice`).
- **An unconfirmed cancel is reported, not hidden.** A move returns per-position
  `canceled` and `stale` rows; `stale` means the new stop IS resting and the
  old one may be too. The move still counts as done (hiding the protection
  that is now in place would be the worse lie), and the offer panel surfaces
  the stale rows with a note to cancel them by hand. Both go through
  `cancel_one`, the shared probe discipline — an ambiguous cancel is settled
  by re-reading the book, never by assuming.
- **Each move spends TWO order calls**, which is why it rides
  `Budget::Batch` (120/min) rather than the 10/min single-order budget; the
  two batches above are unchanged.
- **The offer panel surfaces the break-even population as a SELECTION, not a
  new action.** `parseAuditOffer` derives `profitStop` per row — the level the
  offered action would place or move TO sits at/beyond entry, sign-aware,
  only when the entry is known — and the panel renders a `N can lock profit`
  chip plus a `Select the N that lock in profit` shortcut that pre-selects
  exactly those rows; the confirm click then runs the same protect/tighten
  batches above, so no op, level or policy changes. Deliberately excluded:
  a row whose resting stop already locks profit (verdict `ok`, no side to
  act on) — approving it would place nothing.

### 5.4 `crypto_futures_trade_stats` / `mexc_futures_fill_sync` — the venue fill history

**The fill history is venue-generic; the fetchers are not.** (`venue_fills`
and its readers belong to `builtin.accounting`; the Binance fetcher is the tool
below, and MEXC's rides the same agent's toolset under feature `mexc`.) `venue_fills`
(migration 0036) is keyed `(venue, market, trade_id)` and every venue's row
carries the exchange's OWN realized PnL and commission — the ledger never
re-derives either. Binance fetches and computes statistics in one tool
(`crypto_futures_trade_stats`); MEXC fetches only
(`mexc_futures_fill_sync`, flat payload with `kind: "mexc_fill_sync"`), because
win-rate statistics over MEXC fills are not implemented yet. Both are read by
`venue_fills_import` → `trading_pnl_by_symbol` / `trading_fee_summary`, which
take an optional `venue` (absent = every venue's fills, one shared books).

- **The desk asks every venue in its own spelling.** A user's realized record
  is read per `(venue, market)`: Binance writes `BTCUSDT`, MEXC writes
  `BTC_USDT`, and the desk's `crypto_pair` accepts both so a MEXC ticker still
  routes. The market DATA the desk fetches is Binance's — a real venue
  mismatch, and the reason the ledger record, not the candles, is what tells
  the roles where the user actually trades.
- **Only the venue's own sync writes its rows**, so a scoped review that skips
  the fetch imports an empty history. The plan builder therefore emits the
  venue's sync step ahead of the import and makes the import depend on it, and
  an import over a venue with NO history at all fails with guidance naming the
  missing sync instead of reporting a successful zero-fill pass.
- **MEXC signs differently.** HMAC-SHA256 over `apiKey + requestTime +
  parameterString` in a `Signature` header (not a query `signature`); GET signs
  the sorted **unencoded** query while the request line carries the encoded one,
  POST signs the raw body in alphabetical key order. MEXC has no product-baked
  key pair, so its resolver is own-keys-only and fails closed with guidance.
- **Four MEXC field semantics are unverified** until a live account is probed
  (`side` `1`/`2`, `category`, the sign of `profit`, the sign of
  `fee`); each is one named mapping in `crates/toolsets/mexc/src/fills.rs`.
  `cargo run -p mexc --example mexc_probe` reports which ones a payload settles.
  `positionType` is settled: `1` long / `2` short, sent as a JSON **number**
  (`positions::position_type_code`) — reading the string form made every short a
  long with a positive size and collapsed hedge-mode pairs in the mirror.

### 5.4a `mexc_futures_positions` — the MEXC live mirror

The same exact-mirror contract as §5.1, on the same venue-keyed tables
(`venue_positions`, `venue_open_orders` — migration 0037). MEXC reports USDT
perps only, so `market` is always `USDTM` and there is no per-settlement-asset
rollup. The payload is flat with `kind: "futures_positions"`; `orders` carries
every resting order the same sync read (the mirror writes both halves under one
stamp).

- **`unRealizedPnl` is the venue's unrealized PnL, carried verbatim** — not
  `realised`, which is realized PnL (funding + closed volume) and reads positive
  on an underwater position. `holdVol` is a CONTRACT count, so the notional is
  `contracts × contractSize × price` with the size joined from the public
  `contract/detail`.
- **The prune is venue-scoped.** Every sync writes the full open set with a
  fresh `synced_at` and deletes older rows — but only its OWN venue's. A MEXC
  sync running later must never delete the Binance rows.
- **Stamps must strictly increase within a millisecond** (`fetch_max`, not a
  plain counter): two syncs in the same millisecond would make a closed
  position indistinguishable from a fresh one, and it would survive the prune
  forever.
- **Zero-size positions never enter the mirror.** They are closed positions;
  a mirror full of dust zeros is a lie about what is open.
- **One-way and hedge accounts both work.** `position_side` comes from
  `positionType` (`1` long / `2` short, sent as a JSON NUMBER) and its sign is
  applied to the size, so a hedge account's long and short legs on one contract
  are two mirror rows, not one overwriting the other. An order's risk `intent`
  comes from the exchange's reduce-only flag rather than its order-type
  spelling.

### 5.5 `crypto_futures_trade_stats` detail — the realized-PnL ledger

Everything else in this section reports either market data or the UNREALIZED
PnL on positions still open. Neither answers "is this trading paying?", so
`trades.rs` ingests Binance's own per-fill `realizedPnl` from
`/fapi/v1/userTrades` (USDⓈ-M) and `/dapi/v1/userTrades` (COIN-M) into the
append-only `venue_fills` table (migration 0036) and computes
performance over it. Read-only; it never places, cancels, or changes an order.

- **The PnL is NOT recomputed.** Binance already books realized PnL per fill
  against the right side, quantity, and fees. Re-deriving it locally
  (nautilus's average-cost engine) would only risk disagreeing with the number
  the user sees on binance.com — and there is no local position history to
  derive from anyway, since positions arrive as exchange-computed snapshots.
- **Append-only, unlike the mirror beside it.** §5.1's tables are exact
  mirrors: every sync rewrites them and prunes by `synced_at`. A fill happened
  and cannot un-happen, so this table has no prune column at all — the
  statistics are only meaningful over time. `ON CONFLICT(margin, trade_id)
  DO NOTHING` makes re-syncing an overlapping page free, which is what lets the
  tool sync-then-read with no window bookkeeping.
- **The market tag partitions the ledger.** dapi and fapi trade ids collide
  numerically (the same trap migration 0025 fixed for positions), so the PK is
  `(margin, trade_id)`. COIN-M settles in the underlying coin, which is why the
  two markets are never summed into one figure.
- **Credential scope is `resolve_account`** — own keys only, never the public
  `resolve`. The product-baked pair signs as the PRODUCT's Binance account; a
  fallback here would mirror the product's fill history into the user's own
  database as if it were their trading record.
- **The statistics follow nautilus's conventions**
  (`crates/analysis/src/statistics/`), because they are the ones that do not
  quietly lie: a BREAKEVEN counts in `winRate`'s denominator (it was still a
  trade) but is excluded from `expectancy` (it has no winner or loser to
  average); `profitFactor` is `null`, not infinite, when there are no losing
  trades, so the agent reports *unknown* rather than a perfect score. An
  uncomputable statistic serializes as JSON `null`, never `0` — the tool
  description says so explicitly, because the model reading the payload cannot
  infer it.
- **Fetching is best-effort.** A rate-limited or unreachable exchange
  downgrades the `sync` field to an explanation and the tool still answers from
  the local history — which is the entire reason for keeping a ledger.
- **Statistics are per TRADE, not per fill.** Fills are matched into round
  trips first (`trades.rs::round_trips`): one position opened and closed again
  is ONE trade however many fills it spanned. This is not cosmetic — an ENTRY
  fill carries `realizedPnl = 0`, so a per-fill statistic counts every entry as
  a breakeven and *understates* the win rate. A winning position that scaled
  out across three fills reads as a 33% win rate per fill and 100% per trade.
  Positions still open at the end of the history have no realized result and
  are excluded, with `fillsRecorded` reported so the gap is visible rather
  than silent.
- **PnL is NET of both legs' commission.** A trade grossed +5 on 6 of fees is a
  loss, and is counted as one. Matching is FIFO within
  `(margin, symbol, positionSide)` and works unchanged for one-way and hedge
  mode; a fill whose side is neither BUY nor SELL is skipped, never guessed.
- **`per_symbol_performance`** feeds the ledger's other two consumers:
  `crypto_screener`'s `rankBy: "myPerformance"` (hits ordered by the user's
  own expectancy on that symbol) and the risk audit's `realizedBySymbol`
  rollup — the one place its otherwise forward-looking numbers meet what has
  actually been paid. Symbols with fewer than `min_trades` completed round
  trips (default 3) are never ranked this way and keep their score order; one
  lucky trade must not outrank a real record. The screener reads only the
  LOCAL ledger, never a signed endpoint, so it stays usable with no Binance
  credentials.

## 5b. Monad (`builtin.monad`) — `crates/toolsets/monad-tools` (feature `monad`)

Strictly read-only Monad EVM reads over `kawai-monad` (alloy). RPC + contract
addresses come from `logic::monad_contracts` (NETWORKS.md mirror) and are
pinned at toolset build — the model never supplies an RPC URL. The device
wallet address is bound at construction (desktop keychain); every tool
prompt-free. Also gets webread + runtime tools.

| Tool | Purpose |
|---|---|
| `monad_wallet_status` | one-call wallet snapshot: native MON + stablecoin + KAWAI balances via the canonical Multicall3 aggregate, with block height |
| `monad_token_balance` | ERC-20 balance for a (token, wallet) pair — "usdt"/"kawai" presets or an address; raw + human-readable |
| `monad_token_info` | ERC-20 symbol + decimals |
| `monad_gas_price` | current gas price (gwei) |
| `monad_chain_status` | latest block number + chain id |
| `monad_tx_receipt` | tx status by hash: pending / success / failed + block + explorer link |
| `monad_logs` | recent ERC-20 Transfer activity for an address (in + out, newest first) over a bounded block window (default 50k requested, cap 200k blocks; cap 200 logs) — endpoints that cap getLogs ranges (public Monad RPC: 100 blocks) are handled by adaptive shrink; the result reports the window actually scanned + `rangeShrunk` |
| `monad_allowance` | ERC-20 allowance (defaults: device wallet × stablecoin × PaymentVault) |

## 6. Cross-cutting: web read/search — `crates/toolsets/webread`

Registered under `webread::any_engine()` (desktop webview or Cloudflare configured; kawai-web
degrades to CF-only). Added to office (via `office_toolset`), presentation, and binance.

| Tool | Purpose |
|---|---|
| `web_read` | engine chain: on-device webview → CF Browser Rendering (budgeted) → CF `/markdown`; challenge detection, 15-min LRU, 12k-char cap |
| `web_search` | Bing SERP through the same chain; every hit auto-fetched |

## 7. Generated tools — `crates/generated-tools/*`

Per-category `AgentTool` crates for public-API wrappers. One category = one
crate; each tool is a thin typed wrapper over a public API. Hand-maintained —
edit the tool files directly — except `coinmarketcap`, generated from the
CoinMarketCap TypeScript SDK (`coinmarketcap-api-typescript/`) by
`crates/generated-tools/coinmarketcap/tools/gen.py`. All categories merge
first-wins into the supervisor's `auto` registry. Categories:

| Crate | Example tools (non-exhaustive) |
|---|---|
| `browser` | `browser_markdown_extract`, `browser_content_extract`, `browser_json_extract`, `browser_links_extract`, `browser_scrape_elements` |
| `coinmarketcap` | `crypto_map`, `crypto_listings_latest`, `price_conversion`, `kline_candles`, `dex_search` |
| `entertainment` | `search_anime`, `get_top_anime`, `search_manga`, `search_artist`, `search_album`, `search_books`, `get_book_by_isbn`, `search_photos`, `search_videos`, `search_poems_by_title`, `get_tv_show_detail`, `search_star_wars_people` |
| `finance` | `get_stock_quote`, `get_stock_history`, `search_crypto`, `get_crypto_price`, `get_crypto_klines`, `get_forex_history`, `currency_exchange`, `get_balance_sheet`, `get_cashflow`, `get_income_statement`, `get_insider_transactions`, `get_stock_news` |
| `food-drink` | `search_recipe`, `get_random_recipe`, `search_cocktail`, `get_food_by_barcode`, `get_all_fruits` |
| `gaming` | `get_pokemon`, `get_pokemon_species`, `draw_cards` |
| `geospace` | `geocode`, `get_ip_location`, `get_earthquakes_by_region`, `get_sun_times`, `get_iss_position`, `get_flights_in_area` |
| `knowledge` | `search_papers`, `search_github_repos`, `get_github_repo`, `get_github_user`, `calculate`, `diagram_generate`, `diagram_render`, `validate_email`, `define_word` |
| `news-media` | `hacker_news_top_stories`, `google_news_search` (keyless Google News RSS fallback), `market_squawk`, `market_squawk_search` (FinancialJuice) |
| `religion` | `get_quran_surah`, `get_bible_verse`, `get_trivia_questions` |
| `sports` | `get_competitions`, `get_competition_standings`, `get_team_info`, `get_match_detail`, `get_tv_schedule` |
| `composio` | `composio_list_toolkits`, `composio_list_tools`, `composio_execute`, `composio_authorize`, `composio_list_connections` |
| `utility` | `draw_cards`, `get_chuck_norris_joke`, `search_star_wars_people`, `validate_email`, … |
| `weather-geo` | `get_weather`, `get_weather_forecast`, `get_country_info`, `get_time_in_timezone` |
| `wikipedia` | `search_wikipedia`-family lookups (`get_person_info`, etc.) |

Full inventory: `grep -rhoE 'const NAME: &'"'"'static str = "[a-z_0-9]+"' crates/generated-tools`.

## 8. Planner discovery — `crates/foundation/tool-catalog`

- The planner prompt carries **no** catalog: only the core whitelist (§1).
- Tool discovery = ≤2 bounded search rounds against the shared sqld catalog, read
  through a **per-device embedded replica** (vector + BM25 fused via RRF; vector side is
  an exact cosine scan over the catalog rows — brute force is the real search path);
  1 corrective round on plan validation failure; hard cap 6 LLM calls per `plan_task`.
  The replica keeps discovery working offline; `sync_shared_catalog` converges it in
  the background (startup prefetch + a row-count freshness gate).
- The emitted plan is validated against the **full local `ToolRegistry`** (structure, dispatch
  keys, confirmation policy, per-step args vs each tool's `input_schema`) — fail-fast before
  execution.
- Host: **sqld self-hosted** di `127.0.0.1:8084` (instance `toolcatalog`, data
  `~/.kawai/sqld/toolcatalog/`, dijalankan `scripts/sqld/run-local.sh`). Katalog adalah
  satu DB yang sepenuhnya re-seedable dari repo — tidak ada state yang tidak bisa
  dibangun ulang. Kredensial: `KAWAI_TURSO_DB_URL` / `KAWAI_TURSO_AUTH_TOKEN` (nama env
  lama, tetap dipakai kode; nilai URL kini `http://127.0.0.1:8084`) → baked constants
  dari `kawai-vault/constants` bila env kosong.
- **Akses**: auth = satu kunci JWT Ed25519 (`SQLD_AUTH_JWT_KEY_FILE`, raw base64url;
  format PEM gagal `JwtInvalid`). sqld TANPA per-token permissions — token valid =
  full read/write. `KAWAI_TURSO_WRITE_TOKEN` (= SEED token) tetap dipakai seeder untuk
  seed/prune; mitigasi akses tulis: DB bisa selalu di-reseed dari repo.

## 9. Seeder & drift gate

- **Jalur utama: CI.** `.github/workflows/catalog-seed.yml` men-seed katalog bersama
  (`https://catalog.kawai.pro`) dari commit `head_sha` run `ci` yang hijau di `main`
  — **hanya kalau ada diff**: job pertama-tama membandingkan toolset gabungan tree itu
  dengan katalog per baris (`content_hash`: name + description + input schema + kind)
  dan berhenti tanpa menulis kalau semuanya sama. Sebagian besar push tidak mengubah
  apa pun yang ditemukan planner, dan seed tanpa perubahan tetap me-re-embed semua
  baris + memicu sync ulang di setiap device. Run otomatis hanya upsert
  (tambah/update); `--prune` (menghapus baris tool yang sudah tidak ada — artinya
  mencabut tool dari SEMUA device) hanya lewat `workflow_dispatch` di `main` dengan
  input `prune` dicentang. Job itu butuh secret `KAWAI_TURSO_WRITE_TOKEN` (token
  SEED/admin — sqld tidak punya permission per-token, jadi token ini juga yang dipakai
  drift gate untuk membaca) dan memakai variable `CATALOG_SEED_URL` bila host bukan
  default. Run-nya antre (`concurrency: catalog-seed`, tanpa cancel) supaya dua seed
  tidak pernah saling menyela di tengah upsert, dan setiap seed diakhiri drift gate
  sebagai bukti cakupan.
- **Lokal** (sqld dev, `scripts/sqld/run-local.sh start` dengan JWT auth aktif):
  `KAWAI_TURSO_DB_URL=http://127.0.0.1:8084 KAWAI_TURSO_WRITE_TOKEN=… cargo run
  --manifest-path src-tauri/Cargo.toml --example seed_tool_catalog --features
  catalog-seed [-- --prune]` — `upsert_tools` memprovision tabel + index vektor +
  mirror FTS5 sendiri, jadi DB kosong cukup tanpa bootstrap script.
- **Feature set-nya satu alias**: `catalog-seed` (src-tauri/Cargo.toml) = union semua
  domain yang dibangun `src-tauri/examples/catalog_composition.rs`. Komposisinya
  fail-fast, jadi domain yang feature-nya hilang menggagalkan seed alih-alih diam-diam
  keluar dari katalog.
- **Drift check / diff probe** (read-only): `cargo run --manifest-path src-tauri/Cargo.toml
  --example tool_catalog_drift_check --features catalog-seed [-- --probe]` — tanpa
  `--probe` exit 1 pada drift apa pun (gate pasca-seed: `added`, `changed`, `stale`);
  dengan `--probe` exit 0 asal perbandingan bisa dilakukan dan verdict-nya satu baris
  `DIFF: none` / `DIFF: N added, N changed, N stale` (itu yang dibaca workflow untuk
  memutuskan menulis atau tidak). Perbandingannya SEMANTIK pada `input_schema` —
  urutan key JSON tidak dihitung sebagai perubahan, karena `serde_json`'s
  `preserve_order` ikut hidup di graph dan dulu membuat 292 baris terlihat "berubah"
  hanya karena satu crate masuk.
- Kedua example berbagi satu komposisi toolset: `src-tauri/examples/catalog_composition.rs` (jangan duplikasi logika di sana).

## 10. Adding a tool — checklist

1. Implement `AgentTool` in the owning crate (or a generated-tools category if it's a public
   API wrapper).
2. Register it in the right agent's `build_tools` (or `add_runtime_tools` if cross-cutting).
   First-wins in the merged registry — don't reuse an existing NAME with different semantics.
3. Override `requires_confirmation()` if side-effecting.
4. It is automatically discoverable by the planner **only if** it's in the local registry the
   supervisor builds (`build_supervisor_registry`) — verify with
   `src-tauri/examples/tool_catalog_narrow_check.rs`.
5. Update this file (+ `AGENTS.md` crate table) in the same commit. If the tool's output
   should get a custom Workbench view, follow §11.5.

## 11. Tool output → frontend: shape, storage, delivery

How a supervisor step's tool output travels from the Rust scheduler to the Workbench viewer,
and which view renders it. Source of truth for shapes is the Rust code cited per row — update
this section when a tool's output changes. Render code:
`frontend/src/features/workbench/components/tool-views/`.

```
tool call (Rust)                     transport event                    frontend
──────────────────────────────────────────────────────────────────────────────
AgentTool::call → Output (String) ─▶ stepCompleted { output ≤2000 chars } ─▶ renderStepReport(tool, output)
                                    + artifacts: ArtifactInfo[]             (tool-views/)
                                    full body kept backend-side (see §11.2)
```

### 11.1 Delivery (the wire)

| Channel | What crosses | Cap |
|---|---|---|
| `stepCompleted.output` | preview string (raw tool output, possibly cut mid-JSON) | 2000 chars — `STEP_EVENT_OUTPUT_MAX_CHARS`, `src-tauri/src/supervisor.rs` |
| `stepCompleted.artifacts` | `ArtifactInfo[]` (file handles produced by the tool) | metadata only |
| `planCompleted.final_output` | the synthesized deliverable | **uncapped** |
| `planStarted.planKey` / `planRevised.planKey` | hash of the executing plan — the read key for persisted step results; changes on replan | — |
| `supervisor_step_output` op | **full body** of one persisted step result (pull, not push) | — |

Full step bodies live in `supervisor_step_results` and never ride the wire.
The viewer always fetches the full body for an opened report:
`useWorkbench.loadFullOutput(stepId, planKey)` calls the op once per opened
step (per-instance cache in `useStepReport`) and re-renders with the full
text — see `DeliverableViewer` and `PastRunCanvas`. Past runs read through
their OWN `planKey`; a record without one passes `""`, which hits
`supervisor::step_output`'s session-scope fallback (newest rows for that step
id, still user-scoped — a same-id step from a newer run can win). The
JSON-repair in `parseMaybeJson` remains as the safety net for fetch failures —
the ≤2000-char preview stays visible then.

### 11.2 Storage

| Data | Where | Notes |
|---|---|---|
| Full step output (text) | `supervisor_step_results` SQLite table, keyed by plan-JSON hash | read path: `supervisor_step_output` op (both wrappers, auth at edge); also powers Resume + the ExecutionMemo |
| Per-step artifacts + failure text | embedded in the persisted plan record (session history JSON); restored on reopen by `hydrateStep` / `restorePersisted` | metadata only — full artifact files stay in the office store; records written before these fields existed restore empty |
| Run progress (partial records) | the SAME plan-record row, appended once at plan start and updated in place per step event (`update_chat_message` op, both wrappers); a row that stays `partial: true` never reached a terminal event and renders as an interrupted run | avoids one history row per write; transcripts render partials via `planToText`'s interrupted note |
| Files a tool produces (docx, pdf, svg, decks) | office store (`<data_root>/<user>/docs/`), referenced by handle | `ArtifactInfo { handle, filename }` rides the event; preview via `office_read_file` |
| Final deliverable | `planCompleted.final_output` on the wire; persisted plan record goes to session history | user-exportable to a stored .pdf/.docx via the `export_deliverable` op (auto-persist to the office store is still an open S2 item) |
| Sessions / messages | `sessions` / `messages` tables | chat history, not tool output |

### 11.3 Render map (tool → view)

Registry: `tool-views/index.tsx`. Every view receives the (possibly repaired)
parsed JSON, or the raw string. Unlisted tools fall through to the heuristic
`FallbackView` (markdown-ish text → Streamdown; array of records → cards;
record → key-value; scalar array → bullets).

Office / PDF (`kawai-office`, `office-tools/pdf`):

| Tool | Output shape | View |
|---|---|---|
| `office_list_files` | `{"files":[{id, originalName, ext, bytes, createdAt}]}` | `FileListView` — ext badge, size, date, id |
| `office_read_document` / `office_create_document` | `{"markdown":"…"}` | `MarkdownView` (Streamdown) |
| `office_document_info` | metadata record | `KeyValueView` |
| `pdf_extract_text` | TWO shapes — supervisor dispatch (first-wins) serves the kawai-office wrapper: `{"text":"--- page 1 ---\n…"}`; the office-tools/pdf variant emits `{"pages":{"1":"text",…}}` | `PdfPagesView` — collapsible panel per page (both shapes split into pages) |
| `pdf_search_text` | `{"pattern":"…","matches":[…]}` | key-value with match count |
| `pdf_info` / `pdf_metadata_get` | `{"metadata":{…}}` | `KeyValueView` |
| `pdf_page_info` | page record | `KeyValueView` |

Speech (`src-tauri/src/logic/tts_tools.rs`, desktop runtime only):

| Tool | Output shape | View |
|---|---|---|
| `speech_synthesize` | `{"kind":"speech_audio", fileId, fileName, voice, language, sampleRate, durationSeconds, characters, truncated?, note}` — WAV in the Library | `renderSpeechAudio` — metric grid (voice/language/length/rate/chars), inline `<audio>` over the stored bytes, stored-file row, truncation `note` as footnote |

3D stills (`src-tauri/src/logic/jolteon_tools.rs`, `jolteon` feature; `jolteon::supported()` — no web process):

| Tool | Output shape | View |
|---|---|---|
| `media_3d_render` | `{"kind":"media_3d", lane:"3d", engine:"Jolteon", fileId, fileName, source, width, height, resolution, elapsedMs, ok, report, issues[], script, sheets:[{kind,fileId,fileName}], sheetError, note}` — the still plus its contact sheet in the Library | `renderMedia3d` — metric grid (resolution / render ms / oracle verdict / source), the still's stored-file row + one row per contact sheet (`4-view sheet` / `6-view turntable sheet`), `issues` list (the render oracle's repair signal), collapsible report + the exact Jolteon-Pipe script, `sheetError` as a footnote |

Local media lanes (`src-tauri/src/logic/{clipen,caulker,hullyeah,rootcause,bonedry}_tools.rs`,
`clipen`/`caulker`/`hullyeah`/`rootcause`/`bonedry` features; each lane's
`supported()` — no web process, desktop release only). **No view yet**: the
frontend is deliberately unwired (UI/UX undecided), so every envelope falls
through to `FallbackView` until a renderer lands — the shapes below are the
contract those renderers will read.

| Tool | Output shape | View |
|---|---|---|
| `media_vector_draw` (Clipen) | `{"kind":"media_vector", lane:"2d", engine:"Clipen", fileId, fileName, format, bytes, imported?, ok, width, height, issues[], elapsedMs, script, note}` — svg/ai/pdf/dxf/png/forma in the Library; `forma` is the extrusion profile for `media_3d_model` | none yet — `FallbackView` |
| `media_level_design` (Caulker) | `{"kind":"media_level", lane:"level", engine:"Caulker", fileId, fileName, format, bytes, imported?, ok, brushes, invalidBrushes[], volumeM3, rooms[], leak:{leaked, entityInSolid?, leakedEntity?, escapePathPoints, voxelSize}, nav:{islands, walkableAreaM2, minHeadroom, nodes, voxelXY}, fgdErrors[], reach[], sight[], text, issues[], elapsedMs, script, note}` — map/glb/tscn/usda/svg/png; the verdict IS the product | none yet — `FallbackView` |
| `media_mesh_optimize` (Hullyeah) | `{"kind":"media_mesh", lane:"mesh", engine:"Hullyeah", fileId, fileName, format, bytes, imported?, ok, health:{verts, tris, watertight, components, boundaryEdges, nonManifoldEdges, zeroAreaTris, size:[x,y,z]}, uv?, hulls?, physics?, lods, stats, text, issues[], elapsedMs, script, note}` — 11 export formats; the health numbers are the grade | none yet — `FallbackView` |
| `media_world_generate` (Rootcause) | `{"kind":"media_world", lane:"world", engine:"Rootcause", fileId, fileName, format, bytes, ok, asset, species, seed, target, totalAssets, assets[], vertices, triangles, skinJoints, terrain?:{reliefM, meanSvf, maxSlopeDeg}, lint[], stats, issues[], elapsedMs, script, note}` — ONE asset per call; `assets[]` lists everything the run touched | none yet — `FallbackView` |
| `media_rig_animate` (BoneDry) | `{"kind":"media_rig", lane:"rig", engine:"BoneDry", fileId, fileName, format, bytes, imported?, ok, domain:"3d"\|"2d", links, joints, loops, totalMassKg, clipName?, clipFrames?, maxLoopResidualM?, skinRefine[], lint[], extraFiles:[{fileId, fileName}], issues[], elapsedMs, script, note}` — glb/png (3D) or the 2D set; the lint is the grade | none yet — `FallbackView` |

Memory / knowledge (`kawai-memory`, `kawai-knowledge`):

| Tool | Output shape | View |
|---|---|---|
| `memory_search` | text lines `- (kind \| mem_id) Title: content` | `MemoryLinesView` — badge = kind |
| `memory_graph_search` | `## Entity` sections of the same lines | `MemoryGraphView` |
| `memory_save` | `{kind:"memory_saved", memoryId, memoryKind, title, namespace, pinned}` | `MemorySavedView` — "Saved to memory" + kind/pinned pills, title, id |
| `memory_forget` | `{kind:"memory_forgotten", memoryId, deleted, note}` | `MemoryForgottenView` — "Forgotten" vs "Nothing to forget", id + note |
| `knowledge_search` | `{"hits":[{source, locator, content, fileId}], "note"?}` — empty search → `hits: []` with retry guidance in `note`; a bare hit array is the pre-envelope shape of already-persisted rows | `renderKnowledgeSearch` (shared via `tool-renderers/knowledge.tsx`) — count line + source/locator/content cards, `note` as footnote |
| `session_step_results` | `{"entries":[{run, is_last_run, tool, finished_at, output, truncated}], "note"?}` | `SessionStepResultsView` — card per entry, markdown body, "last run" pill, truncation note |

Binance (`crates/toolsets/binance`):

| Tool | Output shape | View |
|---|---|---|
| `crypto_price` | `{symbol, lastPrice, priceChange, priceChangePercent, openPrice, highPrice, lowPrice, volume, quoteVolume, bidPrice, askPrice, weightedAvgPrice, count, _source}` | `renderTicker24` |
| `crypto_depth` | `{symbol, book:{bestBid, bestAsk, spread, mid}, bids, asks}` | `renderBinanceDepth` |
| `crypto_klines` | `{symbol, interval, count, candles:[[openTime, open, high, low, close, volume],…], _source}` | `chart(binanceKlineSeries)` |
| `crypto_ta_analyze` | indicator finals (e.g. `rsi14`, `ema9`, `macd12269`) + `windowChangePct`, `skipped` | `renderBinanceTa` |
| `crypto_market_structure` | `{kind:"market_structure", symbol:{symbol, interval, half_width}, last_close, candles, atr, er, trend, swings:[{bar, price, kind, age}], levels:[{price, distance_pct, touches, side, last_touch_age}], last_break:{direction, level, bars_ago}, skipped}` | `renderMarketStructure` |
| `crypto_balances` | `{canTrade, balances:[{asset, free, locked}]}` | `renderBinanceBalances` |
| `crypto_open_orders` | `{count, orders:[…]}` | `renderBinanceOpenOrders` |
| `crypto_screener` | `{kind:"screener", screen, screens, direction, universe, interval, scanned, skipped, hitsTotal, perScreen, hits:[{screen, symbol, last, change24hPct, score, reasons, myPerformance, structure:{trend, nearestLevel:{price, side, distancePct, touches, lastTouchAge}, lastBreak:{direction, level, barsAgo}}}], rankBy, rankByAutomatic, structureFiltered, structureFilter:{side, maxDistancePct, minTouches}, partial, errors}` | `renderCryptoScreener` — hit table + Structure column (R/S, price, signed distance, touch count) |
| `stock_quote` / `stock_info` | `{symbol, bidPrice?, askPrice?, bidSize?, askSize?, mid?}` / `{symbol, tradability, fractionable, …}` | `KeyValueView` (via `genericKv`) |

Finance (`generated-tools/finance`):

| Tool | Output shape | View |
|---|---|---|
| `get_stock_price` / `get_stock_quote` / `get_stock_detail` | `{symbol, name?, price, change, percent_change, previous_close?, open?, day_high?, day_low?, volume?, market_cap?, fifty_two_week_*?, source}` (shape varies by provider fallback: TwelveData → StockTwits → yfinance → AlphaVantage) | `StockQuoteView` — big price + ▲/▼ pill + detail grid |
| `get_stock_history` | `{"meta":…,"values":[{datetime, close, …}]}` (TwelveData time_series) | `SparklineView` — SVG sparkline + period delta |
| `trending_stocks` | `{"trending":[{symbol, title, watchers}]}` | `TrendingView` — ranked list, "N pengamat" |
| `stock_social_feed` | `{"symbol","count","messages":[{user, body, sentiment, created_at, likes}]}` | `SocialFeedView` — sentiment tally + badge per post |
| `stock_sentiment` | aggregate sentiment record | fallback (key-value) |
| `get_stock_news` / `get_reddit_posts` | `{"articles"\|"posts":[{title, summary, publisher, link, published?}]}` | `NewsListView` — headline cards, id-ID dates |
| `get_balance_sheet` / `get_income_statement` / `get_cashflow` | `{"ticker","freq","count","statements":[…]}` (yfinance) | `FinancialTableView` — periods × line items |

CoinMarketCap (generated-tools/coinmarketcap — 68 tools):

All CMC tools return the raw upstream HTTP body — the vendor envelope
`{"status":{"error_code":…},"data":…}` passes through verbatim (http-common
`ToolBase::exec`, GET). Views unwrap it in `tool-views/cmc-views.tsx`;
`error_code ≠ 0` or an unrecognized shape returns null → `FallbackView`.

| Tools | `data` shape | View |
|---|---|---|
| `crypto_listings_latest` / `_historical`, `crypto_quotes_latest` / `_historical`, `dex_listings_quotes`, `dex_pairs_quotes_latest`, `dex_token_price`, `dex_token_liquidity`, `simple_price`, `rwa_quotes_latest`, `flipside_fcas_quotes_latest`, `index_cmc100_latest` / `_historical`, `index_cmc20_latest` / `_historical`, `global_metrics_quotes_latest` / `_historical` (incl. `{quotes:[…]}` records) | records with `quote.USD` `{price, percent_change_24h, market_cap, …}` | `CmcView` → quote rows: rank, name/symbol, price, ▲/▼ 24h, compact market cap |
| `fear_and_greed_latest` / `_historical` | `[{value, value_classification}]` | `CmcFearGreedView` — big index + tone pill (Rakus/Takut) |
| `kline_candles`, `kline_points`, `dex_pairs_ohlcv_latest` / `_historical` | positional candles `[open, high, low, close, volume, timestamp, traders]` | `CmcOhlcvView` → `SparklineView` over closes (index 3) |
| everything else (`crypto_info`, `exchange_*`, `dex_*` info/security/holders, `rwa_*` lists, `*_map`, derivatives, posts, …) | record → flattened key-value; plain record array → titled cards | `CmcView` smart dispatch |

Monad (`crates/toolsets/monad-tools` — all camelCase + top-level `chain`
stamp; views in `tool-views/monad-views.tsx`, unrecognized shape →
`GenericHumanView`, never nothing):

| Tool | Output shape | View |
|---|---|---|
| `monad_wallet_status` | `{address, balanceWei, balanceMon, blockNumber, tokens:[{label, address, available, raw, formatted}], rpcUrl, chain}` | `MonadWalletStatusView` — big MON balance + token cards |
| `monad_token_balance` / `monad_allowance` | `{token, wallet\|owner, spender?, raw, formatted, decimals, rpcUrl, chain}` | `MonadTokenBalanceView` — big formatted amount + raw/decimals |
| `monad_gas_price` | `{gasPriceGwei, isDynamicFee, rpcUrl, chain}` | `MonadGasView` — big gwei value |
| `monad_chain_status` | `{rpcUrl, blockNumber, chainId, chain}` | `MonadChainStatusView` — key-value |
| `monad_tx_receipt` | `{txHash, status: success\|failed\|pending, blockNumber?, explorerUrl, chain}` | `MonadTxReceiptView` — status pill + explorer link |
| `monad_logs` | `{tokenLabel, scannedBlocks, transfers:[{txHash, blockNumber, direction, counterparty, amountRaw}], truncated, chain}` | `MonadLogsView` — in/out transfer rows |
| `monad_token_info` | `{address, symbol, decimals, rpcUrl, chain}` | `MonadTokenInfoView` — key-value |

Analytics export & runtime notes:

| Tool | Output shape | View |
|---|---|---|
| `data_export` | `{fileId, filename, format: csv\|parquet\|xlsx, rows, bytes}` | `FileCreatedView` — stored-file card, click opens the preview (xlsx previews as a typed table) |
| `data_fetch` | `{kind:"data", fileId, filename, symbol, interval, periodsPerYear, rows, bytes, columns, nextStep}` | `renderDataFetch` — candles card (symbol · rows · interval · bars/yr · size), click opens the csv preview |
| `deep_write` / `draft_document` / `plan_task` / `plan_revise` / `artifact_recall` | loop-intercepted by the agent engine before dispatch (`subagents.rs`) — never produce step outputs; nothing to register | — |
| `memory_search` / `memory_graph_search` / `session_step_results` | see Memory/knowledge above (already registered) | — |

Generic (any tool):

| Situation | View |
|---|---|
| JSON array of records with a title-ish field | cards (`RecordListView`) |
| JSON record | key-value grid |
| JSON scalar array | bullet list |
| text with markdown structure (`#`/`-`/`1.`) | Streamdown |
| plain text | Streamdown paragraph |
| JSON cut off mid-string/bracket | repaired prefix, rendered normally (no disclaimer) |

### 11.4 Formatting rules (`tool-views/format.ts`)

- Locale `id-ID` everywhere: `Intl.NumberFormat` (compact for volume/market
  cap), `Intl.DateTimeFormat` (accepts epoch s/ms and ISO strings).
- Percent deltas carry an explicit sign: `+2,34%` / `-1,05%`.
- Copy is human, not field names: "5 dokumen ditemukan", "▲ Naik +2,3%".
- `parseMaybeJson` = parse → on failure repair (boundary-first backward sweep,
  dangling-brace/comma cleanup) → raw string as last resort.

### 11.5 Adding a tool view

1. Confirm the exact output shape in the tool's Rust source (`json!({...})`).
2. Add a view (or reuse a category view) in `tool-views/views.tsx`.
3. Register it in the `registry` map in `tool-views/index.tsx`.
4. Prefer null over wrong: a registry fn that returns `null` (shape mismatch)
   falls back to `FallbackView` instead of rendering lies.
