<#
.SYNOPSIS
  Fetches the pinned PDFium build into src-tauri/pdfium.dll.

.DESCRIPTION
  The app cannot open a page without PDFium, and the repository does not carry the
  binary, so the Windows build fetches it the same way it fetches the OCR runtime:
  pinned tag, verified checksum, no floating "latest".

      pwsh -File scripts/fetch-pdfium.ps1
#>
[CmdletBinding()]
param(
    [string]$CacheDir = "$env:RUNNER_TEMP\rn-pdfium-cache"
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

# pdfium-binaries, BSD-3-Clause wrapper around PDFium (BSD-3-Clause, Chromium).
$PdfiumTag = 'chromium/8218'
$PdfiumUrl = "https://github.com/bblanchon/pdfium-binaries/releases/download/$([uri]::EscapeDataString($PdfiumTag))/pdfium-win-x64.tgz"
$PdfiumSha256 = 'b2618ee0062c49b784d42457f8ec9a7fa600f2068f3a3da29abed81966eae6ec'

New-Item -ItemType Directory -Force -Path $CacheDir | Out-Null
$archive = Join-Path $CacheDir 'pdfium-win-x64.tgz'
if (-not (Test-Path $archive)) {
    Write-Host "download $PdfiumUrl"
    Invoke-WebRequest -Uri $PdfiumUrl -OutFile $archive -UseBasicParsing
}
$actual = (Get-FileHash -Algorithm SHA256 -Path $archive).Hash.ToLowerInvariant()
if ($actual -ne $PdfiumSha256) {
    Remove-Item $archive -Force
    throw "checksum mismatch for $PdfiumUrl`n  expected $PdfiumSha256`n  actual   $actual"
}

$extract = Join-Path $CacheDir 'extracted'
if (Test-Path $extract) { Remove-Item -Recurse -Force $extract }
New-Item -ItemType Directory -Force -Path $extract | Out-Null
tar -xzf $archive -C $extract
if ($LASTEXITCODE -ne 0) { throw "tar could not extract $archive (exit $LASTEXITCODE)" }

$dll = Join-Path $extract 'bin\pdfium.dll'
if (-not (Test-Path $dll)) { throw "pdfium.dll was not in $PdfiumTag; the archive layout changed" }

$repoRoot = Split-Path -Parent $PSScriptRoot
Copy-Item $dll -Destination (Join-Path $repoRoot 'src-tauri\pdfium.dll') -Force
$license = Join-Path $extract 'LICENSE'
if (Test-Path $license) {
    Copy-Item $license -Destination (Join-Path $repoRoot 'src-tauri\pdfium-LICENSE.txt') -Force
}
"pdfium staged: {0:N0} bytes from {1}" -f (Get-Item $dll).Length, $PdfiumTag
