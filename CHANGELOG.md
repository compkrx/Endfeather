# Changelog

## 2.0.0

- Endfeather is rewritten in Rust and no longer needs the .NET 8 Desktop Runtime.
  It's one 3 MB exe that runs on any Windows 10 or 11. The app itself uses about
  half the memory of 1.x, and Discord stays lean while parked in the tray.
- Everything carries over: your Discord login, settings, keys, window position and
  Endcord copy are where 1.x left them, and 1.x updates itself to this version.
- Hide Quests works again. It used to run before Discord's page existed.
- A settings file saved with a byte-order mark (as some editors do) is read
  correctly instead of being reset to defaults. An unreadable one is kept as
  `settings.json.bad`.
- The Keys window has Discord's dark look.

## 1.8.3

- Endfeather's website is now [upwraps.pages.dev/endfeather](https://upwraps.pages.dev/endfeather/),
  and [upwraps.pages.dev/endfeather/download](https://upwraps.pages.dev/endfeather/download)
  always gets the latest version. The app's links point there.
- Links in release notes show as links on the website.

## 1.8.2

- Endfeather moved again, to its final home:
  [github.com/upwraps/Endfeather](https://github.com/upwraps/Endfeather), with the
  website at [upwraps.github.io/Endfeather](https://upwraps.github.io/Endfeather/).
  Updates are checked there directly.

## 1.8.1

- Endfeather moved to [github.com/upwrapss/Endfeather](https://github.com/upwrapss/Endfeather),
  and the website to [upwrapss.github.io/Endfeather](https://upwrapss.github.io/Endfeather/).
  This version checks for updates there directly, instead of relying on GitHub's
  redirect from the old name. Update to it soon.
- The link in Windows' installed apps list follows the move.

## 1.8.0

- After an update, Endfeather tells you once which version it moved to. Click the
  notification to see what changed. It stays quiet on a first install.
- Release notes on GitHub now list the actual changes, from this changelog, instead
  of only a link. Older releases were filled in too.
- The website shows what's new in the latest version.

## 1.7.0

- Endfeather remembers if its window was maximized, both when you reopen it from the
  tray and the next time it starts.
- If Discord's browser process crashes, Endfeather still relaunches itself, but not
  more than 3 times in 5 minutes. After that it stays open and tells you, instead of
  relaunching forever.

## 1.6.0

- **Keys window.** *Settings > Keys…* in the tray sets the show/hide, mute, deafen and
  push-to-talk keys by pressing them, and applies them straight away. No more editing
  the settings file and restarting.
- Keys are written the way they look: `` ` ``, `-`, `5` instead of `Oem3`, `OemMinus`,
  `D5`. Old spellings still work.

## 1.5.0

- **Global mute and deafen keys.** Set `MuteHotkey` and `DeafenHotkey` in the
  settings file (for example `"F14"` or `"Ctrl+Alt+M"`) to toggle them from anywhere,
  even in a game. Endfeather presses Discord's own Ctrl+Shift+M / Ctrl+Shift+D for you.
- Fixed: the show/hide hotkey only worked once per launch. Showing or parking the
  window recreated it, and Windows dropped the hotkey with the old window. Hotkeys
  are now registered again whenever that happens.

## 1.4.1

- Turning *Show game activity* off and on again now reconnects Endcord's plugin to
  the new bridge, instead of leaving game activity silently stopped until a reload.
- Fixed a race between the game detector's scan and shutdown.

## 1.4.0

- **Windows notifications.** Discord's notifications now come from Endfeather's tray
  icon, and clicking one brings the window up at that chat, even when it's parked.
  Turn off with *Use Windows notifications*.
- **Dark title bar** to match Discord.
- **Scoop**: `scoop bucket add endfeather https://github.com/upwrapss/Endfeather` then
  `scoop install endfeather`. The manifest updates itself with each release, and a
  Scoop copy leaves updating to Scoop.
- New settings: *Close button keeps Endfeather in the tray*, *Developer tools (F12)*,
  `Proxy` (HTTP or SOCKS) and `HardwareAcceleration`.
- *Open data folder* in the tray, and an error log at
  `%LocalAppData%\Endfeather\endfeather.log` instead of crash dialogs.

## 1.3.0

- **Rich Presence.** Games and apps that show a Discord status now show it from
  Endfeather too. It serves the desktop client's `discord-ipc` pipe, and forwards
  activities to Endcord's WebRichPresence (arRPC) plugin, which it switches on for
  you. Compatible with arRPC; only discord.com pages may connect to the bridge.
- **Game detection.** Games that don't talk to Discord are recognised from Discord's
  public list of game executables, as in the desktop app, and shown as
  "Playing …". Generic exe names that several games share are ignored to avoid
  false matches. The list is cached and refreshed weekly.
- Tray: *Show game activity (Rich Presence)* and *Detect games automatically*.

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
