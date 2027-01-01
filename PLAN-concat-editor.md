# PLAN-concat-editor.md

## Ringkasan

Concat (`concat/`) adalah NLE video lengkap: 24 crate, ±269.000 LOC Rust +
78 file `.slint` (±96k LOC UI), 715 crate di lockfile. Kawai hari ini adalah
*generator* (storyboard → MP4 satu-jalan, Ken Burns), bukan *editor*.
Dokumen ini memetakan dependency Concat terhadap graph kawai dan menyusun
fase adopsi kemampuan edit tanpa melanggar invariant kawai (`logic.rs` pure,
dua wrapper, feature gate + `supported()` runtime, web lean, Android tanpa
sidecar writable).

**Crate Concat internal yang di-vendor (§4.1):** `concat-core` +
`concat-stretch` + `concat-media` + `concat-text` + `concat-vision` (tanpa
`infer`) + `concat-log` + `concat-doc` + `concat-render` + `concat-effects` +
`concat-export` — sepuluh crate di `crates/vendor/concat-*` (manifest milik
kawai, edition 2024), dipakai lewat seam `crates/engines/media-codec`,
`media-title`, dan `media-compose`.
`concat-infer` **tidak** di-vendor: API-nya bertipe ONNX Runtime, dan kawai
memakai jalur inferensi yang sudah ada (§1.2 #3, §7.1). `concat-host` **tidak**
di-vendor: glue session/document/preview-nya ditulis ulang di seam
`media-compose` (referensi baca-saja di
`concat/src/crates/concat-host/src/media.rs`).

**Keputusan scope:** targetnya editor penuh (timeline + preview GPU) plus
kemampuan edit lanjutan. Timeline NLE berada di mode **Editor** tingkat atas
pada aplikasi desktop, terpisah dari lane Video Generator; kemampuan edit
sederhana lain tetap tersedia di lane Generator yang sesuai.

**Status (2026-12-28):** Fase 1–5 ✅ terpasang — jalur incremental sudah hidup
(`media_edit`, `media_caption`, `media_cutout`/`media_enhance`/`media_isolate`,
`media_title`, `media_voiceover`, `media_chroma_key`, `media_denoise`) dan NLE
penuh (vendor sepuluh crate compile-green, seam `crates/engines/media-compose`,
lane `src-tauri/src/logic/media_compose.rs` dengan op + streaming render,
mode Editor desktop tingkat atas (`compose-generator.tsx`), editor efek
`compose-effects.tsx` atas 158 paket
`concat-effects` — rantai visual, transisi cut-in, filter audio + knob majemuk;
bukti end-to-end `media_compose_smoke`, `media_edit_smoke`, `media_fx_smoke`,
`frame_source_smoke`). Satu registry `FrameSource` (`logic/frame_source.rs`)
menyatukan semua `fileId` (gambar dari lane mana pun, klip video, mesh 3D) ke
satu set transform + overlay, dan konsolidasi `frame`, `audio`, `heavy`,
`model-store` serta indexing media in-process sudah aktif (§5.1, §5.3).
Fase 6 (API/MCP) ❌ di-skip sesuai keputusan scope. Android memakai FFmpeg statis arm64 in-process lewat
`media-codec` (`media-edit` masuk `release-android`, `scripts/ffmpeg/build-android.sh`,
§7.1 opsi A); build statis di-cache per hash skrip di `android-check` /
`android-smoke` / `release-android-build.yml`.

**Keputusan scope (2026-12-24):** **NLE penuh** — Fase 5 dikerjakan. Model AI
diunduh dari HuggingFace on-demand; toolchain stable (≥1.95, crate vendored
tetap edition 2024); konsolidasi `model-store`/`heavy`/`frame`/`audio` tetap
ditunda (§7.2).

---

## 1. Inventaris dependency: sudah ada vs belum

### 1.1 Sudah ada di kawai (reusable)

| Area | Crate / lokasi kawai | Versi | Catatan |
|---|---|---|---|
| Decode gambar | `image` (`src-tauri/Cargo.toml:100`) | 0.25.10 | fitur jpeg/png/webp — **identik** versi Concat |
| PNG | `png` | 0.18.1 | Concat juga pakai 0.17, keduanya kompatibel |
| Raster 2D | `tiny-skia` (office_oxide / pdf_oxide / ragloader) | 0.12.0 | **identik** |
| Font | `fontdb` | 0.23.0 / 0.24.0 | identik |
| Font parser | `ttf-parser`, `ab_glyph` | 0.25.1 | identik |
| TLS / crypto | `rustls 0.23`, `ring 0.17`, `rustls-native-certs 0.8`, `webpki-roots 0.26`, `sha2 0.10`, `base64 0.22` | — | cocok versi Concat |
| HTTP | `ureq 3.4` (transitive) | 3.4 | Concat pakai ureq 2.12 + 3.4; hanya 2.x yang belum |
| Umum | `serde`, `serde_json`, `toml 1.1`, `thiserror 2`, `clap 4.6`, `rayon 1.12`, `half 2.7.1`, `ndarray 0.17`, `memmap2 0.9`, `rustix`, `crossbeam-channel`, `parking_lot`, `uuid`, `glob`, `walkdir`, `dirs`, `getrandom 0.3/0.4`, `tempfile` | — | normatif sama |
| Android/OS | `ndk 0.9`, `jni 0.22`, `ndk-context`, `windows-sys 0.61`, `objc2 0.6`, `libc` | — | sama |
| TTS | `crates/integrations/supertonic` (MNN) + `logic/tts_tools.rs` `speech_synthesize` | — | fungsional; engine beda (bukan ONNX) — **tidak perlu diganti** |
| Encode video | `logic/video.rs` + `logic/video_encode.rs` (in-process `media-codec` di desktop dan Android) | — | satu-jalan dari manifest storyboard |
| Decode media | `crates/engines/knowledge/src/media.rs` shell-out ke `ffmpeg` OS | — | bukan library; gagal tanpa ffmpeg |
| 3D/2D generator | `jolteon`, `sculta`, `clipen`, `hullyeah`, `caulker`, `rootcause`, `bonedry` | — | keunggulan kawai, tidak ada di Concat |
| Infrastruktur | `libsql` SQLite, auth worker, office/PDF stack, agent/supervisor/tool-catalog, Loki, Tauri multi-platform, React workbench | — | tidak dimiliki Concat |

> Catatan graph: `ort 2.0.0-rc.13` dan `rustfft 6.4.1` hanya muncul di
> `pdf_oxide/Cargo.lock` — **bukan** bagian graph build kawai (fitur default
> `pdf_oxide` tidak mengaktifkan `ort`). `tokenizers 0.23` hanya ada di lock
> upstream LiteRT-LM / oh-my-pi, bukan graph kawai.

### 1.2 Belum ada di kawai (gap)

| # | Cluster | Crate yang harus masuk | Dipakai Concat untuk | Catatan kawai |
|---|---|---|---|---|
| 1 | **FFmpeg in-process** | `ffmpeg-the-third 6` (codec/filter/format/software-resampling/software-scaling, tanpa `libavdevice`), **butuh FFmpeg ≥7 dev libs** (`brew` / `FFMPEG_DIR`) | decode/encode semua codec, filter graph (`overlay/xfade/drawtext/...`), trim/split/speed, scale/resample | in-process lewat `media-codec` (dipakai `media_edit` + lane storyboard/video desktop); tanpa sidecar |
| 2 | **GPU compositor** | `wgpu 30`, `naga 30`, `pollster 0.4`, `ash 0.38` (linux/android), `objc2-metal 0.3.2` (macOS), `windows 0.62` Direct3D12 | preview + export compositing, shader WGSL | ✅ masuk graph via vendor `concat-render`/`concat-effects`/`concat-export` — fitur `media-compose`, `release-desktop` saja |
| 3 | **Inferensi (reuse, bukan cluster baru)** | **LiteRT-LM Omni** (`omni/` di vendor tree LiteRT-LM yang sudah ditaut — `OmniEngine`/`OmniSession`, target bazel `//omni:...`) + **MNN** yang sudah ada (`rust-paddle-ocr`, `crates/foundation/vision`, Supertonic) | ASR (Qwen3-ASR-0.6B, Whisper, Parakeet, Moonshine), TTS (Kokoro, Qwen3-TTS), any2any; di Concat semuanya lewat ONNX Runtime | **ONNX Runtime ditolak** — `ort`/`ort-sys` tidak masuk graph kawai. Concat memakainya di `concat-infer`, `concat-vision` (`infer`), dan `concat-speech` (Parakeet/Chatterbox), jadi ketiga permukaan itu di-port ke seam kawai, bukan di-vendor mentah |
| 4 | **STT** | bundle `.litertlm` dari `litert-community` (`qwen3_asr_0.6b_5s_i8.litertlm` 960 MB, `moonshine-tiny`/`whisper-tiny` ~30–42 MB) dijalankan **LiteRT-LM Omni**; `realfft 3.5` untuk STFT isolasi suara (Fase 3) | auto-captions Whisper + Parakeet fast-captions | belum ada STT di kawai; **tanpa `whisper-rs`/cmake** dan tanpa `ort` — memakai engine yang sudah ditaut |
| 5 | **Audio playback/DSP** | `cpal 0.18` | input voiceover, scrubbing/preview audio, sinkron timeline | ✅ `cpal 0.18` masuk graph (`voiceover` desktop); preview tetap lewat `<audio>` React |
| 6 | **Text shaping/title** | `rustybuzz 0.20`, `unicode-linebreak 0.1`, `unicode-script 0.5`, `resvg 0.48` (opsional) | shaping Arab/CJK/Indic, line-break UAX#14, ikon SVG | separuhnya sudah ada (`fontdb`/`ttf-parser`/`tiny-skia`) |
| 7 | **Engine Concat** | 24 crate internal (`concat-core`, `concat-doc`, `concat-media`, `concat-render`, `concat-export`, `concat-effects`, `concat-host`, `concat-worker`, `concat-sched`, `concat-footage`, `concat-speech`, `concat-text`, `concat-vision`, `concat-infer`, `concat-import`, `concat-log`, `concat-api`, `concat-server`, `concat-mcp`, `concat-cli`, `concat-mobile`, `concat-stretch`, `concat-corpus`, `concat`) | seluruh logika editor | yang mandiri di-vendor per fase (§4.1); sisanya konsep/tidak dipakai |
| 8 | **API/MCP server** | `concat-api` (schema via `schemars`), `concat-server` (JSON-RPC TCP/unix + `getrandom`), `concat-mcp` (stdio) | kontrol editor dari skrip/agen | kawai punya supervisor/tools sendiri; adapter opsional |
| 9 | **UI desktop** | `slint 1.19` (+`slint-build`), `i-slint-*`, `skia-safe`, `winit 0.30`, `wayland-*`, `rfd 0.17`, `opener`, `arboard`, `dirs 6` | window editor | **tidak diadopsi** — kawai tetap React + Tauri |

### 1.3 Ketidakcocokan arsitektur (wajib dipatuhi)

- **UI**: Concat = aplikasi Slint mandiri; kawai = Tauri + React. Hanya engine
  yang diadopsi, UI timeline dibangun di React.
- **Invariant kawai**:
  - `logic.rs` pure; operasi stream memakai `#[serde(tag = "type")]`,
    `StreamRegistry` + `CancellationToken`, dua wrapper (`commands.rs` +
    `web.rs`), event terminator `finished`/`error`.
  - Setiap tier platform = feature Cargo + predicate **runtime**
    `supported()` (`!cfg!(feature = "web")` dst.) karena `release-android`
    mewarisi `release-desktop` dan satu build bisa membawa `desktop` + `web`.
  - `web` (`--no-default-features --features web`) hanya `office + graph` —
    dependency GPU/FFmpeg/omni tidak boleh bocor ke `kawai-web`.
  - **Tanpa sidecar.** Android tidak boleh menjalankan proses dari writable
    storage (W^X sejak Android 10), jadi arsitektur edit tidak boleh berupa
    subprocess: `media-codec` menaut FFmpeg **in-process**
    (`ffmpeg-the-third`), persis seperti `concat-media` — di Android ia memakai
    arsip FFmpeg **statis** hasil `scripts/ffmpeg/build-android.sh` (LGPL 8.1.4,
    PIC, API 26, MediaCodec JNI aktif, 16 KB pages). Satu-satunya jalur codec
    adalah `media-codec` in-process: `logic/media_edit.rs` dan lane
    storyboard/video (`logic/video_encode.rs`) memanggilnya langsung di kedua
    platform; tidak ada script atau binary sidecar FFmpeg di repo.
  - Aturan mesin: jangan jalankan build berat lokal; verifikasi via CI.
- **Concurrency**: engine Concat sinkron/blocking dengan thread pool sendiri
  (`concat-sched`, `concat-worker`); kawai memakai `tokio` + `spawn_blocking`
  + registry stream. Integrasi = bungkus di `logic` async kawai, jangan
  pindahkan scheduler Concat.
- **Toolchain**: Concat pin Rust **1.95 / edition 2024**
  (`concat/src/rust-toolchain.toml`); kawai edition 2021 dan CI memakai
  `dtolnay/rust-toolchain@stable` (≥1.95 hari ini). Edition berlaku per-crate:
  crate Concat yang di-vendor tetap `edition = "2024"` seperti
  `crates/vendor/omp-edit`, sehingga build campuran edition 2021 + 2024
  berjalan normal. Turunkan edition ke 2021 hanya bila ada target yang
  terkunci < 1.95 — dan itu bukan mekanis (temporary scope `if let`,
  RPIT capture, `static mut`).

### 1.4 Biaya dependency per cluster (closure `Cargo.lock`)

Dihitung dari closure dependency di `concat/src/Cargo.lock` dikurangi crate
yang sudah ada di lock kawai (`src-tauri`, `crates`, `kawai-web`, `local-llm`,
`kawai-embedding`, `kawai-tools`). Angka **tidak** aditif (closure saling
tumpang-tindih), tapi menunjukkan biaya marginal tiap cluster:

| Root crate Concat | Closure total | **Baru bagi kawai** | Putusan |
|---|---:|---:|---|
| `ffmpeg-the-third` | 40 | **3** | murah — wajib Fase 1 |
| `ort` | 132 | **0** | **tidak dipakai** — ONNX Runtime ditolak (§7.1) |
| `whisper-rs` | 43 | **0** | **tidak dipakai** — STT lewat LiteRT-LM Omni (§7.1) |
| `concat-doc` | 77 | **4** | murah — kandidat vendor |
| `rustybuzz` | 17 | **4** | murah — Fase 4 |
| `realfft` | 10 | **4** | murah — Fase 3 (STFT isolasi suara) |
| `concat-text` | 45 | **5** | murah |
| `concat-vision` | 173 | **9** | tanpa `infer`: tanpa ort; model Fase 3 lewat MNN |
| `tokenizers` | 94 | **12** | tidak perlu (hanya jalur Parakeet/ORT) |
| `cpal` | 108 | **10** | ✅ Fase 4b (`voiceover`, desktop) |
| `concat-media` | 129 | **16** | sedang (tarik ffmpeg) |
| `uniffi` | 90 | **20** | **tolak** (mobile shell Concat) |
| `wgpu` | 154 | **35** | ✅ Fase 5 — graph `media-compose` (release-desktop) |
| `winit` | 202 | **37** | **tolak** (UI Slint) |
| `concat-render` | 277 | **48** | ✅ Fase 5 — di-vendor |
| `concat-host` | 382 | **82** | adopsi konsep, bukan crate |
| `concat-speech` | 426 | **102** | **tidak** — monolitik; STT lewat Omni, TTS tetap Supertonic |
| `concat-api/server/mcp` | ~428 | **103–105** | opsional, akhir |
| `slint` | 522 | **173** | **tolak** — pakai React/Tauri |

Kesimpulan biaya: cluster terpenting justru paling murah (`ffmpeg-the-third`
+3, `rustybuzz` +4, `concat-doc` +4), dan STT tidak menambah crate baru sama
sekali karena berjalan di engine yang sudah ditaut. Yang mahal adalah UI Slint
(+173), host/API/MCP (±100 tiap satu, karena menarik wgpu/ort/slint sekaligus),
wgpu (+35), uniffi (+20), tokenizers/cpal (+12).

---

## 2. Peta fitur Concat → kondisi kawai

| Fitur | Status kawai | Fase |
|---|---|---|
| Multi-track timeline, undo, project file | ✅ (`media_compose` — dokumen concat-doc, desktop release) | 5 |
| Trim/split/merge/ripple, speed ramp | ✅ (`media_edit`, desktop) | 1 |
| Transisi/efek (100+ shader) | ✅ ketiga rantai di panel Timeline (`media_compose_effects` + `setClipEffects` / `setClipTransition` / `setClipAudioFilters`, 158 paket `concat-effects` + kontrol warna/roda/kurva) | 5 |
| Auto-caption (Qwen3-ASR via LiteRT-LM Omni) | ✅ (`media_caption`, desktop release) | 2 |
| Voice isolation, enhance/upscale, denoise | ✅ (`media_isolate`, `media_enhance`, `media_denoise` memakai `concat.denoise` / `afftdn`; DeepFilterNet MNN tetap terbuka) | 3 |
| Background removal / chroma key / mask | ✅ (`media_cutout` selfie, `media_chroma_key` port CPU `concat.chroma-key`, efek Chroma Key di Timeline) | 3 |
| TTS multi-voice | ✅ (`speech_synthesize`, Supertonic MNN) | — |
| Title/shape RTL/CJK | ✅ (`media_title`) | 4 |
| Export H.264/AAC MP4 | ✅ (`media_edit` + lane storyboard/video) | 1 |
| Record voiceover | ✅ (`media_voiceover`, `cpal` → WAV mono di Library) | 4 |
| MCP/JSON-RPC API | ⚠️ agent tools/supervisor, bukan MCP editor | 6 (opsional) |

---

## 3. Fase implementasi

### Fase 1 — Operasi edit di lane Generator (FFmpeg in-process)
**Tujuan:** trim, split, concat, speed, gabung audio, export multi-klip
berbasis file Library.

- **Vendor crate Concat** sebagai salinan `crates/vendor/concat-*` (pola
  `omp-*`; §4.1–§4.2): `concat-media` + `concat-core` + `concat-stretch`
  sebagai dasar crate baru `crates/engines/media-codec`; manifest di-inline ke
  workspace kawai (edition tetap 2024). `ffmpeg-the-third 6`, `resvg 0.48`,
  dan `ndk` masuk transitif — **bukan** dependency langsung workspace.
  `media-codec` adalah satu-satunya batas FFmpeg; `logic/*` tidak menyentuh
  FFmpeg.
- Di-gate fitur Cargo `media-edit` yang masuk `release-desktop`,
  `release-android`, `release-android-play`, dan daftar dev; **tidak** masuk
  `web` maupun `catalog-seed`. `supported()` =
  `cfg!(all(feature = "media-edit", not(feature = "web"), not(target_os =
  "ios")))`.
- `logic/media_edit.rs` memanggil `media-codec` (probe, decode, filter graph
  trim/split/concat/volume/speed + sound layer di atas campuran (`AudioBus`),
  re-encode, atau mix audio-only ke WAV lewat `mix_audio`) — **in-process,
  tanpa spawn proses**. Lane storyboard/video memakai seam yang sama lewat
  `logic/video_encode.rs` (stills, `Segment::Frames` untuk shot bergerak,
  narration WAV sebagai `AudioOverlay`, progress per frame + pembatalan);
  desktop dan Android sama-sama memakai `media_codec`. Tidak ada dua backend FFmpeg.
- Op agent baru `media_edit` (flat envelope `media_edit`, `kind`-tagged),
  didaftarkan ke `builtin.generator`; tidak confirmation-gated (lokal, gratis).
- Backend FFmpeg di `media-codec` digerbangi **fitur** (`media-edit`), bukan
  `cfg(target_os = "android")`, sehingga satu seam melayani desktop dan Android:
  `scripts/ffmpeg/build-android.sh` menghasilkan prefix statis arm64
  (FFmpeg 8.1.4 LGPL, PIC, API 26, `--enable-jni --enable-mediacodec`,
  `-Wl,-z,max-page-size=16384`), `scripts/ffmpeg/export-android-env.sh`
  mengekspor `FFMPEG_DIR` + `BINDGEN_EXTRA_CLANG_ARGS_<target>`, dan
  `media-edit` masuk `release-android` dengan `supported()` terbuka untuk
  Android. Tidak ada `.so` runtime tambahan — arsip tertaut ke `libkawai_lib.so`.
- UI: form edit sederhana di panel Generator + view registry
  (`tool-views` + `tool-renderers`, gated `registry-coverage.test.ts`).
- Verifikasi: unit test filter graph + smoke `media_edit_smoke`
  (file fixture → trim → concat → MP4, durasi terukur), `cargo check`
  default / `--features web` (tetap lean) / Android check (bila shared
  berubah).

**Risiko:** build C FFmpeg 7 di macOS/Linux/Windows CI; aturan AGENTS.md
melarang build berat lokal — semua verifikasi FFmpeg via CI.

**Status: ✅ selesai (slice desktop; Android menyusul lewat tukar FFmpeg statis 2026-12-25).** Vendor
`crates/vendor/concat-{core,stretch,media}` @ `08b59d7…` (+ `concat-text`,
Fase 4) lewat `scripts/concat-vendor.lock` + `scripts/concat-resync.sh`;
`crates/engines/media-codec` (FFmpeg in-process via `ffmpeg-the-third`,
**tanpa** `std::process::Command`) adalah satu-satunya batas FFmpeg.
`logic/media_edit.rs` + `media_edit_tools.rs` (envelope `media_edit`) dan lane
storyboard/video desktop (`logic/video_encode.rs`) memakainya; fitur
`media-edit` masuk `release-desktop` + `catalog-seed` + dev, **tidak**
`release-android`/`web`; `logic::media_edit::supported()` desktop-only.
Packaging desktop selesai: `scripts/ffmpeg/{fetch-shared,stage-runtime}.sh`
menyiapkan runtime per platform dan menulis `ffmpeg-runtime/bundle.json` yang
di-merge sebagai `--config` kedua (macOS `Contents/Frameworks`, Linux
`/usr/lib`, Windows resources di samping exe). Bukti: `media_edit_smoke` di
`media-smoke`, `video_smoke` (probe MP4 via `media_codec::probe`), gate compile
`--features media-edit` di `linux-check`/`macos-smoke`/`windows-smoke`; Android
memakai prefix statis yang sama lewat `media-codec` (`scripts/ffmpeg/build-android.sh`,
§7.1).

### Fase 2 — Captions (STT on-device, LiteRT-LM Omni)

**Keputusan: reuse engine yang sudah ditaut, bukan runtime baru.** STT berjalan
di **LiteRT-LM Omni** (`omni/` di vendor tree LiteRT-LM yang sudah kita bangun
untuk fitur `litert`) — bukan `whisper-rs`, bukan `ort`. Tidak ada crate
inferensi baru dan tidak ada toolchain C/CMake baru: `.so` omni di-build dari
graph bazel LiteRT-LM yang sama.

- **Model:** `qwen3_asr_0.6b_5s_i8.litertlm` (960 MB INT8, 30 bahasa + 22
  dialek Tionghoa, termasuk `id`); model card ada di vendor tree:
  `cognee-litert-lm/vendor/LiteRT-LM/omni/docs/Qwen3-ASR-0.6B.README.md`.
  Fallback perangkat RAM kecil: `moonshine-tiny` / `whisper-tiny` (~30–42 MB)
  di antarmuka omni yang sama.
- **Audio panjang didukung.** "5s" adalah jendela encoder, bukan batas input:
  sliding window dengan `overlap_ratio` 0,4–0,75 (stride 2,5–3,0 s) +
  `TextMergerType::LEVENSHTEIN` menyambung seam antar jendela.
- **Seam baru — ini pekerjaan sebenarnya.** `cognee-litert-lm` mem-bind **C
  API** (`//c:litert-lm`), dan `c/` **tidak punya entry point STT**. Omni
  adalah antarmuka C++ (`OmniEngine`/`OmniSession`) dengan target bazel
  sendiri, dan `omni/BUILD` belum punya `cc_shared_library`. Jadi:
  1. target shim C (atau `cc_shared_library` + header C) untuk
     `//omni:omni_engine` + `//omni/speech2text:qwen3_asr`, di fork LiteRT-LM;
  2. `.so` untuk macOS **dan** android_arm64 (`--config=android_arm64`),
     staging lewat `scripts/bundle-litert-dylibs.sh` /
     `scripts/stage-litert-android.sh`;
  3. binding Rust baru (modul `omni` di `cognee-litert-lm` atau crate
     `litert-omni`): push `AudioInputMetadata` + chunk PCM, pull
     `TextOutput` (`confirmed_text`/`unconfirmed_text`);
  4. `logic/media_caption.rs` + op `media_caption` (envelope `media_captions`:
     segmen `{start,end,text}`), tool di `builtin.generator`, impor SRT/VTT ke
     office Library.
- **Model store:** pola yang ada (`kawai-http-client`, sha256, cache
  `<data_root>/models`, mirror + fallback upstream) — dikonsolidasi jadi
  `model-store` saat consumer kedua muncul (§5.3).
- **Gate:** fitur `captions` + predicate runtime `!cfg!(feature = "web")`.
  Android membawa engine yang sama (omni dibangun untuk android_arm64), jadi
  tidak ada sidecar dan tidak ada asimetri platform.
- **Batas yang diketahui:** `Speech2TextSessionConfig` hanya punya
  `overlap_ratio`, `text_merger_type`, `language` — **tidak ada hotwords /
  system context**. Bias istilah proyek/kode alfanumerik = post-processing di
  sisi kawai (collapse pengulangan beruntun; seam antar jendela sudah
  ditangani engine).

**Status: ✅ selesai (2026-12-20, slice desktop).** Shim C ada di fork
(`omni/c/`, target `//omni/c:litert-omni`, ABI `litert_omni_asr_run` dengan
progress callback yang sekaligus jadi jalur batal); Rust mem-*dlopen* dylib
saat runtime (`local_llm::omni`, fitur `omni` di `cognee-litert-lm`, tanpa
dependency link-time — dylib yang tidak ter-staging hanya mematikan lane,
bukan mematikan app). Op `media_caption` (streaming, Tauri-only) mengunduh
bundel 915 MB saat pemakaian pertama, mengalirkan partial per jendela, dan
membawa `timingsEstimated: true` — seam mengembalikan teks polos, jadi segmen
SRT dialokasikan proporsional terhadap durasi. SRT (+ VTT opsional) masuk
office Library (`srt`/`vtt`). Tool + view di kedua registry (coverage-gated);
section Captions di panel Generator. `captions` masuk `release-desktop` dan
`release-android` / `release-android-play` — TIDAK di set dev (shim omni butuh
bazel). Android memakai engine yang sama: `release-android.yml` membangun
`//omni/c:litert-omni` untuk arm64 dan `scripts/stage-litert-android.sh`
menaruhnya di jniLibs. Bukti: `omni-spike.yml` (dispatch manual)
membangun shim, menjalankan matriks ukur, lalu `media_caption_smoke`
(fixture → transkrip → SRT) end-to-end.
- **Spike sebelum coding (§8.3 #2):** build + run + pengukuran terdokumentasi
  di [PLAN-omni-spike.md](PLAN-omni-spike.md) (fixture dan klip uji sudah siap).

### Fase 3 — Vision AI (MNN, tanpa ONNX Runtime)

- **Vendor `concat-vision` TANPA fitur `infer`.** Fitur itu satu-satunya yang
  menarik `ort`, dan modul di baliknya (`brush`, `faces`, `runtime`,
  `segment`) adalah tempat model dijalankan. Yang tetap terpakai — `apply`,
  `mask`, `strokes`, `store`, `compact`, `stabilize` (tanpa `int8`, yang
  khusus ORT) — kompilasi tanpa
  ort. `concat-infer` tidak di-vendor: API-nya `&ort::Session` dan
  `ort::inputs!`, tidak ada titik tukar backend.
- **Model berjalan di MNN** — runtime yang sudah ada di kawai
  (`rust-paddle-ocr`, `crates/foundation/vision`, Supertonic). Seam-nya milik
  kawai, bukan `concat-infer`. Binding MNN generik sudah ada di
  `rust-paddle-ocr/src/mnn/mod.rs` (`ocr_rs::mnn`): `InferenceEngine`
  (`run`/`run_dynamic_raw`), `MultiSession` (named multi-input via
  `set_input`, `output_f32`, resize saat shape berubah), `SharedRuntime`,
  `SessionPool`, `InferenceConfig` (threads/precision/backend CPU·Metal·
  OpenCL·OpenGL·Vulkan·CoreML·CUDA, gpu memory). Tidak perlu binding C++ baru.
- **Pemetaan port modul `concat-vision` (`infer`) → seam MNN:**

  | Modul | LOC | Model / isi | Port |
  |---|---:|---|---|
  | `runtime.rs` | 237 | `ort::Session`, `Input`/`Output`, EP + fallback CPU | ganti jadi adapter MNN (`MultiSession`/`InferenceEngine` + `SharedRuntime`); `Input` f32/i64 → catatan `MultiInput` saat ini hanya `F32`/`I32` (SlimSAM point labels `i64` → cast atau tambah varian I64) |
  | `segment.rs` | 310 | selfie-segmentation 256² (baked), RVM MobileNetV3 (state recurrent), ISNet 1024² | panggilan model → MNN; pre/post-processing tetap |
  | `brush.rs` | 381 | SlimSAM encoder + decoder (embedding, point prompts) | encoder/decoder → `MultiSession` (multi-input) |
  | `faces.rs` | 343 | BlazeFace 192² (baked) | fixed shape, paling sederhana |
  | `enhance.rs` | 928 | Real-ESRGAN per tile; trait `WindowRunner` sudah ada | satu impl `WindowRunner` untuk MNN; `Enhancer::load` baca `.mnn` |
  | `int8.rs` | 417 | rewrite graph ONNX `MatMulNBits` khusus ORT | **drop** — kuantisasi MNN lewat `MNNConvert`, bukan rewrite ONNX |
  | `onnx.rs` / `models.rs` | 237 / 180 | probe versi ORT (Intel Mac) / tabel ONNX | `onnx.rs` tidak relevan; `models.rs` → `model-store` kawai; dua model baked (`selfie-segmentation.onnx`, `faces.onnx`) dikonversi + `include_bytes!` ulang |

  Catatan feature: `concat-host` mengunci `concat-vision` dengan
  `features = ["infer"]` tanpa gate (dan `concat-mobile` menariknya) — alasan
  `android-native` selalu membawa ORT; host tidak di-vendor, dan workspace
  kawai tidak boleh punya crate yang meng-enable `concat-vision/infer`.
- **Risiko sesungguhnya = pasokan model, bukan Rust.** RVM/ISNet/SlimSAM/
  Real-ESRGAN tersedia sebagai graf ONNX, sedangkan MNN memuat `.mnn` (hasil
  `MNNConvert`). Setiap model perlu konversi + validasi cakupan op + uji
  kualitas. Ini **spike terpisah sebelum fase dikomit**, dan hasilnya yang
  menentukan model mana yang layak. Cek juga backend GPU MNN pada prebuilt
  Android (`Backend::is_available()`); fallback CPU selalu ada.
- Ops: `media_cutout` (mask PNG/alpha), `media_enhance` (upscale),
  `media_isolate` (vokal/akompanimen WAV; `realfft` untuk STFT). Semua agent
  tools di `builtin.generator`, `produces() = ["fileId"]`.
- **Gate:** fitur `vision-ai` + `supported()` runtime; `web` tidak
  mengompilasi apa pun dari cluster ini.
- Catatan versi: `concat-vision` memakai `png 0.17` (kawai 0.18.1) — samakan ke
  0.18 atau biarkan Cargo memuat keduanya.

**Status: ✅ selesai (slice desktop, 2026-12-20) — dengan catatan: `concat-vision`
TIDAK di-vendor.** Tidak ada crate Concat di cluster ini; ketiga lane memanggil
seam MNN kawai langsung (`ocr_rs::mnn::InferenceEngine` / `run_dynamic_raw`)
dengan model `.mnn` yang di-pin di `src-tauri/tests/fixtures/` (sha256
diverifikasi tiap load): `media_cutout` (selfie-segmentation
`selfie-segmentation.mnn`), `media_enhance` (Real-ESRGAN
`realesr-general-x4v3.mnn`), `media_isolate` (Spleeter 2-stem
`spleeter-2stems-*.mnn` + `realfft` STFT). DSP-nya di-port dari
`concat-vision`/`concat-speech` ke seam kawai — jadi tabel port
`runtime/segment/brush/faces/enhance` di atas tidak dieksekusi sebagai vendoring.
Semua di `builtin.generator`, `produces() = ["fileId"]`, Tauri-only (tanpa web
route); gate fitur `vision-ai` (release-desktop saja) + `supported()` runtime.
Bukti: `media_cutout_smoke` / `media_enhance_smoke` / `media_isolate_smoke`.
- **Lane mandiri chroma key + denoise (✅ 2026-12-28):** `media_chroma_key`
  (CPU port parameter + matte/despill `concat.chroma-key`) dan `media_denoise`
  (rantai `afftdn` dari paket `concat.denoise` lewat `media-codec`), keduanya
  di `logic/media_fx.rs` + `media_fx_tools.rs` pada `builtin.generator`,
  fitur `media-fx` (release-desktop + dev), runtime-gated `supported()`,
  Tauri-only, view di kedua registry, bukti `media_fx_smoke`. DeepFilterNet
  (denoise berbasis model MNN) tetap terbuka.

### Fase 4 — Titles & text renderer
- **Vendor langsung `concat-text`** (standalone: hanya `fontdb 0.23`,
  `rustybuzz 0.20`, `ttf-parser 0.25`, `memmap2 0.9`, `unicode-bidi 0.3`,
  `unicode-linebreak 0.1`, `unicode-script 0.5`, `tiny-skia 0.12`, `png 0.18`
  — semuanya sudah ada di kawai atau +5 crate baru). Tidak ada dependensi
  crate Concat internal; salin ke `crates/vendor/concat-text`, manifest
  di-inline, edition tetap 2024.
- Bungkus tipis `crates/engines/media-title` di atas `vendor/concat-text`:
  shaping/layout/wrap UAX#14/raster PNG transparan, reuse font system office
  (fontdb). `<canvas>` kawai tidak perlu re-implement.
- Op `media_title` → PNG di office Library; opsi `record` voiceover
  (`cpal` input, Fase 4b) dengan envelope `media_voiceover`.
- UI: editor teks judul di panel Generator + preview PNG.

**Status: ✅ selesai (2026-12-21; Fase 4b voiceover 2026-12-25).**
`crates/vendor/concat-text` di-vendor (nol dependensi Concat internal),
`crates/engines/media-title` adalah seam tipis di atasnya (shaping/layout/wrap
UAX#14/bidi → PNG transparan via tiny-skia), `logic/media_title.rs` +
`media_title_tools.rs` (envelope `media_title`) di `builtin.generator`, Tauri-only
(tanpa web route). Fitur `title` masuk `release-desktop` saja; `supported()` =
`cfg!(all(feature = "title", not(feature = "web")))`. Bukti: `media_title_smoke`.
Fase 4b: `logic/voiceover.rs` + op streaming `media_voiceover` (`cpal 0.18`
input → downmix mono → WAV 16-bit lewat `logic::tts::pcm_to_wav` → Library
`ArtifactKind::Audio`), `media_voiceover_status` (gate + daftar perangkat),
panel `voiceover-generator.tsx` di lane video; fitur `voiceover` di
`release-desktop` + dev set, `supported()` = `cfg!(all(feature = "voiceover",
not(feature = "web")))`, Tauri-only tanpa web route / agent tool. `cancel_stream`
menghentikan rekaman dan tetap menyimpan sampel yang sudah tertangkap. Bukti:
`media_voiceover_smoke` (status, penolakan validasi, rekaman nyata 1 dtk → WAV
RIFF di Library) + 3 unit test.

### Fase 5 — GPU compositor & timeline

**Status: 🚧 wiring lengkap (2026-12-24); bukti end-to-end =
`media_compose_smoke`.** Scope NLE penuh (§7.2 #1). UI efek visual sudah
terhubung: `media_compose_effects` mengekspos 158 paket dari
`Catalogue::builtin()` beserta knobnya, tiga edit menulis tiga rantai lewat
`UpdateClip` (validasi kind paket + clamp knob ke rentang manifest, id efek
dipertahankan): `setClipEffects` → `item.effects` (47 `effect` + 57 `filter`),
`setClipTransition` → `item.cut_in` (29 `transition` + durasi 0.05–10 dtk),
`setClipAudioFilters` → `item.filters` (25 `audio`). `ProjectInfo.clips`
mengembalikan ketiga rantai itu ke panel untuk toggle/urutan/slider, kontrol
warna/roda/kurva, dan durasi transisi.

- **Vendor** di `crates/vendor/concat-*` (manifest milik kawai, edition 2024,
  resync `scripts/concat-resync.sh`): `concat-doc` (model project, transaksi,
  undo), `concat-render` (compositor wgpu/naga), `concat-effects` (manifest
  efek WGSL), `concat-export` (preview frame + render MP4), `concat-log`, dan
  `concat-vision` tanpa `infer` (ditarik `concat-export` secara tak bersyarat).
  Dep baru di graph: `wgpu 30`, `naga 30`, `pollster`, `ash`/`objc2-metal`/
  `windows` (target-gated). Patch: `png 0.18` di manifest `concat-vision` +
  satu baris `mask.rs` (`patches/concat/concat-vision/src/mask.rs.patch`);
  patch memori Vulkan `wgpu-hal` upstream di-skip (crates.io `wgpu-hal`
  tidak memerlukannya di graph kawai). `cpal` dipakai di Fase 4b untuk input
  voiceover; audio preview tetap lewat `<audio>` React.
- `crates/engines/media-compose` = seam stateless **text-in/text-out** di atas
  vendor: `create`/`inspect`/`apply` (teks dokumen JOSS = proyek; edit
  bertag `op` camelCase: addMedia/addClip/addClipAtFirstFree/moveClips/
  trimClip/splitClips/removeClips/setClipSpeed/setClipTransform/…), satu
  frame preview RGBA (`preview_frame`), dan render MP4 (`render` dengan
  `Reporter{progress,cancel}`). `concat-host` tidak di-vendor — glue-nya
  ditulis ulang di sini (referensi: `concat-host/src/media.rs`).
- `src-tauri/src/logic/media_compose.rs` = lane kawai (`media-compose`,
  `release-desktop` saja): RPC `media_compose_status` (gate + codec + flag
  CPU-preview), `media_compose_create`, `media_compose_inspect`,
  `media_compose_apply`, `media_compose_add_media` (fileId Library → path
  server-side), `media_compose_preview_frame` (RGBA base64,
  `spawn_blocking`), dan streaming `media_compose_render` (progress via
  `StreamRegistry`; token → poller task → `AtomicBool` render loop, jadi
  `cancel_stream` berhenti di frame berikut; MP4 hasil juga diimpor ke
  Library). Tauri-only tanpa web route — dua wrapper sengaja putus, pola
  `media_edit`.
- Preview layer di React:
  `frontend/src/features/generator/compose-generator.tsx` (section
  collapsible di lane video, desktop-gated): buat proyek, tambah media
  Library (`addClipAtFirstFree`), kanvas RGBA
  `media_compose_preview_frame` dengan scrub + play rAF, audio sync lewat
  `<audio>` (bytes Library `office_read_file`), ekspor `media_compose_render`
  dengan progress live + stop; hasil ditampilkan via view registry
  `media-edit.tsx` (`<video>` inline). Strip linimasa di bawah kanvas adalah
  permukaan edit: drag badan klip untuk memindah (antar-lane juga, op
  `moveClips`), drag tepi untuk trim (`trimClip`, dibatasi awal timeline,
  awal/ujung sumber lewat `ClipInfo.sourceIn`/`speed`, dan panjang minimum
  — matematika murni di `compose-timeline.ts` + test-nya), klik
  ruler/track kosong untuk seek, dan inspector klip memecah di playhead
  (`splitClips`), mengeset kecepatan (`setClipSpeed`, 1/16–16×, ramp
  berkunci tetap ditandai) dan penempatan gambar (`setClipTransform`,
  rentang yang dipegang dokumen). Setiap gestur meng-commit SATU op edit
  saat pointer-up; `ClipInfo` membawa `speed`/`sourceIn`/`transform` agar
  inspector menampilkan nilai berjalan; daftar klip tetap ada untuk
  pilih + hapus (ripple). Keyframe penempatan gambar terpasang (✅):
  `setClipKey`/`clearClipKey`/`clearClipKeys` pada lima angka gambar
  (offsetX/offsetY/scale/rotation/opacity), `at` wire = waktu jendela
  (0 = awal klip) dan seam mengonversinya ke content time lewat offset
  item, jadi key ikut trim/move/split; diamond di samping tiap field
  menanam/mengangkat key di playhead, daftar key melompat/menghapus,
  dan blok klip di strip menampilkan marker diamond (`ClipKeyInfo.at`
  relatif-jendela; key di luar jendela tidak dilaporkan). Ease selalu
  LINEAR; volume/stretch belum diberi permukaan.
- Gate keras: `supported()` =
  `cfg!(all(feature = "media-compose", not(feature = "web")))`; fitur hanya
  di `release-desktop` — `release-android` dan kedua shape web tidak
  mengompilasi graph wgpu; bila masuk Android, gate-nya tetap `cargo ndk check`
  + uji perangkat.

### Fase 6 — API/MCP (opsional)

**Status: ❌ belum dimulai** (opsional; butuh keputusan user).

- Bila editor perlu dikendalikan agen eksternal: adapter tipis di atas
  `logic` kawai (bukan `concat-server`), atau `concat-mcp` bila memakai
  engine Concat langsung. Tidak menyentuh UI.

---

## 4. Alternatif integrasi (untuk dicatat)

| Opsi | Deskripsi | Pro | Kontra |
|---|---|---|---|
| **A. Vendor crate terpilih** | Ambil `concat-core/doc/media/render/export/effects/sched` sebagai crate vendored; tulis ulang host di `logic/` | Paling bersih mengikuti arsitektur kawai | ±40–60% LOC Concat (Slint, mobile, MCP) terbuang; sinkronisasi upstream |
| **B. Sidecar `concat-cli serve`** | Jalankan engine Concat sebagai proses lokal, kendali via JSON-RPC (`concat-server`) | Prototipe cepat | Desktop-only; Android tidak bisa (aturan no-sidecar-writable); binary besar |
| **C. Incremental (rekomendasi)** | Fase 1–4 di atas; vendor crate Concat internal yang mandiri (mis. `concat-media`, `concat-text`, `concat-vision`) dan tulis seam tipis di `logic/` | Ringan, per-fase terverifikasi, mematuhi semua invariant; tidak menulis ulang codec/shaping | Tidak langsung dapat timeline/preview GPU |

### 4.1 Crate Concat yang dipakai langsung (vendored) vs tidak

Jawaban eksplisit: **ya, sebagian** — bukan engine Concat utuh, bukan pula
nol. Vendor dibatasi ke crate yang mandiri (dependensi internal sedikit/nol)
dan sesuai fase; sisanya konsep atau tidak dipakai.

| Crate Concat | LOC Rust | Dependensi internal | Dipakai langsung? | Fase / alasan |
|---|---:|---|---|---|
| `concat-text` | 8.320 | — (nol) | ✅ **vendor** | Fase 4 — shaping/wrap/raster; `fontdb`/`ttf-parser`/`tiny-skia`/`png` sudah ada |
| `concat-media` | 19.249 | `concat-core`, `concat-stretch` | ✅ **vendor** | Fase 1 — satu-satunya crate yang tahu FFmpeg; Decoder/Encoder/probe/hardware/peaks/samples/svg/AAC Android |
| `concat-core` | 5.889 | std-only | ✅ **vendor** | ikut `concat-media`/`concat-vision`/`concat-doc` (`Frame`, `Rational`, `FrameRate`, `Halt`) |
| `concat-stretch` | 727 | build `cc` (Bungee C++20 + PFFFT) | ✅ **vendor** | ditarik `concat-media` — speed change tanpa ubah pitch |
| `concat-vision` | 7.123 | `concat-core`, `concat-doc`; `ort` opsional (`infer`) | ✅ **vendor, tanpa `infer`** | Fase 3 — mask/stroke/apply/compact/stabilize; modul model (`segment`/`brush`/`faces`/`runtime`/`enhance`) di-port ke `ocr_rs::mnn` (tabel Fase 3); `int8.rs` di-drop; `png 0.17` vs 0.18 kawai |
| `concat-infer` | 348 | `concat-vision` (`infer`), `ort` | ❌ **tidak** | API-nya `&ort::Session` + `ort::inputs!` — tidak ada titik tukar backend. Perannya diganti seam inferensi MNN kawai di atas `ocr_rs::mnn` (§1.2 #3, Fase 3) |
| `concat-doc` | 23.086 | — (`serde`, `rustix` macOS) | ✅ **vendor** | Fase 5 — model project/timeline, transaksi, undo (standalone) |
| `concat-render` | 13.547 | `concat-core`/`concat-doc` | ✅ **vendor** | Fase 5 — compositor GPU (wgpu/naga) di balik fitur `media-compose` |
| `concat-effects` | 8.244 | manifest efek WGSL | ✅ **vendor** | Fase 5 — ikut render |
| `concat-export` | 9.089 | `concat-log`, `concat-vision` | ✅ **vendor** | Fase 5 — preview frame + render MP4 |
| `concat-import`, `concat-footage` | 3.299 / 8.668 | `concat-core`/`doc` | ❌ | auto-edit/beat/impor — ikut timeline; kawai impor lewat office store |
| `concat-speech` | 17.824 | `concat-host`, `worker`, `media`, `log`, `core`, `vision`, `infer` | ❌ **tidak** | monolitik + host; STT lewat LiteRT-LM Omni (Fase 2), TTS tetap Supertonic MNN |
| `concat-sched`, `concat-worker` | 3.917 / 1.158 | `worker` → `concat-core` | ❌ konsep | tokio `spawn_blocking` + cancel/registry kawai |
| `concat-host` | 30.686 | seluruh app + `ureq 2`, `cpal` | ❌ **tidak** | app host/state Slint; kawai punya `kawai-http-client` + Tauri |
| `concat-api`, `concat-server`, `concat-mcp`, `concat-cli` | 9.811 / 2.782 / 3.309 / 668 | app/engine | ❌ (Fase 6 opsional) | kawai punya tool registry/agent; adapter tipis bila perlu |
| `concat-mobile` | 3.345 | `uniffi`, `ndk`, `jni` | ❌ **tolak** | kawai Tauri Android + JNI native |
| `concat-log` | 2.696 | — | ✅ **vendor** | ikut `concat-render`/`concat-export` (logging internal engine; Loki kawai tetap terpisah) |
| `concat-corpus` | 7.413 | — | ❌ **tolak** | fixture test upstream |
| `concat` (app + Slint UI) | — | `slint`, `winit`, `skia-safe` | ❌ **tolak** | UI tetap React + Tauri |

Mekanik vendor untuk baris ✅: salin crate ke `crates/vendor/concat-*` dengan
manifest milik kawai — inline `version.workspace`/`deps.workspace`, hapus
`[lints] workspace`, arahkan `concat-*` sibling ke path vendored kawai, pakai
dependensi workspace kawai; jangan bawa manifest workspace Concat. Edition
tetap `2024` selama semua surface memakai toolchain ≥1.95 (pola
`crates/vendor/omp-*`). Versi yang sudah cocok dipertahankan (`image`,
`tiny-skia`, `fontdb`, `ttf-parser`, `png 0.18`, `memmap2`, `serde`, `half`).
Pin upstream (`concat` @ `08b59d72020972f5a4b31b2aa9c2ca268c5fdb25`,
`main`, package version `0.2.14`) dicatat di header provenance +
`scripts/concat-vendor.lock`, dengan resync script ala `omp-resync.sh`
(§4.3).

### 4.2 Copy-vendor vs submodule + path dep

**Putusan: copy-vendor** (pola `crates/vendor/omp-*`), bukan submodule.

| Aspek | Copy-vendor (`crates/vendor/concat-*`) | Submodule + path dep |
|---|---|---|
| Manifest | Milik kawai: `workspace = true` di-inline, `[lints]` dibuang, dep bisa diselaraskan (`png`, `resvg`, `ndk`), dep tak terpakai bisa dibuang | Milik upstream; terikat `[workspace.dependencies]`, `[workspace.lints]`, `rust-version = 1.95`, resolver 3 milik Concat |
| Patch kawai | Langsung di tree; terlihat di review/test | Harus lewat fork branch (`yudaprama/concat` `kawai/core`) atau wrapper crate — Cargo `[patch]` tidak berlaku untuk path dep |
| Footprint | Sepuluh crate di-vendor (≈98k LOC) di `crates/vendor/concat-*` | Seluruh repo: 24 crate / 269k LOC + 78 `.slint` (butuh sparse-checkout) |
| CI | Tidak berubah — job yang parse manifest sudah jalan | Setiap job yang build harus menambah `git submodule update --init concat` (dan akses repo `jub0t/concat`); `concat/` saat ini clone lokal, belum submodule kawai |
| Upstream sync | Eksplisit via lock + resync script (diff + re-apply header, `--check` di CI bila perlu) | Bump pointer 1 commit; tapi rawan drift versi manifest |
| Edition 2024 | Tetap 2024 (toolchain stable ≥1.95) atau bisa diturunkan per-crate bila perlu | Terpaksa 2024 + MSRV 1.95 |
| Kapan menang | Kode diadaptasi ke seam kawai (semua fase di sini) | Hanya bila ingin tracking upstream tanpa patch sama sekali, atau seluruh Concat menjadi fork jangka panjang (pola `crates/lonkero`, `crates/NeuroSploit`: own `.git`, workspace-excluded) |

### 4.3 Skrip resync (pola `omp-resync.sh`)

Kontrak sama dengan `crates/vendor/omp-*`: **vendor = upstream @ pin +
`patches/concat/<crate>/**`**, kecuali `Cargo.toml` yang milik kawai dan tidak
pernah ditimpa script.

- `scripts/concat-vendor.lock`: `CONCAT_REPO="https://github.com/jub0t/concat"`,
  `CONCAT_REF`/`CONCAT_SHA` = full SHA `08b59d7…` (repo Concat tidak bertag —
  pin selalu commit), label versi `0.2.14` dari workspace `Cargo.toml`.
- `scripts/concat-resync.sh` mode:
  - `--check` (default) — rebuild expected tree dari `git archive` pin +
    patch series, diff vs `crates/vendor/concat-*`; tanpa cargo, exit 1 saat
    drift.
  - `--ref <sha>` — bangun semua expected dulu (patch ditolak gagal sebelum
    tree diganti), salin, tulis ulang header provenance + lock; `--force` untuk
    tree kotor.
  - `--emit-patches` — diff tree vendor saat ini vs upstream (di luar
    `Cargo.toml`) → `patches/concat/<crate>/<file>.patch`.
  - `--manifests` — bandingkan key dependency manifest upstream vs manifest
    kawai (flag drift saat upstream menambah/menghapus dep).
- `--src` default ke checkout `./concat` (upstream = `src/crates/<crate>`),
  atau cache blobless di `~/.cache/kawai/concat` seperti omp.
- Peta crate: `concat-core`, `concat-stretch`, `concat-media`, `concat-text`,
  `concat-vision`, `concat-log`, `concat-doc`, `concat-render`,
  `concat-effects`, `concat-export` — masing-masing upstream
  `src/crates/<crate>`. `concat-infer`, `concat-host`, `concat-speech`,
  `concat-corpus`, `concat-mobile`, dan UI/API tetap tidak di-vendor (§4.1).
- Karena vendor tinggal di submodule `crates/` (`crates/vendor/concat-*`),
  resync menghasilkan dua commit: tree vendor di repo `crates`, patch + lock +
  skrip di repo kawai — sama seperti omp. Awalnya patch series untuk baris ✅
  bisa kosong (manifest saja sudah terpisah); begitu ada adaptasi kode
  (Android/seam), edit di vendor lalu `--emit-patches` agar `--check` hijau.

---

## 5. Efisiensi dependency & reuse antar lane

Prinsip: **jangan tambah dependency per fitur.** Kawai sudah punya 7 lane
generator 3D/2D yang semuanya bermuara ke `fileId` di office Library; jadikan
mereka *sumber frame* untuk video/edit, dan satukan primitif media yang
sekarang tersebar.

### 5.1 Satu pipeline frame: lane generator = sumber untuk video ✅

`src-tauri/src/logic/frame_source.rs` adalah satu registry `FrameSource`:
`classify_ext(fileId)` → `StillSource` (gambar dari lane mana pun, decode sekali
lewat `kawai-frame::RgbaFrame`), `VideoSource` (`media_codec::decode_video_frame_at`
lewat FFmpeg in-process), atau `MeshSource` (`pose`/`orbit` lewat Jolteon pada
desktop). `motion.rs` hanya validasi rentang + koordinasi sweep; `video.rs`
tidak perlu tahu engine sumbernya. Satu set `FrameTransform` (zoom/pan/rotate/
opacity, diinterpolasi per frame lewat `MotionTransform`) dan satu jalur
alpha-over `overlayFileId` (mis. hasil `media_title`) berlaku untuk semua
sumber sebelum penulisan frame PNG ke scratch. `kawai-frame` menyediakan
primitif RGBA + transform, `kawai-heavy` menjalankan sweep dengan cancel;
bukti end-to-end `frame_source_smoke`.

### 5.2 Tabel reuse: fitur Concat → pakai milik kawai

| Kebutuhan | Jangan adopsi | Pakai yang sudah ada |
|---|---|---|
| TTS multi-voice | `concat-speech` TTS + ort (Kokoro/Chatterbox/Pocket) | `speech_synthesize` + Supertonic MNN — satu TTS sudah cukup |
| STT / captions | `concat-speech` (`whisper-rs`, Parakeet via `ort`) | LiteRT-LM Omni yang sudah ditaut — `qwen3-asr-0.6b` (Indonesia resmi) + `moonshine-tiny` untuk RAM kecil; satu engine untuk desktop + Android, tanpa runtime baru |
| 3D/model generation | (Concat tidak punya) | `jolteon`, `sculta`, `clipen`, `hullyeah`, `caulker`, `rootcause`, `bonedry` |
| Document / timeline | `concat-doc` untuk lane generator; host/UI Slint | `StoryboardManifest` v2 (shots = klip) untuk lane Generator; `concat-doc` + `concat-core` di-vendor untuk transaksi/undo/timeline — seam `media-compose` + lane `logic/media_compose.rs` |
| Scheduler / worker / cancel | `concat-sched`, `concat-worker` | `tokio::spawn_blocking` + `CancellationToken` + `StreamRegistry` + `RunGuard`; bungkus jadi satu helper job |
| HTTP + downloader model | `concat-host` (ureq 2 + rustls/ring sendiri) | `kawai-http-client` (PQ TLS, reqwest 0.13) + pola `ensure_models` yang ada → jadikan satu `model-store` |
| Text raster/shaping | — (`concat-text` di-vendor, bukan ditulis ulang) | vendor `concat-text` di atas `tiny-skia 0.12`, `fontdb`, `ttf-parser` yang sudah ada (tambah `rustybuzz`/`unicode-*`) |
| Image decode / PNG | — | `image 0.25.10`, `png 0.18.1` — versi identik |
| Codec media | dua jalur berdampingan | satu `media-codec` (vendor `concat-media`, `ffmpeg-the-third` transitif) in-process melayani `media_edit`, lane storyboard/video, `knowledge/media.rs` (fitur `media-codec`), dan `media_denoise` di desktop dan Android (statis arm64 dengan MediaCodec JNI, tanpa sidecar); shell-out `ffmpeg` hanya fallback di build headless `media` |
| Transform + overlay frame | implementasi per lane | `kawai-frame::FrameTransform` + `logic/frame_source.rs`, satu jalur untuk gambar/video/mesh |
| OCR / vision | `concat-vision` + `concat-infer` (ort) | OCR tetap MNN (`rust-paddle-ocr`); vendor `concat-vision` **tanpa `infer`** untuk mask/stroke/apply, model matting/upscale lewat MNN |
| Preview / efek / UI | `slint`, `skia-safe`, `winit`, `wayland`, `arboard` | React + Tauri; `wgpu`/`naga` masuk via vendor `concat-render` (fitur `media-compose`, desktop) |
| API / MCP | `concat-api/server/mcp` | agent tool registry + supervisor kawai; wrapper tipis bila perlu |
| Android | `uniffi`, `concat-mobile` | Tauri Android + JNI; `KawaiHeadless.kt`, `KawaiForeground.kt` dan FFmpeg statis in-process lewat `media-codec` |

### 5.3 Konsolidasi (✅ 2026-12-28)

1. **`media-codec`** — satu crate pembungkus codec in-process (vendor
   `concat-media` + `concat-core` + `concat-stretch`, `ffmpeg-the-third`
   transitif, tanpa subprocess): `logic/video_encode.rs`, `logic/media_edit.rs`,
   `logic/media_fx.rs` (denoise), `logic/frame_source.rs` (video frame sample),
   dan `crates/engines/knowledge/src/media.rs` lewat fitur `media-codec` yang
   **tidak** di-enable shape web (shell-out `ffmpeg` tetap fallback di build
   headless `media`). API bersama: `decode_audio`, `decode_audio_wav_segments`,
   `decode_video_frame_jpegs`, `decode_video_frame_at`, `apply_audio_filter_to_file`.
2. **`model-store`** (`crates/foundation/model-store`) — satu manifest `ModelSpec`
   (id, file, repo, family, sha256 opsional) + cache `<data_root>/models` +
   download resumable `.part` → rename atomik; dipakai `logic/media_caption.rs`
   (`QWEN3_ASR_0_6B`). Model lain (`supertonic`, MNN, embedder) memakai resolver
   `kawai_paths::find_model` yang sama.
3. **`heavy` job helper** (`crates/foundation/heavy`) — `run(token, budget, job)`
   dengan predikat cancel yang dipoll di blocking pool + `Budget`; dipakai
   `logic/frame_source.rs`, `logic/media_fx.rs`.
4. **`frame` primitives** (`crates/foundation/frame`) — `RgbaFrame` +
   `FrameTransform` (zoom/pan/rotate/opacity) + alpha-over composite + PNG/JPEG;
   dipakai `frame_source.rs`, `media_fx.rs`, `media-codec`, `knowledge/media.rs`.
5. **`audio` primitives** (`crates/foundation/audio`) — `pcm_to_wav`,
   `encode_wav`, `decode_wav`, `split_wav_segments`; dipakai `logic::tts`,
   `media-codec`, `knowledge/media.rs`.

### 5.4 Aturan versi & runtime (hindari duplikasi)

- **Satu HTTP stack**: `reqwest 0.13` via `kawai-http-client`. Jangan bawa
  `ureq 2`/`rustls` milik `concat-host`; kawai sudah punya `ureq 3.4`.
- **Versi yang sudah cocok, pertahankan**: `image 0.25.10`, `png 0.18.1`
  (tolak `png 0.17` Concat), `tiny-skia 0.12.0`, `fontdb 0.23/0.24`,
  `ttf-parser 0.25.1`, `rustls 0.23`, `half 2.7.1`, `ndarray 0.17.2`,
  `memmap2 0.9.11`, `sha2 0.10`, `base64 0.22`, `ureq 3.4`. Jangan turunkan
  `rfd` ke 0.17 (kawai 0.18) dan jangan tambah `slint/winit/wayland`.
- **Satu runtime per job** (tabel keputusan):
  | Job | Runtime | Catatan |
  |---|---|---|
  | LLM + embedding | LiteRT-LM / EG2 | sudah ada |
  | STT / captions | LiteRT-LM **Omni** (`qwen3-asr-0.6b`, fallback `moonshine-tiny`) | engine yang sama dengan LLM; jalan di desktop + Android; tanpa crate/CMake baru |
  | OCR + TTS | MNN (`ocr-rs`, Supertonic) | sudah ada — **TTS baru tidak perlu** |
  | Matting, upscale, voice isolation | MNN | reuse runtime yang sudah ditaut; model dikonversi ke `.mnn` (spike Fase 3) |
  | ONNX Runtime (`ort`) | **tidak dipakai** | ditolak: runtime besar kedua berdampingan dengan LiteRT + MNN |
- **Feature gate tiap cluster** (`media-edit`, `captions`, `vision-ai`,
  `media-title`) + predicate `supported()` runtime; semuanya **tidak** masuk
  `web`. Toolchain: biarkan crate vendored pada edition 2024 (`omp-edit`
  sudah begitu) — turunkan ke 2021 hanya bila MSRV < 1.95 benar-benar
  dibutuhkan.

### 5.5 Tanpa sidecar — satu seam, backend in-process

Aturan arsitektur (bukan preferensi): **tidak ada subprocess di jalur edit.**
Android 10+ melarang eksekusi binary dari writable storage, jadi semua codec
ditaut in-process. `media-codec` adalah satu-satunya seam FFmpeg: desktop dan
Android menjalankan `media_edit` + lane storyboard/video in-process lewatnya.

| Backend `media-codec` | Platform | Isi |
|---|---|---|
| `FfmpegBackend` (vendor `concat-media`) | desktop dan Android (`media-edit` + storyboard/video; satu-satunya backend) | `ffmpeg-the-third` → libavformat/libavcodec/libavfilter/libswscale/libswresample in-process; filter graph, decode/encode, mux |

Konsekuensi yang harus dijaga:

- `media-codec` **tidak** memanggil `std::process::Command` dan tidak
  bergantung pada binary ffmpeg eksternal; FFmpeg ditaut in-process lewat
  `ffmpeg-the-third`. `scripts/ffmpeg/` hanya berisi provisioning + packaging
  runtime (`fetch-shared.sh` + `stage-runtime.sh` di desktop,
  `build-android.sh` + `export-android-env.sh` di Android); tidak ada
  binary/script sidecar.
- FFmpeg digerbangi fitur (`media-edit`), bukan `cfg(target_os)`; di Android
  `FFMPEG_DIR` menunjuk prefix hasil `scripts/ffmpeg/build-android.sh`
  (arsip statis PIC arm64, MediaCodec JNI, 16 KB pages), bukan `pkg-config` host.
- `web` tidak pernah menautnya (`--no-default-features --features web`).
- Satu jalur di kedua platform: `media_edit` dan lane storyboard/video
  (`logic/video_encode.rs`) memakai `media_codec` in-process; provisioning
  desktop ada di `scripts/ffmpeg/fetch-shared.sh` + `stage-runtime.sh`,
  Android di `scripts/ffmpeg/build-android.sh` (di-cache per hash skrip di
  `android-check`, `android-smoke`, `release-android-build.yml`).
- Gate Android: `cargo check -p media-codec` di host desktop (kode tidak boleh
  berisi `cfg(desktop)` yang menyembunyikan API) + `cargo ndk check` dengan
  prefix statis arm64 di CI.

### 5.6 Dampak ke fase

- **Fase 1**: `media-codec` (vendor `concat-media` + `concat-core` +
  `concat-stretch`) in-process melayani `media_edit`, lane storyboard/video,
  dan `knowledge/media.rs` (fitur `media-codec`, desktop/mobile; shell-out
  `tokio::process::Command` hanya di build headless `media`, §5.3).
- **Fase 2**: STT = LiteRT-LM Omni (`qwen3-asr-0.6b`, fallback `moonshine-tiny`)
  lewat seam C + `.so` omni baru (macOS + android_arm64); `concat-speech`
  tidak di-vendor, `whisper-rs`/`ort` tidak dipakai. Pakai `model-store` untuk
  bundle `.litertlm`.
- **Fase 3**: ✅ selesai TANPA `concat-vision` — seam MNN kawai langsung
  (`ocr_rs::mnn`) untuk matting/upscale/voice-isolation, model `.mnn` ter-pin
  di `src-tauri/tests/fixtures/`; TTS tetap Supertonic; chroma key + denoise
  mandiri memakai definisi `concat-effects` (`logic/media_fx.rs`).
- **Fase 4**: vendor `concat-text` langsung (nol dependensi internal) di atas
  `tiny-skia`/`fontdb` yang sudah ada; reusable ke office.
- **Fase 5**: ✅ terpasang — sepuluh crate tambahan di-vendor (termasuk
  `concat-log` + `concat-vision` tanpa `infer`), seam `media-compose` + lane
  `logic/media_compose.rs` + panel React terpasang; `wgpu`/`naga` masuk graph
  via `concat-render`; Fase 4b memakai `cpal` untuk voiceover; `supported()`-gated,
  tidak masuk `kawai-web` dan tidak masuk `release-android`.

---

## 6. Checklist verifikasi per fase

- `cargo check` (default desktop) — axum tidak ikut
- `cargo check --features web` — `web` tetap lean, tanpa FFmpeg/omni/MNN-extra/wgpu;
  tidak ada `ort` di graph sama sekali (`cargo tree -i ort` kosong)
- `cargo check --features release-desktop,web` (kombinasi campuran)
- `cargo ndk -t arm64-v8a -P 24 check --features release-android` bila kode
  shared/Android berubah (alias ini memuat `media-edit`, jadi build Android
  menaut prefix FFmpeg statis lewat `FFMPEG_DIR`)
- **Gate tanpa sidecar**: `media-codec` tidak boleh memuat
  `std::process::Command`/`tokio::process` (grep di CI) maupun membaca binary
  ffmpeg eksternal; FFmpeg hanya lewat `ffmpeg-the-third` in-process
- **Android-buildable**: `media-codec` tidak menyembunyikan API di balik
  `cfg(desktop)`/`cfg(target_os = "macos")`; `cfg(target_os = "android")`
  hanya sah di kode platform codec (mis. `concat-media/src/audio/android_aac.rs`),
  bukan di seam `media-codec`
- `bun run build` + `bun run typecheck` untuk perubahan frontend
- smoke khusus: `media_edit_smoke`, `media_caption_smoke`,
  `media_cutout_smoke`, `media_title_smoke`, `media_compose_smoke`
- `registry-coverage.test.ts` untuk tiap view envelope baru
- CI matrix: FFmpeg 7 dev libs + Rust ≥1.95 di semua runner; build `.so`
  omni (bazel `//omni/...`, macOS + android_arm64) masuk cache CI yang sama
  dengan LiteRT-LM; build berat hanya di CI (aturan AGENTS.md).

## 7. Keputusan & pertanyaan terbuka

### 7.1 Sudah diputuskan

- **Reuse runtime yang sudah ditaut — tidak ada runtime inferensi baru.**
  ONNX Runtime ditolak (`ort`/`ort-sys` tidak masuk graph kawai; `concat-infer`
  tidak di-vendor — `concat-vision` di-vendor **tanpa** fitur `infer`-nya, dan
  Fase 3 memakai seam MNN kawai langsung). LLM +
  embedding tetap LiteRT-LM, OCR + TTS tetap MNN, **STT = LiteRT-LM Omni**
  (`qwen3_asr_0.6b_5s_i8.litertlm`, fallback `moonshine-tiny`/`whisper-tiny`
  untuk RAM kecil) — bukan `whisper-rs` (tanpa cmake/build C baru). Fase 3
  (matting/upscale/isolasi suara) lewat MNN.
- **Android = opsi A (FFmpeg statis in-process).** `scripts/ffmpeg/build-android.sh`
  membangun FFmpeg 8.1.4 LGPL (statis + PIC, API 26, `--enable-jni
  --enable-mediacodec`, tanpa program/doc/lib eksternal, `-Wl,-z,
  max-page-size=16384` untuk halaman 16 KB) → prefix `FFMPEG_DIR` arm64 di
  `.ffmpeg-android/<target>`; `scripts/ffmpeg/export-android-env.sh` mengekspor
  `FFMPEG_DIR`, NDK roots, `BINDGEN_EXTRA_CLANG_ARGS_<target>` dan `RUSTFLAGS`.
  Arsip tertaut ke `libkawai_lib.so` (tanpa `.so` runtime atau sidecar), dan
  `media-edit` masuk `release-android` / `release-android-play`. Paritas penuh
  (trim/split/concat/speed/filter/audio-mix) dari engine yang sama; encoding
  tetap memakai silicon ponsel lewat MediaCodec JNI. Prefix di-cache per hash
  skrip di `android-check`, `android-smoke`, `release-android-build.yml`;
  pantau delta ukuran APK di gate Android.

### 7.2 Keputusan (diputuskan 2026-12-24)

1. **Scope: NLE penuh.** Fase 5 (timeline + preview GPU) terpasang — vendor
   sepuluh crate, seam `media-compose`, lane `logic/media_compose.rs`, panel
   React (§3 Fase 5); Fase 6 opsional.
2. **Sumber model AI: HuggingFace langsung**, unduh on-demand (pola Concat);
   tanpa mirror di repo kawai.
3. **Toolchain: stable (≥1.95)**, crate vendored tetap `edition = "2024"`
   (pola `omp-*`); tidak ada target yang butuh MSRV < 1.95.
4. **Seam omni** — terjawab oleh Fase 2: header C tipis di fork LiteRT-LM
   (`omni/c/`, target `//omni/c:litert-omni`), bukan crate `cxx`, tanpa
   dependency baru; Rust mem-*dlopen* dylib saat runtime.
5. **Konsolidasi ditunda** sampai consumer kedua ada (§8); `media-codec` sudah
   masuk slice Fase 1.

---

## 8. Mulai dari mana: slice tipis Fase 1 dulu

Jawaban "apa dulu": **satu slice vertikal tipis Fase 1** yang membuktikan
risiko terbesar lebih dulu (vendoring + `concat-media` + FFmpeg 7 dev libs
terkompilasi di CI). Belum menyentuh STT/vision/text/wgpu, timeline, Android
FFmpeg, maupun konsolidasi selain `media-codec`.

### 8.1 Putusan gerbang untuk slice pertama

1. **Scope:** Fase 1 saja — edit mp4 dari file Library (trim/split/concat/
   speed/gabung audio). Fase 2–5 menunggu slice ini hijau.
2. **Android:** desktop dulu — pada slice ini `media-edit` belum masuk
   `release-android` (masuknya lewat tukar FFmpeg statis 2026-12-25, §8.4);
   `supported()` menjawab `false` di `web` dan iOS
   (`cfg!(all(feature = "media-edit", not(feature = "web"), not(target_os =
   "ios")))`). `media-edit` masuk `release-desktop` dan `release-android`;
   `media_edit` dan lane storyboard/video memakai `media_codec` lewat
   `logic/video_encode.rs` di kedua platform.
3. **Toolchain:** CI stable (≥1.95); crate vendored tetap `edition = "2024"`.

### 8.2 Langkah eksekusi (satu PR draft, verifikasi via CI)

Status: langkah 1–7 ✅ selesai, termasuk packaging (langkah 7b). Terverifikasi
lokal: `scripts/concat-resync.sh --check` dan `--manifests`, `cargo metadata`
di kedua workspace, `cargo check -p concat-core`, `cargo check` (default) +
`cargo check --features web` di `src-tauri`, `bun run build` dan
`registry-coverage.test.ts`, serta `scripts/ffmpeg/stage-runtime.sh` (cabang
macOS: closure Homebrew di-rewrite ke `@rpath`, semua referensi terselesaikan).
Lane storyboard/video desktop memakai `media_codec` in-process lewat
`logic/video_encode.rs`; `video_smoke` memprobe MP4 hasil encode dengan
`media_codec::probe` dan memastikan durasi = jumlah detik shot.
Terverifikasi CI: `media_edit_smoke` hijau di `media-smoke` (MP4 1.00s
320x180 dengan audio, trim + concat, penolakan), `cargo check --features
media-edit` di `linux-check`.

Packaging: `media-edit` sekarang masuk `release-desktop` (desktop saja).
`release.yml` (ketiga platform) menyediakan FFmpeg lalu menjalankan
`scripts/ffmpeg/stage-runtime.sh`; config hasilnya
(`ffmpeg-runtime/bundle.json`) di-merge sebagai `--config` kedua. macOS
membundel closure dylib yang sudah di-rewrite ke `Contents/Frameworks`
(resolve lewat `@executable_path/../Frameworks`), Linux menaruh objek runtime di
`/usr/lib` (deb + AppImage), Windows menaruh DLL sebagai resource di samping
exe. `macos-smoke` (own workflow) dan `windows-smoke` (nightly) kini juga
mengompilasi
`--features media-edit`, jadi ketiga platform punya gate compile sebelum
release.

1. `scripts/concat-vendor.lock` + `scripts/concat-resync.sh` (mode `--check`,
   `--ref`, `--emit-patches`) → `crates/vendor/concat-core`,
   `concat-stretch`, `concat-media` @ `08b59d7…`; payload map crate → upstream
   `src/crates/<crate>`.
2. Manifest kawai-owned (edition 2024, inline workspace, tanpa `[lints]`) +
   daftarkan ketiga crate di workspace `crates/Cargo.toml` (member/path dep).
3. **Buktikan FFmpeg 7 di CI:** job/step install FFmpeg ≥7 dev libs (cache) +
   `cargo check -p concat-media` / `cargo check -p media-codec`. Build berat
   hanya di CI (aturan AGENTS.md); lokal cek `pkg-config --modversion
   libavcodec` dulu.
4. `crates/engines/media-codec` minimal: `probe`, `trim`, `concat`, `encode`
   (cukup untuk satu op).
5. `logic/media_edit.rs` + `logic/media_edit_tools.rs`: op + tool `media_edit`
   (`builtin.generator`, flat envelope `kind: "media_edit"`,
   `produces() = ["fileId"]`, feature `media-edit`, `supported()` desktop-only,
   tanpa confirmation gate, tidak masuk `web`).
6. `src-tauri/examples/media_edit_smoke.rs` di CI: fixture PNG/WAV Library →
   trim + concat + audio gain/fade (+speed/preserve-pitch bila `concat-stretch`
   dipakai di slice ini) → MP4, durasi terukur (pola `video_smoke`).
7. View minimal `media-edit.tsx` di `tool-views` + `tool-renderers` dengan
   fixture envelope hasil tool nyata; `registry-coverage.test.ts` hijau.

### 8.3 Urutan setelah slice hijau

1. **Fase 1 diperdalam — ✅ selesai.** (speed/preserve-pitch `concat-stretch`, audio
   gain/fade, mixer audio multi-bus, preview audio) + form UI. Form edit ada di
   `frontend/src/features/generator/edit-generator.tsx` (seksi collapsible di
   lane video) dan mengirim `media_edit` langsung — klip berurutan (still:
   durasi; video: trim), daftar overlay audio per klip (`audios[]`: `fileId`,
   `trimStart`/`trimEnd`, `at`, `speed`, `preservePitch`, `volume`,
   `fadeIn`/`fadeOut`, multi-overlay yang di-mix bersama), daftar sound layer
   di atas campuran (`buses[]`: `chain` filter FFmpeg, `start`/`duration`,
   `strength`, `fadeIn`/`fadeOut`, beberapa lapis), resolusi/fps, tombol Render
   dan tombol Preview audio (`audioOnly` → campuran saja ke WAV, lewat
   `media_codec::mix_audio`), lalu menampilkan hasil lewat view registry yang
   sama (`media-edit.tsx` memilih `<video>` atau `<audio>` menurut
    `audioOnly`). Berikutnya: spike Omni (item 2) sebagai pembuka Fase 2.
2. **Spike Omni — ✅ dieksekusi; Fase 2 ikut mendarat di dispatch yang sama.**
   Matriks ukur berjalan di `omni-spike.yml` (dispatch manual; build bazel
   hanya di CI — aturan mesin AGENTS.md; fixture klip ter-commit di
   `src-tauri/tests/fixtures/omni-spike-*.wav`): bazel-build
   `//omni:omni_runner` + `//omni/c:litert-omni`, unduh model 915 MB
   (ter-cache antar dispatch), jalankan matriks short/long ×
   timestamp/levenshtein × 4/8 thread, lalu bukti seam Rust — uji loader
   dlopen + `media_caption_smoke` (fixture → transkrip → SRT) end-to-end.
   Run pertama gagal di init submodule (fork LiteRT-LM privat butuh
   `RELEASE_TOKEN` + `insteadOf` — diperbaiki di workflow). Angka
   RTF/RAM/WER + pilihan merger dianotasi di
   [PLAN-omni-spike.md](PLAN-omni-spike.md). Seam + lane: lihat status
   Fase 2 (§3) — shim `omni/c/`, binding dlopen, op `media_caption`, tool,
   view, section panel, staging release per platform.
3. **Konsolidasi** `model-store` + `heavy` job helper + `frame`/`audio` +
   `FrameSource` — ✅ terpasang (§5.1, §5.3), dipakai oleh `frame_source.rs`,
   `media_fx.rs`, `media_caption.rs`, `media-codec`, dan `knowledge/media.rs`.
4. **Fase 3 → Fase 4 — ✅ selesai.** Fase 3 TIDAK memakai `concat-vision`:
   lane vision memanggil seam MNN kawai (`ocr_rs::mnn`) dengan model `.mnn`
   ter-pin di `src-tauri/tests/fixtures/`. Fase 4 memakai `concat-text`
   di-vendor (`crates/vendor/concat-text` → `crates/engines/media-title`).
5. **Fase 5** (timeline + GPU) terpasang (§3 Fase 5); Fase 6 opsional.

### 8.4 Gate dua lapis media-edit (desktop + Android, FFmpeg statis 2026-12-25)

Dua lapis gate untuk satu seam yang sama di kedua platform:

- **Feature:** `media-edit` masuk `release-desktop`, `release-android`,
  `release-android-play`, dan daftar dev (`scripts/tauri.sh:106`); tetap
  **tidak** masuk `web`, dan belum masuk `catalog-seed`. Build Android
  mengompilasi `ffmpeg-the-third` melalui prefix FFmpeg statis
  (`scripts/ffmpeg/build-android.sh`).
- **Runtime:** satu predicate `logic::media_edit::supported()` =
  `cfg!(all(feature = "media-edit", not(feature = "web"), not(target_os =
  "ios")))`; op, toolset, dan kontrol UI membacanya (false → toolset `None`,
  op error). `cargo check --features release-desktop,web` tetap mengompilasi
  crate-nya, tapi proses web tidak menawarkan surface apa pun.
- **Android**: `media-edit` masuk `release-android` / `release-android-play`
  dengan `scripts/ffmpeg/build-android.sh` (statis, PIC, API 26, MediaCodec JNI,
  LGPL, 16 KB pages) → `FFMPEG_DIR` prefix arm64 → `cargo ndk check` +
  `android-smoke` di perangkat. `media_edit` dan lane storyboard/video memakai
  `media_codec` di desktop dan Android; tidak ada perubahan seam dan tidak ada
  sidecar di jalur mana pun (§5.5).

Kriteria "desktop jalan" untuk slice 1:

- CI desktop hijau dengan `media-edit`: macOS, Linux, Windows — FFmpeg ≥7 dev
  libs (`pkg-config`/brew di macOS–Linux, `FFMPEG_DIR` di Windows; cache seperti
  `build-app.yml` Concat). Mesin lokal saat ini sudah punya libavcodec
  62.28.102 (FFmpeg 8) via `pkg-config`.
- `media_edit_smoke` menghasilkan MP4 valid (durasi terukur) di runner desktop,
  dan `video_smoke` (`jolteon,tts,media-edit`) memprobe MP4 storyboard
  in-process lewat `media_codec::probe` di runner yang sama.
- `cargo check --features web` tetap tanpa FFmpeg; `cargo ndk check --features
  release-android` menaut prefix FFmpeg statis arm64
  (`scripts/ffmpeg/build-android.sh`).
- Packaging: ✅ selesai untuk desktop. `scripts/ffmpeg/stage-runtime.sh`
  menyiapkan runtime dan menulis config Tauri sementara
  (`ffmpeg-runtime/bundle.json`, di-merge sebagai `--config` kedua setelah
  `.github/tauri-litert.json`):
  - **macOS**: Homebrew ffmpeg; closure dylib ditransitif di-rewrite ke
    `@rpath/<nama>` (id + setiap dependency) dan dibundel ke
    `Contents/Frameworks` (rpath `@executable_path/../Frameworks` sudah
    tertanam dari build.rs). Prefix `FFMPEG_DIR` berisi include brew + symlink
    unversioned ke runtime; `RUSTFLAGS` menyetel rpath waktu-link.
  - **Linux**: BtbN LGPL shared; objek runtime (nama soname via `readelf`)
    dipetakan ke `/usr/lib` untuk deb DAN AppImage — path loader default.
  - **Windows**: BtbN LGPL shared; DLL jadi `bundle.resources` (di samping
    exe), dan import archive MinGW `lib<name>.dll.a` disalin sebagai
    `<name>.lib` (nama yang dicari `link.exe`).
  Gate compile: `cargo check --features media-edit` di `linux-check` (ci),
  `macos-smoke` (own workflow) dan `windows-smoke` (nightly); `media_edit_smoke` di
  `media-smoke`. Bundling sebenarnya hanya bisa diverifikasi oleh run release
  pertama (resume retry tersedia).
