param(
    [Parameter(Mandatory=$true)][string]$RetroArch,
    [string]$CoreDll = (Join-Path (Split-Path $PSScriptRoot -Parent) 'target/debug/retrokit_test_core.dll')
)
$ErrorActionPreference = 'Stop'
$retroarch = (Resolve-Path -LiteralPath $RetroArch).Path
$core = (Resolve-Path -LiteralPath $CoreDll).Path
$root = Join-Path $env:TEMP ('rk-libretro-live-'+[Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $root | Out-Null

foreach ($speed in @('normal', 'fast')) {
    $out = Join-Path $root $speed
    New-Item -ItemType Directory -Path $out | Out-Null
    # RetroArch's portable build resolves some write paths beside its EXE
    # even with -c. Do not run the user's installed copy in place.
    $isolatedExe = Join-Path $out 'retroarch.exe'
    Copy-Item -LiteralPath $retroarch -Destination $isolatedExe
    Get-ChildItem -LiteralPath (Split-Path $retroarch -Parent) -File -Filter '*.dll' | ForEach-Object {
        Copy-Item -LiteralPath $_.FullName -Destination $out
    }
    $fixture = Join-Path $out 'fixture.rkabi'
    [IO.File]::WriteAllBytes($fixture, [Text.Encoding]::ASCII.GetBytes('RKABI'))
    $config = Join-Path $out 'retroarch.cfg'
    $options = Join-Path $out 'retroarch-core-options.cfg'
    @(
        'video_driver = "null"',
        'audio_driver = "null"',
        'input_driver = "null"',
        'input_joypad_driver = "null"',
        'menu_driver = "null"',
        'config_save_on_exit = "false"',
        'savestate_auto_save = "false"',
        'savestate_auto_load = "false"',
        'global_core_options = "true"',
        'game_specific_options = "false"',
        'history_list_enable = "false"',
        'cheevos_enable = "false"',
        'savefiles_in_content_dir = "false"',
        ('core_options_path = "'+$options.Replace('\','/')+'"'),
        ('savefile_directory = "'+$out.Replace('\','/')+'"'),
        ('savestate_directory = "'+$out.Replace('\','/')+'"')
    ) | Set-Content -LiteralPath $config -Encoding utf8
    ('rkabi_speed = "'+$speed+'"') | Set-Content -LiteralPath $options -Encoding utf8
    $stderr = Join-Path $out 'stderr.log'
    $launchArgs = @('-v','-c',('"'+$config+'"'),'-L',('"'+$core+'"'),'--max-frames','12',('"'+$fixture+'"'))
    $process = Start-Process -FilePath $isolatedExe -ArgumentList $launchArgs -WorkingDirectory $out -RedirectStandardOutput (Join-Path $out 'stdout.log') -RedirectStandardError $stderr -WindowStyle Hidden -PassThru
    if (!$process.WaitForExit(20000)) {
        Stop-Process -Id $process.Id
        throw "RetroArch timed out; logs at $out"
    }
    if ($process.ExitCode -ne 0) { throw "RetroArch exited $($process.ExitCode); logs at $out" }
    $save = Get-ChildItem -LiteralPath $out -Recurse -Filter 'fixture.srm' | Select-Object -First 1
    if (!$save) { throw "No SRAM produced; logs at $out" }
    $bytes = [IO.File]::ReadAllBytes($save.FullName)
    if ($bytes.Length -ne 8) { throw "Unexpected SRAM size; logs at $out" }
    if ([BitConverter]::ToUInt32($bytes, 4) -ne 12) { throw "Wrong frame count; logs at $out" }
    $expected = [byte]($speed -eq 'fast')
    if ($bytes[1] -ne $expected) { throw "RetroArch did not apply $speed; logs at $out" }
    Write-Output "PASS: RetroArch applied $speed, ran 12 Rust-core frames, and wrote 8-byte SRAM."
}
