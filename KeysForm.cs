using System;
using System.Collections.Generic;
using System.Drawing;
using System.Windows.Forms;

namespace Endfeather;

// A small window for setting Endfeather's keys by pressing them, instead of
// editing the settings file. Endfeather's own global keys are switched off while
// it is open, so pressing one here records it instead of triggering it.
sealed class KeysForm : Form
{
    readonly KeyBox _showHide, _mute, _deafen, _ptt;

    public string ShowHide => _showHide.Value;
    public string Mute => _mute.Value;
    public string Deafen => _deafen.Value;
    public string PushToTalk => _ptt.Value;

    public KeysForm(Settings s)
    {
        Text = "Endfeather keys";
        FormBorderStyle = FormBorderStyle.FixedDialog;
        MaximizeBox = MinimizeBox = false;
        StartPosition = FormStartPosition.CenterScreen;
        ShowInTaskbar = true;
        AutoScaleMode = AutoScaleMode.Dpi;
        Font = new Font("Segoe UI", 9.5f);
        Padding = new Padding(14);
        AutoSize = true;
        AutoSizeMode = AutoSizeMode.GrowAndShrink;
        try { Icon = Icon.ExtractAssociatedIcon(Environment.ProcessPath!); } catch { }

        var grid = new TableLayoutPanel
        {
            ColumnCount = 3,
            AutoSize = true,
            Dock = DockStyle.Fill,
        };
        grid.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
        grid.ColumnStyles.Add(new ColumnStyle(SizeType.Absolute, 220));
        grid.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));

        var intro = new Label
        {
            Text = "Click a box and press the key or combination you want. These work from anywhere, even in a game.",
            AutoSize = true,
            MaximumSize = new Size(440, 0),
            Margin = new Padding(0, 0, 0, 10),
        };
        grid.Controls.Add(intro, 0, 0);
        grid.SetColumnSpan(intro, 3);

        _showHide = AddRow(grid, 1, "Show or hide Endfeather", s.ShowHideHotkey);
        _mute = AddRow(grid, 2, "Mute", s.MuteHotkey);
        _deafen = AddRow(grid, 3, "Deafen", s.DeafenHotkey);
        _ptt = AddRow(grid, 4, "Push to talk (hold)", s.PushToTalkKey);

        var note = new Label
        {
            Text = "For push to talk, also pick \"Push to Talk\" in Discord's Voice settings and give it the same key.",
            AutoSize = true,
            MaximumSize = new Size(440, 0),
            ForeColor = SystemColors.GrayText,
            Margin = new Padding(0, 6, 0, 12),
        };
        grid.Controls.Add(note, 0, 5);
        grid.SetColumnSpan(note, 3);

        var buttons = new FlowLayoutPanel
        {
            FlowDirection = FlowDirection.RightToLeft,
            AutoSize = true,
            Dock = DockStyle.Fill,
            Margin = Padding.Empty,
        };
        var cancel = new Button { Text = "Cancel", DialogResult = DialogResult.Cancel, AutoSize = true };
        var save = new Button { Text = "Save", DialogResult = DialogResult.OK, AutoSize = true };
        buttons.Controls.Add(cancel);
        buttons.Controls.Add(save);
        grid.Controls.Add(buttons, 0, 6);
        grid.SetColumnSpan(buttons, 3);

        Controls.Add(grid);
        AcceptButton = save;
        ActiveControl = save;
        CancelButton = cancel;
    }

    static KeyBox AddRow(TableLayoutPanel grid, int row, string label, string value)
    {
        grid.Controls.Add(new Label
        {
            Text = label,
            AutoSize = true,
            Anchor = AnchorStyles.Left,
            Margin = new Padding(0, 6, 12, 6),
        }, 0, row);
        var box = new KeyBox(value) { Dock = DockStyle.Fill, Margin = new Padding(0, 4, 8, 4) };
        grid.Controls.Add(box, 1, row);
        var clear = new Button { Text = "Clear", AutoSize = true, Anchor = AnchorStyles.Left };
        clear.Click += (_, _) => box.Value = "";
        grid.Controls.Add(clear, 2, row);
        return box;
    }

    // The settings-file text for a key press, or null if it's only modifiers so far.
    internal static string? Describe(Keys keyData)
    {
        var code = keyData & Keys.KeyCode;
        if (code is Keys.ControlKey or Keys.ShiftKey or Keys.Menu or Keys.LWin or Keys.RWin or Keys.None)
            return null;
        var text = new Hotkey(code,
            Ctrl: keyData.HasFlag(Keys.Control),
            Alt: keyData.HasFlag(Keys.Alt),
            Shift: keyData.HasFlag(Keys.Shift),
            Win: false).ToString();
        // Only keep what reads back the same way from the settings file.
        return Hotkey.TryParse(text, out var back) && back.ToString() == text ? text : null;
    }

    // A read-only text box that records the next key combination pressed in it.
    sealed class KeyBox : TextBox
    {
        string _value = "";

        public string Value
        {
            get => _value;
            set { _value = value; Text = value.Length == 0 ? "None" : value; }
        }

        public KeyBox(string value)
        {
            ReadOnly = true;
            BackColor = SystemColors.Window;
            Cursor = Cursors.Hand;
            ShortcutsEnabled = false;
            Value = Hotkey.TryParse(value, out var k) ? k.ToString() : "";
            GotFocus += (_, _) => { if (_value.Length == 0) Text = "Press a key…"; SelectionLength = 0; };
            LostFocus += (_, _) => Value = _value;
        }

        // Tab, Enter and Escape would otherwise move focus or close the window
        // before we see them. Let Tab and Escape keep doing that; record the rest.
        protected override bool IsInputKey(Keys keyData) =>
            (keyData & Keys.KeyCode) is not (Keys.Tab or Keys.Escape) || base.IsInputKey(keyData);

        protected override bool ProcessCmdKey(ref Message msg, Keys keyData)
        {
            // Alt combinations and F10 arrive as system keys; take them here.
            if (msg.Msg is 0x104 /* WM_SYSKEYDOWN */ && Record(keyData)) return true;
            return base.ProcessCmdKey(ref msg, keyData);
        }

        protected override void OnKeyDown(KeyEventArgs e)
        {
            e.SuppressKeyPress = true;
            e.Handled = true;
            if (e.KeyCode is Keys.Back or Keys.Delete && e.Modifiers == Keys.None) { Value = ""; return; }
            if (!Record(e.KeyData))
            {
                // Only modifiers held so far: show them while waiting for the key.
                Text = (e.Control ? "Ctrl+" : "") + (e.Alt ? "Alt+" : "") + (e.Shift ? "Shift+" : "") + "…";
            }
        }

        protected override void OnKeyUp(KeyEventArgs e)
        {
            if (e.Modifiers == Keys.None) Value = _value;
            base.OnKeyUp(e);
        }

        bool Record(Keys keyData)
        {
            if (Describe(keyData) is not { } text) return false;
            Value = text;
            return true;
        }
    }
}
