# PLAN-concat-ui-parity.md

## Tujuan

Membawa UI editor video Kawai mendekati feature/interaction parity dengan editor Concat tanpa mengadopsi UI Slint Concat. Implementasi tetap memakai React + Tauri, komponen dan design system Kawai, serta seam backend `media-compose` yang sudah ada. Parity berarti kemampuan dan interaksi yang sebanding, bukan tampilan pixel-identik.

Dokumen ini melengkapi `PLAN-concat-editor.md`: engine dan lane NLE sudah tersedia; fokus rencana ini adalah menutup gap UI dan menambah backend hanya bila kontrak yang ada memang belum cukup.

## Kondisi saat ini

Kawai menyediakan mini-NLE desktop di dalam video generator, nonaktif pada target selain desktop (`frontend/src/features/generator/compose-generator.tsx:160-215`). Alur saat ini mencakup pembuatan project tetap 1280×720 @ 30 fps, pemilihan media dari Library, preview/scrub/play, penempatan/pindah/trim/split/hapus clip, speed, transform, keyframe, efek visual/audio, transisi dan export (`compose-generator.tsx:281-377,379-435,528-620,625-751,804-876,878-1037,1039-1198`).

Concat menyediakan workspace multi-pane, browser media dengan beberapa kategori, timeline tabs dan kontrol edit, inspector Adjust/Effects/Audio, keyframe dope-sheet/curve editor, pengaturan project dan dialog export. Bukti UI ada di `concat/src/crates/concat/ui/workspace/timeline-pane.slint:20-160`, `media-pane.slint:20-26`, `inspector/clip-inspector.slint:1-133`, `workspace/keyframes-pane.slint:1-90`, `dialogs/project.slint:1-100`, dan `dialogs/export.slint:1-300`. Ringkasan audit tambahan: `agent://ConcatAudit`.

Backend Kawai telah menyediakan operasi edit multi-timeline dan konfigurasi render yang lebih luas daripada yang diekspos UI (`crates/engines/media-compose/src/lib.rs:299-428,938-1025,1220-1275`). Operasi dibungkus melalui lane `src-tauri/src/logic/media_compose.rs`; gate runtime menonaktifkan lane pada web dan feature `media-compose` tidak ada di Android.

### Gap yang dikonfirmasi

- Project baru di UI memakai nilai tetap; create API menerima nama, ukuran, dan FPS (`compose-generator.tsx:281-377`; `media-compose/src/lib.rs:180-299,938-1025`).
- Export UI hanya memulai/membatalkan render dan menampilkan progress/hasil; `RenderRequest` menerima ukuran, FPS, CRF, preset, codec, ten-bit, rate mode, bitrate, color range, dan HDR (`compose-generator.tsx:625-680,1160-1198`; `media-compose/src/lib.rs:1220-1275`).
- UI belum mengekspos manajemen timeline, walaupun edit API memuat operasi tambah, pilih, dan rename timeline (`media-compose/src/lib.rs:299-428`).
- UI keyframe memiliki tombol set/clear dan daftar key; belum ada dope-sheet/curve editing dan kontrol easing (`compose-generator.tsx:528-620,1039-1158`; pembanding `keyframes-pane.slint:1-90`).
- Picker efek UI memfilter menurut kind/category/search; metadata katalog juga membawa shelves. Parameter `point` saat ini tidak dirender (`compose-effects.tsx:69-80,150-270,423-713`; `media-compose/src/lib.rs:180-299`).
- Ada opacity control UI (`compose-generator.tsx:67-81,1039-1158`), tetapi `Edit::SetClipTransform` tidak menerima opacity (`media-compose/src/lib.rs:359-399`). Keyframe property opacity punya jalur tersendiri. Perlu pastikan edit opacity statis: jangan mempertahankan kontrol yang tampak bekerja tetapi tidak diterapkan.
- Undo/redo serta edit track/lane tidak muncul pada enum edit yang diperiksa. Jangan menyimpulkan dukungan backend; tetapkan kontrak dan kebutuhan sebelum menambahkan kontrol.

## Prinsip desain dan arsitektur

1. UI tetap React/Tauri; jangan menambahkan Slint atau workspace kedua.
2. Pertahankan design system Kawai dan gunakan primitives yang sudah ada (Dialog, Tabs, DropdownMenu, ScrollArea, Slider, Select, Command, Tooltip, Button, Input, Switch, Collapsible).
3. Perluas UI bertahap dari panel yang ada. Workspace khusus boleh menjadi tujuan, tetapi harus memakai operasi dan state source-of-truth yang sama, bukan fork editor.
4. Bedakan gap UI dari gap backend. Tambahkan API hanya setelah membuktikan operasi yang diperlukan belum ada.
5. Pertahankan feature/runtime gate lane. Jangan membuat panel terlihat pada platform yang tidak mendukung `media-compose`.
6. Tiap kontrol punya hasil nyata, state loading/error, dan akses keyboard/label; jangan tampilkan placeholder atau kontrol tanpa implementasi.

## Fase implementasi

### Fase 1 — Project settings, export settings, dan opacity

**Deliverables**
- Dialog pengaturan project untuk nama, ukuran, dan FPS, dengan nilai aktual project sebagai input; gunakan create API yang ada dan operasi set-video/rename bila tersedia.
- Dialog export untuk opsi backend yang benar-benar didukung. Validasi kombinasi codec, HDR, ten-bit, ukuran dan rate mode terhadap status runtime sebelum memulai stream.
- Perbaiki opacity statis: tambahkan dukungan edit pada seam dan map ke engine, atau hapus kontrol statis dari UI bila kontrak engine belum bisa mengubahnya. Keyframe opacity tetap terpisah.

**Acceptance**
- Project dapat dibuat/diedit pada ukuran dan FPS yang dipilih; inspect mengembalikan nilai yang sama.
- Export memakai request pilihan pengguna; hasil/progress/cancel tetap melalui stream yang ada.
- Mengubah opacity statis terlihat di preview dan hasil render. Bila belum didukung, kontrol tidak ditawarkan.

### Fase 2 — Navigasi timeline dan kontrol edit

**Deliverables**
- UI tabs untuk menambah, memilih, dan mengganti nama timeline menggunakan edit API yang ada.
- Toolbar timeline untuk snap, zoom-to-fit/zoom, dan pilihan mode interaksi yang memang memiliki semantik di UI Kawai.
- Evaluasi lane/track controls dan undo/redo. Tambahkan backend contract untuk keduanya hanya bila dibutuhkan; state dokumen text-in/text-out harus mendukung undo/redo yang aman dan deterministik.

**Acceptance**
- Project dengan beberapa timeline dapat berpindah dan mempertahankan state tiap timeline.
- Kontrol snap/zoom mengubah perilaku gesture/viewport, bukan hanya tampil secara visual.
- Undo/redo, jika dikirim, memulihkan dokumen dan preview secara tepat setelah beberapa operasi edit serta tidak kehilangan hasil edit yang lebih baru.

### Fase 3 — Inspector dan katalog efek

**Deliverables**
- Susun inspector menjadi tab/section Adjust, Effects, Audio; pertahankan efek, transition dan audio chain yang sudah ada.
- Tambahkan pencarian/shelf/favourites bila state persistence dan sumber katalog untuk favourites disepakati. Katalog saat ini menyajikan shelves, tetapi belum membuktikan penyimpanan favourite.
- Render parameter `point` dengan kontrol yang sesuai; jika tipe tertentu tidak dapat diedit, jelaskan keterbatasan package secara eksplisit.

**Acceptance**
- Perubahan parameter, urutan chain, enable/disable, transition, dan audio filter tersimpan melalui edit API serta tercermin setelah inspect.
- Seluruh parameter katalog yang dinyatakan editable memiliki widget; tipe tidak didukung tidak hilang secara diam-diam.

### Fase 4 — Keyframe editor

**Deliverables**
- Tambahkan pane dope-sheet untuk melihat dan memindahkan key pada timeline.
- Tambahkan curve/value editing dan easing hanya jika backend mendukung persistensi semantik tersebut. Bila perlu, perluas model dan seam lebih dulu; jangan mensimulasikan easing hanya di frontend.
- Pertahankan workflow saat ini: set/remove key di playhead, jump ke key dan clear.

**Acceptance**
- Key dapat dipindah dan nilainya diedit; preview pada posisi playhead cocok dengan nilai interpolasi.
- Ease yang ditawarkan tersimpan, tetap ada setelah document round-trip, dan memengaruhi preview serta render.
- Properti keyable konsisten antara daftar inspector, dope-sheet, preview, dan render.

### Fase 5 — Workspace editor dan media browser

**Deliverables**
- Ubah pengalaman dari collapsible mini-NLE menjadi workspace editor ber-pane yang masih berada di app Kawai: media/library, preview, timeline, inspector.
- Tambahkan kategori media (Media/Audio/Text/Transitions/Effects/Filters/Adjustments/Templates) secara bertahap berdasarkan kemampuan nyata. Integrasikan generator/title/Library sebagai sumber; kategori tanpa source atau aksi tidak ditampilkan.
- Tambahkan drag/drop dari browser ke timeline bila alur fileId dan penempatan dapat dipertahankan secara aman.

**Acceptance**
- Pengguna bisa menyelesaikan alur pilih media → edit → preview → export dalam workspace tanpa kehilangan konteks agent/app.
- Pane dapat dipakai pada ukuran jendela yang didukung, dan keadaan kosong/error/loading dapat dipahami.
- Import tidak menduplikasi artifact Library dan semua edit tetap terikat pada project aktif.

## Urutan dan dependensi

Fase 1 didahulukan karena memanfaatkan API backend yang sudah tersedia dan menutup mismatch opacity. Fase 2 membuka kemampuan multi-timeline; keputusan undo/redo dan track menentukan batas kontrak backend. Fase 3 dan 4 memperdalam inspector, dengan easing/keyframe curve bergantung pada dukungan model engine. Fase 5 menyatukan permukaan yang sudah stabil menjadi workspace, sehingga layout besar tidak dibangun di atas kontrak edit yang belum diputuskan.

Fase dapat dikerjakan terpisah, tetapi Fase 4 curve/easing tidak boleh dianggap selesai sebelum round-trip document, preview, dan render konsisten. Fase 5 dapat mulai dari shell/layout lebih awal, namun tidak boleh menggandakan state atau mengklaim fitur yang belum tersedia.

## Verifikasi untuk implementasi mendatang

Jalankan pemeriksaan setelah perubahan terakhir, sesuai jenis perubahan:

- UI React: `bun run build` dan test file frontend yang mencakup interaksi baru.
- Perubahan seam/backend: smoke `cargo run --example media_compose_smoke --features media-compose` atau test terarah yang mencakup edit terkait; `cargo check` default dan `cargo check --features web` bila shared code berubah.
- Perubahan project/export: uji opsi batas dan invalid, termasuk nilai default dan pembatalan render.
- Perubahan UI workspace: verifikasi surface aktual di browser/Tauri yang tersedia; bila runtime tidak tersedia, laporkan batas verifikasi dan jangan mengklaim visual parity.

Tidak ada perubahan kode atau pemeriksaan yang dijalankan saat menyusun rencana ini.
