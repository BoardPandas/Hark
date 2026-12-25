# Data protection and maintenance plan

See the [acceptance criteria](../intent/audit-findings-can-put-local-data-at-risk/spec.md).

1. Compare the original `ff3f72f` audit with `c474b9b`. Match exact spans,
   inspect changed code, and keep a decision per proposal.
2. Exercise unavailable storage, interrupted archive cleanup, unreadable
   settings and an isolated image clipboard. Repair each at the boundary
   responsible for preserving the data.
3. Review stale comments, unused code, weak tests, duplicate logic, and
   wrappers or guards by module. Check shared consumers and platform paths.
4. Check the integrated diff for changed behavior. Update documentation and
   run Rust, JavaScript and repository checks before pushing main.

## Revalidation results

Of 579 proposals, 330 were in unchanged files, 194 could be located in
changed files with their original text intact, and 55 required review of
changed text. Count each proposal once, including those resolved differently
after review.

| Cleanup group | Applied |
| --- | ---: |
| Redundant or stale comments | 173 |
| Unused code and obsolete options | 25 |
| Duplicate logic | 99 |
| Weak or redundant tests | 89 |
| Wrappers, guards and tooling | 121 |

The 507 changes above exclude 34 earlier resolutions and 38 proposals
retained after review. Examples worth keeping include public model metadata,
bare PipeWire sink names and the check that prevents duplicate model loads.

The Linux workspace passed 1,536 tests. One test requires the optional
Parakeet model. All 68 JavaScript tests passed. Strict Clippy passed on Linux
and for selected Windows and macOS targets. Clipboard checks covered 13
isolated X11 scenarios and 10 simulated Wayland scenarios.

## Lessons Learned / Gotchas

Meeting recovery can start before a user begins a recording. Check readiness
before starting the coordinator, including on a settings save. When one audio
source remains after a crash, its length alone cannot establish the original
duration of a stereo recording.
