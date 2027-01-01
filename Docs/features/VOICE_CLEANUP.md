<!-- PAGE_ID: hark_09_voice_cleanup -->
<details>
<summary>Relevant source files</summary>

The following files were used as evidence for this page:

- [Cargo.toml:9-17](../../crates/hark-voice/Cargo.toml#L9-L17)
- [test.rs:192-225](../../crates/hark-app/src/ui/settings/test.rs#L192-L225)
- [crates/hark-voice/src/lib.rs](../../crates/hark-voice/src/lib.rs)
- [crates/hark-voice/src/voices.rs:1-345](../../crates/hark-voice/src/voices.rs#L1-L345)
- [crates/hark-voice/src/openai_compatible.rs:1-335](../../crates/hark-voice/src/openai_compatible.rs#L1-L335)
- [crates/hark-voice/src/error.rs:1-174](../../crates/hark-voice/src/error.rs#L1-L174)
- [crates/hark-voice/src/summary.rs:1-45](../../crates/hark-voice/src/summary.rs#L1-L45)
- [crates/hark-voice/src/speaker_refs.rs](../../crates/hark-voice/src/speaker_refs.rs)
- [crates/hark-voice/src/speaker_names.rs](../../crates/hark-voice/src/speaker_names.rs)
- [crates/hark-voice/src/misheard.rs](../../crates/hark-voice/src/misheard.rs) and [json_list.rs](../../crates/hark-voice/src/json_list.rs)
- [crates/hark-voice/src/edit.rs](../../crates/hark-voice/src/edit.rs) and [worker/edit.rs](../../crates/hark-pipeline/src/worker/edit.rs)
- [crates/hark-pipeline/src/meeting/speakers.rs](../../crates/hark-pipeline/src/meeting/speakers.rs)
- [crates/hark-config/src/voice.rs:1-398](../../crates/hark-config/src/voice.rs#L1-L398)
- [crates/hark-config/src/provider.rs](../../crates/hark-config/src/provider.rs)
- [crates/hark-pipeline/src/plan.rs](../../crates/hark-pipeline/src/plan.rs)
- [crates/hark-pipeline/src/worker.rs](../../crates/hark-pipeline/src/worker.rs)
- [crates/hark-pipeline/src/worker/shape.rs:1-216](../../crates/hark-pipeline/src/worker/shape.rs#L1-L216)
- [crates/hark-pipeline/src/worker/record.rs:1-84](../../crates/hark-pipeline/src/worker/record.rs#L1-L84)
- [crates/hark-pipeline/src/meeting/finish.rs](../../crates/hark-pipeline/src/meeting/finish.rs)
- [crates/hark-stt/src/lib.rs](../../crates/hark-stt/src/lib.rs)
- [crates/hark-stt/src/gemini_live/mode.rs](../../crates/hark-stt/src/gemini_live/mode.rs)

</details>

# Voice Cleanup

Meeting notes are an independent post-transcription request. The selected
Deepgram/Gemini final pass does not change the notes provider. An explicit re-run
of a saved recording first bakes the current names into its notes, then guesses
speaker names again and rewrites the notes from the replacement transcript when
notes are on; checked action items carry over. Dictation's Verbatim setting
does not disable new-meeting summaries
([finisher](../../crates/hark-pipeline/src/meeting/finish.rs),
[re-run](../../crates/hark-pipeline/src/meeting/rerun.rs),
[replacement](../../crates/hark-store/src/meetings.rs)).

> **Related Pages**: [Transcription](TRANSCRIPTION.md), [Spellbook](SPELLBOOK.md), [Invocations](INVOCATIONS.md), [Configuration and Secrets](../core/CONFIGURATION.md), [Meetings](MEETINGS.md)

---

<!-- BEGIN:AUTOGEN hark_09_voice_cleanup_overview -->
## Overview

A non-Verbatim voice can send the corrected transcript to a chat-completions provider before injection. The worker skips this request for a fired invocation, a provider-cleaned transcript, a missing cleanup plan or an utterance below the word threshold. A failed or rejected rewrite leaves the first Spellbook pass intact ([shape.rs:20-40](../../crates/hark-pipeline/src/worker/shape.rs#L20-L40), [shape.rs:68-145](../../crates/hark-pipeline/src/worker/shape.rs#L68-L145)).

```mermaid
graph TD
    A["Spellbook pass 1"] --> B{"Expansion or Smart?"}
    B -->|"Yes"| C["Skip separate cleanup"]
    B -->|"No"| D{"Cleanup eligible?"}
    D -->|"No"| E["Keep corrected text"]
    D -->|"Yes"| F["One cleanup request"]
    F -->|"Failed or rejected"| E
    F -->|"Accepted"| G["Spellbook pass 2"]
    C --> H["Return text"]
    E --> H
    G --> H
```

Cleanup runs on the worker with a 3-second connection limit. The total request budget scales from 4 to 10 seconds. Hark makes no cleanup retry ([lib.rs:40-62](../../crates/hark-voice/src/lib.rs#L40-L62), [lib.rs:71-81](../../crates/hark-voice/src/lib.rs#L71-L81)).

[Meeting notes](MEETINGS.md) resolve the Notes voice even when dictation uses Verbatim. If the speech provider has no chat preset and no override is set, the meeting notice directs you to **Cleanup provider** in Settings. You can leave the dictation voice unchanged ([speakers.rs:49-49](../../crates/hark-pipeline/src/meeting/speakers.rs#L49-L49), [finish.rs:456-481](../../crates/hark-pipeline/src/meeting/finish.rs#L456-L481), [finish.rs:628-643](../../crates/hark-pipeline/src/meeting/finish.rs#L628-L643)).

Sources: [shape.rs:20-145](../../crates/hark-pipeline/src/worker/shape.rs#L20-L145), [lib.rs:40-81](../../crates/hark-voice/src/lib.rs#L40-L81), [speakers.rs:49-49](../../crates/hark-pipeline/src/meeting/speakers.rs#L49-L49), [finish.rs:456-497](../../crates/hark-pipeline/src/meeting/finish.rs#L456-L497)

### Voice per app

`[[voice.apps]]` gives an app its own voice, such as Casual in a chat app. Every other app uses `voice.default`. All voices share one cleanup provider and key. At startup the pipeline builds one cleanup step per rule ([plan.rs](../../crates/hark-pipeline/src/plan.rs), [worker.rs](../../crates/hark-pipeline/src/worker.rs)).

Hark looks up the app in front when the shortcut engages and uses that app's voice even if focus moves before release. The lookup runs on its own thread while you speak. If the answer has not arrived by the time the transcript is ready, the dictation uses the default voice. It never waits. An app set to Verbatim makes no cleanup call, and Gemini Smart still replaces every voice. Retrying a failed dictation from History uses the voice of the app it was meant for.

The name is used for this and then dropped. It is saved with the dictation only if **Settings → Privacy** allows app names in Insights, and it never appears in the log. Wayland does not tell Hark which app is in front, so rules have no effect there.

In **Settings → Dictation → Voice per app**, choose **Add an app…** and switch to the app. Hark adds the first app that stays in front for a second ([app_voices.rs](../../crates/hark-app/src/ui/settings/app_voices.rs), [foreground.rs](../../crates/hark-pipeline/src/foreground.rs)).
<!-- END:AUTOGEN hark_09_voice_cleanup_overview -->

---

<!-- BEGIN:AUTOGEN hark_09_voice_cleanup_voices -->
## Voice Presets

Hark currently recognizes 11 voice names. The runtime parser ignores case and surrounding whitespace ([voices.rs:8-98](../../crates/hark-voice/src/voices.rs#L8-L98)).

| Voice | Intended transformation |
|---|---|
| `verbatim` | No cleanup adapter and no call |
| `grammar` | Correct grammar, spelling, punctuation, and capitalization without rephrasing |
| `clean` | Remove fillers/false starts/repetition while keeping wording and tone |
| `professional` | Polish into a business register |
| `casual` | Keep a relaxed conversational register |
| `notes` | Produce concise first-person work/ticket notes |
| `concise` | Remove repetition and redundancy while preserving facts |
| `direct` | Lead with the point and remove hedging/warm-up phrases |
| `plain` | Use courteous, non-technical wording without adding explanations |
| `pirate` | Novelty pirate diction while retaining facts and length |
| `custom` | Use the user's prompt text as the instruction |

The built-in instructions are defined together so their behavior is explicit and testable ([voices.rs:188-234](../../crates/hark-voice/src/voices.rs#L188-L234)). Every built-in prompt also receives a no-em/en-dash clause and a length-discipline clause; `custom` is the escape hatch and receives neither, because deliberate expansion or formatting may be the user's request. All prompts end with the return-only clause, and spellbook terms present as whole words ("cloud" is not present in "Cloudflare") are protected within a bounded 400-token-equivalent budget ([voices.rs:110-186](../../crates/hark-voice/src/voices.rs#L110-L186), [voices.rs:307-344](../../crates/hark-voice/src/voices.rs#L307-L344)).

The default voice is `clean`. Hark skips cleanup below five words and rejects built-in output above the larger of 1.4 times the input word count and the input count plus three. Setting a gate to zero disables it. The post-response expansion guard does not apply to `custom` ([voice.rs:49-123](../../crates/hark-config/src/voice.rs#L49-L123), [voices.rs:236-258](../../crates/hark-voice/src/voices.rs#L236-L258)).

Sources: [crates/hark-voice/src/voices.rs:8-138](../../crates/hark-voice/src/voices.rs#L8-L138), [crates/hark-voice/src/voices.rs:163-344](../../crates/hark-voice/src/voices.rs#L163-L344), [crates/hark-config/src/voice.rs:49-123](../../crates/hark-config/src/voice.rs#L49-L123)
<!-- END:AUTOGEN hark_09_voice_cleanup_voices -->

---

<!-- BEGIN:AUTOGEN hark_09_voice_cleanup_adapter -->
## Cleanup Adapter

`OpenAiCompatibleChat` posts a buffered JSON body to `{base_url}/chat/completions` with Bearer authentication. `hark-voice` serializes the request with `serde_json::to_vec` and passes the bytes to the caller's blocking client. Its manifest enables `reqwest`'s `blocking` and `rustls` features. It needs neither the `json` feature nor a direct `log` dependency ([Cargo.toml:9-17](../../crates/hark-voice/Cargo.toml#L9-L17), [openai_compatible.rs:16-18](../../crates/hark-voice/src/openai_compatible.rs#L16-L18), [openai_compatible.rs:87-114](../../crates/hark-voice/src/openai_compatible.rs#L87-L114), [openai_compatible.rs:284-309](../../crates/hark-voice/src/openai_compatible.rs#L284-L309)).

| Configuration | Result |
|---|---|
| Verbatim voice | No cleanup provider or key lookup |
| Explicit `[voice.provider]` | Uses the configured provider, endpoint, model and key account |
| OpenAI STT, batch or live, with no override | Reuses the OpenAI key and defaults to `gpt-6-luna` |
| Gemini STT with no override | Reuses the Gemini key and defaults to the `/v1beta/openai` chat endpoint and `gemini-3.5-flash-lite` |
| Deepgram or generic OpenAI-compatible STT with no override | Warns and falls back to Verbatim |

**Use a different provider for cleanup** offers OpenAI, Gemini and OpenAI-compatible endpoints. Switching presets resets the model, gateway, key account and tuning. Gemini chat works even in builds without live speech. When the override shares the speech account, Settings shows whether the key is stored, missing or inaccessible. Primary mode exposes the shared key editor here ([cleanup.rs:29-58](../../crates/hark-app/src/ui/settings/cleanup.rs#L29-L58), [cleanup.rs:117-146](../../crates/hark-app/src/ui/settings/cleanup.rs#L117-L146)).

Inherited cleanup honors a custom speech gateway. For Gemini, an omitted speech URL or a saved copy of Google's old `https://generativelanguage.googleapis.com/v1beta` default selects the chat URL ending in `/v1beta/openai`. This correction leaves explicit `[voice.provider]` URLs alone ([voice.rs:403-422](../../crates/hark-config/src/voice.rs#L403-L422), [voice.rs:594-614](../../crates/hark-config/src/voice.rs#L594-L614)).

Only the OpenAI preset with `gpt-6-luna` supplies `reasoning_effort = "none"` automatically. Other models use their own defaults. A nonblank override wins. See [Voice Presets Config](../core/CONFIGURATION.md#voice-presets-config) for compatible endpoints that require a model ID ([voice.rs:179-186](../../crates/hark-config/src/voice.rs#L179-L186), [voice.rs:245-253](../../crates/hark-config/src/voice.rs#L245-L253), [openai_compatible.rs:67-81](../../crates/hark-voice/src/openai_compatible.rs#L67-L81)).

Dictation and both Settings tests use `hark_pipeline::cleanup_config` for the model options, prompt and Spellbook terms. **Test cleanup** uses Clean when the default voice is Verbatim. Save first if the test would send an existing account’s key to a new address ([keys.rs:112-143](../../crates/hark-app/src/ui/settings/keys.rs#L112-L143)). The button stays disabled without a provider. Changing the key, resolved provider or test voice clears stale results ([plan.rs:77-96](../../crates/hark-pipeline/src/plan.rs#L77-L96), [test.rs:231-267](../../crates/hark-app/src/ui/settings/test.rs#L231-L267), [cleanup.rs:247-293](../../crates/hark-app/src/ui/settings/cleanup.rs#L247-L293), [cleanup.rs:306-313](../../crates/hark-app/src/ui/settings/cleanup.rs#L306-L313)).

The `cleanup_spike` example uses the same OpenAI preset, including `reasoning_effort = "none"` and no temperature, alongside a pinned comparison model ([cleanup_spike.rs:79-101](../../crates/hark-voice/examples/cleanup_spike.rs#L79-L101), [cleanup_spike.rs:414-429](../../crates/hark-voice/examples/cleanup_spike.rs#L414-L429)).

With cloud speech enabled, speech and cleanup share one startup GET when their base URLs match. A different cleanup URL gets its own GET. Gemini Live needs HTTP warm-up only for cleanup ([plan.rs:248-252](../../crates/hark-pipeline/src/plan.rs#L248-L252), [plan.rs:371-381](../../crates/hark-pipeline/src/plan.rs#L371-L381), [worker.rs:173-185](../../crates/hark-pipeline/src/worker.rs#L173-L185)).

**On-device Primary skips both startup requests.** With a nonblank key, an eligible voice can still send text for cleanup. If the inherited speech key is missing or blank, Hark skips the request and keeps the corrected transcript ([plan.rs:152-172](../../crates/hark-pipeline/src/plan.rs#L152-L172), [tests.rs:443-468](../../crates/hark-pipeline/src/tests.rs#L443-L468), [prewarm_tests.rs:365-383](../../crates/hark-pipeline/src/worker/prewarm_tests.rs#L365-L383)).

The adapter fences the input in `<transcript>` tags and tells the model to edit the content. It protects only terms found in that input and clamps `max_completion_tokens` to 512–4,096. `CleanupConfig` redacts the API key and custom prompt in debug output and shows only a term count ([openai_compatible.rs:20-58](../../crates/hark-voice/src/openai_compatible.rs#L20-L58), [openai_compatible.rs:226-241](../../crates/hark-voice/src/openai_compatible.rs#L226-L241), [openai_compatible.rs:284-297](../../crates/hark-voice/src/openai_compatible.rs#L284-L297)).

Each request gets 4 seconds plus 5 ms per input character, capped at 10 seconds. For example, 200 characters get 5 seconds and 1,200 get 10. The request and its error handler use the same bound ([lib.rs:45-62](../../crates/hark-voice/src/lib.rs#L45-L62), [lib.rs:87-96](../../crates/hark-voice/src/lib.rs#L87-L96), [openai_compatible.rs:299-315](../../crates/hark-voice/src/openai_compatible.rs#L299-L315)).

Sources: [Cargo.toml:9-17](../../crates/hark-voice/Cargo.toml#L9-L17), [openai_compatible.rs:16-114](../../crates/hark-voice/src/openai_compatible.rs#L16-L114), [openai_compatible.rs:226-329](../../crates/hark-voice/src/openai_compatible.rs#L226-L329), [voice.rs:347-434](../../crates/hark-config/src/voice.rs#L347-L434), [plan.rs:77-265](../../crates/hark-pipeline/src/plan.rs#L77-L265), [test.rs:231-267](../../crates/hark-app/src/ui/settings/test.rs#L231-L267), [cleanup.rs:247-313](../../crates/hark-app/src/ui/settings/cleanup.rs#L247-L313), [worker.rs:173-185](../../crates/hark-pipeline/src/worker.rs#L173-L185), [tests.rs:443-468](../../crates/hark-pipeline/src/tests.rs#L443-L468), [prewarm_tests.rs:346-383](../../crates/hark-pipeline/src/worker/prewarm_tests.rs#L346-L383), [lib.rs:40-62](../../crates/hark-voice/src/lib.rs#L40-L62)
<!-- END:AUTOGEN hark_09_voice_cleanup_adapter -->

---

<!-- BEGIN:AUTOGEN hark_09_voice_cleanup_pipeline -->
## Pipeline Behavior

Both normal dictation and a History retry call `shape_transcript`. The first Spellbook pass precedes invocation matching. A fired invocation bypasses cleanup, the second Spellbook pass and the optional removal of a single word's trailing period ([shape.rs:20-47](../../crates/hark-pipeline/src/worker/shape.rs#L20-L47), [worker.rs:566-580](../../crates/hark-pipeline/src/worker.rs#L566-L580), [held.rs:105-132](../../crates/hark-pipeline/src/worker/held.rs#L105-L132)).

For an ordinary transcript with a cleanup plan, the worker applies these checks ([shape.rs:74-145](../../crates/hark-pipeline/src/worker/shape.rs#L74-L145)).

1. Skip text below `skip_below_words`. Otherwise, make one request.
2. Reject built-in voice output above `max(input_words × max_expansion_ratio, input_words + 3)` when the ratio gate is enabled ([voices.rs:242-259](../../crates/hark-voice/src/voices.rs#L242-L259)).
3. Reject a built-in response that introduces words beginning with `transcript` or `rewrit`, or retains none of at least three distinct input words of four or more letters. Custom prompts bypass both response guards ([voices.rs:261-305](../../crates/hark-voice/src/voices.rs#L261-L305)).
4. Apply Spellbook pass 2 to accepted output. On failure or rejection, keep the first pass and omit cleanup timing.

History attributes an accepted rewrite to its voice and model. Skipped or failed cleanup normally records Verbatim. For a Gemini Live Smart result, the STT model supplies the cleanup and History labels the voice `smart`. The worker adds replacement counts from both Spellbook passes. Provider edits do not increase that count ([record.rs:50-81](../../crates/hark-pipeline/src/worker/record.rs#L50-L81)).

When period removal is enabled, `Hello.` becomes `Hello`. Hark removes a single trailing dot only when the lone token contains a letter or number. It preserves `So...`, `?.` and `👏.` ([shape.rs:200-216](../../crates/hark-pipeline/src/worker/shape.rs#L200-L216), [tests.rs:133-170](../../crates/hark-pipeline/src/worker/tests.rs#L133-L170)).

The worker caches the final text for paste-last when it starts an injection attempt. A failed injection returns the same record to the UI as `NotPasted`. Re-pasting sends that stored text without another cleanup request ([worker.rs:566-580](../../crates/hark-pipeline/src/worker.rs#L566-L580), [worker.rs:611-652](../../crates/hark-pipeline/src/worker.rs#L611-L652)).

**Gemini Live Smart** supplies one formatted string in both `Transcript.text` and `Transcript.cleaned`. Selecting the Verbatim **voice** does not disable Smart. Select Verbatim under **Speech to text → Transcript** to keep literal wording. A recognized Smart refusal triggers recovery. A Verbatim replay is eligible for the usual cleanup checks ([mode.rs:91-122](../../crates/hark-stt/src/gemini_live/mode.rs#L91-L122), [form.rs:395-412](../../crates/hark-app/src/ui/settings/form.rs#L395-L412), [row.rs:274-285](../../crates/hark-app/src/ui/history/row.rs#L274-L285), [route.rs:113-131](../../crates/hark-pipeline/src/route.rs#L113-L131)).

Meeting chunks use the finished-clip route in Verbatim mode or run locally. Their text receives Spellbook correction independently of dictation cleanup ([route.rs:120-143](../../crates/hark-pipeline/src/route.rs#L120-L143), [live.rs:270-319](../../crates/hark-pipeline/src/meeting/live.rs#L270-L319)).

Sources: [shape.rs:20-145](../../crates/hark-pipeline/src/worker/shape.rs#L20-L145), [record.rs:50-81](../../crates/hark-pipeline/src/worker/record.rs#L50-L81), [worker.rs:566-652](../../crates/hark-pipeline/src/worker.rs#L566-L652), [held.rs:105-132](../../crates/hark-pipeline/src/worker/held.rs#L105-L132), [voices.rs:242-305](../../crates/hark-voice/src/voices.rs#L242-L305), [mode.rs:91-122](../../crates/hark-stt/src/gemini_live/mode.rs#L91-L122), [route.rs:113-143](../../crates/hark-pipeline/src/route.rs#L113-L143), [live.rs:270-319](../../crates/hark-pipeline/src/meeting/live.rs#L270-L319)
<!-- END:AUTOGEN hark_09_voice_cleanup_pipeline -->

---

<!-- BEGIN:AUTOGEN hark_09_voice_cleanup_edit -->
## Editing Selected Text

Select text in any app, hold the edit shortcut, and say what to do with it: "make this shorter", "translate to French", "turn this into a list". Let go of every key and the new text replaces the selection. It is off until you set a shortcut in **Settings → Audio & shortcut → Edit selected text**.

**What is sent.** The selected text and what you said, to the same provider cleanup uses, even when every voice is Verbatim. What you say is transcribed like a dictation first. Nothing is saved in History or counted in Insights, and no text reaches the log ([plan.rs](../../crates/hark-pipeline/src/plan.rs), [worker/edit.rs](../../crates/hark-pipeline/src/worker/edit.rs)).

1. On release, Hark [copies the selection](TEXT_INJECTION.md#reading-the-selected-text) and puts your clipboard back. With nothing selected it stops here and says so. No text has been sent by then, though a live speech provider has already received your voice while you spoke.
2. It transcribes the instruction and applies Spellbook corrections. Invocations and voices do not apply.
3. One request carries the instruction and the text as separate JSON fields. The prompt says to follow only the instruction, so orders inside a selected page or email are treated as text ([edit.rs](../../crates/hark-voice/src/edit.rs)).
4. The answer is pasted over the selection. Spaces and line breaks around the selection are kept.

| Limit or failure | What happens |
|---|---|
| More than 12,000 characters selected | No text is sent |
| No answer within 30 seconds, or an incomplete one | The selection stays as it was. Hark does not retry |
| What you said is not an instruction | The selection stays as it was |
| You switched to another app meanwhile | Nothing is pasted there. The paste-last shortcut inserts the text |
| The transcription failed | The selection stays as it was. There is no retry from History, because by then the selection may be gone |

**Known limits**

- Hark reads and writes plain text, so bold, links and other formatting in the selection are lost.
- Some editors copy the whole line when nothing is selected. Hark then edits that line and inserts the result at the cursor.
- Switching between two windows of the same app is not noticed, and neither is any switch on Wayland.
<!-- END:AUTOGEN hark_09_voice_cleanup_edit -->

---

<!-- BEGIN:AUTOGEN hark_09_voice_cleanup_api -->
## Public API

The crate root exports the cleanup trait, response type, voice and prompt helpers, and meeting APIs ([lib.rs:13-81](../../crates/hark-voice/src/lib.rs#L13-L81)).

| Item | Contract |
|---|---|
| `CleanupProvider` | Blocking, `Send` trait with `clean(text)` and a safe provider label; pipeline tests can replace it with a scripted cleaner |
| `Cleaned` | Accepted text plus full request wall time |
| `Voice` / `UnknownVoice` | Runtime voice enum and parsing error with the valid names |
| `system_prompt` / `present_terms` | Pure per-request prompt assembly and protected-term filtering |
| `skips_cleanup` / `over_expanded` / `reads_as_reply` | Pure pre-request and post-response gates |
| `CleanupError` / mapping helpers | Log-safe error taxonomy and pure status/transport classification |
| `CONNECT_TIMEOUT_MS` | The shared client's 3-second connection bound, mirrored so error mapping can name it |
| `cleanup_timeout_ms` / `CLEANUP_TIMEOUT_FLOOR_MS` / `CLEANUP_TIMEOUT_MS` | The per-request timeout for an input of a given length: a 4-second floor plus 5 ms per character, up to the 10-second ceiling |
| `summarize` / `MeetingNotes` / `SummaryConfig` | One meeting request with a 120 s timeout. The prompt asks for braced speaker labels such as `{Speaker 2}`. Parsing converts recognized labels to `{{key}}` tokens using the meeting’s label table ([summary.rs:38-40](../../crates/hark-voice/src/summary.rs#L38-L40), [summary.rs:57-65](../../crates/hark-voice/src/summary.rs#L57-L65), [summary.rs:443-456](../../crates/hark-voice/src/summary.rs#L443-L456)) |
| `MeetingNotes::render` / `bake` / `carry_done_from` | `render` resolves speaker names for display and export. `bake` preserves those names before a rerun. A rewritten action inherits its check mark when the best word-set Jaccard score reaches 0.6 ([summary.rs:112-175](../../crates/hark-voice/src/summary.rs#L112-L175)) |
| `SpeakerRefs` / `speaker_spans` | `tokens`, `labels` (the serde default) or `frozen` (also any unknown value); `speaker_spans` splits a field into plain text and speaker names with exactly `render`'s text, for colored names ([speaker_refs.rs:13-105](../../crates/hark-voice/src/speaker_refs.rs#L13-L105)) |
| `guess_speaker_names` / `build_guess_request` / `parse_guesses` | One meeting-only request with numbered lines and default labels, limited to 60 s. Hark can recover complete guesses from a truncated list and validates each against the transcript ([speaker_names.rs:1-23](../../crates/hark-voice/src/speaker_names.rs#L1-L23), [speaker_names.rs:101-128](../../crates/hark-voice/src/speaker_names.rs#L101-L128), [speakers.rs:196-220](../../crates/hark-pipeline/src/meeting/speakers.rs#L196-L220)) |
| `find_misheard` / `build_misheard_request` / `MisheardPair` | One request over saved dictations for [suggested Spellbook terms](SPELLBOOK.md#suggested-terms), limited to 90 s and 20 pairs. Shares its request, error mapping and truncated-list recovery with name guessing through `json_list` ([misheard.rs](../../crates/hark-voice/src/misheard.rs), [json_list.rs](../../crates/hark-voice/src/json_list.rs)) |
| `edit_selection` / `build_edit_request` / `MAX_SELECTION_CHARS` | One request to [edit the selected text](#editing-selected-text), limited to 30 s and 12,000 characters. `None` means the instruction was not clear ([edit.rs](../../crates/hark-voice/src/edit.rs)) |

The notes parser skips complete non-JSON fragments such as `{Me}` before the object. It rejects an unfinished object or a field of the wrong type. Character limits stop before a partial speaker token ([summary.rs:346-360](../../crates/hark-voice/src/summary.rs#L346-L360), [summary.rs:457-514](../../crates/hark-voice/src/summary.rs#L457-L514)).

If a checked action has no match, Hark appends it. When carrying a baked action into new token-based notes, Hark keeps its text and owner literal so a reused speaker label cannot assign the task to someone else ([summary.rs:174-192](../../crates/hark-voice/src/summary.rs#L174-L192), [speaker_refs.rs:119-127](../../crates/hark-voice/src/speaker_refs.rs#L119-L127)).

An explicit `{"speakers":[]}` means the provider found no names. A missing list or a nonempty list with no parseable guesses triggers on-device naming rules ([speaker_names.rs:208-240](../../crates/hark-voice/src/speaker_names.rs#L208-L240), [speakers.rs:140-158](../../crates/hark-pipeline/src/meeting/speakers.rs#L140-L158)).

The concrete `CleanupConfig` and `OpenAiCompatibleChat` stay in the public `openai_compatible` module rather than being re-exported from the root. Construction rejects `Verbatim`, because reaching the adapter for a voice that promises no call is a caller bug handled by the pipeline's fail-open build path ([openai_compatible.rs:199-282](../../crates/hark-voice/src/openai_compatible.rs#L199-L282)). `summary` follows the same discipline in reverse: it reuses `openai_compatible`'s URL-building, response-parsing, and status/transport error mapping rather than duplicating them, so only the notes-specific prompt, JSON schema, and validation are new code ([summary.rs:6-12](../../crates/hark-voice/src/summary.rs#L6-L12)).

Sources: [crates/hark-voice/src/lib.rs](../../crates/hark-voice/src/lib.rs), [crates/hark-voice/src/openai_compatible.rs:199-282](../../crates/hark-voice/src/openai_compatible.rs#L199-L282), [crates/hark-voice/src/summary.rs:1-45](../../crates/hark-voice/src/summary.rs#L1-L45), [crates/hark-voice/src/speaker_refs.rs](../../crates/hark-voice/src/speaker_refs.rs), [speaker_names.rs:101-128](../../crates/hark-voice/src/speaker_names.rs#L101-L128), [speakers.rs:140-158](../../crates/hark-pipeline/src/meeting/speakers.rs#L140-L158)
<!-- END:AUTOGEN hark_09_voice_cleanup_api -->

---

<!-- BEGIN:AUTOGEN hark_09_voice_cleanup_errors -->
## Error Handling

Cleanup, meeting notes and speaker naming share `CleanupError`. The caller names the operation. Shared authentication and incomplete-response messages avoid labeling a notes failure as cleanup ([error.rs:208-219](../../crates/hark-voice/src/error.rs#L208-L219)). The error uses fixed categories, HTTP status and structural JSON details. It excludes provider response text, request URLs, credentials and prompts ([error.rs:9-57](../../crates/hark-voice/src/error.rs#L9-L57), [error_privacy.rs:17-72](../../crates/hark-voice/tests/error_privacy.rs#L17-L72)).

| Variant | Trigger and diagnostic |
|---|---|
| `Http` | A fixed transport category such as a connection or body transfer failure |
| `Auth` | HTTP 401 or 403. Hark checks `code`, `type` and `status` in order for an allowed reason, including Google’s `UNAUTHENTICATED` and `PERMISSION_DENIED`. A 401 without a recognized reason suggests checking the key ([error.rs:59-69](../../crates/hark-voice/src/error.rs#L59-L69), [error.rs:79-115](../../crates/hark-voice/src/error.rs#L79-L115)). |
| `RateLimited` | HTTP 429. A numeric `Retry-After` adds a delay in seconds. Otherwise the message omits the delay ([openai_compatible.rs:184-192](../../crates/hark-voice/src/openai_compatible.rs#L184-L192), [error.rs:221-233](../../crates/hark-voice/src/error.rs#L221-L233)). |
| `Timeout` | The 3-second connection bound or the input-specific request bound |
| `Provider` | Other HTTP status, an unusable response or a JSON error category and numeric location |

If a custom endpoint receives an empty model ID and returns HTTP 400 or 422, cleanup and meeting notes suggest setting a chat model. The hint omits the server's response and leaves authentication and rate-limit diagnostics unchanged ([error.rs:142-160](../../crates/hark-voice/src/error.rs#L142-L160), [openai_compatible.rs:318-326](../../crates/hark-voice/src/openai_compatible.rs#L318-L326), [summary.rs:543-560](../../crates/hark-voice/src/summary.rs#L543-L560)).

A successful HTTP response must contain usable text in `choices[0].message.content`. The parser rejects `length`, `content_filter`, `tool_calls` and `function_call` even if a prefix arrived. Compatible endpoints can omit `finish_reason`. After removing an echoed fence, empty content is an error. Only `stop` is retained in that diagnostic, with other or missing reasons shown as `unknown` ([openai_compatible.rs:116-179](../../crates/hark-voice/src/openai_compatible.rs#L116-L179), [chat_pure.rs:174-230](../../crates/hark-voice/tests/chat_pure.rs#L174-L230)).

If parsing fails, the worker keeps the complete pre-cleanup text and records no cleanup time ([shape.rs:79-86](../../crates/hark-pipeline/src/worker/shape.rs#L79-L86), [shape.rs:140-145](../../crates/hark-pipeline/src/worker/shape.rs#L140-L145)).

Sources: [error.rs:59-202](../../crates/hark-voice/src/error.rs#L59-L202), [summary.rs:543-560](../../crates/hark-voice/src/summary.rs#L543-L560), [openai_compatible.rs:116-179](../../crates/hark-voice/src/openai_compatible.rs#L116-L179), [chat_pure.rs:174-230](../../crates/hark-voice/tests/chat_pure.rs#L174-L230), [error_privacy.rs:17-72](../../crates/hark-voice/tests/error_privacy.rs#L17-L72), [shape.rs:74-145](../../crates/hark-pipeline/src/worker/shape.rs#L74-L145)
<!-- END:AUTOGEN hark_09_voice_cleanup_errors -->

---

## Regression tests to keep

Each of these was written for, or caught, a real bug ([what counts as a good test](../GLOSSARY.md#testing)). Fix the code before touching the test.

- `the_reported_reply_is_caught` ([hark-voice/tests/voices_pure.rs](../../crates/hark-voice/tests/voices_pure.rs)): the exact reply a user reported; cleanup must not answer a dictation.
- `ordinary_edits_in_every_register_are_kept` ([hark-voice/tests/voices_pure.rs](../../crates/hark-voice/tests/voices_pure.rs)): the same guard does not throw away good edits.
- `parse_response_rejects_nonempty_incomplete_cleanups` ([hark-voice/tests/chat_pure.rs](../../crates/hark-voice/tests/chat_pure.rs)): a cut-off cleanup is not pasted.
