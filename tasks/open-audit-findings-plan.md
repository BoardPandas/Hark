# Remaining audit findings

See the [scope and acceptance criteria](../intent/open-audit-findings/spec.md).

1. Match each prior finding to current source and trace callers.
2. Repair confirmed behavior by module with regression cases.
3. Check interactions across the UI, platform hooks and worker boundaries.
4. Refresh affected documentation and run the workspace and repository gates.
5. Record outcomes, version the changes, commit and verify the push to main.

## Revalidation and results

Of the 53 open findings, 50 required fixes. Three were already resolved at
`6c0097d`. The Gemini Smart warning wrapped at the default width (57), the
Windows microphone picker identified the communications device (59), and
the footer suppressed the duplicate tooltip on truncated labels (157).

The final checks include upstream changes through `c4bc5be`. Its keyboard
node cache and release handling overlap findings 85 and 190. The combined
listener retains that cache and uses the shortcut tracker for hold state.
Release fixtures use temporary keys and a local upload substitute.

## Lessons Learned / Gotchas

Use isolated fixtures for release commands, input devices, window state and
provider responses. A passing cross-build cannot confirm native behavior.

Refresh every editor that shares a keychain account after a key change.
When a live turn exceeds its configured window, replay uses the one allowed
retry. Expiry alone does not indicate a provider outage.
