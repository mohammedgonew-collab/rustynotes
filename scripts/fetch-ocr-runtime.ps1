<#
.SYNOPSIS
  Stages the OCR runtime (engine DLLs + language data) into src-tauri/resources.

.DESCRIPTION
  Two sources, one shape:

    -Source vcpkg      (default) static-friendly vcpkg build of tesseract 5.5.6 and
                       its dependencies, pinned by the vcpkg baseline in vcpkg.json.
                       Requires VCPKG_ROOT and a bootstrapped vcpkg.
    -Source installer  the UB Mannheim 5.4.0 NSIS installer, extracted with 7-Zip.
                       Kept for comparison; it is 100+ MB and not shippable.

  Both stage the same two folders:

      src-tauri/resources/tesseract/*.dll
      src-tauri/resources/tessdata/{eng,ara}.traineddata

  and both verify pinned SHA-256 values. When GITHUB_ENV is set the script also
  publishes RN_TESSERACT_LIB and RN_TESSDATA for later steps, so the workflow
  never has to know which engine file name the build produced.

      pwsh -File scripts/fetch-ocr-runtime.ps1 -MaxOcrBytes 26214400
#>
[CmdletBinding()]
param(
    [ValidateSet('vcpkg', 'installer')]
    [string]$Source = 'vcpkg',
    [string]$CacheDir = "$env:RUNNER_TEMP\rn-ocr-cache",
    # 0 disables the gate. 25 MB is the shipping budget for the staged payload.
    [int64]$MaxOcrBytes = 0
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

# --- language data: pinned tessdata_fast, both sources ------------------------
$TessdataCommit = '923915d4ced2a7235221788285785a29c4a42d4a'
$Languages = @{
    'eng' = '7d4322bd2a7749724879683fc3912cb542f19906c83bcc1a52132556427170b2'
    'ara' = 'e3206d3dc87fd50c24a0fb9f01838615911d25168f4e64415244b67d2bb3e729'
}
$TessdataUrl = { param($lang) "https://raw.githubusercontent.com/tesseract-ocr/tessdata_fast/$TessdataCommit/$lang.traineddata" }

# --- installer source pins ---------------------------------------------------
$TesseractVersion = '5.4.0.20240606'
$TesseractUrl = "https://digi.bib.uni-mannheim.de/tesseract/tesseract-ocr-w64-setup-$TesseractVersion.exe"
$TesseractSha256 = 'c885fff6998e0608ba4bb8ab51436e1c6775c2bafc2559a19b423e18678b60c9'
# Import closure of libtesseract-5.dll, computed from the pinned installer.
$InstallerDlls = @(
    'libtesseract-5.dll', 'libleptonica-6.dll',
    'libarchive-13.dll', 'libb2-1.dll', 'libbz2-1.dll', 'libcrypto-3-x64.dll',
    'libexpat-1.dll', 'libiconv-2.dll', 'liblz4.dll', 'liblzma-5.dll',
    'zlib1.dll', 'libzstd.dll',
    'libgif-7.dll', 'libjpeg-8.dll', 'libopenjp2-7.dll', 'libpng16-16.dll',
    'libtiff-6.dll', 'libdeflate.dll', 'libjbig-0.dll', 'libLerc.dll',
    'libwebp-7.dll', 'libsharpyuv-0.dll', 'libwebpmux-3.dll',
    'libgcc_s_seh-1.dll', 'libwinpthread-1.dll', 'libstdc++-6.dll'
)

function Get-PinnedFile {
    param([string]$Url, [string]$Destination, [string]$Sha256)
    if (Test-Path $Destination) {
        if ((Get-FileHash -Algorithm SHA256 -Path $Destination).Hash.ToLowerInvariant() -eq $Sha256) { return }
        Remove-Item $Destination -Force
    }
    # The pinned files live on raw.githubusercontent.com, whose CDN answers 503
    # "Backend.max_conn reached" when it is busy. That is the CDN, not the file, so
    # a download is tried again a few times before the step is allowed to fail.
    $attempts = 4
    for ($attempt = 1; $attempt -le $attempts; $attempt++) {
        Write-Host "download $Url (attempt $attempt of $attempts)"
        try {
            Invoke-WebRequest -Uri $Url -OutFile $Destination -UseBasicParsing
            $actual = (Get-FileHash -Algorithm SHA256 -Path $Destination).Hash.ToLowerInvariant()
            if ($actual -ne $Sha256) {
                Remove-Item $Destination -Force
                throw "checksum mismatch for $Url`n  expected $Sha256`n  actual   $actual"
            }
            return
        } catch {
            if (Test-Path $Destination) { Remove-Item $Destination -Force }
            $message = "$($_.Exception.Message)"
            $retryable = $message -match '(?i)\b5\d\d\b|max_conn|timeout|timed out|temporar|connection'
            if ($attempt -eq $attempts -or -not $retryable) {
                throw "could not fetch $Url after $attempt attempt(s): $message"
            }
            $wait = 2 * $attempt
            Write-Host "attempt $attempt failed ($message); waiting $wait s"
            Start-Sleep -Seconds $wait
        }
    }
}

function Get-EngineDllsFromVcpkg {
    $root = $env:VCPKG_ROOT
    if (-not $root) { throw "VCPKG_ROOT is not set; the vcpkg source needs a bootstrapped vcpkg checkout" }
    $vcpkg = Join-Path $root 'vcpkg.exe'
    if (-not (Test-Path $vcpkg)) { throw "vcpkg.exe not found in $root; run bootstrap-vcpkg.bat first" }

    $repoRoot = Split-Path -Parent $PSScriptRoot
    # Manifest mode installs into <manifest>/vcpkg_installed by default, which is
    # the folder the workflow caches. Run from the manifest's directory.
    $installRoot = Join-Path $repoRoot 'vcpkg_installed'
    Write-Host "vcpkg install --triplet x64-windows (manifest $repoRoot\vcpkg.json)"
    Push-Location $repoRoot
    try {
        # vcpkg writes its progress to stdout. It must go to the log, not into this
        # function's return value: anything left on the pipeline becomes part of the
        # result, and a string in the list breaks the caller's Copy-Item.
        & $vcpkg install --triplet x64-windows --clean-after-build 2>&1 | ForEach-Object { Write-Host $_ }
        $code = $LASTEXITCODE
    } finally {
        Pop-Location
    }
    if ($code -ne 0) { throw "vcpkg install failed (exit $code)" }
    # Everything the port built and linked: the engine, leptonica and the codecs
    # its default features pull in. Nothing installer-related can be in here.
    $bin = Join-Path $installRoot 'x64-windows\bin'
    $dlls = @(Get-ChildItem -LiteralPath $bin -Filter *.dll -ErrorAction SilentlyContinue | Where-Object { $_ -is [System.IO.FileInfo] })
    if ($dlls.Count -eq 0) { throw "vcpkg produced no DLLs in $bin" }
    return $dlls
}

function Get-EngineDllsFromInstaller {
    New-Item -ItemType Directory -Force -Path $CacheDir | Out-Null
    $installer = Join-Path $CacheDir "tesseract-$TesseractVersion.exe"
    Get-PinnedFile -Url $TesseractUrl -Destination $installer -Sha256 $TesseractSha256

    $sevenZip = @(
        "$env:ProgramFiles\7-Zip\7z.exe",
        "${env:ProgramFiles(x86)}\7-Zip\7z.exe"
    ) | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
    if (-not $sevenZip) {
        $onPath = Get-Command 7z -ErrorAction SilentlyContinue
        if ($onPath) { $sevenZip = $onPath.Source } else { throw "7-Zip not found" }
    }
    $extract = Join-Path $CacheDir 'extracted'
    if (Test-Path $extract) { Remove-Item -Recurse -Force $extract }
    New-Item -ItemType Directory -Force -Path $extract | Out-Null
    & $sevenZip x $installer "-o$extract" -y | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "7-Zip could not extract $installer (exit $LASTEXITCODE)" }

    $found = @{}
    foreach ($dll in Get-ChildItem -Path $extract -Recurse -Filter *.dll) {
        $found[$dll.Name.ToLowerInvariant()] = $dll
    }
    $missing = @($InstallerDlls | Where-Object { -not $found.ContainsKey($_.ToLowerInvariant()) })
    if ($missing.Count -gt 0) {
        throw "the pinned installer is missing engine DLLs: $($missing -join ', ')"
    }
    return @($InstallerDlls | ForEach-Object { $found[$_.ToLowerInvariant()] })
}

# --- stage -------------------------------------------------------------------
$repoRoot = Split-Path -Parent $PSScriptRoot
$engineOut = Join-Path $repoRoot 'src-tauri\resources\tesseract'
$tessdataOut = Join-Path $repoRoot 'src-tauri\resources\tessdata'
foreach ($dir in @($engineOut, $tessdataOut)) {
    if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
}

$engineDlls = @(if ($Source -eq 'vcpkg') { Get-EngineDllsFromVcpkg } else { Get-EngineDllsFromInstaller })
$engineDlls = @($engineDlls | Where-Object { $_ -is [System.IO.FileInfo] })
if ($engineDlls.Count -eq 0) {
    throw "the '$Source' source produced no engine DLL files (got: $($engineDlls -join ', '))"
}
foreach ($dll in $engineDlls) {
    Copy-Item -LiteralPath $dll.FullName -Destination (Join-Path $engineOut $dll.Name) -Force
}

$engine = @(Get-ChildItem $engineOut -Filter *.dll | Where-Object { $_.Name -match 'tesseract' })
if ($engine.Count -eq 0) {
    throw "no tesseract engine DLL was staged into $engineOut (staged: $((Get-ChildItem $engineOut).Name -join ', '))"
}

New-Item -ItemType Directory -Force -Path (Join-Path $CacheDir 'tessdata') | Out-Null
foreach ($lang in $Languages.Keys) {
    $cached = Join-Path $CacheDir "tessdata\$lang.traineddata"
    Get-PinnedFile -Url (& $TessdataUrl $lang) -Destination $cached -Sha256 $Languages[$lang]
    Copy-Item $cached -Destination (Join-Path $tessdataOut "$lang.traineddata") -Force
}

$payload = Get-ChildItem $engineOut, $tessdataOut | Measure-Object -Property Length -Sum
Write-Host "OCR runtime staged from '$Source':"
Get-ChildItem $engineOut, $tessdataOut | ForEach-Object { "  {0,-34} {1,12:N0} bytes" -f $_.Name, $_.Length }
Write-Host ("  {0,-34} {1,12:N0} bytes" -f 'TOTAL', $payload.Sum)

if ($MaxOcrBytes -gt 0 -and $payload.Sum -gt $MaxOcrBytes) {
    throw ("OCR payload is {0:N0} bytes, over the {1:N0}-byte budget. Pick a leaner build before shipping." -f $payload.Sum, $MaxOcrBytes)
}

# Publish the chosen engine path for later steps, whatever the build called it.
if ($env:GITHUB_ENV) {
    "RN_TESSERACT_LIB=$($engine[0].FullName)" | Out-File -FilePath $env:GITHUB_ENV -Append -Encoding utf8
    "RN_TESSDATA=$tessdataOut" | Out-File -FilePath $env:GITHUB_ENV -Append -Encoding utf8
}
