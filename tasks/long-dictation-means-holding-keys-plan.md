# Hands-free dictation

See the [scope and acceptance criteria](../intent/long-dictation-means-holding-keys/spec.md).

1. `hark-hotkey`: report Esc from the three hooks when asked. Listener options move into one `Shortcuts` struct.
2. `hark-pipeline::hands_free`: a pure state machine between the listener and admission.
3. `hark-app`: the setting, and a `HandsFree` status wherever `Recording` is shown.

## Lessons Learned / Gotchas

- Keep one recording across both taps. Ending the first tap's recording would leave the worker busy waiting for the clip's tail when the second press arrives, and the press would be refused.
- Only the release of a press too short to be speech waits for a second tap. Everything else passes in the same call, so release-to-paste time does not change.
- Stop slightly before `max_hold_s`, not at it. The window keeps the most recent audio, so stopping late drops the opening words, and a live stream gives up on its turn.
- `UpMissed` from the stopping tap has to become a plain `Up`. The worker throws away an overlong recording whose release was missed, which is right for a hold and wrong here.
- The latch lives in the pipeline, not in the hook. The hook cannot know that a press was refused because Hark is busy.
- Esc is observed, not swallowed. Swallowing it while a latch was stuck would take Esc away from every app.
- Not checked on real hardware: the feel of the 300 ms tap and 400 ms gap, and Esc on macOS.
