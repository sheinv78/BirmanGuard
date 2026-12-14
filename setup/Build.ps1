#requires -Version 5.1
$ErrorActionPreference = 'Stop'
$project = Split-Path -Parent $PSScriptRoot
$csc = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
$out = Join-Path $project 'dist'
$exe = Join-Path $out 'BirmanGuard-Setup.exe'
$source = Join-Path $PSScriptRoot 'Setup.cs'
$payload = Join-Path $project 'BirmanGuard.ps1'
& (Join-Path $project 'tests\Guard.Tests.ps1')
[void][IO.Directory]::CreateDirectory($out)
& $csc /nologo /target:winexe /platform:x64 /optimize+ /codepage:65001 /warnaserror+ /reference:System.Windows.Forms.dll "/out:$exe" "/resource:$payload,BirmanGuard.ps1" $source
if ($LASTEXITCODE -ne 0) { throw 'Setup compilation failed' }
$assembly = [Reflection.Assembly]::Load([IO.File]::ReadAllBytes($exe))
$stream = $assembly.GetManifestResourceStream('BirmanGuard.ps1')
try {
    $embedded = (Get-FileHash -InputStream $stream -Algorithm SHA256).Hash
    if ($embedded -ne (Get-FileHash -LiteralPath $payload -Algorithm SHA256).Hash) {
        throw 'Embedded script does not match source'
    }
} finally { $stream.Dispose() }
Get-FileHash -LiteralPath $exe -Algorithm SHA256 | Format-List Hash,Path
