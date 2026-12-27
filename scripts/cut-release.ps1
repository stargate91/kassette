param(
    [Parameter(Mandatory = $true)]
    [string]$Version,
    [switch]$NoPush,
    [switch]$AllowDirty
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $RepoRoot

try {
    $CleanVersion = $Version.Trim().TrimStart('v')
    if ($CleanVersion -notmatch '^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$') {
        throw "Invalid semantic version '$Version'. Expected e.g. 0.1.1 or 0.2.0-rc.1"
    }
    $Tag = "v$CleanVersion"

    if (-not $AllowDirty) {
        $status = git status --porcelain
        if ($LASTEXITCODE -ne 0) { throw "git status failed" }
        if (-not [string]::IsNullOrWhiteSpace(($status | Out-String))) {
            throw "Working tree is not clean. Commit or stash changes first, or pass -AllowDirty."
        }
    }

    git rev-parse -q --verify "refs/tags/$Tag" *> $null
    if ($LASTEXITCODE -eq 0) {
        throw "Tag '$Tag' already exists locally."
    }

    $cargoPath = Join-Path $RepoRoot "Cargo.toml"
    $cargoContent = Get-Content $cargoPath -Raw
    $regex = [regex]'(?ms)(\[workspace\.package\].*?^version\s*=\s*")([^"]+)(")'
    $match = $regex.Match($cargoContent)
    if (-not $match.Success) {
        throw "Could not find [workspace.package].version in Cargo.toml"
    }

    $currentVersion = $match.Groups[2].Value
    if ($currentVersion -ne $CleanVersion) {
        Write-Host "Updating workspace version $currentVersion -> $CleanVersion..." -ForegroundColor Cyan
        $updated = $regex.Replace($cargoContent, "`${1}$CleanVersion`${3}", 1)
        [System.IO.File]::WriteAllText($cargoPath, $updated, [System.Text.UTF8Encoding]::new($false))

        Write-Host "Refreshing Cargo.lock..." -ForegroundColor Cyan
        cargo check -p kassette
        if ($LASTEXITCODE -ne 0) {
            throw "cargo check -p kassette failed after version bump"
        }

        git add Cargo.toml Cargo.lock
        if ($LASTEXITCODE -ne 0) { throw "git add failed" }
        git commit -m "chore: release $Tag"
        if ($LASTEXITCODE -ne 0) { throw "git commit failed" }
    } else {
        Write-Host "Workspace version is already $CleanVersion; skipping bump commit." -ForegroundColor Yellow
    }

    Write-Host "Creating tag $Tag..." -ForegroundColor Cyan
    git tag -a $Tag -m "Release $Tag"
    if ($LASTEXITCODE -ne 0) { throw "git tag failed" }

    if (-not $NoPush) {
        $branch = (git rev-parse --abbrev-ref HEAD).Trim()
        Write-Host "Pushing $branch and $Tag to origin..." -ForegroundColor Cyan
        git push origin $branch
        if ($LASTEXITCODE -ne 0) { throw "git push $branch failed" }
        git push origin $Tag
        if ($LASTEXITCODE -ne 0) { throw "git push $Tag failed" }
        Write-Host "Tag $Tag pushed. GitHub Actions will build and publish the release." -ForegroundColor Green
    } else {
        Write-Host "Created tag $Tag locally (-NoPush set). Run: git push origin HEAD && git push origin $Tag" -ForegroundColor Yellow
    }
} finally {
    Pop-Location
}

