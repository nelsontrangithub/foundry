# Native updates, in plain English

Foundry never updates itself on its own. A normal build has no update feed, so it never checks the internet for a newer version, and you won't see a **Check for Updates** button. To get a newer Foundry, rebuild it from source.

If you ever want automatic updates, you can build the app with three things together: the Sparkle update framework, the web address of your own update feed, and the public key that proves updates really came from you. Leave out any one of them and the build stops with an error, so a half-configured app can't end up pointed at someone else's feed.

With a feed set up, Foundry checks in the background each time you open it and about once a day while it stays open. You can check immediately from **Foundry → Check for Updates…** or **Settings → General → Check for updates**. Before installing, Sparkle checks the update's signature and the macOS version it needs.

**What's new** shows the notes built into the app. Foundry only goes online for missing notes if it was built with a release repository named on purpose; by default it never does.

The app remembers which version you last opened and shows an update notice once when that version changes.

See [release preparation](../updates.md).

Updating replaces the small clipboard helper too, so clipboard history starts empty after an update.

The background app is named **Foundry Helper**. It owns clipboard history and dictation.
