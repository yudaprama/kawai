# PLAN-coding-mvp-fixes.md — Opsi C: Minimum Viable UX Fixes

**Target**: 1 minggu, fokus ke **interaction yang paling broken**, bukan port wholesale omp shell.

**Status quo**: Backend vibe coding SUDAH JALAN (engine vendor, logic, ops, DB), tapi frontend UI masih **frankenstein** antara omp shell CSS verbatim dan kawai design system.

**Prinsip**: 
- ✅ Backend tetap unchanged (sudah production-ready)
- ✅ Translate omp UX patterns ke kawai design language (shadcn + Tailwind)
- ❌ JANGAN port semua omp-shell.css components
- ✅ Fix **user-facing confusion** dulu

---

## Prioritas 1: Tool Cards Rendering — CLARITY ✅ (sudah proper)

**Current state**: 
- ✅ `code-tool-stub.ts` sudah comprehensive (semua 9 tools)
- ✅ `code-views.tsx` sudah ada (CodeReadView, grep, edit, dll)
- ✅ Registered di 2 tempat (workbench tool-views + chat inspector)

**Verdict**: **Ini sudah proper**. Card rendering BUKAN masalah.

**Skip prioritas ini** — tool cards sudah usable.

---

## Prioritas 2: Changed-File Rail — VISIBILITY ⚠️ (needs clarity)

**Problem**: User tidak tahu file apa saja yang berubah setelah agent run.

**Current state** (dari `coding-page.tsx`):
```tsx
// Rail exists di bawah setiap turn:
{turn.changedFiles.length > 0 && (
  <div>
    {turn.changedFiles.map(f => (
      <button onClick={() => undoFile(f, turn.id)}>
        {f.path} {f.created ? "(created)" : ""}
      </button>
    ))}
  </div>
)}
```

**Issues**:
1. ❌ Rail styling terlalu subtle — sulit dibedakan dari transcript
2. ❌ Undo button tidak jelas destructive action
3. ❌ Tidak ada visual diff preview (user harus buka file manual)
4. ❌ Tidak ada grouped/collapsed state (20 files = 20 rows = scroll hell)

**Fix Plan**:
1. ✅ Bikin rail jadi **distinct section** dengan border + background contrast
2. ✅ Per-file row: icon (created/modified) + path + size/stats + Undo (useArmedConfirm pattern)
3. ✅ Collapsible: cap default 5 files, "Show N more" expander
4. ✅ Hover/click preview modal: file diff/content via `office_read_file`

**Components needed**:
- `ChangedFileRail.tsx` — section wrapper
- `ChangedFileRow.tsx` — one file (icon, path, stats, Undo button)
- Use existing: `ConfirmIconButton` from `@/components/shared/confirm-action`
- Use existing: `Dialog` + `ScrollArea` for diff preview

**Time**: 1-2 hari

---

## Prioritas 3: Vibe Worker HUD — LESS CONFUSING ⚠️ (needs simplification)

**Problem**: User tidak paham apa itu "vibe mode", worker roster, settled vs running.

**Current state** (dari `coding-page.tsx`):
```tsx
// Sudah ada VibeWorkerHud + VibeWorkerLiveCard
const [roster, setRoster] = useState<VibeWorkerInfo[]>([]);
const [rosterOpen, setRosterOpen] = useState(true); // always pinned
```

**Issues**:
1. ❌ `/vibe` command tidak onboarded — user tidak tahu cara trigger
2. ❌ Worker roster jargon (`fast`/`good`, `done`/`failed`/`running`) — tech-speak
3. ❌ HUD pinned by default — takes space even when not in vibe mode
4. ❌ Live progress cards fold into transcript tapi tidak ada clear separation

**Fix Plan**:
1. ✅ Onboarding banner (dismissible, localStorage persist) saat first open Coding page:
   - "Vibe mode: ketik `/vibe <task>` untuk delegasi ke worker"
   - Link ke docs/guide (future)
2. ✅ Simplify worker labels: 
   - `fast` → "Quick" / `good` → "Deep"
   - `done` → ✅ / `failed` → ❌ / `running` → ⏳
3. ✅ Auto-collapse HUD saat idle (no active workers)
4. ✅ Clear visual separation: vibe progress cards get distinct badge "Worker: Quick"

**Components needed**:
- `VibeOnboarding.tsx` — banner + dismiss (use sonner toast pattern)
- Modify `VibeWorkerHud` — auto-collapse logic
- Modify `VibeWorkerLiveCard` — simpler status icons

**Time**: 1 hari

---

## Prioritas 4: Git Checkpoints UI — USABILITY ⚠️ (needs affordance)

**Problem**: User tidak tahu checkpoints ada, cara restore unclear.

**Current state** (dari `coding-page.tsx`):
```tsx
const [checkpoints, setCheckpoints] = useState<CodeCheckpoint[]>([]);
// Strip renders di header area
// Restore needs arming (setArmedRestore)
```

**Issues**:
1. ❌ Checkpoint strip terlalu kecil/buried — user tidak notice
2. ❌ Restore action needs TWO clicks (arm → fire) tapi tidak ada clear visual feedback
3. ❌ Tidak ada explanation apa itu checkpoint vs Undo file
4. ❌ Checkpoint label (goal text) terlalu verbose

**Fix Plan**:
1. ✅ Move checkpoint strip ke **sidebar drawer** (desktop) / bottom sheet (mobile)
   - Trigger: "History" button di header
   - Shows: timeline view, newest first
2. ✅ Restore flow:
   - Click checkpoint row → preview modal (shows diff via `code_git_diff`)
   - Modal footer: Cancel + "Restore" (armed confirm pattern)
3. ✅ Tooltip/help text:
   - "Git checkpoints save workspace state after each turn"
   - "Undo = revert one file, Restore = rollback whole workspace"
4. ✅ Shorten labels: 
   - Truncate goal to 60 chars
   - Show relative time ("2 min ago", not full timestamp)

**Components needed**:
- `CheckpointDrawer.tsx` — sheet with timeline
- `CheckpointRow.tsx` — one checkpoint (time, label, diff preview button)
- `CheckpointDiffPreview.tsx` — modal showing `code_git_diff` output
- Use existing: `Sheet` from shadcn, `ConfirmButton` pattern

**Time**: 2 hari

---

## Non-Prioritas (SKIP for MVP)

Ini **tidak di-fix** dalam 1 minggu:

1. ❌ Port semua omp-shell components (rail, theme toggle, avatars, badges, banners, toasts)
2. ❌ Translate SEMUA omp CSS ke kawai design tokens
3. ❌ Session history UI (sudah ada di WorkbenchPage, cukup reuse)
4. ❌ Slash commands help (future nice-to-have)
5. ❌ Code subagent UI (feature belum mature)

---

## Deliverable Checklist (1 minggu)

**Hari 1-2**: Changed-File Rail ✅ **DONE**
- [x] Enhanced `ChangedFilesRail` component (border, bg, header with file count)
- [x] Per-file row with icon (created/modified), path, hover preview button, Undo
- [x] Collapsible list (cap 5, expand button with count)
- [x] Preview modal (Dialog + ScrollArea + `office_read_file`, diff syntax highlighting)
- [x] Loading/error states for preview
- [x] Translation keys (en + id): created, modified, preview, deleteFile, restoreFile, showMore, showLess
- [x] TypeScript clean, using existing shadcn components

**Hari 3**: Vibe Worker HUD ✅ **DONE**
- [x] `VibeOnboarding.tsx` — dismissible banner (localStorage per workspace)
- [x] Simplify labels: `fast` → "Quick", `good` → "Deep"
- [x] State icons: running=⏳ (spinner), done=✅, failed=❌
- [x] Auto-collapse HUD when no running workers
- [x] Worker rows with hover effect
- [x] Translation keys (en + id): vibeOnboardingTitle, vibeOnboardingDesc, vibeOnboardingExample
- [x] TypeScript clean

**Hari 4-5**: Git Checkpoints UI ✅ **DONE**
- [x] `CheckpointDrawer.tsx` — dialog with timeline (newest first, relative time)
- [x] `CheckpointDiffPreview.tsx` — modal with git diff + syntax highlighting
- [x] Armed restore flow (3s lapse window, internal to drawer)
- [x] Header "Checkpoints" button (git-branch icon, disabled when empty)
- [x] date-fns for relative time formatting (locale support)
- [x] Translation keys (en + id): checkpointsDesc, noCheckpoints, previewDiff, diffVsCheckpoint
- [x] Removed old CheckpointsStrip component
- [x] TypeScript clean

**Hari 6**: Integration + Polish
- [ ] Wire ke `coding-page.tsx` (replace inline rail/strip with new components)
- [ ] Mobile responsive (drawer → sheet, rail → stack)
- [ ] Error states (failed undo, failed restore, no checkpoints)
- [ ] Loading states (undoing spinner, restoring spinner)

**Hari 7**: Verification
- [ ] Manual test: full flow (pick workspace → submit → rail Undo → checkpoint restore)
- [ ] Edge cases: no workspace, empty rail, git not installed
- [ ] Desktop + Android (safe-area, IME, back button)
- [ ] Biome lint + typecheck clean
- [ ] Update AGENTS.md frontend section (new components)

---

## Success Criteria

**Before** (broken UX):
- ❌ User confused what files changed
- ❌ Undo action scary (no confirm)
- ❌ Vibe mode jargon tidak onboarded
- ❌ Checkpoints hidden/unused

**After** (MVP usable):
- ✅ Changed files clearly visible (rail section)
- ✅ Undo armed → safe destructive action
- ✅ Vibe mode explained (banner + simple labels)
- ✅ Checkpoints discoverable (drawer + preview)
- ✅ Cohesive with kawai design (shadcn + Tailwind, NOT omp CSS verbatim)

---

## Implementation Notes

**Design tokens to use** (from kawai, NOT omp):
- `border`, `border-muted`, `bg-card`, `bg-muted` — for rails/sections
- `text-muted-foreground`, `text-foreground` — for subtle/emphasis
- `success`, `destructive`, `warning` — for status colors
- `ScrollArea`, `Dialog`, `Sheet`, `Button` — shadcn primitives

**Patterns to follow**:
- Armed confirm: `useArmedConfirm` + `ConfirmIconButton` (see `credentials/`)
- File preview: `useFilePreview` from `@/lib/preview-file` (see `file-preview.tsx`)
- Relative time: `formatDistanceToNow` from `date-fns` (or write own)
- Collapsible list: `useState` + "Show N more" button (see `analytics/`)

**Anti-patterns to AVOID**:
- ❌ Inline `<style>` tags
- ❌ Direct CSS variable writes (`--sh-*`)
- ❌ Copy-paste omp-shell classes verbatim
- ❌ Tech jargon in user-facing strings (`worker`, `director`, `provenance`)

---

## Q&A

**Q: Kenapa tidak port semua omp shell sekalian?**
A: Karena itu 2-3 minggu effort, dan hasilnya **jadi alien** di dalam kawai app. MVP fokus ke **user confusion**, bukan **design purity**.

**Q: Kapan omp shell full port dikerjain?**
A: Setelah MVP terbukti usable DAN ada user demand. Sekarang backend SUDAH JALAN, bottleneck adalah **UX clarity**, bukan missing features.

**Q: Apa yang terjadi kalau MVP ini masih buruk rupa?**
A: Then fallback to **feature flag OFF** — hide Coding mode, ship vibe coding via Workbench + plan-then-execute aja (backend tools already registered to `builtin.coder`). At least backend investment tidak mubazir.

---

## Next Steps (Setelah MVP)

Kalau 1-minggu MVP ini **user-tested** dan **feedback positive**:

1. **Phase 2** (2-3 minggu): Full omp shell port OR full kawai translation (pick one, commit)
2. **Phase 3** (1 minggu): Slash commands help + keyboard shortcuts guide
3. **Phase 4** (1 minggu): Code subagent UI (isolated workspace diff preview)
4. **Phase 5** (ongoing): Vibe mode tuning (worker spawning UX, context budget visualization)

Tapi itu SEMUA tergantung **apakah MVP ini feasible dipakai user**. Kalau masih unusable, mending **sunset feature** dan focus effort ke lane lain.
