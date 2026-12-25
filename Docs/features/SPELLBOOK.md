<!-- PAGE_ID: hark_08_spellbook -->
<details>
<summary>Relevant source files</summary>

The following files were used as evidence for this page:

- [crates/hark-spellbook/src/lib.rs:1-195](../../crates/hark-spellbook/src/lib.rs#L1-L195)
- [crates/hark-spellbook/src/matcher.rs:1-237](../../crates/hark-spellbook/src/matcher.rs#L1-L237)
- [crates/hark-spellbook/src/known.rs](../../crates/hark-spellbook/src/known.rs) and its word list, [data/english_words.txt](../../crates/hark-spellbook/data/english_words.txt)
- [crates/hark-spellbook/src/tokenize.rs:1-131](../../crates/hark-spellbook/src/tokenize.rs#L1-L131)
- [crates/hark-spellbook/src/snap.rs:1-99](../../crates/hark-spellbook/src/snap.rs#L1-L99)
- [crates/hark-spellbook/src/expander.rs:1-312](../../crates/hark-spellbook/src/expander.rs#L1-L312)
- [crates/hark-config/src/spellbook.rs:1-82](../../crates/hark-config/src/spellbook.rs#L1-L82)
- [crates/hark-config/src/load_save.rs](../../crates/hark-config/src/load_save.rs)
- [crates/hark-pipeline/src/lib.rs](../../crates/hark-pipeline/src/lib.rs)
- [crates/hark-pipeline/src/route.rs](../../crates/hark-pipeline/src/route.rs)
- [crates/hark-stt/src/openai_compatible.rs:57-90](../../crates/hark-stt/src/openai_compatible.rs#L57-L90)
- [crates/hark-stt/src/openai_transcribe.rs:63-85](../../crates/hark-stt/src/openai_transcribe.rs#L63-L85)
- [crates/hark-stt/src/deepgram.rs:39-57](../../crates/hark-stt/src/deepgram.rs#L39-L57)
- [crates/hark-stt/src/gemini_live/wire.rs:12-51](../../crates/hark-stt/src/gemini_live/wire.rs#L12-L51)
- [crates/hark-stt/src/openai_live/wire.rs:53-104](../../crates/hark-stt/src/openai_live/wire.rs#L53-L104)
- [crates/hark-app/src/ui/spellbook/mod.rs:1-506](../../crates/hark-app/src/ui/spellbook/mod.rs#L1-L506)
- [crates/hark-app/src/ui/spellbook/edit.rs](../../crates/hark-app/src/ui/spellbook/edit.rs)
- [crates/hark-app/src/ui/history/selection.rs](../../crates/hark-app/src/ui/history/selection.rs) and [crates/hark-app/src/ui/selectable.rs](../../crates/hark-app/src/ui/selectable.rs)
- [crates/hark-app/src/ui/spellbook/book.rs](../../crates/hark-app/src/ui/spellbook/book.rs) and [crates/hark-app/src/ui/book.rs](../../crates/hark-app/src/ui/book.rs)
- [crates/hark-pipeline/src/meeting/live.rs:54-319](../../crates/hark-pipeline/src/meeting/live.rs#L54-L319)
- [crates/hark-pipeline/src/meeting/finish.rs](../../crates/hark-pipeline/src/meeting/finish.rs)

</details>

# Spellbook

Meetings apply the same phonetic corrector to live lines, Deepgram refinements,
and Gemini Files window results. Explicit reprocessing of saved audio uses the
current spellbook; vocabulary hints may accompany provider requests. Invocation
expansions remain disabled for every meeting path
([live](../../crates/hark-pipeline/src/meeting/live.rs),
[rerun](../../crates/hark-pipeline/src/meeting/rerun.rs),
[Gemini](../../crates/hark-pipeline/src/meeting/gemini_final.rs)).

> **Related Pages**: [Transcription](TRANSCRIPTION.md), [Invocations](INVOCATIONS.md), [Voice Cleanup](VOICE_CLEANUP.md), [Configuration and Secrets](../core/CONFIGURATION.md), [Meetings](MEETINGS.md)

---

<!-- BEGIN:AUTOGEN hark_08_spellbook_overview -->
## Overview

A Spellbook entry pairs the desired spelling with optional exact aliases for repeatable mishearings. Cloud vocabulary hints contain only canonical terms. The local `Corrector` receives both terms and aliases, precomputes matches once and applies exact aliases before phonetic correction ([spellbook.rs:53-70](../../crates/hark-config/src/spellbook.rs#L53-L70), [route.rs:84-97](../../crates/hark-pipeline/src/route.rs#L84-L97), [lib.rs:330-332](../../crates/hark-pipeline/src/lib.rs#L330-L332), [lib.rs:47-62](../../crates/hark-spellbook/src/lib.rs#L47-L62)).

```mermaid
graph TD
    A["Configured spellbook entries"] --> B["Canonical terms"]
    A --> C["Exact aliases"]
    B --> D["Provider vocabulary hints"]
    B --> E["Guarded phonetic entries"]
    F["Transcript"] --> G["Tokenize once"]
    C --> H["Exact alias pass"]
    E --> I["Phonetic pass"]
    G --> H
    H --> I
    I --> J["Corrected transcript"]
```

For dictation, `shape_transcript` corrects the transcript before matching invocations. Only an accepted voice rewrite gets a second correction pass. A fired invocation keeps its authored text, including any trailing period. The record sums actual replacements from both passes. A skipped or rejected cleanup contributes zero ([shape.rs:19-45](../../crates/hark-pipeline/src/worker/shape.rs#L19-L45), [shape.rs:77-91](../../crates/hark-pipeline/src/worker/shape.rs#L77-L91), [shape.rs:122-143](../../crates/hark-pipeline/src/worker/shape.rs#L122-L143), [record.rs:69-76](../../crates/hark-pipeline/src/worker/record.rs#L69-L76)).

The worker tests count corrections across both passes. Insights stores the sum for delivered dictations. The count measures local substitutions and does not include edits made by the provider ([tests.rs:234-246](../../crates/hark-pipeline/src/worker/tests.rs#L234-L246), [lib.rs:297-315](../../crates/hark-store/src/lib.rs#L297-L315), [persistence.rs:7-29](../../crates/hark-store/src/insights/persistence.rs#L7-L29)).

Meeting transcription uses the same corrector on live lines and on Deepgram or Gemini final-pass segments. These paths leave invocation triggers as speech ([live.rs:315-323](../../crates/hark-pipeline/src/meeting/live.rs#L315-L323), [rerun.rs:178-190](../../crates/hark-pipeline/src/meeting/rerun.rs#L178-L190), [gemini_final.rs:59-70](../../crates/hark-pipeline/src/meeting/gemini_final.rs#L59-L70)).

Sources: [spellbook.rs:53-70](../../crates/hark-config/src/spellbook.rs#L53-L70), [lib.rs:47-109](../../crates/hark-spellbook/src/lib.rs#L47-L109), [shape.rs:19-143](../../crates/hark-pipeline/src/worker/shape.rs#L19-L143), [record.rs:69-76](../../crates/hark-pipeline/src/worker/record.rs#L69-L76), [tests.rs:234-246](../../crates/hark-pipeline/src/worker/tests.rs#L234-L246), [persistence.rs:7-29](../../crates/hark-store/src/insights/persistence.rs#L7-L29), [live.rs:315-323](../../crates/hark-pipeline/src/meeting/live.rs#L315-L323), [rerun.rs:178-190](../../crates/hark-pipeline/src/meeting/rerun.rs#L178-L190), [gemini_final.rs:59-70](../../crates/hark-pipeline/src/meeting/gemini_final.rs#L59-L70)
<!-- END:AUTOGEN hark_08_spellbook_overview -->

---

<!-- BEGIN:AUTOGEN hark_08_spellbook_matcher -->
## Phonetic Matcher

`Corrector` performs two ordered passes over one tokenization. The alias pass is exact and runs first; an alias is an explicit user instruction, so its claimed tokens cannot later be taken by a competing phonetic term. Aliases and canonical terms are both sorted longest-first to make multi-word matches win overlaps ([matcher.rs:126-194](../../crates/hark-spellbook/src/matcher.rs#L126-L194), [lib.rs:89-109](../../crates/hark-spellbook/src/lib.rs#L89-L109)).

When Hark builds the Spellbook, it chooses a matching rule for each word ([matcher.rs:196-208](../../crates/hark-spellbook/src/matcher.rs#L196-L208)).

| Path | Eligibility | Rule |
|---|---|---|
| Exact-only | Fewer than four characters, contains a digit/non-letter, or cannot be usefully encoded | Lowercased token text must be equal |
| Phonetic | At least four Unicode alphabetic characters with a non-empty code | The heard word must contain only letters, share a Double Metaphone code and score at least 0.85 on Jaro-Winkler similarity ([matcher.rs:14-21](../../crates/hark-spellbook/src/matcher.rs#L14-L21), [matcher.rs:247-259](../../crates/hark-spellbook/src/matcher.rs#L247-L259)) |

A match by sound is then refused if it would change a word that was heard correctly ([known.rs:16-67](../../crates/hark-spellbook/src/known.rs#L16-L67)). Sounding alike says nothing when the heard word is real: "support" shares both its four-letter code and most of its spelling with "Supportforge". Refused:

- a common English word, from a bundled 63,000-word list (SCOWL size 50), including its possessive;
- a word that belongs to any of the user's own terms, so one term never turns into another and the second pass after cleanup changes nothing further;
- a heard word of fewer than four letters, so an acronym such as "SLA" never becomes a longer term;
- a token that is not purely letters: email addresses, URLs, paths and numbers.

On the last word of a canonical match, Hark can correct the stem and preserve the exact possessive suffix. For example, `vosburg's` becomes `Vossburg's` and `vosburg’S` becomes `Vossburg’S`. Common contractions such as `it's` and `who’s` stay intact. Interior possessives and exact aliases require the full token ([tokenize.rs:22-38](../../crates/hark-spellbook/src/tokenize.rs#L22-L38), [matcher.rs:222-245](../../crates/hark-spellbook/src/matcher.rs#L222-L245), [lib.rs:364-394](../../crates/hark-spellbook/src/lib.rs#L364-L394)).

An explicit alias can override the vocabulary check. Its normalized words already match exactly, so `KnownWords::forbids` allows the replacement. Invocation triggers use the matcher directly without this vocabulary check ([lib.rs:148-160](../../crates/hark-spellbook/src/lib.rs#L148-L160), [expander.rs:204-218](../../crates/hark-spellbook/src/expander.rs#L204-L218)).

Identical word cores need no phonetic confirmation. Empty phonetic codes never match ([matcher.rs:247-259](../../crates/hark-spellbook/src/matcher.rs#L247-L259), [matcher.rs:276-286](../../crates/hark-spellbook/src/matcher.rs#L276-L286)). Invocations reuse this matcher at the stricter 0.90 threshold because a false positive can paste a whole canned response rather than rewrite one term ([expander.rs:17-31](../../crates/hark-spellbook/src/expander.rs#L17-L31)).

Before calling `rphonetic`, Hark folds input to the ASCII domain the library expects. Typographic apostrophes/quotes/dashes map to ASCII counterparts, common accented Latin letters map to bases, and other scripts or emoji are dropped; a resulting empty code falls back to exact-only matching. This prevents a multibyte character from triggering an invalid UTF-8 byte slice inside `rphonetic` while keeping cases such as `müller`/`muller` phonetically comparable ([matcher.rs:29-75](../../crates/hark-spellbook/src/matcher.rs#L29-L75)).

Sources: [crates/hark-spellbook/src/lib.rs:35-171](../../crates/hark-spellbook/src/lib.rs#L35-L171), [crates/hark-spellbook/src/matcher.rs:29-75](../../crates/hark-spellbook/src/matcher.rs#L29-L75), [crates/hark-spellbook/src/matcher.rs:100-286](../../crates/hark-spellbook/src/matcher.rs#L100-L286), [crates/hark-spellbook/src/expander.rs:17-31](../../crates/hark-spellbook/src/expander.rs#L17-L31)
<!-- END:AUTOGEN hark_08_spellbook_matcher -->

---

<!-- BEGIN:AUTOGEN hark_08_spellbook_tokenize -->
## Tokenization

A token stores the byte range of a word core in the original transcript plus a lowercase comparison copy. Punctuation outside the first and last alphanumeric character is excluded from the range, so splicing a canonical term preserves surrounding punctuation without reconstructing it ([tokenize.rs:1-20](../../crates/hark-spellbook/src/tokenize.rs#L1-L20), [tokenize.rs:50-65](../../crates/hark-spellbook/src/tokenize.rs#L50-L65)).

Whitespace, ASCII hyphens, Unicode dashes U+2010–U+2015 and the minus sign U+2212 separate words even without spaces. Interior apostrophes and slashes stay inside the token ([tokenize.rs:40-42](../../crates/hark-spellbook/src/tokenize.rs#L40-L42), [lib.rs:481-490](../../crates/hark-spellbook/src/lib.rs#L481-L490)).

| Input | Comparable tokens | Consequence |
|---|---|---|
| `modero, then` | `modero`, `then` | The comma survives replacement |
| `run hark-stt now` | `run`, `hark`, `stt`, `now` | One term shape matches spaced or hyphenated speech |
| `don't stop` | `don't`, `stop` | Interior apostrophe stays in the core |
| `müller café.` | `müller`, `café` | Unicode spans and lowercasing remain valid |
| `... -- !?` | none | Punctuation-only input is a no-op |

These cases are covered directly by tokenizer tests ([tokenize.rs:76-151](../../crates/hark-spellbook/src/tokenize.rs#L76-L151)). History selection uses the same tokenizer through `snap_to_tokens` and `snapped_text`, converting egui character ranges to token-aligned text so a clipped drag cannot create a correction the matcher will never see ([snap.rs:1-17](../../crates/hark-spellbook/src/snap.rs#L1-L17), [snap.rs:51-99](../../crates/hark-spellbook/src/snap.rs#L51-L99)).

Symbols distinguish canonical terms, even inside phrases. `c# sdk` becomes `C# SDK` when both `C# SDK` and `C++ SDK` are configured. A `.NET` entry leaves bare `net` alone. An exact alias such as `see sharp` can supply a missing symbol. Hark reuses punctuation already beside the match so a second pass leaves `C#` intact ([matcher.rs:100-123](../../crates/hark-spellbook/src/matcher.rs#L100-L123), [lib.rs:158-199](../../crates/hark-spellbook/src/lib.rs#L158-L199), [lib.rs:465-513](../../crates/hark-spellbook/src/lib.rs#L465-L513)).

Sources: [tokenize.rs:1-151](../../crates/hark-spellbook/src/tokenize.rs#L1-L151), [snap.rs:51-99](../../crates/hark-spellbook/src/snap.rs#L51-L99), [matcher.rs:100-123](../../crates/hark-spellbook/src/matcher.rs#L100-L123), [lib.rs:158-199](../../crates/hark-spellbook/src/lib.rs#L158-L199), [lib.rs:465-513](../../crates/hark-spellbook/src/lib.rs#L465-L513)
<!-- END:AUTOGEN hark_08_spellbook_tokenize -->

---

<!-- BEGIN:AUTOGEN hark_08_spellbook_biasing -->
## Provider Biasing

`provider_config` takes the canonical terms from `Settings.spellbook.terms()`. The selected model determines how the adapter sends them ([spellbook.rs:53-70](../../crates/hark-config/src/spellbook.rs#L53-L70), [route.rs:45-61](../../crates/hark-pipeline/src/route.rs#L45-L61), [route.rs:84-97](../../crates/hark-pipeline/src/route.rs#L84-L97)).

| Adapter | Vocabulary field | Limits and ordering |
|---|---|---|
| Whisper-family OpenAI-compatible | Multipart `prompt` | Comma-separated terms in entry order within an approximate 200-token budget ([openai_compatible.rs:62-90](../../crates/hark-stt/src/openai_compatible.rs#L62-L90)) |
| `gpt-transcribe` | Repeated multipart `keywords[]` | One field per term, with no glossary budget ([openai_transcribe.rs:63-85](../../crates/hark-stt/src/openai_transcribe.rs#L63-L85)) |
| Deepgram Nova | Repeated `keyterm` query parameters | URL-encoded in order ([deepgram.rs:39-57](../../crates/hark-stt/src/deepgram.rs#L39-L57)) |
| Gemini Live | `inputAudioTranscription.customVocabulary` | First 1,000 phrases, omitted when empty ([wire.rs:12-36](../../crates/hark-stt/src/gemini_live/wire.rs#L12-L36)) |
| OpenAI live | `audio.input.transcription.keywords` in `session.update` | Removes angle brackets, turns control characters into spaces, collapses whitespace and retains the first copy of each nonempty term. Omits an empty list ([wire.rs:53-104](../../crates/hark-stt/src/openai_live/wire.rs#L53-L104)) |

An OpenAI live fallback keeps the same terms but uses the batch model's multipart fields. Gemini replays over its Live socket with Verbatim mode ([route.rs:26-61](../../crates/hark-pipeline/src/route.rs#L26-L61), [route.rs:120-131](../../crates/hark-pipeline/src/route.rs#L120-L131)).

Meeting final passes use canonical terms too. Deepgram sends repeated `keyterm` values and Gemini includes spelling hints with each window ([rerun.rs:156-170](../../crates/hark-pipeline/src/meeting/rerun.rs#L156-L170), [meeting.rs:131-153](../../crates/hark-stt/src/meeting.rs#L131-L153), [gemini_final.rs:22-30](../../crates/hark-pipeline/src/meeting/gemini_final.rs#L22-L30), [meeting_gemini.rs:274-282](../../crates/hark-stt/src/meeting_gemini.rs#L274-L282)).

[Voice cleanup](VOICE_CLEANUP.md) gets the same canonical terms through the shared `cleanup_config` builder. For each request it protects only terms present as whole words in the outgoing text ([plan.rs:77-96](../../crates/hark-pipeline/src/plan.rs#L77-L96), [openai_compatible.rs:284-297](../../crates/hark-voice/src/openai_compatible.rs#L284-L297), [voices.rs:110-142](../../crates/hark-voice/src/voices.rs#L110-L142)).

Sources: [route.rs:26-97](../../crates/hark-pipeline/src/route.rs#L26-L97), [openai_compatible.rs:62-90](../../crates/hark-stt/src/openai_compatible.rs#L62-L90), [openai_transcribe.rs:63-85](../../crates/hark-stt/src/openai_transcribe.rs#L63-L85), [deepgram.rs:39-57](../../crates/hark-stt/src/deepgram.rs#L39-L57), [wire.rs:12-36](../../crates/hark-stt/src/gemini_live/wire.rs#L12-L36), [wire.rs:53-104](../../crates/hark-stt/src/openai_live/wire.rs#L53-L104), [meeting.rs:131-153](../../crates/hark-stt/src/meeting.rs#L131-L153), [meeting_gemini.rs:274-282](../../crates/hark-stt/src/meeting_gemini.rs#L274-L282), [plan.rs:77-96](../../crates/hark-pipeline/src/plan.rs#L77-L96)
<!-- END:AUTOGEN hark_08_spellbook_biasing -->

---

<!-- BEGIN:AUTOGEN hark_08_spellbook_api -->
## Public API

The crate root exposes the transcript corrector, invocation matcher, and token-aligned selection helpers. Configuration remains in `hark-config`; the spellbook crate accepts plain owned strings and stays independent of the settings schema ([lib.rs:20-33](../../crates/hark-spellbook/src/lib.rs#L20-L33), [lib.rs:47-72](../../crates/hark-spellbook/src/lib.rs#L47-L72)).

| Item | Contract |
|---|---|
| `Corrector::new(&[(String, Vec<String>)])` | Precomputes canonical phonetic entries and exact aliases once ([lib.rs:47-62](../../crates/hark-spellbook/src/lib.rs#L47-L62)) |
| `Corrector::from_terms(&[String])` | Compatibility/convenience constructor with no aliases ([lib.rs:64-69](../../crates/hark-spellbook/src/lib.rs#L64-L69)) |
| `Corrector::correct(&str)` | Returns `(corrected_text, replacement_count)` and never errors; a no-match result means only “left as transcribed” ([lib.rs:71-125](../../crates/hark-spellbook/src/lib.rs#L71-L125)) |
| `snap_to_tokens` / `snapped_text` | Expand UI character selections to the actual tokenizer's word boundaries ([snap.rs:51-82](../../crates/hark-spellbook/src/snap.rs#L51-L82)) |
| `Expander`, `Expansion`, `Scope` | Invocation matching/result types documented on [Invocations](INVOCATIONS.md) ([expander.rs:33-71](../../crates/hark-spellbook/src/expander.rs#L33-L71)) |
| `phrase_word_count` / `normalized_phrase` | Share trigger validation and identity rules with the matcher ([expander.rs:293-309](../../crates/hark-spellbook/src/expander.rs#L293-L309)) |

`correct` tokenizes and encodes the transcript once, tracks consumed windows across the exact and phonetic passes, and applies sorted byte-range splices at the end. An already-canonical match consumes its window to prevent overlap but produces no splice and does not increment the replacement count ([lib.rs:76-171](../../crates/hark-spellbook/src/lib.rs#L76-L171)).

Sources: [crates/hark-spellbook/src/lib.rs:20-171](../../crates/hark-spellbook/src/lib.rs#L20-L171), [crates/hark-spellbook/src/snap.rs:51-82](../../crates/hark-spellbook/src/snap.rs#L51-L82), [crates/hark-spellbook/src/expander.rs:33-71](../../crates/hark-spellbook/src/expander.rs#L33-L71), [crates/hark-spellbook/src/expander.rs:293-309](../../crates/hark-spellbook/src/expander.rs#L293-L309)
<!-- END:AUTOGEN hark_08_spellbook_api -->

---

<!-- BEGIN:AUTOGEN hark_08_spellbook_edge -->
## Edge Cases

| Case | Current behavior |
|---|---|
| Empty entries, empty text, or punctuation-only text | Identity result with zero replacements ([lib.rs:76-83](../../crates/hark-spellbook/src/lib.rs#L76-L83), [tokenize.rs:130-135](../../crates/hark-spellbook/src/tokenize.rs#L130-L135)) |
| Exact alias competes with a phonetic term | Alias wins because explicit user intent runs first and shares the consumed-token set ([lib.rs:94-109](../../crates/hark-spellbook/src/lib.rs#L94-L109)) |
| Multi-word overlaps | Longer token count wins; canonical terms then use character length as the tiebreaker ([matcher.rs:126-156](../../crates/hark-spellbook/src/matcher.rs#L126-L156)) |
| Short words, digits, non-Latin text | Exact-only matching; phonetic inference is never forced where Double Metaphone is unreliable ([matcher.rs:29-75](../../crates/hark-spellbook/src/matcher.rs#L29-L75), [matcher.rs:196-208](../../crates/hark-spellbook/src/matcher.rs#L196-L208)) |
| Legacy `terms` / `bias_terms` config | Schema 2 migrates values into `[[spellbook.entries]]`, preserves existing entries, and stamps the current version ([hark-config spellbook.rs:72-81](../../crates/hark-config/src/spellbook.rs#L72-L81), [load_save.rs:40-54](../../crates/hark-config/src/load_save.rs#L40-L54)) |
| Heard word is real English ("support", "could", "cloud") | Left alone, however close it sounds to a term. Add it as an alias to correct it anyway ([known.rs:16-67](../../crates/hark-spellbook/src/known.rs#L16-L67)) |
| Common-word alias | Allowed, but the editor warns because an exact alias made entirely of common words can fire frequently; the warning does not block the user's choice ([mod.rs:483-506](../../crates/hark-app/src/ui/spellbook/mod.rs#L483-L506), [edit.rs:103-126](../../crates/hark-app/src/ui/spellbook/edit.rs#L103-L126)) |

Editing the Spellbook attempts an immediate settings save. If the settings file failed to load or is now invalid, Hark backs up its original bytes before replacement. A read or backup error stops the write. The UI reports the error, updates the Settings draft and restarts the pipeline with the in-memory edits ([load_save.rs:159-191](../../crates/hark-config/src/load_save.rs#L159-L191), [pages.rs:250-286](../../crates/hark-app/src/ui/pages.rs#L250-L286)).

### Adding a term from History

The quickest way to teach the Spellbook a word is to pick the misheard text out of a History row. The steps, and what each one guarantees:

1. **Select the misheard words.** Two texts in a row can be selected: the final text in the collapsed row's preview, and the raw transcript in the expanded detail. In the preview only a drag selects, because a click there already opens or closes the row; in the raw transcript a click selects the word under the pointer. The highlight snaps to whole Spellbook tokens, so what is highlighted is exactly what would become the entry ([selection.rs:12-48](../../crates/hark-app/src/ui/history/selection.rs#L12-L48), [selectable.rs:59-68](../../crates/hark-app/src/ui/selectable.rs#L59-L68), [row.rs:76-87](../../crates/hark-app/src/ui/history/row.rs#L76-L87), [row.rs:195-206](../../crates/hark-app/src/ui/history/row.rs#L195-L206)).
2. **Press the book button on that row.** History hands the snapped span to the Spellbook and opens it. The span is filled in as an **alias**, and the term field waits for the correct spelling, so both what the provider heard and what should be injected are kept ([mod.rs:71-83](../../crates/hark-app/src/ui/spellbook/mod.rs#L71-L83), [pages.rs:145-163](../../crates/hark-app/src/ui/pages.rs#L145-L163)).
3. **Save or cancel.** Adding the term returns to History, on the entry the user was reading: the History page keeps its expanded row, search and scroll position while away. The **Cancel** link beside the "Hark heard …" line, or Esc in the term field, also returns to History and adds nothing. If the save to disk fails, the user stays on the Spellbook page, which is the one that shows why ([mod.rs:183-238](../../crates/hark-app/src/ui/spellbook/mod.rs#L183-L238), [mod.rs:270-295](../../crates/hark-app/src/ui/spellbook/mod.rs#L270-L295), [pages.rs:250-270](../../crates/hark-app/src/ui/pages.rs#L250-L270)).
4. **Undo if it was wrong.** Back on History, an "Added …" line offers **Undo** and **Dismiss**. The same line, without Dismiss, sits on the Spellbook page ([mod.rs:460-481](../../crates/hark-app/src/ui/spellbook/mod.rs#L460-L481), [history/mod.rs:142-175](../../crates/hark-app/src/ui/history/mod.rs#L142-L175)).

Three rules keep the gesture honest:

- **Invocation rows offer no selection.** They hold canned text the user typed, not words anyone spoke, so there is no mishearing in them to correct ([selection.rs:52-56](../../crates/hark-app/src/ui/history/selection.rs#L52-L56)).
- **A selection that is no longer on screen is dropped.** Collapsing a row hides its raw transcript. Removing the entry or filtering it out also clears the selection, so the book button is never live for text the user cannot see ([history/mod.rs:268-278](../../crates/hark-app/src/ui/history/mod.rs#L268-L278), [selection.rs:79-87](../../crates/hark-app/src/ui/history/selection.rs#L79-L87)).
- **Undo takes back exactly what the add did.** If the typed term already existed, the add only attached the alias to it, and Undo removes that alias alone. It used to delete the whole entry, along with every alias it already had ([edit.rs:64-99](../../crates/hark-app/src/ui/spellbook/edit.rs#L64-L99), `undoing_a_handoff_into_an_existing_term_keeps_that_term` in [tests.rs:74-85](../../crates/hark-app/src/ui/spellbook/tests.rs#L74-L85)).

Ctrl+C copies the highlighted span unless a text field has keyboard focus ([selectable.rs:130-142](../../crates/hark-app/src/ui/selectable.rs#L130-L142)).

Sources: [crates/hark-spellbook/src/lib.rs:76-171](../../crates/hark-spellbook/src/lib.rs#L76-L171), [crates/hark-spellbook/src/matcher.rs:29-75](../../crates/hark-spellbook/src/matcher.rs#L29-L75), [crates/hark-config/src/spellbook.rs:72-81](../../crates/hark-config/src/spellbook.rs#L72-L81), [crates/hark-config/src/load_save.rs:40-54](../../crates/hark-config/src/load_save.rs#L40-L54), [crates/hark-app/src/ui/spellbook/mod.rs:1-506](../../crates/hark-app/src/ui/spellbook/mod.rs#L1-L506), [crates/hark-app/src/ui/spellbook/edit.rs:64-126](../../crates/hark-app/src/ui/spellbook/edit.rs#L64-L126), [crates/hark-app/src/ui/history/selection.rs:1-85](../../crates/hark-app/src/ui/history/selection.rs#L1-L85), [crates/hark-app/src/ui/selectable.rs:59-172](../../crates/hark-app/src/ui/selectable.rs#L59-L172)
<!-- END:AUTOGEN hark_08_spellbook_edge -->

---

## Book view

The page's **List | Book** switch (saved in egui memory as `hark-spellbook-view-v1`, List by default; see [Configuration](../core/CONFIGURATION.md)) shows the same entries as a book; see [Desktop UI](DESKTOP_UI.md#book-view) for page turning, layout and keyboard. Each term opens with a drop cap in the Spellbook's Violet, then "Also heard as" with its aliases in monospace, then **Edit** and **Delete** ([book.rs](../../crates/hark-app/src/ui/spellbook/book.rs)).

Editing happens where the entry sits. **Edit** opens the term field and the alias editor; **Done** commits a pending term edit the way leaving the field would and closes the entry. Both views call the same `edit_term` and `alias_editor`, so the term still commits on Enter or lost focus, Esc cancels, and at most one entry is open. An open entry pins the book's position, so the spread cannot turn out from under the cursor. Deletes are applied after the book is drawn, as in the list. The pinned add row and the Undo row sit above both views; after an add the book opens to the spread holding the added (or merged) entry and marks it with a **New** chip. An add that came from History returns there first (see [Adding a term from History](#adding-a-term-from-history)), and the book is on that spread the next time the Spellbook is opened ([mod.rs `submit_add`, `edit_term`](../../crates/hark-app/src/ui/spellbook/mod.rs)). Every change returns the page's existing `changed` flag, so saving, the pipeline restart and the Settings-draft mirror are unchanged.

## Regression tests to keep

Each of these was written for, or caught, a real bug ([what counts as a good test](../GLOSSARY.md#testing)). Fix the code before touching the test.

- `a_real_english_word_is_never_rewritten_into_a_term_it_resembles` ([hark-spellbook/src/lib.rs](../../crates/hark-spellbook/src/lib.rs)): ordinary words are left alone.
- `a_typographic_apostrophe_does_not_take_the_pipeline_down` ([hark-spellbook/src/lib.rs](../../crates/hark-spellbook/src/lib.rs)): a curly apostrophe once stopped dictation.
- `correcting_twice_changes_nothing_more` ([hark-spellbook/src/lib.rs](../../crates/hark-spellbook/src/lib.rs)): the second pass cannot undo the first.
