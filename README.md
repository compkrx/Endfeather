# Endfeather

A light Discord client for Windows, with the [Endcord](https://endcord.com) client
mod built in. It runs on the WebView2 runtime that ships with Windows, so there is
no bundled Chromium.

Endfeather is a fork of [Feathercord](https://github.com/PointOfPressure/Feathercord).
It keeps Feathercord's small footprint: tray parking, telemetry blocking, an unread
badge, and so on. On top of that it loads Endcord's plugins, themes and settings
panel into Discord.

## Download

Get `Endfeather.exe` from the [website](https://upwraps.pages.dev/endfeather/) or the
[latest release](https://github.com/upwraps/Endfeather/releases/latest). It runs on
Windows 10 or 11 with nothing else to install. The exe isn't code-signed, so SmartScreen may ask you to confirm the first time you run it.

You can run the exe from anywhere, or choose **Install to Start menu** in the tray
to install it per-user (no admin). After that it updates itself: once a day it checks
for a new release, and installs it when you click the notification.

With [Scoop](https://scoop.sh):

```powershell
scoop bucket add endfeather https://github.com/upwraps/Endfeather
scoop install endfeather
```

To publish a release, push a tag such as `v2.0.1`. The `release` workflow builds the
exe from `rust/`, attaches it with its SHA256SUMS and updates the Scoop manifest.
The website lives in `docs/` and is published twice: by GitHub Pages, and as
`/endfeather/` on upwraps.pages.dev (copy `docs/` into that site's `endfeather/`
folder after changing the page). Version and notes load from GitHub, so a release
alone needs no copy.
The release notes are that version's section of `CHANGELOG.md`, so add one before
tagging; the release fails without it.

## Build

Endfeather is written in Rust, in the `rust/` folder. You need Windows 10 or 11,
[Rust](https://rustup.rs) and the Visual Studio C++ build tools.

```powershell
git clone https://github.com/upwraps/Endfeather
cd Endfeather\rust
cargo build --release
target\release\endfeather.exe
```

Run the tests with `cargo test --release`. Each push that touches `rust/` also builds
and tests in GitHub Actions, and attaches the exe to the run.

Versions 1.x were written in C# on .NET 8. That code is still in the repository root
for reference.

Your session, settings and the downloaded Endcord copy are kept in
`%LocalAppData%\Endfeather`.

## How Endcord is loaded

Endcord publishes its browser build as a Chromium extension (`EndcordWeb.zip`) on
its [GitHub releases](https://github.com/Endcord/Endcord/releases). WebView2 can
load unpacked extensions, so Endfeather does this:

1. The first time it runs, it downloads the latest `EndcordWeb.zip` before Discord
   opens.
2. It checks the zip against the release's `SHA256SUMS`. If the hashes don't match,
   the zip is discarded.
3. It unpacks the zip to `%LocalAppData%\Endfeather\Endcord\<version>` and registers
   it with the WebView2 profile.
4. On later launches it loads the cached copy straight away. Once a day it checks
   for a new release in the background, and any update takes effect on the next
   launch.

The tray menu has three Endcord items:

- **Load Endcord** turns the mod on or off and reloads Discord.
- **Update Endcord now** checks for an update and applies it immediately.
- **Clear cache** leaves Endcord and your login untouched.

If the download fails (for example, when you're offline on the first run), Discord
loads without the mod and Endfeather tries again on the next launch.

Endcord's code is not stored in this repository. It is fetched from Endcord's own
releases and stays under its GPL-3.0 licence.

## Settings

Most settings are in the tray menu under **Settings**. All of them are saved in
`%LocalAppData%\Endfeather\settings.json`, which **Settings > Edit settings file**
opens. Choose **Restart** afterwards to apply your edits.

To set the show/hide, mute, deafen and push-to-talk keys, use **Settings > Keys…**:
click a box and press the key. Changes there apply straight away.

| Key | Default | What it does |
| --- | --- | --- |
| `ReduceMotion` | `true` | Tells Discord to cut most animation. |
| `BlockTelemetry` | `true` | Answers Discord's analytics, crash-report and promo calls locally. |
| `HideQuests` | `false` | Hides the Quests button. |
| `Channel` | `"stable"` | `"stable"`, `"ptb"` or `"canary"`. |
| `Zoom` | `1.0` | Page zoom. Ctrl + plus, minus or 0 change it. |
| `ShowHideHotkey` | `"Ctrl+Alt+Shift+D"` | Shows or parks the window from anywhere. Empty turns it off. |
| `MuteHotkey` | `""` | Toggles mute from anywhere, e.g. `"F14"` or `"Ctrl+Alt+M"`. |
| `DeafenHotkey` | `""` | Toggles deafen from anywhere. |
| `PushToTalkKey` | `""` | Push to talk that works while Endfeather isn't focused. See below. |
| `RichPresence` | `true` | Shows the game or app you're using as your status. See below. |
| `DetectGames` | `true` | Also recognises games that don't report to Discord themselves. |
| `SystemNotifications` | `true` | Shows Discord's notifications as Windows notifications; clicking one opens the chat. |
| `CloseToTray` | `true` | The close button parks Endfeather. Off: it quits. |
| `DevTools` | `false` | Allows F12 and right-click Inspect. |
| `Proxy` | `""` | For example `"socks5://127.0.0.1:1080"`. Applies on restart. |
| `HardwareAcceleration` | `true` | Turn off if you see GPU glitches. Applies on restart. |
| `CheckForUpdates` | `true` | Daily check for new Endfeather releases. |
| `FlashOnPing` | `true` | Flashes the taskbar button when a new ping arrives. |

### Push to talk

Discord's web app only hears push-to-talk while it has focus. To make it work
everywhere:

1. In the tray, open **Settings > Keys…** and press your key in the *Push to talk* box,
   such as F13, Caps Lock or Ctrl+`.
2. In Discord, go to **Settings > Voice & Video**, choose **Push to Talk** and record
   the same key.

While another app is focused, Endfeather watches that one key and replays it into
Discord. It ignores every other key and doesn't record typing.

### Rich Presence

Games and apps report what you're doing to Discord over a named pipe that only the
desktop app normally provides. Endfeather serves that pipe (`discord-ipc-N`) and
forwards each activity to Endcord's **WebRichPresence (arRPC)** plugin, which shows
it as your status. Endfeather switches the plugin on for you.

Games that don't report anything are recognised by their exe, using Discord's own
public list of detectable games, so you still show as "Playing …". Endfeather only
reads exe paths, and keeps the list in `%LocalAppData%\Endfeather`.

The bridge listens on `127.0.0.1:1337` (the arRPC port) and only accepts discord.com
pages. If the official Discord app is running too, it keeps `discord-ipc-0`, and
games usually report to that instead.

## Command line

| Switch | What it does |
| --- | --- |
| `--tray` | Starts parked in the tray. |
| `--install` | Installs to `%LocalAppData%\Programs\Endfeather` with a Start menu entry. |
| `--update` | Installs the latest release if it's newer, then starts it. |
| `--uninstall` | Removes the install. Add `--quiet` for no prompts, and `--purge` to also delete your login and settings. |

## Everything else (inherited from Feathercord)

- Closing the window parks the app in the tray. The page and gateway socket stay
  alive, so pings still arrive and reopening is instant. While parked, Chromium's
  memory use is trimmed.
- Requests to Discord's `science`/`metrics` endpoints, Sentry, Nitro upsell promos
  and the contact-upload and friend-suggestion calls get an empty 204 back
  (`BlockTelemetry`).
- Only one instance runs at a time. Launching the exe again brings up the running
  one.
- You can set it to start with Windows, parked in the tray. This uses an `HKCU` Run
  key, so it needs no admin rights.
- The disk cache is capped at 100 MB. `prefers-reduced-motion` is emulated
  (`ReduceMotion`).
- A renderer that crashes or hangs is reloaded. If the browser process dies, the app
  relaunches.
- The tray icon and the taskbar button show your unread ping count.
- Mic, camera, notification and clipboard permissions are granted without a prompt.
- External links open in your default browser. Discord pop-outs open inside the app.
- The window's size and position are remembered.

## Notes

Running the web client in a custom shell or with a client mod breaks Discord's
Terms of Service, the same as Vencord or any other client mod does. Use it at your
own risk.

## Licence

MIT, see [LICENSE](LICENSE). The Feathercord copyright is retained.
