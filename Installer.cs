using System;
using System.Diagnostics;
using System.IO;
using System.Windows.Forms;
using Microsoft.Win32;

namespace Endfeather;

// Per-user install, no admin: copies the exe to %LocalAppData%\Programs\Endfeather,
// adds a Start menu shortcut and an entry in Settings > Apps so it can be
// uninstalled the usual way. Running the downloaded exe without installing works too.
static class Installer
{
    const string UninstallKeyPath = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\Endfeather";
    const string RunKeyPath = @"Software\Microsoft\Windows\CurrentVersion\Run";

    public static string InstallDir => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Programs", "Endfeather");
    public static string InstalledExe => Path.Combine(InstallDir, "Endfeather.exe");
    static string ShortcutPath => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.Programs), "Endfeather.lnk");

    public static bool IsInstalled => File.Exists(InstalledExe) && File.Exists(ShortcutPath);

    public static bool RunningInstalledCopy =>
        string.Equals(Path.GetFullPath(Environment.ProcessPath ?? ""), Path.GetFullPath(InstalledExe),
            StringComparison.OrdinalIgnoreCase);

    // Installs this exe. Returns true if the caller should quit so the installed copy
    // (started here) takes over.
    public static bool Install()
    {
        var current = Environment.ProcessPath ?? throw new InvalidOperationException("Unknown exe path.");
        Directory.CreateDirectory(InstallDir);
        bool moving = !RunningInstalledCopy;
        if (moving) File.Copy(current, InstalledExe, overwrite: true);

        CreateShortcut(ShortcutPath, InstalledExe);

        using (var k = Registry.CurrentUser.CreateSubKey(UninstallKeyPath))
        {
            k.SetValue("DisplayName", "Endfeather");
            k.SetValue("DisplayVersion", AppUpdater.CurrentVersionText);
            k.SetValue("Publisher", "Endfeather contributors");
            k.SetValue("DisplayIcon", $"\"{InstalledExe}\"");
            k.SetValue("InstallLocation", InstallDir);
            k.SetValue("UninstallString", $"\"{InstalledExe}\" --uninstall");
            k.SetValue("QuietUninstallString", $"\"{InstalledExe}\" --uninstall --quiet");
            k.SetValue("URLInfoAbout", MainForm.Website);
            k.SetValue("NoModify", 1, RegistryValueKind.DWord);
            k.SetValue("NoRepair", 1, RegistryValueKind.DWord);
            k.SetValue("EstimatedSize", (int)(new FileInfo(InstalledExe).Length / 1024), RegistryValueKind.DWord);
        }

        // Point Start with Windows at the installed copy if it was on.
        using (var run = Registry.CurrentUser.OpenSubKey(RunKeyPath, writable: true))
        {
            if (run?.GetValue(MainForm.AppName) != null)
                run.SetValue(MainForm.AppName, $"\"{InstalledExe}\" --tray");
        }

        if (moving) AppUpdater.RelaunchAfterExit(InstalledExe, "");
        return moving;
    }

    // Keeps the Apps list's version in step after a self-update.
    public static void RefreshVersion()
    {
        if (!RunningInstalledCopy) return;
        try
        {
            using var k = Registry.CurrentUser.OpenSubKey(UninstallKeyPath, writable: true);
            k?.SetValue("DisplayVersion", AppUpdater.CurrentVersionText);
            k?.SetValue("URLInfoAbout", MainForm.Website); // the site moves if the GitHub owner is renamed
        }
        catch { }
    }

    // Runs for "Endfeather.exe --uninstall", from Settings > Apps or the tray.
    // quiet: no prompts, and your login and settings are kept unless purge is set.
    public static void Uninstall(bool otherInstanceRunning, bool quiet = false, bool purge = false)
    {
        if (otherInstanceRunning && quiet) return;
        if (otherInstanceRunning)
        {
            MessageBox.Show("Quit Endfeather from its tray icon first, then uninstall again.",
                "Uninstall Endfeather", MessageBoxButtons.OK, MessageBoxIcon.Information);
            return;
        }
        if (!quiet && MessageBox.Show("Remove Endfeather from this PC?", "Uninstall Endfeather",
                MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes)
            return;
        bool wipeData = quiet ? purge : MessageBox.Show(
            "Also delete your Discord login, settings and the Endcord download?\n\n" +
            "Choose No to keep them in case you reinstall.",
            "Uninstall Endfeather", MessageBoxButtons.YesNo, MessageBoxIcon.Question) == DialogResult.Yes;

        try { File.Delete(ShortcutPath); } catch { }
        try { Registry.CurrentUser.DeleteSubKeyTree(UninstallKeyPath, throwOnMissingSubKey: false); } catch { }
        try
        {
            using var run = Registry.CurrentUser.OpenSubKey(RunKeyPath, writable: true);
            run?.DeleteValue(MainForm.AppName, throwOnMissingValue: false);
        }
        catch { }

        // This exe can't delete its own folder while running: hand it to cmd, delayed.
        var cmd = $"timeout /t 2 /nobreak >nul & rmdir /s /q \"{InstallDir}\"";
        if (wipeData) cmd += $" & rmdir /s /q \"{MainForm.DataDir}\"";
        try
        {
            Process.Start(new ProcessStartInfo("cmd.exe", "/c " + cmd)
            { CreateNoWindow = true, UseShellExecute = false, WorkingDirectory = Path.GetTempPath() });
        }
        catch { }

        if (!quiet)
            MessageBox.Show("Endfeather has been removed.", "Uninstall Endfeather",
                MessageBoxButtons.OK, MessageBoxIcon.Information);
    }

    static void CreateShortcut(string lnk, string target)
    {
        var shellType = Type.GetTypeFromProgID("WScript.Shell")
            ?? throw new InvalidOperationException("Windows Script Host is unavailable.");
        dynamic shell = Activator.CreateInstance(shellType)!;
        try
        {
            dynamic sc = shell.CreateShortcut(lnk);
            sc.TargetPath = target;
            sc.WorkingDirectory = Path.GetDirectoryName(target);
            sc.IconLocation = target + ",0";
            sc.Description = "Discord with Endcord";
            sc.Save();
        }
        finally { System.Runtime.InteropServices.Marshal.FinalReleaseComObject(shell); }
    }
}
