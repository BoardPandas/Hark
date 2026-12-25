# Repair scope

The owner authorized the four priority repairs, an audit refresh and all five
cleanup groups on 2026-12-25. The starting revision is `c474b9b`.

## Acceptance criteria

1. Desktop meeting capture and recovery require an open database worker and
   the recording key. Re-enabling meetings cannot bypass that requirement.
   Dictation stays independent of meeting storage.
2. A complete stereo archive survives a restart between source file removals.
   Preserve the remaining source when recovery cannot establish a safe result.
3. Saving after a settings load failure preserves the original bytes. A failed
   preservation attempt must leave the original file in place.
4. Default Linux injection leaves image-only clipboards intact. Check the
   actual clipboard path in isolation.
5. Recheck the 579 selected proposals against current callers and tests.
   Retain compatibility, native behavior, independent coverage and diagnostics.
   Track changed, already resolved and retained findings separately.

## Boundaries

The tray shutdown fix is already present. Other bug reports remain a separate
backlog. No release tag or installer publication is part of this change.
