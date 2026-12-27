param(
    [string]$Version = "",
    [switch]$Portable,
    [switch]$SkipBuild,
    [switch]$IncludeTools,
    [switch]$DownloadMissingTools
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $RepoRoot

try {
    if ([string]::IsNullOrWhiteSpace($Version)) {
        $cargoToml = Get-Content (Join-Path $RepoRoot "Cargo.toml") -Raw
        if ($cargoToml -match '(?ms)\[workspace\.package\].*?^version\s*=\s*"([^"]+)"') {
            $Version = $Matches[1]
        } else {
            throw "Could not determine workspace version from Cargo.toml; pass -Version explicitly."
        }
    }
    $Version = $Version.TrimStart('v')

    if (-not $SkipBuild) {
        Write-Host "Building release binary (kassette)..." -ForegroundColor Cyan
        cargo build --release --locked -p kassette
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build --release --locked -p kassette failed"
        }
    }

    $BinaryPath = Join-Path $RepoRoot "target\release\kassette.exe"
    if (-not (Test-Path $BinaryPath)) {
        throw "Release binary not found at $BinaryPath"
    }

    $StageName = if ($Portable) { "kassette-v$Version-windows-x86_64-portable" } else { "kassette-v$Version-windows-x86_64" }
    $DistRoot = Join-Path $RepoRoot "dist"
    $StageDir = Join-Path $DistRoot $StageName
    $ZipPath = Join-Path $DistRoot "$StageName.zip"

    if (Test-Path $StageDir) { Remove-Item -Recurse -Force $StageDir }
    if (Test-Path $ZipPath) { Remove-Item -Force $ZipPath }
    New-Item -ItemType Directory -Path $StageDir -Force | Out-Null

    Copy-Item $BinaryPath (Join-Path $StageDir "kassette.exe")
    foreach ($doc in @("README.md", "LICENSE-MIT", "LICENSE-APACHE")) {
        $p = Join-Path $RepoRoot $doc
        if (Test-Path $p) { Copy-Item $p (Join-Path $StageDir $doc) }
    }
    if ($Portable) {
        New-Item -ItemType File -Path (Join-Path $StageDir "portable") -Force | Out-Null
    }

    if ($IncludeTools -or $DownloadMissingTools) {
        $ToolsDir = Join-Path $StageDir "tools"
        New-Item -ItemType Directory -Path $ToolsDir -Force | Out-Null

        foreach ($tool in @("ffmpeg.exe", "ffprobe.exe", "yt-dlp.exe", "fpcalc.exe", "libmpv-2.dll")) {
            $cmd = Get-Command $tool -ErrorAction SilentlyContinue
            if ($cmd -and (Test-Path $cmd.Source)) {
                Write-Host "Bundling local $tool from $($cmd.Source)" -ForegroundColor Green
                Copy-Item $cmd.Source (Join-Path $ToolsDir $tool)
            }
        }

        if ($DownloadMissingTools) {
            if (-not (Test-Path (Join-Path $ToolsDir "yt-dlp.exe"))) {
                Write-Host "Downloading official yt-dlp.exe..." -ForegroundColor Cyan
                Invoke-WebRequest -Uri "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe" -OutFile (Join-Path $ToolsDir "yt-dlp.exe")
            }
            if (-not (Test-Path (Join-Path $ToolsDir "ffmpeg.exe")) -or -not (Test-Path (Join-Path $ToolsDir "ffprobe.exe"))) {
                $ffZip = Join-Path $DistRoot "ffmpeg-win64-lgpl.zip"
                Write-Host "Downloading BtbN FFmpeg LGPL build..." -ForegroundColor Cyan
                Invoke-WebRequest -Uri "https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-lgpl.zip" -OutFile $ffZip
                Add-Type -AssemblyName System.IO.Compression.FileSystem
                $zip = [System.IO.Compression.ZipFile]::OpenRead($ffZip)
                try {
                    foreach ($entry in $zip.Entries) {
                        if ($entry.FullName -match '[/\\]bin[/\\](ffmpeg|ffprobe)\.exe$') {
                            $target = Join-Path $ToolsDir $Matches[0].Split('/')[-1].Split('\')[-1]
                            [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $target, $true)
                        }
                    }
                } finally {
                    $zip.Dispose()
                }
                Remove-Item -Force $ffZip
            }
        }
    }

    Write-Host "Creating archive $ZipPath..." -ForegroundColor Cyan
    Compress-Archive -Path "$StageDir\*" -DestinationPath $ZipPath -Force
    Write-Host "Release bundle ready: $ZipPath" -ForegroundColor Green
} finally {
    Pop-Location
}

