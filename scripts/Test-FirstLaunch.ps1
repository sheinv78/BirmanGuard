# Запускать в чистой Windows Sandbox после подключения обеих раскладок Бирмана.
param([Parameter(Mandatory)][string]$Installer)
$ErrorActionPreference = 'Stop'
$installed = Join-Path $env:LOCALAPPDATA 'BirmanGuard\BirmanGuard.exe'
if ($env:USERNAME -ne 'WDAGUtilityAccount' -or (Test-Path -LiteralPath $installed)) {
    throw 'Use a clean Windows Sandbox with both Birman layouts enabled.'
}

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class GuardWindow {
    [DllImport("user32.dll", CharSet=CharSet.Unicode)]
    public static extern IntPtr FindWindow(string cls, string title);
    [DllImport("user32.dll")]
    static extern uint GetWindowThreadProcessId(IntPtr window, out int process);
    [DllImport("user32.dll")]
    public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")]
    static extern IntPtr GetDlgItem(IntPtr window, int id);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)]
    static extern bool PostMessage(IntPtr window, uint message, IntPtr w, IntPtr l);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)]
    static extern IntPtr SendMessageTimeout(IntPtr window, uint message, IntPtr w, StringBuilder l, uint flags, uint timeout, out IntPtr result);
    public static int Owner(IntPtr window) {
        int pid;
        GetWindowThreadProcessId(window, out pid);
        return pid;
    }
    public static string Text(IntPtr window, int id) {
        var text = new StringBuilder(512);
        IntPtr result;
        if (SendMessageTimeout(GetDlgItem(window, id), 13, (IntPtr)512, text, 2, 2000, out result) == IntPtr.Zero)
            throw new TimeoutException("WM_GETTEXT failed on control " + id);
        return text.ToString();
    }
    public static void Post(IntPtr window, uint message) {
        if (window == IntPtr.Zero || !PostMessage(window, message, IntPtr.Zero, IntPtr.Zero))
            throw new Exception("PostMessage failed");
    }
    public static void Click(IntPtr window, int id) {
        Post(GetDlgItem(window, id), 0xf5);
    }
}
'@

function Assert-Eventually([string]$Name, [scriptblock]$Check, [int]$Seconds = 5) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    do {
        if (& $Check) {
            Write-Output "PASS $Name ($($timer.ElapsedMilliseconds) ms)"
            return
        }
        Start-Sleep -Milliseconds 50
    } while ($timer.Elapsed.TotalSeconds -lt $Seconds)
    throw "Timeout waiting for $Name"
}

function Test-StatusWindow([string]$Stage) {
    Assert-Eventually "$Stage window" {
        $script:window = [GuardWindow]::FindWindow('BirmanGuard.Status.1', 'BirmanGuard')
        [GuardWindow]::IsWindowVisible($window)
    } 15
    $app = Get-Process -Id ([GuardWindow]::Owner($window))
    $null = $app.Handle
    if ($app.Path -ne $installed) { throw 'Unexpected application path' }
    Assert-Eventually 'initial report' { [GuardWindow]::Text($window, 21) -eq 'Мониторинг включён' } 20
    [GuardWindow]::Click($window, 3)
    Assert-Eventually 'pause' { [GuardWindow]::Text($window, 21) -eq 'Мониторинг приостановлен' }
    [GuardWindow]::Click($window, 3)
    Assert-Eventually 'resume' { [GuardWindow]::Text($window, 21) -eq 'Мониторинг включён' }
    [GuardWindow]::Click($window, 12)
    Assert-Eventually 'manual check' { [GuardWindow]::Text($window, 12) -eq 'Проверено' }
    Assert-Eventually 'button restored' { [GuardWindow]::Text($window, 12) -eq 'Проверить сейчас' }
    [GuardWindow]::Click($window, 4)
    Assert-Eventually 'hide' { ![GuardWindow]::IsWindowVisible($window) }
    $second = [Diagnostics.Process]::Start($installed, '--start')
    Assert-Eventually 'open existing instance' { $second.HasExited -and [GuardWindow]::IsWindowVisible($window) }
    [GuardWindow]::Post($window, 0x10)
    Assert-Eventually 'close to tray' { ![GuardWindow]::IsWindowVisible($window) }
    [GuardWindow]::Post($window, 0x800d)
    Assert-Eventually 'exit' { $app.HasExited -and $app.ExitCode -eq 0 }
}

$setup = [Diagnostics.Process]::Start((Resolve-Path -LiteralPath $Installer).Path)
Assert-Eventually 'installer dialog' {
    $script:dialog = [GuardWindow]::FindWindow('#32770', 'BirmanGuard')
    [GuardWindow]::Owner($dialog) -eq $setup.Id -and [GuardWindow]::IsWindowVisible($dialog)
} 15
[GuardWindow]::Click($dialog, 6)
Assert-Eventually 'installation' { $setup.HasExited -and $setup.ExitCode -eq 0 } 15
if ((Get-FileHash -LiteralPath $installed).Hash -ne (Get-FileHash -LiteralPath $Installer).Hash) {
    throw 'Installed file differs from installer'
}
Test-StatusWindow 'first launch'
$null = [Diagnostics.Process]::Start($installed, '--start')
Test-StatusWindow 'restart'

$background = [Diagnostics.Process]::Start($installed, '--watch')
Assert-Eventually 'tray startup' {
    $script:window = [GuardWindow]::FindWindow('BirmanGuard.Status.1', 'BirmanGuard')
    [GuardWindow]::Owner($window) -eq $background.Id
}
# Дожидаемся двух контрольных сообщений в скрытом окне.
Start-Sleep -Seconds 11
if ([GuardWindow]::IsWindowVisible($window)) { throw 'Background window is visible' }
$null = [Diagnostics.Process]::Start($installed, '--start')
Test-StatusWindow 'open from tray'
