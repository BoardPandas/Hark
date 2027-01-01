<!-- PAGE_ID: hark_08_spellbook -->
<details>
<summary>Relevant source files</summary>

The following files were used as evidence for this page:

- [crates/hark-spellbook/src/lib.rs:1-197](../../crates/hark-spellbook/src/lib.rs#L1-L197)
- [crates/hark-spellbook/src/matcher.rs:1-237](../../crates/hark-spellbook/src/matcher.rs#L1-L237)
- [crates/hark-spellbook/src/known.rs](../../crates/hark-spellbook/src/known.rs) and its word list, [data/english_words.txt](../../crates/hark-spellbook/data/english_words.txt)
- [crates/hark-spellbook/src/tokenize.rs:1-131](../../crates/hark-spellbook/src/tokenize.rs#L1-L131)
- [crates/hark-spellbook/src/snap.rs:1-99](../../crates/hark-spellbook/src/snap.rs#L1-L99)
- [crates/hark-spellbook/src/route.rs](../../crates/hark-spellbook/src/route.rs)
- [crates/hark-voice/src/misheard.rs](../../crates/hark-voice/src/misheard.rs)
- [crates/hark-app/src/ui/spellbook/check.rs](../../crates/hark-app/src/ui/spellbook/check.rs) and [suggested.rs](../../crates/hark-app/src/ui/spellbook/suggested.rs)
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
- [crates/hark-app/src/ui/spellbook/mod.rs:1-509](../../crates/hark-app/src/ui/spellbook/mod.rs#L1-L509)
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

A Spellbook entry pairs the desired spelling with optional exact aliases for repeatable mishearings. Cloud vocabulary hints contain only canonical terms. The local `Corrector` receives both terms and aliases, precomputes matches once and applies exact aliases before phonetic correction ([spellbook.rs:53-70](../../crates/hark-config/src/spellbook.rs#L53-L70), [route.rs:84-97](../../crates/hark-pipeline/src/route.rs#L84-L97), [lib.rs:359-363](../../crates/hark-pipeline/src/lib.rs#L359-L363), [lib.rs:49-64](../../crates/hark-spellbook/src/lib.rs#L49-L64)).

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

For dictation, `shape_transcript` receives the cleanup step of the app the text is going into and corrects the transcript before matching invocations. Only an accepted voice rewrite gets a second correction pass. A fired invocation keeps its authored text, including any trailing period. The record sums actual replacements from both passes. A skipped or rejected cleanup contributes zero ([shape.rs:20-47](../../crates/hark-pipeline/src/worker/shape.rs#L20-L47), [shape.rs:79-93](../../crates/hark-pipeline/src/worker/shape.rs#L79-L93), [shape.rs:124-145](../../crates/hark-pipeline/src/worker/shape.rs#L124-L145), [record.rs:74-81](../../crates/hark-pipeline/src/worker/record.rs#L74-L81)).

The worker tests count corrections across both passes. Insights stores the sum for delivered dictations. The count measures local substitutions and does not include edits made by the provider ([tests.rs:250-262](../../crates/hark-pipeline/src/worker/tests.rs#L250-L262), [lib.rs:316-334](../../crates/hark-store/src/lib.rs#L316-L334), [persistence.rs:7-29](../../crates/hark-store/src/insights/persistence.rs#L7-L29)).

Meeting transcription uses the same corrector on live lines and on Deepgram or Gemini final-pass segments. These paths leave invocation triggers as speech ([live.rs:315-323](../../crates/hark-pipeline/src/meeting/live.rs#L315-L323), [rerun.rs:234-245](../../crates/hark-pipeline/src/meeting/rerun.rs#L234-L245), [gemini_final.rs:113-124](../../crates/hark-pipeline/src/meeting/gemini_final.rs#L113-L124)).

Sources: [spellbook.rs:53-70](../../crates/hark-config/src/spellbook.rs#L53-L70), [lib.rs:49-111](../../crates/hark-spellbook/src/lib.rs#L49-L111), [shape.rs:20-145](../../crates/hark-pipeline/src/worker/shape.rs#L20-L145), [record.rs:74-81](../../crates/hark-pipeline/src/worker/record.rs#L74-L81), [tests.rs:250-262](../../crates/hark-pipeline/src/worker/tests.rs#L250-L262), [persistence.rs:7-29](../../crates/hark-store/src/insights/persistence.rs#L7-L29), [live.rs:315-323](../../crates/hark-pipeline/src/meeting/live.rs#L315-L323), [rerun.rs:234-245](../../crates/hark-pipeline/src/meeting/rerun.rs#L234-L245), [gemini_final.rs:113-124](../../crates/hark-pipeline/src/meeting/gemini_final.rs#L113-L124)
<!-- END:AUTOGEN hark_08_spellbook_overview -->

---

<!-- BEGIN:AUTOGEN hark_08_spellbook_matcher -->
## Phonetic Matcher

`Corrector` performs two ordered passes over one tokenization. The alias pass is exact and runs first; an alias is an explicit user instruction, so its claimed tokens cannot later be taken by a competing phonetic term. Aliases and canonical terms are both sorted longest-first to make multi-word matches win overlaps ([matcher.rs:156-226](../../crates/hark-spellbook/src/matcher.rs#L156-L226), [lib.rs:91-111](../../crates/hark-spellbook/src/lib.rs#L91-L111)).

When Hark builds the Spellbook, it chooses a matching rule for each word ([matcher.rs:229-241](../../crates/hark-spellbook/src/matcher.rs#L229-L241)).

| Path | Eligibility | Rule |
|---|---|---|
| Exact-only | Fewer than four characters, contains a digit/non-letter, or cannot be usefully encoded | Lowercased token text must be equal |
| Phonetic | At least four Unicode alphabetic characters with a non-empty code | The heard word must contain only letters and share a Double Metaphone code. Fuzzy matches require a Jaro-Winkler score of at least 0.85 ([matcher.rs:14-21](../../crates/hark-spellbook/src/matcher.rs#L14-L21), [matcher.rs:280-311](../../crates/hark-spellbook/src/matcher.rs#L280-L311)) |

A match by sound is then refused if it would change a word that was heard correctly ([known.rs:16-73](../../crates/hark-spellbook/src/known.rs#L16-L73)). Sounding alike says nothing when the heard word is real: "support" shares both its four-letter code and most of its spelling with "Supportforge". Refused:

- a common English word, from a bundled 63,000-word list (SCOWL size 50), including its possessive;
- a word that belongs to any of the user's own terms, so one term never turns into another and the second pass after cleanup changes nothing further;
- a heard word of fewer than four letters, so an acronym such as "SLA" never becomes a longer term;
- a token that is not purely letters: email addresses, URLs, paths and numbers.

On the last word of a canonical match, Hark can correct the stem and preserve the exact possessive suffix. For example, `vosburg's` becomes `Vossburg's` and `vosburg’S` becomes `Vossburg’S`. Common contractions such as `it's` and `who’s` stay intact. Interior possessives and exact aliases require the full token ([tokenize.rs:24-54](../../crates/hark-spellbook/src/tokenize.rs#L24-L54), [matcher.rs:255-278](../../crates/hark-spellbook/src/matcher.rs#L255-L278), [lib.rs:396-426](../../crates/hark-spellbook/src/lib.rs#L396-L426)).

An explicit alias can override the vocabulary check. Its normalized words already match exactly, so `KnownWords::forbids` allows the replacement. Invocation triggers use the matcher directly without this vocabulary check ([lib.rs:150-162](../../crates/hark-spellbook/src/lib.rs#L150-L162), [expander.rs:66-74](../../crates/hark-spellbook/src/expander.rs#L66-L74)).

Identical word cores need no phonetic confirmation. Empty phonetic codes never match ([matcher.rs:280-311](../../crates/hark-spellbook/src/matcher.rs#L280-L311), [matcher.rs:327-337](../../crates/hark-spellbook/src/matcher.rs#L327-L337)). Invocations reuse this matcher at the stricter 0.90 threshold because a false positive can paste a whole canned response rather than rewrite one term ([expander.rs:17-31](../../crates/hark-spellbook/src/expander.rs#L17-L31)).

Hark sends only ASCII to `rphonetic`. If it cannot map a character, the entire token requires an exact match. After a shared phonetic code, the Spellbook can restore supported Latin accents when every base letter matches the ASCII transcription, even below 0.85. For example, `dvorak` can become `Dvořák`. The familiar-word and configured-term protections still apply. Exact aliases and invocation triggers get no accent exception ([matcher.rs:30-101](../../crates/hark-spellbook/src/matcher.rs#L30-L101), [matcher.rs:294-310](../../crates/hark-spellbook/src/matcher.rs#L294-L310), [lib.rs:592-606](../../crates/hark-spellbook/src/lib.rs#L592-L606)).

Sources: [crates/hark-spellbook/src/lib.rs:37-173](../../crates/hark-spellbook/src/lib.rs#L37-L173), [crates/hark-spellbook/src/matcher.rs:30-101](../../crates/hark-spellbook/src/matcher.rs#L30-L101), [crates/hark-spellbook/src/matcher.rs:130-311](../../crates/hark-spellbook/src/matcher.rs#L130-L311), [crates/hark-spellbook/src/expander.rs:17-31](../../crates/hark-spellbook/src/expander.rs#L17-L31)
<!-- END:AUTOGEN hark_08_spellbook_matcher -->

---

<!-- BEGIN:AUTOGEN hark_08_spellbook_tokenize -->
## Tokenization

Each token keeps its original byte range and a lowercase comparison copy. The copy treats straight and curly apostrophes alike. A term or exact alias spelled `O'Reilly` can therefore match `O’Reilly`. Hark uses the original byte offsets for replacement, preserving surrounding punctuation and any possessive suffix ([tokenize.rs:66-99](../../crates/hark-spellbook/src/tokenize.rs#L66-L99), [lib.rs:325-341](../../crates/hark-spellbook/src/lib.rs#L325-L341)).

Whitespace, ASCII hyphens, Unicode dashes U+2010–U+2015 and the minus sign U+2212 separate words even without spaces. Interior apostrophes and slashes stay inside the token ([tokenize.rs:56-58](../../crates/hark-spellbook/src/tokenize.rs#L56-L58), [lib.rs:513-522](../../crates/hark-spellbook/src/lib.rs#L513-L522)).

| Input | Comparable tokens | Consequence |
|---|---|---|
| `modero, then` | `modero`, `then` | The comma survives replacement |
| `run hark-stt now` | `run`, `hark`, `stt`, `now` | One term shape matches spaced or hyphenated speech |
| `don’t stop` | `don't`, `stop` | Only the comparison copy changes |
| `müller café.` | `müller`, `café` | Unicode spans and lowercasing remain valid |
| `... -- !?` | none | Punctuation-only input is a no-op |

These cases are covered directly by tokenizer tests ([tokenize.rs:110-170](../../crates/hark-spellbook/src/tokenize.rs#L110-L170)). History selection uses the same tokenizer through `snap_to_tokens` and `snapped_text`, converting egui character ranges to token-aligned text so a clipped drag cannot create a correction the matcher will never see ([snap.rs:1-17](../../crates/hark-spellbook/src/snap.rs#L1-L17), [snap.rs:51-99](../../crates/hark-spellbook/src/snap.rs#L51-L99)).

Symbols distinguish canonical terms, even inside phrases. `c# sdk` becomes `C# SDK` when both `C# SDK` and `C++ SDK` are configured. A `.NET` entry leaves bare `net` alone. An exact alias such as `see sharp` can supply a missing symbol. Hark reuses punctuation already beside the match so a second pass leaves `C#` intact ([matcher.rs:130-153](../../crates/hark-spellbook/src/matcher.rs#L130-L153), [lib.rs:160-201](../../crates/hark-spellbook/src/lib.rs#L160-L201), [lib.rs:487-545](../../crates/hark-spellbook/src/lib.rs#L487-L545)).

Sources: [tokenize.rs:1-170](../../crates/hark-spellbook/src/tokenize.rs#L1-L170), [snap.rs:51-99](../../crates/hark-spellbook/src/snap.rs#L51-L99), [matcher.rs:130-153](../../crates/hark-spellbook/src/matcher.rs#L130-L153), [lib.rs:160-201](../../crates/hark-spellbook/src/lib.rs#L160-L201), [lib.rs:487-545](../../crates/hark-spellbook/src/lib.rs#L487-L545)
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
| OpenAI live | `audio.input.transcription.keywords` in `session.update` | Removes angle brackets, turns control characters into spaces, collapses whitespace and retains the first copy of each nonempty term. Omits an empty list ([wire.rs:52-105](../../crates/hark-stt/src/openai_live/wire.rs#L52-L105)) |

An OpenAI live fallback keeps the same terms but uses the batch model's multipart fields. Gemini replays over its Live socket with Verbatim mode ([route.rs:26-61](../../crates/hark-pipeline/src/route.rs#L26-L61), [route.rs:120-131](../../crates/hark-pipeline/src/route.rs#L120-L131)).

Meeting final passes use canonical terms too. Deepgram sends repeated `keyterm` values and Gemini includes spelling hints with each window ([rerun.rs:216-225](../../crates/hark-pipeline/src/meeting/rerun.rs#L216-L225), [meeting.rs:131-153](../../crates/hark-stt/src/meeting.rs#L131-L153), [gemini_final.rs:77-85](../../crates/hark-pipeline/src/meeting/gemini_final.rs#L77-L85), [meeting_gemini.rs:285-291](../../crates/hark-stt/src/meeting_gemini.rs#L285-L291)).

[Voice cleanup](VOICE_CLEANUP.md) gets the same canonical terms through the shared `cleanup_config` builder. For each request it protects only terms present as whole words in the outgoing text ([plan.rs:77-96](../../crates/hark-pipeline/src/plan.rs#L77-L96), [openai_compatible.rs:284-297](../../crates/hark-voice/src/openai_compatible.rs#L284-L297), [voices.rs:110-142](../../crates/hark-voice/src/voices.rs#L110-L142)).

Sources: [route.rs:26-97](../../crates/hark-pipeline/src/route.rs#L26-L97), [openai_compatible.rs:62-90](../../crates/hark-stt/src/openai_compatible.rs#L62-L90), [openai_transcribe.rs:63-85](../../crates/hark-stt/src/openai_transcribe.rs#L63-L85), [deepgram.rs:39-57](../../crates/hark-stt/src/deepgram.rs#L39-L57), [wire.rs:12-36](../../crates/hark-stt/src/gemini_live/wire.rs#L12-L36), [wire.rs:52-105](../../crates/hark-stt/src/openai_live/wire.rs#L52-L105), [meeting.rs:131-153](../../crates/hark-stt/src/meeting.rs#L131-L153), [meeting_gemini.rs:285-291](../../crates/hark-stt/src/meeting_gemini.rs#L285-L291), [plan.rs:77-96](../../crates/hark-pipeline/src/plan.rs#L77-L96)
<!-- END:AUTOGEN hark_08_spellbook_biasing -->

---

<!-- BEGIN:AUTOGEN hark_08_spellbook_api -->
## Public API

The crate root exposes the transcript corrector, invocation matcher, and token-aligned selection helpers. Configuration remains in `hark-config`; the spellbook crate accepts plain owned strings and stays independent of the settings schema ([lib.rs:20-35](../../crates/hark-spellbook/src/lib.rs#L20-L35), [lib.rs:49-74](../../crates/hark-spellbook/src/lib.rs#L49-L74)).

| Item | Contract |
|---|---|
| `Corrector::new(&[(String, Vec<String>)])` | Precomputes canonical phonetic entries and exact aliases once ([lib.rs:49-64](../../crates/hark-spellbook/src/lib.rs#L49-L64)) |
| `Corrector::from_terms(&[String])` | Compatibility/convenience constructor with no aliases ([lib.rs:66-71](../../crates/hark-spellbook/src/lib.rs#L66-L71)) |
| `Corrector::correct(&str)` | Returns `(corrected_text, replacement_count)` and never errors; a no-match result means only “left as transcribed” ([lib.rs:73-127](../../crates/hark-spellbook/src/lib.rs#L73-L127)) |
| `snap_to_tokens` / `snapped_text` | Expand UI character selections to the actual tokenizer's word boundaries ([snap.rs:51-82](../../crates/hark-spellbook/src/snap.rs#L51-L82)) |
| `route` / `Route` | Whether a misheard pair is already corrected, needs only the term, or needs an alias too. Asks the real `Corrector` ([route.rs](../../crates/hark-spellbook/src/route.rs)) |
| `occurrences` / `is_ordinary_english` | How often a phrase occurs as whole words, and whether it is made only of everyday words ([route.rs](../../crates/hark-spellbook/src/route.rs)) |
| `Expander`, `Expansion`, `Scope` | Invocation matching/result types documented on [Invocations](INVOCATIONS.md) ([expander.rs:33-71](../../crates/hark-spellbook/src/expander.rs#L33-L71)) |
| `phrase_word_count` / `normalized_phrase` | Share trigger validation and identity rules with the matcher ([expander.rs:318-334](../../crates/hark-spellbook/src/expander.rs#L318-L334)) |

`correct` tokenizes and encodes the transcript once, tracks consumed windows across the exact and phonetic passes, and applies sorted byte-range splices at the end. An already-canonical match consumes its window to prevent overlap but produces no splice and does not increment the replacement count ([lib.rs:78-173](../../crates/hark-spellbook/src/lib.rs#L78-L173)).

Sources: [crates/hark-spellbook/src/lib.rs:20-173](../../crates/hark-spellbook/src/lib.rs#L20-L173), [crates/hark-spellbook/src/snap.rs:51-82](../../crates/hark-spellbook/src/snap.rs#L51-L82), [crates/hark-spellbook/src/expander.rs:33-71](../../crates/hark-spellbook/src/expander.rs#L33-L71), [crates/hark-spellbook/src/expander.rs:318-334](../../crates/hark-spellbook/src/expander.rs#L318-L334)
<!-- END:AUTOGEN hark_08_spellbook_api -->

---

<!-- BEGIN:AUTOGEN hark_08_spellbook_edge -->
## Edge Cases

| Case | Current behavior |
|---|---|
| Empty entries, empty text, or punctuation-only text | Identity result with zero replacements ([lib.rs:78-85](../../crates/hark-spellbook/src/lib.rs#L78-L85), [tokenize.rs:165-170](../../crates/hark-spellbook/src/tokenize.rs#L165-L170)) |
| Empty or whitespace-only canonical term | Hark skips its aliases so they cannot erase words or block a valid alias. A symbol such as `++` remains a valid replacement ([matcher.rs:202-225](../../crates/hark-spellbook/src/matcher.rs#L202-L225), [lib.rs:314-323](../../crates/hark-spellbook/src/lib.rs#L314-L323)) |
| Exact alias competes with a phonetic term | Alias wins because explicit user intent runs first and shares the consumed-token set ([lib.rs:96-111](../../crates/hark-spellbook/src/lib.rs#L96-L111)) |
| Multi-word overlaps | Longer token count wins; canonical terms then use character length as the tiebreaker ([matcher.rs:156-186](../../crates/hark-spellbook/src/matcher.rs#L156-L186)) |
| Short words, digits, non-Latin text | Exact-only matching; phonetic inference is never forced where Double Metaphone is unreliable ([matcher.rs:30-101](../../crates/hark-spellbook/src/matcher.rs#L30-L101), [matcher.rs:229-241](../../crates/hark-spellbook/src/matcher.rs#L229-L241)) |
| Legacy `terms` / `bias_terms` config | Schema 2 migrates values into `[[spellbook.entries]]`, preserves existing entries, and stamps the current version ([hark-config spellbook.rs:72-81](../../crates/hark-config/src/spellbook.rs#L72-L81), [load_save.rs:40-54](../../crates/hark-config/src/load_save.rs#L40-L54)) |
| Heard word is real English ("support", "could", "cloud") | Left alone, however close it sounds to a term. Add it as an alias to correct it anyway ([known.rs:16-73](../../crates/hark-spellbook/src/known.rs#L16-L73)) |
| Common-word alias | Allowed, but the editor warns because an exact alias made entirely of common words can fire frequently; the warning does not block the user's choice ([mod.rs:488-511](../../crates/hark-app/src/ui/spellbook/mod.rs#L488-L511), [edit.rs:105-128](../../crates/hark-app/src/ui/spellbook/edit.rs#L105-L128)) |

List and Book finish a pending rename before editing another row or leaving the page. Each edit starts with a fresh text undo history ([mod.rs:177-200](../../crates/hark-app/src/ui/spellbook/mod.rs#L177-L200), [state.rs:28-53](../../crates/hark-app/src/ui/spellbook/state.rs#L28-L53), [pages.rs:122-129](../../crates/hark-app/src/ui/pages.rs#L122-L129)).

Each change triggers an immediate settings save. If the settings file failed to load or is now invalid, Hark backs up its original bytes before replacement. A read or backup error stops the write. The UI reports the error and updates the Settings draft. The [vocabulary refresh](../../crates/hark-app/src/pipeline.rs#L225-L262) uses valid in-memory settings and waits for active dictation and any held audio to resolve. Navigating away saves the edit without cancelling a pending retry ([load_save.rs:159-191](../../crates/hark-config/src/load_save.rs#L159-L191), [pages.rs:261-301](../../crates/hark-app/src/ui/pages.rs#L261-L301)).

If a write fails, use **Retry saving** to save the current terms, even after removing the last entry. An app update waits for unsaved Spellbook edits, including a draft alias in a collapsed row. A History suggestion alone leaves restart available ([app.rs:189-217](../../crates/hark-app/src/app.rs#L189-L217), [tests.rs:13-36](../../crates/hark-app/src/ui/spellbook/tests.rs#L13-L36)).

### Adding a term from History

To correct a repeated mishearing, start from the History row where it occurred.

1. **Select the misheard words.** Drag in the final text preview, or open the row and click a word in the raw transcript. Hark snaps the selection to whole words ([selection.rs:12-48](../../crates/hark-app/src/ui/history/selection.rs#L12-L48), [selectable.rs:59-68](../../crates/hark-app/src/ui/selectable.rs#L59-L68), [row.rs:83-100](../../crates/hark-app/src/ui/history/row.rs#L83-L100), [row.rs:201-218](../../crates/hark-app/src/ui/history/row.rs#L201-L218)).
2. **Press the book button on that row.** Type the correct spelling. Keep **Advanced** checked to save the selected text as an alias. Unchecking it excludes the alias, even when the term already exists ([mod.rs:95-106](../../crates/hark-app/src/ui/spellbook/mod.rs#L95-L106), [state.rs:55-94](../../crates/hark-app/src/ui/spellbook/state.rs#L55-L94), [tests.rs:131-152](../../crates/hark-app/src/ui/spellbook/tests.rs#L131-L152)).
3. **Add or cancel.** Enter on a blank term keeps the selection and refocuses the field. A successful add or merge returns you to History. When you next open Book, the entry appears on the selected spread with a **New** chip ([tests.rs:346-368](../../crates/hark-app/src/ui/spellbook/tests.rs#L346-L368)). **Cancel** or Esc returns without adding anything. A failed save keeps the error visible in Spellbook ([tests.rs:250-276](../../crates/hark-app/src/ui/spellbook/tests.rs#L250-L276), [state.rs:90-99](../../crates/hark-app/src/ui/spellbook/state.rs#L90-L99), [mod.rs:206-260](../../crates/hark-app/src/ui/spellbook/mod.rs#L206-L260), [pages.rs:269-301](../../crates/hark-app/src/ui/pages.rs#L269-L301)).
4. **Undo if it was wrong.** Back on History, an "Added …" line offers **Undo** and **Dismiss**. The same line, without Dismiss, sits on the Spellbook page ([mod.rs:463-486](../../crates/hark-app/src/ui/spellbook/mod.rs#L463-L486), [history/mod.rs:198-209](../../crates/hark-app/src/ui/history/mod.rs#L198-L209)).

### Selection and Undo

- **Invocation rows offer no selection.** They hold canned text the user typed, not words anyone spoke, so there is no mishearing in them to correct ([selection.rs:52-56](../../crates/hark-app/src/ui/history/selection.rs#L52-L56)).
- **A selection that is no longer on screen is dropped.** Collapsing a row hides its raw transcript. Removing the entry or filtering it out also clears the selection, so the book button is never live for text the user cannot see ([history/mod.rs:376-386](../../crates/hark-app/src/ui/history/mod.rs#L376-L386), [selection.rs:79-87](../../crates/hark-app/src/ui/history/selection.rs#L79-L87)).
- **Undo follows a renamed term.** If the add merged an alias into an existing entry, Undo removes only that alias. Manually deleting the term or merged alias clears the offer. Deleting or undoing a row also discards its editor and keeps other drafts with their own entries ([state.rs:101-160](../../crates/hark-app/src/ui/spellbook/state.rs#L101-L160), [tests.rs:318-344](../../crates/hark-app/src/ui/spellbook/tests.rs#L318-L344)).

Highlights follow soft wraps and explicit line breaks ([selectable.rs:345-371](../../crates/hark-app/src/ui/selectable.rs#L345-L371)). Ctrl+C copies the highlighted span unless a text field has keyboard focus ([selectable.rs:130-142](../../crates/hark-app/src/ui/selectable.rs#L130-L142)).

Sources: [crates/hark-spellbook/src/lib.rs:78-173](../../crates/hark-spellbook/src/lib.rs#L78-L173), [crates/hark-spellbook/src/matcher.rs:30-101](../../crates/hark-spellbook/src/matcher.rs#L30-L101), [crates/hark-config/src/spellbook.rs:72-81](../../crates/hark-config/src/spellbook.rs#L72-L81), [crates/hark-config/src/load_save.rs:40-54](../../crates/hark-config/src/load_save.rs#L40-L54), [crates/hark-app/src/ui/spellbook/mod.rs:95-308](../../crates/hark-app/src/ui/spellbook/mod.rs#L95-L308), [state.rs:28-160](../../crates/hark-app/src/ui/spellbook/state.rs#L28-L160), [crates/hark-app/src/ui/spellbook/edit.rs:64-128](../../crates/hark-app/src/ui/spellbook/edit.rs#L64-L128), [crates/hark-app/src/ui/history/selection.rs:1-85](../../crates/hark-app/src/ui/history/selection.rs#L1-L85), [crates/hark-app/src/ui/selectable.rs:59-172](../../crates/hark-app/src/ui/selectable.rs#L59-L172)
<!-- END:AUTOGEN hark_08_spellbook_edge -->

---

## Suggested terms

Hark can look through your dictation history for names and terms it keeps getting wrong. It is off until you turn on **Settings → Privacy → Suggest Spellbook terms from my dictation history**, because it is the only feature that sends saved dictations off this device.

**What is sent.** Up to 200 dictations that no check has read yet, newest first and about 24,000 characters at most, plus up to 200 of your Spellbook terms so a known name keeps your spelling. They go as text to your cleanup provider, even when every voice is Verbatim. Audio, meetings, app names and the text your invocations insert are never included ([misheard.rs](../../crates/hark-voice/src/misheard.rs), [storage/suggestions.rs](../../crates/hark-app/src/storage/suggestions.rs), [suggestions.rs](../../crates/hark-store/src/suggestions.rs)).

**When.** On its own, once there are 20 new dictations and a day has passed since the last check, and never while you are dictating. **Check now** on the Spellbook page skips both limits. After a failed check Hark waits a day before it tries again by itself. The request runs on its own thread, so it cannot delay a paste ([check.rs](../../crates/hark-app/src/ui/spellbook/check.rs)).

**What you see.** The **Suggested** section at the top of the Spellbook page lists up to five pairs, such as `Al Drazi` should be **Eldrazi**, with how often you said it. The rest move up as you answer.

- **Add** puts the term in your Spellbook through the same path as a term you type, so Undo and save errors work the same way. Undo brings the suggestion back.
- **Dismiss** hides the pair for good. Only clearing your history makes Hark forget the answer.
- **An everyday-word warning** appears when adding the pair would change ordinary words every time you say them.

**What Hark checks first.** The provider's answer is not trusted. A pair is kept only if the misheard words really occur in the dictations that were sent, the term is at most five words and 60 characters on one line, and your Spellbook does not already fix it. `route` decides whether the term alone is enough or needs the misheard words as an alias, by running the real corrector ([check.rs](../../crates/hark-app/src/ui/spellbook/check.rs), [route.rs](../../crates/hark-spellbook/src/route.rs)).

Suggestions are stored encrypted. Clearing history deletes them, and unanswered ones expire with the age limit ([Data Storage](../core/DATA_STORAGE.md#retention-and-pruning)). If the setting is off, history capture is off, or there is no text provider, the section says so and links to the setting that fixes it ([suggested.rs](../../crates/hark-app/src/ui/spellbook/suggested.rs)).

---

## Book view

The page's **List | Book** switch (saved in egui memory as `hark-spellbook-view-v1`, List by default; see [Configuration](../core/CONFIGURATION.md)) shows the same entries as a book; see [Desktop UI](DESKTOP_UI.md#book-view) for page turning, layout and keyboard. Each term opens with a drop cap in the Spellbook's Violet, then "Also heard as" with its aliases in monospace, then **Edit** and **Delete** ([book.rs](../../crates/hark-app/src/ui/spellbook/book.rs)).

Editing happens where the entry sits. **Edit** opens the term field and the alias editor; **Done** commits a pending term edit the way leaving the field would and closes the entry. Both views call the same `edit_term` and `alias_editor`, so the term still commits on Enter or lost focus, Esc cancels, and at most one entry is open. An open entry pins the book's position, so the spread cannot turn out from under the cursor. Deletes are applied after the book is drawn, as in the list. The pinned add row and the Undo row sit above both views; after an add the book opens to the spread holding the added (or merged) entry and marks it with a **New** chip. An add that came from History returns there first (see [Adding a term from History](#adding-a-term-from-history)), and the book is on that spread the next time the Spellbook is opened ([mod.rs `submit_add`, `edit_term`](../../crates/hark-app/src/ui/spellbook/mod.rs)). Every change returns the page's existing `changed` flag, so saving, the pipeline restart and the Settings-draft mirror are unchanged.

## Regression tests to keep

Each of these was written for, or caught, a real bug ([what counts as a good test](../GLOSSARY.md#testing)). Fix the code before touching the test.

- `a_real_english_word_is_never_rewritten_into_a_term_it_resembles` ([hark-spellbook/src/lib.rs](../../crates/hark-spellbook/src/lib.rs)): ordinary words are left alone.
- `a_typographic_apostrophe_does_not_take_the_pipeline_down` ([hark-spellbook/src/lib.rs](../../crates/hark-spellbook/src/lib.rs)): a curly apostrophe once stopped dictation.
- `correcting_twice_changes_nothing_more` ([hark-spellbook/src/lib.rs](../../crates/hark-spellbook/src/lib.rs)): the second pass cannot undo the first.
