# Endfeather in Rust

A rewrite of Endfeather in Rust, so it no longer needs the .NET Desktop Runtime: one
exe of about 2.6 MB that runs on any Windows 10 or 11 with WebView2.

It uses [wry](https://github.com/tauri-apps/wry) and [tao](https://github.com/tauri-apps/tao)
for the window and WebView2, and [tray-icon](https://github.com/tauri-apps/tray-icon)
for the tray. It shares its data folder (`%LocalAppData%\Endfeather`), settings file,
window position and Endcord copy with the C# version, so both run on the same Discord
login. Only one of them runs at a time; launching either brings the running one forward.

From 2.0.0 this is the version that's released. The C# code in the repository root is
version 1.x, kept for reference.

## What it does

Everything the C# version does: Discord in WebView2 with Endcord, telemetry blocking,
reduced motion, Hide Quests, the tray menu and settings, unread badges, notifications,
global keys and push to talk, the Keys window, Rich Presence and game detection,
self-update, the installer and uninstaller, and crash recovery.

## Build

Needs Rust and the Visual Studio C++ build tools.

```powershell
cd rust
cargo test --release
cargo build --release
```

If the linker fails with LNK1104 on a long folder path, set a short
`CARGO_TARGET_DIR`, such as `$env:CARGO_TARGET_DIR = "C:\t"`.
