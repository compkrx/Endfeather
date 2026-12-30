using System;
using System.Windows.Forms;
using Xunit;

namespace Endfeather.Tests;

public class Sha256SumsTests
{
    const string Hash = "300e01e7cee49eafe59ea9f5c0b6bd60d82b3b101dd025aa43a3a2c1c006b58d";

    [Fact]
    public void FindsTextModeEntry() =>
        Assert.Equal(Hash, Util.FindSha256($"{Hash}  EndcordWeb.zip\n", "EndcordWeb.zip"));

    [Fact]
    public void FindsBinaryModeEntryAmongOthers()
    {
        var sums = $"0002ae6fa64d3881b0c68fd91185de2e2240f29210aa4195beab3d1a9576dd66  EndcordInstaller.exe\r\n{Hash.ToUpperInvariant()} *EndcordWeb.zip\r\n";
        Assert.Equal(Hash, Util.FindSha256(sums, "EndcordWeb.zip"));
    }

    [Fact]
    public void IgnoresSimilarNames() =>
        Assert.Null(Util.FindSha256($"{Hash}  EndcordWeb.zip.sig\n", "EndcordWeb.zip"));

    [Fact]
    public void RejectsMalformedHash() =>
        Assert.Null(Util.FindSha256("nothex  EndcordWeb.zip\n", "EndcordWeb.zip"));
}

public class TagAndVersionTests
{
    [Theory]
    [InlineData("v4.1.3", true)]
    [InlineData("devbuild", true)]
    [InlineData("..", false)]
    [InlineData("../evil", false)]
    [InlineData("a\\b", false)]
    [InlineData("", false)]
    [InlineData(null, false)]
    public void SafeTags(string? tag, bool safe) => Assert.Equal(safe, Util.IsSafeTag(tag));

    [Theory]
    [InlineData("v1.2.0", "1.1.0", true)]
    [InlineData("v1.2", "1.2.0", false)]
    [InlineData("1.10.0", "1.9.9", true)]
    [InlineData("v1.2.0-beta", "1.2.0", false)]
    [InlineData("v1.1.0", "1.2.0", false)]
    [InlineData("devbuild", "1.0.0", false)]
    public void Newer(string remote, string current, bool newer) =>
        Assert.Equal(newer, Util.IsNewer(remote, Version.Parse(current)));

    [Fact]
    public void CurrentVersionMatchesProject() =>
        Assert.True(AppUpdater.CurrentVersion >= new Version(1, 2, 0));
}

public class HotkeyTests
{
    [Fact]
    public void ParsesModifiersAndLetter()
    {
        Assert.True(Hotkey.TryParse("Ctrl+Alt+Shift+D", out var k));
        Assert.Equal(new Hotkey(Keys.D, true, true, true, false), k);
    }

    [Theory]
    [InlineData("F13", Keys.F13)]
    [InlineData("capslock", Keys.CapsLock)]
    [InlineData("`", Keys.Oemtilde)]
    [InlineData("5", Keys.D5)]
    [InlineData("Space", Keys.Space)]
    public void ParsesSingleKeys(string text, Keys key)
    {
        Assert.True(Hotkey.TryParse(text, out var k));
        Assert.Equal(key, k.Key);
        Assert.False(k.Ctrl || k.Alt || k.Shift || k.Win);
    }

    [Theory]
    [InlineData("")]
    [InlineData("Ctrl+Alt")]
    [InlineData("Ctrl+A+B")]
    [InlineData("NotAKey")]
    [InlineData("Ctrl+")]
    public void RejectsBadInput(string text) => Assert.False(Hotkey.TryParse(text, out _));

    [Fact]
    public void CtrlPlusPlus()
    {
        Assert.True(Hotkey.TryParse("Ctrl++", out var k));
        Assert.Equal(Keys.Oemplus, k.Key);
        Assert.True(k.Ctrl);
    }

    [Theory]
    [InlineData(Keys.D, "d", "KeyD")]
    [InlineData(Keys.F13, "F13", "F13")]
    [InlineData(Keys.Oemtilde, "`", "Backquote")]
    [InlineData(Keys.D7, "7", "Digit7")]
    public void DomNames(Keys key, string domKey, string code) =>
        Assert.Equal((domKey, code), new Hotkey(key, false, false, false, false).DomNames());
}

public class TitleAndHostTests
{
    [Theory]
    [InlineData("(3) Discord | #general", 3)]
    [InlineData("(120) Discord", 120)]
    [InlineData("Discord", 0)]
    [InlineData("• Discord | (3)", 0)]
    [InlineData(null, 0)]
    public void PingCount(string? title, int n) => Assert.Equal(n, MainForm.PingCount(title));

    [Theory]
    [InlineData("https://discord.com/channels/@me", true)]
    [InlineData("https://ptb.discord.com/app", true)]
    [InlineData("https://cdn.discordapp.com/x.png", true)]
    [InlineData("https://discord.com.evil.example/", false)]
    [InlineData("https://notdiscord.com/", false)]
    [InlineData("https://example.com/?discord.com", false)]
    public void DiscordHosts(string url, bool expected) => Assert.Equal(expected, MainForm.IsDiscordHost(url));
}

public class CrashGuardTests
{
    static readonly DateTime Now = new(2026, 12, 30, 12, 0, 0, DateTimeKind.Utc);

    [Fact]
    public void RestartsWithNoHistory() => Assert.True(Endfeather.CrashGuard.ShouldRestart(Array.Empty<DateTime>(), Now));

    [Fact]
    public void RestartsAfterTwoRecentCrashes() =>
        Assert.True(Endfeather.CrashGuard.ShouldRestart(new[] { Now.AddMinutes(-1), Now.AddMinutes(-2) }, Now));

    [Fact]
    public void StopsAfterThreeRecentCrashes() =>
        Assert.False(Endfeather.CrashGuard.ShouldRestart(new[] { Now.AddSeconds(-10), Now.AddMinutes(-1), Now.AddMinutes(-4) }, Now));

    [Fact]
    public void OldCrashesDontCount() =>
        Assert.True(Endfeather.CrashGuard.ShouldRestart(new[] { Now.AddMinutes(-6), Now.AddMinutes(-10), Now.AddHours(-1) }, Now));

    [Fact]
    public void FileRoundTripStopsOnFourthCrash()
    {
        var f = System.IO.Path.GetTempFileName();
        try
        {
            Assert.True(Endfeather.CrashGuard.RecordAndCheck(f, Now));
            Assert.True(Endfeather.CrashGuard.RecordAndCheck(f, Now.AddSeconds(5)));
            Assert.True(Endfeather.CrashGuard.RecordAndCheck(f, Now.AddSeconds(10)));
            Assert.False(Endfeather.CrashGuard.RecordAndCheck(f, Now.AddSeconds(15)));
            // Ten minutes on, the old ones have aged out.
            Assert.True(Endfeather.CrashGuard.RecordAndCheck(f, Now.AddMinutes(10)));
        }
        finally { System.IO.File.Delete(f); }
    }
}
