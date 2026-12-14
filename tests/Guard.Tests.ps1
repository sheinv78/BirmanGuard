#requires -Version 5.1
# Run only the decision logic from the script. No registry writes or live layout calls.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2
$path = Join-Path (Split-Path $PSScriptRoot) 'BirmanGuard.ps1'
$tokens = $errors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile($path,[ref]$tokens,[ref]$errors)
if ($errors.Count) { throw ($errors -join ', ') }
$needed = @('Format-GuardState','Get-ExtraLayouts','Test-Alternative','Update-SavedTips','Invoke-GuardFix','Assert-GuardCopy')
foreach ($name in $needed) {
    $nodes = @($ast.EndBlock.Statements | Where-Object {
        $_ -is [Management.Automation.Language.FunctionDefinitionAst] -and $_.Name -eq $name
    })
    if ($nodes.Count -ne 1) { throw "Missing function $name" }
    . ([scriptblock]::Create($nodes[0].Extent.Text))
}
$pairs = @(
    [pscustomobject]@{ Tags=@('en-US'); GoodTip='0409:A0000409'; BadTip='0409:00000409'; GoodHkl='F0C00409'; BadHkl='04090409' }
    [pscustomobject]@{ Tags=@('ru','ru-RU'); GoodTip='0419:A0000419'; BadTip='0419:00000419'; GoodHkl='F0C10419'; BadHkl='04190419' }
)
function Write-GuardEvent($Message) { }
function Start-Sleep($Milliseconds) { }
function Get-GuardState { $script:mock }
function Get-WinUserLanguageList { $script:langs }
function Set-WinUserLanguageList ($LanguageList,[switch]$Force) {
    $script:writes++
    $script:mock.Saved = @($LanguageList | ForEach-Object { $_.InputMethodTips })
}
function Remove-StandardTip($Tip) {
    if ($Tip -notin $pairs.BadTip) { throw "Unexpected TIP $Tip" }
    $script:mock.Enabled = @($script:mock.Enabled | Where-Object { $_ -ne $Tip })
    return $true
}
function Remove-StandardHandle($Handle) {
    if ($Handle -notin $pairs.BadHkl) { throw "Unexpected HKL $Handle" }
    if ($script:busy) { return 170 }
    $script:mock.Loaded.Remove($Handle)
    if ($script:lost) { $script:mock.Loaded.Remove('F0C00409') }
    return 0
}
function Reset-Case {
    $script:writes = 0
    $script:busy = $script:lost = $false
    $script:langs = @()
    $script:mock = [pscustomobject]@{
        Saved=@('0419:A0000419','0409:A0000409','0409:00010409')
        Enabled=@('0419:A0000419','0409:A0000409','0409:00010409')
        Loaded=@{ F0C10419=1; F0C00409=2; F0010409=3 }
    }
}
$script:count = 0
function Assert-Case([bool]$Condition,[string]$Label) {
    if (!$Condition) { throw "FAIL $Label" }
    $script:count++
    Write-Host "PASS $Label"
}
Reset-Case
Assert-Case ((Invoke-GuardFix) -and !$writes) 'Clean state and unrelated layout'
$mock.Loaded['04090409']='04090409'
Assert-Case ((Invoke-GuardFix) -and $mock.Loaded.Count -eq 3 -and !$writes) 'Session only'
Reset-Case
$mock.Enabled+='0419:00000419'
$mock.Loaded['04190419']='04190419'
Assert-Case ((Invoke-GuardFix) -and $mock.Enabled.Count -eq 3 -and !$writes) 'TSF and session'
foreach ($tag in 'ru','ru-RU') {
    Reset-Case
    $script:langs=@(
        [pscustomobject]@{LanguageTag=$tag;InputMethodTips=[Collections.Generic.List[string]]@('0419:00000419','0419:A0000419')}
        [pscustomobject]@{LanguageTag='en-US';InputMethodTips=[Collections.Generic.List[string]]@('0409:00000409','0409:a0000409','0409:00010409')}
        [pscustomobject]@{LanguageTag='fr-FR';InputMethodTips=[Collections.Generic.List[string]]@('040C:0000040C')}
    )
    $mock.Saved+=@('0409:00000409','0419:00000419','040C:0000040C')
    $mock.Enabled+=@('0409:00000409','0419:00000419')
    $mock.Loaded['04090409']='04090409'
    $mock.Loaded['04190419']='04190419'
    Assert-Case ((Invoke-GuardFix) -and $writes -eq 1 -and
        ($mock.Saved -join ',') -eq '0419:A0000419,0409:A0000409,0409:00010409,040C:0000040C') "Both saved, preserves order and other profiles ($tag)"
}
foreach ($layer in 'Saved','Enabled','Loaded') {
    Reset-Case
    if ($layer -eq 'Loaded') { $mock.Loaded.Remove('F0C10419') }
    else { $mock.$layer = @('0409:A0000409') }
    $mock.Loaded['04190419']='04190419'
    Assert-Case (!(Invoke-GuardFix) -and $mock.Loaded.ContainsKey('04190419') -and !$writes) "Keep standard if Birman missing in $layer"
}
Reset-Case
$script:busy=$true
$mock.Loaded['04090409']='04090409'
Assert-Case (!(Invoke-GuardFix) -and $mock.Loaded.ContainsKey('04090409')) 'Busy keyboard'
$script:busy=$false
Assert-Case (Invoke-GuardFix) 'Retry after release'
Reset-Case
$script:lost=$true
$mock.Loaded['04090409']='04090409'
Assert-Case (!(Invoke-GuardFix)) 'Do not report success after losing replacement'
$copy = $path
Assert-GuardCopy
$copy = [IO.Path]::GetTempFileName()
try {
    $rejected = $false
    try { Assert-GuardCopy } catch { $rejected = $_.Exception.Message.Contains($copy) }
    Assert-Case ($rejected -and (Test-Path -LiteralPath $copy)) 'Protect unrelated file'
} finally { [IO.File]::Delete($copy) }
Write-Host "$count checks passed."
