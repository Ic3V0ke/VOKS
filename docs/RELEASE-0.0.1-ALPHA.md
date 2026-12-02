> [!WARNING]
> ⚠️ VOKS is currently an early experimental alpha release.
>
> Full functionality has only been verified on the TECNO POVA 5 running Android 14. Compatibility with other smartphones is not guaranteed and depends on the manufacturer, firmware, system permissions, and available telephony audio routes.
>
> The application may work partially or fail entirely on unsupported devices. Bugs, instability, and audio issues are possible.

> [!WARNING]
> ⚠️ VOKS находится на ранней стадии разработки и распространяется в качестве экспериментальной альфа-версии.
>
> На данный момент полноценная работоспособность подтверждена только на TECNO POVA 5 с Android 14. Совместимость с другими смартфонами не гарантируется и зависит от производителя, прошивки, системных разрешений и доступности телефонных аудиомаршрутов.
>
> На некоторых устройствах приложение может работать частично или не работать вовсе. Возможны ошибки, нестабильность и проблемы со звуком.

## What’s in the alpha

- Make and answer regular Android SIM calls from Windows over an authenticated local network. Use your PC microphone and headphones.
- Liquid Glass, Liquid Arrival, a movable in-call panel, contact pins, local history and custom avatars.
- Local stereo WAV/FLAC recording with a visible REC indicator, optional RNNoise, seven assignable global shortcuts, and the Kenney/KDE sound library.
- Reconnect to a trusted phone, run in the Windows tray, and opt into checking for new GitHub releases.

## Install

1. Run **VOKS-0.0.1-Alpha-Windows-x64-Setup.exe** or extract the Portable ZIP and open **VOKS.exe**. The Windows builds are unsigned.
2. Install **VOKS-0.0.1-Alpha-Android.apk** on Android and start [Shizuku using its official guide](https://shizuku.rikka.app/guide/setup/).
3. Open VOKS Agent, grant Shizuku access, choose VOKS as the phone app, and allow the Agent to accept Desktop connections. Grant contacts access if you want to call from your address book.
4. Put the phone and PC on the same local network. A PC connected by Ethernet and a phone connected by Wi-Fi work on the same router. Open pairing on both devices and verify the full matching code.
5. In Desktop, select your microphone and headphones. Start a test call and unmute the microphone when you are ready.

After Shizuku starts, the tested TECNO can use VOKS over LAN with Wireless Debugging off. A phone reboot can require starting Shizuku again. Android 12 or later can install the Agent. Call audio support is firmware-specific. iPhone is unsupported.

The APK is signed with the VOKS release key. Its signing lineage upgrades the original internal builds signed by the VOKS development key. Independently signed builds require a matching signer. Keep your local data and check the package signature before switching builds.

Incoming and outgoing calls were confirmed by the project owner. The release report distinguishes the checks on these artifacts from prior call tests and lists the remaining scenarios.

## Установка

1. Установите Desktop или распакуйте Portable ZIP и запустите **VOKS.exe**. Windows-сборки без цифровой подписи.
2. Установите Agent на Android и запустите [Shizuku по официальной инструкции](https://shizuku.rikka.app/guide/setup/).
3. Дайте Agent доступ к Shizuku, выберите VOKS приложением телефона и разрешите подключение Desktop. ПК и смартфон должны быть в одной локальной сети.
4. Начните сопряжение в обоих приложениях, сверьте код, выберите микрофон и наушники в Desktop и выполните короткий пробный вызов.

После запуска Shizuku на протестированном TECNO постоянная беспроводная отладка не нужна. После перезагрузки телефона Shizuku может потребоваться запустить снова.

## Verify the downloads

Use the attached `SHA256SUMS.txt` to verify the Setup EXE, Portable ZIP and Android APK. More details are in the [release report](https://github.com/Ic3V0ke/VOKS/blob/v0.0.1-alpha/docs/STAGE-07.md).
