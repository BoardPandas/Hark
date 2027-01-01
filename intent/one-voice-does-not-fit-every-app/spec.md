# Specification: voice per app

Status: Approved scope
Authority: [intent](intent.md)

1. Settings → Dictation lists apps with a voice of their own. Any other app uses the default voice.
2. A person adds an app by switching to it. They never need to know its program name.
3. The voice follows the app in front when the shortcut engages, and a retry from History follows the same app.
4. Looking up the app adds no time between release and paste. An unknown app uses the default voice.
5. Verbatim for an app makes no cleanup call. A cleaning voice for an app works while the default is Verbatim.
6. App names are stored with dictations only under the existing Insights opt-in, and never logged.
7. Where the OS does not reveal the app in front (Wayland), Settings says so.

Out of scope: rules by window title or website, and separate providers or custom prompts per app.
