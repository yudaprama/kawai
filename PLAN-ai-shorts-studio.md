# PLAN-ai-shorts-studio.md

## Studio video cerita 3D untuk Shorts

Rencana implementasi studio yang menyusun cerita, storyboard, narasi, visual 3D, subtitle, dan video vertikal MP4 dengan memakai jalur Generator kawai terlebih dahulu. Sasaran awal adalah **video cerita berbasis shot**: tiap shot memadukan aset Library, still atau pose/frame hasil render, audio narasi, dan subtitle. Ini bukan janji bahwa kawai sudah memiliki renderer 3D real-time untuk simulasi adegan bebas.

Prinsip implementasi:

- Gunakan komponen dan kontrak yang sudah ada sebelum menambah engine baru.
- Pertahankan pemrosesan in-process dan encoder `media_codec`; jangan bergantung pada instalasi Blender atau Python.
- Pisahkan naskah/shot plan dari eksekusi render supaya hasil dapat diedit dan dirender ulang.
- Setiap tahap panjang harus melaporkan progres dan menghormati pembatalan.
- Jangan mengklaim seluruh stack bebas native dependency: encoder memakai FFmpeg melalui `media_codec`, dan jalur TTS memakai engine MNN.
- Evaluasi Bevy/Rhai hanya jika kebutuhan animasi dinamis yang terukur tidak bisa dipenuhi oleh Jolteon, BoneDry, `glb_pose`, `motion`, dan encoder yang ada.

## Arsitektur dasar yang dipakai ulang

| Peran | Implementasi kawai | Pemakaian dalam studio |
|---|---|---|
| Orkestrasi cerita | Agent tier dan `builtin.generator` | Mengubah topik menjadi naskah serta shot plan dengan tool yang tersedia. |
| Aset 3D | Sculta, BoneDry, Jolteon, lane aset Generator, Library | Membuat atau memilih aset; menjaga semua referensi sebagai `fileId`. |
| Pose dan still | `logic/glb_pose.rs`, `logic/jolteon.rs` | Pose-bake GLB beranimasi pada waktu tertentu lalu render PNG. |
| Storyboard dan narasi | `logic/storyboard.rs`, `storyboard_tools.rs`, `logic/tts.rs` | Menghasilkan daftar shot, still, dan WAV narasi yang disimpan di Library. |
| Gerak shot | `logic/motion.rs`, `logic/frame_source.rs` | Menghasilkan frame sweep untuk motion yang didukung dan memeriksa batas frame. |
| Encode video | `logic/video.rs`, `logic/video_encode.rs`, `media_codec` | Menggabungkan frame/still dan audio menjadi MP4, dengan progres dan cancel. |
| Timeline opsional | `logic/media_compose.rs` dan `media-compose` | Editing timeline desktop; bukan prasyarat pipeline otomatis awal. |
| Transport | Tauri commands + `Channel` | Mengirim progres tahap/render ke UI dan meneruskan pembatalan lewat `cancel_stream`. |

Dua wrapper per operasi tetap menjadi aturan untuk operasi baru yang shared: Tauri command dan Axum route memanggil logic yang sama. Untuk lane yang memang Tauri-only, ikuti pengecualian yang sudah dipakai lane Generator sejenis dan gate permukaannya secara eksplisit.

## Kontrak produk awal

### Input

- Topik atau brief cerita.
- Bahasa narasi.
- Durasi sasaran.
- Gaya visual dan suara narator.
- Preset output vertikal 9:16.
- Opsional: aset Library yang harus dipakai.

### Output

- Naskah narasi yang dapat diedit.
- Daftar shot terurut dengan narasi per shot, referensi aset, durasi, dan deskripsi visual.
- Audio WAV per shot.
- Subtitle bertimestamp dan konfigurasi safe zone.
- Satu MP4 vertikal di Library.
- Kartu hasil yang menunjukkan ukuran, durasi, fps, shot berhasil, dan isu/fallback.

### Batas versi awal

- Shot berasal dari aset/still/pose/frame yang dapat direpresentasikan oleh lane yang ada.
- Tidak menjanjikan simulasi fisika, blocking karakter arbitrer, atau generasi gerak real-time bebas.
- Tidak memerlukan Bevy, Rhai, Blender, atau instalasi Python di perangkat pengguna.
- Jalur Android hanya mengandalkan lane yang tersedia dan lolos gate pada Android; timeline `media-compose` adalah desktop-only.

## Rancangan data

Buat kontrak proyek studio yang versioned dan serializable. Bentuk tepatnya ditetapkan setelah pemeriksaan kontrak `StoryboardManifest` saat fase implementasi.

Data minimum per proyek:

- `version`, `projectId`, `title`, `language`, `aspectRatio`, `width`, `height`, `fps`, `targetDuration`.
- `shots[]`: `id`, `order`, `narrationText`, `visualPrompt`, `duration`, input aset/scene, motion opsional, dan metadata subtitle.
- Referensi aset tersimpan sebagai `fileId`; jangan menerima path filesystem dari model.
- Hasil yang sudah dibuat: fileId still/pose/frame source, fileId audio, subtitle, dan isu render.
- Status proyek dan progres run disimpan dengan pola yang kompatibel dengan pembukaan ulang panel; jangan mengandalkan state proses untuk melanjutkan pekerjaan.

Validasi harus menolak versi tidak didukung, shot kosong, durasi/ukuran di luar batas, fileId yang tidak dimiliki/dapat dibaca pengguna, motion yang melebihi cap, dan format output yang tidak tersedia. Rencana harus menyatakan fallback dengan terang; jangan diam-diam mengganti fps, crop, atau durasi.

## Tahapan implementasi

### Fase 0 — Audit kontrak dan spike vertikal

1. Baca kontrak aktual `StoryboardManifest`, ukuran dan format yang diterima `media_codec`, perilaku framing `motion`, serta store path audio/visual.
2. Buat satu proyek uji yang menjalankan storyboard → audio → encode pada resolusi 9:16 yang disepakati.
3. Verifikasi MP4 dengan probe yang ada: rasio/dimensi, codec/container, jumlah/durasi shot, audio terdengar/terpasang, dan pembatalan.
4. Catat keterbatasan kualitas visual dan waktu render pada perangkat target tanpa menjalankan build luas atau smoke berat yang dilarang repo.

**Audit statis (2026-12-31):** `StoryboardRequest.resolution` mengalir ke render Jolteon; shot gambar memakai dimensi sumbernya. `video::run_video` mengambil ukuran shot pertama dan menolak ukuran shot berbeda, dimensi nol, atau dimensi ganjil. `video_encode::EncodeSpec` meneruskan `width`/`height` ke `media_codec`, yang membatasi sisi maksimal 8192 px dan mendekode sumber ke ukuran encode. Maka 360×640 memenuhi kontrak statis; smoke 9:16 kini menutup celah bukti runtime.

**Spike runtime (2026-12-31):** setelah izin menjalankan smoke terarah, `cd src-tauri && FFMPEG_DIR=/opt/homebrew cargo run --features jolteon,tts,media-edit --example video_smoke` selesai sukses. Smoke menjalankan storyboard dua shot → Supertonic WAV → MP4 melalui toolset nyata; probe melaporkan 360×640, video dan audio, durasi 4.83 s versus 4.81 s dideklarasikan. Pass Ken Burns juga sukses dengan audio dan durasi probe 2.29 s versus 2.3 s. Assertions kini mem-pin dimensi portrait pada hasil MP4 pertama. Smoke tidak mengukur codec string, audibilitas subjektif, cancel, atau waktu render per perangkat; hasil ini hanya membuktikan output berasio 9:16 melalui pipeline dan encoder yang sama, bukan semua acceptance Fase 0.

**Kriteria selesai:** ada bukti bahwa bentuk 9:16 berjalan melalui jalur encoder yang sama, atau ada gap teknis spesifik yang menghalangi. Tidak membuat sistem render paralel sebelum hasil spike ini.

### Fase 1 — Kontrak proyek dan shot plan

1. Definisikan format proyek studio versioned yang dapat diedit dan disimpan.
2. Implementasikan validasi deterministik untuk jumlah shot, durasi, rasio, batas total frame, teks narasi, dan referensi file.
3. Tambahkan builder yang menerjemahkan shot plan menjadi input `media_storyboard`/video; pakai fungsi domain yang sama dari UI dan agent jika keduanya membangun proyek.
4. Pastikan output planner mengikuti kontrak agent/tool kawai dan tidak dapat meminta path bebas.

**Kriteria selesai:** proyek valid dapat dibuka ulang dan menghasilkan input yang sama; proyek invalid mendapat error yang dapat ditindaklanjuti.

### Fase 2 — UI studio dan pengeditan storyboard

1. Tambahkan mode/panel studio di Generator dengan daftar Scene Cards, preview vertikal, dan inspector.
2. Izinkan pengguna menyunting narasi, urutan shot, durasi, aset, dan pilihan motion yang memang didukung.
3. Tampilkan preview aset/pose yang tersedia dan status audio.
4. Simpan perubahan proyek dan pulihkan saat panel dibuka kembali.

**Kriteria selesai:** pengguna dapat mengubah shot plan tanpa mengedit kode, dan state UI sesuai data proyek yang tersimpan.

### Fase 3 — Narasi, subtitle, dan safe zone

1. Gunakan Supertonic yang ada untuk menghasilkan audio per shot; manfaatkan batas teks dan pola penyimpanan Library yang berlaku.
2. Tambahkan subtitle bertimestamp berdasarkan pembagian teks/audio yang benar-benar didukung. Jika timing berasal dari estimasi, tandai sebagai estimasi; jangan menyebutnya alignment fonem.
3. Render subtitle dan safe zone dengan aturan konsisten pada preview dan hasil akhir.
4. Tambahkan batas panjang teks, ukuran font, wrapping, dan overflow handling untuk layar vertikal.

**Kriteria selesai:** subtitle dapat dibaca pada output 9:16, waktunya konsisten dengan shot/audio, dan preview tidak menyesatkan.

### Fase 4 — Eksekusi 3D shot dan encode

1. Integrasikan aset/scene Library dengan Jolteon; untuk GLB BoneDry, gunakan pose-bake melalui `glb_pose` pada waktu yang divalidasi.
2. Reuse `motion` dan `frame_source` untuk shot sweep yang sudah didukung, termasuk cap per-shot dan per-run.
3. Ubah atau perluas encoder hanya bila kontrak output vertikal/subtitle memerlukan kemampuan yang belum tersedia. Pertahankan `media_codec` in-process.
4. Streaming event tahap: validasi → aset/pose → narasi → frame → encode → simpan. Setiap jalur terminal mengirim sukses atau error; cancel harus berhenti pada batas aman dan membersihkan scratch.
5. Import hasil final ke Library dan tampilkan kartu hasil dengan isu/fallback.

**Kriteria selesai:** satu proyek 9:16 menghasilkan MP4 playable dengan audio/subtitle, progres, pembatalan, dan hasil tersimpan.

### Fase 5 — Agent workflow dan katalog

1. Beri `builtin.generator` tool yang diperlukan untuk membuat/memperbarui proyek atau jalankan pipeline melalui tool yang sudah ada, bukan duplikasi logika di prompt.
2. Jika workflow tetap berupa beberapa AgentTools, pastikan output flat dan kind-tagged, view terdaftar di registry step dan chat bila relevan, serta kontrak JSON berasal dari output produsen.
3. Untuk pipeline fixed-plan, gunakan builder domain bersama, registry yang benar, nonce run, timeout sesuai engine, dan tes validasi plan sesuai aturan repo.
4. Minta persetujuan eksplisit sebelum jalur yang membelanjakan Buzz Civitai; TTS/render lokal gratis tidak memerlukan konfirmasi spend.

**Kriteria selesai:** agent dan UI menghasilkan proyek yang sama melalui builder/kontrak tunggal, tool result tampil sebagai kartu, bukan JSON mentah.

### Fase 6 — Evaluasi engine tambahan

Hanya lakukan bila acceptance test menunjukkan gap animasi yang tidak dapat ditutup oleh lane existing.

1. Tuliskan kemampuan yang kurang dengan contoh shot dan metrik (mis. jumlah aktor, jenis gerak, waktu per frame, RAM, target OS).
2. Bandingkan perluasan Jolteon/BoneDry/frame sweep dengan Bevy headless; pertimbangkan ukuran binary, GPU/backend, headless render, Android, lifecycle, dan stabilitas driver.
3. Evaluasi Rhai terpisah: scripting hanya dipilih jika memang dibutuhkan sebagai kontrak scene yang fleksibel. Batasi API script ke operasi bertipe dan resource yang allowlisted; jangan beri akses filesystem, shell, atau network.
4. Buat spike terisolasi dan ukur cold/warm build serta artifact size sebelum keputusan adopsi.

**Kriteria selesai:** keputusan tertulis berdasarkan proof dan target platform; tidak mengadopsi engine hanya karena terlihat lebih umum.

## Verifikasi

Tes dan smoke baru dibuat hanya sesuai kebutuhan/permintaan dan harus menguji perilaku konsumen yang nyata. Verifikasi tiap fase dengan target sempit:

- Frontend: `bun run build` untuk perubahan UI; jalankan tes spesifik yang menyentuh perilaku baru.
- Backend: `cargo check` pada konfigurasi yang disentuh; `cargo check --features web` wajib untuk perubahan shared logic.
- Perubahan shared code yang berlaku di Android: ikuti gate mobile repo, tanpa menjalankan build lintas target berat lokal tanpa izin.
- Perubahan encoder/shot: jalankan tes file atau smoke paling sempit yang menutup rasio, durasi, audio, cancel, dan refusal yang berubah; jangan menjalankan suite luas.
- Perubahan renderer/engine lokal: jangan jalankan build bazel, Tauri dev/build, atau smoke berat yang disebut dilarang di `AGENTS.md` tanpa persetujuan.
- Untuk UI, verifikasi tampilan aktual di browser/Tauri bila runtime yang tersedia; bila tidak ada, sebutkan batas verifikasi.

## Risiko dan keputusan

| Risiko | Mitigasi |
|---|---|
| Preview/encode berbeda rasio atau framing | Satu kontrak dimensi 9:16; validasi sumber dan tes hasil encode. |
| Durasi subtitle hanya perkiraan | Nyatakan metode timing; tingkatkan ke alignment lebih akurat hanya bila engine mendukung. |
| Render banyak frame memakan waktu/RAM | Batas frame, frame scratch, progres/cancel, cleanup, dan fallback eksplisit. |
| GLB memiliki clip/skin yang tidak didukung | Validasi lebih awal; tampilkan error dan pertahankan shot still bila sesuai kontrak. |
| Android tidak memiliki kapabilitas panel desktop | Gate runtime/platform; jangan mendaftarkan UI atau tool yang hanya bisa gagal. |
| Bevy memperbesar beban build dan platform | Tunda sampai ada gap yang terukur dan spike membuktikan nilai tambah. |
| Hasil Civitai memerlukan biaya dan URL sementara | Konfirmasi spend, fetch segera sesudah workflow sukses, simpan ke Library seperti lane yang ada. |

## File/simbol utama

- `src-tauri/src/logic/storyboard.rs`
- `src-tauri/src/logic/storyboard_tools.rs`
- `src-tauri/src/logic/video.rs`
- `src-tauri/src/logic/video_encode.rs`
- `src-tauri/src/logic/motion.rs`
- `src-tauri/src/logic/frame_source.rs`
- `src-tauri/src/logic/jolteon.rs`
- `src-tauri/src/logic/bonedry.rs`
- `src-tauri/src/logic/glb_pose.rs`
- `src-tauri/src/logic/tts.rs`
- `src-tauri/src/logic/media_compose.rs` (desktop timeline lane)
- `frontend/src/features/generator/`
