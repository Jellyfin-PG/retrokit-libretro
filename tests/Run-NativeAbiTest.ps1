param([Parameter(Mandatory=$true)][string]$Upstream)
$ErrorActionPreference='Stop'
$source=(Resolve-Path -LiteralPath $Upstream).Path.Replace('\','/')
$root=Split-Path $PSScriptRoot -Parent
$revision=(Get-Content -Raw -LiteralPath (Join-Path $root 'PLAY-UPSTREAM.lock')).Trim()
if($revision -cnotmatch '^[0-9a-f]{40}$'){throw 'Invalid Play! revision'}
$build=Join-Path $env:TEMP ('retrokit-libretro-check-'+[Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $build | Out-Null
$header=git -c "safe.directory=$source" -C $source show "${revision}:Source/ui_libretro/ext/libretro.h"
if($LASTEXITCODE -ne 0){throw 'Cannot read pinned libretro.h'}
[IO.File]::WriteAllLines((Join-Path $build 'libretro.h'),[string[]]$header)
Push-Location $root
try {
    cargo build --offline --locked --workspace
    if($LASTEXITCODE -ne 0){throw 'Rust DLL build failed'}
} finally {Pop-Location}
$vswhere=Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
$vs=& $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if(!$vs){throw 'Visual Studio C build tools are required for the independent host'}
Import-Module (Join-Path $vs 'Common7/Tools/Microsoft.VisualStudio.DevShell.dll')
Enter-VsDevShell -VsInstallPath $vs -SkipAutomaticLocation -DevCmdArguments '-arch=x64 -host_arch=x64'
$rust=Join-Path $root 'target/debug'
Copy-Item -LiteralPath (Join-Path $rust 'retrokit_test_core.dll') -Destination $build
Push-Location $build
try{
    cl.exe /nologo /W4 /WX /std:c11 /I . (Join-Path $PSScriptRoot 'abi-host.c') (Join-Path $rust 'retrokit_test_core.dll.lib') /Fe:abi-host.exe
    if($LASTEXITCODE -ne 0){throw 'C ABI host did not build or link'}
    & (Join-Path $build 'abi-host.exe')
    if($LASTEXITCODE -ne 0){throw 'C ABI assertions failed'}
} finally {Pop-Location}
