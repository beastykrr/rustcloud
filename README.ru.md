[English](README.md) | [Русский](README.ru.md) | [Українська](README.uk.md)

# RustCloud

Сопровождение проекта: [@beastykrr](https://github.com/beastykrr).

RustCloud — неофициальный настольный клиент SoundCloud для Windows x64. Нативный движок на Rust воспроизводит звук через WASAPI; библиотека, волна и элементы управления находятся в окне Tauri v2.

## Установка

Откройте **Releases → v1.0.0 → Assets** и выберите один файл:

| Сборка | Как запустить | Где хранятся настройки |
|---|---|---|
| `RustCloud-v1.0.0-windows-x64-setup.exe` | Запустите установщик для текущего пользователя Windows. | `%APPDATA%\RustCloud\settings.json` |
| `RustCloud-v1.0.0-windows-x64-portable.zip` | Распакуйте архив целиком в папку с правом записи. Внутри `RustCloud-Portable` запустите `rustcloud-tauri.exe`. Оставьте пустой `portable.txt` рядом с программой. | `RustCloud-Portable\data\settings.json` |

Для интерфейса нужен Microsoft Edge WebView2 Runtime. У сборки нет подписи платным EV-сертификатом, поэтому Windows SmartScreen может показать предупреждение. До запуска сверьте SHA-256 скачанного файла с соответствующей строкой в `SHA256SUMS.txt` из того же релиза или соберите приложение из исходников. Для проверки выбранного файла в PowerShell:

```powershell
Get-FileHash .\RustCloud-v1.0.0-windows-x64-setup.exe -Algorithm SHA256
Get-FileHash .\RustCloud-v1.0.0-windows-x64-portable.zip -Algorithm SHA256
```

## Подключение аккаунта

Откройте **Настройки → Аккаунт SoundCloud** и выберите способ подключения:

- **Публичный профиль:** введите ник или ссылку на профиль SoundCloud. Публичные лайки и плейлисты доступны без токена. Локальные изменения в этом режиме не меняют аккаунт на SoundCloud.
- **OAuth:** введите в приложении свой OAuth-токен SoundCloud для доступа к личной библиотеке и ленте, а также для лайков, репостов и комментариев от имени аккаунта. В Windows токен шифруется локально через DPAPI для текущего пользователя. RustCloud отправляет его только на `https://api-v2.soundcloud.com`, но не на CDN обложек или аудио. Перенос папки portable не переносит авторизацию на другую учётную запись Windows.

## Воспроизведение и библиотека

- Перематывайте трек по волне из 120 полос или нажатием на таймкод комментария. Страницы треков, альбомов, плейлистов и артистов связаны ссылками; ответы собраны в ветки.
- Библиотека рассчитана в том числе на 900+ лайков: сетка с виртуализацией отрисовывает видимые строки, а не все карточки сразу.
- Настраивайте 10 полос эквалайзера, предусиление и пресеты в нативном DSP-тракте. На вкладке Equalizer можно сравнить звук в режиме обхода и посмотреть спектр в реальном времени.
- Выбирайте Material Dark, AMOLED или Light. Material You подбирает акцент по обложке; поверхность Liquid Glass и анимации включаются отдельно.
- В режиме эко-трея при скрытии окна выгружается WebView2, а плеер продолжает работать. В одном тесте на Windows x64 у процесса в трее было 12,35 МиБ частной памяти (Private Bytes) и 40,71 МиБ рабочего набора; процессов WebView2 не осталось. За 12 секунд простоя загрузка ЦП с округлением составила 0,000%. Это результат замера, а не предел потребления памяти.

## Сборка из исходников

В Windows x64 понадобятся Rust через rustup, Node.js с npm (проверки релиза выполнялись на Node 26), Microsoft C++ Build Tools с компонентами «Разработка классических приложений на C++» и Windows SDK, а также Microsoft Edge WebView2 Runtime. Из корня репозитория выполните в PowerShell:

```powershell
rustup toolchain install stable-x86_64-pc-windows-msvc
rustup override set stable-x86_64-pc-windows-msvc
cd apps/rustcloud-tauri
npm ci
npx tsc --noEmit
npm test
npm run build
cd ../..
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cd apps/rustcloud-tauri
npm run tauri -- build --bundles nsis
```

NSIS-установщик появится в `target/release/bundle/nsis/`; исполняемый файл приложения — в `target/release/rustcloud-tauri.exe`.

## Лицензия и ограничения

Это независимый проект, не связанный с SoundCloud и не одобренный этой компанией. RustCloud не обходит DRM, ограничения Go+ или другие механизмы контроля доступа. Права на SoundCloud и контент принадлежат соответствующим правообладателям. Исходный код RustCloud распространяется по [лицензии MIT](LICENSE). См. [список изменений](CHANGELOG.md).
