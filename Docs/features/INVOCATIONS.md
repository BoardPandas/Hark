<!-- PAGE_ID: hark_08b_invocations -->
<details>
<summary>Relevant source files</summary>

The following files were used as evidence for this page:

- [crates/hark-spellbook/src/expander.rs](../../crates/hark-spellbook/src/expander.rs)
- [crates/hark-spellbook/src/matcher.rs](../../crates/hark-spellbook/src/matcher.rs)
- [crates/hark-config/src/invocations.rs](../../crates/hark-config/src/invocations.rs)
- [crates/hark-pipeline/src/worker.rs](../../crates/hark-pipeline/src/worker.rs)
- [crates/hark-pipeline/src/worker/shape.rs](../../crates/hark-pipeline/src/worker/shape.rs)
- [crates/hark-pipeline/src/worker/tests.rs](../../crates/hark-pipeline/src/worker/tests.rs)
- [crates/hark-pipeline/src/plan.rs](../../crates/hark-pipeline/src/plan.rs)
- [crates/hark-pipeline/src/events.rs](../../crates/hark-pipeline/src/events.rs)
- [crates/hark-stt/src/gemini_live.rs](../../crates/hark-stt/src/gemini_live.rs)
- [crates/hark-stt/src/gemini_live/mode.rs](../../crates/hark-stt/src/gemini_live/mode.rs)
- [crates/hark-store/src/lib.rs](../../crates/hark-store/src/lib.rs)
- [crates/hark-app/src/ui/invocations/mod.rs](../../crates/hark-app/src/ui/invocations/mod.rs)
- [crates/hark-app/src/ui/invocations/editor.rs](../../crates/hark-app/src/ui/invocations/editor.rs)
- [crates/hark-app/src/ui/invocations/aliases.rs](../../crates/hark-app/src/ui/invocations/aliases.rs)
- [crates/hark-app/src/ui/invocations/book.rs](../../crates/hark-app/src/ui/invocations/book.rs) and [crates/hark-app/src/ui/book.rs](../../crates/hark-app/src/ui/book.rs)
- [config/default-config.toml](../../config/default-config.toml)

</details>

# Invocations

> **Related Pages**: [Spellbook](SPELLBOOK.md), [Voice Cleanup](VOICE_CLEANUP.md), [Desktop UI](DESKTOP_UI.md), [Configuration and Secrets](../core/CONFIGURATION.md)

---

<!-- BEGIN:AUTOGEN hark_08b_invocations_overview -->
## Overview

An invocation pairs a spoken trigger phrase with a block of canned text. When the pipeline hears the trigger, the canned text is injected exactly as the user authored it, rather than whatever the speech-to-text provider transcribed. It is a text-expander built on top of dictation: say "access granted", get the paragraph listing what a support tech has access to.

The pass runs on the pipeline worker thread between spellbook pass 1 and the optional cleanup call, inside `shape_transcript` ([worker/shape.rs:23-57](../../crates/hark-pipeline/src/worker/shape.rs#L23-L57)). Running after pass 1 is deliberate: pass 1 canonicalizes the *spoken* words, which can only help a trigger match, and the expansion is inserted afterwards so the spellbook never rewrites it ([worker/shape.rs:157-164](../../crates/hark-pipeline/src/worker/shape.rs#L157-L164)).

```mermaid
graph TD
    A["STT transcript"] --> B["Spellbook pass 1"]
    B --> C["Invocation pass"]
    C --> D{"Trigger fired?"}
    D -->|"Yes"| E["Canned text verbatim"]
    D -->|"No"| F["Cleanup voice"]
    F --> G["Spellbook pass 2"]
    G --> H["Inject at cursor"]
    E --> H
    E --> I["History badge"]
    E --> J["Count spoken words"]
```

Three properties define the feature, and each is enforced by control flow rather than convention:

- **Verbatim injection.** The expansion is moved into the result string untouched; nothing downstream rewrites it ([expander.rs:159-165](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-spellbook/src/expander.rs#L159-L165)).
- **Cleanup is skipped entirely** when a trigger fires, so no model can reword the text and no request is billed ([worker/shape.rs:36-39](../../crates/hark-pipeline/src/worker/shape.rs#L36-L39), [worker/shape.rs:68-76](../../crates/hark-pipeline/src/worker/shape.rs#L68-L76)).
- **Stats count what was spoken**, not what was pasted ([hark-store lib.rs:411-424](../../crates/hark-store/src/lib.rs#L411-L424)).

Sources: [worker/shape.rs:23-76](../../crates/hark-pipeline/src/worker/shape.rs#L23-L76), [expander.rs:1-30](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-spellbook/src/expander.rs#L1-L30), [hark-store lib.rs:405-424](../../crates/hark-store/src/lib.rs#L405-L424)
<!-- END:AUTOGEN hark_08b_invocations_overview -->

---

<!-- BEGIN:AUTOGEN hark_08b_invocations_matching -->
## Trigger Matching and Scope

`Expander` lives in the spellbook crate and is a second consumer of the same guarded phonetic matcher that powers term correction, not a parallel implementation of it ([expander.rs:1-12](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-spellbook/src/expander.rs#L1-L12)). Reuse is a safety decision: Double Metaphone code equality alone collides common words with proper nouns, so the >= 4-char / all-alphabetic gate, the digit/short-word exact-only path, and the Jaro-Winkler confirmation all have to stay on the path.

The Spellbook adds one check that triggers do not get: it never rewrites a heard word that is already ordinary English ([known.rs](../../crates/hark-spellbook/src/known.rs)). A trigger is a phrase made of ordinary words, so that check would stop most near-misses from firing.

Inside the shared matcher, the one thing the two consumers do differently is the confirmation threshold. `window_matches` takes it as a parameter, and each caller supplies its own ([matcher.rs:106-117](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-spellbook/src/matcher.rs#L106-L117)):

| Consumer | Threshold | Constant | Rationale |
|---|---|---|---|
| `Corrector` (spellbook) | 0.85 | `JW_CONFIRM_THRESHOLD` ([matcher.rs:21](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-spellbook/src/matcher.rs#L21)) | A false positive corrupts one word |
| `Expander` (invocations) | 0.90 | `INVOCATION_JW_THRESHOLD` ([expander.rs:26](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-spellbook/src/expander.rs#L26)) | A false positive pastes a whole paragraph |

Each invocation can also carry exact alternate transcriptions. The primary trigger keeps the guarded phonetic behavior above; alternates match normalized words exactly, so an explicit phrase such as "come in and" can fire the "commit and" invocation without widening the fuzzy matcher. The invocation's scope and expansion apply to every alternate, and history still records the primary trigger rather than the misheard phrase.

Scope is per-invocation and decides where a trigger may fire ([expander.rs:34-40](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-spellbook/src/expander.rs#L34-L40)):

| Scope | Fires when | Result |
|---|---|---|
| `Utterance` (default) | The trigger accounts for every token in the dictation | The expansion replaces the entire text ([expander.rs:155-165](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-spellbook/src/expander.rs#L155-L165)) |
| `Anywhere` | The trigger appears as a token window inside a longer dictation | The expansion is spliced over the matched byte span ([expander.rs:167-215](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-spellbook/src/expander.rs#L167-L215)) |

`expand` tokenizes once, then runs the utterance pass before the anywhere pass. A whole-dictation hit returns immediately, because the trigger has consumed every spoken word and nothing else can apply ([expander.rs:151-165](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-spellbook/src/expander.rs#L151-L165)). The anywhere pass reuses `Corrector::correct`'s consume-and-splice algorithm over byte spans, so punctuation and casing surrounding a match survive without a reattachment step ([expander.rs:167-172](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-spellbook/src/expander.rs#L167-L172)).

Entries are sorted longest-first so a multi-word trigger wins an overlap against a shorter one, matching the spellbook's ordering contract; the sort is stable, so equal-length triggers keep their configured order ([expander.rs:108-111](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-spellbook/src/expander.rs#L108-L111)).

Because matching runs *after* spellbook pass 1, a trigger word the provider keeps mishearing can be repaired for free by adding it to the Spellbook — the transcript is corrected before the trigger is ever compared ([expander.rs:20-25](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-spellbook/src/expander.rs#L20-L25)).

Sources: [expander.rs:14-215](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-spellbook/src/expander.rs#L14-L215), [matcher.rs:14-135](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-spellbook/src/matcher.rs#L14-L135)
<!-- END:AUTOGEN hark_08b_invocations_matching -->

---

<!-- BEGIN:AUTOGEN hark_08b_invocations_cleanup -->
## Why a Fired Invocation Skips Cleanup

When a trigger fires, `shape_transcript` nulls the cleanup plan before calling `cleaned_text`, which makes it hit its passthrough on the first line. The lines that do it, with the comments and the cancellation check between them left out ([worker/shape.rs:24-43](../../crates/hark-pipeline/src/worker/shape.rs#L24-L43)):

```rust
let (text, pass_one_replacements) = corrected_text(&worker.corrector, &transcript.text);
let expanded = expanded_text(&worker.expander, text);
let provider_cleaned = transcript.cleaned.is_some();
let plan = worker
    .cleanup
    .as_ref()
    .filter(|_| should_run_cleanup(expanded.fired.is_some(), provider_cleaned));
let mut cleaned = cleaned_text(plan, &worker.corrector, expanded.text);
```

`should_run_cleanup` is false when an invocation fired or when a fused provider already cleaned the text ([worker/shape.rs:68-76](../../crates/hark-pipeline/src/worker/shape.rs#L68-L76)). `shape_transcript` is the one path for both a live dictation and a retry of a held clip from History, so a recovered dictation that says a trigger phrase fires the invocation and skips cleanup in exactly the same way ([worker/shape.rs:11-20](../../crates/hark-pipeline/src/worker/shape.rs#L11-L20)).

Sources: [worker/shape.rs:23-76](../../crates/hark-pipeline/src/worker/shape.rs#L23-L76)

That single `Option::filter` closes four failure modes at once ([worker/shape.rs:166-178](../../crates/hark-pipeline/src/worker/shape.rs#L166-L178)):

| Failure mode | What would happen without the filter |
|---|---|
| Expansion guard | `hark_voice::over_expanded` allows `max(words * ratio, words + 3)`, so a 3-word utterance expanding to 60 words gets an allowance of 6 — the expansion would be **silently discarded** in favour of the literal spoken words, at any ratio. `hark_voice::reads_as_reply` can discard it too, since canned text usually keeps none of the trigger phrase's words |
| Cost | A short, free, instant dictation would become a billed LLM round trip on the release-to-inject path |
| Latency and failure surface | An HTTP call that can time out or error would sit on the hot path for text that needed no model at all |
| Spellbook pass 2 | Phonetic post-correction would run over the expansion and could mangle URLs or product names inside the user's own authored text |

The protection has to be control flow rather than persuasion. Every built-in voice already carries `LENGTH_DISCIPLINE_CLAUSE`, instructing the model not to expand a short remark into a paragraph, so a "leave this untouched" prompt clause would be fighting the rest of the prompt ([worker/shape.rs:180-183](../../crates/hark-pipeline/src/worker/shape.rs#L180-L183), [voices.rs:127-134](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-voice/src/voices.rs#L127-L134)).

The regression test gives its `MockCleaner` an **empty script**, so any call to it panics — not panicking is the assertion. Its corrector is hostile in the same test, which simultaneously pins that spellbook pass 2 never runs over the expansion (`a_fired_invocation_never_calls_the_cleaner`, [worker/tests.rs:408-438](../../crates/hark-pipeline/src/worker/tests.rs#L408-L438)). A separate test pins the decision itself: `should_run_cleanup(true, _)` is false ([worker/tests.rs:219-230](../../crates/hark-pipeline/src/worker/tests.rs#L219-L230)).

**Accepted cost:** an `Anywhere` trigger inside a longer sentence means that whole dictation loses its cleanup pass, so filler words around the inserted text survive as spoken. The editor states this next to the scope control rather than leaving it to be discovered ([editor.rs:176-186](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-app/src/ui/invocations/editor.rs#L176-L186)).

Sources: [worker/shape.rs:23-76](../../crates/hark-pipeline/src/worker/shape.rs#L23-L76), [worker/shape.rs:157-196](../../crates/hark-pipeline/src/worker/shape.rs#L157-L196), [editor.rs:158-187](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-app/src/ui/invocations/editor.rs#L158-L187)
A fired expansion also passes through cancellation admission immediately before injection and becomes the worker's cached `last_text` so the paste-last shortcut re-injects that verbatim expansion without re-running cleanup ([worker.rs:617-629](../../crates/hark-pipeline/src/worker.rs#L617-L629)). Stopping the pipeline while transcription or cleanup is outstanding prevents a late paste, including canned text. A live failure still consumes the single replay budget; none of these lifecycle checks rewrite an expansion or enable cleanup for it ([worker](../../crates/hark-pipeline/src/worker.rs), [injection admission](../../crates/hark-pipeline/src/lifecycle.rs), [live attempt accounting](../../crates/hark-pipeline/src/stream.rs)).
Gemini Live (`gemini-transcribe-live-1`) must finish the transcription turn before its text reaches
invocation matching. A premature socket close now takes the existing full-clip
replay path instead of treating a transcript prefix as the complete utterance.
Final text sharing a frame with the completion marker is retained. Once an
invocation fires, its configured expansion still bypasses cleanup and rewriting
([live finalization](../../crates/hark-stt/src/gemini_live/session.rs#L187-L293),
[pipeline](../../crates/hark-pipeline/src/worker.rs)).
<!-- END:AUTOGEN hark_08b_invocations_cleanup -->

---

<!-- BEGIN:AUTOGEN hark_08b_invocations_config -->
## Configuration

The `[invocations]` section has lived in its own module from the start, because `hark-config/src/lib.rs` was already over the project's 500-line guideline when it was added ([invocations.rs:1-11](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-config/src/invocations.rs#L1-L11)). Every other section now has its own module too ([Configuration](../core/CONFIGURATION.md#settings-schema)). It is the last field on `Settings`, because it is the only section holding a TOML array-of-tables and those must follow every scalar key ([lib.rs:153-158](../../crates/hark-config/src/lib.rs#L153-L158)).

| Field | Type | Default | Meaning |
|---|---|---|---|
| `phrase` | string | `""` | What the user says; also the entry's identity ([invocations.rs:49](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-config/src/invocations.rs#L49)) |
| `aliases` | string array | `[]` | Exact alternate transcriptions that fire this invocation |
| `expansion` | string | `""` | What gets injected, byte for byte; multi-line permitted ([invocations.rs:51](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-config/src/invocations.rs#L51)) |
| `scope` | `"utterance"` \| `"anywhere"` | `"utterance"` | Where the trigger may fire ([invocations.rs:20-27](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-config/src/invocations.rs#L20-L27)) |

```toml
[[invocations.entries]]
phrase = "commit and"
aliases = ["come in and", "coming and"]
scope = "utterance"
expansion = """
Commit and push to main
"""
```

Sources: [default-config.toml:65-87](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/config/default-config.toml#L65-L87)

Adding `aliases` does not require another schema-version bump. The field is additive under `#[serde(default)]`, so existing invocation entries load with an empty alias list and older builds tolerate the unknown key ([invocations.rs](../../crates/hark-config/src/invocations.rs)).

There is also **no `Settings::validate` rule** for invocations. Hard-rejecting a bad phrase would make a hand-edited config unloadable and strand the user with no UI to repair it, so malformed entries are skipped at build time by `Expander` instead ([invocations.rs:8-11](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-config/src/invocations.rs#L8-L11)). `Expander::new` skips and counts three classes of entry, never logging the text itself ([expander.rs:69-117](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-spellbook/src/expander.rs#L69-L117)):

- a trigger tokenizing to fewer than `MIN_TRIGGER_WORDS` (2) words ([expander.rs:31](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-spellbook/src/expander.rs#L31));
- an empty expansion;
- a trigger phrase already claimed by an earlier primary trigger or alternate, compared as a normalized token sequence, where **first wins**.

An invalid or duplicate alternate is skipped individually; it does not disable an otherwise valid primary trigger. The pipeline reports only skipped counts, never the user-authored phrases or expansions.

The matcher itself is a derived artifact, rebuilt from the TOML on every pipeline start and cached nowhere, so the config file stays the single owner (`build_expander`, [pipeline plan.rs:11-57](../../crates/hark-pipeline/src/plan.rs#L11-L57)).

Sources: [invocations.rs:1-60](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-config/src/invocations.rs#L1-L60), [hark-config lib.rs:128-159](../../crates/hark-config/src/lib.rs#L128-L159), [pipeline plan.rs:11-57](../../crates/hark-pipeline/src/plan.rs#L11-L57)
<!-- END:AUTOGEN hark_08b_invocations_config -->

---

<!-- BEGIN:AUTOGEN hark_08b_invocations_ui -->
## The Invocations Page

Invocations sits with Spellbook in the sidebar’s personal tools group and uses the `LIGHTNING` glyph, drawn in the page’s Rose hue in the sidebar, the page header and before each phrase in the list ([navigation](../../crates/hark-app/src/ui/navigation.rs), [pages.rs `Page::hue`](../../crates/hark-app/src/ui/pages.rs)). The page splits the list, main editor, and alternate-phrase widget across sibling modules so no UI file crosses the hard size cap ([aliases.rs](../../crates/hark-app/src/ui/invocations/aliases.rs)).

The list uses a plain `ScrollArea::vertical().show()`, never `show_rows()`. Rows are non-uniform because a warning line appears only on entries that cannot fire, and `show_rows`'s `row_height * count` arithmetic desynchronizes the scrollbar and shifts rows under the cursor for heterogeneous lists ([mod.rs:83-95](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-app/src/ui/invocations/mod.rs#L83-L95)).

Each row renders the trigger in monospace, a scope chip, and a whitespace-flattened one-line preview of the expansion, so a multi-line expansion cannot stretch a row ([mod.rs:96-127](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-app/src/ui/invocations/mod.rs#L96-L127), [mod.rs:215-224](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-app/src/ui/invocations/mod.rs#L215-L224)). An entry that will never arm carries an inline warning naming the reason; `skip_reason` mirrors the expander's gate and marks the *later* duplicate, matching the first-wins rule ([mod.rs:226-245](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-app/src/ui/invocations/mod.rs#L226-L245)).

The editor commits on an explicit **Save** and never on `lost_focus` the way the spellbook editor does. Focus is lost by clicking a scrollbar or alt-tabbing, and every commit runs `save_to_disk` plus a full `pipeline.start()` — hook, worker, and capture restart including a keychain read ([editor.rs:1-8](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-app/src/ui/invocations/editor.rs#L1-L8)).

| Control | Behaviour |
|---|---|
| Trigger | Single-line field with inline validation that disables Save ([editor.rs:138-154](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-app/src/ui/invocations/editor.rs#L138-L154), [editor.rs:272-289](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-app/src/ui/invocations/editor.rs#L272-L289)) |
| Also recognize | Add/remove exact alternate phrases; validation prevents one invocation's alternate from stealing another invocation's trigger ([aliases.rs](../../crates/hark-app/src/ui/invocations/aliases.rs)) |
| Scope | Two radios; `Anywhere` adds the cleanup-skip consequence note ([editor.rs:158-187](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-app/src/ui/invocations/editor.rs#L158-L187)) |
| Expansion | `TextEdit::multiline` at 6 rows, injected byte for byte ([editor.rs:189-205](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-app/src/ui/invocations/editor.rs#L189-L205)) |
| Try it | Answers "Would fire" / "Would not fire" using the real matcher ([editor.rs:207-270](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-app/src/ui/invocations/editor.rs#L207-L270)) |

The test panel builds its preview `Expander` only when a `preview_dirty` flag is set, never per frame, because construction encodes every trigger phonetically ([editor.rs:224-238](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-app/src/ui/invocations/editor.rs#L224-L238)). When a probe does not fire, `Expander::closest` supplies the near-miss hint — the nearest trigger and how close it got — because "close but rejected" is the confusing case ([expander.rs:217-241](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-spellbook/src/expander.rs#L217-L241), [editor.rs:255-269](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-app/src/ui/invocations/editor.rs#L255-L269)).

Editor validation calls `hark_spellbook::phrase_word_count` and `normalized_phrase` rather than splitting on whitespace locally, so the editor, the row warnings, and the matcher can never disagree about what counts as a word — "access-granted" is two. Primary triggers and alternates share one collision namespace across invocations, preventing ambiguous rules ([aliases.rs](../../crates/hark-app/src/ui/invocations/aliases.rs)).

Persistence carries four obligations in order, and the last one is load-bearing ([pages.rs:288-309](../../crates/hark-app/src/ui/pages.rs#L288-L309)):

```rust
if views.invocations.show(ui, &mut settings.invocations) {
    views.invocations.set_notice(settings::save_to_disk(settings).err());
    pipeline.start(settings, ui.ctx());
    views.settings.draft.invocations = settings.invocations.clone();
}
```

Without that final line the Settings page keeps its pre-edit copy of the whole `Settings` struct and writes it wholesale on Save, resurrecting every deleted invocation — silent data loss with no error surfaced.

Sources: [mod.rs:1-302](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-app/src/ui/invocations/mod.rs#L1-L302), [editor.rs:1-371](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-app/src/ui/invocations/editor.rs#L1-L371), [pages.rs:288-309](../../crates/hark-app/src/ui/pages.rs#L288-L309)
<!-- END:AUTOGEN hark_08b_invocations_ui -->

---

<!-- BEGIN:AUTOGEN hark_08b_invocations_edge -->
## Edge Cases

**History and stats honesty.** `DictationRecord` carries the trigger that fired ([events.rs:27-31](../../crates/hark-pipeline/src/events.rs#L27-L31)), migration 003 adds a nullable `invocation` column with no backfill — every pre-003 row genuinely is "not an invocation" ([003_entries_invocation.sql:1-6](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-store/migrations/003_entries_invocation.sql#L1-L6)) — and the History row gains a badge plus a detail line naming the trigger ([row.rs:179-195](../../crates/hark-app/src/ui/history/row.rs#L179-L195), [row.rs:239-260](../../crates/hark-app/src/ui/history/row.rs#L239-L260)). An invocation row is also the one kind of History row that never offers text for the Spellbook: it holds canned text the user typed, not words anyone spoke, so there is nothing misheard in it to correct ([selection.rs:50-54](../../crates/hark-app/src/ui/history/selection.rs#L50-L54)).

The stats counter is the subtle one. The Stats page values every word at 1500 ms ("time saved vs typing at 40 WPM"), so counting the injected text would let a two-word trigger producing a 300-word expansion fabricate roughly seven and a half minutes of saved time. `spoken_word_count` counts `raw_text` when an invocation fired ([hark-store lib.rs:411-424](../../crates/hark-store/src/lib.rs#L411-L424)):

```rust
fn spoken_word_count(d: &NewDictation) -> i64 {
    match d.invocation {
        Some(_) => word_count(&d.raw_text),
        None => word_count(&d.final_text),
    }
}
```

Sources: [hark-store lib.rs:419-424](../../crates/hark-store/src/lib.rs#L419-L424)

Other behaviours worth knowing:

- **Empty invocation set is a pure passthrough.** `expand` short-circuits before tokenizing when no entry is armed, mirroring `Corrector`'s fast path ([expander.rs:134-145](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-spellbook/src/expander.rs#L134-L145)).
- **Casing and surrounding punctuation are irrelevant** to a whole-utterance hit, because they sit outside token spans ([expander.rs:151-155](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-spellbook/src/expander.rs#L151-L155)).
- **Alternates are exact and report the primary trigger.** They normalize casing and punctuation but never gain phonetic reach; history therefore names the rule the user authored, not the provider's mishearing.
- **Multiple different `Anywhere` triggers may fire in one dictation**; `fired` reports the first, which is enough to suppress cleanup and badge the row ([expander.rs:173-215](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-spellbook/src/expander.rs#L173-L215)).
- **Never log phrases or expansions.** `Invocation` derives `Debug` because `Settings` does, so a stray `{settings:?}` would dump every expansion to disk; the pipeline logs only counts and millis ([invocations.rs:39-43](https://github.com/BoardPandas/Hark/blob/bcfcc3fef6f02252870fc3f06440d99992818ade/crates/hark-config/src/invocations.rs#L39-L43), [worker/shape.rs:184-196](../../crates/hark-pipeline/src/worker/shape.rs#L184-L196)).

**Fused Gemini cleanup is already wired.** In Smart mode Gemini returns one tidied string in both `Transcript::text` and `Transcript::cleaned`; the pipeline matches invocations against `text` and uses `cleaned.is_some()` to suppress its separate cleanup call ([gemini_live/mode.rs:101-122](../../crates/hark-stt/src/gemini_live/mode.rs#L101-L122), [worker/shape.rs:31-39](../../crates/hark-pipeline/src/worker/shape.rs#L31-L39)). A fired invocation still wins after transcription: `expanded_text` replaces the provider string with the user-authored expansion, and `should_run_cleanup` prevents another model from rewriting it. The tradeoff is explicit: Smart-mode triggers are matched against Gemini's tidied wording rather than a guaranteed verbatim transcript, so Verbatim mode is preferable when literal trigger evidence matters. The one Smart output that is never matched is Gemini's canned refusal ("I'm just a language model and can't help with that."): `checked_text` rejects it before the pipeline sees it, and the Verbatim replay that follows is what the matcher checks ([gemini_live/mode.rs:49-99](../../crates/hark-stt/src/gemini_live/mode.rs#L49-L99)).

**Deferred on purpose.** Placeholders or variables in expansions (`{date}`, `{cursor}`) are not supported: they would break the byte-for-byte invariant this design's safety argument rests on. Sending trigger phrases to the STT provider as bias or keyterm hints is also deferred — biasing raises recall but also raises the odds the provider hallucinates a trigger out of similar-sounding audio, the wrong direction when a false fire pastes a paragraph.

Sources: [expander.rs:188-273](../../crates/hark-spellbook/src/expander.rs#L188-L273), [worker/shape.rs:23-76](../../crates/hark-pipeline/src/worker/shape.rs#L23-L76), [gemini_live/mode.rs:49-122](../../crates/hark-stt/src/gemini_live/mode.rs#L49-L122), [store/lib.rs](../../crates/hark-store/src/lib.rs), [003_entries_invocation.sql](../../crates/hark-store/migrations/003_entries_invocation.sql)
Detailed Insights retain invocation flags and counts independently of transcript capture for up to 366 days. Dictated-word totals still use spoken `raw_text` for invocation dictations. The separate **Words in invocation output** metric counts the full final text inserted on those rows; an anywhere-scope invocation includes surrounding speech, so the metric does not claim to isolate only the canned expansion. Optional local word/phrase analysis also uses spoken raw text for invocation rows. None of these metrics rewrites an expansion or adds cleanup ([numeric persistence](../../crates/hark-store/src/insights/persistence.rs), [local analysis](../../crates/hark-store/src/insights/patterns.rs)).
<!-- END:AUTOGEN hark_08b_invocations_edge -->

---

## Book view

The **List | Book** switch beside **New invocation** (saved in egui memory as `hark-invocations-view-v1`, List by default; see [Configuration](../core/CONFIGURATION.md)) shows the invocations as a book; see [Desktop UI](DESKTOP_UI.md#book-view) for page turning, layout and keyboard. Each entry opens with a drop cap in the page's Rose, then its scope as a chip, its alternates ("Also: …"), the expansion written out in full with its line breaks, the existing `skip_reason` warning (warning icon and text in the warning color, on its own line), and **Edit** and **Delete** ([book.rs](../../crates/hark-app/src/ui/invocations/book.rs)).

Editing lays the book flat: **Edit**, or **New invocation**, opens the same `editor::Draft` across the whole spread inside the book frame, and the page-turn row stays in place but disabled until the draft closes. **New invocation** is disabled while a draft is open in the book, so a second click cannot throw away what is being written. The draft's Save, Cancel and Delete go through `apply_outcome`, the same function the list's full-page editor uses, so both views produce the same `entries`; afterwards the book opens on the saved entry, or where a deleted one was ([mod.rs `apply_outcome`](../../crates/hark-app/src/ui/invocations/mod.rs)). Saving stays explicit, never on lost focus, because each commit restarts the pipeline. Switching views keeps an open draft: the list shows it as its full-page editor.

## Regression tests to keep

Each of these was written for, or caught, a real bug ([what counts as a good test](../GLOSSARY.md#testing)). Fix the code before touching the test.

- `a_fired_invocation_never_calls_the_cleaner` ([hark-pipeline/src/worker/tests.rs](../../crates/hark-pipeline/src/worker/tests.rs)): a fired invocation skips cleanup, so its text is pasted exactly as written.
- `a_typographic_apostrophe_does_not_take_the_pipeline_down` ([hark-spellbook/src/lib.rs](../../crates/hark-spellbook/src/lib.rs)): triggers use the same matcher, which once crashed on a curly apostrophe.
