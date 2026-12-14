using System;
using System.Diagnostics;
using System.IO;
using System.Reflection;
using System.Text;
using System.Windows.Forms;

[assembly: AssemblyTitle("BirmanGuard Setup")]
[assembly: AssemblyProduct("BirmanGuard")]
[assembly: AssemblyVersion("0.0.0.0")]

internal static class Setup
{
    private const string Title = "BirmanGuard";
    private const string Script = "BirmanGuard.ps1";

    [STAThread]
    private static int Main()
    {
        Application.EnableVisualStyles();
        var destination = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                                       "BirmanLayoutGuard");
        var prompt = "Установить BirmanGuard для текущего пользователя?\n\n" +
            "Программа проверяет раскладки каждые пять секунд. При наличии типографской замены " +
            "она пытается убрать стандартные US и русскую, даже если вы добавили их сами.\n\n" +
            "Обе раскладки Бирмана должны быть установлены заранее.\n\n" +
            destination + "\n\nБудут созданы ярлыки на рабочем столе, в меню «Пуск» и в автозагрузке. " +
            "Контроль запустится сразу.";
        if (MessageBox.Show(prompt, Title, MessageBoxButtons.OKCancel, MessageBoxIcon.Information,
                            MessageBoxDefaultButton.Button2) != DialogResult.OK) return 2;
        try
        {
            Install();
            MessageBox.Show("Контроль раскладок запущен.\n\n" +
                "Если он остановится, откройте BirmanGuard на рабочем столе. " +
                "Диагностика и удаление доступны в меню «Пуск» → BirmanGuard.",
                Title, MessageBoxButtons.OK, MessageBoxIcon.Information);
            return 0;
        }
        catch (Exception ex)
        {
            MessageBox.Show("Установку не удалось завершить.\n\n" + ex.Message,
                Title, MessageBoxButtons.OK, MessageBoxIcon.Error);
            return 1;
        }
    }

    private static void Install()
    {
        string dir = Path.Combine(Path.GetTempPath(), "BirmanGuard-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(dir);
        string file = Path.Combine(dir, Script);
        try
        {
            using (var input = Assembly.GetExecutingAssembly().GetManifestResourceStream(Script))
            using (var output = new FileStream(file, FileMode.CreateNew, FileAccess.Write, FileShare.None))
            {
                if (input == null) throw new InvalidDataException("В установщике отсутствует " + Script);
                input.CopyTo(output);
            }
            string ps = Path.Combine(Environment.SystemDirectory, @"WindowsPowerShell\v1.0\powershell.exe");
            var info = new ProcessStartInfo(ps, "-NoLogo -NoProfile -NonInteractive -File \"" + file + "\" -Install")
            {
                WorkingDirectory = dir,
                UseShellExecute = false,
                CreateNoWindow = true,
                RedirectStandardOutput = true,
                RedirectStandardError = true,
                StandardOutputEncoding = Encoding.UTF8,
                StandardErrorEncoding = Encoding.UTF8
            };
            using (var process = Process.Start(info))
            {
                var stdout = process.StandardOutput.ReadToEndAsync();
                var stderr = process.StandardError.ReadToEndAsync();
                process.WaitForExit();
                if (process.ExitCode != 0)
                {
                    var detail = stderr.Result.Trim();
                    if (detail.Length == 0) detail = stdout.Result.Trim();
                    if (detail.Contains("PSSecurityException") || detail.Contains("about_Execution_Policies"))
                    {
                        detail = "Политика PowerShell блокирует запуск скрипта. Проверьте Get-ExecutionPolicy -List. " +
                            "Если требуется цифровая подпись, используйте подписанную копию от вашего администратора. " +
                            "Установщик не меняет политику запуска.";
                    }
                    throw new InvalidOperationException(detail.Length > 0 ? detail : "PowerShell exit " + process.ExitCode);
                }
            }
        }
        finally
        {
            try { File.Delete(file); Directory.Delete(dir, false); }
            catch (IOException) { }
            catch (UnauthorizedAccessException) { }
        }
    }
}
