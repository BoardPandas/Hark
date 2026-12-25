<!-- PAGE_ID: hark_12_desktop_ui -->
<details>
<summary>Relevant source files</summary>

- [Theme and elevation](../../crates/hark-app/src/theme.rs), [palettes](../../crates/hark-app/src/theme/palette.rs), [categorical hues](../../crates/hark-app/src/theme/hues.rs), and [appearance persistence](../../crates/hark-app/src/theme/appearance.rs)
- [Lettering](../../crates/hark-app/src/theme/lettering.rs) and [font families](../../crates/hark-app/src/theme/fonts.rs)
- [Book view](../../crates/hark-app/src/ui/book.rs) and [pagination](../../crates/hark-app/src/ui/book/paginate.rs)
- [Navigation](../../crates/hark-app/src/ui/navigation.rs), [Home](../../crates/hark-app/src/ui/home.rs), and [Insights](../../crates/hark-app/src/ui/stats.rs)
- [Insights worker cache](../../crates/hark-app/src/ui/insights_cache.rs) and [local aggregates](../../crates/hark-store/src/insights/mod.rs)
- [Window shell](../../crates/hark-app/src/ui/shell.rs)
- [Page routing](../../crates/hark-app/src/ui/pages.rs)
- [History page](../../crates/hark-app/src/ui/history/mod.rs), [row](../../crates/hark-app/src/ui/history/row.rs), [selection](../../crates/hark-app/src/ui/history/selection.rs), [recovery banner](../../crates/hark-app/src/ui/history/recovery.rs), and [selectable text](../../crates/hark-app/src/ui/selectable.rs)
- [Pipeline controller and status mapping](../../crates/hark-app/src/pipeline.rs)
- [Grouped Settings](../../crates/hark-app/src/ui/settings/sections.rs)
- [First-run setup](../../crates/hark-app/src/ui/settings/onboarding.rs)
- [Overlay viewport](../../crates/hark-app/src/overlay.rs), [feedback state](../../crates/hark-app/src/overlay/feedback.rs), and [painting](../../crates/hark-app/src/overlay/paint.rs)
- [Native tray](../../crates/hark-app/src/tray/mod.rs)
- [Meetings page](../../crates/hark-app/src/ui/meetings/mod.rs), [detail view](../../crates/hark-app/src/ui/meetings/detail.rs), and [sharing](../../crates/hark-app/src/ui/meetings/share.rs)
- [Meetings settings](../../crates/hark-app/src/ui/settings/meetings.rs)
- [Meeting controller](../../crates/hark-app/src/meeting.rs) and [detection prompt viewport](../../crates/hark-app/src/meeting_prompt.rs)

</details>

# Desktop UI

Meeting settings include an explicit Gemini after-call choice, its key field, and
an independent model setting. Completed refined meetings use the provider-neutral
“refined transcript” label; the saved-recording re-run confirmation still names
Deepgram ([meeting settings](../../crates/hark-app/src/ui/settings/meetings.rs),
[detail](../../crates/hark-app/src/ui/meetings/detail.rs)).

> **Related Pages**: [Architecture](../core/ARCHITECTURE.md), [Data Storage](../core/DATA_STORAGE.md), [Updates and Autostart](UPDATES_AND_AUTOSTART.md), [Meetings](MEETINGS.md)

---

<!-- BEGIN:AUTOGEN hark_12_desktop_ui_overview -->
## Overview

Hark uses native `eframe`/`egui` for its window and floating dictation feedback, and `tray-icon` for its system menu. There is no webview. The main window can remain hidden while push-to-talk runs from the tray.

The main thread owns egui and the Windows/macOS tray. On Linux, libappindicator owns GTK widgets on a dedicated thread with its own loop. Audio, hotkeys, transcription, cleanup, and insertion run on worker threads. The UI consumes state; it never delays insertion to render feedback.

On Windows, Linux, and macOS 14.2+, the UI also exposes meeting transcription: a Meetings page, a tray entry to start or stop taking notes, and a non-modal prompt when a meeting app starts using the microphone. Meetings is hidden wherever its capture is unsupported; nothing about it changes how push-to-talk dictation looks or behaves.
<!-- END:AUTOGEN hark_12_desktop_ui_overview -->

---

<!-- BEGIN:AUTOGEN hark_12_desktop_ui_tray -->
## Tray Daemon

The native menu groups voice choices under **Voice**, followed (where meetings exist) by a **Start meeting notes** / **Stop meeting notes (since HH:MM)** entry and a separator, then **Open Hark**, **Settings…**, and **Quit Hark** on every platform. Voice choices still apply immediately, update the Settings draft, and persist. Double-clicking the icon also restores the current page where the platform supports it.

| State | Icon | Meaning |
|---|---|---|
| Idle | Accent ring | Ready for the configured shortcut |
| Recording | Red disc | Capturing audio |
| Processing | Accent disc | Processing a dictation or loading the local model |
| Needs key | Amber disc with an exclamation mark | Missing or rejected key |
| Error | Red disc with an exclamation mark | Last dictation failed |
| Stopped | Gray disc with an exclamation mark | Pipeline is not running |

Tooltips name the state and shortcut. Quiet-audio hints preserve the ready icon and explain the issue in text. Updates reach the OS only when something changes, avoiding repeated icon writes and channel traffic.

Linux sends meeting controls, voice changes and icon updates to the GTK thread that owns the tray. Quitting closes the update channel before waiting for that thread to remove the icon and exit ([surface_gtk.rs:86-103](../../crates/hark-app/src/tray/surface_gtk.rs#L86-L103), [update loop](../../crates/hark-app/src/tray/surface_gtk.rs#L138-L158), [shutdown](../../crates/hark-app/src/tray/surface_gtk.rs#L52-L60)).

A recording meeting is shown on an otherwise-idle tray as the same red recording disc, with a tooltip naming the time notes started ("Hark: taking meeting notes since 14:30"); once a detected meeting's app hangs up, the tooltip switches to when the notes will stop ("Hark: the call ended; meeting notes stop at 14:52:07"), matching the Meetings page's notice and its **Stop now** button. A start or stop *time* is shown rather than a countdown so a hidden, idle window never has to wake each second to update it — the recording state has to stay visible for as long as a meeting runs, but a dictation's own recording, processing, or error state still takes priority while it lasts. Where meeting capture does not exist on the platform, the menu builds without the entry at all rather than shipping one that can never work; where it exists but is off or failed to start, the entry stays in the menu, disabled.
<!-- END:AUTOGEN hark_12_desktop_ui_tray -->

---

<!-- BEGIN:AUTOGEN hark_12_desktop_ui_overlay -->
## Recording Overlay

The floating capsule is a persistent, nonactivating 192 × 46 point viewport near the bottom of the active monitor on Windows. Other platforms use the monitor size supplied by egui. It never takes focus from the insertion target or appears in the taskbar.

| Feedback | Source | Lifetime |
|---|---|---|
| Listening… with a live waveform | Worker capture flag and microphone meter | While recording |
| Processing… | Pipeline processing event | Until the next event |
| Loading model… | Local-engine loading event | Until the next event |
| Inserted | Successful insertion (`Injected` or `PastedLast`) | One second |
| Check microphone / Check provider / Couldn't insert | Corresponding failure stage | Three seconds |
| No speech heard | Quiet-audio gate | Three seconds |
| Not pasted: History | The text was transcribed but the paste failed (`NotPasted`) | Four seconds |
| Retry from History | Transcription failed and the audio is held for a retry (`ClipHeld { held: true }`) | Four seconds |

The last two stay up a second longer because they tell the user where to go, not only what happened. They are the short forms of the footer's "Couldn't paste. Open History to copy the text." and "… Try again from History.", cut to fit the fixed 192-point pill. `ClipHeld { held: false }` is worker bookkeeping and leaves the pill alone. A `Recovered` retry hides it, because the user asked for that retry from Hark's own window and the History banner already shows the result ([feedback.rs:8-54](../../crates/hark-app/src/overlay/feedback.rs#L8-L54), [feedback.rs:73-103](../../crates/hark-app/src/overlay/feedback.rs#L73-L103)).

The feedback snapshot contains only a state and timestamp, never transcript text. The child reads it directly and expires terminal feedback on its own pass, even if the root window is asleep. It sleeps while hidden, and so does the root window: the pill remembers in egui's temporary data that it is on screen, sends one hide command and one root wake when its state turns hidden, and after that asks for nothing. The mark belongs to the window rather than to one pipeline run, so a settings save that replaces the feedback under a visible pill still hides it. eframe holds a hidden window's repaint for up to 100 ms, so the pill can appear that much after the press. While visible it repaints at about 30 FPS. A stopped pipeline disables its snapshot so late events cannot resurrect an old pill.

The viewport is created hidden once per pipeline run and reused for dictations. Windows clips and strips its native frame before revealing it. Mouse passthrough is deliberately disabled because layered-window composition breaks the transparent margins on that platform. Do not reintroduce a window per dictation or make hiding depend on the parent painting.

On Windows, the indicator also reasserts `HWND_TOPMOST` when it appears and once a second while any feedback is visible. This restores its position above other windows without moving, resizing, or activating it. Repeating egui's window-level command is insufficient because winit caches the unchanged always-on-top flag. The existing paint ticks drive the check, and hiding clears its timer so the next dictation raises immediately ([painting and z-order](../../crates/hark-app/src/overlay/paint.rs)). Native stacking and insertion focus still require a Windows smoke test.

The meeting detection prompt ("Teams is using your mic. Take meeting notes?") follows the same rule for the same reason: one persistent, deferred viewport, registered from root `logic` so it keeps working while the main window is hidden in the tray, created hidden and only ever shown or hidden — never rebuilt per detection. It sleeps while hidden too: the root hides a withdrawn prompt, the prompt hides itself once answered, and an answered prompt is not shown again. It is non-modal, never steals focus from the meeting app, offers Start / Not this meeting / Settings, and dismisses itself after 30 seconds with no answer. It sizes its window to what it paints rather than to a fixed height, which clipped the buttons and bottom edge: each pass measures the content (the app's name wraps at a fixed 380 pt width) and a change resizes the window, through Win32 on Windows so it stays anchored above the taskbar. It opens with an accent header naming Hark and counting down to that dismissal, and on Windows 11 DWM gives it rounded corners and an accent outline (Windows 10 keeps square corners and the painted border). **The root shows and places it, not the prompt itself:** eframe 0.36 runs a hidden deferred viewport's UI callback only while egui considers it visible, and that is derived from minimized/occluded state rather than from whether the window is shown, so a prompt that revealed itself from its own callback appeared for one call and never for the next. That was observed on 0.36; 0.37 (Hark 0.69.3) reworked the native run loop, and showing the prompt from the root does not rely on either behaviour. `App::logic` sends `Visible(true)` to its viewport and moves and sizes the window through Win32 to the bottom-right of the **primary** monitor's work area, in that monitor's physical pixels. It used to follow the foreground window's monitor, and on a tall portrait screen that put it far below the Teams window the user was watching. While showing, its callback re-asserts `HWND_TOPMOST` once a second (z-order only, no activation) on the timeout tick it already has, so a topmost window opened after it, such as Teams' floating call window, cannot bury it. Each step (showing, placed, painted, answered, withdrawn, and "shown but never painted") is logged as a label.
<!-- END:AUTOGEN hark_12_desktop_ui_overlay -->

---

<!-- BEGIN:AUTOGEN hark_12_desktop_ui_window -->
## Window Shell

A labeled sidebar groups Home, Insights, History, and Meetings, followed by Spellbook and Invocations, with Settings at the bottom. Below 760 points wide or 500 points of available height after footer bars, it becomes wrapping navigation rows so every destination remains reachable. The appearance picker remains available at the top. Content centers at up to 1,020 points and contracts with the window. The running-pipeline landing page is Home; missing setup or startup errors still lead to Settings.

The footer remains visible with the actual pipeline state, configured shortcut, and active transcription/cleanup models. The transcription model is the routed one (`hark_pipeline::stt_route`), so with Live transcribe on it reads `gpt-live-transcribe`, not the batch model still pinned in the draft ([footer.rs `provider_line`](../../crates/hark-app/src/ui/footer.rs)). Long model text truncates with the full value available on hover. A key-related issue opens Dictation settings. Two failures point the user at History instead of only reporting themselves: after a failed paste the footer reads "Couldn't paste. Open History to copy the text.", and after a failed transcription it adds "Try again from History." to the provider's error ([`next_status`, pipeline.rs:447-502](../../crates/hark-app/src/pipeline.rs#L447-L502)).

An idle window runs no passes. While it is open it repaints itself every 30 seconds, so relative times such as "5 min ago" keep up; closed to the tray it does not ([window_behavior.rs](../../crates/hark-app/src/window_behavior.rs)).

Settings' Save changes / Discard bar stays outside its scroll area. The update banner opens the Updates section directly. Destructive confirmations explain the consequence and initially focus Cancel. Existing settings drafts and editor state survive page navigation; shortcut capture stops when leaving its settings page.

Sources: [navigation](../../crates/hark-app/src/ui/navigation.rs), [shell](../../crates/hark-app/src/ui/shell.rs), [page routing](../../crates/hark-app/src/ui/pages.rs), [startup](../../crates/hark-app/src/app.rs).
<!-- END:AUTOGEN hark_12_desktop_ui_window -->

---

<!-- BEGIN:AUTOGEN hark_12_desktop_ui_pages -->
## Home, Insights, and Editors

- **Home** shows the actual configured push-to-talk shortcut, pipeline state, today's recorded numeric progress, and recent retained dictations with copy/delete actions. Partial-day coverage is labeled when earlier activity may be missing. Links open full History or Insights. Empty and unavailable-storage states use real status rather than sample content. Visible Home and Insights schedule a refresh at local midnight, including daylight-saving transitions.
- **History** keeps grouped days, search, copy/delete actions, expandable raw transcripts, timing, and Spellbook selection handoff. Wide rows separate timestamps from content. Each row names the provider that wrote it in a provider chip (Deepgram, OpenAI, Gemini, OpenAI-compatible, On-device or On-device backup) and marks a fired invocation with an **Invocation** chip; the caption carries voice, model and cleanup (only when it ran), plus the raw provider label for one this build does not know ([`chips` and `caption`, row.rs:239-276](../../crates/hark-app/src/ui/history/row.rs#L239-L276)). Clearing history preserves lifetime counters and retained numeric Insights. The page is four files: `history/mod.rs` (the list, search and paging), `history/row.rs` (one row), `history/selection.rs` (which text a drag can select), and `history/recovery.rs` (the banner below).
  - **Nothing a user dictated is thrown away.** When the last dictation did not reach the cursor, a banner sits at the top of History. If the paste failed, it shows a one-line preview of the text with **Copy text** and **Dismiss**. If the transcription failed, the pipeline is holding the audio in memory and the banner offers **Try again** and **Dismiss**; while a retry runs it shows a spinner and both buttons are disabled. A retry's text is never pasted, because the cursor is no longer where the dictation was aimed; it arrives in the banner to copy. The banner holds only the last such dictation, in memory. Stopping the pipeline (which every settings Save does) clears a held-audio banner, since the clip went with the worker, but keeps a text banner ([recovery.rs:1-13](../../crates/hark-app/src/ui/history/recovery.rs#L1-L13), [recovery.rs:131-197](../../crates/hark-app/src/ui/history/recovery.rs#L131-L197), [Architecture](../core/ARCHITECTURE.md#recovering-a-dictation-that-did-not-arrive)).
  - **A "Not pasted" chip marks rows whose text never reached the cursor.** With history capture on, a failed paste and a recovered retry are both stored as ordinary rows carrying that Gold chip, so the words are still there after the banner is dismissed. They are left out of the lifetime counters and Insights ([row.rs:243-248](../../crates/hark-app/src/ui/history/row.rs#L243-L248), [Data Storage](../core/DATA_STORAGE.md#history-api)).
  - **Text can be selected to teach the Spellbook.** A drag across the final text in a collapsed row, or a click or drag in the expanded raw transcript, highlights whole words; the row's book button then opens the Spellbook with that span filled in, and saving or cancelling there returns to the same History entry. Ctrl+C copies the highlighted span. Invocation rows offer no selection. The full gesture is on [Spellbook](SPELLBOOK.md#adding-a-term-from-history) ([selection.rs:1-54](../../crates/hark-app/src/ui/history/selection.rs#L1-L54), [row.rs:120-140](../../crates/hark-app/src/ui/history/row.rs#L120-L140)).
- **Settings → Audio & shortcut** hosts both **Push-to-talk** and **Paste last dictation** shortcut controls on one card, sharing the live hook tap recorder, typed fallback, validation, and Reset/Clear actions. If the automatic shortcut overlaps the meeting toggle, the card shows **Unassigned** and explains the conflict ([hotkey settings](../../crates/hark-app/src/ui/settings/hotkey.rs#L162-L275), [capture](../../crates/hark-app/src/ui/settings/capture.rs)).
- **Meetings** (Windows, Linux, and macOS 14.2+) is shaped like History: a searchable list of past meetings by title/date/duration, and a detail view with the transcript (speaker chips, timestamps), notes with checkable action items, speaker rename, a Share menu for text, Word, subtitles, audio excerpts, and Windows text sharing, and delete. While a meeting is recording, the page instead shows a live pane: the rolling Me/Them transcript, elapsed time, and a Stop button. A first-run notice reminds the user that some places require every party's consent to record a call; an optional button pastes a canned "I'm using Hark to transcribe this meeting" line into the focused chat.
- **Spellbook** has a raised vocabulary surface, editable terms, aliases (counted in a chip that opens them), the advanced mishearing control, and undo for the most recent addition. Edits still persist immediately. A **List | Book** switch shows the same entries as a book (see [Book view](#book-view)).
- **Invocations** retains trigger scope (now a chip), expansion text, validation, and explicit Save. Each invocation can also list exact alternate phrases for repeatable transcription errors. The raised test panel reports whether a typed phrase would fire using the real matcher. The same **List | Book** switch sits beside **New invocation**.
- **Insights** has Overview, Your voice, and Performance tabs with 7-, 30-, or 90-day ranges. Overview combines words/dictations, estimated pace and time saved, median latency, daily bars, local-calendar activity/streaks, and optional app usage. Your voice shows vocabulary size, measured Spellbook replacements, invocation usage/output words, busiest local hour, and opt-in retained-history word/phrase analysis. Performance compares median/p95 completion latency and provider/voice usage. The first ten dictations have an introductory progress card; measured panels are available from the first dictation. Lifetime totals are available below the selected range. Each chart has a collapsed **Read daily values** or **Read activity dates** header that lists the same numbers as text ([charts.rs:158](../../crates/hark-app/src/ui/stats/charts.rs#L158), [charts.rs:237](../../crates/hark-app/src/ui/stats/charts.rs#L237)). The chart test renders them on small native surfaces and requires finite bounds for every painted shape, except egui's invisible-shape value `Rect::NOTHING`: since egui 0.38 a collapsing header always paints an invisible `Frame::NONE` rect ([charts.rs:266-295](../../crates/hark-app/src/ui/stats/charts.rs#L266-L295)).

If encrypted storage cannot open, the meeting control shows why recording is unavailable. The Meetings page includes the storage error and History shows the same cause. After restoring access, restart Hark to open storage again ([meeting controller](../../crates/hark-app/src/meeting.rs#L101-L139), [control card](../../crates/hark-app/src/ui/meetings/mod.rs#L102-L142)).

Meeting deletion is asynchronous and acknowledged. After confirmation, the detail view shows **Deleting meeting…** and disables conflicting actions while the storage worker removes audio and then the database record. It returns to the list automatically only on a success reply. Audio-removal failures keep the meeting record and show guidance to close any player, check file access, and retry. An unavailable worker or lost reply is displayed as unconfirmed deletion rather than success ([detail view and reply tests](../../crates/hark-app/src/ui/meetings/detail.rs), [storage deletion](../../crates/hark-app/src/storage/meetings.rs)).

### Interpreting Insights

Duration-based pace and time savings use only rows with measured clip duration, including capture padding; the UI shows measurement coverage. Savings compare those same words against a 40 WPM typing baseline. Older retained transcripts can supply counts and latency, but their missing duration and correction counts stay unknown. A partial-history notice distinguishes backfilled entries from complete tracking. Missing measurements display a dash rather than a fabricated value.

Invocation dictations count the spoken transcript toward dictated words. **Words in invocation output** is a separate total of full inserted output on dictations where an invocation fired; an anywhere-scope invocation includes the surrounding speech. Dictionary corrections count actual replacements across both Spellbook passes, not provider cleanup edits or a claimed accuracy score. Latency describes recorded successful completions, not a success/failure rate.

App names and text analysis each default off in Settings → Privacy. App detection samples only app identity at dictation start, never window/document titles or continuous activity; it is best effort on Windows, macOS, and local X11 and unavailable on Wayland. Turning it off stops future collection; previous labels remain until expiry or Reset stats. Word/phrase analysis reads retained transcripts locally without storing another text copy or contacting a provider. Reset stats clears numeric details and lifetime counters while retaining transcripts, so opted-in word analysis can still use that history.

Queries and text aggregation run on the storage worker. Home keeps its recent dictations and daily summary on screen as meeting segments arrive, and Insights keeps its current results. These caches refresh for changes to dictation history or stats. The Insights cache also keys on range, local date, and text-analysis choice, and discards replies for an obsolete range. A visible idle window schedules a single repaint for the next local midnight, respecting DST and rolling the date range forward without polling. ([Home preview](../../crates/hark-app/src/ui/home.rs#L131-L159), [Insights cache](../../crates/hark-app/src/ui/insights_cache.rs#L34-L86))

### Settings

| Section | Controls |
|---|---|
| General | Launch at startup, always on top, exit when the window is closed, appearance (theme and **Wizard lettering**), Close Program |
| Dictation | Speech to text card: provider with a one-line description, key with a Get a key link until one is stored, a no-key on-device suggestion, connection test, Model and endpoint (optional); then the on-device toggle (Backup or Primary) with model download/progress/cancel/delete. Primary hides the cloud controls. Voice, cleanup, and a privacy line that follows the mode |
| Audio & shortcut | Shortcut recording/manual entry, microphone picker and input meter |
| Meetings | Take notes toggle, optional Windows start/stop shortcut, microphone, detection (off/ask/auto, auto-stop delay, app list), speaker labels (Deepgram key, independent of the dictation key), storage cap and usage, delete all meeting audio |
| Behavior | Cleanup limits, single-word punctuation |
| Privacy | History capture/retention, optional local app tracking, optional retained-history word/phrase analysis, numeric retention and provider disclosures |
| Updates | Version, checking, download/install status, release details |

The microphone meter in **Audio & shortcut** requests a refresh every 50 ms while it is open. Closing the window to the tray pauses those requests, and reopening the main window resumes them. The meter continues to refresh if the window still has focus, as can happen on Wayland. See [the meter](../../crates/hark-app/src/ui/settings/form.rs#L299-L325), [tray visibility](../../crates/hark-app/src/window_behavior.rs#L23-L27), and [the shared show function](../../crates/hark-app/src/app.rs#L464-L468).

The Dictation provider picker offers Deepgram, OpenAI, Gemini and OpenAI-compatible, always in that order; Groq is gone (schema 7 migrates saved Groq configs). The selected provider's option row sits under the radios ([live_rows.rs](../../crates/hark-app/src/ui/settings/live_rows.rs)). Gemini shows its Verbatim/Smart transcript mode. OpenAI shows a **Live transcribe** checkbox with the cost note "Streams while you hold the key. Billed per audio minute, about 4× gpt-transcribe." It uses the same OpenAI key, so nothing is entered twice. While it is ticked the Model field becomes a read-only `gpt-live-transcribe (Live transcribe)` label, and a batch model typed earlier is kept for when it is unticked. Switching provider turns the toggle off. Toggling it counts as a change, so an earlier Test connection pass no longer stands. A `--no-default-features` build, which lacks the `live-stt` WebSocket client, hides both Gemini and the toggle instead of offering controls that cannot work ([form.rs `provider_choices`, `provider_section`](../../crates/hark-app/src/ui/settings/form.rs)). The Groq cleanup row and Groq's 10-second-minimum note under Test connection are gone too ([cleanup.rs](../../crates/hark-app/src/ui/settings/cleanup.rs), [test.rs](../../crates/hark-app/src/ui/settings/test.rs)).

Meetings also exposes **Reduce speaker echo**, off by default. Save applies it
from the next meeting. It reduces playback picked up by the meeting microphone;
the helper text recommends leaving it off with headphones and turning it off if
the local voice sounds worse. It does not change dictation or select a new
provider ([settings](../../crates/hark-app/src/ui/settings/meetings.rs),
[capture behavior](MEETINGS.md#reduce-speaker-echo)).

Section navigation is vertical when space permits and wraps above the content in narrow windows. Each section retains its own scroll position and shares one draft. Save validates, persists TOML, and restarts the pipeline; Discard restores saved fields. Theme changes, key actions, and model downloads remain immediate. Download and test completions are polled from root logic even when their section is hidden. Leaving shortcut settings or hiding the window cancels shortcut capture.

Within Settings, General is the initial section after setup. Startup and window preferences take effect on Save. Always on top affects the main window; the recording overlay keeps its own behavior. With **Exit when the window is closed** off (the default), the X hides Hark in the tray. With it on, the X exits. Without a working tray, the X always exits so Hark cannot become inaccessible. **Close Program** and the tray's **Quit** always use the full shutdown path, stopping dictation and flushing pending history writes; unsaved settings are discarded.

### First run

Setup offers cloud or on-device transcription, with a tip that suggests on-device to anyone without a paid key, then configuration, platform-specific permission guidance, and a first dictation. The local choice downloads the real model and uses Verbatim voice to keep setup offline. Readiness follows the draft's mode, not the first choice: on-device Primary (chosen up front, or by the Speech to text toggle or its no-key suggestion during configuration) waits for the model download, while cloud and Backup require a successful test of the current provider configuration; changing a stored key invalidates that test ([onboarding.rs](../../crates/hark-app/src/ui/settings/onboarding.rs), [get_started.rs](../../crates/hark-app/src/ui/settings/get_started.rs)). Testing does not save the draft. **Save & continue** is explicit.

Permission guidance explains microphone and keyboard/insertion access without claiming permission has been granted. The final step uses the saved shortcut and retires after an actual successful insertion. Users can skip setup, return to configuration, or change their shortcut.
<!-- END:AUTOGEN hark_12_desktop_ui_pages -->

---

<!-- BEGIN:AUTOGEN hark_12_desktop_ui_theme -->
## Theming

The visual system combines warm neutral surfaces, restrained forest/sage accents, rounded cards, and a labeled sidebar. Every color, size and font is a token in [`theme.rs`](../../crates/hark-app/src/theme.rs); no page sets one inline. Fonts are bundled locally with their licenses; nothing is fetched at runtime.

| Token | Light | Dark | Solarized Light | Solarized Dark | Parchment |
|---|---|---|---|---|---|
| Canvas | `#F7F7F3` | `#171C19` | `#FDF6E3` | `#002B36` | `#F4EAD5` |
| Sidebar | `#EEEFE9` | `#131814` | `#EEE8D5` | `#073642` | `#EADCBF` |
| Card | `#FFFFFF` | `#202722` | `#FDF6E3` | `#073642` | `#FBF6EA` |
| Main text | `#252E29` | `#E9EEE4` | `#526A71` | `#EEE8D5` | `#3D3024` |
| Secondary text | `#616B63` | `#A4B1A4` | `#526A71` | `#93A1A1` | `#65533D` |
| Action accent | `#376C58` | `#B5CCA1` | `#526A71` | `#93A1A1` | `#2E4C84` |
| Chart accent | `#527E69` | `#A8C99A` | `#2AA198` | `#2AA198` | `#2E4C84` |

The two Solarized palettes use [Ethan Schoonover's published base fills and cyan](https://ethanschoonover.com/solarized/), with derived supporting borders. Solarized Light body/action text blends base01 8% toward base02 because the original base01/base2 pair falls below 4.5:1 on the sidebar and hero. Light secondary text is similarly adjusted for those tinted surfaces.

**Parchment** is aged paper and iron-gall ink, light only: choosing it sets the egui preference to Light and installs Parchment in both the light and dark slots, so a dark desktop still gets a light window. Its accent is lapis rather than red, so focus rings and links never read as errors. Each palette carries its own error, success and warning colors; Light, Dark and both Solarized themes keep their earlier values ([palette.rs](../../crates/hark-app/src/theme/palette.rs)).

System, Light, Dark, Solarized Light, Solarized Dark and Parchment apply immediately and persist independently of the TOML settings draft. A stable egui-memory palette key preserves explicit choices; absent or unknown palette keys respect the previously saved Light/Dark/System preference, so an older build reading `"parchment"` keeps Light. Returning to System restores both neutral palettes before following OS changes. `palette()` finds the installed palette by its canvas color, walking `palette::ALL`; the canvas colors are unique, and a test fails if an appearance installs a palette outside that list ([appearance.rs `Appearance::pair`](../../crates/hark-app/src/theme/appearance.rs)).

### Lettering

**Modern** lettering is Inter for text, Lora Regular for the Home headline, hero figures and brand, and JetBrains Mono for key names, timings and literal aliases. **Wizard** lettering sets text in Alegreya (one variable file, pinned at weights 400, 500 and 600 with `FontTweak::coords`) and page titles, dialog titles, the hero, the brand and book drop caps in Cinzel Decorative; Body grows from 14 to 15 points because Alegreya reads smaller. Monospace and icons do not change. Font families are named for their role (`Medium`, `SemiBold`, `Serif`, `DropCap`) rather than their font, and every font is registered in both letterings, so a switch only changes family lists ([fonts.rs](../../crates/hark-app/src/theme/fonts.rs)).

The **Wizard lettering** checkbox in Settings → General applies immediately and is stored in egui memory (`hark-lettering-v1`). Until it is set, lettering follows the theme: Wizard on Parchment, Modern elsewhere. Nothing is written at startup, so "follows the theme" survives restarts; once set, the choice holds on every theme. Changing the theme reinstalls fonts only when the effective lettering changes, because `set_fonts` rebuilds the atlas ([lettering.rs](../../crates/hark-app/src/theme/lettering.rs)).

Phosphor icons keep a dedicated `Icon` family in both letterings so Inter's private-use glyphs cannot replace them, and Phosphor stays second in every text family. Cinzel Decorative maps neither the no-break space nor the micro sign; the Wizard serif families list Alegreya after Phosphor so those two still render in a book face. The bundled fonts are never subset or modified: Cinzel's licence reserves its name ([assets/README.md](../../crates/hark-app/assets/README.md)).

### Color

Each palette defines six categorical hues, Blue, Teal, Green, Gold, Rose and Violet, as an ink (text and icons) and a wash (chip fill) ([hues.rs](../../crates/hark-app/src/theme/hues.rs)). Hues name categories and never states: a hued element is always paired with its words, never carries a check, warning or X glyph, and status colors are never used for categories.

| Where | What is colored |
|---|---|
| Sidebar and narrow top bar | Each page's icon in its hue: Home Green, Insights Blue, History Gold, Meetings Teal, Spellbook Violet, Invocations Rose, Settings accent. Labels keep the text color; the selected page is still the fill and highlight |
| Page header | The page icon in its hue before the title, and a 40 × 2 point hue rule under it ([pages.rs `header`](../../crates/hark-app/src/ui/pages.rs)) |
| Home | The status icon in the matching status color (ready, working, problem) |
| Insights | Each metric tile's icon in its own hue; app and cleanup-voice bars one hue per series, with their labels; provider chips in Performance |
| History | Provider chips, the **Invocation** chip (Rose), and the **Not pasted** chip (Gold) |
| Meetings | Speaker chips, line rules and swatches (`theme::speaker_hue`; see [Meetings](MEETINGS.md)) |
| Spellbook and Invocations | Alias-count chip, scope chips, the Rose lightning glyph before each phrase, drop caps in the book |
| Settings | A fixed hue per section icon, the provider chip above each key's status line, and the on-device engine chip |

The footer, the update banner and every status line keep their status colors. `theme::chip` is the only way a hue reaches a chip, so ink and wash always stay a tested pair; `provider_chip` maps stored provider labels to their chip.

### Book view

Spellbook and Invocations each have a **List | Book** switch, saved per page in egui memory (`hark-spellbook-view-v1`, `hark-invocations-view-v1`); List is the default. The book packs entries onto facing pages in order (one page in columns under 704 points), never splitting an entry; one taller than a page gets a page of its own that scrolls. Its place is an anchor entry, not a page number, so resizing, a lettering switch, adding or deleting keep the same entry in view. Previous / Next and PageUp, PageDown, Home and End turn spreads while no text field has focus; arrow keys stay with focus navigation, and page turns are instant ([book.rs](../../crates/hark-app/src/ui/book.rs), [paginate.rs](../../crates/hark-app/src/ui/book/paginate.rs)).

Pages draw only theme tokens, so the book works in every theme; it looks most like a book in Parchment with Wizard lettering. Each entry opens with a drop cap in the page's hue. Pagination uses each entry's painted height once it has been painted at that width, and lays the frame out again when an estimate was wrong, so an open editor never overflows its page unnoticed. See [Spellbook](SPELLBOOK.md#book-view) and [Invocations](INVOCATIONS.md#book-view) for what each page puts in it.

Tests cover serialized appearance and lettering restoration, legacy and unknown preferences, every text role and hue ink at 4.5:1 on canvas, cards, sidebar and hero in every palette, the inks also on hover fills, on their own wash and on white export paper, OKLab distinctness of the six inks, focus rings, both letterings' font families and glyph coverage, pagination over 200 random sets, and the book's page keys. The tray and overlay keep fixed, readable dark-background colors because they sit over arbitrary desktop content. Actual native window composition, microphone capture, global shortcuts, and text insertion still require target-platform smoke tests.

Sources: [tokens](../../crates/hark-app/src/theme.rs), [palettes](../../crates/hark-app/src/theme/palette.rs), [hues](../../crates/hark-app/src/theme/hues.rs), [persistence](../../crates/hark-app/src/theme/appearance.rs), [lettering](../../crates/hark-app/src/theme/lettering.rs), [fonts](../../crates/hark-app/src/theme/fonts.rs), [fonts and licenses](../../crates/hark-app/assets/README.md), [theme tests](../../crates/hark-app/src/theme/tests.rs), [book](../../crates/hark-app/src/ui/book.rs).
<!-- END:AUTOGEN hark_12_desktop_ui_theme -->

---

## macOS integration

Setup and Settings → General show current Microphone, Input Monitoring and Accessibility status, with explicit permission requests and links to System Settings. Retry dictation after granting access; macOS may require restarting Hark. Meeting settings explain separate system-audio permission and browser-title access. The native recording pill uses the visible frame of the screen under the pointer; the meeting prompt uses the primary screen. Both respect the Dock and menu bar, remain above ordinary windows, and can appear across Spaces. Exports use an asynchronous native save sheet, Word export, Finder reveal and the macOS share sheet ([bridge](../../crates/hark-app/src/macos.rs), [AppKit implementation](../../crates/hark-app/src/macos/native.m)).

## Regression tests to keep

Each of these was written for, or caught, a real bug ([what counts as a good test](../GLOSSARY.md#testing)). Fix the code before touching the test.

- `all_visible_feedback_reclaims_topmost_without_raising_every_frame` ([hark-app/src/overlay/paint.rs](../../crates/hark-app/src/overlay/paint.rs)): the indicator stays above other windows.
- `exactly_one_meeting_entry_is_clickable_and_none_when_unavailable` ([hark-app/src/tray/mod.rs](../../crates/hark-app/src/tray/mod.rs)): the tray Stop entry can no longer start a meeting.
