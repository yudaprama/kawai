/** "Listen" — read the deliverable aloud with the on-device speech engine.
 *
 *  Desktop-only for now: the engine has no Android/iOS lane, and the web build
 *  runs no TTS feature at all. `release-android` aliases `release-desktop`, so a
 *  Cargo feature cannot express "desktop only" — the backend answers
 *  `tts_available`, and this hook hides the control unless BOTH that probe and
 *  the platform say yes. A control that can only fail must never be offered.
 *
 *  Playback is plain `<audio>` over a Blob URL built from the base64 WAV the
 *  backend returns; the previous URL is revoked whenever playback ends so a
 *  long session does not pin multi-MB buffers. */

import { useCallback, useEffect, useRef, useState } from "react";

import { base64ToBytes } from "@/lib/base64";
import { errText, synthesizeSpeech, ttsAvailable } from "@/lib/api";
import { platform } from "@/platform";
import { clipForSpeech, markdownToSpeechText } from "@/features/workbench/lib/speech-text";

export type SpeechStatus = "idle" | "loading" | "playing";

/** One probe per app session: availability is a build/host property, and every
 *  deliverable mounts its own viewer. A FAILED probe is not cached — a
 *  transient IPC error must not hide the control until the app restarts. */
let availabilityProbe: Promise<boolean> | null = null;
function probeAvailability(): Promise<boolean> {
  availabilityProbe ??= ttsAvailable().catch(() => {
    availabilityProbe = null;
    return false;
  });
  return availabilityProbe;
}

export interface SpeechController {
  /** The engine exists AND this host can run it. */
  available: boolean;
  status: SpeechStatus;
  /** Plain line for the toolbar when synthesis or playback failed. */
  error: string | null;
  /** The deliverable was longer than the engine's cap — only the first part
   *  is read; the toolbar says so instead of pretending otherwise. */
  truncated: boolean;
  toggle: () => void;
  stop: () => void;
}

export function useSpeech(markdown: string): SpeechController {
  const [available, setAvailable] = useState(false);
  const [status, setStatus] = useState<SpeechStatus>("idle");
  const [error, setError] = useState<string | null>(null);
  const [truncated, setTruncated] = useState(false);
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const urlRef = useRef<string | null>(null);
  /** The markdown this controller speaks or last spoke — a new deliverable
   *  must stop the old audio and drop its error line. */
  const sourceRef = useRef(markdown);

  const teardown = useCallback(() => {
    const audio = audioRef.current;
    if (audio != null) {
      audio.onended = null;
      audio.onerror = null;
      audio.pause();
      audio.src = "";
      audioRef.current = null;
    }
    if (urlRef.current != null) {
      URL.revokeObjectURL(urlRef.current);
      urlRef.current = null;
    }
  }, []);

  const stop = useCallback(() => {
    teardown();
    setStatus("idle");
  }, [teardown]);

  useEffect(() => {
    if (platform.target !== "desktop") return;
    let cancelled = false;
    void probeAvailability().then((ok) => {
      if (!cancelled) setAvailable(ok);
    });
    return () => {
      cancelled = true;
    };
  }, []);

  // A different body (a translation, another run) ends playback — hearing the
  // previous document under the new heading reads as broken.
  useEffect(() => {
    if (sourceRef.current === markdown) return;
    sourceRef.current = markdown;
    teardown();
    setStatus("idle");
    setError(null);
    setTruncated(false);
  }, [markdown, teardown]);

  // Unmount cleanup: never leave audio playing behind a closed viewer.
  useEffect(() => teardown, [teardown]);

  const start = useCallback(async () => {
    const source = markdown;
    const clipped = clipForSpeech(markdownToSpeechText(markdown));
    if (clipped.text.length === 0) {
      setError("Nothing to read in this deliverable.");
      return;
    }
    setStatus("loading");
    setError(null);
    setTruncated(clipped.truncated);
    try {
      const b64 = await synthesizeSpeech(clipped.text);
      // The body may have changed while the engine worked.
      if (sourceRef.current !== source) return;
      teardown();
      const url = URL.createObjectURL(new Blob([base64ToBytes(b64)], { type: "audio/wav" }));
      urlRef.current = url;
      const audio = new Audio(url);
      audioRef.current = audio;
      audio.onended = () => {
        setStatus("idle");
        teardown();
      };
      audio.onerror = () => {
        setError("Playback failed — the audio could not be played.");
        setStatus("idle");
        teardown();
      };
      await audio.play();
      setStatus("playing");
    } catch (err) {
      if (sourceRef.current !== source) return;
      setError(errText(err));
      setStatus("idle");
      teardown();
    }
  }, [markdown, teardown]);

  const toggle = useCallback(() => {
    if (status === "playing") {
      stop();
      return;
    }
    // A synthesis in flight has no cancel path — a second press is a no-op
    // rather than a second engine call.
    if (status === "loading") return;
    void start();
  }, [status, start, stop]);

  return { available, status, error, truncated, toggle, stop };
}
