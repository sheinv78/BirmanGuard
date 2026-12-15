# Запускать в чистой Windows Sandbox после подключения обеих раскладок Бирмана.
param([Parameter(Mandatory)][string]$Installer, [string]$UpgradeFrom)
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
    public static extern IntPtr GetDlgItem(IntPtr window, int id);
    [DllImport("user32.dll")]
    public static extern bool IsWindowEnabled(IntPtr window);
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
    public static bool Checked(IntPtr window, int id) {
        IntPtr result;
        if (SendMessageTimeout(GetDlgItem(window, id), 0xf0, IntPtr.Zero, null, 2, 2000, out result) == IntPtr.Zero)
            throw new TimeoutException("BM_GETCHECK failed on control " + id);
        return result.ToInt32() == 1;
    }
    public static void Post(IntPtr window, uint message) {
        Post(window, message, 0, 0);
    }
    public static void Post(IntPtr window, uint message, int w, int l) {
        if (window == IntPtr.Zero || !PostMessage(window, message, (IntPtr)w, (IntPtr)l))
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
    [GuardWindow]::Post($window, 0x112, 0xf020, 0)
    Assert-Eventually 'minimize to tray' { ![GuardWindow]::IsWindowVisible($window) -and !$app.HasExited }
    $second = [Diagnostics.Process]::Start($installed, '--start')
    Assert-Eventually 'open existing instance' { $second.HasExited -and [GuardWindow]::IsWindowVisible($window) }
    [GuardWindow]::Post($window, 0x10)
    Assert-Eventually 'close to tray' { ![GuardWindow]::IsWindowVisible($window) -and !$app.HasExited }
    # Уведомления значка версии 4. В старшем слове передаётся его идентификатор.
    [GuardWindow]::Post($window, 0x800c, 0, 0x1007b)
    Assert-Eventually 'tray context menu' {
        $script:popup = [GuardWindow]::FindWindow('#32768', $null)
        [GuardWindow]::Owner($popup) -eq $app.Id -and [GuardWindow]::IsWindowVisible($popup)
    }
    [GuardWindow]::Post($window, 0x1f)
    Assert-Eventually 'dismiss menu' { ![GuardWindow]::IsWindowVisible($popup) }
    [GuardWindow]::Post($window, 0x800c, 0, 0x10400)
    Assert-Eventually 'reopen from tray' { [GuardWindow]::IsWindowVisible($window) }
    if ([GuardWindow]::Text($window, 5) -ne 'Выход') { throw 'Exit button not found' }
    [GuardWindow]::Click($window, 5)
    Assert-Eventually 'exit button' { $app.HasExited -and $app.ExitCode -eq 0 }
}

$menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'BirmanGuard'
$desktopLink = Join-Path ([Environment]::GetFolderPath('DesktopDirectory')) 'BirmanGuard.lnk'
$startupLink = Join-Path ([Environment]::GetFolderPath('Startup')) 'BirmanGuard.lnk'
$shell = New-Object -ComObject WScript.Shell

function Assert-Shortcut([string]$Path, [string]$Arguments, [bool]$Expected) {
    if ((Test-Path -LiteralPath $Path) -ne $Expected) { throw "Expected presence $Expected for $Path" }
    if ($Expected) {
        $link = $shell.CreateShortcut($Path)
        if ($link.TargetPath -ne $installed -or $link.Arguments -ne $Arguments) {
            throw "Unexpected target or arguments for $Path"
        }
    }
}

function Start-Setup([string]$Previous) {
    $exists = Test-Path -LiteralPath $installed
    $title = 'Установка BirmanGuard'
    $button = 'Установить'
    if ($Previous) {
        $title = 'Обновление BirmanGuard'
        $button = 'Обновить'
    } elseif ($exists) {
        $title = 'Настройка BirmanGuard'
        $button = 'Применить'
    }
    $script:setup = [Diagnostics.Process]::Start((Resolve-Path -LiteralPath $Installer).Path)
    Assert-Eventually 'installer dialog' {
        $script:dialog = [GuardWindow]::FindWindow('#32770', $title)
        [GuardWindow]::Owner($dialog) -eq $setup.Id -and [GuardWindow]::IsWindowVisible($dialog)
    } 15
    if (![GuardWindow]::IsWindowVisible([GuardWindow]::GetDlgItem($dialog, 101)) -or
        [GuardWindow]::Text($dialog, 102) -notlike 'Бирман активен*' -or
        [GuardWindow]::Text($dialog, 103) -notlike 'Бирман активен*' -or
        ![GuardWindow]::IsWindowEnabled([GuardWindow]::GetDlgItem($dialog, 1)) -or
        [GuardWindow]::Text($dialog, 1) -ne $button -or
        [GuardWindow]::Checked($dialog, 105) -ne (!$exists -or (Test-Path -LiteralPath $desktopLink)) -or
        [GuardWindow]::Checked($dialog, 106) -ne (!$exists -or (Test-Path -LiteralPath $startupLink))) {
        throw 'Unexpected initial state of the installer'
    }
    if ($Previous -and [GuardWindow]::Text($dialog, 108) -notlike "Версия $Previous → *") {
        throw 'Unexpected version in upgrade dialog'
    }
}

function Test-Setup([bool]$Desktop, [bool]$Startup, [string]$Previous) {
    Start-Setup $Previous
    if ($Desktop -ne [GuardWindow]::Checked($dialog, 105)) { [GuardWindow]::Click($dialog, 105) }
    if ($Startup -ne [GuardWindow]::Checked($dialog, 106)) { [GuardWindow]::Click($dialog, 106) }
    Assert-Eventually "desktop=$Desktop startup=$Startup" {
        [GuardWindow]::Checked($dialog, 105) -eq $Desktop -and [GuardWindow]::Checked($dialog, 106) -eq $Startup
    }
    [GuardWindow]::Click($dialog, 1)
    Assert-Eventually 'installation' { $setup.HasExited -and $setup.ExitCode -eq 0 } 15
    if ((Get-FileHash -LiteralPath $installed).Hash -ne (Get-FileHash -LiteralPath $Installer).Hash) {
        throw 'Installed file differs from installer'
    }
    Assert-Shortcut "$menu\BirmanGuard.lnk" '--start' $true
    Assert-Shortcut "$menu\Удалить BirmanGuard.lnk" '--uninstall' $true
    Assert-Shortcut $desktopLink '--start' $Desktop
    Assert-Shortcut $startupLink '--watch' $Startup
    Test-StatusWindow "desktop=$Desktop startup=$Startup"
}

if ($UpgradeFrom) {
    $hash = (Get-FileHash -LiteralPath $UpgradeFrom).Hash
    $version = switch ($hash) {
        '9C7DB01BB3AE5B455CA14E0B7E697DC206263F96391230F696FF530FF60CCD92' { '0.1.0' }
        '6316CB01BCB6779DC47146BB5880A66E8103C6B37005064720E4379E16A19365' { '0.1.1' }
        '1F96021594F8209563B4DE00C1D9B2BF64A4579B461D1774562B6538321574D5' { '0.2.0' }
        '8C3B61692AEE4A3A4F15798A96B534B454CB636B5D9099EF73271A92FEB49A5F' { '0.2.1' }
        default { throw 'Expected a released installer from GitHub' }
    }
    $previous = [Diagnostics.Process]::Start((Resolve-Path -LiteralPath $UpgradeFrom).Path)
    $title = if ($version -like '0.2.*') { 'Установка BirmanGuard' } else { 'BirmanGuard' }
    Assert-Eventually "setup $version" {
        $script:dialog = [GuardWindow]::FindWindow('#32770', $title)
        [GuardWindow]::Owner($dialog) -eq $previous.Id -and [GuardWindow]::IsWindowVisible($dialog)
    } 15
    if ($version -like '0.2.*') {
        [GuardWindow]::Click($dialog, 106)
        Assert-Eventually 'disable startup' { ![GuardWindow]::Checked($dialog, 106) }
        [GuardWindow]::Click($dialog, 1)
    } else {
        [GuardWindow]::Click($dialog, 6)
    }
    Assert-Eventually 'previous installer exit' { $previous.HasExited -and $previous.ExitCode -eq 0 } 15
    $log = Join-Path (Split-Path -Parent $installed) 'events.log'
    Assert-Eventually 'previous application running' {
        $script:window = [GuardWindow]::FindWindow('BirmanGuard.Status.1', 'BirmanGuard')
        [GuardWindow]::IsWindowVisible($window) -and (Test-Path -LiteralPath $log)
    } 15
    $old = Get-Process -Id ([GuardWindow]::Owner($window))
    $null = $old.Handle
    $original = [IO.File]::ReadAllText($log)
    if (!$original -or $old.Path -ne $installed) { throw 'Missing previous application or log' }
    Start-Setup $version
    [GuardWindow]::Click($dialog, 2)
    Assert-Eventually 'cancel upgrade' { $setup.HasExited -and $setup.ExitCode -eq 0 }
    if ($old.HasExited -or (Get-FileHash $installed).Hash -ne $hash) { throw 'Cancellation changed the existing installation' }
    Test-Setup $true ($version -notlike '0.2.*') $version
    if (!$old.HasExited -or ![IO.File]::ReadAllText($log).StartsWith($original)) { throw 'Old process still running or log lost' }
    if (Get-ChildItem (Split-Path -Parent $installed) -Filter 'update-*') { throw 'Temporary update files left behind' }
    Write-Output "PASS upgrade from $version, preserved settings and log"
    return
}

Start-Setup
[GuardWindow]::Click($dialog, 2)
Assert-Eventually 'cancel' { $setup.HasExited -and $setup.ExitCode -eq 0 }
foreach ($path in @($installed, $menu, $desktopLink, $startupLink)) {
    if (Test-Path -LiteralPath $path) { throw "Unexpected file after cancellation at $path" }
}

Test-Setup $true $true
Test-Setup $false $false
Test-Setup $true $false
Test-Setup $false $true
Test-Setup $true $true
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
