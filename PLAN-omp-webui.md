# PLAN — omp webview borrow: tool cards + transcript

User ask: borrow oh-my-pi's **webview** presentation (not its CLI) into kawai's React
frontend. Confirmed slices: **`toolcards`** (omp's tool-card system) + **`transcript`**
(omp's transcript UX). Explicitly out of scope: omp's color palette (`tokens.css`),
embedding `collab-web` as a surface. **User correction (2026-12-15): the borrow is
not UI-only — each borrowed capability must carry the backend logic that feeds it,
or the copied UI has nothing to render.** §2.4 maps every borrowed UI capability to
the backend stream that serves it today, and the phase plan interleaves the two
backend deltas that are genuinely missing (B1 thinking, B2 progress tails). This
document is the survey + porting plan the user asked for before any build (`survey`
first).

Source tree: checkout upstream oh-my-pi (`packages/collab-web/src/`, clone
referensi di `~/.cache/kawai/oh-my-pi`; `/oh-my-pi/` di root repo di-ignore) —
the standalone React SPA omp ships for remote guest sessions. It is the webview
analog of kawai's `frontend/`.

---

## 1. Source inventory (omp `collab-web`)

### 1.1 Tool-card subsystem — `tool-render/`

| File | Lines | Role |
|---|---|---|
| `ToolView.tsx` | 142 | Card chrome + dispatch: collapse, status, summary line, partial-output tail |
| `registry.ts` | 78 | `resolveToolRenderer(name)` → per-tool renderer or `genericRenderer` |
| `types.ts` | — | `ToolRenderer { Summary; Body? }`, `ToolRenderProps {name, args, result?, running?, host?}`, `ToolRenderHost` |
| `parts.tsx` | 293 | Shared primitives: `Badge`, `Badges`, `PathText`, `KvGrid`/`Kv`, `Output`, `CodeBlock`, `ResultText`, `ResultImages`, `Note`, `Row`, `InvalidArg`, `DiffBlock`, `AgentLink` |
| `util.ts` | 184 | `str/num/truncate/stripAnsi/replaceTabs/shortenPath/detailsRecord/resultTextOf/resultImagesOf/…` |
| `tool-render.css` | 640 | `tv-*` classes; every color resolves a `--tv-*` var from a host var **with a static oklch fallback** |
| `tools/*` | 31 files | Per-tool Summary/Body (`bash`, `edit`, `read`, `write`, `grep`, `glob`, `eval`, `task`, `todo`, `web-search`, …) |

`ToolView` behavior spec (what the chrome actually does):

- `status = running ? "run" : result?.isError ? "err" : result ? "ok" : "pending"`.
- Header button (`tv-head`, `aria-expanded`): spinner or status dot → name →
  `<renderer.Summary>` → chevron. Body renders only when open.
- `intent` (omp wire field `i`) renders as a one-line human label above the body —
  kawai's analog is `SupervisorStep.argsSummary`.
- While running with no result, a partial string tail-capped to **2048 chars** renders
  in `tv-partial` (ANSI-stripped, tabs widened).
- Bash nesting: `result.details.toolCommands[]` renders recursive child `ToolView`s.

### 1.2 Transcript — `components/transcript/`

| File | Lines | Role |
|---|---|---|
| `Transcript.tsx` | 432 | Rows, tail-lock, windowing, streaming ghost, tool pairing |
| `ToolCard.tsx` | 22 | Wire-type adapter → `ToolView` |
| `ThinkingBlock.tsx` | 26 | Collapsed-by-default thinking row |
| `Markdown.tsx` + `math.ts` | 241+82 | omp's own marked fork + katex MathML pipeline |
| `transcript.css` | 477 | `tr-*` classes; reads collab-web tokens **directly, no fallback** |

Mechanisms worth stealing verbatim (all DOM-only, no omp deps):

**Tail lock** (40px threshold):

```ts
function followTranscriptTail(el, lock, force = false) {
  if (force) lock.current = true;
  if (lock.current) el.scrollTop = el.scrollHeight;
}
function updateTranscriptTailLock(el, lock) {
  lock.current = el.scrollHeight - el.scrollTop - el.clientHeight <= 40;
}
```

**Windowing** (`WINDOW = 100`, `EARLIER_TRIGGER_PX = 200`):

- `pinnedStart: number | null` — `null` follows the tail (`entries.length - WINDOW`);
  a number pins the first mounted row so appends never unmount rows above the reader.
- `results` map built **only from visible entries** (a tool result always follows its
  call, so visible rows only pair with visible results).
- "Show N earlier" prepends one window; scroll position restores against an **anchor
  row** captured before prepend (`offset = rect.top - container.top`), exact even when
  the same commit appends live entries.
- Scroll-up past the top 200px triggers `showEarlier()`; scrolling back into the last
  40px drops the pin and re-follows.

**Streaming tail**: `stream` (partial assistant message) renders as a ghost row with
`pending`; tool calls still active (`activeTools`) render as running cards *unless* a
committed entry already carries their id; `working` with nothing visible shows a
shimmer row. `stopReason error/aborted` renders an err/warn chip + message.

**Row model**: `Row(kind: user|assistant|custom|marker, gutter, title, children)` —
gutter-labeled rows on a 64px grid column; user turns on a raised card; marker rows
for model/thinking-level changes; divider rows for compaction/branch summaries.

**Memo equality**: `EntryRow` is `memo`'d with `entryRowEqual` — an assistant row
re-renders only when the entry identity or one of its paired tool results/active
tools changed (map identity ignored).

### 1.3 Agents panel/drawer — `components/agents/` (deferred, see §6)

`AgentsPanel` (137) + `AgentDrawer` (243): running-first sorted subagent list with
status dots, token/cost/duration stats, and a **compact transcript drill-down** per
subagent (1.2 s polling against omp's relay; kill/revive/chat controls). The *visual
model* is portable; the polling/relay plumbing is omp-only.

## 2. Target inventory (kawai `frontend/`)

### 2.1 Transcript surfaces (where rows actually stream today)

| Surface | File | Today |
|---|---|---|
| Workbench run view | `features/workbench/components/progress-rail.tsx` (762) | Step cards from `SupervisorStep` (generated event union), bodies via `renderStepReport`; **no tail-follow, no windowing** — long runs grow unbounded and never auto-scroll |
| Coding page | `features/coding/coding-page.tsx` (488) | Ad-hoc `ToolCard` (status icon + name + args line + `renderStepReport` body), user/answer bubbles, changed-file rail; **no tail-follow, no collapse, no thinking row** |
| Chat (ai-elements) | `components/ai-elements/tool.tsx` + `tool-renderers/` | Vendored `Tool` Collapsible chrome (`ToolOutput`), `renderToolOutput(toolName, output)` dispatch — thin usage (`tool-workbench.tsx`, `file-preview.tsx`, offers) |

### 2.2 The two registries (must stay TWO — no second convention)

1. `features/workbench/components/tool-views/index.tsx` — `renderStepReport(tool, output: string)`
   → registry keyed by tool name → heuristic `FallbackView`. Consumed by the
   ProgressRail and the Coding page.
2. `components/ai-elements/tool-renderers/index.tsx` — `renderToolOutput(toolName, output: unknown)`
   → parsed-envelope views. Consumed by file preview, tool workbench, offers, and as
   a helper inside tool-views.

`registry-coverage.test.ts` enforces both registries cover each dispatched tool.
**The port adds neither a third registry nor new registry entries** — omp's borrow is
card *chrome* + transcript *mechanics*, not bodies (kawai's per-tool body coverage is
already broader than omp's 31 renderers).

### 2.3 Styling + dependencies available

- Tailwind v4 + shadcn semantic tokens (`index.css`): `--foreground`, `--muted-foreground`,
  `--border`, `--card`, `--muted`, `--primary`, `--ring`, `--success`, `--warning`,
  `--destructive`, `--brand`, `--font-mono`, `--radius` (0.75rem).
- Markdown/streaming already solved by vendored `lib/streamdown` (shiki, katex,
  remark/rehype — all **externalized to esm.sh** with the importmap GUARD in
  `frontend/index.html`; `@types/hast` pinned 3.0.4).
- `@tanstack/react-virtual` present but unnecessary — omp's windowing needs no
  virtualizer; do not add one.
- Icons: `<Icon name>` fetches lucide-static SVGs by name (CDN + cache) — no
  `lucide-react`, no `highlight.js` in the tree. omp components must be re-based onto
  `<Icon>`.

### 2.4 Backend streams today (what the borrowed UI would consume)

The backend half of the story — every surface already streams typed events and
persists full run bodies (`frontend/src/generated/events.ts` is generated from
`kawai_events::SupervisorEvent`; `src-tauri/src/logic/code_run.rs:157` declares
`CodeRunEvent`; supervisor replay rides persisted plan records via
`supervisor_step_output`, code-run replay rides `code_runs.turns` via
`code_get_latest_run`):

| Borrowed UI capability | Backend source today | Gap |
|---|---|---|
| Card status + summary line | `stepStarted.argsSummary` (supervisor); `ToolCall{args}` (code_run) — persisted in both | none — the frontend derives the Summary |
| Structured per-tool body | `stepCompleted.output` preview + full body via `supervisor_step_output`; `ToolResult.output` (code_run) | none |
| Running spinner / call↔result pairing | `stepStarted`→`stepCompleted`/`stepFailed` by `stepId`; `ToolCall`/`ToolResult` by `id` (code_run) | none |
| **Partial output tail while running** (`tv-partial` / omp `partialResult`) | `toolProgress{stepId, tool, line}` — **already folded** (`plan-reducer.ts:338` keeps the latest line per step) and rendered raw in `progress-rail.tsx:231` (NeuroSploit-fed today) | presentation only (becomes the card's `tv-partial` tail); code tools emit no lines — backend delta B2, optional |
| **Thinking blocks** | `planningActivity{text}` — already folded (`plan-reducer.ts:491`, kept as `plannerActivity` on the state) | presentation only (becomes a `ThinkingBlock` row); code_run drops the cloud tier's `reasoning_content` deltas (`CodeModel::complete` has no reasoning channel) — backend delta B1 |
| Streaming prose rows | `TextDelta{text}` **already streams** from `code_run` (prose before the tool fence) | **the frontend `CodeRunEvent` union (`code-run-state.ts`) drops it** |
| Compaction / replan markers | code_run `Compacted{summarized}`; supervisor `planRevising`/`planRevised` (prior plan versions already surfaced in the rail) | **the coding page's `CodeRunEvent` union drops `compacted`** |
| Stop chips | `Finished.stop_reason`, `stepFailed.kind`, `planFailed.error` | none |
| Confirmation with preview | `confirmationRequested{preview}` (tool-computed diff/size) | none |
| Token cost per step | `stepUsage{inputTokens, outputTokens}` | none |
| Replay with windowing | `code_get_latest_run` (`CodeRunSnapshot.turns[]` incl. per-tool records); persisted plan records + `hydrateStep`; flat `messages` table (legacy list only) | the Coding page never loads the snapshot on mount |
| Subagent/step drill-down (omp drawer) | `supervisor_step_output` already serves a step's FULL body (the deliverable-sources panel uses it) | none for v1 — the drawer reads the full body on open |

**Conclusion:** omp's backend is a session-transcript store + relay; kawai's backend
already streams richer typed events and persists more. The reason a copied webui
"tidak akan jalan" is that the frontend unions discard the events the borrowed UI
needs (`TextDelta`, `Compacted`, `toolProgress`, `planningActivity`) — plumbing, not
protocol. The omp `SessionEntry` wire union is therefore **not ported**: the
transcript component adapts each kawai surface's own event union into rows
(two adapters: `CodeRunEvent`→rows, `SupervisorEvent`→rows).

## 3. Piece-by-piece verdict

| omp piece | Verdict | Lands in |
|---|---|---|
| `ToolView.tsx` chrome (collapse, status, summary slot, partial tail) | **Port** | new `frontend/src/components/tool-card/` |
| `parts.tsx` primitives | **Port** (subset) | `frontend/src/components/tool-card/primitives.tsx` |
| `tool-render.css` `tv-*` + `--tv-*` bridge | **Port** with kawai token bridge (§4) | `frontend/src/components/tool-card/tool-card.css` |
| `registry.ts` | **Skip** — kawai keeps `renderStepReport`/`renderToolOutput` | — |
| `tools/*` (31 bodies) | **Skip** — kawai bodies already exist per tool family | existing registries |
| `Transcript.tsx` tail-lock + windowing + anchor restore | **Port** (verbatim algorithm) | new `frontend/src/components/transcript/` |
| `Row`/gutter model + marker/divider rows | **Port** (user/assistant/tool/marker) | `transcript/` |
| `ToolCard.tsx` adapter shape | **Port** | `transcript/` wraps `tool-card/` + `renderStepReport` |
| `ThinkingBlock` | **Port** | `transcript/thinking-block.tsx` |
| streaming ghost / stop chips / shimmer | **Port** | `transcript/` |
| `Markdown.tsx` + `StreamingMarkdown` + `math.ts` | **Skip** — `lib/streamdown` already streams markdown+math with the same guarantees (sanitized, esm.sh katex) | — |
| `transcript.css` token layer | **Adapt** — map collab-web vars → shadcn tokens (§4) | `transcript/transcript.css` |
| `agents/` panel+drawer | **Defer** (§6) — visual model useful, needs a kawai backend surface first | — |
| `lib/` (GuestClient, socket, codec, transcript-poll, jsonl) | **Skip** — kawai is local Tauri `invoke`/`streamOperation` | — |

## 4. Token bridge (`--tv-*` → kawai)

omp already solved "host-adaptive tool cards" with static oklch fallbacks. Kawai
inherits the same trick with its own vars, so cards follow the active palette
(`lib/themes.ts`) + dark mode with zero component code:

```css
.tv-card {
  --tv-fg: var(--foreground);
  --tv-muted: var(--muted-foreground);
  --tv-faint: color-mix(in oklab, var(--muted-foreground) 70%, transparent);
  --tv-accent: var(--primary);
  --tv-ok: var(--success);
  --tv-err: var(--destructive);
  --tv-warn: var(--warning);
  --tv-border: var(--border);
  --tv-inset: var(--muted);
  --tv-raised: var(--card);
  --tv-ring: var(--ring);
  --tv-mono: var(--font-mono);
}
```

Same one-line mapping for `tr-*` in `transcript.css` (`--fg`→`--foreground`,
`--fg-muted`→`--muted-foreground`, `--bg-raised`→`--card`, `--bg-inset`→`--muted`,
`--accent-muted`→`color-mix(primary 12%)`, `--radius-sm`→`calc(var(--radius) - 6px)`,
`--shadow-card`→`var(--shadow-sm)`, `--ease-out`→`cubic-bezier(0.16,1,0.3,1)`).

CSS strategy decision: port the two stylesheets as **plain CSS with this bridge**
(imported once from `frontend/src/index.css`), not a Tailwind rewrite. Reasons: the
classes are dense devtool styling (hairlines, hovers, animations) that Tailwind
re-encodes poorly; a rewrite drifts from upstream so a future re-sync of the borrow
can't diff; and omp's own bridge pattern means kawai keeps exactly one
integration seam (the var block above).

## 5. Tool-name mapping (chrome level only)

omp names that kawai's registries dispatch under different keys. The card chrome is
name-agnostic (it renders whatever `Summary`/registry body returns); this table is
for parity checks when porting summary lines:

| omp | kawai tool(s) | Existing kawai body |
|---|---|---|
| `bash` | `code_run` terminal lane | `tool-renderers/terminal.tsx` |
| `read` | `code_read` | `tool-views/code-views.tsx` |
| `edit` / `apply_patch` | `code_edit` | `code-views.tsx` (diff files[]) |
| `write` | `code_write` | `code-views.tsx` |
| `grep` / `search` | `code_grep` | `code-views.tsx` |
| `glob` / `find` | `code_glob` | `code-views.tsx` |
| `ast_grep` | `code_ast_grep` | `code-views.tsx` |
| `task` / `todo` | supervisor plan steps | ProgressRail step cards |
| `web_search` | search/report tools | `tool-renderers/search.tsx` |
| `ask` | confirmation gate | `awaitingConfirmation` card in ProgressRail |
| `generate_image` | `media_*` generator lanes | `tool-renderers/media-*.tsx` |
| `eval` / `python` | (no kawai equivalent) | — |

Summary-line borrow (the `Summary` half of a few omp renderers is worth copying into
kawai's existing views even where bodies differ): `edit` (path + hunk counts),
`bash` (command + exit code), `read` (path + range), `grep` (pattern + match count).

## 6. Runtime assumptions to drop / replace

| omp assumption | Kawai replacement |
|---|---|
| `@oh-my-pi/pi-wire` types (`SessionEntry`, `AssistantMessage`, `ToolResultMessage`, `INTENT_FIELD`, `toolIntentLabel`) | kawai unions: `CodeRunEvent` (`features/coding/code-run-state.ts`), `SupervisorEvent`/`SupervisorStep` (`@/generated/events`, `features/chat/hooks/supervisor-types.ts`). Intent label → `argsSummary` |
| `@oh-my-pi/pi-utils/marked` + `marked-list` + `math-delimiters`, katex MathML | vendored `lib/streamdown` (already streams markdown + math; esm.sh externalization GUARD respected) |
| `getHljs` (highlight.js) | existing `CodeBlock` (shiki) |
| `lucide-react` (`ChevronRight`, `X`, `SendHorizontal`, …) | `<Icon name="chevron-right">` etc. (lucide-static names) |
| `spill-url` (bash raw-output spill files) | none — kawai caps tool output at 16k chars backend-side; the `tv-partial` 2048-char tail cap covers the UI side |
| `GuestClient` relay socket + AES room keys + `ConnectionPhase` | `streamOperation` (Tauri `Channel` + `cancel_stream`) — no network phase concept |
| coding-agent compaction labels (`portable-symbols`, `transcript-label`) | none — kawai sessions don't surface compaction; divider rows stay unused until they do |
| `AgentDrawer` transcript polling (1.2 s JSONL cursor, idle-stop) | **Deferred**: needs a per-subagent transcript stream kawai's supervisor doesn't emit yet |

## 7. Phased implementation

All phases: **zero registry changes** (`registry-coverage.test.ts` untouched), **zero
vendored-tree edits** (`ai-elements/**`, `ui/**`, `lib/streamdown/**` untouched — the
new chrome composes registries from first-party files). Backend deltas stay inside
the `code_run` seam (`src-tauri/src/logic/code_run.rs` — its `CodeModel` trait,
`CodeRunEvent` enum, and `CodeRunTurn` record): the op is Tauri-only (no web route),
both the command wrapper and the event stream keep their shapes, so the frontend
union additions stay the single integration point.

### Phase 0 — event plumbing (makes the borrowed UI "jalan")

Most of the feed already flows — `plan-reducer.ts` folds `toolProgress` and
`planningActivity`, the rail renders the replan versions. The one real gap is the
Coding page's union, which discards half of what its backend streams. No backend
change in this phase:

- `features/coding/code-run-state.ts` — add `textDelta` (streaming prose row) and
  `compacted` (divider row) to `CodeRunEvent`; fold both in `codeRunReducer`
  (`textDelta` accumulates the current round's prose, reset on `toolCall`/`round`;
  `answer` stays authoritative and replaces it); update `code-run-state.test.ts`.
- Wire the existing replay: on mount, fetch `code_get_latest_run` and seed rows from
  `CodeRunSnapshot.turns[]` (goal → user row, tools → cards, answer → assistant row)
  so reopening the page restores a windowable transcript instead of starting empty.
- Supervisor surface: keep the folds, change the *presentation* (Phase 2/3 restyles
  `plannerActivity` into a ThinkingBlock row and `toolProgress` lines into the
  running card's `tv-partial` tail).

### Phase 1 — tool-card chrome + primitives (the `toolcards` slice)

New first-party dir `frontend/src/components/tool-card/`:

- `tool-card.tsx` — `ToolCard` shell: `ToolCardProps { name, args?, summary?, running?, ok?, error?, partial?, defaultOpen?, children? }`.
  Port of `tv-card/tv-head/tv-body` behavior: status dot/spin, name, summary slot,
  chevron, collapse state, `tv-partial` tail cap (2048, ANSI-strip + tab-widen),
  error tint via `color-mix`. `Summary` inference for kawai cards: derive a one-line
  summary from the tool name + `args` string/`argsSummary` where no registry view
  provides one (omp's per-tool `Summary` lines from §5 for the code tier).
- `primitives.tsx` — `Badge`/`Badges`, `PathText`, `KvGrid`/`Kv`, `Output`, `Note`,
  `Row`, `DiffBlock` (the parts kawai views currently re-implement ad hoc; existing
  views adopt them opportunistically, not in this phase).
- `tool-card.css` — `tv-*` + §4 bridge.
- `tool-card.test.tsx` — states (pending/run/ok/err), tail cap, collapse, summary slot.

Adopt in `features/coding/coding-page.tsx` (replace its inline `ToolCard`). The
ProgressRail's step rows are a text timeline (hit-44 rows, phase buckets, no card
body — reports open on the canvas), so there is no card surface to adopt there;
its `tv-*` value lands with Phase 2/3 (tail-follow, `toolProgress` → `tv-partial`,
`plannerActivity` → ThinkingBlock), when the rail folds into the transcript
mechanics.

### Phase 2 — transcript mechanics (the `transcript` slice)

New `frontend/src/components/transcript/`:

- `tail-follow.ts` — `followTranscriptTail` / `updateTranscriptTailLock` verbatim
  (40px threshold), pure geometry.
- `window.ts` — `WINDOW=100` / `pinnedStart` / `EARLIER_TRIGGER_PX=200` as pure
  functions (`computeWindow`, `earlierStart`, `tailStartOf`).
- `use-transcript-scroll.ts` — one hook owning lock + pin + "show earlier"
  prepend with scroll-anchor restore + `jumpToTail` (deps are content-change
  triggers, biome-suppressed).
- `transcript.tsx` — `TranscriptList`: scroller, row wrappers (kinds
  user/assistant/tool/custom/marker), "show earlier" button, empty + shimmer
  states; `role="log"`.
- `transcript.css` — `tr-*` with the shadcn token mapping; the `tr-md` markdown
  block is NOT ported (kawai's markdown belongs to vendored streamdown).
- `thinking-block.tsx` — moved to Phase 3: nothing consumes it until the
  code_run thinking event (B1) and the rail's `plannerActivity` restyle land;
  shipped now it would be dead code.

Adopted in `features/coding/coding-page.tsx`: the page folds persisted turns +
the live run into ordered rows (`persistedTools` memo keeps tool-entry identity
stable so the memo'd card only re-renders the changed row), the busy footer and
outcome lines became marker/chip rows, and submit calls `scroll.jumpToTail()`.
The ProgressRail keeps its own chrome: its step rows are a compact sidebar
timeline (hit-44 rows, phase buckets, reports opening on the canvas) — runs
there rarely exceed the window and the pane does not scroll independently, so
windowing/tail-follow would add state without observable behavior. Revisit only
if a long-run rail ever becomes a real surface.

Acceptance: auto-follow while within 40px of the bottom; scroll-up unlocks and pins
mounted rows; "Show earlier" prepends without viewport jump (anchor restore); live
appends never unmount rows above the reader.

### Phase 3 — thinking (backend B1 shipped)

- Stop chips, marker rows, running-tool pairing — landed with Phase 2 (outcome
  lines became `tr-chip` marker rows; the shimmer row carries round/tier).
- **B1 — code_run thinking (shipped):** `reason_in_impl` /
  `reason_in_recovered_stream` (`crates/foundation/remote-llm/src/reason.rs`)
  gained an `on_thinking` callback fed from the pool's `Reasoning` events — a
  rolling trailing slice capped at ~2,000 chars (char-boundary safe), emitted
  at most every 800 ms, reset on provider failover, flushed once when content
  starts or at Done. `CodeModel::complete` carries the callback;
  `RemoteCodeModel` passes it through; the loop mirrors the tail into an
  `Arc<Mutex<String>>` and forwards it as `CodeRunEvent::Thinking { text }`
  (REPLACE semantics), persisting the last tail on `CodeRunTurn.thinking`
  (`#[serde(default)]` — older persisted turns read `None`). The on-device
  branch is deliberately not wired yet: the local stream's Thinking semantics
  (buffered vs delta) are unconfirmed and wiring blind risks a duplicated
  block. The on-device thinking seam can be added once confirmed.
  Frontend: `thinking` in the wire union + `CodeRunState.thinking` (replace,
  cleared on `round`, survives `toolCall`/`textDelta`/`answer`),
  `components/transcript/thinking-block.tsx` (omp `ThinkingBlock` re-based on
  `<Icon>`, `tr-think`/`tr-chev` styles), rows above the tools/answer they
  produced — live and persisted. The Workbench's `planning.activity` stays a
  compact progress line (it mixes plan-writing progress like
  "writing plan · N chars" with reasoning, and the rail/deliverable surfaces
  render it by design) — not a ThinkingBlock.
- **B2 (optional) — code_run progress tails:** still deferred — the code
  tools are sync fns; feeding the running card's `tv-partial` tail from real
  output needs a dispatch thread with a shared tail buffer emitting
  `toolProgress`-shaped lines every ~250 ms. omp's partial tail is polish,
  not a requirement; revisit if terminal-state cards feel insufficient.

### Phase 4 — journal drawer (shipped)

- **Step/run drill-down drawer (omp `agents/` visual model) — shipped:**
  `components/transcript/drawer.tsx` + `drawer.css` is the generic shell
  (`TranscriptDrawer`: Radix Dialog via `ui/dialog` primitives — Escape,
  backdrop, focus, one dialog convention — styled as omp's glass slide-in
  `ag-drawer`, header + status chip + stats strip + footer slot);
  `features/workbench/components/run-drawer.tsx` points it at a WORKBENCH run
  (`RunDrawer`): goal row, per-step tool rows (bodies from
  `supervisor_step_results` via `workbench.loadFullOutput(stepId, planKey)`,
  loaded on demand and cached per run — the persisted ≤2,000-char embed
  renders without a fetch), plan-level failure marker, deliverable hand-off
  row. Affordances live OUTSIDE the collapsed card (a body-less row must
  offer "load full report" without a click first). Entry: the run history
  rail's "journal" action per past run; "see on canvas" / "open the
  deliverable" close the drawer and hand off to `userPick` — the canvas stays
  the deep-dive surface, the drawer the browse surface. v1 is read-only (omp's
  `readOnly` drawer); chat/kill/revive controls have no kawai equivalent.
  Live per-subagent transcript streaming (omp's 1.2 s polling loop) remains
  parked until the supervisor runs true concurrent subagent sessions.
- **Streaming-markdown freeze-prefix: skipped, deliberately.** No measured
  re-parse cost exists — `streamdown` streams fine on current surfaces, and
  porting omp's `StreamingMarkdown` optimizer without a measured baseline is
  complexity without evidence. Revisit only if a long-stream profile shows
  the re-parse cost.

## 8. Verification

Per phase, from repo root: `bun run typecheck`, `bun run lint`, `bun run test`,
`bun run build` (all cached/safe per AGENTS.md). Backend deltas (Phase 3 B1): the
`code_run.rs` unit tests are the targeted gate — `cargo test --lib code_run` from
`src-tauri/` (one targeted test module, cached; the trait change also gets
`cargo check` + `cargo check --features web`). Visual: `bun run dev` and drive the
Coding page with a real `code_run` (user-approved dev run) — check follow/pin/prepend
behavior against §7 acceptance, both palettes (`mono`, `vekis`) and both modes.

## 9. Open decisions

1. **CSS strategy** — plain CSS + bridge (recommended, §4) vs Tailwind rewrite.
2. **Phase-2 first surface** — Coding page (recommended: smallest, biggest gap) vs
   ProgressRail.

Checkout upstream oh-my-pi di-clone oleh `omp-resync.sh`/`omp-drift.sh` ke cache
`~/.cache/kawai/oh-my-pi`; `.gitignore` memuat `/oh-my-pi/` sehingga clone
manual di root repo tetap tak ter-track.
