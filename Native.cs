using System;

using System.Drawing;
using System.Runtime.InteropServices;
using System.Windows.Forms;

namespace Endfeather;

// Win32 bits WinForms doesn't wrap: global hotkeys, a low-level keyboard hook for
// push-to-talk, taskbar flashing and the taskbar overlay badge.
static class Native
{
    // ---- global hotkey ----

    public const int WM_HOTKEY = 0x0312;
    const uint MOD_ALT = 0x1, MOD_CONTROL = 0x2, MOD_SHIFT = 0x4, MOD_WIN = 0x8, MOD_NOREPEAT = 0x4000;

    [DllImport("user32.dll", SetLastError = true)]
    static extern bool RegisterHotKey(IntPtr hWnd, int id, uint fsModifiers, uint vk);

    [DllImport("user32.dll")]
    static extern bool UnregisterHotKey(IntPtr hWnd, int id);

    public static bool TryRegisterHotkey(IntPtr hwnd, int id, Hotkey key)
    {
        uint mods = MOD_NOREPEAT;
        if (key.Ctrl) mods |= MOD_CONTROL;
        if (key.Alt) mods |= MOD_ALT;
        if (key.Shift) mods |= MOD_SHIFT;
        if (key.Win) mods |= MOD_WIN;
        return RegisterHotKey(hwnd, id, mods, (uint)key.Key);
    }

    public static void UnregisterHotkey(IntPtr hwnd, int id) => UnregisterHotKey(hwnd, id);

    // ---- low-level keyboard hook (push-to-talk) ----

    const int WH_KEYBOARD_LL = 13;
    const int WM_KEYDOWN = 0x100, WM_KEYUP = 0x101, WM_SYSKEYDOWN = 0x104, WM_SYSKEYUP = 0x105;

    delegate IntPtr LowLevelKeyboardProc(int nCode, IntPtr wParam, IntPtr lParam);

    [StructLayout(LayoutKind.Sequential)]
    struct KBDLLHOOKSTRUCT { public uint vkCode, scanCode, flags, time; public IntPtr extra; }

    [DllImport("user32.dll", SetLastError = true)]
    static extern IntPtr SetWindowsHookEx(int idHook, LowLevelKeyboardProc fn, IntPtr hMod, uint threadId);

    [DllImport("user32.dll")]
    static extern bool UnhookWindowsHookEx(IntPtr hhk);

    [DllImport("user32.dll")]
    static extern IntPtr CallNextHookEx(IntPtr hhk, int nCode, IntPtr wParam, IntPtr lParam);

    [DllImport("kernel32.dll")]
    static extern IntPtr GetModuleHandle(string? name);

    [DllImport("user32.dll")]
    public static extern IntPtr GetForegroundWindow();

    // Watches one key system-wide and reports press and release. It never swallows
    // the key, and it ignores every other key: it does not record typing.
    public sealed class KeyWatcher : IDisposable
    {
        readonly Hotkey _key;
        readonly Action<bool> _onChange; // true = pressed, false = released
        readonly LowLevelKeyboardProc _proc; // held so the GC doesn't collect the callback
        IntPtr _hook;
        bool _down;

        public KeyWatcher(Hotkey key, Action<bool> onChange)
        {
            _key = key;
            _onChange = onChange;
            _proc = HookProc;
            _hook = SetWindowsHookEx(WH_KEYBOARD_LL, _proc, GetModuleHandle(null), 0);
        }

        public bool IsActive => _hook != IntPtr.Zero;

        IntPtr HookProc(int nCode, IntPtr wParam, IntPtr lParam)
        {
            if (nCode >= 0)
            {
                var info = Marshal.PtrToStructure<KBDLLHOOKSTRUCT>(lParam);
                if ((Keys)info.vkCode == _key.Key)
                {
                    int msg = (int)wParam;
                    bool down = msg is WM_KEYDOWN or WM_SYSKEYDOWN;
                    bool up = msg is WM_KEYUP or WM_SYSKEYUP;
                    if (down && !_down && ModifiersHeld()) { _down = true; _onChange(true); }
                    else if (up && _down) { _down = false; _onChange(false); }
                }
            }
            return CallNextHookEx(_hook, nCode, wParam, lParam);
        }

        bool ModifiersHeld()
        {
            var m = Control.ModifierKeys;
            return (!_key.Ctrl || m.HasFlag(Keys.Control))
                && (!_key.Alt || m.HasFlag(Keys.Alt))
                && (!_key.Shift || m.HasFlag(Keys.Shift));
        }

        public void Dispose()
        {
            if (_hook != IntPtr.Zero) UnhookWindowsHookEx(_hook);
            _hook = IntPtr.Zero;
        }
    }

    // ---- taskbar flash ----

    [StructLayout(LayoutKind.Sequential)]
    struct FLASHWINFO { public uint cbSize; public IntPtr hwnd; public uint dwFlags, uCount, dwTimeout; }

    [DllImport("user32.dll")]
    static extern bool FlashWindowEx(ref FLASHWINFO info);

    // Flashes the taskbar button until the window comes to the foreground.
    public static void FlashTaskbar(IntPtr hwnd)
    {
        const uint FLASHW_TRAY = 0x2, FLASHW_TIMERNOFG = 0xC;
        var fi = new FLASHWINFO
        {
            cbSize = (uint)Marshal.SizeOf<FLASHWINFO>(),
            hwnd = hwnd,
            dwFlags = FLASHW_TRAY | FLASHW_TIMERNOFG,
            uCount = 3,
        };
        FlashWindowEx(ref fi);
    }

    // ---- taskbar overlay badge ----

    [ComImport, Guid("ea1afb91-9e28-4b86-90e9-9e9f8a5eefaf"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface ITaskbarList3
    {
        // ITaskbarList
        void HrInit();
        void AddTab(IntPtr hwnd);
        void DeleteTab(IntPtr hwnd);
        void ActivateTab(IntPtr hwnd);
        void SetActiveAlt(IntPtr hwnd);
        // ITaskbarList2
        void MarkFullscreenWindow(IntPtr hwnd, [MarshalAs(UnmanagedType.Bool)] bool fullscreen);
        // ITaskbarList3
        void SetProgressValue(IntPtr hwnd, ulong completed, ulong total);
        void SetProgressState(IntPtr hwnd, int flags);
        void RegisterTab(IntPtr tab, IntPtr main);
        void UnregisterTab(IntPtr tab);
        void SetTabOrder(IntPtr tab, IntPtr insertBefore);
        void SetTabActive(IntPtr tab, IntPtr main, uint reserved);
        void ThumbBarAddButtons(IntPtr hwnd, uint count, IntPtr buttons);
        void ThumbBarUpdateButtons(IntPtr hwnd, uint count, IntPtr buttons);
        void ThumbBarSetImageList(IntPtr hwnd, IntPtr imageList);
        void SetOverlayIcon(IntPtr hwnd, IntPtr icon, [MarshalAs(UnmanagedType.LPWStr)] string? description);
        void SetThumbnailTooltip(IntPtr hwnd, [MarshalAs(UnmanagedType.LPWStr)] string? tip);
        void SetThumbnailClip(IntPtr hwnd, IntPtr clip);
    }

    [ComImport, Guid("56FDF344-FD6D-11d0-958A-006097C9A090"), ClassInterface(ClassInterfaceType.None)]
    class TaskbarListClass { }

    static ITaskbarList3? _taskbar;

    // Shows a small count on the taskbar button, or clears it with icon = null.
    public static void SetOverlay(IntPtr hwnd, Icon? icon, string? description)
    {
        try
        {
            if (_taskbar == null)
            {
                _taskbar = (ITaskbarList3)new TaskbarListClass();
                _taskbar.HrInit();
            }
            _taskbar.SetOverlayIcon(hwnd, icon?.Handle ?? IntPtr.Zero, description);
        }
        catch { /* explorer not running or no taskbar button yet */ }
    }
}

// A key plus modifiers, parsed from text such as "Ctrl+Alt+Shift+D" or "F13".
readonly record struct Hotkey(Keys Key, bool Ctrl, bool Alt, bool Shift, bool Win)
{
    public static bool TryParse(string? text, out Hotkey hotkey)
    {
        hotkey = default;
        if (string.IsNullOrWhiteSpace(text)) return false;

        bool ctrl = false, alt = false, shift = false, win = false;
        Keys key = Keys.None;
        // Split on '+', but let a trailing '+' be the key itself ("Ctrl++").
        var parts = text.Trim().EndsWith("++")
            ? (text.Trim()[..^2] + "+Oemplus").Split('+')
            : text.Split('+');
        foreach (var raw in parts)
        {
            var p = raw.Trim();
            if (p.Length == 0) return false;
            switch (p.ToLowerInvariant())
            {
                case "ctrl": case "control": ctrl = true; continue;
                case "alt": alt = true; continue;
                case "shift": shift = true; continue;
                case "win": case "windows": case "meta": win = true; continue;
            }
            if (key != Keys.None) return false; // two non-modifier keys
            key = ParseKey(p);
            if (key == Keys.None) return false;
        }
        if (key == Keys.None) return false;
        hotkey = new Hotkey(key, ctrl, alt, shift, win);
        return true;
    }

    static Keys ParseKey(string p)
    {
        switch (p)
        {
            case "`": case "~": return Keys.Oemtilde;
            case "-": return Keys.OemMinus;
            case "=": return Keys.Oemplus;
            case "[": return Keys.OemOpenBrackets;
            case "]": return Keys.OemCloseBrackets;
            case ";": return Keys.OemSemicolon;
            case "'": return Keys.OemQuotes;
            case ",": return Keys.Oemcomma;
            case ".": return Keys.OemPeriod;
            case "/": return Keys.OemQuestion;
            case "\\": return Keys.OemBackslash;
        }
        if (p.Length == 1 && char.IsDigit(p[0])) return Keys.D0 + (p[0] - '0');
        if (p.Equals("space", StringComparison.OrdinalIgnoreCase)) return Keys.Space;
        if (p.Equals("esc", StringComparison.OrdinalIgnoreCase)) return Keys.Escape;
        if (Enum.TryParse<Keys>(p, ignoreCase: true, out var k) && !IsModifier(k) && Enum.IsDefined(k)) return k;
        return Keys.None;
    }

    static bool IsModifier(Keys k) => k is Keys.Control or Keys.ControlKey or Keys.LControlKey or Keys.RControlKey
        or Keys.Shift or Keys.ShiftKey or Keys.LShiftKey or Keys.RShiftKey
        or Keys.Alt or Keys.Menu or Keys.LMenu or Keys.RMenu or Keys.LWin or Keys.RWin or Keys.Modifiers;

    public override string ToString() =>
        (Ctrl ? "Ctrl+" : "") + (Alt ? "Alt+" : "") + (Shift ? "Shift+" : "") + (Win ? "Win+" : "") + KeyName(Key);

    // How a key is written: the symbol on it where ParseKey reads that back.
    static string KeyName(Keys k) => k switch
    {
        >= Keys.D0 and <= Keys.D9 => ((char)('0' + (k - Keys.D0))).ToString(),
        Keys.Oemtilde => "`",
        Keys.OemMinus => "-",
        Keys.Oemplus => "=",
        Keys.OemOpenBrackets => "[",
        Keys.OemCloseBrackets => "]",
        Keys.OemSemicolon => ";",
        Keys.OemQuotes => "'",
        Keys.Oemcomma => ",",
        Keys.OemPeriod => ".",
        Keys.OemQuestion => "/",
        Keys.OemBackslash => "\\",
        Keys.Escape => "Esc",
        Keys.Next => "PageDown",
        Keys.Prior => "PageUp",
        Keys.Capital => "CapsLock",
        _ => k.ToString(),
    };

    // The DOM KeyboardEvent "key" and "code" for this key, for synthetic key events.
    public (string key, string code) DomNames()
    {
        var k = Key;
        if (k is >= Keys.A and <= Keys.Z) { var c = (char)('a' + (k - Keys.A)); return (c.ToString(), "Key" + char.ToUpperInvariant(c)); }
        if (k is >= Keys.D0 and <= Keys.D9) { var d = (char)('0' + (k - Keys.D0)); return (d.ToString(), "Digit" + d); }
        if (k is >= Keys.F1 and <= Keys.F24) { var f = "F" + (k - Keys.F1 + 1); return (f, f); }
        if (k is >= Keys.NumPad0 and <= Keys.NumPad9) { var n = (char)('0' + (k - Keys.NumPad0)); return (n.ToString(), "Numpad" + n); }
        return k switch
        {
            Keys.Oemtilde => ("`", "Backquote"),
            Keys.OemMinus => ("-", "Minus"),
            Keys.Oemplus => ("=", "Equal"),
            Keys.OemOpenBrackets => ("[", "BracketLeft"),
            Keys.OemCloseBrackets => ("]", "BracketRight"),
            Keys.OemSemicolon => (";", "Semicolon"),
            Keys.OemQuotes => ("'", "Quote"),
            Keys.Oemcomma => (",", "Comma"),
            Keys.OemPeriod => (".", "Period"),
            Keys.OemQuestion => ("/", "Slash"),
            Keys.OemBackslash or Keys.OemPipe => ("\\", "Backslash"),
            Keys.Space => (" ", "Space"),
            Keys.CapsLock => ("CapsLock", "CapsLock"),
            Keys.Tab => ("Tab", "Tab"),
            Keys.Insert => ("Insert", "Insert"),
            Keys.Delete => ("Delete", "Delete"),
            Keys.Home => ("Home", "Home"),
            Keys.End => ("End", "End"),
            Keys.PageUp => ("PageUp", "PageUp"),
            Keys.PageDown => ("PageDown", "PageDown"),
            Keys.Pause => ("Pause", "Pause"),
            Keys.Scroll => ("ScrollLock", "ScrollLock"),
            _ => ("Unidentified", ""),
        };
    }
}
