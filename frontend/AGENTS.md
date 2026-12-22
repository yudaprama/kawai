# AGENTS.md — kawai frontend

This is a React 19 SPA for the kawai AI agents app. It lives at `frontend/` inside the broader `kawai/` monorepo. Read this before editing any frontend code.

## Essential context

- **This is a subdirectory of the `kawai/` monorepo.** All config files live at the repo root: `package.json` (bun), `vite.config.ts` (root=`frontend/`, outDir=`dist/`), `tsconfig.app.json` (frontend source), `components.json` (shadcn). There is no `package.json` inside `frontend/`.
- **Vite root is `frontend/`** — the dev server runs from `kawai/` via `bun run dev` (which calls `vite` with root=`frontend/`). Port 1420, strict port.
- **`@` alias → `frontend/src/`** — configured in both `vite.config.ts` and `tsconfig.app.json`. All imports use `@/` (e.g. `@/lib/api`, `@/components/ui/button`).
- **No AI SDK runtime.** `lib/ai-types.ts` is a local type shim — field names are AI-SDK-v5-compatible so the vendored ai-elements components render unmodified, but there is no `ai`/`@ai-sdk/*` npm package.

## Commands

```sh
# From kawai/ (the repo root, NOT frontend/):
bun install           # install all deps (must be done before tauri dev/build)
bun run dev           # vite dev server on :1420
bun run build         # tsc -b && vite build → dist/
bun run typecheck     # tsc -b --force (no build output)
bun run lint          # biome check frontend/src (vendored dirs excluded)
bun run lint:fix      # biome check --write (safe fixes + formatting)
bun run format        # biome format --write frontend/src
bun run test          # vitest run — unit tests for pure helpers
```

Lint/format is Biome (`biome.jsonc` at the repo root). The vendored trees
(`lib/streamdown/**`, `components/ai-elements/**`, `components/ui/**`) and CSS
are excluded from both linter and formatter so re-syncs from `web/` stay
diff-clean. CI runs `lint` + `test` + `build` in the `web` job.

A pre-commit hook auto-fixes staged frontend files (`biome check --write` via
lint-staged; unfixable lint errors block the commit). Enable per clone:
`git config core.hooksPath scripts/githooks`.

## What's vendored (do NOT edit these unless syncing from upstream)

From the `web/` SPA (updates require the same trims to be reapplied):

- `src/components/ai-elements/` — chat UI components (conversation, message, tool, prompt-input, etc.)
- `src/components/ui/` — shadcn primitives (button, dialog, input, etc.)
- `src/lib/streamdown/` — markdown/streaming renderer (remark, rehype, mermaid, code highlighting)

**Trims applied when vendoring**: replace `ai` imports → `@/lib/ai-types`, strip `react-i18next`, slim `@/platform` to the local adapter (`src/platform/`), remove Lexical, `@xyflow`, `tokenlens`, and render markdown through the `LazyStreamdown` seam (`@/components/shared/lazy-streamdown`) — never import `@/lib/streamdown` or its plugins statically from eager code (see the esm.sh gotcha below).

Local deltas inside vendored files (mobile touch/viewport rules in `ui/button`, `ui/dialog`, `ui/sonner`, `ui/select`, `ui/dropdown-menu`, `ui/tabs`, `ai-elements/web-preview`, `ai-elements/attachments`, …) are marked `// kawai:` — re-apply any `kawai:`-marked block after syncing from upstream.

From `TencentDB-Agent-Memory/MemoryPanel/web/` (MIT; the Tea-style asset-management UI):

- `src/features/assets/components/asset/` — `AssetSplitLayout` (drag-resizable split, width persisted to localStorage), `AssetListPanel` (+ 4-line item subcomponents: Name/Id/Desc/Badges/Meta/Time), `AssetPageHeader`. CSS is namespaced (`_alp-*`, `_asset-split-*`) and themed through the `--tea-*` tokens in `index.css`.

**Trims applied when vendoring**: strip `react-i18next` (literal aria-labels), swap `tea-component` `Card` → `@/components/ui/card`, drop multi-tenant pieces (UserBadge, scope toggles), adapt the split height to the app shell (`calc(100dvh - 150px)` instead of the full-page console layout).

## Architecture

### Directory layout

```
frontend/
├── index.html              # entry point; inline script prevents theme flash (localStorage "kawai-theme")
├── src/
│   ├── main.tsx            # React root + TooltipProvider + Toaster (sonner)
│   ├── app/
│   │   └── App.tsx         # main app: the app header (asset nav) + the Workbench (only surface) + asset workspace pages
│   ├── index.css           # Tailwind v4 + tweakcn shadcn theme (semantic literals :root/.dark); --tea-* names alias the theme for the vendored asset components
│   │
│   ├── features/           # feature-organized domain code
│   │   ├── auth/            # authentication: auth-gate.tsx, use-auth.tsx (AuthProvider + useAuth), lib/auth-error.ts, context-gathering-step.tsx, onboarding-provider.tsx
│   │   ├── agents/          # profile-controls.tsx (Saldo chip + theme + profile dropdown carrying the asset destinations), context-panel.tsx, registry.tsx (ContextOnboarding type)
│   │   ├── wallet/          # Monad wallet asset page (README.md inside = end-to-end reference: adapters, ops, network/security model)
│   │   ├── topup/           # Top Up asset page: balance card + ledger Riwayat (`topup_history`) (+ open-topup.ts nav bridge for the submit gate, use-token-balance.ts shared balance store/hook, token-balance-chip.tsx header chip). Top-up CHANNEL branches on `topup_iap_available` (compile-time `iap` feature): the Play build (`release-android-play`) renders iap-panel.tsx (Google Play Billing: catalog from the worker, plugin `purchase` → worker verify+credit → `consumePurchase`, pending-poll + restore recovery; QRIS + voucher hidden there per Play policy), every other build renders the QRIS lane (static QRIS → D1 app token, claim/poll/recover) + voucher
│   │   ├── generator/       # Media generation lanes, one per mode (image/audio/3D in this dir, video-generator.tsx too): Civitai image + video + music + 3D gen (direct ops — no supervisor) styled after the civitai generation panel — narrow form column (EcoPicker, model tile select, prompt, aspect-ratio chips, advanced, Generate+cost footer) beside a results grid over office-store files (image tiles read `office_read_thumbnail`, video tiles render their stored poster — the clip is read only when clicked); the shared GenerateFooter quotes cost, shows the token balance and blocks on a settled shortfall, with whatif warnings; result cards carry reuse-settings / copy-token / download / remove; Buzz estimate for images mirrors the backend formula (docs pricing formula + upscale passes); generator-page owns `ImageGenerator` and switches lanes from the app-level `mode` prop; generator-shell holds the shared lane chrome (EcoPicker, chips/toggles/steppers, JobCard); the mode bar above names the lane
│   │   ├── workbench/       # THE primary surface: goal → plan → deliverable
│   │   │   ├── components/  # workbench-page (landing hero composer + 3-pane run view), deliverable-viewer (body + translate/copy/export/**Listen** toolbar), recent-runs (cross-session recents strip), computer-quick-actions (desktop-gated Computer recipe chips → composer draft) + computer-readiness (desktop accessibility setup notice) + tool-views/ (per-tool step-report renderers; registry maps tool name → human view, shape map in TOOL-MAP.md §11)
│   │   │   ├── hooks/       # use-workbench (run list, phases/agents view models, follow-up-composer state) wrapping use-supervisor-plan; use-speech ("Listen", desktop + Android: synthesize + `<audio>` over a Blob URL; iOS/web hidden via the `tts_available` probe)
│   │   │   └── lib/         # run-sources / citations reading, speech-text (markdown → prose for TTS)
│   │   ├── chat/            # supervisor execution engine + chat library code (no chat surface — the Workbench replaced it)
│   │   │   ├── components/  # chat-composer (used by the Workbench), session-history-dialog + session-row
│   │   │   ├── hooks/       # use-chat-model, use-chat-sessions, use-supervisor-chat, use-supervisor-plan
│   │   │   ├── lib/         # chat-helpers (+test)
│   │   │   └── index.ts    # public barrel export
│   │   ├── knowledge/       # knowledge/RAG panel
│   │   │   ├── components/  # knowledge-dialogs, knowledge-file-row, knowledge-file-summary, knowledge-library
│   │   │   ├── hooks/       # use-knowledge-actions, use-knowledge-files
│   │   │   └── lib/         # knowledge.ts (+test)
│   │   ├── memory/          # memory page: components/memory-page.tsx (+ .smoke.test), hooks/use-memories, use-memory-tiers, lib/labels (localized kind/namespace/source/origin/facet-state, raw-value fallback)
│   │   ├── skills/          # skills page: components/skills-page.tsx, hooks/use-skills
│   │   ├── analytics/       # analytics: components/sql-profiles-section.tsx, lib/analytics.ts (+test)
│   │   ├── codegraph/       # code asset page: components/code-page.tsx
│   │   ├── credentials/     # credentials asset page: registry-driven (types.ts provider contract, providers/* one entry per credential, credential-card + credentials-page generic); a new credential is one registry entry
│   │   ├── tools/           # tool-workbench.tsx, tool-description.ts, tool-icon.ts
│   │   └── assets/          # shared asset-management UI primitives
│   │       ├── components/asset/  # vendored Tea-style: asset-split-layout, asset-list-panel, asset-page-header
│   │       ├── components/asset-nav.tsx  # ASSET_NAV + AssetViewId — the header's Assets section metadata
│   │       ├── components/asset-nav-list.tsx  # shared nav renderer (mobile drawer)
│   │       ├── components/asset-shell.tsx  # shared shell: full-height scroll body (no page header — the mode bar above names the page)
│   │       └── pages/wiki-page.tsx  # knowledge base as wiki sources
│   │
│   ├── components/
│   │   ├── ui/             # shadcn primitives (vendored from web/)
│   │   ├── ai-elements/    # vendored chat components (from web/ SPA, trimmed)
│   │   ├── tool-renderers/   # per-domain tool result cards
│   │   ├── shared/          # cross-feature reusable product UI: file-preview, file-icon, rename-input, confirm-action (useArmedConfirm + ConfirmButton/ConfirmIconButton — the app's two-step destructive arm)
│   │   └── error-boundary.tsx # top-level render crash fallback (mirrors to frontend_log)
│   ├── hooks/              # truly global hooks (use-theme, use-app-shortcuts, use-session-filter, etc.)
│   ├── lib/                # infrastructure: api.ts, stream.ts, utils.ts, logger.ts, ai-types.ts, preview-*.ts, ...
│   │   └── streamdown/     # vendored streaming markdown renderer
│   ├── platform/           # platform adapter (types.ts, index.ts, shared-media.ts)
│   ├── generated/          # generated API types and events (never edit manually)
│   └── assets/             # static asset helpers (icon-map.json, type.ts, utils.ts)
```

### Data flow

```
User goal → WorkbenchPage (landing hero composer) → use-workbench.run()
  → use-supervisor-plan.planAndRun()
  → callWithEvents("plan_task", …) → live planningRound/planningToolSearch events + validated TaskPlan
  → review gate (workbench rail) → streamOperation("execute_supervisor_plan", {plan, sessionId, streamId})
  → Tauri Channel<SupervisorEvent> (via @tauri-apps/api/core)
  → events: "planStarted" | "stepStarted" | "confirmationRequested" | "stepCompleted" | "stepFailed" | "stepSkipped" | "planCompleted" | "planFailed"
  → use-supervisor-plan folds events into plan steps + deliverable
  → WorkbenchPage renders: progress rail (phases/agents) | deliverable viewer (markdown + report switcher) | goal composer (post-run: follow-up chips + quote indicator)
```

### Backend communication primitives

- **RPC**: `call<T>(command, args?)` — wraps `invoke()` from `@tauri-apps/api/core`. Rejects with a bare string (use `errText()` to normalize).
- **Streaming**: `streamOperation<E>(operation, args, handlers)` — creates a `Channel<E>`, calls `invoke(operation, ..., onEvent: channel)`, returns `{ cancel() }`. Terminal events: `type === "finished"` or `type === "error"`.

## Code conventions

| Concern | Convention |
|---------|------------|
| Imports | `@/` alias for all local imports (`@/lib/api`, `@/components/ui/button`, `@/hooks/use-theme`) |
| Lucide icons | Import individually: `import { MoonIcon, SunIcon } from "lucide-react"` |
| Styling | Tailwind v4 utility classes + `cn()` from `@/lib/utils` for conditional classes |
| CSS | `index.css` carries the tweakcn shadcn theme (literal light/dark semantic values); the `--tea-*` names are an alias bridge into it for the vendored asset components (`success`/`warning` stay literal status colors) — theme via token classes, never hardcode colors |
| Components | Prefer `ai-elements/` → `ui/` first; add new shadcn components via `bunx shadcn@latest add` only when nothing fits |
| Hooks | Custom hooks in `hooks/`; each hook is a single file |
| Platform | All platform capabilities go through the `Platform` interface in `platform/types.ts` — never use browser globals directly in components |
| Run state | `features/chat/hooks/use-supervisor-plan.ts` owns execution state (steps, confirmations, deliverable); `features/workbench/hooks/use-workbench.ts` wraps it with the desk view models (run list, phases, agent names, follow-up chips/quote state); `features/chat/hooks/use-supervisor-chat.ts` owns the session/history shell |
| Events | `SupervisorEvent` mirrors the Rust enum in `src-tauri/src/supervisor.rs` (scheduler events come from `kawai-router`). `LocalChatEvent` in `frontend/src/generated/events.ts` (raw `local_chat` stream) is generated from `crates/foundation/events` via `cargo run -p kawai-bindings --bin export-bindings` — never edit generated files manually. Add variant in the source then regenerate to avoid silent drops. |

## Non-obvious patterns

- **Every submission routes through the Supervisor.** The Workbench composer calls `planAndRun` (session is ensured lazily first). There is exactly one path — the legacy `agent_chat` engine loop, command, handler, and `AgentChatEvent` are fully removed, and there is no chat surface: results render only in the Workbench deliverable viewer. Before that path runs, `use-workbench.run()` enforces the Fase 0a token pre-check: ONE `topup_balance` read per submit attempt — tokens ≤ 0 blocks the run (toast "Token habis — isi ulang lewat Top Up" + opens the Top Up page via `emitOpenTopup`), and the read publishes into the shared balance store (`features/topup/use-token-balance.ts`). A fetch error (offline) falls back to the LAST persisted snapshot in `localStorage` (`kawai:token-balance`, TTL mirrors the backend's 6 h): fresh snapshot → toast "Offline — memakai saldo cache" and the run proceeds to the server gate, which applies the same snapshot + ledger grace and still rejects if the offline credit is exhausted; no snapshot → fails closed with the "Saldo tidak terbaca — coba lagi" toast. The store persists every successful read, so the offline fallback is always the last worker-verified number.
- **Tool call events strip `\`\`\`tool` fences** from the display text. The backend may emit tool call frames inside code fences; the frontend removes them from the text part and renders them as separate `ToolUIPart` cards.
- **Session management is lazy.** A session is created on the first user message via `ensureSession()`. The title is seeded from the first message (first 80 chars) and generated server-side. Deletes are deferred and batch-capable: `use-chat-sessions.deleteSessions(ids)` removes rows optimistically and fires `delete_chat_session` per id only after a 5s window (one sonner Undo toast covers the whole batch; Undo cancels the calls and reloads server truth). Archive/restore generalizes the same way — `setSessionsArchived(ids, archived)`, optimistic move + per-id server reconcile. The switcher dialog (`session-history-dialog`) owns a keyboard cursor — arrows/Home/End move a highlight over the flat row list (groups + archive), Enter opens (toggles the row in Select mode); hover moves the same cursor. Search is two-layer: an instant local title filter plus a 250ms-debounced server `list_chat_sessions` `query` over titles + message content (server error/older backend falls back to the local layer). The header's **Select** button turns rows into checkboxes behind a bulk bar (Archive/Restore enabled per selection side, Delete, Cancel). Every row (active + archived) exports its transcript through `export_deliverable` as a stored `.md` (slugified title) and opens the file preview on success. On session load the hook best-effort runs `archive_stale_sessions` (30+ idle days → archive) before the first list read.
- **Landing recents ride `list_recent_runs`.** `recent-runs.tsx` lists the newest persisted plan record per session when the session has no in-memory runs; a pick sets `workbench.sessionId` and queues `restored-<rowId>` — the use-workbench restore effect rehydrates the session's records (timestamps = the message row's write time) and the queued pick then opens that run's report. `reloadKey` refetches after a run lands or the sessions dialog closes.
- **The Computer lane's landing entries are desktop-gated.** `computer-quick-actions.tsx` (eight recipe chips that drop an EDITABLE draft into the composer via `chipDraft` — never auto-submit) and `computer-readiness.tsx` (a non-blocking `computer_status` probe that offers Request access / Open guide / re-check when the accessibility grant is missing, and stays silent until the grant is known) render on the landing hero only when `platform.target === "desktop"` — the lane's adapter crates compile for no other target, so the gate answers for the platform the UI actually runs on (jsdom/web tests see them hidden). Readiness never gates the composer and is dismissible for the session.
- **Image paste goes through knowledge, never the model context.** At submit `ChatComposerInner` awaits `onImageToKnowledge` (import + session-bound index; the session is ensured first, so first-message pastes bind correctly) and rides the returned file IDs along like @-mentions (`onSubmit(text, fileIds)`). No image parts are rendered in the user bubble; image data never enters the plan payload.
- **File @-mentions carry IDs, not content.** The composer's @ button opens a `knowledge_list` popover; picked files render as chips and their IDs ride along on the next submit (`onSubmit(text, fileIds)`). The backend binds them to the session and the supervisor tools read them from session scope. Chips clear after submit.
- **Auth is one shared store behind a context.** `use-auth.tsx` exports `AuthProvider` (mounted in `main.tsx` above `AuthGate`) and `useAuth()`; the gate and the chat shell's sign-out MUST read the same provider — separate `useState` per consumer let a sign-out leave the gate believing it was still signed in. `auth-gate.tsx` posts `auth_sign_in`/`auth_sign_up` (duplicate emails are rejected backend-side) and adopts the returned user record via `signIn(userId)` — no second `whoami` round trip, which re-verifies the bearer over the network. `refresh()` (a `whoami`) bootstraps at mount only; `logout` calls the backend `logout` and every consumer re-renders signed-out at once. There is no token in the frontend and no Supabase. Backend error strings are mapped to `auth.error.*` keys by `lib/auth-error.ts` (unrecognized text passes through).
- **Theme is applied before React mounts** via an inline script in `index.html:7-20`. The `use-theme.ts` hook writes to the same `localStorage` key (`"kawai-theme"`).
- **Asset workspace navigation is frontend-owned** (`ASSET_NAV` in `features/assets/components/asset-nav.tsx`; `assetView` state in `app/App.tsx`). Opening an asset swaps the center pane (workbench → asset page) without touching the chat state — the stream keeps folding in the background, because the `WorkbenchPage` stays MOUNTED and is only hidden (`active={false}`, which stands its window-level listeners down: Esc-to-stop, the mobile rail auto-open). Media lanes mount over the same always-present workbench for the same reason — a live run must not be cancelled by navigation. Esc returns. There is no app chrome: the account cluster (`ProfileControls` in `features/agents/profile-controls.tsx` — Saldo chip + theme + avatar dropdown listing every asset) is injected into the Workbench's own top bars via its `topBarExtra` prop; an active-asset dot marks the avatar while an asset page is open. The mobile nav drawer (`AssetNavList`, opened by the workbench hamburger under 1024px) lists the assets vertically. Wiki reuses the app's knowledge state, Memory reads `list_chat_sessions`/`list_chat_messages` directly; Skills/Code pages state plainly that their backend tier doesn't exist yet; **Top Up branches its CHANNEL on `topup_iap_available`** (compile-time `iap` feature): the Play build (`release-android-play`) renders the Google Play Billing panel and hides QRIS + voucher, every other build renders the QRIS lane + voucher. The probe is deliberately three-state — `probing` renders a neutral placeholder and a failed probe renders retry, never a QRIS fallback (that lane is exactly what Play forbids in the Play build). The header always shows the **Saldo token chip** (`features/topup/token-balance-chip.tsx`) over the shared balance store (`use-token-balance.ts`): one deduped read per trigger — first mount, the submit gate's own read (published as the pre-debit value), a re-read after `plan_task` resolves (post-debit — fired on the failure path too, since a ledger write that fails after the balance UPDATE still moved the balance), a claim turning `credited`, and window focus at most once per 30 s. Never polled. Amber state + a single session toast below `LOW_BALANCE_TOKENS` (100_000 = 10% of the smallest top-up). The store is display-only — the gates keep their own authoritative read. The page's **Riwayat** section reads the ledger through `topup_history` (no args) and re-reads it whenever a settled balance read changes: credits `+` green, usage `−` red, reason label + timestamp; a read error only surfaces while nothing is loaded (a previously loaded list stays).
- **`file-preview.tsx`** (in `components/shared/`) uses `useFilePreview` from `lib/preview-file.ts`, which calls `office_read_file` — or `office_read_thumbnail` when the caller sets `thumb: true` (grid tiles pass it; the preview overlay never does). Every uncached mount triggers a backend call. The preview switch mounts only one renderer at a time, so only one fetch happens, and the module-level bytes cache is a bounded LRU (64 entries, thumbnail and full reads keyed separately so they never collide).
- **`useKnowledgeFiles`** (in `features/knowledge/hooks/use-knowledge-files.ts`) is feature-gated — if the backend rejects `knowledge_list` (no `office` feature), it settles on an empty list with `unavailable=true`.

## Testing / verification

```sh
# From kawai/:
bun run lint           # biome check — lint + format gate (vendored dirs excluded)
bun run test           # vitest run — unit tests for pure helpers (lib/*.test.ts)
bun run build          # tsc -b + vite build — check for type errors and build failures
bun run typecheck      # tsc -b --force — type-only check, faster
```

Unit tests cover pure helpers only (`base64`, `utils`, and colocated
`*.test.ts` files inside `features/chat/lib/`, `features/analytics/lib/`,
`features/knowledge/lib/`, `features/auth/lib/`) — no DOM/component tests.
They run in the CI `web` job alongside lint and build.

## Gotchas

- **Markdown-render deps are externalized to esm.sh at build time.** `shiki`, `mermaid`, `katex`, `marked`, `unified`, `remark-parse/rehype`-family, and `rehype-*` are listed in `vite.config.ts` `rollupOptions.external` and served at runtime via the importmap in `frontend/index.html` (keeps them out of the bundle). They exist in the root `package.json` pinned to exact versions **only for typecheck and the dev server**. The importmap pins and the package.json pins MUST stay identical — see the GUARD comment in `frontend/index.html`. Note: `bun run dev` resolves these from `node_modules` while a production build loads them from esm.sh. Because the CDN is a runtime dependency, NO CDN module may sit in the entry chunk — a boot-time fetch failure would white-screen the app before React mounts. Everything markdown renders through `LazyStreamdown` (`components/shared/lazy-streamdown.tsx`); `use-streamdown.ts` and `file-preview.tsx` load their plugin/code-block modules via dynamic `import()` too. A new static import of `@/lib/streamdown` (or `plugins/*`) from eager code reintroduces the failure — check with `grep -o 'from"unified\|from"shiki' dist/assets/index-*.js` after a build (must be empty). The katex CSS is injected by `plugins/math.ts` at module load, not linked in `<head>` (a CDN head stylesheet is render-blocking).
- **Safe area: the Android build is edge-to-edge, so the WebView draws under the system bars.** `MainActivity.kt` calls `enableEdgeToEdge()` and the manifest sets `windowSoftInputMode="adjustResize"`. `frontend/index.html` therefore MUST keep `viewport-fit=cover` — without it every `env(safe-area-inset-*)` resolves to `0px`. `index.css` exposes `safe-t` / `safe-b` / `safe-x` utilities. The app shell (`app/App.tsx`) carries them once; **any `fixed` element pinned to a viewport edge** (bars, drawers, toasts) needs its own, because it escapes the shell's padding — sticky bars inside the shell do NOT (the shell's padding already insets them). Current holders: `generate-footer.tsx`, the nav drawer, the progress rail, the onboarding progress toast (bottom + right), and `components/ui/sonner.tsx` (via `offset`).
- **The IME shrinks the window (adjustResize), it does not overlay it.** The viewport meta pins `interactive-widget=resizes-content` — that resize behavior is the implicit contract behind every `h-dvh`/`min-h-dvh` layout here; Chrome-108+ browsers default to `resizes-visual` (WebView is exempt today, but the meta keeps the contract explicit if WebView converges or the UI is served from a browser). Under this pinned behavior ALL viewport units — `100vh`/`min-h-screen` included, not just `dvh` — shrink with the IME (the ICB resizes, and vh is defined against it; only `resizes-visual` keeps vh invariant). So `100vh` is NOT a way to keep a block keyboard-stable — and because `index.css` sets `html { overflow: clip }`, a fixed-height (`h-screen`) centered form that overflows the shrunk window becomes **unreachable, not merely scrolled**. Centered full-screen forms must stay scrollable: use `min-h-dvh` + `overflow-y-auto` with `my-auto` on the inner column (see `auth-gate.tsx`, `context-gathering-step.tsx`). The same applies to the landing hero in `workbench-page.tsx`.
- **Hardware back is forwarded to JS, never "exit".** `MainActivity.kt` intercepts back (its callback registers after Tauri's `AppPlugin` one, so it wins the dispatcher) and calls `window.__kawaiHandleBackPress()` via `evaluateJavascript`. The handler lives in `app/App.tsx` and arbitrates like Esc WITHOUT arming the two-step run stop: topmost overlay (synthetic Escape — Radix closes it), nav drawer, asset page / media lane, then the Workbench's own back stack via the `backRef` it publishes (mobile progress rail → run view → **fresh session** at the landing composer), else `"exit"` → Kotlin `moveTaskToBack` (recents keep state; never `finish()`). A press the Workbench refuses because a run owns the screen answers `"busy"` — App consumes it and toasts, because exiting on a back the on-screen arrow disables reads as a bug. Keep the Kotlin string and the JS symbol in sync when touching either side.
- **Status-bar icon contrast follows the APP theme, not the system.** `MainActivity.kt` registers a `JavascriptInterface` named `KawaiStatusBar` (`setLightIcons(light)`); `hooks/use-theme.ts` → `platform/status-bar.ts` pushes the resolved mode, and the pre-paint inline script in `index.html` syncs it at first paint. Without a call the bar falls back to `enableEdgeToEdge()`'s system-following default — dark icons over a dark app.
- **The viewport is re-synced on resume, because nothing else re-measures it.** The shell is sized by CSS viewport metrics (`h-dvh`, `env(safe-area-inset-*)`) and `html { overflow: clip }` leaves no scroll fallback, while `configChanges` in `AndroidManifest.xml` means the Activity is never recreated for a window change — so a background→foreground switch can leave the WebView's viewport/insets at their pre-switch values (typically captured with the IME up) and the layout stays broken until an unrelated resize fires. `MainActivity.onResume` re-dispatches the insets (`requestApplyInsets` + `requestLayout` + `invalidate`) and calls `window.__kawaiResyncViewport`, installed by `installViewportResync()` from `main.tsx` (`lib/viewport-resync.ts`; also triggered by `visibilitychange`, `pageshow`, `visualViewport.resize`). Each resync flushes style+layout, fires a `resize` event, and logs one `[viewport]` line — `innerHeight`/`documentElement.clientHeight`/`visualViewport`/safe-area insets — to `app.log` and Loki at INFO, which is the diagnostic when this breaks again. Keep the Kotlin string and the JS symbol in sync.
- **File intake and downloads take different paths on mobile.** The Tauri open dialog returns SAF/file-provider URIs on Android (`content://…`) — no extension to classify and unreadable by the Rust store — so path-based import (`pickFilePaths`) is desktop-only; mobile uses `platform.pickFiles` (an `<input type=file>`, giving real name + bytes as base64). The Android WebView also has no download handler, so `<a download>` is a silent no-op: every save goes through `platform.saveBlob`, which on mobile opens the system save sheet (`plugin-dialog` `save`) and writes the bytes with `plugin-fs` (Android SAF URLs resolve through ContentResolver and bypass the fs path scope; `fs:allow-write-file` is granted unscoped in `src-tauri/capabilities/default.json`). `triggerDownload` / `downloadDataUrl` delegate to it.
- **A full-height pane must never be the only route to an input.** The workbench composer exists twice on purpose — pinned to the sidebar at `lg`+, and directly under the deliverable below `lg` (the sidebar is an overlay drawer on phones). `composerPanel` in `workbench-page.tsx` is that shared JSX; moving or deleting one placement makes the app unusable on touch.
- **`DialogContent` is a centered dialog; overriding its geometry needs the transform.** The base class in `components/ui/dialog.tsx` carries `top-[50%] left-[50%] translate-x-[-50%] translate-y-[-50%]`. `twMerge` cancels `top`/`left` against `inset-y-0`/`left-0` but **not** the translate — a left-anchored drawer must add `translate-x-0 translate-y-0` explicitly, or it renders off-screen. Same trap for anything reusing `DialogContent` as a sheet.
- **`@types/hast` pinned to 3.0.4** via `resolutions` in the root `package.json`. Version 3.0.5 rewrites `Properties.className` to `string[]` and splits the `hast` module identity, breaking the vendored streamdown markdown renderer. Do not bump it.
- **Vite root is `frontend/`** — all paths in `vite.config.ts` are relative to the repo root, not `frontend/`. The `resolve.alias` uses `path.resolve(__dirname, "frontend/src")`.
- **`bun install` must run from the repo root** before any `tauri dev`/`tauri build`. The `node_modules` lives at the repo root, not inside `frontend/`.
- **Tauri `invoke` rejects with a bare string, not an Error.** Always use `errText()` from `@/lib/api` to normalize error messages.
- **Streaming commands must register a `stream_id`** — the frontend generates a `crypto.randomUUID()` in `streamOperation()` and passes it to the backend. The `cancel()` method invokes `cancel_stream` with that ID.
- **No `window.__TAURI__`** — the frontend uses `@tauri-apps/api/core` imports. The `withGlobalTauri` flag is a leftover from the deleted vanilla frontend.
- **Sentry is env-gated.** `main.tsx` initializes Sentry only when `VITE_SENTRY_DSN` is set at build time (`.env.local` or release CI). Without it the SDK is inert — `logger.ts` calls no-op — and the error boundary still renders its fallback locally.
- **The vendored `PromptInput` still captures pasted images** into attachment state. `ChatComposerInner.handleSubmit` intercepts them at submit: each image is awaited through the knowledge import (`imageToKnowledge` — session ensured first, imported file IDs returned) and its IDs join the @-mention IDs on the send.