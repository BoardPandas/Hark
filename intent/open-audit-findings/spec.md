# Scope and acceptance criteria

The scope is the 53 entries marked open at `c474b9b` in the refreshed audit,
rechecked on `6c0097d` before making changes.

1. Verify release authorization, CI runner selection and distribution
   artifacts using local fixtures. Never trigger a deployment for a test.
2. Preserve the configured capture window, stop safely on device changes,
   and keep native desktop state, feedback and shortcuts consistent.
3. Make model management recoverable, check provider compatibility and
   distinguish unavailable services from empty transcription results.
4. Correct text matching, speaker fallback and encrypted search without
   exposing private data or altering invocation expansions.
5. Record a disposition for every finding with evidence. Cover logic with
   regressions, check integration and document native validation limits.
