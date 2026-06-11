# Feathercord

The absolute-lightest Discord client for Windows: a thin native window over the
**shared WebView2 runtime already installed on Windows**. No bundled Chromium
(unlike Electron / official Discord / Vesktop), so the app itself is ~1.6 MB on
disk and the wrapper process sits around ~45 MB RAM. It loads the real,
unmodified Discord web client, so chat, voice, video, screenshare, and
notifications work out of the box.

**Deliberately excluded:** Rich Presence and push-to-talk. Not built, not stubbed.
If you need those, you want Vesktop or the official client — Feathercord's whole
point is doing less.

## Why it's fast

Discord's web app on Chromium renders the same everywhere — a wrapper can't make
React faster. What a wrapper *can* do is eliminate everything around it:

- **Tray warm-start:** closing the window parks Feathercord in the system tray
  instead of quitting, so the web app stays warm in RAM and reopening is instant —
  no reload, no cold start. Pings still arrive while parked. Quit fully from the
  tray menu, which frees the renderer's RAM.
- **Single instance:** launching the exe while it's already running (or parked)
  never cold-starts a duplicate — the second launch tells the live instance to
  show itself and exits.
- **Low-memory parking:** while parked, Chromium is told to trim its heaps
  (`MemoryUsageTargetLevel.Low`), reclaiming most of the renderer's RAM. The page
  and gateway websocket stay alive (pings still arrive); the full memory budget
  returns the moment you reopen.
- **Start with Windows:** tray-menu toggle. When on, Feathercord launches at
  login already parked in the tray (per-user `HKCU` Run key, no admin), so the
  warm instance always exists and you never see a cold start.
- **Overlapped cold start:** the WebView2 environment spins up in parallel with
  window creation, not after it.
- **Reduced motion:** emulates `prefers-reduced-motion: reduce`, so Discord drops
  most animations — smoother scrolling and typing on weak/integrated GPUs. Set
  `ReduceMotion = false` in `Program.cs` for the full animated UI.
- **100 MB cache cap** (`--disk-cache-size`): fast loads, but the profile can
  never balloon into multi-GB cruft like a long-lived Electron profile.
- **Crash recovery:** a renderer that dies or hangs (e.g. OOM while parked for
  days) auto-reloads instead of leaving a dead grey pane; if the whole browser
  process exits, the app relaunches itself in the state it was in.

## Quality of life

- **Unread-ping tray badge:** the tray icon gains a red counter when you have
  pings — works while parked, by mirroring Discord's own page title
  (`(3) Discord | …`). No API tricks, fully vanilla.
- **Clear cache (keeps login):** tray-menu item that wipes the HTTP/CacheStorage
  caches and reloads. Cookies, localStorage, and IndexedDB (where your login
  lives) are untouched, so you stay signed in.
- Auto-grants mic / camera / notification / clipboard permissions (no popups).
- External links open in your default browser; Discord pop-outs open in-app.
- Window size/position remembered between launches.

## Privacy de-bloat

Requests to Discord's `science` / `metrics` analytics endpoints, `sentry` crash
reporting, Nitro upsell promos, and the "find your friends" contact-upload /
friend-suggestion calls are answered locally with an empty 204, so they never
leave your machine. This is a privacy win, not a speed one (these calls are
lazy / fire-and-forget). Toggle with `BlockBloat` in `Program.cs`; edit
`BlockPatterns` to add or remove endpoints. Quests are **not** blocked by
default — a commented pattern and the `HideQuests` toggle are there if you want
them gone.

## Install / build

Requirements: Windows 10/11 with the WebView2 runtime (preinstalled on
practically every machine) and the [.NET 8 Desktop runtime](https://dotnet.microsoft.com/download/dotnet/8.0).

```powershell
git clone https://github.com/PointOfPressure/Feathercord
cd Feathercord
dotnet build -c Release
bin\Release\net8.0-windows\Feathercord.exe
```

First launch shows the Discord login; your session persists at
`%LocalAppData%\Feathercord`.

## What it intentionally does NOT do

- No Rich Presence (game status), no global push-to-talk hotkey.
- No Krisp noise suppression (that's the official client's native module; web
  voice has none).
- No plugins, no themes, no client mods. The page is Discord's unmodified web
  app — the only optional CSS injection is the one-selector Quests hide, off by
  default.

## Notes

- Loading the web client in a custom shell is the same ToS gray area Vesktop
  occupies; Feathercord loads Discord's unmodified web app with nothing injected.
  Use at your own discretion.
- Everything lives in one file: `Program.cs` (~500 lines). Read it before you
  trust it — that's the point of it being small.

## License

MIT — see [LICENSE](LICENSE).
