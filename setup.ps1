# Fetches vcpkg into this folder and builds libtorrent with it. Nothing is installed system-wide.
# Needs git and Visual Studio with the "Desktop development with C++" workload.
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
if (-not (Test-Path .vcpkg\.git)) {
    git clone https://github.com/microsoft/vcpkg .vcpkg
    if ($LASTEXITCODE) { throw 'Could not download vcpkg' }
}
if (-not (Test-Path .vcpkg\vcpkg.exe)) {
    & .\.vcpkg\bootstrap-vcpkg.bat -disableMetrics
    if ($LASTEXITCODE) { throw 'Could not set up vcpkg' }
}
# If cmd.exe is set to auto-run a program (such as fastfetch), vcpkg's cleaned-up PATH cannot find
# it and every build step fails. Give the build a do-nothing stand-in; the setting is not changed.
$auto = foreach ($k in 'HKCU:', 'HKLM:') {
    (Get-ItemProperty "$k\Software\Microsoft\Command Processor" -ErrorAction SilentlyContinue).AutoRun
}
$shim = Join-Path $PSScriptRoot '.vcpkg\autorun-shim'
New-Item -ItemType Directory -Force $shim | Out-Null
foreach ($a in $auto) {
    if ($a -match '^[\w-]+$') { Set-Content "$shim\$a.cmd" '@exit /b 0' }
}
$git = Split-Path (Get-Command git).Source
$savedPath = $env:PATH
$env:PATH = "$shim;$env:SystemRoot\System32;$env:SystemRoot;$env:SystemRoot\System32\Wbem;$env:SystemRoot\System32\WindowsPowerShell\v1.0;$git"
$env:VCPKG_KEEP_ENV_VARS = 'PATH'
& .\.vcpkg\vcpkg.exe install --triplet x64-windows-nyaa --overlay-triplets=triplets `
    --x-install-root=vcpkg_installed --disable-metrics --clean-buildtrees-after-build
$code = $LASTEXITCODE
$env:PATH = $savedPath
if ($code) { throw 'Building libtorrent failed' }
Write-Host 'Done. Now run: cargo run --release'
