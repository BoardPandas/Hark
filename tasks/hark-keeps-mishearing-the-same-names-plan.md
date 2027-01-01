# Suggested Spellbook terms

See the [scope and acceptance criteria](../intent/hark-keeps-mishearing-the-same-names/spec.md). Finishes slice 3 of the [July plan](2026-07-28-plan-spellbook-suggestions.md).

1. `hark-store`: migration 010, the suggestions API, and the new columns in migration, repair and key rotation.
2. `hark-spellbook::route`: decide between term, alias and nothing by running the real corrector.
3. `hark-voice::misheard`: the provider request, sharing `json_list` with speaker name guessing.
4. `hark-pipeline::text_provider`: one place that resolves the provider for calls that are not a voice.
5. `hark-app`: the daily check, the Suggested section and the opt-in.

## Lessons Learned / Gotchas

- The July schema had a unique index on `(heard, term)`. Those columns are now encrypted with a random nonce, so no index can find a duplicate. Duplicates are found by decrypting and comparing.
- The July schema stored whether a pair needs an alias. That changes whenever the Spellbook does, so it is worked out on display instead.
- Keep dismissed rows. Deleting them brings the same suggestion back a day later.
- Hold an accepted answer until the Spellbook file is saved. Storing it first loses the suggestion when the save fails.
- A new encrypted table needs five edits in `crypto.rs`: migrate, repair, rotate, the plaintext check and its test. `PLANTS` fails if the repair is missed.
- The schema change is one way: older versions refuse the database.
- Not checked against a live provider: how good the suggestions are.
