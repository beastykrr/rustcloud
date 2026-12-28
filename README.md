[English](README.md) | [Русский](README.ru.md) | [Українська](README.uk.md)

# RustCloud

Maintainer: [@beastykrr](https://github.com/beastykrr).

RustCloud is an unofficial SoundCloud desktop client for Windows x64. A Rust audio engine plays through WASAPI; a Tauri v2 window displays the library, waveform and playback controls.

## Install

Open **Releases → v1.0.0 → Assets**. Choose one build:

| Build | What to do | Where settings are saved |
|---|---|---|
| `RustCloud-v1.0.0-windows-x64-setup.exe` | Run the installer for your Windows user. | `%APPDATA%\RustCloud\settings.json` |
| `RustCloud-v1.0.0-windows-x64-portable.zip` | Extract the whole archive to a writable folder. Open `RustCloud-Portable` and run `rustcloud-tauri.exe`. Keep the empty `portable.txt` beside the executable. | `RustCloud-Portable\data\settings.json` |

Microsoft Edge WebView2 Runtime is required for the interface. The release is not signed with a paid EV certificate, so Windows SmartScreen may warn about the executable. Before opening it, compare the SHA-256 of the downloaded file with its row in the release's `SHA256SUMS.txt`, or build from source. To check either file in PowerShell:

```powershell
Get-FileHash .\RustCloud-v1.0.0-windows-x64-setup.exe -Algorithm SHA256
Get-FileHash .\RustCloud-v1.0.0-windows-x64-portable.zip -Algorithm SHA256
```

## Connect an account

Open **Settings → SoundCloud account** and choose how to connect:

- **Public profile:** enter the SoundCloud username or profile URL. You can browse public likes and playlists without a token. Local changes in this mode do not update the SoundCloud account.
- **OAuth:** enter your own SoundCloud OAuth token in the app to use the private library and feed or to send likes, reposts and comments. On Windows the token is encrypted locally using DPAPI for the current Windows user. RustCloud sends it only to `https://api-v2.soundcloud.com`, never to artwork or audio CDNs. Moving the portable folder does not transfer the sign-in to another Windows account.

## Playback and library

- Seek on a 120-bar track waveform or click a timed comment to jump to its position. Track, album, playlist and artist pages link together; comment threads keep replies under their parent.
- Browse large libraries, including 900+ likes: the virtualized grid renders the visible rows rather than creating a card for every track at once.
- Adjust ten EQ bands, preamp and presets in the native DSP path. Compare changes with bypass and see the live spectrum on the Equalizer tab.
- Choose Material Dark, AMOLED or Light; Material You can take its accent from the cover art. Add the Liquid Glass surface separately or turn interface animations off.
- With eco-tray enabled, hiding the window unloads WebView2 without stopping the player. In a Windows x64 test the tray process used 12.35 MiB of private bytes and 40.71 MiB of working set, with no WebView2 processes left. Idle CPU rounded to 0.000% over 12 seconds. These are sample measurements, not memory limits.

## Build from source

On Windows x64 install Rust via rustup, Node.js with npm (Node 26 was used for the release checks), Microsoft C++ Build Tools with the Desktop development with C++ workload and Windows SDK, and the Microsoft Edge WebView2 Runtime. From the repository root, in PowerShell:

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

The NSIS installer is written under `target/release/bundle/nsis/`. The standalone executable is `target/release/rustcloud-tauri.exe`.

## License and limitations

Independent project, not affiliated with or endorsed by SoundCloud. RustCloud does not bypass DRM, Go+ restrictions or other access controls. SoundCloud and its content remain the property of their respective owners. The RustCloud source code is available under the [MIT license](LICENSE). See the [changelog](CHANGELOG.md).
