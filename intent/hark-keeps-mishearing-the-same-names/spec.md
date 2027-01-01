# Specification: suggested Spellbook terms

Status: Approved scope
Authority: [intent](intent.md)

1. Off by default. Settings → Privacy says what is sent, how often and to which provider before it is turned on.
2. On, Hark checks by itself at most once a day, after 20 new dictations. **Check now** checks at once.
3. Only saved dictations are sent. Never audio, meetings, app names or text an invocation inserted.
4. A suggestion shows what was heard, the proposed spelling and how often it was said. It is added only by pressing **Add**, and Undo works as for a typed term.
5. A dismissed pair does not come back. What the Spellbook already fixes is not suggested.
6. A suggestion that would change everyday words says so first.
7. Suggestions are encrypted like history, go when history is cleared, and expire unanswered with the history age limit.
8. Nothing runs between releasing the key and pasting.

Out of scope: adding terms without being asked, learning from edits made in other apps, and showing which Spellbook entry changed a dictation.
