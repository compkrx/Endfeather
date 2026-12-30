using System;
using System.IO;

namespace Endfeather;

// A small rolling log at %LocalAppData%\Endfeather\endfeather.log, for errors and
// notable events. Nothing from Discord's pages is written here.
static class Log
{
    const long MaxBytes = 512 * 1024;
    static readonly object Gate = new();

    public static string FilePath => Path.Combine(MainForm.DataDir, "endfeather.log");

    public static void Info(string message) => Write("info", message);

    public static void Error(string context, Exception ex) => Write("error", $"{context}: {ex}");

    static void Write(string level, string message)
    {
        try
        {
            lock (Gate)
            {
                Directory.CreateDirectory(MainForm.DataDir);
                var fi = new FileInfo(FilePath);
                if (fi.Exists && fi.Length > MaxBytes)
                    File.Move(FilePath, FilePath + ".1", overwrite: true);
                File.AppendAllText(FilePath,
                    $"{DateTime.Now:yyyy-MM-dd HH:mm:ss} [{level}] v{AppUpdater.CurrentVersionText} {message}{Environment.NewLine}");
            }
        }
        catch { /* logging must never take the app down */ }
    }
}
