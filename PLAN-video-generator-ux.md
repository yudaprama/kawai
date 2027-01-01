# Video Generator UX Simplification Plan

## Goal

Make the Video and Animation workflows understandable without requiring users to know editor or engine terminology. The first screen should ask what the user wants to accomplish, not expose every available tool at once.

## Current UX problem

The Video generator combines several different jobs in one form:

- Generate a clip with an AI video model.
- Create an AI Short with a shot plan, per-shot narration, motion, voice, and video rendering. The existing Studio currently requires a Library still for each shot; this is an implementation constraint, not a user-facing definition of what an AI Short is.
- Edit existing media with a simple form or a multi-track timeline.
- Record narration.
- Transcribe media and export subtitle files.

These sections currently appear as accordions alongside the primary generation form. Their different purposes and the overlap between **Edit Video** and **Timeline** are not obvious before opening them.

## Proposed information architecture

The Video area has two top-level modes:

### 1. Buat

Show a short prompt, **“Mau membuat apa?”**, followed by three choices:

1. **Video dengan AI** — create a clip from a prompt, image, or source video. This is the primary/default choice and opens the existing video-generation form.
2. **AI Short** — create a short-form video by planning shots, narration, motion, and voice. Opens AI Shorts Studio. Do not define the concept as “a video made from images.”
3. **Animasi penjelasan** — create a diagram or explanatory animation from a prompt or scene. Opens the existing Animation lane.

Keep model, duration, aspect ratio, and other generation controls inside the selected workflow instead of showing them before the user picks a goal.

### 2. Edit media

Start with **“Sudah punya media?”** and four clearly labeled actions:

- **Edit cepat** — the current Edit Video form: order clips, trim, add audio, and export.
- **Timeline** — the multi-track editor for moving and trimming clips, effects, transitions, audio, transforms, and keyframes.
- **Rekam narasi** — record microphone input to a WAV stored in the Library.
- **Transkrip / subtitle** — transcribe existing audio/video and export text, SRT, or VTT.

The labels should describe the result. Avoid making users choose based only on implementation terms such as “NLE” or “captions.”

## Proposed screen behavior

1. Entering Video opens **Buat** and presents the three goal cards. Do not render the Edit Video, Timeline, Transcript, and Voice Recorder accordions in this initial view.
2. Choosing a card opens that workflow. Provide a visible **Kembali ke pilihan** action so switching tasks is easy.
3. Keep each workflow's existing controls and backend operation unchanged in the first UX pass; this is an information-architecture and navigation change, not a media-engine rewrite.
4. Selecting **Edit media** displays the four actions above. Open only the selected tool; do not stack all tool forms on screen.
5. Where supported, make the next step explicit:
   - Voice recording is saved to the Library; the user can then add it to an edit or timeline.
   - Transcription produces text and subtitle files; it does not imply subtitles are burned into the video.
   - AI Shorts Studio is a shot-planning and narrated-video workflow, not a general-purpose footage editor. Current implementation requires one Library still per shot and synthesizes each shot’s narration before encoding; keep that asset requirement as setup guidance, not as the definition of “AI Short.” The Studio does not itself generate those stills.
   - Timeline is the detailed editor; Edit cepat is the simpler sequential assembly path.

## Naming and helper text

| Existing area | Proposed user-facing label | Helper text |
|---|---|---|
| Video generation form | Video dengan AI | Buat klip dari prompt, gambar, atau video sumber. |
| AI Short Studio | AI Short | Rancang shot, narasi, gerak, dan voice untuk video pendek. Saat ini setiap shot membutuhkan still dari Library; jangan menyebut produk ini sebagai video yang “dibuat dari gambar.” |
| Animation lane | Animasi penjelasan | Buat diagram atau animasi dari deskripsi atau scene. |
| Edit Video | Edit cepat | Potong dan gabungkan klip, tambahkan audio, lalu ekspor. |
| Timeline | Timeline | Atur banyak track, efek, transisi, dan keyframe. |
| Voice Recorder | Rekam narasi | Rekaman disimpan ke Library sebagai audio. |
| Captions | Transkrip / subtitle | Buat transkrip dan ekspor SRT/VTT; timing segmen dapat berupa estimasi. |

## Implementation boundaries

- Reuse the existing workflow components and operations: `VideoGenerator`, `AiShortsStudio`, `AnimationGenerator`, `EditSection`, `TimelineSection`, `VoiceoverSection`, and `CaptionsSection`.
- Keep existing platform/build availability gates. Do not expose a choice on a platform where its workflow is unavailable.
- Preserve saved projects, Library behavior, cancellation, and generation results.
- Avoid changing backend contracts or claiming subtitle burn-in/precise word timing unless those capabilities are implemented separately.
- Keep this plan focused on the Video and Animation entry points; do not redesign the global Generator navigation.

## Suggested implementation phases

### Phase 1 — Entry-point simplification

- Add the **Buat / Edit media** mode switch in the Video area.
- Add the three goal cards in Buat.
- Route each card to the corresponding existing workflow.
- Add a return action to the choice screen.

### Phase 2 — Edit-media chooser

- Add the four Edit media actions.
- Open one selected tool at a time.
- Rename Edit Video to Edit cepat in the visible UI and clarify how it differs from Timeline.

### Phase 3 — Guidance and completion paths

- Add the concise helper text from the naming table.
- Clarify SRT/VTT output and estimated timing.
- Explain where recorded audio is saved and how to use it in an edit.
- Add direct follow-up actions only where the existing app can safely complete them.

## Acceptance criteria

- A new user can identify the right starting point without opening multiple accordions.
- The initial Video view presents no more than three primary creation choices.
- “Edit cepat” and “Timeline” communicate distinct levels of editing.
- AI Short is presented as a short-form video workflow, not defined as a slideshow/image-generation workflow; any required Library stills are disclosed as an input requirement of the current Studio implementation.
- Transcript is not presented as automatic subtitle burn-in; SRT/VTT output and estimated timing are clear.
- Voice recordings are identified as Library audio that can be reused.
- Animation remains a distinct explanatory-animation workflow, not a synonym for video editing.
- Existing generation, project, recording, transcript, and render behavior remains intact.
- Unsupported platform workflows remain hidden or unavailable using their existing gates.
