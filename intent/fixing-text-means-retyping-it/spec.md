# Specification: edit selected text by voice

Status: Approved scope
Authority: [intent](intent.md)

1. Off until the user sets a shortcut. Settings names the provider the text goes to before there is one to press.
2. Hold the shortcut, say the change, let go. The new text replaces the selection.
3. Nothing selected: say so, and send no text.
4. Any failure leaves the selection as it was and says why.
5. The user's clipboard is the same afterwards.
6. Orders inside the selected text are never followed.
7. The result is never pasted into an app the user switched to. Paste last inserts it instead.
8. Neither the selection nor the result is saved or logged.
9. Ordinary dictation is no slower.

Out of scope: keeping formatting, hands-free edits, saved instructions, a preview before replacing, and asking questions about the selected text.
