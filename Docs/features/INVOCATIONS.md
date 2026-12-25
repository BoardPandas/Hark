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

An invocation replaces a spoken trigger with text the user wrote. For example, saying “access granted” can insert a support checklist with its original line breaks. The worker corrects the transcript with the Spellbook **before** looking for triggers ([shape.rs:19-45](../../crates/hark-pipeline/src/worker/shape.rs#L19-L45), [invocations.rs:45-57](../../crates/hark-config/src/invocations.rs#L45-L57)).

```mermaid
graph TD
    A["STT transcript"] --> B["Spellbook pass 1"]
    B --> C{"Trigger fired?"}
    C -->|"Yes"| D["Insert expansion verbatim"]
    C -->|"No"| E{"Cleanup accepted?"}
    E -->|"Yes"| F["Spellbook pass 2"]
    E -->|"No"| G["Keep corrected transcript"]
    F --> H["Optional period removal"]
    G --> H
    H --> I["Inject at cursor"]
    D --> I
```

A trigger can replace the entire dictation or just a phrase. Either way, Hark skips the separate cleanup call for the entire result. For delivered invocations, word totals count the source transcript so a two-word trigger still counts as two words even if it inserts a paragraph ([expander.rs:237-293](../../crates/hark-spellbook/src/expander.rs#L237-L293), [lib.rs:590-603](../../crates/hark-store/src/lib.rs#L590-L603)).

Sources: [shape.rs:19-45](../../crates/hark-pipeline/src/worker/shape.rs#L19-L45), [invocations.rs:45-57](../../crates/hark-config/src/invocations.rs#L45-L57), [expander.rs:237-293](../../crates/hark-spellbook/src/expander.rs#L237-L293), [lib.rs:590-603](../../crates/hark-store/src/lib.rs#L590-L603)
<!-- END:AUTOGEN hark_08b_invocations_overview -->

---

<!-- BEGIN:AUTOGEN hark_08b_invocations_matching -->
## Trigger Matching and Scope

`Expander` and the Spellbook share a matcher. Equal spellings pass immediately. For a phonetic match, a trigger word must have at least four letters, contain only letters and yield a nonempty Double Metaphone code. The heard word must also contain only letters, share a code and pass the Jaro-Winkler similarity check ([matcher.rs:229-241](../../crates/hark-spellbook/src/matcher.rs#L229-L241), [matcher.rs:280-311](../../crates/hark-spellbook/src/matcher.rs#L280-L311)).

| Consumer | Minimum similarity | Additional rule |
|---|---|---|
| Spellbook | 0.85 ([matcher.rs:15-21](../../crates/hark-spellbook/src/matcher.rs#L15-L21)) | Protects familiar words from phonetic rewrites ([known.rs:48-67](../../crates/hark-spellbook/src/known.rs#L48-L67)) |
| Invocations | 0.90 ([expander.rs:17-26](../../crates/hark-spellbook/src/expander.rs#L17-L26)) | Allows ordinary words in triggers. An accidental match could insert a whole paragraph. |

An alternate phrase requires an **exact** token match. Matching and duplicate detection ignore case and treat straight and curly apostrophes alike. `don’t ask` matches `don't ask`, while `dont ask` is different ([expander.rs:325-334](../../crates/hark-spellbook/src/expander.rs#L325-L334), [expander.rs:646-666](../../crates/hark-spellbook/src/expander.rs#L646-L666)). For example, “come in and” can trigger “commit and” without making other similar phrases match. The alternate inherits the original scope and expansion, and History names the primary trigger ([expander.rs:145-162](../../crates/hark-spellbook/src/expander.rs#L145-L162), [expander.rs:454-490](../../crates/hark-spellbook/src/expander.rs#L454-L490)).

| Scope | When it fires | Result |
|---|---|---|
| `Utterance` (default) | The trigger covers every token | Immediately replaces the entire dictation, ignoring case and surrounding punctuation ([expander.rs:237-251](../../crates/hark-spellbook/src/expander.rs#L237-L251)) |
| `Anywhere` | No whole-dictation rule fired and a token window matches | Splices each non-overlapping match into the original text, preserving surrounding punctuation ([expander.rs:253-293](../../crates/hark-spellbook/src/expander.rs#L253-L293)) |

Dashes separate words even without spaces. With `access granted` as the trigger, `access granted—call me` has extra words, so a whole-dictation rule stays silent. An **Anywhere** rule inserts the expansion and keeps `—call me`. In `access granted/denied`, the slash stays inside the word and neither scope matches. An explicit alternate can still match a complete token such as `read/write` ([tokenize.rs:56-78](../../crates/hark-spellbook/src/tokenize.rs#L56-L78), [expander.rs:398-444](../../crates/hark-spellbook/src/expander.rs#L398-L444)).

Within each scope, longer phrases win. For the same word count, Hark tries exact alternates and exact primary triggers before phonetic matches. Configuration order breaks ties within each group. If `call john` comes first, saying `call jon` still selects the exact `call jon` rule in either scope ([expander.rs:164-173](../../crates/hark-spellbook/src/expander.rs#L164-L173), [expander.rs:200-214](../../crates/hark-spellbook/src/expander.rs#L200-L214), [expander.rs:622-644](../../crates/hark-spellbook/src/expander.rs#L622-L644)).

Sources: [expander.rs:17-40](../../crates/hark-spellbook/src/expander.rs#L17-L40), [expander.rs:145-293](../../crates/hark-spellbook/src/expander.rs#L145-L293), [matcher.rs:229-311](../../crates/hark-spellbook/src/matcher.rs#L229-L311), [tokenize.rs:56-78](../../crates/hark-spellbook/src/tokenize.rs#L56-L78), [expander.rs:398-490](../../crates/hark-spellbook/src/expander.rs#L398-L490), [known.rs:48-67](../../crates/hark-spellbook/src/known.rs#L48-L67)
<!-- END:AUTOGEN hark_08b_invocations_matching -->

---

<!-- BEGIN:AUTOGEN hark_08b_invocations_cleanup -->
## Why a Fired Invocation Skips Cleanup

The worker passes no cleanup plan to `cleaned_text` when a trigger fires or the provider has already cleaned the transcript. This keeps canned text out of the cleanup request, its response guards and the second Spellbook pass. A separate check preserves the final period of a one-word expansion such as `Ph.D.` ([shape.rs:19-38](../../crates/hark-pipeline/src/worker/shape.rs#L19-L38), [shape.rs:56-84](../../crates/hark-pipeline/src/worker/shape.rs#L56-L84)).

```rust
    let plan = worker
        .cleanup
        .as_ref()
        .filter(|_| should_run_cleanup(expanded.fired.is_some(), provider_cleaned));
```

For an **Anywhere** match this also leaves filler words around the expansion untouched by the cleanup voice. The editor warns about this beside the scope control ([editor.rs:200-231](../../crates/hark-app/src/ui/invocations/editor.rs#L200-L231)).

Both ordinary dictation and a History retry use `shape_transcript`. For ordinary dictation the worker updates paste-last when it starts an injection attempt. A successful retry also updates paste-last and returns the result to History without automatically pasting it ([worker.rs:595-608](../../crates/hark-pipeline/src/worker.rs#L595-L608), [worker.rs:653-681](../../crates/hark-pipeline/src/worker.rs#L653-L681), [held.rs:105-131](../../crates/hark-pipeline/src/worker/held.rs#L105-L131)).

The worker tests cover all four combinations of invocation and provider cleanup. A separate test uses a cleaner that would panic if called and checks both the exact expansion and the absence of cleanup timing ([tests.rs:217-233](../../crates/hark-pipeline/src/worker/tests.rs#L217-L233), [tests.rs:417-440](../../crates/hark-pipeline/src/worker/tests.rs#L417-L440)).

Sources: [shape.rs:19-84](../../crates/hark-pipeline/src/worker/shape.rs#L19-L84), [editor.rs:200-231](../../crates/hark-app/src/ui/invocations/editor.rs#L200-L231), [worker.rs:595-681](../../crates/hark-pipeline/src/worker.rs#L595-L681), [held.rs:105-131](../../crates/hark-pipeline/src/worker/held.rs#L105-L131), [tests.rs:417-440](../../crates/hark-pipeline/src/worker/tests.rs#L417-L440)
<!-- END:AUTOGEN hark_08b_invocations_cleanup -->

---

<!-- BEGIN:AUTOGEN hark_08b_invocations_config -->
## Configuration

Each `[[invocations.entries]]` table defines one rule. Older entries default to whole-dictation scope with no alternates. The configuration tests also check that repeated saves preserve line breaks, quotes, tabs and trailing spaces ([invocations.rs:90-98](../../crates/hark-config/src/invocations.rs#L90-L98), [invocations.rs:120-159](../../crates/hark-config/src/invocations.rs#L120-L159)).

| Field | Type | Default | Meaning |
|---|---|---|---|
| `phrase` | string | `""` | The primary trigger and the identity of the entry |
| `aliases` | string array | `[]` | Exact alternate transcriptions |
| `expansion` | string | `""` | Text to insert, including any line breaks |
| `scope` | `"utterance"` or `"anywhere"` | `"utterance"` | Where a trigger may fire |

The sample configuration shows how to add an entry ([default-config.toml:137-161](../../config/default-config.toml#L137-L161)).

```toml
[[invocations.entries]]
phrase = "access granted"
aliases = ["a cess granted"]
scope = "utterance"
expansion = """
You have access to the Support Forge tools: ticketing, remote assist,
and the asset inventory.
"""
```

At startup, `build_expander` calls `Expander::with_aliases`. A trigger needs at least two words, a nonempty expansion and a normalized phrase unclaimed by any earlier valid trigger or alternate. Invalid alternates are skipped individually. These checks leave the settings file usable so the user can repair the entry in the editor. The pipeline logs counts only ([invocations.rs:1-10](../../crates/hark-config/src/invocations.rs#L1-L10), [expander.rs:101-162](../../crates/hark-spellbook/src/expander.rs#L101-L162), [plan.rs:19-57](../../crates/hark-pipeline/src/plan.rs#L19-L57)).

Sources: [invocations.rs:14-63](../../crates/hark-config/src/invocations.rs#L14-L63), [invocations.rs:90-159](../../crates/hark-config/src/invocations.rs#L90-L159), [default-config.toml:137-161](../../config/default-config.toml#L137-L161), [expander.rs:28-31](../../crates/hark-spellbook/src/expander.rs#L28-L31), [expander.rs:101-162](../../crates/hark-spellbook/src/expander.rs#L101-L162), [plan.rs:19-57](../../crates/hark-pipeline/src/plan.rs#L19-L57)
<!-- END:AUTOGEN hark_08b_invocations_config -->

---

<!-- BEGIN:AUTOGEN hark_08b_invocations_ui -->
## The Invocations Page

The list shows each trigger, scope and a single-line preview. The shared preview formatter flattens whitespace and truncates at a character boundary. Both the list and book views compute every row's won't-fire warning once per frame in a single pass with `skip::skip_reasons` ([mod.rs](../../crates/hark-app/src/ui/invocations/mod.rs), [book.rs](../../crates/hark-app/src/ui/invocations/book.rs), [skip.rs](../../crates/hark-app/src/ui/invocations/skip.rs), [format.rs:8-15](../../crates/hark-app/src/ui/format.rs#L8-L15)).

1. Set **When I say** and any alternate phrases. The editor uses the matcher's word count and normalized phrase to catch collisions. “Access-granted” and “access granted!” are the same two-word trigger ([aliases.rs:76-156](../../crates/hark-app/src/ui/invocations/aliases.rs#L76-L156), [expander.rs:318-334](../../crates/hark-spellbook/src/expander.rs#L318-L334)).
2. Choose the scope under **Fire when** and enter the expansion in **Type this**. The six-row editor keeps line breaks ([editor.rs:200-246](../../crates/hark-app/src/ui/invocations/editor.rs#L200-L246)).
3. Use **Try it** to check the draft, even before entering the expansion. If a whole-dictation trigger or alternate matches exactly inside a longer sentence, Hark suggests removing the extra words. Other misses can show a **Closest match** score above 70%. That score ignores scope and phonetic codes and never decides whether the trigger fires ([editor.rs:248-291](../../crates/hark-app/src/ui/invocations/editor.rs#L248-L291), [editor.rs:316-327](../../crates/hark-app/src/ui/invocations/editor.rs#L316-L327), [expander.rs:295-315](../../crates/hark-spellbook/src/expander.rs#L295-L315)).
4. Choose **Save invocation**. An invalid pending alternate blocks saving and shows one error below the field ([aliases.rs:45-74](../../crates/hark-app/src/ui/invocations/aliases.rs#L45-L74), [aliases.rs:173-193](../../crates/hark-app/src/ui/invocations/aliases.rs#L173-L193)). Saving requires valid phrases and a nonempty expansion. It includes a pending alternate and preserves the expansion exactly ([editor.rs:136-161](../../crates/hark-app/src/ui/invocations/editor.rs#L136-L161)).

After a save or deletion, Hark attempts to write the settings, displays any error and updates the Settings draft. The [worker refresh](../../crates/hark-app/src/pipeline.rs#L207-L244) waits for dictation and held audio to resolve before loading the new triggers. Mirroring the edit prevents a later Settings save from restoring deleted triggers ([pages.rs:296-317](../../crates/hark-app/src/ui/pages.rs#L296-L317)).

If a write fails, use **Retry saving** before restarting. An app update waits until you save or cancel a changed draft, including a pending alternate. Typing only in **Try it** leaves restart available ([app.rs:197-217](../../crates/hark-app/src/app.rs#L197-L217), [editor.rs:348-376](../../crates/hark-app/src/ui/invocations/editor.rs#L348-L376)).

If the settings file failed to load or has since become invalid, saving first preserves the original bytes in a new backup. An unreadable file or failed backup prevents replacement ([load_save.rs:159-191](../../crates/hark-config/src/load_save.rs#L159-L191)).

Sources: [mod.rs:122-232](../../crates/hark-app/src/ui/invocations/mod.rs#L122-L232), [format.rs:8-15](../../crates/hark-app/src/ui/format.rs#L8-L15), [editor.rs:94-327](../../crates/hark-app/src/ui/invocations/editor.rs#L94-L327), [aliases.rs:76-156](../../crates/hark-app/src/ui/invocations/aliases.rs#L76-L156), [expander.rs:295-334](../../crates/hark-spellbook/src/expander.rs#L295-L334), [pages.rs:296-317](../../crates/hark-app/src/ui/pages.rs#L296-L317)
<!-- END:AUTOGEN hark_08b_invocations_ui -->

---

<!-- BEGIN:AUTOGEN hark_08b_invocations_edge -->
## Edge Cases

- **Empty or unmatched input** passes through unchanged. An empty rule set skips tokenization ([expander.rs:216-231](../../crates/hark-spellbook/src/expander.rs#L216-L231)).
- **Multiple Anywhere matches** can insert several expansions. `fired` holds the first trigger found in matcher order, while the replacements are applied in text order ([expander.rs:253-293](../../crates/hark-spellbook/src/expander.rs#L253-L293)).
- **Gemini Live Smart** supplies the same tidied string in `text` and `cleaned`, so the matcher sees tidied wording. Use Verbatim when exact trigger wording matters. A recognized Smart refusal fails before matching. A cloud replay requests Verbatim, and a ready Backup model can transcribe the clip locally first ([mode.rs:91-122](../../crates/hark-stt/src/gemini_live/mode.rs#L91-L122), [route.rs:113-131](../../crates/hark-pipeline/src/route.rs#L113-L131), [local.rs:263-281](../../crates/hark-pipeline/src/local.rs#L263-L281)).
- **Logging** must exclude settings, phrases and expansions. The expansion step logs counts and elapsed time ([invocations.rs:38-45](../../crates/hark-config/src/invocations.rs#L38-L45), [shape.rs:172-184](../../crates/hark-pipeline/src/worker/shape.rs#L172-L184)).

### History and Insights

With capture enabled, Hark encrypts the trigger alongside the source and final text. The nullable `invocation` column leaves older rows unmarked. History badges invocation rows and names the trigger. These rows cannot supply Spellbook corrections ([003_entries_invocation.sql:1-6](../../crates/hark-store/migrations/003_entries_invocation.sql#L1-L6), [lib.rs:275-304](../../crates/hark-store/src/lib.rs#L275-L304), [row.rs:176-189](../../crates/hark-app/src/ui/history/row.rs#L176-L189), [row.rs:237-250](../../crates/hark-app/src/ui/history/row.rs#L237-L250), [selection.rs:52-56](../../crates/hark-app/src/ui/history/selection.rs#L52-L56)).

Only delivered dictations update stats. For an invocation, the spoken-word total and optional local word analysis use `raw_text`. Word analysis ignores quotation marks around a word and keeps apostrophes inside contractions ([patterns.rs:42-57](../../crates/hark-store/src/insights/patterns.rs#L42-L57)). **Words in invocation output** counts all of `final_text`, including surrounding speech for an Anywhere match. Numeric Insights retain these counts for up to 366 days independently of transcript capture ([lib.rs:305-323](../../crates/hark-store/src/lib.rs#L305-L323), [lib.rs:590-603](../../crates/hark-store/src/lib.rs#L590-L603), [patterns.rs:32-57](../../crates/hark-store/src/insights/patterns.rs#L32-L57), [persistence.rs:7-37](../../crates/hark-store/src/insights/persistence.rs#L7-L37), [types.rs:7](../../crates/hark-store/src/insights/types.rs#L7)).

Sources: [expander.rs:216-293](../../crates/hark-spellbook/src/expander.rs#L216-L293), [mode.rs:91-122](../../crates/hark-stt/src/gemini_live/mode.rs#L91-L122), [route.rs:113-131](../../crates/hark-pipeline/src/route.rs#L113-L131), [local.rs:263-281](../../crates/hark-pipeline/src/local.rs#L263-L281), [shape.rs:172-184](../../crates/hark-pipeline/src/worker/shape.rs#L172-L184), [lib.rs:275-323](../../crates/hark-store/src/lib.rs#L275-L323), [row.rs:176-189](../../crates/hark-app/src/ui/history/row.rs#L176-L189), [selection.rs:52-56](../../crates/hark-app/src/ui/history/selection.rs#L52-L56), [persistence.rs:7-37](../../crates/hark-store/src/insights/persistence.rs#L7-L37), [patterns.rs:32-57](../../crates/hark-store/src/insights/patterns.rs#L32-L57)
<!-- END:AUTOGEN hark_08b_invocations_edge -->

---

## Book view

The **List | Book** switch beside **New invocation** (saved in egui memory as `hark-invocations-view-v1`, List by default; see [Configuration](../core/CONFIGURATION.md)) shows the invocations as a book; see [Desktop UI](DESKTOP_UI.md#book-view) for page turning, layout and keyboard. Each entry opens with a drop cap in the page's Rose, then its scope as a chip, its alternates ("Also: …"), the expansion written out in full with its line breaks, the existing `skip_reason` warning (warning icon and text in the warning color, on its own line), and **Edit** and **Delete** ([book.rs](../../crates/hark-app/src/ui/invocations/book.rs)).

Editing lays the book flat: **Edit**, or **New invocation**, opens the same `editor::Draft` across the whole spread inside the book frame, and the page-turn row stays in place but disabled until the draft closes. **New invocation** is disabled while a draft is open in the book, so a second click cannot throw away what is being written. The draft's Save, Cancel and Delete go through `apply_outcome`, the same function the list's full-page editor uses, so both views produce the same `entries`; afterwards the book opens on the saved entry, or where a deleted one was ([mod.rs `apply_outcome`](../../crates/hark-app/src/ui/invocations/mod.rs)). Saving stays explicit, never on lost focus, because each commit restarts the pipeline. Switching views keeps an open draft: the list shows it as its full-page editor.

## Regression tests to keep

Each of these was written for, or caught, a real bug ([what counts as a good test](../GLOSSARY.md#testing)). Fix the code before touching the test.

- `a_fired_invocation_never_calls_the_cleaner` ([hark-pipeline/src/worker/tests.rs](../../crates/hark-pipeline/src/worker/tests.rs)): a fired invocation skips cleanup, so its text is pasted exactly as written.
- `a_typographic_apostrophe_does_not_take_the_pipeline_down` ([hark-spellbook/src/lib.rs](../../crates/hark-spellbook/src/lib.rs)): triggers use the same matcher, which once crashed on a curly apostrophe.
