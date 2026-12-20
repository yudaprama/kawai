# PLAN-omni-spike.md — Omni ASR spike (Fase 2 gate)

Spike `PLAN-concat-editor.md` §8.3 #2: run the vendored LiteRT-LM Omni runner
(`//omni:omni_runner`) on a real Indonesian clip with `qwen3-asr-0.6b`, measure
RAM / RTF / quality, and let the numbers decide the STT seam shape
(`media_caption`, SRT/VTT) before any coding.

**Decision it feeds** (§8.3 #2): the C-shim surface in `cognee-litert-lm`
(`cc_shared_library` vs linking into the existing dylib) and whether
`moonshine-tiny` must be prepared as a fallback model.

## Assets

| Asset | Path | Notes |
|---|---|---|
| Model | downloaded by the workflow | HF `litert-community/Qwen3-ASR-0.6B`, 915 MB, i8, **5 s window**, `id` in the language tags, ungated |
| Clip short (committed) | `src-tauri/tests/fixtures/omni-spike-short.wav` | 7.4 s, 16 kHz mono s16 — just past one window |
| Clip long (committed) | `src-tauri/tests/fixtures/omni-spike-long.wav` | 17.8 s, 16 kHz mono s16 — forces sliding windows + merger |
| Ground truth | below | exactly what macOS `say -v Damayanti` (id_ID) was told |

Local copies of the model + clips stay under gitignored `models/` +
`models/omni-spike/` for any manual probe with an externally obtained binary.

Clips were synthesized with `say` (Damayanti) and normalized:
`ffmpeg -i in.aiff -ar 16000 -ac 1 -sample_fmt s16 out.wav` (ASR default is
16 kHz; metadata carries `sample_rate_hz`/`num_channels`).

Ground truth **short**:
`Halo, nama saya Damayanti. Saya sedang menguji pengenalan suara bahasa Indonesia di perangkat ini.`

Ground truth **long**:
`Cuaca hari ini sangat cerah di Jakarta. Banyak orang keluar untuk berolahraga di pagi hari sebelum kerja. Saya berencana menulis laporan keuangan bulan ini, lalu mengatur jadwal rapat dengan tim pengembangan aplikasi agar proyek selesai tepat waktu.`

## Build + run: `.github/workflows/omni-spike.yml` (CI only)

AGENTS.md's "NEVER run locally" list covers **any bazel build** — no local OK
overrides it (learned 2026-12-20: a capped local build still pushed load to 20
and was aborted mid-run). The spike therefore runs ENTIRELY on the runner:
`omni-spike.yml` (manual `workflow_dispatch` — the `android-smoke.yml`
precedent for heavy one-off work) bazel-builds `//omni:omni_runner` on
macos-26 against the repo-wide bazel cache (same key family as `macos-smoke`,
so only the omni targets compile on top of the cached litert graph), downloads
the ungated model, runs the measurement matrix, and prints RTF / peak RSS /
transcripts in the step summary plus a results artifact; `otool -L` of the
runner is logged for the C-shim design. Nothing local: no build, no model
download, no run.

Dispatch: `gh workflow run omni-spike.yml` once the commit is on the default
branch, or from the Actions page. The first dispatch compiles the omni graph
on the runner — the only heavy step, and it is not this machine's.

Reference build command (what the workflow runs):

```sh
cd cognee-litert-lm/vendor/LiteRT-LM && bazel build //omni:omni_runner --config=macos_arm64 --jobs=6
# binary: bazel-bin/omni/omni_runner (+ prebuilt/*.so companions on its rpath)
```

## Run + measure

`omni-spike.yml` executes the matrix below on the runner; the commands are
kept as the reference (and for any manual re-run against an externally
obtained binary). The runner has NO built-in timing output — measure
externally. On macOS, `/usr/bin/time -l` gives peak RSS (`maximum resident
set size`, bytes).

```sh
cd cognee-litert-lm/vendor/LiteRT-LM
R=/Users/yuda/kawai/models/omni-spike

# 1. short clip, default flags (timestamp merger), 4 threads
/usr/bin/time -l bazel-bin/omni/omni_runner \
  --model_path=$R/../../qwen3_asr_0.6b_5s_i8.litertlm \
  --audio_path=$R/short.wav --output_path=$R/short-ts.txt 2>&1 | tee $R/short-ts.log

# 2. long clip — the sliding-window case; both merger strategies
/usr/bin/time -l bazel-bin/omni/omni_runner \
  --model_path=$R/../../qwen3_asr_0.6b_5s_i8.litertlm \
  --audio_path=$R/long.wav --output_path=$R/long-ts.txt 2>&1 | tee $R/long-ts.log
/usr/bin/time -l bazel-bin/omni/omni_runner \
  --model_path=$R/../../qwen3_asr_0.6b_5s_i8.litertlm \
  --audio_path=$R/long.wav --text_merger_type=levenshtein \
  --output_path=$R/long-lev.txt 2>&1 | tee $R/long-lev.log

# 3. thread scaling probe (4 vs 8) on the long clip — desktop CPUs differ
```

Metrics to record per run:

| Run | Wall s | Audio s | RTF (wall/audio) | Peak RSS MB | Transcript | WER vs ground truth |
|---|---|---|---|---|---|---|
| short / ts | | 7.4 | | | | |
| long / ts | | 17.8 | | | | |
| long / lev | | 17.8 | | | | |

WER by eye against the ground truth first (both clips have unambiguous
wording); a real Levenshtein scorer only if the eyeball verdict is borderline.

## What the run must answer

1. **Quality on `id`.** Does the transcript match ground truth (accents,
   word order)? TTS-synthesized speech is easier than natural speech — treat a
   clean result as necessary, not sufficient.
2. **Sliding-window seams (the >5 s case).** Duplicated or dropped words at
   window boundaries? Does `--text_merger_type=levenshtein` beat the default
   `timestamp` merger? Does `--overlap_ratio` matter?
3. **RTF on this M-series CPU.** Real-time factor at `--num_threads 4/8`.
   The bar: comfortably ≤ 1.0 (faster than real time) so captioning a clip
   never feels slower than playing it.
4. **Peak RSS.** The mobile target matters: a 0.6 B i8 model should sit well
   under the on-device LLM's footprint; record the number against the phone
   budget before promising Fase 2 on Android.
5. **First-load cost.** XNNPack cache serivation on run 1 vs run 2 (the
   `--cache_dir` default `/tmp/omni_cache`): warm-start latency is what a
   user feels on the second clip.

## Shim scoping — LANDED (`omni/c/`, 2026-12-20)

- The seam EXISTS: `omni/c/` in the LiteRT-LM fork, bazel target
  `//omni/c:litert-omni` — a `cc_binary(linkshared)` beside `//c:litert-lm`
  that links `//omni:omni_engine` + the alwayslinked qwen3-asr registration
  and exports ONLY the `litert_omni_*` C ABI
  (`litert_omni_asr_run` — whole-clip PCM in, transcript out, with a progress
  callback that doubles as the cancel path — plus `litert_omni_free`,
  `litert_omni_last_error`, `litert_omni_version_string`). Export control
  mirrors `c/BUILD`: `-exported_symbol` on Apple, `LITERT_OMNI_C_API_1.0`
  version script + `-soname=liblitert-omni.so` on Linux/Android.
- The Rust side (`cognee-litert-lm` feature `omni` → `local_llm::omni`)
  dlopens the dylib at runtime — NO load-time dependency anywhere, so an
  unstaged dylib only turns the captions lane off (`LITERT_OMNI_LIB_DIR` is
  the dev search hint; the release bundles stage it beside liblitert-lm).
- The shim drives the same pipeline the runner proves
  (`AudioSource` → `AudioPreprocessor` → `LiteRtSpeechRecognizer` →
  `TokenizerDetokenizer` → `TextMerger`): metadata + 1-second PCM chunks →
  drain → flush, the runner's semantics minus argv.
- Runner flags the shim covers as struct fields: `--backend`, `--num_threads`,
  `--overlap_ratio` (default 0.4), `--text_merger_type`
  (`timestamp`|`levenshtein`), `--cache_dir`, `language`.
- 16 kHz input: kawai's side normalizes through the media-edit FFmpeg seam
  (`media_codec::decode_audio(path, 16000, 1)` — in-process, no shell-out).

## Next after the numbers

- RTF/RAM/quality all green → shape the C shim + `media_caption` (Fase 2).
- Quality short on `id` → try `moonshine-tiny` (tiny, multilingual? check its
  HF card) or `parakeet-tdt-0.6b-v3` before committing the seam.
- RTF > 1 on CPU → decide GPU rung (`--backend gpu`) or park Fase 2.
