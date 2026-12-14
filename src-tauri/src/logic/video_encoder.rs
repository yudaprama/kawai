//! Android video encoder — MediaCodec (AVC video + AAC audio) + MediaMuxer,
//! owned by `KawaiVideoEncoder.kt` and driven over JNI. This is the Android
//! arm of the [`crate::logic::ffmpeg`] seam: `ffmpeg::encode` delegates here on
//! Android, where a sidecar cannot run (Android 10+ W^X forbids `exec()` from
//! app-writable storage); desktop keeps the pinned LGPL ffmpeg subprocess.
//!
//! Frame preparation stays in Rust: each stored shot image — and every frame
//! of a moving shot's sweep — is decoded to RGBA
//! ([`kawai_office::store::image_rgba_at`]) and converted to planar I420
//! ([`crate::logic::ffmpeg::rgba_to_i420`]) BEFORE crossing JNI, so Kotlin only
//! ever feeds prepared frames to the codec.
//!
//! The MediaCodec/MediaMuxer lifecycle lives ENTIRELY in Kotlin: a codec must
//! be fed, drained and released on one owning thread, so a split
//! "Rust feeds → Kotlin muxes" design is incoherent. Rust hands over the
//! prepared frames plus the WAV paths and polls the Kotlin job to completion
//! (`"V"` done / `"E<msg>"` failed / `null` running — the same envelope
//! `KawaiHeadless` uses).

use crate::logic::ffmpeg::EncodeSpec;
use tokio_util::sync::CancellationToken;

/// The platform encoder runs on Android only (runtime gate, not a Cargo
/// feature — `release-android` inherits `release-desktop`, so a feature cannot
/// express it).

/// The platform encoder exists only on Android (runtime gate, not a Cargo
/// feature — `release-android` inherits `release-desktop`).
pub fn supported() -> bool {
    cfg!(target_os = "android")
}

/// Android's MediaCodec/MediaMuxer need no install step: the lane is ready
/// wherever it is supported (the desktop sidecar keeps its own marker probe).
pub fn ready() -> bool {
    cfg!(target_os = "android")
}

#[cfg(target_os = "android")]
pub async fn encode(
    spec: &EncodeSpec,
    total_seconds: f64,
    on_progress: impl Fn(u64, u64) + Send,
    token: &CancellationToken,
) -> Result<Vec<u8>, String> {
    android::encode(spec, total_seconds, on_progress, token).await
}

/// Non-Android hosts never reach this — `ffmpeg::encode` keeps the sidecar path
/// there — so the stub exists only to keep the call shape compilable.
#[cfg(not(target_os = "android"))]
pub async fn encode(
    _spec: &EncodeSpec,
    _total_seconds: f64,
    _on_progress: impl Fn(u64, u64) + Send,
    _token: &CancellationToken,
) -> Result<Vec<u8>, String> {
    Err("platform video encoder is Android-only".to_string())
}

#[cfg(target_os = "android")]
mod android {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicI64, Ordering};
    use std::sync::OnceLock;
    use std::time::Duration;

    use jni::objects::{
        Global, JByteArray, JClass, JClassLoader, JIntArray, JObject, JString, JValue,
    };
    use jni::vm::JavaVM;
    use jni::{jni_sig, jni_str, Env};
    use tokio_util::sync::CancellationToken;

    use super::EncodeSpec;
    use crate::logic::ffmpeg;

    /// `KawaiVideoEncoder` as a global class ref. `Env::find_class` cannot see
    /// APK classes from a native thread (it searches the SYSTEM class loader),
    /// so the app class loader carried by `ndk-context` does the lookup —
    /// the same pattern the `KawaiForeground`/`KawaiHeadless` bridges use.
    static CLASS: OnceLock<Global<JClass<'static>>> = OnceLock::new();

    /// Job ids handed to Kotlin; unique per process so a stale poll can never
    /// address a newer job.
    static NEXT_ID: AtomicI64 = AtomicI64::new(1);

    pub async fn encode(
        spec: &EncodeSpec,
        total_seconds: f64,
        on_progress: impl Fn(u64, u64) + Send,
        token: &CancellationToken,
    ) -> Result<Vec<u8>, String> {
        if spec.shots.is_empty() {
            return Err("tidak ada shot untuk di-encode".to_string());
        }
        let _ = total_seconds;
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let out_path = scratch_path(id);
        if let Some(dir) = out_path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("gagal menyiapkan folder encoder: {e}"))?;
        }

        // 1. Prepare every frame (RGBA → I420) and the per-entry repeat counts.
        //    A still shot is ONE entry held for its narration; a motion shot is
        //    one entry per rendered frame, each held for exactly one video
        //    frame — Kotlin repeats entries, so motion needs no Kotlin change.
        let mut frames: Vec<Vec<u8>> = Vec::new();
        let mut repeats: Vec<i32> = Vec::new();
        let mut wavs: Vec<String> = Vec::with_capacity(spec.shots.len());
        let total_frames: u64 = spec
            .shots
            .iter()
            .map(|s| match &s.frames {
                Some(paths) if !paths.is_empty() => paths.len() as u64,
                _ => ffmpeg::shot_frame_count(s.seconds, spec.fps),
            })
            .sum();
        let mut done = 0_u64;
        for shot in &spec.shots {
            match &shot.frames {
                Some(paths) if !paths.is_empty() => {
                    for path in paths {
                        if token.is_cancelled() {
                            return Err("encode dibatalkan".to_string());
                        }
                        frames.push(decode_i420(path, spec)?);
                        repeats.push(1);
                        done = (done + 1).min(total_frames);
                        on_progress(done, total_frames);
                    }
                }
                _ => {
                    frames.push(decode_i420(&shot.png, spec)?);
                    let count = ffmpeg::shot_frame_count(shot.seconds, spec.fps);
                    repeats.push(count.min(i32::MAX as u64) as i32);
                    done = (done + count).min(total_frames);
                    on_progress(done, total_frames);
                }
            }
            wavs.push(shot.wav.to_string_lossy().into_owned());
        }

        // 2. Hand the job to Kotlin (it returns immediately, work on its own
        //    thread).
        with_env(|env| {
            env.with_local_frame(16, |env| {
                start(env, id, &out_path, spec, &frames, &repeats, &wavs)
            })
        })
        .map_err(|e| format!("encoder start gagal: {e}"))?;

        // 3. Poll until terminal, honouring cancellation. `cancel` signals the
        // Kotlin worker before its handle is forgotten; it owns and removes
        // any partially muxed scratch file.
        let outcome = loop {
            if token.is_cancelled() {
                let _ = with_env(|env| cancel(env, id));
                let _ = with_env(|env| forget(env, id));
                let _ = std::fs::remove_file(&out_path);
                return Err("encode dibatalkan".to_string());
            }
            match with_env(|env| poll(env, id)) {
                Ok(Poll::Running) => tokio::time::sleep(Duration::from_millis(100)).await,
                Ok(Poll::Done) => break Ok(()),
                Ok(Poll::Failed(msg)) => break Err(msg),
                Err(e) => {
                    let _ = with_env(|env| forget(env, id));
                    break Err(format!("encoder poll gagal: {e}"));
                }
            }
        };
        let _ = with_env(|env| forget(env, id));
        outcome?;

        // 4. Read the finished file back and drop the scratch copy.
        let bytes =
            std::fs::read(&out_path).map_err(|e| format!("gagal membaca hasil encode: {e}"))?;
        let _ = std::fs::remove_file(&out_path);
        on_progress(total_frames, total_frames);
        Ok(bytes)
    }

    /// Decode one stored frame PNG to the planar I420 the codec consumes.
    fn decode_i420(path: &Path, spec: &EncodeSpec) -> Result<Vec<u8>, String> {
        let png = std::fs::read(path)
            .map_err(|e| format!("gagal membaca gambar frame {}: {e}", path.display()))?;
        let rgba = kawai_office::store::image_rgba_at(&png, spec.width, spec.height)?;
        ffmpeg::rgba_to_i420(&rgba, spec.width, spec.height)
    }

    /// MediaMuxer writes to app data — never `std::env::temp_dir()`, which a
    /// mobile sandbox does not provide.
    fn scratch_path(id: i64) -> PathBuf {
        kawai_paths::data_root()
            .join("video-encode")
            .join(format!("encode-{id}.mp4"))
    }

    /// Attach the calling (tokio worker) thread to the JVM for the call. A
    /// thread that is already attached only pays a thread-local check.
    fn with_env<T>(f: impl FnOnce(&mut Env<'_>) -> jni::errors::Result<T>) -> jni::errors::Result<T> {
        let ctx = ndk_context::android_context();
        let vm = unsafe { JavaVM::from_raw(ctx.vm().cast()) };
        vm.attach_current_thread(f)
    }

    fn encoder_class(env: &mut Env<'_>) -> jni::errors::Result<&'static Global<JClass<'static>>> {
        if let Some(class) = CLASS.get() {
            return Ok(class);
        }
        let ctx = ndk_context::android_context();
        let context = unsafe { JObject::from_raw(env, ctx.context().cast()) };
        let loader = env
            .call_method(
                &context,
                jni_str!("getClassLoader"),
                jni_sig!(() -> JClassLoader),
                &[],
            )?
            .l()?;
        let loader: JClassLoader = env.cast_local::<JClassLoader>(loader)?;
        let name = env.new_string("pro.kawai.app.KawaiVideoEncoder")?;
        let class: JClass = loader.load_class(env, name)?;
        let global = env.new_global_ref(class)?;
        Ok(CLASS.get_or_init(|| global))
    }

    /// Build the JNI argument arrays and call `encode(...)`. Kotlin copies the
    /// frames into codec input buffers; nothing here is retained past the call.
    fn start(
        env: &mut Env<'_>,
        id: i64,
        out_path: &Path,
        spec: &EncodeSpec,
        frames: &[Vec<u8>],
        repeats: &[i32],
        wavs: &[String],
    ) -> jni::errors::Result<()> {
        let class = encoder_class(env)?;
        let out = env.new_string(out_path.to_string_lossy())?;

        let null = JObject::null();
        let byte_class = env.find_class(jni_str!("[B"))?;
        let frame_arr = env.new_object_array(frames.len() as i32, &byte_class, &null)?;
        for (index, frame) in frames.iter().enumerate() {
            let bytes: JByteArray = env.byte_array_from_slice(frame)?;
            frame_arr.set_element(env, index, &bytes)?;
        }

        let rep_arr: JIntArray = env.new_int_array(repeats.len())?;
        rep_arr.set_region(env, 0, repeats)?;

        let str_class = env.find_class(jni_str!("java/lang/String"))?;
        let wav_arr = env.new_object_array(wavs.len() as i32, &str_class, &null)?;
        for (index, wav) in wavs.iter().enumerate() {
            let path: JString = env.new_string(wav)?;
            wav_arr.set_element(env, index, &path)?;
        }

        env.call_static_method(
            class,
            jni_str!("encode"),
            jni_sig!("(JLjava/lang/String;III[[B[I[Ljava/lang/String;)V"),
            &[
                JValue::Long(id),
                JValue::Object(out.as_ref()),
                JValue::Int(spec.width as i32),
                JValue::Int(spec.height as i32),
                JValue::Int(spec.fps as i32),
                JValue::Object(frame_arr.as_ref()),
                JValue::Object(rep_arr.as_ref()),
                JValue::Object(wav_arr.as_ref()),
            ],
        )?;
        Ok(())
    }

    enum Poll {
        Running,
        Done,
        Failed(String),
    }

    fn poll(env: &mut Env<'_>, id: i64) -> jni::errors::Result<Poll> {
        let class = encoder_class(env)?;
        let value = env.call_static_method(
            class,
            jni_str!("poll"),
            jni_sig!("(J)Ljava/lang/String;"),
            &[JValue::Long(id)],
        )?;
        if value.is_null() {
            return Ok(Poll::Running);
        }
        let object: JObject = value.l()?;
        let string = unsafe { JString::from_raw(env, object.as_raw()) };
        let raw: String = string.mutf8_chars(env)?.into();
        match raw.chars().next() {
            Some('V') => Ok(Poll::Done),
            Some('E') => Ok(Poll::Failed(raw[1..].to_string())),
            _ => Ok(Poll::Failed("encoder: malformed result".to_string())),
        }
    }

    fn cancel(env: &mut Env<'_>, id: i64) -> jni::errors::Result<()> {
        let class = encoder_class(env)?;
        env.call_static_method(class, jni_str!("cancel"), jni_sig!("(J)V"), &[JValue::Long(id)])?;
        Ok(())
    }

    fn forget(env: &mut Env<'_>, id: i64) -> jni::errors::Result<()> {
        let class = encoder_class(env)?;
        env.call_static_method(class, jni_str!("forget"), jni_sig!("(J)V"), &[JValue::Long(id)])?;
        Ok(())
    }
}
