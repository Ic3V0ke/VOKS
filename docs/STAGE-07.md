# VOKS 0.0.1 · Experimental Alpha

[GitHub Release](https://github.com/Ic3V0ke/VOKS/releases/tag/v0.0.1-alpha) · [Installation](../README.md#install-and-pair) · [Third-party notices](../THIRD_PARTY_NOTICES.md)

Desktop and Android both display 0.0.1. Android keeps `dev.voks.agent` and uses versionCode 11. Desktop keeps `dev.voks.desktop`, so switching to the first public version uses the existing Windows profile. The release channel is Pre-release.

## What was verified

| Area | Result |
| --- | --- |
| Windows 11 x64 installer | Unsigned NSIS installation succeeded for the current user. The Start menu entry and uninstaller were present. The generated installer offers an optional desktop shortcut and uses Microsoft's WebView2 bootstrapper if needed. |
| Internal Windows versions | An isolated installation with a simulated 0.0.15 uninstall entry accepted 0.0.1. The installer and test uninstall preserved the real VOKS profile. |
| Windows launch | The installed and portable binaries opened in WebView2 and connected over LAN to the already trusted TECNO. Version display, original sound library, Liquid Arrival preview and update selection were exercised. |
| TECNO POVA 5, Android 14 | The signed release APK updated the internal 0.0.10 installation over Wireless ADB. Package data and trust were retained. Desktop recognized the Agent and Shizuku and connected again using the saved LAN pairing. |
| Automated checks | 47 standard Rust tests, independent FLAC decoding, the paired-phone LAN session check, 12 Android unit tests and 14 PowerShell diagnostic checks passed. |
| Actual calls | The project owner confirmed successful incoming and outgoing calls in earlier use. Earlier physical tests covered two-way audio, a 20-minute call, a locked screen and Wi-Fi recovery. The signed release artifacts were checked for installation, startup, reusing trust and reconnecting. |

A new 15–20 minute call, recording an agreed fragment and deliberately interrupting Wi-Fi during that call remain outside the tests observed on these exact release artifacts. Other Android models are untested. Screenshots show the released interfaces with a fictional dial-pad number and an Android settings page without personal details.

## Distribution and privacy

The public source snapshot uses a clean Git history. Build caches, local profiles, development prototypes, diagnostic reports, personal screenshots and signing material are excluded. The scan covers Git history, source files, WebView assets and the release payloads. Audio was checked against the approved pack.

The Android APK is signed with a local release key and an Android signing lineage for the original internal signing certificate. The signing key and password remain in protected local storage. Both Windows binaries are unsigned. The NSIS Setup, Portable ZIP and APK have individual SHA-256 checksums in the release.

The application source and new logo are distributed under MIT. Dependency licenses and credits are included separately, with the original terms for the bundled sounds. Android Voice SIP Agent was reviewed as a reference. The source comparison found no copied Kotlin blocks of eight consecutive substantive lines.
