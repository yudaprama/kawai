# PLAN-code-tools.md — vibe coding di kawai

Fase, status, dan kontrak untuk fitur vibe coding: agent yang membaca,
mencari, mengedit, dan menulis kode di satu direktori proyek yang dipilih
user, dengan preview diff di UI.

## Mesin: crate vendor dari oh-my-pi (✅ fase 1 — selesai 2026-11-29)

Copy kawai dari crate oh-my-pi di `crates/vendor/`. Pin upstream ada di satu
tempat, `scripts/omp-vendor.lock` — sebuah **commit SHA**, bukan tag: upstream
memotong ulang rilis (tag `v19.4.9` di-force-move 31 menit setelah push
pertama), jadi nama tag bukan identitas yang stabil.

Kontrak yang dijaga dua script di `scripts/`:

- **`omp-resync.sh --check`** mereproduksi tree vendor dari
  `upstream@pin + patches/omp/**` lalu `diff -rq` terhadap yang ter-commit.
  Inilah gate reproduksibilitas: hijau berarti vendor = upstream + patch, bukan
  salinan yang membeku. Tidak butuh cargo; checkout upstream di-clone blobless
  ke `~/.cache/kawai/oh-my-pi` kalau tidak ada (`--src` menunjuk checkout lokal,
  `--no-network` melarang fetch).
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
ditetapkan di sana. Semua bedah source ada di `patches/omp/<crate>/<path>.patch`
(satu file per file yang berubah, diterapkan dengan `git apply -p1` di dalam
crate). Isi patch membawa komentar `kawai vendor diff` yang menjelaskan alasan
tiap perubahan:

| Crate kawai | Isi | Bedah kawai |
|---|---|---|
| `vendor/xutf` | **Shim** (bukan copy): API subset `xutf` upstream yang nightly-only (`portable_simd`) — find/lines/UnitSet/width/Ucd/`Text` boundary helpers/NFC, stable Rust | Dipasang lewat `[patch.crates-io]` di **kedua** workspace (crates/ + src-tauri/) sehingga baris `use xutf::…` crate vendor tetap identik upstream |
| `vendor/omp-vfs` | Async FS + helper path | inheritance workspace di-inline |
| `vendor/omp-diff` | Primitive diff jsdiff-compatible | — |
| `vendor/omp-xfs` | Walker ignore-aware, grep engine (dialect agent), glob, watch | `pcre2` jadi **cargo feature** (default on); Android drop feature → pure-Rust `grep-regex` (kehilangan lookaround/backreference) |
| `vendor/omp-ast` | ast-grep + 17 grammar tree-sitter linked | `wasm` feature OFF default (tanpa wasmtime/cmake; grammar di luar set linked → `GrammarError::Invalid`) |
| `vendor/omp-edit` | Engine edit 5 mode (replace/hashline/patch/apply_patch/sloppy), streaming preview, snapshot, path_policy, prompt `.md` per mode | sibling → path vendor; error string sengaja byte-identical upstream (model-trained) |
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

Verifikasi vendor (semua hijau): `cargo test -p omp-diff -p omp-vfs -p
omp-xfs -p omp-ast -p omp-edit` — 940 tes, 25 suite (+ semua suite integrasi
patch/apply_patch/parity) — suite upstream, bukan tes kawai; gate
`cargo check -p omp-xfs --no-default-features` (bentuk Android) dan cek
silang windows `cargo check -p omp-vfs --target aarch64-pc-windows-msvc`.
Resync ditutup dengan `scripts/omp-resync.sh --check` (tree harus reproduksi),
`cargo test --manifest-path crates/Cargo.toml -p code-tools`, dan
`agent_eval` suite `coder`.

## Toolset: `crates/toolsets/code-tools` (✅ fase 1 — selesai 2026-11-29)

Lima `AgentTool` di atas satu `CodeWorkspace` (root di-bake saat konstruksi;
model tidak pernah suplai root):

| Tool | Engine | Confirmation | Envelope `kind` |
|---|---|---|---|
| `code_read` | std::fs (spawn_blocking) | auto | `code_read` — `{path, dir, binary, totalLines, offset, lines:[{n,text}], entries, truncated, tag}` |
| `code_grep` | `omp_xfs::grep` (gitignore-aware, dialect agent, pcre2→regex fallback) | auto | `code_grep` — `{pattern, matches:[{file,line,text,before,after}], totalMatches, filesWithMatches, filesSearched, truncated}` |
| `code_glob` | `omp_xfs::glob` | auto | `code_glob` — `{pattern, files:[{path,size}], truncated}` |
| `code_edit` | `omp_edit::Session` (mode `replace` default, `hashline`/`patch`/`apply_patch` opt-in) | auto | `code_edit` — `{text (respons engine), files:[{path,op,diff,firstChangedLine,warnings,parseRegressed}]}` |
| `code_write` | std::fs | auto | `code_write` — `{path, stats:{bytes,created}, previousBytes}` |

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
mengurung semuanya di folder pilihan user, tidak ada tool eksekusi (shell)
di toolset, write/edit terbatas 2 MB, dan setiap mutasi menyimpan pre-image
di store (`code_edit` writer menynapshot file yang belum pernah dicatat —
`record_edit` upstream hanya menyimpan hasilnya; `code_write` menynapshot
file yang dioverwrite lalu mencatat konten authored). Rail changed-file di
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
   input path web + chip recent), chat `builtin.coder` lewat
   plan_task + execute_supervisor_plan dengan reducer supervisor existing,
   konfirmasi terhubung; renderer kartu kode (read/grep/glob/edit diff/write)
   satu implementasi di `tool-views/code-views.tsx`, didaftarkan di DUA
   registry, digate `registry-coverage.test.ts` (fixture shape asli backend).
   Limitasi fase 1: sesi chat dibuat via `create_chat_session` tanpa param
   agent (label sesi tetap default office — penyimpanan agent per-sesi belum
   ada; jalannya run tetap pakai `agentId` eksplisit).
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
- **Gerbang kualitas**: suite eval `EVAL_SUITE=coder` (10 skenario routing
  `builtin.coder` — orient grep/glob vs read, arg `replace`-mode `code_edit`
  vs `code_write`, penolakan no-shell/no-delete) berjalan sebagai job
  `coder-eval` di `.github/workflows/evals.yml`, floor 8/10 (baseline E4B
  lokal 9/10, 2026-12-08). Floor diperketat setelah beberapa run CI hijau
  (preseden screener).

## Fase 2 (setelah fase 1 utuh)

- `ast_edit`/`ast_grep` dari `omp-ast` (preview→resolve, pola accept omp).
- Git checkpoint via CLI (`git` lewat toolset cli yang ada): status/diff/
  commit + rollback edit agent per-turn; `omp-vcs` (gix) hanya bila
  fork-exec terasa.
- `omp-iso` untuk subagent terisolasi per-worktree (APFS clonefile/reflink).

## Fase 3 (parked)

Persistent shell (`omp-shell` + `omp-builtins`, ~150k baris) — hanya bila
persistent sessions + Windows tanpa WSL jadi prioritas produk.
