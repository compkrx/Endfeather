# Endfeather in Rust

A rewrite of Endfeather in Rust, so it no longer needs the .NET Desktop Runtime: one
exe of about 2.6 MB that runs on any Windows 10 or 11 with WebView2.

It uses [wry](https://github.com/tauri-apps/wry) and [tao](https://github.com/tauri-apps/tao)
for the window and WebView2, and [tray-icon](https://github.com/tauri-apps/tray-icon)
for the tray. It shares its data folder (`%LocalAppData%\Endfeather`), settings file,
window position and Endcord copy with the C# version, so both run on the same Discord
login. Only one of them runs at a time; launching either brings the running one forward.

The C# version in the repository root is still the one that's released, until this
one does everything it does.

## Done

- Discord in WebView2, with Endcord downloaded, checksum-verified and loaded
- Stable, PTB or Canary from `Channel`; `Zoom`, `Proxy`, `HardwareAcceleration`, `DevTools`
- Tray icon: click to show or hide, menu with Open, Load Endcord and Quit
- Close button parks in the tray (`CloseToTray`); `--tray` starts parked
- Remembers window position and maximized state
- One instance at a time, shared with the C# version
- Posted links open in your browser; Discord pop-outs open in their own window

## Still to port

Telemetry blocking, reduced motion, Hide Quests, notifications, unread badges,
global keys and push to talk, Rich Presence and game detection, the Keys window,
settings menu, self-update, installer and uninstaller.

## Build

Needs Rust and the Visual Studio C++ build tools.

```powershell
cd rust
cargo test --release
cargo build --release
```

If the linker fails with LNK1104 on a long folder path, set a short
`CARGO_TARGET_DIR`, such as `$env:CARGO_TARGET_DIR = "C:\t"`.
