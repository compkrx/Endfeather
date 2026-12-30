# Changelog

## 1.2.0

- **Push to talk that works when Endfeather isn't focused.** Set `PushToTalkKey` in
  the settings file (for example `"F13"` or `"CapsLock"`), and set the same key as
  Push to Talk in Discord's voice settings. Off by default.
- **Show/hide hotkey**: Ctrl+Alt+Shift+D brings Endfeather up or parks it, from
  anywhere. Change it with `ShowHideHotkey`.
- **Updates itself**: checks for new Endfeather releases once a day, and installs one
  when you click the notification or choose *Install Endfeather x.y.z* from the tray.
  Downloads are checked against the release's SHA256SUMS.
- **Install to Start menu** from the tray: copies Endfeather to
  `%LocalAppData%\Programs\Endfeather`, adds a Start menu shortcut and an entry in
  Settings > Apps for uninstalling. No admin needed.
- **Settings menu** in the tray: reduce motion, block telemetry, hide Quests, flash
  the taskbar on new pings, check for updates, and pick the Discord build (Stable, PTB
  or Canary). Everything is saved in `%LocalAppData%\Endfeather\settings.json`.
- **Taskbar badge**: the unread ping count now also shows on the taskbar button, and
  the button flashes when a new ping arrives while you're elsewhere.
- **Zoom is remembered** between launches (Ctrl + plus, minus or 0).
- *Restart* item in the tray.
- Command-line switches for scripts: `--install`, `--update`,
  `--uninstall [--quiet] [--purge]`, `--tray`.
- Unit tests run in CI.

## 1.1.0

- First release. Fork of Feathercord with the missing lines of `Program.cs`
  restored, renamed to Endfeather, and the Endcord client mod loaded as a WebView2
  browser extension (downloaded from Endcord's releases and checksum-verified).
- Download site and single-file release exe.
- Original feather icon, replacing the Discord logo the fork had inherited.
