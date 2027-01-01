# Voice per app

See the [scope and acceptance criteria](../intent/one-voice-does-not-fit-every-app/spec.md).

1. `hark-config`: `[[voice.apps]]`, its validation, and `cleanup_voice()` for everything that used to ask only about the default.
2. `hark-pipeline`: one cleanup step per rule on the shared client, picked by the app found at engagement.
3. `hark-pipeline::next_app`: wait for the user to switch to an app and stay there.
4. Settings → Dictation → Voice per app.

## Lessons Learned / Gotchas

- Anything that asked "is the default Verbatim?" to decide whether cleanup can run was wrong once an app could differ. Ask `Voice::cleanup_voice()`.
- The Insights opt-in used to be the only reason to look up the app. Keep the two apart: looking is one decision, storing the name is another.
- Poll the lookup, never wait for it. It finishes within 150 ms and a dictation takes longer than that, so a wait would only ever add time when something is already wrong.
- On Windows the task switcher and the taskbar are briefly the app in front. Picking needs the app to stay there for a second.
- No schema bump: an absent list means today's behavior.
- Not checked on real hardware: picking an app, and the names macOS and X11 report.
