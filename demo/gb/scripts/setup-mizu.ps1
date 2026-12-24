param(
    [switch]$CheckOnly
)

$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
$LockFile = Join-Path $Root "MIZU-UPSTREAM.lock"
$PatchFile = Join-Path $Root "patches\mizu-core.patch"
$VendorDir = Join-Path $Root "vendor\mizu"
$RepoUrl = "https://github.com/Amjad50/mizu.git"

$Pin = (Get-Content -Raw $LockFile).Trim()
if ($Pin -notmatch "^[0-9a-f]{40}$") {
    throw "Invalid commit SHA in MIZU-UPSTREAM.lock: '$Pin'"
}

if (-not (Test-Path (Join-Path $VendorDir ".git"))) {
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $VendorDir) | Out-Null
    Write-Host "Cloning $RepoUrl..."
    git clone --no-checkout $RepoUrl $VendorDir
    if ($LASTEXITCODE -ne 0) { throw "git clone failed" }
}

$Current = (git -C $VendorDir rev-parse HEAD 2>$null)
$NeedsCheckout = -not (Test-Path (Join-Path $VendorDir "mizu-core\Cargo.toml"))
if ($Current -ne $Pin) {
    Write-Host "Fetching pinned commit $Pin..."
    git -C $VendorDir fetch --depth 1 origin $Pin
    if ($LASTEXITCODE -ne 0) { throw "git fetch failed for $Pin" }
    $NeedsCheckout = $true
}
if ($NeedsCheckout) {
    git -C $VendorDir checkout --force --detach $Pin
    if ($LASTEXITCODE -ne 0) { throw "git checkout failed for $Pin" }
}

# Reset tracked files to clean upstream state before applying patch.
git -C $VendorDir checkout -- .
if ($LASTEXITCODE -ne 0) { throw "git checkout -- . failed" }

Write-Host "Checking patch against $Pin..."
git -C $VendorDir apply --check $PatchFile
if ($LASTEXITCODE -ne 0) { throw "Patch does not apply cleanly to $Pin" }

if ($CheckOnly) {
    Write-Host "OK: patch applies cleanly to $Pin"
    exit 0
}

git -C $VendorDir apply $PatchFile
if ($LASTEXITCODE -ne 0) { throw "git apply failed" }

Write-Host "OK: vendor/mizu is at $Pin with patches/mizu-core.patch applied."
