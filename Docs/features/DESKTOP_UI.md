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
| Needs key | Amber disc with an exclamation mark | Missing, unreadable or rejected key |
| Error | Red disc with an exclamation mark | Last dictation failed |
| Stopped | Gray disc with an exclamation mark | Pipeline is not running |

Where available, tray tooltips show the current state. The idle tooltip uses the same platform key names as Home and empty History, including Command and Option on macOS. Quiet-audio hints preserve the ready icon ([icon.rs:37-78](../../crates/hark-app/src/tray/icon.rs#L37-L78), [home.rs:69-81](../../crates/hark-app/src/ui/home.rs#L69-L81), [mod.rs:166-175](../../crates/hark-app/src/ui/history/mod.rs#L166-L175), [keycode.rs:450-477](../../crates/hark-hotkey/src/keycode.rs#L450-L477)). Updates reach the OS only when something changes, avoiding repeated icon writes and channel traffic.

Linux sends meeting controls, voice changes and icon updates to the GTK thread that owns the tray. Quitting closes the update channel before waiting for that thread to remove the icon and exit ([surface_gtk.rs:86-103](../../crates/hark-app/src/tray/surface_gtk.rs#L86-L103), [update loop](../../crates/hark-app/src/tray/surface_gtk.rs#L138-L158), [shutdown](../../crates/hark-app/src/tray/surface_gtk.rs#L52-L60)).

A recording meeting is shown on an otherwise-idle tray as the same red recording disc, with a tooltip naming the time notes started ("Hark: taking meeting notes since 14:30"); once a detected meeting's app hangs up, the tooltip switches to when the notes will stop ("Hark: the call ended; meeting notes stop at 14:52:07"), matching the Meetings page's notice and its **Stop now** button. Showing a time avoids waking a hidden window every second. Dictation feedback takes priority while active. Unsupported platforms omit the menu entry. A disabled or unavailable recorder leaves it disabled, except that **Stop** remains available if you turn Meetings off during a recording ([meeting.rs:169-190](../../crates/hark-app/src/meeting.rs#L169-L190), [app.rs:343-358](../../crates/hark-app/src/app.rs#L343-L358)).
<!-- END:AUTOGEN hark_12_desktop_ui_tray -->

---

<!-- BEGIN:AUTOGEN hark_12_desktop_ui_overlay -->
## Recording Overlay

The 192 × 46 point recording pill is a separate egui window. Hark requests an inactive window without a taskbar entry so text can go to the focused app ([theme.rs:71](../../crates/hark-app/src/theme.rs#L71), [overlay.rs:172-184](../../crates/hark-app/src/overlay.rs#L172-L184)).

| Feedback | Source | Lifetime |
|---|---|---|
| Listening… with a live waveform | Worker capture flag and microphone meter | While recording |
| Tap keys to stop, with the same waveform | Pipeline hands-free event while the capture flag is set | Until the recording ends |
| Processing… | Pipeline processing event | Until the next event |
| Loading model… | Local-engine loading event | Until the next event |
| Inserted | Successful insertion (`Injected` or `PastedLast`) | One second |
| Check microphone / Check provider / Couldn't insert | Corresponding failure stage | Three seconds |
| No speech heard | Quiet-audio gate | Three seconds |
| Edited | The selected text was replaced (`Edited`) | One second |
| Select text first / Couldn't edit text | An edit found no selected text, or failed | Three seconds |
| Not pasted: History | The text was transcribed but the paste failed (`NotPasted`) | Four seconds |
| Retry from History | Transcription failed and the audio is held for a retry (`ClipHeld { held: true }`) | Four seconds |

The last two stay up a second longer because they tell the user where to go, not only what happened. They are the short forms of the footer's "Couldn't paste. Open History to copy the text." and "… Try again from History.", cut to fit the fixed 192-point pill. `ClipHeld { held: false }` is worker bookkeeping and leaves the pill alone. A `Recovered` retry hides it, because the user asked for that retry from Hark's own window and the History banner already shows the result ([feedback.rs:8-71](../../crates/hark-app/src/overlay/feedback.rs#L8-L71), [feedback.rs:90-124](../../crates/hark-app/src/overlay/feedback.rs#L90-L124)).

The feedback snapshot contains only a state and timestamp. The pill expires feedback itself and stops scheduling repaints when hidden. It requests a repaint after 33 ms for an animated waveform or spinner and after 100 ms for static feedback or disabled animation. The waveform smooths level changes on those ticks. While visible, the pill also requests a main window repaint after 100 ms ([feedback.rs:129-186](../../crates/hark-app/src/overlay/feedback.rs#L129-L186), [paint.rs:24-68](../../crates/hark-app/src/overlay/paint.rs#L24-L68), [paint.rs:103-116](../../crates/hark-app/src/overlay/paint.rs#L103-L116)).

- **Windows, macOS and X11** reuse a window created hidden for the pipeline. Windows shapes the pill before revealing it and leaves mouse passthrough off to preserve transparent margins. macOS uses native placement and visibility calls ([overlay.rs:10-30](../../crates/hark-app/src/overlay.rs#L10-L30), [overlay.rs:155-184](../../crates/hark-app/src/overlay.rs#L155-L184), [paint.rs:20-58](../../crates/hark-app/src/overlay/paint.rs#L20-L58)).
- **X11** uses a click-through notification that bypasses window manager placement. Before showing the pill, Hark places it near the bottom center of the main window’s monitor using the monitor’s physical bounds and the pill’s scale ([overlay.rs:108-127](../../crates/hark-app/src/overlay.rs#L108-L127), [overlay.rs:186-198](../../crates/hark-app/src/overlay.rs#L186-L198), [overlay.rs:205-234](../../crates/hark-app/src/overlay.rs#L205-L234), [wayland.rs:85-129](../../crates/hark-app/src/overlay/wayland.rs#L85-L129)).
- **Native Wayland** leaves placement to the compositor. Hark registers a click-through pill only while feedback is visible. The display handle determines the backend, so X11 clients in a Wayland session retain X11 behavior ([wayland.rs:15-30](../../crates/hark-app/src/overlay/wayland.rs#L15-L30), [overlay.rs:140-151](../../crates/hark-app/src/overlay.rs#L140-L151), [overlay.rs:186-198](../../crates/hark-app/src/overlay.rs#L186-L198)).
- **If the pill receives keyboard focus on Linux**, Hark hides it on X11 or requests minimization on Wayland, then suppresses it for the rest of the session. The tray and footer continue to show dictation status ([wayland.rs:32-54](../../crates/hark-app/src/overlay/wayland.rs#L32-L54)).

On Windows, Hark centers the pill near the bottom of the foreground monitor’s work area ([overlay.rs:279-313](../../crates/hark-app/src/overlay.rs#L279-L313)). The indicator reasserts `HWND_TOPMOST` when it appears and once a second while any feedback is visible. This restores its position above other windows without moving, resizing, or activating it. Repeating egui's window-level command is insufficient because winit caches the unchanged always-on-top flag. The existing paint ticks drive the check, and hiding clears its timer so the next dictation raises immediately ([paint.rs:163-187](../../crates/hark-app/src/overlay/paint.rs#L163-L187), [paint.rs:203-228](../../crates/hark-app/src/overlay/paint.rs#L203-L228)). Native stacking and insertion focus still require a Windows smoke test.

The meeting detection prompt ("Teams is using your mic. Take meeting notes?") has its own persistent, deferred viewport. Root `logic` registers it even while the main window is hidden in the tray. The root hides a withdrawn prompt. The prompt hides itself once answered and stays hidden. It requests no activation, offers Start / Not this meeting / Settings, and dismisses itself after 30 seconds with no answer. It sizes its window to what it paints rather than to a fixed height, which clipped the buttons and bottom edge: each pass measures the content (the app's name wraps at a fixed 380 pt width) and a change resizes the window, through Win32 on Windows so it stays anchored above the taskbar. It opens with an accent header naming Hark and counting down to that dismissal, and on Windows 11 DWM gives it rounded corners and an accent outline (Windows 10 keeps square corners and the painted border). **The root shows and places it, not the prompt itself:** eframe 0.36 runs a hidden deferred viewport's UI callback only while egui considers it visible, and that is derived from minimized/occluded state rather than from whether the window is shown, so a prompt that revealed itself from its own callback appeared for one call and never for the next. That was observed on 0.36; 0.37 (Hark 0.69.3) reworked the native run loop, and showing the prompt from the root does not rely on either behaviour. `App::logic` sends `Visible(true)` to its viewport and moves and sizes the window through Win32 to the bottom-right of the **primary** monitor's work area, in that monitor's physical pixels. It used to follow the foreground window's monitor, and on a tall portrait screen that put it far below the Teams window the user was watching. While showing, its callback re-asserts `HWND_TOPMOST` once a second (z-order only, no activation) on the timeout tick it already has, so a topmost window opened after it, such as Teams' floating call window, cannot bury it. Each step (showing, placed, painted, answered, withdrawn, and "shown but never painted") is logged as a label.
<!-- END:AUTOGEN hark_12_desktop_ui_overlay -->

---

<!-- BEGIN:AUTOGEN hark_12_desktop_ui_window -->
## Window Shell

A labeled sidebar groups Home, Insights, History, and Meetings, followed by Spellbook and Invocations, with Settings at the bottom. Below 760 points wide or 500 points of available height after footer bars, it becomes wrapping navigation rows so every destination remains reachable. The appearance picker remains available at the top. Content centers at up to 1,020 points and contracts with the window. The running-pipeline landing page is Home; missing setup or startup errors still lead to Settings.

**Open Hark** in the tray keeps the current page. A second launch or a macOS reopen event opens History and cancels shortcut capture when leaving Settings. Both paths show the window, restore it from minimization and request focus ([app.rs:257-270](../../crates/hark-app/src/app.rs#L257-L270), [app.rs:498-521](../../crates/hark-app/src/app.rs#L498-L521), [app.rs:589-593](../../crates/hark-app/src/app.rs#L589-L593), [macos.rs:24-51](../../crates/hark-app/src/macos.rs#L24-L51), [sections.rs:79-81](../../crates/hark-app/src/ui/settings/sections.rs#L79-L81)).

Hark remembers the normal window size and position, ignoring minimized, maximized and fullscreen frames. It tolerates one point of rounding at the minimum size on fractionally scaled displays. If the saved location falls between displays or on a disconnected monitor, Hark centers the window on an attached display. Native Wayland restores only the size ([window_state.rs:68-90](../../crates/hark-app/src/window_state.rs#L68-L90), [window_state.rs:101-160](../../crates/hark-app/src/window_state.rs#L101-L160), [window_state.rs:165-190](../../crates/hark-app/src/window_state.rs#L165-L190), [window_state.rs:239-325](../../crates/hark-app/src/window_state.rs#L239-L325)).

On Linux and macOS, the activation listener uses a separate shutdown pipe, so it can exit even if `activate.sock` disappears. After a failed accept it waits up to 100 ms for shutdown before retrying ([lib.rs:574-590](../../crates/hark-single-instance/src/lib.rs#L574-L590), [lib.rs:619-658](../../crates/hark-single-instance/src/lib.rs#L619-L658)).

The footer shows the pipeline state, shortcut and routed models. With Live transcribe on, it names the live model. Hovering over a truncated provider line shows the full value once. A failed insertion directs you to History to copy the text, and a transcription error points there for a retry ([footer.rs:34-45](../../crates/hark-app/src/ui/footer.rs#L34-L45), [footer.rs:213-234](../../crates/hark-app/src/ui/footer.rs#L213-L234), [pipeline.rs:650-713](../../crates/hark-app/src/pipeline.rs#L650-L713)).

If cloud startup fails, the footer and tray distinguish **No STT key yet** from **Can't read the STT key from the OS keychain**. Only a missing key starts guided setup. Hover over the footer for the cause or choose **Open Settings** to reach Dictation ([pipeline.rs:52-78](../../crates/hark-app/src/pipeline.rs#L52-L78), [app.rs:111-134](../../crates/hark-app/src/app.rs#L111-L134), [footer.rs:130-156](../../crates/hark-app/src/ui/footer.rs#L130-L156)). During transcription, only a rejected credential triggers the key hint. Both HTTP 401 and 403 prompt a retry from History, but a 403 for missing model access leaves the key hint off ([pipeline.rs:688-712](../../crates/hark-app/src/pipeline.rs#L688-L712), [tests.rs:374-420](../../crates/hark-app/src/pipeline/tests.rs#L374-L420)).

An open window refreshes relative times such as "5 min ago" every 30 seconds. Closing it to the tray pauses that timer ([window_behavior.rs:7-9](../../crates/hark-app/src/window_behavior.rs#L7-L9), [window_behavior.rs:29-34](../../crates/hark-app/src/window_behavior.rs#L29-L34)).

Settings' Save changes / Discard bar stays outside its scroll area. The [update banner](UPDATES_AND_AUTOSTART.md#app-integration) keeps install and restart failures visible until dismissed or a new check starts. **Details** opens Updates. Destructive confirmations explain the consequence and initially focus Cancel. Existing settings drafts and editor state survive page navigation. Shortcut capture stops when leaving its settings page.

The banner and **Settings → Updates** explain what is blocking a restart. Finish dictation, recording, meeting processing and exports. Resolve pending dictation in History and finish or discard edits in Settings, Meetings, Invocations and Spellbook. Hark checks again after preparing the update. If new work has started, the download stays available for an explicit retry ([app.rs:189-221](../../crates/hark-app/src/app.rs#L189-L221), [pipeline.rs:193-212](../../crates/hark-app/src/pipeline.rs#L193-L212), [mod.rs:60-78](../../crates/hark-app/src/ui/meetings/mod.rs#L60-L78), [share.rs:157-163](../../crates/hark-app/src/ui/meetings/share.rs#L157-L163), [shell.rs:92-110](../../crates/hark-app/src/ui/shell.rs#L92-L110), [updates.rs:72-77](../../crates/hark-app/src/ui/settings/updates.rs#L72-L77), [update.rs:286-299](../../crates/hark-app/src/update.rs#L286-L299)).

Sources: [navigation](../../crates/hark-app/src/ui/navigation.rs), [shell](../../crates/hark-app/src/ui/shell.rs), [page routing](../../crates/hark-app/src/ui/pages.rs), [startup](../../crates/hark-app/src/app.rs).
<!-- END:AUTOGEN hark_12_desktop_ui_window -->

---

<!-- BEGIN:AUTOGEN hark_12_desktop_ui_pages -->
## Home, Insights, and Editors

- **Home** shows the shortcut, pipeline state, today's progress, streak and recent dictations. It flags partial days and links to History and Insights. **Copy** copies the full entry, even for a truncated preview. **Copied** expires after 800 ms, including time spent away from Home ([home.rs:69-104](../../crates/hark-app/src/ui/home.rs#L69-L104), [home.rs:13](../../crates/hark-app/src/ui/home.rs#L13), [home.rs:120-149](../../crates/hark-app/src/ui/home.rs#L120-L149)).
- **History** keeps grouped days, search, copy/delete actions, expandable raw transcripts, timing, and Spellbook selection handoff. Wide rows separate timestamps from content. Each row names the provider that wrote it in a provider chip (Deepgram, OpenAI, Gemini, OpenAI-compatible, On-device or On-device backup) and marks a fired invocation with an **Invocation** chip. The caption carries voice, model and cleanup (only when it ran), plus the raw provider label for one this build does not know ([`chips` and `caption`, row.rs:239-276](../../crates/hark-app/src/ui/history/row.rs#L239-L276)).
  - **Search and clear.** Press Ctrl+F (Cmd+F on macOS) to search. Prior rows stay visible with **Searching…** during a background search. **Clear all** covers every entry, including new arrivals while the dialog is open. Lifetime counters and numeric Insights stay. Esc cancels even when matches are empty, loading or unreadable ([mod.rs:138-164](../../crates/hark-app/src/ui/history/mod.rs#L138-L164), [mod.rs:344-365](../../crates/hark-app/src/ui/history/mod.rs#L344-L365), [search_tests.rs:54-124](../../crates/hark-app/src/ui/history/search_tests.rs#L54-L124)).
  - **Recovery.** A failed paste shows a warning and text preview. A failed transcription offers **Try again** for the clip held in memory. While retrying, both buttons are disabled. Success shows **Your dictation is ready to copy.** Hark never auto-pastes a retry. Use **Copy text**, then **Dismiss** ([recovery.rs:141-205](../../crates/hark-app/src/ui/history/recovery.rs#L141-L205)).
  - The banner holds one dictation in memory. Restarting the pipeline clears held audio and keeps text. Late text from the previous worker can still appear, even with history capture off, unless a newer recovery takes precedence ([recovery.rs:121-128](../../crates/hark-app/src/ui/history/recovery.rs#L121-L128), [pipeline.rs:401-426](../../crates/hark-app/src/pipeline.rs#L401-L426), [pipeline.rs:493-511](../../crates/hark-app/src/pipeline.rs#L493-L511), [tests.rs:459-529](../../crates/hark-app/src/pipeline/tests.rs#L459-L529), [Architecture](../core/ARCHITECTURE.md#recovering-a-dictation-that-did-not-arrive)).
  - **A "Not pasted" chip marks rows whose text never reached the cursor.** With history capture on, a failed paste and a recovered retry are both stored as ordinary rows carrying that Gold chip, so the words are still there after the banner is dismissed. They are left out of the lifetime counters and Insights ([row.rs:239-248](../../crates/hark-app/src/ui/history/row.rs#L239-L248), [Data Storage](../core/DATA_STORAGE.md#history-api)).
  - **Text can be selected to teach the Spellbook.** A drag across the final text in a collapsed row, or a click or drag in the expanded raw transcript, highlights whole words. The row's book button then opens the Spellbook with that span filled in, and saving or cancelling there returns to the same History entry. Ctrl+C copies the highlighted span. Highlighting follows each line across wraps and explicit line breaks. Invocation rows explain why adding a term is unavailable ([selectable.rs:167-186](../../crates/hark-app/src/ui/selectable.rs#L167-L186), [row.rs:43-49](../../crates/hark-app/src/ui/history/row.rs#L43-L49)). The full gesture is on [Spellbook](SPELLBOOK.md#adding-a-term-from-history) ([selection.rs:1-54](../../crates/hark-app/src/ui/history/selection.rs#L1-L54), [row.rs:120-140](../../crates/hark-app/src/ui/history/row.rs#L120-L140)).
- **Settings → Audio & shortcut** puts **Push-to-talk**, **Paste last dictation** and **Edit selected text** on one card. The recorder keeps the largest group of keys held together, taking the first in a tie, and commits on release. A restarted listener prompts you to record again. A lost hook switches to typed entry ([capture.rs:245-280](../../crates/hark-hotkey/src/capture.rs#L245-L280), [capture.rs:213-251](../../crates/hark-app/src/ui/settings/capture.rs#L213-L251)).
  - **Edit selected text** is off until you record a shortcut. Its hint names the provider the text goes to, and it warns when none is set up ([edit_shortcut.rs](../../crates/hark-app/src/ui/settings/edit_shortcut.rs), [Editing selected text](VOICE_CLEANUP.md#editing-selected-text)).
  - **Double-tap to talk hands-free** is off by default. Its hint states the time limit from `max_hold_s`. While a hands-free recording runs, the pill, footer, Home and tray tooltip say how to stop it ([Hands-free dictation](AUDIO_CAPTURE.md#hands-free-dictation)).
  - The automatic paste shortcut stays **Unassigned** if it conflicts with Meetings or could type or paste into the focused app on Linux or macOS. Explicit shortcuts that pass V through carry a warning ([hotkey.rs:280-310](../../crates/hark-app/src/ui/settings/hotkey.rs#L280-L310), [shortcut configuration](../core/CONFIGURATION.md#settings-schema)).
- **Meetings** (Windows, Linux and macOS 14.2+) offers background search, a live Me/Them transcript with **Stop**, speaker editing, notes, checkable action items and [sharing](MEETINGS.md#sharing-and-export). The consent reminder’s **Copy an announcement line** puts the message on the clipboard for you to paste ([mod.rs:199-219](../../crates/hark-app/src/ui/meetings/mod.rs#L199-L219), [mod.rs:401-424](../../crates/hark-app/src/ui/meetings/mod.rs#L401-L424)).
  - The processing count includes re-runs. Notices include a meeting ID when available. A waveform marks first transcription, a warning marks transcript replacement and a trash icon marks deletion ([mod.rs:246-255](../../crates/hark-app/src/ui/meetings/mod.rs#L246-L255), [mod.rs:446-449](../../crates/hark-app/src/ui/meetings/mod.rs#L446-L449), [meeting.rs:430-454](../../crates/hark-app/src/meeting.rs#L430-L454), [detail.rs:170-204](../../crates/hark-app/src/ui/meetings/detail.rs#L170-L204), [widgets.rs:101-119](../../crates/hark-app/src/ui/widgets.rs#L101-L119)).
- **Spellbook** has a raised vocabulary surface, editable terms, aliases (counted in a chip that opens them), the advanced mishearing control, and undo for the most recent addition. Leaving the page saves an active rename. A save error returns you to Spellbook. Undo follows the renamed entry. A closed Advanced field contributes no alias, and pressing Enter on a blank term preserves the History handoff ([pages.rs:122-129](../../crates/hark-app/src/ui/pages.rs#L122-L129), [state.rs:28-98](../../crates/hark-app/src/ui/spellbook/state.rs#L28-L98), [tests.rs:251-277](../../crates/hark-app/src/ui/spellbook/tests.rs#L251-L277)). A **List | Book** switch shows the same entries as a book (see [Book view](#book-view)). Above them, **Suggested** lists [terms Hark found in your history](SPELLBOOK.md#suggested-terms) with **Add** and **Dismiss**, or says what to turn on ([suggested.rs](../../crates/hark-app/src/ui/spellbook/suggested.rs)).
- **Invocations** retains trigger scope (now a chip), expansion text, validation, and explicit Save. Each invocation can also list exact alternate phrases for repeatable transcription errors. An invalid pending alternate blocks Save and displays one error ([aliases.rs:173-193](../../crates/hark-app/src/ui/invocations/aliases.rs#L173-L193)). The test panel uses the real matcher. When an exact trigger or alternate appears inside a longer dictation but requires the whole utterance, the hint explains how to retry without the extra words ([editor.rs:248-290](../../crates/hark-app/src/ui/invocations/editor.rs#L248-L290), [editor.rs:316-331](../../crates/hark-app/src/ui/invocations/editor.rs#L316-L331)). The same **List | Book** switch sits beside **New invocation**.
  - Spellbook and Invocations save edits immediately. Hark combines pending changes and reloads the dictation worker once active dictation and held audio retries are resolved. Valid edits can take effect in memory even if saving fails ([pages.rs:287-326](../../crates/hark-app/src/ui/pages.rs#L287-L326), [pipeline.rs:214-256](../../crates/hark-app/src/pipeline.rs#L214-L256), [app.rs:574-578](../../crates/hark-app/src/app.rs#L574-L578)).
- **Insights** has Overview, Your voice, and Performance tabs with 7-, 30-, or 90-day ranges. Overview combines words/dictations, estimated pace and time saved, median latency, daily bars, local-calendar activity/streaks, and optional app usage. Your voice shows vocabulary size, measured Spellbook replacements, invocation usage/output words, busiest local hour, and opt-in retained-history word/phrase analysis. Performance compares median/p95 completion latency and provider/voice usage. The first ten dictations have an introductory progress card. Measured panels are available from the first dictation. Lifetime totals are available below the selected range. Home and Insights use **1 day** for a single-day streak. The daily chart uses distinct whole-word ticks, showing just 0 and 1 for a one-word maximum ([charts.rs:32-37](../../crates/hark-app/src/ui/stats/charts.rs#L32-L37), [charts.rs:257-262](../../crates/hark-app/src/ui/stats/charts.rs#L257-L262)). **Read daily values** and **Read activity dates** expose chart data as text ([charts.rs:164-177](../../crates/hark-app/src/ui/stats/charts.rs#L164-L177), [charts.rs:243-252](../../crates/hark-app/src/ui/stats/charts.rs#L243-L252)). The chart test renders them on small native surfaces and requires finite bounds for every painted shape, except egui's invisible-shape value `Rect::NOTHING`. Since egui 0.38 a collapsing header always paints an invisible `Frame::NONE` rect ([charts.rs:286-312](../../crates/hark-app/src/ui/stats/charts.rs#L286-L312)).

If encrypted storage cannot open, the meeting control shows why recording is unavailable. The Meetings page includes the storage error and History shows the same cause. After restoring access, restart Hark to open storage again ([meeting controller](../../crates/hark-app/src/meeting.rs#L113-L129), [control card](../../crates/hark-app/src/ui/meetings/mod.rs#L135-L165)).

Moving a transcript line to another speaker wakes the window when storage replies, even if the line disappeared or the write failed. The detail view displays the failure beside the speaker controls ([mod.rs:253-308](../../crates/hark-app/src/storage/mod.rs#L253-L308), [meetings.rs:235-254](../../crates/hark-app/src/storage/meetings.rs#L235-L254), [detail.rs:276-296](../../crates/hark-app/src/ui/meetings/detail.rs#L276-L296)).

Meeting deletion is asynchronous and acknowledged. After confirmation, the detail view shows **Deleting meeting…** and disables conflicting actions while the storage worker removes audio and then the database record. It returns to the list automatically only on a success reply. Audio-removal failures keep the meeting record and show guidance to close any player, check file access, and retry. An unavailable worker or lost reply is displayed as unconfirmed deletion rather than success ([detail view and reply tests](../../crates/hark-app/src/ui/meetings/detail.rs), [storage deletion](../../crates/hark-app/src/storage/meetings.rs)).

### Interpreting Insights

Duration-based pace and time savings use only rows with measured clip duration, including capture padding; the UI shows measurement coverage. Savings compare those same words against a 40 WPM typing baseline. Older retained transcripts can supply counts and latency, but their missing duration and correction counts stay unknown. A partial-history notice distinguishes backfilled entries from complete tracking. Missing measurements display a dash rather than a fabricated value.

Invocation dictations count the spoken transcript toward dictated words. **Words in invocation output** is a separate total of full inserted output on dictations where an invocation fired; an anywhere-scope invocation includes the surrounding speech. Dictionary corrections count actual replacements across both Spellbook passes, not provider cleanup edits or a claimed accuracy score. Latency describes recorded successful completions, not a success/failure rate.

App names and text analysis each default off in Settings → Privacy. App detection samples only app identity at dictation start, never window/document titles or continuous activity; it is best effort on Windows, macOS, and local X11 and unavailable on Wayland. Turning it off stops future collection; previous labels remain until expiry or Reset stats. Word/phrase analysis reads retained transcripts locally without storing another text copy or contacting a provider. Reset stats clears numeric details and lifetime counters while retaining transcripts, so opted-in word analysis can still use that history.

Queries and text aggregation run on the storage worker. Home keeps its recent dictations and daily summary on screen as meeting segments arrive, and Insights keeps its current results. These caches refresh for changes to dictation history or stats. The Insights cache also keys on range, local date, and text-analysis choice, and discards replies for an obsolete range. A visible idle window schedules a single repaint for the next local midnight, respecting DST and rolling the date range forward without polling. ([Home preview](../../crates/hark-app/src/ui/home.rs#L152-L179), [Insights cache](../../crates/hark-app/src/ui/insights_cache.rs#L34-L86))

### Settings

| Section | Controls |
|---|---|
| General | Launch at startup, always on top, exit when the window is closed, appearance (theme and **Wizard lettering**), Close Program |
| Dictation | Speech provider, key, connection test and model settings. On-device Primary hides cloud speech controls. Backup, model downloads, voice, [voice per app](VOICE_CLEANUP.md#voice-per-app), cleanup and privacy guidance share this section ([stt_card.rs:26-54](../../crates/hark-app/src/ui/settings/stt_card.rs#L26-L54), [sections.rs:167-198](../../crates/hark-app/src/ui/settings/sections.rs#L167-L198)). |
| Audio & shortcut | Shortcut recording/manual entry, microphone picker and input meter |
| Meetings | Take notes toggle, optional start/stop shortcut, microphone, detection, speaker labels, [audio usage, storage cap and deletion](MEETINGS.md#retention-and-deletion). Deepgram and Gemini final passes share the corresponding dictation key ([meetings.rs:63-93](../../crates/hark-app/src/ui/settings/meetings.rs#L63-L93), [meetings.rs:296-317](../../crates/hark-app/src/ui/settings/meetings.rs#L296-L317)). |
| Behavior | Cleanup limits, single-word punctuation |
| Privacy | History capture/retention, opt-in [Spellbook suggestions](SPELLBOOK.md#suggested-terms) with the provider they are sent to, [recovery key](../core/DATA_STORAGE.md#recovery-key) save or unlock ([recovery_key.rs](../../crates/hark-app/src/ui/settings/recovery_key.rs)), optional local app tracking, optional retained-history word/phrase analysis, numeric retention and provider disclosures |
| Updates | Version, checking, download/install status, release details |

The **Windows communications default** label identifies the Windows audio role. A calling app may use a different microphone ([form.rs:207-217](../../crates/hark-app/src/ui/settings/form.rs#L207-L217)). The microphone meter in **Audio & shortcut** requests a refresh every 50 ms while it is open. Closing the window to the tray pauses those requests, and reopening the main window resumes them. The meter continues to refresh if the window still has focus, as can happen on Wayland. See [the meter](../../crates/hark-app/src/ui/settings/form.rs#L302-L328), [tray visibility](../../crates/hark-app/src/window_behavior.rs#L23-L27), and [the shared show function](../../crates/hark-app/src/app.rs#L516-L521).

**Speech to text** offers Deepgram, OpenAI, Gemini and OpenAI-compatible. Only OpenAI-compatible requires a model and endpoint ([provider_help.rs:43-51](../../crates/hark-app/src/ui/settings/provider_help.rs#L43-L51)). Builds without `live-stt` omit Gemini and OpenAI's **Live transcribe** toggle. The toggle uses the same OpenAI key, shows the live model and cost estimate, and retains a pinned batch model for when streaming is off. Switching providers clears the toggle ([form.rs:70-118](../../crates/hark-app/src/ui/settings/form.rs#L70-L118), [live_rows.rs:9-36](../../crates/hark-app/src/ui/settings/live_rows.rs#L9-L36), [form.rs:143-159](../../crates/hark-app/src/ui/settings/form.rs#L143-L159)).

**Gemini Live** connects directly to Google. Speech settings offer an optional model and Verbatim or Smart transcripts. When Smart takes over cleanup from the selected voice, the warning wraps to fit the available width ([form.rs:161-167](../../crates/hark-app/src/ui/settings/form.rs#L161-L167), [form.rs:395-412](../../crates/hark-app/src/ui/settings/form.rs#L395-L412), [widgets.rs:21-26](../../crates/hark-app/src/ui/widgets.rs#L21-L26)).

**Cleanup provider** offers Gemini even without Live speech. Switching cleanup providers resets the draft URL, model, account, tuning and pending cleanup key entry. Undo cannot restore cleared key text. A shared account shows the cached speech key status, including missing keys and keychain errors ([cleanup.rs:18-57](../../crates/hark-app/src/ui/settings/cleanup.rs#L18-L57), [cleanup.rs:75-80](../../crates/hark-app/src/ui/settings/cleanup.rs#L75-L80), [cleanup.rs:122-146](../../crates/hark-app/src/ui/settings/cleanup.rs#L122-L146), [keys.rs:183-199](../../crates/hark-app/src/ui/settings/keys.rs#L183-L199)).

To change the inherited Gemini chat URL for cleanup and meeting notes, open **Cleanup provider**. A saved copy of Google's old `/v1beta` default resolves to `/v1beta/openai` for inherited chat. Custom gateways keep their addresses ([cleanup.rs:149-165](../../crates/hark-app/src/ui/settings/cleanup.rs#L149-L165), [voice.rs:403-421](../../crates/hark-config/src/voice.rs#L403-L421)).

Speech, cleanup and meeting key editors refresh together when they share a keychain account. A change to an account’s saved destinations blocks storing or testing a key for the new address until you save the change. If the old address already has a key, use a separate cleanup account or remove the old key before saving. Sharing across multiple addresses requires **Store for all** ([keys.rs:88-134](../../crates/hark-app/src/ui/settings/keys.rs#L88-L134), [keys.rs:238-271](../../crates/hark-app/src/ui/settings/keys.rs#L238-L271), [sections.rs:200-220](../../crates/hark-app/src/ui/settings/sections.rs#L200-L220)).

Changing a key clears [dependent test results](../../crates/hark-app/src/ui/settings/test.rs) and restarts affected dictation workers. An active meeting keeps its current live adapter until the recording ends. Changing Gemini's chat address leaves the speech test valid because Live always connects to Google.

**Verify and repair** checks the local model and replaces only missing or damaged files. If **Delete** fails partway through, the card reports the error and checks which files remain before offering the next action ([local.rs:191-221](../../crates/hark-app/src/ui/settings/local.rs#L191-L221), [model_download.rs:119-132](../../crates/hark-app/src/model_download.rs#L119-L132), [download.rs:73-92](../../crates/hark-local-stt/src/download.rs#L73-L92), [model_download.rs:154-178](../../crates/hark-app/src/model_download.rs#L154-L178)).

Meetings also exposes **Reduce speaker echo**, off by default. Save applies it
from the next meeting. It reduces playback picked up by the meeting microphone;
the helper text recommends leaving it off with headphones and turning it off if
the local voice sounds worse. It does not change dictation or select a new
provider ([settings](../../crates/hark-app/src/ui/settings/meetings.rs),
[capture behavior](MEETINGS.md#reduce-speaker-echo)).

Section navigation is vertical when space permits and wraps above the content in narrow windows. Each section retains its own scroll position and shares one draft. Save validates, persists TOML, and restarts the pipeline; Discard restores saved fields. Theme changes, key actions, and model downloads remain immediate. Download and test completions are polled from root logic even when their section is hidden. Leaving shortcut settings or hiding the window cancels shortcut capture.

Within Settings, General is the initial section after setup. Startup and window preferences take effect on Save. Always on top affects the main window; the recording overlay keeps its own behavior. With **Exit when the window is closed** off (the default), the X hides Hark in the tray. With it on, the X exits. Without a working tray, the X always exits so Hark cannot become inaccessible. **Close Program** and the tray's **Quit** always use the full shutdown path, stopping dictation and flushing pending history writes; unsaved settings are discarded.

### First run

Setup offers cloud or on-device transcription, configuration, platform permission guidance and a first dictation. Choosing on-device downloads the model and selects Primary with Verbatim. Returning to cloud restores the previous voice if that pairing is unchanged. A later tray voice choice takes precedence. The no-key suggestion also remembers the cloud voice ([get_started.rs:38-58](../../crates/hark-app/src/ui/settings/get_started.rs#L38-L58), [onboarding.rs:189-216](../../crates/hark-app/src/ui/settings/onboarding.rs#L189-L216)).

Readiness follows the draft mode. Primary waits for the model download. Cloud and Backup require a successful test of the current provider configuration. Changing a stored key invalidates that test. Testing leaves the draft unsaved until **Save & continue** ([onboarding.rs:189-242](../../crates/hark-app/src/ui/settings/onboarding.rs#L189-L242), [get_started.rs:62-69](../../crates/hark-app/src/ui/settings/get_started.rs#L62-L69)).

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
