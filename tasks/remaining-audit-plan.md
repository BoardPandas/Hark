# Complete the audit backlog

[Scope and acceptance criteria](../intent/remaining-audit/spec.md)

1. Reconcile the 191 entries with current main, starting with 23 reports
   involving potential data loss or exposure.
2. Trace each path through its callers, configuration, entry points and tests.
   Apply confirmed repairs and keep evidence for prior or disputed cases.
3. Review integration across native input, capture, settings, storage,
   provider adapters, UI and build tooling. Test with isolated data.
4. Update mapped documentation and the changelog. Run the repository gates
   and verify the result on main.

## Results for 0.74.68

Each of the 191 remaining reports had a second reviewer. Of the 23 reports
about data loss or exposure, 21 needed changes and two had prior fixes.
The other changes cover 75 user-visible reports and 74 smaller defects.
Twenty reports in total had prior fixes. One describes intentional behavior.
A second manual launch opens History while an ordinary startup opens Home.

These are report counts. Several reports describe the same repair, including
the apostrophe handling shared by Spellbook and invocation matching.
The review raised 25 follow-ups covering storage, input and tooling.
Regression checks exercise failures at the point where changes take effect,
including SQLite commit, audio drain and mouse release after search.

## Lessons Learned / Gotchas

Several earlier fixes touch these paths. Compare the current behavior with
each claimed failure before changing code. A changed file alone tells us
nothing about whether the original problem persists.
