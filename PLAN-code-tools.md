# PLAN-code-tools.md — vibe coding di kawai

Fase, status, dan kontrak untuk fitur vibe coding: agent yang membaca,
mencari, mengedit, dan menulis kode di satu direktori proyek yang dipilih
user, dengan preview diff di UI.

## Mesin: crate vendor dari oh-my-pi (✅ fase 1 — selesai 2026-11-29)

Copy kawai dari crate oh-my-pi di `crates/vendor/`. Pin upstream ada di satu
tempat, `scripts/omp-vendor.lock` — sebuah **commit SHA**, bukan tag: upstream
memotong ulang rilis (tag `v19.4.9` pernah di-force-move 31 menit setelah push
pertama), jadi nama tag bukan identitas yang stabil. Pin efektif:
`v19.8.14` (`b5d5c0788df0edc83b960a1765eae2158de9b53e`).

Kontrak yang dijaga dua script di `scripts/`:

- **`omp-resync.sh --check`** mereproduksi tree vendor dari
  `upstream@pin + patches/omp/**` lalu `diff -rq` terhadap yang ter-commit.
  Inilah gate reproduksibilitas: hijau berarti vendor = upstream + patch, bukan
  salinan yang membeku. Tidak butuh cargo; checkout upstream di-clone blobless
  ke `~/.cache/kawai/oh-my-pi` kalau belum ada (`KAWAI_OMP_CACHE` memindahkan
  cache, `--src` menunjuk checkout lokal, `--no-network` melarang fetch).
  `/oh-my-pi/` di root repo tetap di-ignore `.gitignore` (clone referensi
  manual, bukan bagian tree).
- **`omp-resync.sh --ref <tag|sha>`** memindahkan pin: copy `src/`, `prompts/`,
  `grammars/`, `tests/` per crate, terapkan patch, tulis ulang header
  `Cargo.toml` + lock (lock tetap menyimpan SHA hasil resolve). `--emit-patches`
  meregenerasi `patches/omp/**` dari tree vendor saat ini (dipakai setelah
  memperbaiki hunk yang ditolak), `--manifests` membandingkan key dependency
  manifest upstream vs vendor, `--cargo` menjalankan check+test setelahnya.
- **`omp-drift.sh`** (dijadwalkan mingguan oleh `.github/workflows/omp-drift.yml`,
  non-blocking) membandingkan pin dengan tag terbaru upstream, mendeteksi tag
  yang di-cut ulang, menghitung commit yang menyentuh kelima crate, lalu membuka/
  memperbarui satu issue pelacak. Bump tetap keputusan manusia.

`Cargo.toml` tiap crate **milik kawai** dan tidak pernah di-copy atau
diregenerasi: inheritance workspace di-inline, `[lints]` dibuang, sibling
menunjuk path `crates/vendor/omp-*`, kebijakan feature (`pcre2`, `wasm`)
ditetapkan di sana, dan dependency yang tidak dipakai dibuang (`omp-vcs` di
`omp-shell`, `util.ast-grep`/`util.open` di `omp-builtins`). Semua bedah
source ada di `patches/omp/<crate>/<path>.patch` (satu file per file yang
berubah, diterapkan dengan `git apply -p1` di dalam crate). Isi patch membawa
komentar `kawai vendor diff` yang menjelaskan alasan tiap perubahan:

| Crate kawai | Isi | Bedah kawai |
|---|---|---|
| `vendor/xutf` | **Shim** (bukan copy): API subset `xutf` upstream yang nightly-only (`portable_simd`) — find/lines/UnitSet/width/Ucd/`Text` boundary helpers/NFC, stable Rust | Dipasang lewat `[patch.crates-io]` di **kedua** workspace (crates/ + src-tauri/) sehingga baris `use xutf::…` crate vendor tetap identik upstream |
| `vendor/omp-vfs` | Async FS + helper path | 1 patch stable (`from_utf8_lossy` non-unix) |
| `vendor/omp-stencil-{diff,hash,encoding,filetype,xml}` | Closure crate tern `stencil-hq/tern` (Myers diff + encoding + filetype), menggantikan `omp-diff` yang dihapus upstream ≥ 19.8.15 | — (pin SHA tersendiri di lock; `--tern-ref`) |
| `vendor/omp-xfs` | Walker ignore-aware, grep engine (dialect agent), glob, watch | 6 patch; `pcre2` jadi **cargo feature** (default on); Android drop feature → pure-Rust `grep-regex` (kehilangan lookaround/backreference) |
| `vendor/omp-ast` | ast-grep + 17 grammar tree-sitter linked | `wasm` feature OFF default (tanpa wasmtime/cmake; grammar di luar set linked → `GrammarError::Invalid`) |
| `vendor/omp-edit` | Engine edit 5 mode (replace/hashline/patch/apply_patch/sloppy), streaming preview, snapshot, path_policy, prompt `.md` per mode | 2 patch stable (`NumBuffer`, `transcoded_len`); sibling → path vendor; error string sengaja byte-identical upstream (model-trained) |
| `vendor/omp-iso` | Isolasi workspace (PAL): APFS clonefile, btrfs snapshot, ZFS, Linux reflink, overlayfs, ProjFS/block-clone Windows, fallback `git worktree`/recursive copy; `cow` untuk clone file | 3 patch: tiga panggilan API nightly → padanan stable (`utimensat` + `AT_SYMLINK_NOFOLLOW` di rcopy/linux_reflink, `File::set_times` di tes diff) |
| `vendor/omp-builtins` | Command line in-process di belakang `code_shell`: utils ala uutils, jaq, perl | 2 patch stable (`pre_exec` setsid, feature `process_setsid` dicabut); manifest memangkas `util.ast-grep` + `util.open` beserta deps-nya |
| `vendor/omp-shell` | Engine bash embedded di belakang `code_shell` | 8 patch: layer smart-git `omp-vcs` distrip (`lib.rs`, `tools/mod.rs`, `shell.rs`; guard env var dipertahankan), `obash` bin dicabut (`build.rs`), hook host + stable-Rust |
| `vendor/omp-web` | Page reader pure-Rust di belakang reader tier `web_read` (semua surface, termasuk build web) | — |
| `vendor/omp-grep-searcher`, `vendor/omp-jaq-core`, `vendor/omp-jaq-json`, `vendor/omp-jaq-std` | Fork upstream yang dibutuhkan `omp-builtins` | Dipatch di kedua workspace |
| `vendor/tree-sitter-go` | Grammar Go + fix `new(expr)` Go 1.26 | patch crates-io (pola vendor upstream sendiri) |

Bedah source kecil (semua bertanda komentar `kawai vendor diff` di dalam
patch-nya): panggilan std API newer-stable → padanan stable
(`from_utf8_lossy_owned` di omp-xfs `mounts.rs` + omp-vfs `path.rs` [jalur
`cfg(not(unix))]`, `Box::into_non_null`, `NumBuffer`), `transcoded_len`/
`utf16_len` → hitung langsung lewat `encode_utf16().count()`; import trait
`xutf::Text` yang menganggur dihapus (`floor_char_boundary` sudah inherent
`str` di toolchain stable kawai). `[profile.dev/test.package.omp-xfs]
opt-level` di `crates/Cargo.toml` — tes walk upstream menuntut walk 300–400
level dalam stack 256 KiB; frame debug tanpa opt overflow (resep yang sama
untuk `omp-shell` di workspace upstream).

Gate suite vendor: `cargo test -p omp-stencil-diff -p omp-vfs -p omp-xfs -p omp-ast
-p omp-edit -p omp-iso -p omp-builtins -p omp-shell -p omp-web` — suite upstream
tiap crate (+ semua suite integrasi patch/apply_patch/parity); gate `cargo
check -p omp-xfs --no-default-features` (bentuk Android) dan cek silang windows
`cargo check -p omp-vfs --target aarch64-pc-windows-msvc`. Resync ditutup
dengan `scripts/omp-resync.sh --check` (tree harus reproduksi), `cargo test
--manifest-path crates/Cargo.toml -p code-tools` (plus `--features shell`),
`cargo check --manifest-path src-tauri/Cargo.toml --features code`, dan
`agent_eval` suite `coder`.

Dampak reader tier `omp-web` pada `web_read`: `crates/toolsets/webread/
examples/reader_tier_probe.rs` mengukur cakupan tier gratis ini sendiri (tanpa
Cloudflare, tanpa webview, tanpa akuntansi budget). Probe 2026-12-26 atas 10 URL
campuran (docs/blog statis, app shell, sosial ber-bot-wall): **7/10 hit (70%)** —
rust-lang.org, Wikipedia, MDN, blog.rust-lang.org, news.ycombinator.com,
github.com, dan reddit.com dilayani reader tier; yang miss adalah halaman tipis
di bawah `MIN_USABLE_CHARS` 500 (`example.com`) atau bot-wall (instagram.com),
plus satu halaman buku rustdoc yang ekstraksinya jatuh ke tier berikutnya. Karena
tier ini jalan PERTAMA di `read_markdown_inner`, setiap hit adalah satu panggilan
Cloudflare/webview yang tidak pernah terjadi — di build web (tanpa webview) ia
satu-satunya tier gratis untuk halaman statis. Hitungan bot-wall bervariasi
antar-run (reddit flip), jadi probe melaporkan, bukan menggating; `reader_tier_read`
diekspor publik justru agar probe headless ini bisa memanggilnya langsung.

## Toolset: `crates/toolsets/code-tools` (✅ fase 1 — selesai 2026-11-29)

Sembilan `AgentTool` di atas satu `CodeWorkspace` (root di-bake saat konstruksi;
model tidak pernah suplai root); `code_shell` ikut hanya saat feature `shell`
on (default off; `src-tauri` menyalakannya):

| Tool | Engine | Confirmation | Envelope `kind` |
|---|---|---|---|
| `code_read` | std::fs (spawn_blocking); `summary: true` → `omp_ast::summary` | auto | `code_read` — `{path, dir, binary, totalLines, offset, lines:[{n,text}], entries, truncated, tag, elided, summary}` |
| `code_outline` | `omp_ast::outline` | auto | `code_outline` — `{path, language, totalLines, items:[{name,symbolType,signature,startLine,endLine,exported,members,membersOmitted}], importsOmitted, truncated}` |
| `code_grep` | `omp_xfs::grep` (gitignore-aware, dialect agent, pcre2→regex fallback) | auto | `code_grep` — `{pattern, matches:[{file,line,text,before,after}], totalMatches, filesWithMatches, filesSearched, truncated}` |
| `code_glob` | `omp_xfs::glob` | auto | `code_glob` — `{pattern, files:[{path,size}], truncated}` |
| `code_ast_grep` | `omp_ast::search` (ast-grep) | auto | `code_ast_grep` — `{pattern, path, language, matches, filesWithMatches, filesSearched, truncated, warnings, missingGrammars}` (cap 200 hit/600 char) |
| `code_ast_edit` | `omp_ast::search::rewrite` (`Mode::Render`) | auto | `code_ast_edit` — `{ops, paths, filesSearched, filesChanged, totalEdits, limitReached, files:[{path,op,language,edits,diff,firstChangedLine,diffTruncated,diffOmitted}], warnings, missingGrammars}` |
| `code_edit` | `omp_edit::Session` (mode `replace` default, `hashline`/`patch`/`apply_patch` opt-in) | auto | `code_edit` — `{text (respons engine), files:[{path,op,diff,firstChangedLine,warnings,parseRegressed}]}` |
| `code_write` | std::fs | auto | `code_write` — `{path, stats:{bytes,created}, previousBytes}` |
| `code_shell` | `omp_shell` (bash embedded + `omp_builtins` in-process) | auto | `code_shell` — `{command, exitCode, ok, stdout, stderr, truncated, durationMs, timedOut}` |

Jail: `resolve_in_root` (leksikal, tolak `..`/absolute di luar root) di semua
tool + `EditWriter` host-side memeriksa ulang setiap `WriteRequest.absolute`
sebelum menyentuh disk (tes: file nyata di luar workspace tertolak, isi tak
berubah). Kaps: read 512 KB/2.000 baris window, grep 200 match/200 kolom,
glob 5.000, write/edit 2 MB.

Satu `EditStore` per `CodeWorkspace` (bukan per panggilan): `code_read`
mencatat snapshot + baris yang tampil penuh, `code_write` mencatat konten
sebagai authored (unrestricted), dan `code_edit` memakai store yang sama —
jadi rangkaian read → edit → edit dalam satu run berbagi provenance hashline,
tag, dan no-op guard. `code_read` mengembalikan `tag` 4-hex dari snapshot itu
(header `[PATH#TAG]` untuk mode hashline). Policy edit mengikuti default
upstream: `allow_fuzzy: true` + `fuzzy_threshold: 0.95` dan
`enforce_seen_lines: true` — anchor hashline di baris yang tidak pernah
ditampilkan penuh ditolak dengan reveal, lalu payload yang sama bisa diulang
tanpa baca ulang; tag tanpa provenance (store baru/evicted) tetap permisif.
Pratinjau tool memakai `EditStore::fork()` supaya dry-run tidak
menghabiskan reveal yang dibutuhkan apply sebenarnya.

**Autonomi + undo (2026-12-08): write tools tidak pernah bertanya.** Target
produknya "tinggal prompt, balik sudah jadi" — gerbang konfirmasi per-write
menghentikan run di tengah dan menghasilkan produk yang ditinggalkan. Model
keselamatannya bukan tanya, tapi batas + jejak + jalan balik: path jail
mengurung semuanya di folder pilihan user, write/edit terbatas 2 MB, dan setiap
mutasi menyimpan pre-image di store (`code_edit` writer menynapshot file yang
belum pernah dicatat — `record_edit` upstream hanya menyimpan hasilnya;
`code_write` menynapshot file yang dioverwrite lalu mencatat konten authored).
`code_shell` (opt-in feature `shell`) adalah jalur run-and-verify — setara
write tier di loop (dispatch berurutan; efeknya tidak ada di rail undo),
timeout 5–600 detik dengan TERM→KILL, output per stream cap 8 KB + `truncated`,
dan `timedOut: true` + `exitCode: null` saat dibunuh. Rail changed-file di
halaman Coding jadi permukaan review: setiap baris punya Undo
(`code_revert`, Tauri-only — store proses-lokal, build `web` tidak kompilasi
`code`) yang memulihkan snapshot TERtua yang masih tersimpan (kondisi file
sebelum kawai menyentuhnya di proses ini) atau menghapus file yang dibuat
run (`stats.created`; op menolak menghapus path yang tak pernah dicatat
store). Batas diakui apa adanya: satu slot store per proses (ganti workspace
= riwayat undo root lama hilang), 4 versi/path, file >4 MiB tidak
di-snapshot. Kedua tool gated lama tetap mengimplementasikan
`AgentTool::preview` (dry-run tanpa tulis; scheduler tak lagi memanggilnya
sebagai gerbang). Cap pratinjau 120 baris / 6.000 karakter. Changed-file
rail melipat setiap output `stepCompleted` (`code_edit` `files[].path`,
`code_write` `path` + `stats.created` — kunci envelope ditambah 2026-12-08):
dedup urutan kemunculan pertama, cap 64 path, output terpotong/asing
diabaikan.

Verifikasi: `cargo test -p code-tools` — 3 unit + 20 integrasi via jalur
dispatch nyata `ToolSet::execute`, pin JSON path yang dibaca frontend (termasuk
tag hashline → edit, reveal unseen-line, provenance `code_write`, dan rail
undo: pre-image edit buta, restore lintas rebuild, hapus file buatan + tolak
path tak dikenal, riwayat hilang saat ganti workspace). Gate CI:
`linux-check` menjalankan `cargo test -p code-tools` + harness `agent_eval`
dengan `--features code` (test manifest coder jalan di CI).

## Sisa fase 1 (✅ selesai 2026-11-29)

1. **Agent `builtin.coder`** — ✅. Definisi di `code_tools::agent` (persona +
   konfirmasi `code_edit`/`code_write` mengutip path, bahasa mengikuti
   konvensi prompt generator); komposisi di `agent_registry.rs`
   (`coder_tools_for_supervisor`/`_catalog`, `unavailable_definition` tanpa
   feature). `AgentContext` bertambah `code_workspace_root: Option<&str>` —
   root aktif diselesaikan di edge async (`supervisor::build_supervisor_toolset`,
   hanya untuk `builtin.coder`) melalui `logic::code::active_workspace_root`;
   builder tetap sync (preseden perluasan `sql_profiles`). Tanpa workspace:
   agent tetap melayani TANPA code tools (persona mengarahkan ke tab Coding —
   aturan deep_write). Coder TIDAK ikut merged Auto catalog (workspace-scoped;
   plan menyebut `builtin.coder` eksplisit). Seeder katalog kini butuh
   `--features code` (fail-fast konsisten).
2. **Workspace picker** — ✅. Migration `0041_code_workspaces`
   (crates/foundation/db) + `logic/code.rs` (`code_set_workspace`/
   `code_get_workspace`, satu aktif via swap, path di-canonicalize) +
   wrapper keduanya (commands.rs + web.rs, protected) + registrasi
   generate_handler. Tes: round-trip + swap aktif tunggal + penolakan
   relative/file/empty.
3. **Seed katalog planner** — katalog variant builder tersedia
   (`coder_tools_for_catalog`, stub workspace); seeding aktual butuh
   lingkungan sqld + `--features code` (jalankan saat perlu).
4. **UI: tab Coding** — ✅ (`features/coding/coding-page.tsx`): mode ke-6 di
   ModeBar (bukan lane media), workspace picker (folder dialog desktop /
   input path web + chip recent), goal composer yang menjalankan open loop
   `code_run` (`features/coding/code-run-state.ts` melipat event
   `started`/`round`/`toolCall`/`toolResult`/`answer` dan menurunkan outcome
   sendiri karena `streamOperation` menelan terminal `finished`);
   renderer kartu kode (read termasuk summary/outline/ast-grep/grep/glob/edit diff/write)
   satu implementasi di `tool-views/code-views.tsx`, didaftarkan di DUA
   registry, digate `registry-coverage.test.ts` (fixture shape asli backend).
   Rail changed-file + Undo (`code_revert`) di bawah transkrip; Stop lewat
   `cancel_stream`. Transkrip tidak dipersistensikan ke riwayat sesi; satu
   run per halaman.
5. Mobile: `agent-contract` (shared dep) berubah → `cargo ndk -t arm64-v8a
   -P 24 check` wajib sekali setelah ini.

## Release gating

Feature `code` masuk `release-desktop` di src-tauri/Cargo.toml;
`release-android` / `release-android-play` TIDAK membawanya: vendor omp-vfs
memakai `libc::AT_EACCESS` (konstanta glibc — bionic tidak mendefinisikannya,
android-check gagal di aarch64), dan pemilih workspace Coding adalah dialog
desktop — katalog Android tidak membawa coder, pill Coding absen di sana.
`kawai-web` juga tidak membawanya (set-nya `web` + `office` + `graph` saja).
Keadaan per-surface:

- **Backend**: graph rilis desktop membawa code-tools; CI membuktikannya di
  setiap push (`cargo check --features release-desktop,web` di linux-check).
  android-check `release-android` membuktikan graph Android kompilasi tanpa
  code-tools.
- **Frontend**: pill/mode Coding muncul kalau `builtin.coder` terdaftar
  dengan `tools: true` (`visibleAppModes` + `codingAvailable` di
  App/ModeBar; `selectMode` juga menolak) — katalog planner membawa coder
  sejak awal lewat union `catalog-seed`, jadi tidak ada langkah seed
  tambahan.
- **Gerbang kualitas**: suite eval `EVAL_SUITE=coder` (12 skenario routing
  `builtin.coder` — orient grep/glob vs read, arg `replace`-mode `code_edit`
  vs `code_write`, run-and-verify lewat `code_shell` + arg `timeout_ms`, larangan
  mengedit lewat shell, penolakan no-delete) berjalan sebagai job `coder-eval`
  di `.github/workflows/evals.yml`, floor 8/12 (baseline E4B 9/10 pada set
  10-skenario lama; floor absolut dipertahankan dan **provisional** — dipatok
  ulang ke headroom nyata setelah run CI hijau pertama di 12 skenario).
  Perilaku loop yang tak bisa dinilai satu balasan — batch tulis berurutan
  (satu `code_shell`/write per reply), cap output + `truncated`, dan envelope
  flat `code_shell` — dipatok tes unit `code_run`
  (`a_batch_with_a_write_call_is_dispatched_in_order`) dan `shell::tests::*`,
  bukan suite eval.

## Fase 2 (setelah fase 1 utuh)

- **Tool struktural** — ✅ (2026-12-15). Tiga kemampuan dari `omp-ast` (sudah
  tertaut lewat `omp-edit`, jadi nol biaya kompilasi baru; `omp-vfs` untuk
  `discover`/`find`): `code_ast_grep` (ast-grep — `$NAME` satu node, `$$$NAME`
  nol atau lebih, `captures` memisahkan binding per arity, strictness/
  selector/lang, cap 200 hit dan 600 char teks per hit), `code_outline`
  (item + member satu file, signature dipotong di badan, impor dihitung di
  `importsOmitted`) dan `summary: true` pada `code_read`
  (`omp_ast::summary::summarize_code`; badan dielisi, tiap celah dilaporkan
  di `elided[]`, file tanpa grammar jatuh ke baca biasa dengan catatan).
  Tiga kartu (`code_ast_grep`, `code_outline`, `code_ast_edit`) di
  `tool-views/code-views.tsx`, didaftarkan di dua registry dan digate
  `registry-coverage.test.ts`. Fakta yang dipatok tes: modifier (`pub`,
  `async`, atribut) adalah bagian node — pola tanpa modifier tidak cocok —
  dan path hasil selalu relatif workspace.
- **Codemod struktural** — ✅ `code_ast_edit` (2026-12-19). Rewrite
  pattern→template lintas file lewat `omp_ast::search::rewrite`
  (`ops: [{"pat", "out"}]`, 1–8 rule, `paths` file/dir default seluruh
  workspace; naming mengikuti `ast_edit` omp upstream). Semua rule
  di-stage terhadap TEKS ASLI tiap file (rule tidak berantai), overlap
  antar-match di-skip, file dengan parse error di-skip UTUH dengan warning,
  dan pattern yang gagal parse dilaporkan — bukan no-op senyap. Engine
  hanya MERENDER (`Mode::Render`); tulis disk tetap jalur kawai
  (snapshot pre-image → write → record, store bersama), jadi undo rail
  memperlakukannya seperti mutasi lain dan `Mode::Write` engine tidak
  pernah menyentuh disk. Root workspace di-kanonikalisasi sekali per
  panggilan — `discover` meng-kanonikalisasi root walk, jadi pada prefix
  symlink (macOS `/tmp` → `/private/tmp`) cek jail dan path display
  membandingkan bentuk kanonik. Cap: 200 replacement (500 max), 200 file,
  8 file diff pertama di envelope (sisanya path + count), diff per file
  40 baris/1.500 char. Autonom: `requires_confirmation` false, `preview`
  merender tanpa menulis. Envelope `code_ast_edit` flat: `ops`/`paths`/
  `filesSearched`/`filesChanged`/`totalEdits`/`limitReached`/`files[]`
  (path/op/language/edits/diff/firstChangedLine/diffTruncated/
  diffOmitted)/`warnings`/`missingGrammars`; kartu memakai EditFileCard
  yang sama dengan `code_edit`, rail changed-files melipatnya lewat cabang
  `files[]` yang sama, 8 tes integrasi (rewrite lintas file, delete via
  `out` kosong, jail + gitignore, budget `limitReached` + cap ops,
  parse-error skip, preview tanpa tulis, undo pre-image). Loop `code_run`
  menghitungnya tool TULIS: tidak masuk `READ_ONLY_TOOLS`, PROTOCOL
  melarang batch-nya.
- **Git checkpoint** — ✅ (2026-12-19). Rollback durable untuk edit agent,
  lewat CLI `git` (fork-exec, argv murni — tanpa shell, `omp-vcs`/gix tetap
  parked). Sebuah checkpoint = snapshot seluruh worktree (minus gitignored)
  sebagai commit object di ref milik kawai `refs/kawai/checkpoints`, chain
  checkpoint→checkpoint — HEAD, branch, index, dan worktree user TIDAK
  tersentuh (snapshot dibangun lewat index buangan `GIT_INDEX_FILE`, jadi
  per-turn checkpoint tidak mengotori history proyek dan pekerjaan
  uncommitted user ikut ter-snapshot tanpa diganggu). Loop `code_run` mem-
  checkpoint tiap turn yang settle dengan file berubah (label = goal;
  best-effort — gagal checkpoint hanya warning); op manual untuk UI:
  `code_git_status` (isRepo/branch/dirty/jumlah checkpoint),
  `code_git_checkpoints` (chain, terbaru dulu), `code_git_diff` (name-status
  + patch capped vs checkpoint), `code_git_commit` (checkpoint manual),
  `code_git_restore` (rollback). Restore reversible by construction: state
  yang dibuang di-checkpoint DULU (safety point), hanya commit di chain
  kawai yang restorable (`merge-base --is-ancestor`), file yang ditambah
  setelah checkpoint dihapus (dir kosong dipangkas), yang dihapus/berubah
  ditulis balik dari blob — gitignored tidak pernah disentuh. Chain dipotong
  di 50 checkpoint. Lima op Tauri-only (`commands.rs` + registrasi, tanpa
  rute web — break dua-wrapper yang sengaja, sama seperti `code_revert`),
  logika di `logic/code_git.rs` (cfg `code`), UI strip Checkpoints di
  halaman Coding (tersembunyi di luar repo git; restore dua-klik konfirm),
  rail dibersihkan setelah restore. 6 tes modul (status repo/dir biasa +
  unborn HEAD, chain + dedup tree identik, restore edit+file baru+balik via
  safety point, tolak sha di luar chain, gitignored tak tersentuh,
  checkpoint turn label + skip non-repo).
- **Shell (`code_shell`)** — ✅ (2026-12-22). `crates/vendor/omp-shell`
  (bash embedded) + `crates/vendor/omp-builtins` (utils in-process) di belakang
  tool `code_shell` di `code_tools::shell`, feature `shell` (default off;
  `src-tauri`'s `code` menyalakannya lewat `code-tools/shell`). Satu
  `execute_shell_streams` per panggilan — cwd = root workspace, env proses
  diwarisi, tidak ada state persisten antar-panggilan; arg `command` + opsional
  `timeout_ms` (default 120 detik, clamp 5–600 detik) ditegakkan lewat
  `CancelToken` engine (TERM→KILL). Envelope flat `code_shell`:
  `{command, exitCode, ok, stdout, stderr, truncated, durationMs, timedOut}`
  (`timedOut: true` + `exitCode: null` saat dibunuh; cap 8 KB per stream).
  Autonom — `requires_confirmation` false, di luar `READ_ONLY_TOOLS` (dispatch
  berurutan), PROTOCOL mengajarkan run-and-verify dan melarang mengedit file
  lewat shell. Builtins in-process (`cat`/`sed`/`awk`/`jq`/…) gratis;
  eksternal spawn sebagai child. Kartu `code_shell` di kedua registry
  (`tool-views/code-views.tsx` + `tool-renderers`), coverage-gated; tes unit
  `shell::tests::*` (builtin command, truncation cap, timeout) + feature test
  `code-toolset` `--features shell`.
- **Isolasi worktree (`omp-iso`)** — ✅ (2026-12-20). `crates/vendor/omp-iso`
  menyediakan backend isolasi APFS/btrfs/ZFS/reflink/overlayfs/ProjFS/block-clone
  dengan fallback `git worktree`/recursive copy. Seam-nya
  `code_tools::isolate::IsolatedWorkspace` (start → merged view → diff →
  close; backend yang menolak pasangan lower/scratch dilewati ke kandidat
  berikutnya). Konsumen pertamanya `code_subagent`
  (`src-tauri/src/logic/code_subagent.rs`): tool `code_subagent` di loop
  `code_run` menjalankan child loop (model sama, toolset code yang sama,
  TANPA rekursi) di klon terisolasi dengan `EditStore` segar, lalu
  mengembalikan envelope `code_subagent` (answer, files[], diff unified,
  backend, rounds, tools) ke parent. Workspace asli tidak pernah tersentuh;
  diff adalah usulan yang diputar ulang lewat `code_edit`/`code_write`.
  Batas child: 8 round / 5 menit (slice dari limit parent).

## Open loop agent (`code_run`) — ✅ (2026-12-15, loop-parity batch 1)

Mode Vibe (`code_run` dengan `mode: "vibe"`, `src-tauri/src/logic/code_vibe.rs`)
menjalankan director baca-saja (`code_read_toolset` + `vibe_spawn`/`_send`/
`_wait`/`_kill`/`_list`) atas worker persisten bertingkat `fast`/`good` yang
memakai `code_toolset` penuh di workspace nyata. Worker dieksekusi serial dalam
satu turn director; envelope `code_vibe_*` membawa `changedFiles` (untuk rail
Undo + checkpoint git) dan `verifiedFiles`, sementara progres worker live
mengalir lewat event `vibeProgress`.

Kontrak verifikasi: setiap berkas yang diubah `vibe_spawn`/`vibe_send` masuk
`pending_verify` (`code_run.rs`); director yang menjawab prosa sebelum membaca
ulang berkas itu dikembalikan sebagai langkah `Malformed` ("Vibe verification
required before answering…"), dan tool baca apa pun membersihkan pending.

Roster worker PERSISTEN: skop `(user_id, workspace root)` di-hidrasi sekali
sebelum tool director pertama lewat `hydrate_scope` dari tabel
`code_vibe_workers` (migrasi `0046`; PK `(scope, id)`), dan setiap
spawn/send/kill menulis ulang barisnya — jadi worker yang di-park (settled,
belum di-kill) hidup kembali di proses berikutnya alih-alih hilang. Baris yang
dipersist selalu settled (`done`/`failed`); push `running` awal tidak pernah
ditulis. Op `vibe_status` (Tauri-only) mengembalikan roster ACTIVE workspace
untuk HUD dock (`code_vibe_status`, `workers[]`), dan UI polling saat run
berjalan. Kegagalan DB bersifat best-effort (peringatan, bukan run gagal).

Masuk mode ala omp: `/vibe <directive>` menyalakan mode DAN mengirim
direktif pertama dalam satu baris (`parseVibeDirective` di frontend;
`/vibe` polos mengganti status). TIDAK ada tombol toggle — input adalah
satu-satunya saklar (model omp); status menyala tampil sebagai chip pasif
di samping chip konteks dan di label kerja. Keluar (`/vibe` lagi) adalah
exit omp: op `vibe_kill_all` (Tauri-only, sepasang `vibe_status`) membunuh
SEMUA worker di scope ACTIVE — settled maupun penanda mid-turn — dan
menghapus barisnya, jadi masuk lagi mulai dari worker baru; turn direktur
yang masih berjalan gagal di `vibe_send`/`vibe_wait` berikutnya secara
tidak berbahaya (Stop mengakhiri run). UI: kartu konsol worker live
mengalirkan `vibeProgress` ke transkrip (ekor prosa, tool berjalan,
reasoning, jam umur); turn settled dirender sebagai kartu konsol di kedua
registri view; HUD Worker berupa strip tersemat di atas komposer (selalu
tampil saat mode menyala atau ada worker). Toggle Vibe pill / `/vibe`
di komposer; bukti model nyata:
`cargo run --example code_vibe_smoke --features litert,code`.

Halaman Coding menjalankan `builtin.coder` lewat satu loop agent terbuka
(`src-tauri/src/logic/code_run.rs`, `#[cfg(all(feature = "code", feature = "litert"))]`),
bukan plan-then-execute supervisor — supervisor menetapkan arg step sebelum
ada hasil tool, sementara `code_edit` butuh hasil round sebelumnya:

- **Op**: `code_run` (streaming, Tauri-only — build `web` tidak mengompilasi
  `code`/`litert`, pola dua-wrapper sengaja sama seperti `code_revert`).
  Workspace aktif diselesaikan di edge (`logic::code::active_workspace_root`);
  toolset = `code_tools::code_toolset(CodeWorkspace::shared(root))`, jadi path
  jail, `EditStore` bersama (provenance + pre-image undo) dan envelope kartu
  tetap satu implementasi. Arg `runId` (opsional) meneruskan run tersimpan;
  `code_get_latest_run` (Tauri-only juga) mengembalikan snapshot terbaru per
  workspace.
- **Loop**: model round (`reason_in_recovered_stream` — pool cloud dulu,
  engine lokal terakhir; stateless per round) → `parse_tool_calls` fence
  ```tool (`kawai-agent`; SATU call per reply, atau BEBERAPA call bila semua
  read-only — `code_read`/`code_outline`/`code_grep`/`code_glob`/
  `code_ast_grep` — yang didispatch paralel via `join_all`; reply berisi call
  tulis didispatch berurutan) → `ToolSet::execute` → hasil (termasuk error
  tool) masuk transkrip round berikutnya; jawaban prosa tanpa fence menutup
  run. Satu fence rusak membuat SELURUH batch malformed (satu round
  perbaikan memperbaiki semuanya).
- **Streaming**: setiap token round di-stream sebagai event `textDelta`
  lewat `ProseDeltaFilter` — prosa live di UI, tapi semuanya sejak marker
  ```tool ditahan (reply-nya call, bukan prosa; ekor ≤6 char tertahan
  dijamin sampai lewat event `answer` yang tetap otoritatif). Attempt
  pertama yang stream; retry pool-recovery TANPA callback agar delta tak
  terduplikasi.
- **Kompaksi**: saat transkrip penuh melebihi anggaran dan ≥4 step menumpuk
  di luar jendela 4 step terakhir, step lama dilipat menjadi SATU ringkasan
  LLM (call summarizer kedua, bukan round; `StepRecord::Summary` tidak
  pernah dielisi) dan event `compacted` melaporkannya. Gagal summarizer
  (timeout/error/kosong) jatuh ke elisi lama dan tidak dicoba ulang sampai
  ada step baru.
- **Riwayat**: setiap turn yang settle (finish DAN error model) disimpan ke
  tabel `code_runs` (migrasi `0043_code_runs`: id, workspace_root, turns
  JSON, index `(workspace_root, updated_at DESC)`). Run dibatalkan tidak
  disimpan. Saat `runId` diberikan, turn lama diload (hanya bila workspace
  cocok) dan dirender ke task sebagai blok `PREVIOUS TURNS` (terbaru yang
  dipertahankan saat melebihi `history_chars`), jadi prompt lanjutan mulai
  dari hasil turn sebelumnya.
- **Limit** (`LoopLimits::for_tier(remote)`): cloud 24 round / 20 menit / 240
  detik per round / transkrip 96k char / hasil 12k char / history 8k char;
  device 8 round / 10 menit / 600 detik / 14k / 2,5k / 2k. Langkah lama
  dielisi jadi satu baris lebih dulu saat transkrip kepenuhan; output event
  `toolResult` dibatasi 16k char.
- **Event**: `started`/`round`/`textDelta`/`toolCall`/`toolResult`/`answer`/
  `compacted`/`finished`/`error`. `finished` membawa `stopReason`
  (`answered`/`maxRounds`/`timeBudget`/`cancelled`) dan daftar file; frontend
  tetap menurunkan outcome dari `code-run-state.ts` karena `streamOperation`
  menelan `finished`/`error`.
- **Frontend**: `code-run-state.ts` melipat event (streamText, compactions)
  dan membawa tipe snapshot (`CodeRunTurn`/`CodeRunSnapshot` + 
  `codeTurnOutcome`); halaman menampilkan turn tersimpan yang diadopsi dari
  `code_get_latest_run` saat buka/ganti workspace dan setelah run settle
  (hanya bila snapshot TUMBUH — run yang di-stop pengguna tidak tersimpan dan
  tetap tampil live), rail changed-files bersama untuk turn tersimpan dan
  run live (Undo per baris via `code_revert`).
- **Tes**: 18 tes unit `logic::code_run` (jawaban prosa, dispatch tool +
  hasil sampai round berikutnya, error tool sebagai isi, envelope
  write/edit → file + flag created, fence rusak, cap round, error model,
  cancel, elisi transkrip, render system prompt, batch read-only paralel,
  batch campuran berurutan, delta teks berhenti di marker, kompaksi sukses +
  gagal, render history, filter delta) memakai `ScriptedModel`/
  `StreamingScriptedModel`; `kawai-agent` 30 tes mematok `parse_tool_calls`;
  frontend `code-run-state.test.ts` mematok reducer + outcome + turn.

## Fase 3 (done)

Persistent shell sessions + Windows native — keduanya tercapai:
`code_shell` menjaga SATU sesi omp-shell persisten per workspace (registry
process-lifetime keyed by root; export/`cd` membawa lintas panggilan; kill
timeout menyisakan sesi), dan Windows menjalankan semuanya native tanpa
WSL — `windows-smoke.yml` mengompilasi engine dengan MSVC dan menjalankan
suite integrasi `#[cfg(windows)]` (builtins, spawn eksternal + pipeline,
sesi persisten, kill-spares-session).
