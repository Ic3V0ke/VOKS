> [!WARNING]
> ⚠️ VOKS is currently an early experimental alpha release.
>
> Full functionality has only been verified on the TECNO POVA 5 running Android 14. Compatibility with other smartphones is not guaranteed and depends on the manufacturer, firmware, system permissions, and available telephony audio routes.
>
> The application may work partially or fail entirely on unsupported devices. Bugs, instability, and audio issues are possible.

<p align="center"><img src="desktop/public/voks.svg" alt="VOKS logo" width="100"></p>
<h1 align="center">VOKS</h1>
<p align="center">Make and receive Android cellular calls from Windows over your local network.</p>
<p align="center">
  <a href="https://github.com/Ic3V0ke/VOKS/releases/tag/v0.0.1-alpha"><img alt="Experimental Alpha 0.0.1" src="https://img.shields.io/badge/release-0.0.1%20Alpha-32bba4"></a>
  <img alt="Windows x64" src="https://img.shields.io/badge/Desktop-Windows%20x64-4288c8">
  <img alt="Android 12 or later" src="https://img.shields.io/badge/Agent-Android%2012%2B-3da86b">
  <a href="LICENSE"><img alt="MIT" src="https://img.shields.io/badge/license-MIT-6c8c99"></a>
</p>

[Русский](README.md) · **English**

[Download 0.0.1 Alpha](https://github.com/Ic3V0ke/VOKS/releases/tag/v0.0.1-alpha) · [Report an issue](https://github.com/Ic3V0ke/VOKS/issues/new/choose) · [Release verification](https://github.com/Ic3V0ke/VOKS/blob/v0.0.1-alpha/docs/STAGE-07.md)

| VOKS Desktop | VOKS Android Agent |
| :---: | :---: |
| <img src="docs/images/windows-alpha.png" width="560" alt="VOKS Desktop dial pad with a demonstration number"> | <img src="docs/images/android-alpha.png" width="235" alt="VOKS Android Agent settings screen"> |

## What it does

- Make, answer and end ordinary SIM calls from the PC with full-duplex audio over LAN and your Windows microphone and headphones.
- Pair once, reconnect to a trusted phone, work from the tray, and recover the phone route if the bridge drops.
- Use Liquid Glass, Liquid Arrival and the movable in-call panel, contacts, number and contact pins, custom avatars and local call history.
- Record calls locally in stereo WAV or FLAC, with visible REC and optional auto-recording. Use RNNoise, adjust microphone gain and choose UI sounds and global shortcuts.
- Use a compatible phone without root or Bluetooth. The call path uses the local network and works without a cloud account.

## Device compatibility

| Device | Android | Status |
| --- | --- | --- |
| TECNO POVA 5 | Android 14 | Tested |
| Other Android phones | Android 12+ required to install | Untested |
| iPhone | iOS | Unsupported |

Windows x64 and a supported WebView2 Runtime are required. The Windows build was verified on Windows 11. VOKS Agent needs [Shizuku](https://shizuku.rikka.app/download/) and Android's phone app role.

## Install and pair

1. Download the [Windows installer](https://github.com/Ic3V0ke/VOKS/releases/download/v0.0.1-alpha/VOKS-0.0.1-Alpha-Windows-x64-Setup.exe) or [portable ZIP](https://github.com/Ic3V0ke/VOKS/releases/download/v0.0.1-alpha/VOKS-0.0.1-Alpha-Windows-x64-Portable.zip). To run portable, extract the ZIP and open **VOKS.exe**. Windows files are unsigned. The installer uses the official WebView2 bootstrapper when needed.
2. Install the [Android APK](https://github.com/Ic3V0ke/VOKS/releases/download/v0.0.1-alpha/VOKS-0.0.1-Alpha-Android.apk) and start Shizuku with the [official setup guide](https://shizuku.rikka.app/guide/setup/).
3. Open VOKS Agent. Grant Shizuku access, choose VOKS as the phone app, and allow Desktop connections. Grant contacts access to use your phonebook in Desktop.
4. Put the phone and PC on the same local network. The PC may use Ethernet and the phone Wi-Fi. Start pairing in both apps and confirm the entire matching code on both devices.
5. In Desktop, open **Settings → Sound**, choose your microphone and headphones, then place a short test call and unmute when ready.

### Upgrading from an internal build

The Android release keeps the same package and increases its internal version code to 11. It supports an in-place upgrade from original VOKS development APKs through the signing lineage. APKs signed independently need the matching signing key. Keep your existing installation until you verify signature compatibility. On Windows, exit the running portable or installed copy before switching to Alpha. The NSIS installer allows the change from higher internal version numbers and uses the existing local profile.

### Known limits

Start Shizuku again if a phone reboot stops it. Once Shizuku is running on the tested TECNO, VOKS can make calls over LAN with Wireless Debugging off. Phone routing support depends on the firmware. Use the phone directly for emergency calls. Recording is off by default. Check the [release report](https://github.com/Ic3V0ke/VOKS/blob/v0.0.1-alpha/docs/STAGE-07.md) for the scope of the tests.

## Architecture and privacy

Desktop uses Tauri, React, Rust and WASAPI. The native Kotlin Agent uses Android Telecom and a Shizuku UserService for the supported call route. Devices discover one another locally and use mutually authenticated TLS 1.3 across separate control and PCM audio sockets. [Architecture](docs/ARCHITECTURE.md)

Contacts and call audio travel only between the phone and authorized PC. History, avatars, trusted-device data and recordings stay local. Desktop can check public GitHub release information on request or after you enable the automatic check. Share only anonymized diagnostic summaries.

## Source and credits

[Build from source](docs/DEVELOPMENT.md) · [Changelog](CHANGELOG.md) · [Releases](https://github.com/Ic3V0ke/VOKS/releases)

Original VOKS code and artwork are [MIT licensed](LICENSE). Dependencies and audio retain their [third-party licenses](THIRD_PARTY_NOTICES.md).
