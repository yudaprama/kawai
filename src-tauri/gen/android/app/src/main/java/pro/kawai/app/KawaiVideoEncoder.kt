package pro.kawai.app

import android.graphics.ImageFormat
import android.media.Image
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.media.MediaMuxer
import android.util.Log
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.ConcurrentHashMap

/**
 * Platform video encoder for the storyboard video lane, called from Rust over
 * JNI by name (`src-tauri/src/logic/video_encoder.rs`) — so this class must
 * survive R8, see proguard-rules.pro.
 *
 * Android forbids executing a sidecar binary from writable app storage
 * (W^X since Android 10), so the desktop FFmpeg sidecar has no Android twin.
 * Instead the platform's own hardware/software encoders do the work:
 * MediaCodec (AVC) for the video track, MediaCodec (AAC) for the narration
 * track, and MediaMuxer writes ONE MP4.
 *
 * The encode runs on a background thread; Rust polls `poll(id)` for
 * `"V"` (done), `"E<msg>"` (failed) or `null` (running). Frames arrive as
 * I420 (planar YUV420) byte arrays — the layout Rust's `rgba_to_i420`
 * produces and `COLOR_FormatYUV420Flexible` consumes. Codecs and the muxer
 * are always released in `finally`, so a failed or cancelled run never leaks
 * a live encoder.
 */
object KawaiVideoEncoder {
  private const val TAG = "KawaiVideoEncoder"
  private const val TIMEOUT_US = 20_000L
  private const val AAC_FRAME_SAMPLES = 1024

  private class Job(val id: Long) {
    @Volatile var done = false
    @Volatile var cancelled = false
    @Volatile var error: String? = null
  }

  private val jobs = ConcurrentHashMap<Long, Job>()

  /** Start encoding `frames` (I420) into `outPath`. Returns immediately. */
  @JvmStatic
  fun encode(
    id: Long,
    outPath: String,
    width: Int,
    height: Int,
    fps: Int,
    frames: Array<ByteArray>,
    repeats: IntArray,
    wavPaths: Array<String>,
  ) {
    if (frames.isEmpty() || frames.size != repeats.size) {
      val job = Job(id)
      job.error = "frame/repeat count mismatch"
      jobs[id] = job
      return
    }
    val job = Job(id)
    jobs[id] = job
    Thread({
      try {
        run(outPath, width, height, fps, frames, repeats, wavPaths) { job.cancelled }
        if (job.cancelled) File(outPath).delete() else job.done = true
      } catch (t: Throwable) {
        if (job.cancelled) {
          File(outPath).delete()
        } else {
          Log.w(TAG, "encode failed", t)
          job.error = t.message ?: t.toString()
        }
      }
    }, "kawai-video-$id").start()
  }

  /** `"V"` done, `"E<msg>"` failed, `null` still running. */
  @JvmStatic
  fun poll(id: Long): String? {
    val job = jobs[id] ?: return "Eencoder job not found"
    val err = job.error
    if (err != null) {
      jobs.remove(id)
      return "E$err"
    }
    if (job.done) {
      jobs.remove(id)
      return "V"
    }
    return null
  }

  /** Signal a worker to stop and discard its partial output. */
  @JvmStatic
  fun cancel(id: Long) {
    jobs[id]?.cancelled = true
  }

  /** Drop a completed or cancelled run's handle. */
  @JvmStatic
  fun forget(id: Long) {
    jobs.remove(id)
  }


  // ---- encode ----

  private class Sample(val data: ByteArray, val ptsUs: Long, val key: Boolean)

  private fun run(
    outPath: String,
    width: Int,
    height: Int,
    fps: Int,
    frames: Array<ByteArray>,
    repeats: IntArray,
    wavPaths: Array<String>,
    cancelled: () -> Boolean,
  ) {
    val video = encodeVideo(width, height, fps, frames, repeats, cancelled)
    if (cancelled()) return
    val audio = encodeAudio(wavPaths, cancelled)
    if (cancelled()) return
    mux(outPath, video, audio, cancelled)
  }

  private class EncodedTrack(val format: MediaFormat, val samples: List<Sample>)

  private fun encodeVideo(
    width: Int,
    height: Int,
    fps: Int,
    frames: Array<ByteArray>,
    repeats: IntArray,
    cancelled: () -> Boolean,
  ): EncodedTrack {
    val format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, width, height)
    format.setInteger(
      MediaFormat.KEY_COLOR_FORMAT,
      MediaCodecInfo.CodecCapabilities.COLOR_FormatYUV420Flexible,
    )
    format.setInteger(MediaFormat.KEY_BIT_RATE, bitrateFor(width, height, fps))
    format.setInteger(MediaFormat.KEY_FRAME_RATE, fps)
    format.setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 1)

    val codec = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
    val samples = ArrayList<Sample>()
    try {
      codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
      codec.start()
      val yuvSize = width * height * 3 / 2
      val info = MediaCodec.BufferInfo()
      val totalFrames = repeats.sum()
      var frameIndex = 0
      var shot = 0
      var leftInShot = repeats[0]
      var yuv = frames[0]
      var fedEos = false
      var outFormat: MediaFormat? = null

      while (true) {
        if (cancelled()) return EncodedTrack(outFormat ?: codec.outputFormat, samples)
        if (!fedEos) {
          val inIdx = codec.dequeueInputBuffer(TIMEOUT_US)
          if (inIdx >= 0) {
            val image = codec.getInputImage(inIdx)
            if (image == null) {
              throw IllegalStateException("encoder did not expose an input image")
            }
            copyI420(yuv, width, height, image)
            val ptsUs = frameIndex.toLong() * 1_000_000L / fps
            if (frameIndex == totalFrames - 1) {
              codec.queueInputBuffer(
                inIdx, 0, yuvSize, ptsUs, MediaCodec.BUFFER_FLAG_END_OF_STREAM,
              )
              fedEos = true
            } else {
              codec.queueInputBuffer(inIdx, 0, yuvSize, ptsUs, 0)
              frameIndex++
              leftInShot--
              if (leftInShot == 0 && shot < repeats.size - 1) {
                shot++
                leftInShot = repeats[shot]
                yuv = frames[shot]
              }
            }
          }
        }

        val outIdx = codec.dequeueOutputBuffer(info, TIMEOUT_US)
        when {
          outIdx == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED -> outFormat = codec.outputFormat
          outIdx >= 0 -> {
            val buffer = codec.getOutputBuffer(outIdx)
            if (buffer != null && info.size > 0 &&
              (info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG) == 0
            ) {
              val data = ByteArray(info.size)
              buffer.position(info.offset)
              buffer.get(data, 0, info.size)
              val key = (info.flags and MediaCodec.BUFFER_FLAG_KEY_FRAME) != 0
              samples.add(Sample(data, info.presentationTimeUs, key))
            }
            codec.releaseOutputBuffer(outIdx, false)
            if ((info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0) {
              break
            }
          }
        }
      }
      return EncodedTrack(outFormat ?: codec.outputFormat, samples)
    } finally {
      try {
        codec.stop()
      } catch (_: Throwable) {
      }
      codec.release()
    }
  }

  private fun encodeAudio(wavPaths: Array<String>, cancelled: () -> Boolean): EncodedTrack? {
    if (wavPaths.isEmpty()) return null
    var sampleRate = 44100
    val pcm = ArrayList<Byte>()
    for (path in wavPaths) {
      val (rate, data) = readWavPcm(path)
      sampleRate = rate
      for (b in data) pcm.add(b)
    }
    val pcmBytes = ByteArray(pcm.size)
    for (i in pcm.indices) pcmBytes[i] = pcm[i]

    val format = MediaFormat.createAudioFormat(MediaFormat.MIMETYPE_AUDIO_AAC, sampleRate, 1)
    format.setInteger(
      MediaFormat.KEY_AAC_PROFILE,
      MediaCodecInfo.CodecProfileLevel.AACObjectLC,
    )
    format.setInteger(MediaFormat.KEY_BIT_RATE, 128_000)
    format.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, 16_384)

    val codec = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_AUDIO_AAC)
    val samples = ArrayList<Sample>()
    try {
      codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
      codec.start()
      val info = MediaCodec.BufferInfo()
      val bytesPerFrame = AAC_FRAME_SAMPLES * 2 // mono, 16-bit
      val totalFrames = ((pcmBytes.size + bytesPerFrame - 1) / bytesPerFrame).coerceAtLeast(1)
      var frameIndex = 0
      var fedEos = false
      var outFormat: MediaFormat? = null

      while (true) {
        if (cancelled()) return null
        if (!fedEos) {
          val inIdx = codec.dequeueInputBuffer(TIMEOUT_US)
          if (inIdx >= 0) {
            val buffer = codec.getInputBuffer(inIdx)!!
            buffer.clear()
            val start = frameIndex * bytesPerFrame
            val end = minOf(start + bytesPerFrame, pcmBytes.size)
            val chunk = if (end > start) pcmBytes.copyOfRange(start, end) else ByteArray(0)
            buffer.put(chunk)
            // Zero-pad the tail so every AAC frame is a full 1024 samples.
            repeat(bytesPerFrame - chunk.size) { buffer.put(0) }
            val ptsUs = frameIndex.toLong() * AAC_FRAME_SAMPLES * 1_000_000L / sampleRate
            if (frameIndex == totalFrames - 1) {
              codec.queueInputBuffer(
                inIdx, 0, bytesPerFrame, ptsUs, MediaCodec.BUFFER_FLAG_END_OF_STREAM,
              )
              fedEos = true
            } else {
              codec.queueInputBuffer(inIdx, 0, bytesPerFrame, ptsUs, 0)
              frameIndex++
            }
          }
        }

        val outIdx = codec.dequeueOutputBuffer(info, TIMEOUT_US)
        when {
          outIdx == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED -> outFormat = codec.outputFormat
          outIdx >= 0 -> {
            val buffer = codec.getOutputBuffer(outIdx)
            if (buffer != null && info.size > 0 &&
              (info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG) == 0
            ) {
              val data = ByteArray(info.size)
              buffer.position(info.offset)
              buffer.get(data, 0, info.size)
              samples.add(Sample(data, info.presentationTimeUs, false))
            }
            codec.releaseOutputBuffer(outIdx, false)
            if ((info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0) {
              break
            }
          }
        }
      }
      val fmt = outFormat ?: codec.outputFormat
      return EncodedTrack(fmt, samples)
    } finally {
      try {
        codec.stop()
      } catch (_: Throwable) {
      }
      codec.release()
    }
  }

  private fun mux(
    outPath: String,
    video: EncodedTrack,
    audio: EncodedTrack?,
    cancelled: () -> Boolean,
  ) {
    val file = File(outPath)
    file.parentFile?.mkdirs()
    val muxer = MediaMuxer(outPath, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
    try {
      val videoTrack = muxer.addTrack(video.format)
      val audioTrack = if (audio != null) muxer.addTrack(audio.format) else -1
      muxer.start()

      // Merge the tracks by presentation time: MediaMuxer wants
      // monotonically increasing PTS per track and interleaves the samples.
      data class Tagged(val ptsUs: Long, val track: Int, val sample: Sample)
      val merged = ArrayList<Tagged>(video.samples.size + (audio?.samples?.size ?: 0))
      for (s in video.samples) merged.add(Tagged(s.ptsUs, videoTrack, s))
      if (audio != null) {
        for (s in audio.samples) merged.add(Tagged(s.ptsUs, audioTrack, s))
      }
      merged.sortBy { it.ptsUs }
      val info = MediaCodec.BufferInfo()
      for (t in merged) {
        if (cancelled()) return
        val buffer = ByteBuffer.wrap(t.sample.data)
        // MPEG4Writer DROPS every video sample until it sees a key frame
        // ("Video skip non-key frame"), so the codec's flag must survive.
        val flags = if (t.sample.key) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0
        info.set(0, t.sample.data.size, t.sample.ptsUs, flags)
        muxer.writeSampleData(t.track, buffer, info)
      }
    } finally {
      try {
        muxer.stop()
      } catch (t: Throwable) {
        Log.w(TAG, "muxer stop failed", t)
      }
      muxer.release()
    }
  }

  // ---- helpers ----

  private fun bitrateFor(width: Int, height: Int, fps: Int): Int {
    val bits = width.toLong() * height.toLong() * fps.toLong() / 12L
    return bits.coerceIn(1_000_000L, 20_000_000L).toInt()
  }

  private fun copyI420(yuv: ByteArray, width: Int, height: Int, image: Image) {
    val ySize = width * height
    val uvW = width / 2
    val uvH = height / 2
    val uSize = uvW * uvH
    val planes = image.planes
    copyPlane(yuv, 0, width, height, planes[0], 0)
    if (planes.size >= 3) {
      copyPlane(yuv, ySize, uvW, uvH, planes[1], 0)
      copyPlane(yuv, ySize + uSize, uvW, uvH, planes[2], 0)
    } else {
      // Semi-planar (NV12/NV21): one interleaved UV plane.
      copyPlane(yuv, ySize, uvW, uvH, planes[1], 0)
      copyPlane(yuv, ySize + uSize, uvW, uvH, planes[1], 1)
    }
  }

  /** Copy a tightly packed source plane (1 byte/pixel) into a JNI `Image`
   *  plane, honouring the plane's row/pixel strides and an optional byte
   *  offset within an interleaved plane. */
  private fun copyPlane(
    src: ByteArray,
    srcOffset: Int,
    width: Int,
    height: Int,
    plane: Image.Plane,
    dstByteOffset: Int,
  ) {
    val buffer = plane.buffer
    val rowStride = plane.rowStride
    val pixelStride = plane.pixelStride
    for (row in 0 until height) {
      val base = row * rowStride + dstByteOffset
      var dst = srcOffset + row * width
      for (col in 0 until width) {
        buffer.put(base + col * pixelStride, src[dst])
        dst++
      }
    }
  }

  /** Parse a RIFF/WAVE PCM16 file into `(sampleRate, mono pcm16)`. */
  private fun readWavPcm(path: String): Pair<Int, ByteArray> {
    val bytes = File(path).readBytes()
    require(bytes.size >= 44) { "wav too short" }
    require(bytes[0] == 'R'.code.toByte() && bytes[1] == 'I'.code.toByte()) { "not a wav" }
    var pos = 12
    var sampleRate = 44100
    var channels = 1
    var data = ByteArray(0)
    while (pos + 8 <= bytes.size) {
      val id = String(bytes, pos, 4, Charsets.US_ASCII)
      val size = leInt(bytes, pos + 4)
      val body = pos + 8
      when (id) {
        "fmt " -> {
          if (body + 16 <= bytes.size) {
            channels = leShort(bytes, body + 2)
            sampleRate = leInt(bytes, body + 4)
          }
        }
        "data" -> {
          val end = minOf(body + size, bytes.size)
          if (end > body) data = bytes.copyOfRange(body, end)
        }
      }
      pos = body + size + (size and 1)
    }
    require(sampleRate > 0) { "wav has no fmt chunk" }
    if (channels > 1) {
      val frames = data.size / (channels * 2)
      val mono = ByteArray(frames * 2)
      for (i in 0 until frames) {
        var sum = 0
        for (c in 0 until channels) {
          val lo = data[(i * channels + c) * 2].toInt() and 0xff
          val hi = data[(i * channels + c) * 2 + 1].toInt()
          sum += (hi shl 8) or lo
        }
        val avg = sum / channels
        mono[i * 2] = (avg and 0xff).toByte()
        mono[i * 2 + 1] = ((avg shr 8) and 0xff).toByte()
      }
      return sampleRate to mono
    }
    return sampleRate to data
  }

  private fun leInt(b: ByteArray, at: Int): Int =
    (b[at].toInt() and 0xff) or
      ((b[at + 1].toInt() and 0xff) shl 8) or
      ((b[at + 2].toInt() and 0xff) shl 16) or
      ((b[at + 3].toInt() and 0xff) shl 24)

  private fun leShort(b: ByteArray, at: Int): Int =
    (b[at].toInt() and 0xff) or ((b[at + 1].toInt() and 0xff) shl 8)
}
