#requires -Version 5.1
<#
.SYNOPSIS
  Контроль стандартных клавиатур US и Russian при установленных раскладках Бирмана.
.DESCRIPTION
  Без параметров — только диагностика. -Fix — однократная коррекция.
  -Install — копия в LocalAppData и ярлыки автозагрузки, рабочего стола и «Пуска».
  -Start — запуск установленной копии без создания второго экземпляра.
  -Uninstall — остановка и удаление автозапуска. Журнал остаётся.
  -Watch — внутренний режим. Администратор не нужен.
  Удаляются исключительно 0409:00000409 и 0419:00000419 при наличии их
  типографских аналогов. Другие языки и методы ввода не фильтруются.
  Не меняет реестр напрямую, не перезапускает ctfmon, не переключает окна.
#>
[CmdletBinding(DefaultParameterSetName='Status')]
param(
    [Parameter(ParameterSetName='Status')][switch]$Status,
    [Parameter(ParameterSetName='Fix',Mandatory)][switch]$Fix,
    [Parameter(ParameterSetName='Install',Mandatory)][switch]$Install,
    [Parameter(ParameterSetName='Start',Mandatory)][switch]$Start,
    [Parameter(ParameterSetName='Uninstall',Mandatory)][switch]$Uninstall,
    [Parameter(ParameterSetName='Watch',Mandatory)][switch]$Watch
)
$ErrorActionPreference = 'Stop'
if ($Install -and [Console]::IsErrorRedirected) { [Console]::OutputEncoding = [Text.Encoding]::UTF8 }
Set-StrictMode -Version 2
$root = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'BirmanLayoutGuard'
$copy = Join-Path $root 'BirmanGuard.ps1'
$log = Join-Path $root 'events.log'
$startup = Join-Path ([Environment]::GetFolderPath('Startup')) 'Birman Layout Guard.lnk'
$engine = Join-Path $env:WINDIR 'System32\WindowsPowerShell\v1.0\powershell.exe'
$session = [Diagnostics.Process]::GetCurrentProcess().SessionId
$lockName = 'Local\BirmanLayoutGuard_' + [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$ready = Join-Path $root "running-$session.txt"
$watchArgs = '-NoLogo -NoProfile -NonInteractive -WindowStyle Hidden -File "' + $copy + '" -Watch'

function Get-GuardShortcuts {
    $desktop = [Environment]::GetFolderPath('DesktopDirectory')
    $menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'BirmanGuard'
    $launch = '-NoLogo -NoProfile -WindowStyle Hidden -File "' + $copy + '" -Start'
    $console = '-NoLogo -NoProfile -NoExit -File "' + $copy + '" '
    @(
        @{Path=(Join-Path $desktop 'BirmanGuard.lnk'); Args=$launch; Caption='Запустить BirmanGuard'}
        @{Path=(Join-Path $menu 'BirmanGuard.lnk'); Args=$launch; Caption='Запустить BirmanGuard'}
        @{Path=(Join-Path $menu 'Проверить раскладки.lnk'); Args=($console + '-Status'); Caption='Проверить раскладки'}
        @{Path=(Join-Path $menu 'Удалить BirmanGuard.lnk'); Args=($console + '-Uninstall'); Caption='Удалить BirmanGuard'}
    )
}

function Set-GuardShortcuts([ValidateSet('Check','Save','Remove')]$Mode) {
    $shell = New-Object -ComObject WScript.Shell
    foreach ($entry in Get-GuardShortcuts) {
        $path = $entry.Path
        $exists = Test-Path -LiteralPath $path
        if ($exists) {
            $old = $shell.CreateShortcut($path)
            if ($old.TargetPath -ne $engine -or $old.Arguments -ne $entry.Args) {
                throw "Обнаружен чужой ярлык $path. Он оставлен без изменений."
            }
        }
        if ($Mode -eq 'Remove' -and $exists) { Remove-Item -LiteralPath $path }
        if ($Mode -eq 'Save') {
            [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($path))
            $shortcut = $shell.CreateShortcut($path)
            $shortcut.TargetPath = $engine
            $shortcut.Arguments = $entry.Args
            $shortcut.WorkingDirectory = $root
            $shortcut.Description = $entry.Caption
            if ($entry.Args.EndsWith(' -Start')) {
                $shortcut.IconLocation = (Join-Path ([Environment]::SystemDirectory) 'osk.exe') + ',0'
                $shortcut.WindowStyle = 7
            }
            $shortcut.Save()
        }
    }
    if ($Mode -eq 'Remove') {
        $folder = Join-Path ([Environment]::GetFolderPath('Programs')) 'BirmanGuard'
        if ([IO.Directory]::Exists($folder) -and ![IO.Directory]::GetFileSystemEntries($folder).Length) {
            [IO.Directory]::Delete($folder,$false)
        }
    }
}

function Assert-GuardCopy {
    if (Test-Path -LiteralPath $copy) {
        $item = Get-Item -LiteralPath $copy
        if ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
            !([IO.File]::ReadAllText($copy).Contains('Local\BirmanLayoutGuard_'))) {
            throw "Путь занят другим файлом. Проверьте $copy."
        }
    }
}

function Write-GuardEvent([string]$Message) {
    if (!$Watch) { Write-Host $Message }
    if ($Watch -or $Fix -or $Install) {
        [void][IO.Directory]::CreateDirectory($root)
        if ([IO.File]::Exists($log) -and (Get-Item -LiteralPath $log).Length -gt 1048576) {
            Move-Item -LiteralPath $log -Destination "$log.old" -Force
        }
        $line = (Get-Date -Format 'yyyy-MM-dd HH:mm:ss zzz') + "  $Message" + [Environment]::NewLine
        [IO.File]::AppendAllText($log,$line,[Text.Encoding]::UTF8)
    }
}

function Test-GuardRunning {
    $m = $null
    try { return [Threading.Mutex]::TryOpenExisting($lockName,[ref]$m) }
    finally { if ($null -ne $m) { $m.Dispose() } }
}

function Stop-GuardStartup {
    if (Test-Path -LiteralPath $startup) {
        $link = (New-Object -ComObject WScript.Shell).CreateShortcut($startup)
        if ($link.Arguments -ne $watchArgs -or $link.TargetPath -ne $engine) {
            throw "Обнаружен чужой ярлык $startup. Он оставлен без изменений."
        }
        Remove-Item -LiteralPath $startup
    }
    for ($i=0; $i -lt 60 -and (Test-GuardRunning); $i++) { Start-Sleep -Milliseconds 250 }
    if (Test-GuardRunning) { throw 'Автозапуск отключён. Предыдущий экземпляр ещё завершает работу.' }
}

if ($Uninstall) {
    Assert-GuardCopy
    Set-GuardShortcuts Check
    Stop-GuardStartup
    Set-GuardShortcuts Remove
    if (Test-Path -LiteralPath $copy) { Remove-Item -LiteralPath $copy }
    Write-Host "Автозапуск отключён. Изменения раскладок не отменялись. Журнал, если он есть, оставлен в $root."
    return
}

function Start-GuardProcess {
    if (Test-GuardRunning) { return }
    if (Test-Path -LiteralPath $ready) { Remove-Item -LiteralPath $ready }
    $process = Start-Process -FilePath $engine -ArgumentList $watchArgs -WindowStyle Hidden -PassThru
    for ($i=0; $i -lt 60; $i++) {
        if ([IO.File]::Exists($ready) -and [IO.File]::ReadAllText($ready) -eq [string]$process.Id -and !$process.HasExited) {
            return
        }
        if ($process.HasExited) { break }
        Start-Sleep -Milliseconds 250
    }
    throw "Не удалось подтвердить запуск. Проверьте журнал $log и политику запуска скриптов."
}

if ($Start) {
    Add-Type -AssemblyName System.Windows.Forms
    try {
        Assert-GuardCopy
        if (![IO.File]::Exists($copy) -or ![IO.File]::Exists($startup)) {
            throw 'Копия скрипта или ярлык автозагрузки отсутствует. Повторите установку BirmanGuard.'
        }
        if (Test-GuardRunning) { $message = 'Контроль раскладок уже работает.' }
        else {
            Start-GuardProcess
            $message = 'Контроль раскладок запущен.'
        }
        [void][Windows.Forms.MessageBox]::Show($message,'BirmanGuard','OK','Information')
    } catch {
        [void][Windows.Forms.MessageBox]::Show($_.Exception.Message,'BirmanGuard','OK','Error')
        throw
    }
    return
}

if (-not ('BirmanNative' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.ComponentModel;
public static class BirmanNative {
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct Profile {
        public uint Kind;
        public ushort Language;
        public Guid ClassId, ProfileId, Category;
        public uint Substitute, Flags;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 260)] public string Id;
    }
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport("input.dll", ExactSpelling=true)]
    static extern uint EnumEnabledLayoutOrTip(IntPtr user, IntPtr sys, IntPtr sw,
                                              [Out] Profile[] buffer, uint count);
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport("input.dll", ExactSpelling=true, CharSet=CharSet.Unicode)]
    static extern bool InstallLayoutOrTip(string list, uint flags);
    [DllImport("user32.dll", SetLastError=true)]
    static extern int GetKeyboardLayoutList(int n, [Out] IntPtr[] handles);
    [DllImport("user32.dll", SetLastError=true)]
    static extern bool UnloadKeyboardLayout(IntPtr handle);
    public static Profile[] Enabled() {
        IntPtr z = IntPtr.Zero;
        uint count = EnumEnabledLayoutOrTip(z,z,z,null,0);
        if(count==0 || count>1024) throw new InvalidOperationException("Cannot enumerate input profiles");
        Profile[] data = new Profile[count + 4];
        uint n = EnumEnabledLayoutOrTip(z,z,z,data,(uint)data.Length);
        if(n==0 || n>=data.Length) throw new InvalidOperationException("Input profile list unavailable or changing");
        Array.Resize(ref data, (int)n);
        return data;
    }
    public static IntPtr[] Loaded() {
        int count = GetKeyboardLayoutList(0,null);
        if(count<=0) throw new Win32Exception();
        IntPtr[] data = new IntPtr[count+4];
        int n = GetKeyboardLayoutList(data.Length,data);
        if(n<=0 || n>=data.Length) throw new InvalidOperationException("Layout list unavailable or changing");
        Array.Resize(ref data,n);
        return data;
    }
    public static string Hex(IntPtr handle) { return unchecked((uint)handle.ToInt64()).ToString("X8"); }
    public static bool RemoveStandard(string tip) {
        if(tip=="0409:00000409" || tip=="0419:00000419")
            return InstallLayoutOrTip("0x"+tip.Replace(":",":0x"), 1);
        throw new ArgumentException("Unexpected TIP");
    }
    public static int UnloadStandard(IntPtr handle) {
        string id = Hex(handle);
        if(id!="04090409" && id!="04190419") throw new ArgumentException("Unexpected HKL");
        if(UnloadKeyboardLayout(handle)) return 0;
        int error = Marshal.GetLastWin32Error();
        return error==0 ? -1 : error;
    }
}
'@
}

function Get-LayoutPairs {
    foreach ($spec in @(
        @{ Lang='0409'; Tags=@('en-US'); File='IBTL-ENG.dll' },
        @{ Lang='0419'; Tags=@('ru','ru-RU'); File='IBTL-RUS.dll' }
    )) {
        $lang = $spec.Lang
        $klid = "A000$lang"
        $key = Get-ItemProperty -LiteralPath "HKLM:\SYSTEM\CurrentControlSet\Control\Keyboard Layouts\$klid"
        $file = $key.'Layout File'
        $id = [string]$key.'Layout Id'
        if ($file -ne $spec.File -or $id -notmatch '^0[0-9a-f]{3}$' -or
            !(Test-Path -LiteralPath (Join-Path ([Environment]::SystemDirectory) $file) -PathType Leaf)) {
            throw "Проверьте установку раскладки Бирмана $klid. Изменения отменены."
        }
        [pscustomobject]@{
            Tags=$spec.Tags
            GoodTip=($lang + ':' + $klid)
            BadTip=($lang + ':0000' + $lang)
            GoodHkl=('F' + $id.Substring(1).ToUpperInvariant() + $lang)
            BadHkl=($lang + $lang)
        }
    }
}

function Get-GuardState {
    $saved = @()
    $path = 'Control Panel\International\User Profile'
    $user = [Microsoft.Win32.Registry]::CurrentUser
    $profile = $user.OpenSubKey($path)
    if (!$profile) { throw 'Не удалось прочитать языковой профиль.' }
    try {
        foreach ($tag in $profile.GetValue('Languages')) {
            if ($tag -notin @('en-US','ru','ru-RU')) { continue }
            $key = $profile.OpenSubKey($tag)
            if (!$key) { continue }
            try {
                foreach ($name in $key.GetValueNames()) {
                    if ($name -match '^(0409|0419):[0-9A-F]{8}$') { $saved += $name.ToUpperInvariant() }
                }
            } finally { $key.Dispose() }
        }
    } finally { $profile.Dispose() }
    $enabled = @(foreach ($p in [BirmanNative]::Enabled()) {
        if ($p.Kind -eq 2) { $p.Id.ToUpperInvariant() }
    })
    $loaded = @{}
    foreach ($handle in [BirmanNative]::Loaded()) { $loaded[[BirmanNative]::Hex($handle)] = $handle }
    [pscustomobject]@{ Saved=$saved; Enabled=$enabled; Loaded=$loaded }
}

function Format-GuardState($State) {
    "Профиль [$($State.Saved -join ', ')]  TSF [$($State.Enabled -join ', ')]  HKL [$(@($State.Loaded.Keys | Sort-Object) -join ', ')]"
}

function Get-ExtraLayouts($State) {
    foreach ($pair in $pairs) {
        if ($pair.BadTip -in $State.Saved -or $pair.BadTip -in $State.Enabled -or
            $State.Loaded.ContainsKey($pair.BadHkl)) { $pair }
    }
}

function Test-Alternative($State,$Pair) {
    return ($Pair.GoodTip -in $State.Saved -and $Pair.GoodTip -in $State.Enabled -and
            $State.Loaded.ContainsKey($Pair.GoodHkl))
}

function Update-SavedTips($Targets) {
    # Редактируем текущие объекты на месте. Не удаляем языки даже временно.
    $languages = Get-WinUserLanguageList -ErrorAction Stop
    $changed = $false
    foreach ($language in $languages) {
        foreach ($pair in $Targets) {
            if ($language.LanguageTag -in $pair.Tags -and
                $pair.GoodTip -in $language.InputMethodTips -and $pair.BadTip -in $language.InputMethodTips) {
                $actual = @($language.InputMethodTips | Where-Object { $_ -eq $pair.BadTip })[0]
                if ($language.InputMethodTips.Remove($actual)) { $changed = $true }
            }
        }
    }
    if ($changed) {
        Set-WinUserLanguageList -LanguageList $languages -Force -ErrorAction Stop
        Start-Sleep -Milliseconds 800
    }
}

function Remove-StandardTip([string]$Tip) { [BirmanNative]::RemoveStandard($Tip) }
function Remove-StandardHandle([IntPtr]$Handle) { [BirmanNative]::UnloadStandard($Handle) }

function Invoke-GuardFix {
    $state = Get-GuardState
    $extra = @(Get-ExtraLayouts $state)
    if (!$extra.Count) { return $true }
    Write-GuardEvent ("До. " + (Format-GuardState $state))
    $protected = @($extra | Where-Object { Test-Alternative $state $_ })
    $savedTargets = @($protected | Where-Object {
        $_.BadTip -in $state.Saved
    })
    if ($savedTargets.Count) {
        Update-SavedTips $savedTargets
        $state = Get-GuardState
    }
    foreach ($pair in $extra) {
        if (!(Test-Alternative $state $pair)) {
            Write-GuardEvent "Пропущено $($pair.BadTip). Не подтверждена активная замена $($pair.GoodTip)."
            continue
        }
        if ($pair.BadTip -in $state.Enabled -and $pair.BadTip -notin $state.Saved) {
            $ok = Remove-StandardTip $pair.BadTip
            Write-GuardEvent "TSF ILOT_UNINSTALL $($pair.BadTip) = $ok"
            Start-Sleep -Milliseconds 400
            $state = Get-GuardState
        }
        if ($state.Loaded.ContainsKey($pair.BadHkl) -and (Test-Alternative $state $pair) -and
            $pair.BadTip -notin $state.Saved) {
            $result = Remove-StandardHandle $state.Loaded[$pair.BadHkl]
            Write-GuardEvent "UnloadKeyboardLayout $($pair.BadHkl), код $result (0 = успешно)"
            $state = Get-GuardState
        }
    }
    $state = Get-GuardState
    Write-GuardEvent ("После. " + (Format-GuardState $state))
    foreach ($pair in $protected) {
        if (!(Test-Alternative $state $pair)) {
            Write-GuardEvent "Не удалось подтвердить $($pair.GoodTip) после коррекции."
            return $false
        }
    }
    return (@(Get-ExtraLayouts $state).Count -eq 0)
}

if ($Watch) {
    $created = $false
    $mutex = [Threading.Mutex]::new($false,$lockName,[ref]$created)
    if (!$created) { $mutex.Dispose(); return }
    try {
        $nextAttempt = [DateTime]::MinValue
        $lastErrorText = ''
        $started = $false
        while ([IO.File]::Exists($startup)) {
            try {
                $pairs = @(Get-LayoutPairs)
                $state = Get-GuardState
                if (!$started) {
                    Write-GuardEvent ("Запуск. " + (Format-GuardState $state))
                    [IO.File]::WriteAllText($ready,[string]$PID)
                    $started = $true
                }
                if (@(Get-ExtraLayouts $state).Count -eq 0) {
                    $nextAttempt = [DateTime]::MinValue
                } elseif ([DateTime]::UtcNow -ge $nextAttempt) {
                    Start-Sleep -Milliseconds 600
                    if ([IO.File]::Exists($startup) -and !(Invoke-GuardFix)) {
                        $nextAttempt = [DateTime]::UtcNow.AddMinutes(1)
                    }
                }
                $lastErrorText = ''
            } catch {
                $msg = $_.Exception.Message
                if ($msg -ne $lastErrorText) { Write-GuardEvent "Ошибка. $msg" }
                $lastErrorText = $msg
                $nextAttempt = [DateTime]::UtcNow.AddMinutes(1)
            }
            Start-Sleep -Seconds 5
        }
    } finally {
        if ([IO.File]::Exists($ready)) { [IO.File]::Delete($ready) }
        $mutex.Dispose()
    }
    return
}

$pairs = @(Get-LayoutPairs)
$state = Get-GuardState
Write-Host (Format-GuardState $state)
foreach ($pair in $pairs) {
    Write-Host "$($pair.GoodTip) / $($pair.GoodHkl)  Бирман подтверждён = $(Test-Alternative $state $pair)"
}
Write-Host "Стандартных дублей по языкам найдено $( @(Get-ExtraLayouts $state).Count )"
if ($Install) {
    Assert-GuardCopy
    if (![Environment]::Is64BitProcess) { throw 'Запустите установку в 64-разрядном PowerShell.' }
    if (!(Test-Path -LiteralPath (Split-Path -Parent $startup))) { throw 'Папка автозагрузки недоступна.' }
    Set-GuardShortcuts Check
    [void][IO.Directory]::CreateDirectory($root)
    Stop-GuardStartup
    if ($PSCommandPath -ne $copy) { Copy-Item -LiteralPath $PSCommandPath -Destination $copy -Force }
    $link = (New-Object -ComObject WScript.Shell).CreateShortcut($startup)
    $link.TargetPath = $engine
    $link.Arguments = $watchArgs
    $link.WorkingDirectory = $root
    $link.Description = 'Контроль дубликатов типографских раскладок Бирмана'
    $link.WindowStyle = 7
    $link.Save()
    try {
        Start-GuardProcess
        Set-GuardShortcuts Save
        Write-Host "Контроль включён. Проверка каждые 5 секунд. Журнал $log"
    } catch {
        if (Test-Path -LiteralPath $startup) { Remove-Item -LiteralPath $startup }
        throw
    }
} elseif ($Fix) {
    if (Test-GuardRunning) { throw 'Уже работает фоновый контроль. Проверьте журнал или отключите его через -Uninstall.' }
    if (!(Invoke-GuardFix)) { throw 'Остались дубли. Если стандартная раскладка занята, переключитесь на Бирмана и повторите.' }
} else {
    Write-Host "Автозапуск = $([IO.File]::Exists($startup)). Работает = $(Test-GuardRunning). Журнал $log"
}
