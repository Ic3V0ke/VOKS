# Build from source

Use Windows x64 with supported WebView2, a Rust MSVC toolchain, Visual Studio Build Tools with the Windows SDK, Node.js 22.12 or later, JDK 17, Android SDK Platform 35, Build Tools 35.0.0 and Android Platform Tools. The Android Gradle wrapper pins and verifies the Gradle distribution.

Run these commands from the repository root in PowerShell.

```powershell
.\scripts\setup.ps1
.\scripts\build-desktop.ps1 -Stage 07 -InstallerName VOKS-0.0.1-Alpha-Windows-x64-Setup.exe -ArchiveName VOKS-0.0.1-Alpha-Windows-x64-Portable.zip
.\scripts\build-android.ps1 -Release -ArtifactName VOKS-Agent-unsigned.apk
.\tests\probe-device.Tests.ps1
```

The desktop script builds the installer, unbundled EXE and ZIP and runs Rust tests. The Android script runs the unit tests and produces an unsigned release APK. For distribution, align and sign the APK with a privately held compatible Android signing key using Android Build Tools. A build you sign yourself can update only packages with a compatible signing certificate or authorized signing lineage. Keep keystores and passwords outside the source tree. [Android signing tools](https://developer.android.com/tools/apksigner)

For private Android development builds, omit `-Release`. Use `scripts/install-android.ps1 -Wireless -ApkPath <path>` only after connecting the intended phone with Wireless Debugging. The release itself uses TCP over the local network after pairing.

Desktop stores profile data under the current Windows user account. Android stores its trusted devices and settings in the app’s private data. Use a disposable profile for UI fixtures and recording checks. Do not commit generated files, pairing keys, locally signed packages, logs or recording files.

See the [protocol specification](../protocol/README.md), [architecture](ARCHITECTURE.md) and [third-party notices](../THIRD_PARTY_NOTICES.md).
