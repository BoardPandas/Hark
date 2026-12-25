# Data at risk during ordinary desktop use

Status: Approved
Approved by: Product owner in chat, 2026-12-25

## Request

“Include all five cleanup batches after revalidation”

## Desired outcome

Keep meetings private and recoverable when storage fails or cleanup stops
halfway. Preserve the user's settings and clipboard contents. Make the code
easier to maintain without losing platform support or useful tests.

## Lessons Learned / Gotchas

Some findings already disappeared between the audit and the repair. A missing
caller in the app alone says little about what a fork or installer uses.
