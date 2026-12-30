# Endfeather

A light Discord client for Windows, with the [Endcord](https://endcord.com) client
mod built in. It runs on the WebView2 runtime that ships with Windows, so there is
no bundled Chromium.

Endfeather is a fork of [Feathercord](https://github.com/PointOfPressure/Feathercord).
It keeps Feathercord's small footprint: tray parking, telemetry blocking, an unread
badge, and so on. On top of that it loads Endcord's plugins, themes and settings
panel into Discord.

## Download

Get `Endfeather.exe` from the [website](https://compkrx.github.io/Endfeather/) or the
[latest release](https://github.com/compkrx/Endfeather/releases/latest). It needs the
[.NET 8 Desktop Runtime](https://dotnet.microsoft.com/download/dotnet/8.0). The exe
isn't code-signed, so SmartScreen may ask you to confirm the first time you run it.

To publish a release, push a tag such as `v1.2.0`. The `release` workflow builds the
single-file exe and attaches it with its SHA256SUMS.

## Build

You need Windows 10 or 11 with the WebView2 runtime (it ships with Windows) and the
[.NET 8 SDK](https://dotnet.microsoft.com/download/dotnet/8.0).

```powershell
git clone https://github.com/compkrx/Endfeather
cd Endfeather
dotnet build -c Release
bin\Release\net8.0-windows\Endfeather.exe
```

Each push to `main` also builds in GitHub Actions. The exe is attached to the run as
the `Endfeather` artifact.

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

## Everything else (inherited from Feathercord)

- Closing the window parks the app in the tray. The page and gateway socket stay
  alive, so pings still arrive and reopening is instant. While parked, Chromium's
  memory use is trimmed.
- Requests to Discord's `science`/`metrics` endpoints, Sentry, Nitro upsell promos
  and the contact-upload and friend-suggestion calls get an empty 204 back. You can
  turn this off with `BlockBloat` in `Program.cs`.
- Only one instance runs at a time. Launching the exe again brings up the running
  one.
- You can set it to start with Windows, parked in the tray. This uses an `HKCU` Run
  key, so it needs no admin rights.
- The disk cache is capped at 100 MB. `prefers-reduced-motion` is emulated
  (`ReduceMotion`).
- A renderer that crashes or hangs is reloaded. If the browser process dies, the app
  relaunches.
- The tray icon shows your unread ping count.
- Mic, camera, notification and clipboard permissions are granted without a prompt.
- External links open in your default browser. Discord pop-outs open inside the app.
- The window's size and position are remembered.

## Notes

Running the web client in a custom shell or with a client mod breaks Discord's
Terms of Service, the same as Vencord or any other client mod does. Use it at your
own risk.

## Licence

MIT, see [LICENSE](LICENSE). The Feathercord copyright is retained.
