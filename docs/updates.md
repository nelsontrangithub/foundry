# Native macOS updates

Foundry does not update itself unless you build it with an update feed. An ordinary build (`npm run dev` or `npm run build`) has no feed and no Sparkle framework: it never checks for updates, and the app shows no **Check for Updates** menu item or settings button. Rebuild from source to update.

## Opting in to signed updates

To ship updates from your own feed, provide the pinned, checksum-checked [Sparkle 2.9.6 distribution](https://github.com/sparkle-project/Sparkle/releases/tag/2.9.6) together with your feed and its public key:

```sh
python3 scripts/release/prepare-native-updates.py
FOUNDRY_SPARKLE_FRAMEWORK="$PWD/target/sparkle/Sparkle.framework" \
FOUNDRY_UPDATE_FEED="https://example.com/appcast.xml" \
FOUNDRY_UPDATE_PUBLIC_KEY="<base64 Ed25519 public key>" \
npm run build
```

All three are required; there is no default feed, and packaging fails if one is missing. Feed URLs must use HTTPS without credentials. The public key must be a 32-byte Ed25519 key. Development-data bundles cannot use a feed. `FOUNDRY_BUILD_NUMBER` optionally supplies a numeric build number, which must increase between native updates. The default is the application version.

With a feed, the app checks in the background on every launch, immediately after starting Sparkle. Sparkle then owns the regular schedule, which defaults to every 24 hours, and respects a saved opt-out from automatic checks. **Foundry → Check for Updates…** and **Settings → General → Check for updates** start a manual check.

The bundle declares macOS 26.0 as its minimum. Update packaging checks that the generated Sparkle item declares the same minimum. Bundle assembly checks that embedded frameworks support the bundle's deployment target. Sparkle's adjacent `LICENSE` is included in the app.

Sparkle and minisign provide open-source signature verification. Ad-hoc application signing is supported; no Apple developer subscription or notarization is required by the packaging helper. For Apple distribution signing, set `FOUNDRY_SIGNING_IDENTITY` to a Developer ID Application identity. The packager signs nested executables inside out and verifies the bundle. macOS trust and privacy prompts still depend on the application's signing identity and distribution method.

## Preparing a Sparkle update

Keep private signing keys outside the repository, owned by the current user with owner-only permissions. The Sparkle key file contains the base64 Ed25519 seed accepted by Sparkle's tools.

```sh
python3 scripts/release/package-native-update.py \
  target/release/Foundry.app /path/to/native-update-archives \
  --ed-key-file /protected/sparkle.key \
  --download-url-prefix https://example.com/downloads/mac-v1.0.0/
```

This verifies the application signature, creates and verifies the signed ZIP, and writes the appcast. If `--ed-key-file` is omitted, Sparkle uses its existing Keychain key. Compatibility packaging flags apply only to bundles that declare support for macOS 11.0.

Notarization is optional: `--notary-profile YOUR_KEYCHAIN_PROFILE` additionally requires Developer ID signing, submits the bundle to Apple, and staples and validates the ticket before packaging. Omitting that flag avoids Apple's service entirely.

Keep prior native archives and the existing appcast in the output directory for later versions. Archive names are never overwritten. Publish the verified files to your feed's host yourself; nothing in the repository publishes them.

The bundle nests `Foundry Helper.app`, which is signed before the main bundle. After an update, the app replaces the helper still running from the old build, which clears clipboard history.

Sparkle owns native update verification, installation and relaunch. Before distributing an update, test the old application against the candidate using disposable copies and data. Verify rejected signatures, replacement and relaunch, restored settings and drafts, and a subsequent native update. A local archive test does not prove the hosted feed is available.

## Release notes and update notices

A build can embed version-matched notes from `build/release-notes.md`. `FOUNDRY_RELEASE_BUILD=1` rejects a build whose notes are missing, mismatched or oversized. **What's new** shows the embedded notes offline. A build made without notes shows none, unless it was compiled with `FOUNDRY_RELEASE_REPOSITORY=owner/name`: then opening **What's new** reads that repository's matching published GitHub release body with one bounded request (10-second timeout, 256 KiB). No repository is configured by default, so no request is made.

The desktop persists its last observed application version in the settings store. A version change produces one installed-update notice across windows and subsequent launches. A first launch without an earlier version stays quiet.
