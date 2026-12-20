package pro.kawai.app

import android.graphics.ImageFormat
import android.media.Image
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.media.MediaMuxer
import android.util.Log
import java.io.BufferedInputStream
import java.io.BufferedOutputStream
import java.io.Closeable
import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.nio.ByteBuffer
import java.util.concurrent.ConcurrentHashMap

/**
 * Platform video encoder for the storyboard video lane, called from Rust over
 * JNI by name (`src-tauri/src/logic/video_encoder.rs`) — so this class must
 * survive R8, see proguard-rules.pro.
 *
 * Android forbids executing a sidecar binary from writable app storage
 * (W^X since Android 10), so the desktop in-process FFmpeg encode has no
 * Android twin. Instead the platform's own hardware/software encoders do
 * the work: MediaCodec (AVC) for the video track, MediaCodec (AAC) for the
 * narration track, and MediaMuxer writes ONE MP4.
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

  private class EncodedTrack(val format: MediaFormat, val spool: File, val samples: Int)

  /** Bounded-memory packet spool. Codec output buffers are only valid until
   * released, so each packet moves directly to this file, then muxing reads
   * only the next video and audio packet at a time. */
  private class TrackSpool(file: File) : Closeable {
    private val out = DataOutputStream(BufferedOutputStream(FileOutputStream(file)))
    private val copyBuffer = ByteArray(64 * 1024)
    var samples = 0
      private set

    fun write(buffer: ByteBuffer, info: MediaCodec.BufferInfo) {
      out.writeLong(info.presentationTimeUs)
      out.writeInt(info.flags)
      out.writeInt(info.size)
      buffer.position(info.offset)
      var left = info.size
      while (left > 0) {
        val count = minOf(left, copyBuffer.size)
        buffer.get(copyBuffer, 0, count)
        out.write(copyBuffer, 0, count)
        left -= count
      }
      samples++
    }

    override fun close() = out.close()
  }

  private class TrackReader(file: File, private var remaining: Int) : Closeable {
    private val input = DataInputStream(BufferedInputStream(FileInputStream(file)))
    private var data = ByteArray(0)
    var ptsUs = 0L
      private set
    var flags = 0
      private set
    var size = 0
      private set

    fun next(): Boolean {
      if (remaining == 0) return false
      ptsUs = input.readLong()
      flags = input.readInt()
      size = input.readInt()
      require(size >= 0) { "negative encoded packet size" }
      if (data.size < size) data = ByteArray(size)
      input.readFully(data, 0, size)
      remaining--
      return true
    }

    fun writeTo(muxer: MediaMuxer, track: Int, info: MediaCodec.BufferInfo) {
      info.set(0, size, ptsUs, flags)
      muxer.writeSampleData(track, ByteBuffer.wrap(data, 0, size), info)
    }

    override fun close() = input.close()
  }

  private class WavPcm private constructor(
    private val input: BufferedInputStream,
    val sampleRate: Int,
    private val channels: Int,
    private var bytesRemaining: Long,
  ) : Closeable {
    private val frame = ByteArray(channels * 2)
    val exhausted: Boolean
      get() = bytesRemaining == 0L


    /** Copies at most [length] PCM16 mono bytes, downmixing interleaved WAV input. */
    fun readMono(dst: ByteArray, offset: Int, length: Int): Int {
      if (bytesRemaining == 0L) return 0
      require(length % 2 == 0) { "PCM output must contain complete samples" }
      if (channels == 1) {
        val requested = minOf(length.toLong(), bytesRemaining).toInt() and -2
        var copied = 0
        while (copied < requested) {
          val read = input.read(dst, offset + copied, requested - copied)
          if (read <= 0) break
          copied += read
        }
        bytesRemaining -= copied.toLong()
        return copied
      }

      var copied = 0
      while (copied + 2 <= length && bytesRemaining >= frame.size) {
        readFully(input, frame, 0, frame.size)
        bytesRemaining -= frame.size.toLong()
        var sum = 0
        for (channel in 0 until channels) {
          val at = channel * 2
          sum += (frame[at + 1].toInt() shl 8) or (frame[at].toInt() and 0xff)
        }
        val sample = sum / channels
        dst[offset + copied] = (sample and 0xff).toByte()
        dst[offset + copied + 1] = ((sample shr 8) and 0xff).toByte()
        copied += 2
      }
      return copied
    }

    override fun close() = input.close()

    companion object {
      fun open(path: String): WavPcm {
        val input = BufferedInputStream(FileInputStream(path))
        try {
          val riff = ByteArray(12)
          readFully(input, riff, 0, riff.size)
          require(String(riff, 0, 4, Charsets.US_ASCII) == "RIFF") { "not a wav" }
          require(String(riff, 8, 4, Charsets.US_ASCII) == "WAVE") { "not a wav" }
          var sampleRate = 0
          var channels = 0
          while (true) {
            val header = ByteArray(8)
            readFully(input, header, 0, header.size)
            val id = String(header, 0, 4, Charsets.US_ASCII)
            val length = leInt(header, 4).toLong() and 0xffff_ffffL
            if (id == "fmt ") {
              require(length >= 16) { "wav fmt chunk too short" }
              val fmt = ByteArray(16)
              readFully(input, fmt, 0, fmt.size)
              channels = leShort(fmt, 2)
              sampleRate = leInt(fmt, 4)
              skipFully(input, length - fmt.size)
            } else if (id == "data") {
              require(sampleRate > 0 && channels > 0) { "wav has no fmt chunk" }
              return WavPcm(input, sampleRate, channels, length)
            } else {
              skipFully(input, length)
            }
            if (length and 1L != 0L) skipFully(input, 1)
          }
        } catch (t: Throwable) {
          input.close()
          throw t
        }
      }
    }
  }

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
    val out = File(outPath)
    out.parentFile?.mkdirs()
    val videoSpool = File(out.parentFile, "${out.name}.video")
    val audioSpool = File(out.parentFile, "${out.name}.audio")
    videoSpool.delete()
    audioSpool.delete()
    try {
      val video = encodeVideo(width, height, fps, frames, repeats, videoSpool, cancelled)
      if (cancelled()) return
      val audio = encodeAudio(wavPaths, audioSpool, cancelled)
      if (cancelled()) return
      mux(outPath, video, audio, cancelled)
    } finally {
      videoSpool.delete()
      audioSpool.delete()
    }
  }

  private fun encodeVideo(
    width: Int,
    height: Int,
    fps: Int,
    frames: Array<ByteArray>,
    repeats: IntArray,
    spoolFile: File,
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
    try {
      codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
      codec.start()
      TrackSpool(spoolFile).use { spool ->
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
          if (cancelled()) return EncodedTrack(outFormat ?: codec.outputFormat, spoolFile, spool.samples)
          if (!fedEos) {
            val inIdx = codec.dequeueInputBuffer(TIMEOUT_US)
            if (inIdx >= 0) {
              val image = codec.getInputImage(inIdx)
                ?: throw IllegalStateException("encoder did not expose an input image")
              copyI420(yuv, width, height, image)
              val ptsUs = frameIndex.toLong() * 1_000_000L / fps
              if (frameIndex == totalFrames - 1) {
                codec.queueInputBuffer(inIdx, 0, yuvSize, ptsUs, MediaCodec.BUFFER_FLAG_END_OF_STREAM)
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
              ) spool.write(buffer, info)
              codec.releaseOutputBuffer(outIdx, false)
              if ((info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0) break
            }
          }
        }
        return EncodedTrack(outFormat ?: codec.outputFormat, spoolFile, spool.samples)
      }
    } finally {
      try {
        codec.stop()
      } catch (_: Throwable) {
      }
      codec.release()
    }
  }

  private fun encodeAudio(
    wavPaths: Array<String>,
    spoolFile: File,
    cancelled: () -> Boolean,
  ): EncodedTrack? {
    if (wavPaths.isEmpty()) return null
    val inputs = wavPaths.map { WavPcm.open(it) }
    try {
      val sampleRate = inputs.first().sampleRate
      require(inputs.all { it.sampleRate == sampleRate }) { "all narration WAV files must use one sample rate" }
      val format = MediaFormat.createAudioFormat(MediaFormat.MIMETYPE_AUDIO_AAC, sampleRate, 1)
      format.setInteger(MediaFormat.KEY_AAC_PROFILE, MediaCodecInfo.CodecProfileLevel.AACObjectLC)
      format.setInteger(MediaFormat.KEY_BIT_RATE, 128_000)
      format.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, 16_384)

      val codec = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_AUDIO_AAC)
      try {
        codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
        codec.start()
        TrackSpool(spoolFile).use { spool ->
          val info = MediaCodec.BufferInfo()
          val bytesPerFrame = AAC_FRAME_SAMPLES * 2 // mono, 16-bit
          val pcm = ByteArray(bytesPerFrame)
          var inputIndex = 0
          var frameIndex = 0
          var fedAny = false
          var fedEos = false
          var outFormat: MediaFormat? = null

          while (true) {
            if (cancelled()) return null
            if (!fedEos) {
              val inIdx = codec.dequeueInputBuffer(TIMEOUT_US)
              if (inIdx >= 0) {
                var copied = 0
                while (copied < pcm.size && inputIndex < inputs.size) {
                  val count = inputs[inputIndex].readMono(pcm, copied, pcm.size - copied)
                  if (count == 0) inputIndex++ else copied += count
                }
                while (inputIndex < inputs.size && inputs[inputIndex].exhausted) inputIndex++
                val ptsUs = frameIndex.toLong() * AAC_FRAME_SAMPLES * 1_000_000L / sampleRate
                if (copied == 0) {
                  if (!fedAny) return null
                  codec.queueInputBuffer(inIdx, 0, 0, ptsUs, MediaCodec.BUFFER_FLAG_END_OF_STREAM)
                  fedEos = true
                } else {
                  val buffer = codec.getInputBuffer(inIdx)!!
                  buffer.clear()
                  buffer.put(pcm, 0, copied)
                  repeat(pcm.size - copied) { buffer.put(0) }
                  val flags = if (inputIndex == inputs.size) MediaCodec.BUFFER_FLAG_END_OF_STREAM else 0
                  codec.queueInputBuffer(inIdx, 0, pcm.size, ptsUs, flags)
                  fedAny = true
                  fedEos = flags != 0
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
                ) spool.write(buffer, info)
                codec.releaseOutputBuffer(outIdx, false)
                if ((info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0) break
              }
            }
          }
          return EncodedTrack(outFormat ?: codec.outputFormat, spoolFile, spool.samples)
        }
      } finally {
        try {
          codec.stop()
        } catch (_: Throwable) {
        }
        codec.release()
      }
    } finally {
      inputs.forEach { it.close() }
    }
  }

  private fun mux(
    outPath: String,
    video: EncodedTrack,
    audio: EncodedTrack?,
    cancelled: () -> Boolean,
  ) {
    val muxer = MediaMuxer(outPath, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
    var started = false
    var audioReader: TrackReader? = null
    try {
      val videoTrack = muxer.addTrack(video.format)
      val audioTrack = if (audio != null) muxer.addTrack(audio.format) else -1
      muxer.start()
      started = true
      TrackReader(video.spool, video.samples).use { videoReader ->
        if (audio != null) audioReader = TrackReader(audio.spool, audio.samples)
        var hasVideo = videoReader.next()
        var hasAudio = audioReader?.next() ?: false
        val info = MediaCodec.BufferInfo()
        while (hasVideo || hasAudio) {
          if (cancelled()) return
          if (hasVideo && (!hasAudio || videoReader.ptsUs <= audioReader!!.ptsUs)) {
            videoReader.writeTo(muxer, videoTrack, info)
            hasVideo = videoReader.next()
          } else {
            audioReader!!.writeTo(muxer, audioTrack, info)
            hasAudio = audioReader!!.next()
          }
        }
      }
    } finally {
      audioReader?.close()
      if (started) {
        try {
          muxer.stop()
        } catch (t: Throwable) {
          Log.w(TAG, "muxer stop failed", t)
        }
      }
      muxer.release()
    }
  }

  private fun readFully(input: BufferedInputStream, bytes: ByteArray, offset: Int, length: Int) {
    var at = offset
    val end = offset + length
    while (at < end) {
      val read = input.read(bytes, at, end - at)
      if (read < 0) throw IllegalArgumentException("truncated wav")
      at += read
    }
  }

  private fun skipFully(input: BufferedInputStream, count: Long) {
    var left = count
    while (left > 0) {
      val skipped = input.skip(left)
      if (skipped > 0) {
        left -= skipped
      } else if (input.read() >= 0) {
        left--
      } else {
        throw IllegalArgumentException("truncated wav")
      }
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
    if (pixelStride == 1) {
      if (dstByteOffset == 0 && rowStride == width) {
        buffer.position(0)
        buffer.put(src, srcOffset, width * height)
        return
      }
      for (row in 0 until height) {
        buffer.position(row * rowStride + dstByteOffset)
        buffer.put(src, srcOffset + row * width, width)
      }
      return
    }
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
