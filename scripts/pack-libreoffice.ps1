<#
.SYNOPSIS
  Builds the trimmed LibreOffice Impress tree that the app downloads on first use.

.DESCRIPTION
  Fetches the official Windows MSI from the Document Foundation, extracts it without
  installing anything (an administrative install writes a plain folder), removes
  everything Impress does not need to export a PDF, and zips what is left.

  The zip is what a GitHub release on the pack repository carries; its SHA-256 and sizes
  go into core/src/ppt/pack.rs. An archive whose hash is not pinned is never offered by
  the app, so this script prints the three numbers to paste.

      pwsh -File scripts/pack-libreoffice.ps1 -Version 26.8.4 -Sha256 <msi hash>
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$Version,
    # SHA-256 of the official MSI. TDF publishes .asc signatures, not hashes, so the
    # first run is trusted on the signature check and every later run on this pin.
    [Parameter(Mandatory = $true)][string]$MsiSha256,
    [string]$CacheDir = "$env:RUNNER_TEMP\rn-lo-cache",
    [string]$OutDir = "$PWD\pack"
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$msi = Join-Path $CacheDir "LibreOffice_${Version}_Win_x86-64.msi"
$url = "https://download.documentfoundation.org/libreoffice/stable/$Version/win/x86_64/LibreOffice_${Version}_Win_x86-64.msi"

New-Item -ItemType Directory -Force -Path $CacheDir, $OutDir | Out-Null
if (-not (Test-Path $msi)) {
    Write-Host "download $url"
    Invoke-WebRequest -Uri $url -OutFile $msi -UseBasicParsing
}
$actual = (Get-FileHash -Algorithm SHA256 -Path $msi).Hash.ToLowerInvariant()
if ($actual -ne $MsiSha256.ToLowerInvariant()) {
    throw "checksum mismatch for the MSI`n  expected $MsiSha256`n  actual   $actual"
}

# Administrative install: extracts the tree into a folder, installs nothing, needs no
# administrator rights and touches no registry beyond the installer's own bookkeeping.
$tree = Join-Path $CacheDir 'tree'
if (Test-Path $tree) { Remove-Item -Recurse -Force $tree }
New-Item -ItemType Directory -Force -Path $tree | Out-Null
$log = Join-Path $CacheDir 'msiexec.log'
$process = Start-Process msiexec.exe -Wait -PassThru -ArgumentList @(
    '/a', "`"$msi`"", '/qn', "TARGETDIR=`"$tree`"", '/l*v', "`"$log`""
)
if ($process.ExitCode -ne 0) { throw "msiexec /a failed with $($process.ExitCode); see $log" }

$root = Get-ChildItem -Path $tree -Directory -Recurse -Filter program |
    Where-Object { Test-Path (Join-Path $_.FullName 'soffice.exe') } |
    Select-Object -First 1
if (-not $root) { throw "no program\soffice.exe under $tree" }
$base = $root.Parent.FullName
Write-Host "tree: $base"

# --- modules Impress does not need --------------------------------------------
$program = Join-Path $base 'program'
$drop = @(
    'swlo.dll', 'sclo.dll', 'smlo.dll', 'dbulo.dll',
    'swui*.dll', 'scui*.dll', 'scfilt*.dll', 'scd*.dll', 'scn*.dll', 'calclo.dll',
    'analysislo.dll', 'pricinglo.dll', 'solverlo.dll', 'writerfilter*.dll',
    'writerlo.dll', 'msword*.dll', 'wpftwriter*.dll', 'wpftcalc*.dll',
    'vbaswobj*.dll', 'db*.dll', 'mysql*.dll', 'postgresql*.dll', 'firebird*.dll',
    'jdbc*.dll', 'rpt*.dll', 'python*.dll', 'pyuno*.dll', 'libreofficekit*.dll',
    'java*.dll', 'jvm*.dll', 'staroffice*.dll', 'lwpft*.dll', 'wpftdraw*.dll',
    't602filter*.dll', 'abp*.dll', 'hwp*.dll', 'mozbootstrap*.dll', 'ldapbe2*.dll',
    'cmdmail*.dll', 'dict_*.dll', 'PresenterScreen*.dll', 'PresentationMinimizer*.dll',
    'mwaw*.dll', 'etonyek*.dll', 'visio*.dll', 'cdr*.dll', 'mspub*.dll',
    'pagemaker*.dll', 'qxp*.dll', 'freehand*.dll', 'wpd*.dll', 'wps*.dll',
    'e-book*.dll', 'ebook*.dll', 'abw*.dll'
)
foreach ($pattern in $drop) {
    Get-ChildItem -Path $program -Filter $pattern -File -ErrorAction SilentlyContinue |
        Remove-Item -Force
}
foreach ($exe in 'swriter.exe', 'scalc.exe', 'sbase.exe', 'smath.exe', 'sdraw.exe', 'unopkg.exe') {
    Remove-Item -Path (Join-Path $program $exe) -Force -ErrorAction SilentlyContinue
}
Remove-Item -Path (Join-Path $program 'classes') -Recurse -Force -ErrorAction SilentlyContinue

# --- data Impress does not need ------------------------------------------------
$share = Join-Path $base 'share'
$dropShare = @(
    'gallery', 'template', 'wizards', 'basic', 'xslt', 'Scripts', 'wordbook',
    'numbertext', 'labels', 'glade', 'dtd', 'psprint', 'xdg', 'prereg',
    'emojiconfig', 'extensions', 'uno_packages', 'toolbarmode', 'tipoftheday',
    'theme_definitions', 'classification', 'fingerprint', 'svx'
)
foreach ($name in $dropShare) {
    Remove-Item -Path (Join-Path $share $name) -Recurse -Force -ErrorAction SilentlyContinue
}
# Dialogs and toolbar icons: the conversion never shows a window.
Get-ChildItem -Path (Join-Path $share 'config') -Recurse -Filter '*.ui' -File -ErrorAction SilentlyContinue |
    Remove-Item -Force
Get-ChildItem -Path (Join-Path $share 'config') -Filter 'images_*.zip' -File -ErrorAction SilentlyContinue |
    Remove-Item -Force

# Fonts stay: substitution is the one thing that silently moves text.

# --- prove it still runs, then pack -------------------------------------------
$version = & (Join-Path $program 'soffice.exe') --version 2>&1
if (-not ($version -match 'LibreOffice')) { throw "the trimmed tree does not run: $version" }

$zip = Join-Path $OutDir "libreoffice-impress-$Version-win64.zip"
if (Test-Path $zip) { Remove-Item $zip -Force }
Compress-Archive -Path (Join-Path $base '*') -DestinationPath $zip -CompressionLevel Optimal

$archive = Get-Item $zip
$unpacked = (Get-ChildItem -Path $base -Recurse -File | Measure-Object -Property Length -Sum).Sum
$hash = (Get-FileHash -Algorithm SHA256 -Path $zip).Hash.ToLowerInvariant()

Write-Host ""
Write-Host "packed: $zip"
Write-Host ("  compressed_bytes: {0}" -f $archive.Length)
Write-Host ("  unpacked_bytes:   {0}" -f $unpacked)
Write-Host ("  sha256:           {0}" -f $hash)
Write-Host ""
Write-Host "Paste these three into core/src/ppt/pack.rs, then upload the zip to the release."
