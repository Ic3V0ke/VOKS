# Сторонние компоненты

| Компонент | Использование | Лицензия |
|---|---|---|
| Shizuku-API 13.1.5 | Binder API и provider из Maven Central | MIT ([текст](licenses/Shizuku-API-MIT.txt)) |
| Kotlin и Kotlin Coroutines | Kotlin-реализация Agent и диспетчеры | Apache-2.0 |
| Gradle Wrapper 8.11.1 | Стандартные wrapper-файлы Gradle | Apache-2.0 |
| Android SDK | Компиляция и взаимодействие с установленными Android API | Условия Android SDK |
| CPAL 0.17.3 | WASAPI в Windows | Apache-2.0 |
| Tauri 2 | Rust runtime, JS IPC, инструменты сборки | MIT / Apache-2.0 |
| React | Интерфейс Windows | MIT |
| crossbeam-queue | Ограниченные очереди Windows с предварительно выделенной памятью | MIT / Apache-2.0 |
| RustCrypto hmac и sha2 | Проверка подлинности соединения аудио и управления | MIT / Apache-2.0 |
| uuid | Случайные идентификаторы команд управления | MIT / Apache-2.0 |
| windows-sys | Win32-буфер обмена и вызов окна уведомления без захвата фокуса | MIT / Apache-2.0 |
| rustls, tokio-rustls, ring | TLS 1.3 и проверка подписей сертификатов в Windows | Apache-2.0 / MIT, ring ISC и лицензии включённых компонентов |
| rcgen | Локальный сертификат Desktop | MIT / Apache-2.0 |
| mdns-sd | Обнаружение `_voks._tcp.local.` через DNS-SD | Apache-2.0 / MIT |
| winreg, tauri-plugin-single-instance | Автозапуск текущего пользователя и один экземпляр Desktop | MIT / Apache-2.0 |
| flacenc 0.5.1 | Локальное кодирование стерео FLAC по блокам | Apache-2.0. [Исходники](https://github.com/yotarok/flacenc-rs) |
| rfd 0.16.0 | Нативный выбор локальной папки Windows | MIT. [Исходники](https://github.com/Polyfractal/rfd) |
| png 0.18.1 | Проверка кадрированного PNG-аватара | MIT / Apache-2.0. [Исходники](https://github.com/image-rs/image-png) |
| arc-swap, chrono | Подключение приёмника PCM и локальные отметки времени файлов | MIT / Apache-2.0 |
| Rodio 0.22.2 и Symphonia 0.5.5 | Воспроизведение локальных звуков интерфейса через WASAPI и чтение WAV, Ogg Vorbis и MP3 | MIT / Apache-2.0 (Rodio), MPL-2.0 (Symphonia). [Rodio](https://github.com/RustAudio/rodio/tree/v0.22.2) · [Symphonia](https://github.com/pdeljanov/Symphonia) |
| Kenney Interface Sounds, Kenney UI Audio и KDE Ocean | Оригинальные звуковые файлы интерфейса и звонков | CC0-1.0 (Kenney), CC-BY-SA-4.0 (KDE Ocean). [Авторы, исходники и лицензии файлов](../desktop/sounds/README.md) |
| nnnoiseless 0.5.2 | Локальное шумоподавление 48 кГц на основе Xiph RNNoise | BSD-3-Clause. [Исходники](https://github.com/jneem/nnnoiseless) · [Лицензия](licenses/nnnoiseless-0.5.2.txt) |
| tauri-plugin-global-shortcut 2.4.1 и global-hotkey 0.8.0 | Глобальные комбинации через Windows RegisterHotKey | MIT / Apache-2.0. [Лицензия плагина](licenses/tauri-plugin-global-shortcut-2.4.1.MIT.txt) · [Лицензия global-hotkey](licenses/global-hotkey-0.8.0.MIT.txt) |

Android Voice SIP Agent изучен как проект с лицензией GNU GPL v2. Диагностика VOKS реализована собственными классами на Android API и Shizuku-API. Исследованные версии и назначение источников указаны в [RESEARCH.md](../docs/RESEARCH.md).

Версии транзитивных зависимостей Rust и Node фиксируются в `Cargo.lock` и `package-lock.json`. Фактические версии Android-библиотек показывает Gradle `:app:dependencies`.
