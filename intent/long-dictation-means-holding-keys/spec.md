# Specification: hands-free dictation

Status: Approved scope
Authority: [intent](intent.md)

1. Opt-in under Settings → Audio & shortcut. Off, every key press behaves exactly as before.
2. A double tap of the push-to-talk shortcut keeps recording with the keys up. Nothing said after the first press is lost.
3. Another tap stops and inserts. Esc discards without transcribing or pasting.
4. Holding the shortcut still works, with no added time between release and paste.
5. The pill, footer, Home and tray say that the recording is hands-free and how to stop it.
6. A recording stops by itself at `max_hold_s` and keeps everything said.
7. Esc still reaches the focused app, and Esc with a modifier held is left to other shortcuts.

Out of scope: a separate hands-free shortcut, a longer default limit, and stopping on silence.
