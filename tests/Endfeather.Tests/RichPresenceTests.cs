using System.Text.Json;
using System.Text.Json.Nodes;
using Xunit;

namespace Endfeather.Tests;

public class GameDetectorTests
{
    static GameDetector.Index Build(string json)
    {
        using var doc = JsonDocument.Parse(json);
        return GameDetector.BuildIndex(doc.RootElement);
    }

    const string List = """
    [
      {"id":"1","name":"Overwatch","executables":[{"os":"win32","name":"overwatch.exe","is_launcher":false}]},
      {"id":"2","name":"World of Warcraft","executables":[{"os":"win32","name":"_retail_/wow.exe"},{"os":"darwin","name":"wow.app"}]},
      {"id":"3","name":"Indie A","executables":[{"os":"win32","name":"game.exe"}]},
      {"id":"4","name":"Indie B","executables":[{"os":"win32","name":"game.exe"}]},
      {"id":"5","name":"Some Launcher","executables":[{"os":"win32","name":"launch.exe","is_launcher":true}]},
      {"id":"6","name":"Pathy","executables":[{"os":"win32","name":"Pathy\\Bin\\Pathy.EXE"}]},
      {"id":"7","name":"No exes"}
    ]
    """;

    [Theory]
    [InlineData(@"C:\Games\Overwatch\_retail_\Overwatch.exe", "1")]
    [InlineData(@"D:\WoW\_retail_\Wow.exe", "2")]
    [InlineData(@"C:\Steam\steamapps\common\Pathy\bin\pathy.exe", "6")]
    public void Matches(string path, string id) => Assert.Equal(id, GameDetector.Match(path, Build(List))?.Id);

    [Theory]
    [InlineData(@"D:\WoW\_classic_\Wow.exe")]     // suffix doesn't fit
    [InlineData(@"C:\Indie\game.exe")]             // ambiguous bare name, dropped
    [InlineData(@"C:\Launchers\launch.exe")]       // launcher, skipped
    [InlineData(@"C:\Other\notoverwatch.exe")]
    [InlineData(@"C:\Other\pathy.exe")]            // needs pathy\bin\ before it
    public void DoesNotMatch(string path) => Assert.Null(GameDetector.Match(path, Build(List)));

    [Fact]
    public void CountsAppsWithWindowsGameExes() => Assert.Equal(5, Build(List).AppCount); // 5 is launcher-only
}

public class RpcBridgeTests
{
    [Fact]
    public void ConvertsButtonsAndSecondTimestamps()
    {
        var input = JsonNode.Parse("""
        {"details":"d","timestamps":{"start":1700000000},"instance":true,
         "buttons":[{"label":"Site","url":"https://example.com"}]}
        """)!.AsObject();
        var a = RpcBridge.BuildActivity(input, "123")!;
        Assert.Equal("123", a["application_id"]!.GetValue<string>());
        Assert.Equal(1700000000000L, a["timestamps"]!["start"]!.GetValue<long>());
        Assert.Equal("Site", a["buttons"]![0]!.GetValue<string>());
        Assert.Equal("https://example.com", a["metadata"]!["button_urls"]![0]!.GetValue<string>());
        Assert.Equal(1, a["flags"]!.GetValue<int>());
        Assert.Null(a["instance"]);
    }

    [Fact]
    public void KeepsMillisecondTimestamps()
    {
        var a = RpcBridge.BuildActivity(JsonNode.Parse("""{"timestamps":{"end":1700000000123}}""")!.AsObject(), "1")!;
        Assert.Equal(1700000000123L, a["timestamps"]!["end"]!.GetValue<long>());
    }

    [Fact]
    public void NullClears() => Assert.Null(RpcBridge.BuildActivity(null, "1"));

    [Theory]
    [InlineData("https://discord.com", true)]
    [InlineData("https://canary.discord.com/", true)]
    [InlineData("https://evil.example", false)]
    [InlineData("https://discord.com.evil.example", false)]
    [InlineData("null", false)]
    [InlineData(null, false)]
    public void Origins(string? origin, bool ok) => Assert.Equal(ok, RpcBridge.IsAllowedOrigin(origin));
}
