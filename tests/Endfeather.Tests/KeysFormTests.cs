using System.Windows.Forms;
using Endfeather;
using Xunit;

public class KeysFormTests
{
    [Theory]
    [InlineData(Keys.F14, "F14")]
    [InlineData(Keys.M | Keys.Control | Keys.Alt, "Ctrl+Alt+M")]
    [InlineData(Keys.D | Keys.Control | Keys.Alt | Keys.Shift, "Ctrl+Alt+Shift+D")]
    [InlineData(Keys.D5 | Keys.Shift, "Shift+5")]
    [InlineData(Keys.Oemtilde, "`")]
    [InlineData(Keys.OemMinus | Keys.Control, "Ctrl+-")]
    [InlineData(Keys.PageDown, "PageDown")]
    [InlineData(Keys.Escape | Keys.Alt, "Alt+Esc")]
    [InlineData(Keys.XButton1, "XButton1")]
    public void DescribesKeys(Keys pressed, string expected) => Assert.Equal(expected, KeysForm.Describe(pressed));

    [Theory]
    [InlineData(Keys.ControlKey | Keys.Control)]
    [InlineData(Keys.ShiftKey | Keys.Shift)]
    [InlineData(Keys.Menu | Keys.Alt)]
    [InlineData(Keys.None)]
    public void ModifiersAloneAreNotAKey(Keys pressed) => Assert.Null(KeysForm.Describe(pressed));

    [Fact]
    public void DescribedKeysParseBack()
    {
        foreach (var k in new[] { Keys.F1, Keys.F24, Keys.A, Keys.D0, Keys.NumPad7, Keys.Space, Keys.OemMinus, Keys.Pause, Keys.Oemtilde, Keys.OemBackslash, Keys.PageUp, Keys.CapsLock, Keys.Escape })
            if (KeysForm.Describe(k | Keys.Control) is { } text)
                Assert.True(Hotkey.TryParse(text, out var h) && h.Key == k && h.Ctrl, text);
    }
}
