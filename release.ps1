# Makes the files for a GitHub release in target\publish: the program and the licenses of what is built into it.
# Needs what setup.ps1 made. It builds in a folder of its own, so the first time takes a few minutes.
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$out = 'target\publish'
$build = 'target\publish-build'
$native = 'vcpkg_installed\x64-windows-nyaa\share'
New-Item -ItemType Directory -Force $out | Out-Null

# Without this the program contains the paths of this computer, with your Windows user name in them.
$saved = $env:CARGO_ENCODED_RUSTFLAGS, $env:CFLAGS, $env:CXXFLAGS
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$PSScriptRoot=.", "--remap-path-prefix=$env:USERPROFILE=~" -join [char]0x1f
$env:CFLAGS = $env:CXXFLAGS = "/d1trimfile:$env:USERPROFILE\"
try {
    cargo build --release --locked --target-dir $build
    if ($LASTEXITCODE) { throw 'The build failed' }
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS, $env:CFLAGS, $env:CXXFLAGS = $saved
}
$program = [IO.File]::ReadAllBytes("$PSScriptRoot\$build\release\anicookie.exe")
$text = [Text.Encoding]::GetEncoding(28591).GetString($program)
if ($text.IndexOf("\Users\$env:USERNAME\", [StringComparison]::OrdinalIgnoreCase) -ge 0) {
    throw 'The program still contains a path with your user name'
}
Copy-Item "$build\release\anicookie.exe" $out

# Everything that ends up in the program, so not what is only for building or testing.
$meta = cargo metadata --format-version 1 --locked --filter-platform x86_64-pc-windows-msvc | ConvertFrom-Json
if ($LASTEXITCODE) { throw 'Could not list the libraries' }
$packages = @{}; foreach ($p in $meta.packages) { $packages[$p.id] = $p }
$nodes = @{}; foreach ($n in $meta.resolve.nodes) { $nodes[$n.id] = $n }
$used = @{}
$todo = [Collections.Generic.Stack[string]]::new()
$todo.Push($meta.resolve.root)
while ($todo.Count) {
    $id = $todo.Pop()
    if ($used[$id]) { continue }
    $used[$id] = $true
    foreach ($d in $nodes[$id].deps) {
        if ($d.dep_kinds | Where-Object { $null -eq $_.kind }) { $todo.Push($d.pkg) }
    }
}
$used.Remove($meta.resolve.root)
$libraries = $used.Keys | ForEach-Object { $packages[$_] } | Sort-Object name, version

# The same text is often used by many, so each is kept once with the names it is for.
$texts = [ordered]@{}
function Add-Text([string]$name, [string]$file) {
    $text = ([IO.File]::ReadAllText((Resolve-Path $file).ProviderPath) -replace "`r`n", "`n").Trim()
    if (-not $texts.Contains($text)) { $texts[$text] = [Collections.Generic.List[string]]::new() }
    if (-not $texts[$text].Contains($name)) { $texts[$text].Add($name) }
}
Add-Text 'libtorrent' "$native\libtorrent\copyright"
Add-Text 'OpenSSL' "$native\openssl\copyright"
Add-Text 'Boost' "$native\boost-headers\copyright"
# Not every library comes with its text; then it is the standard one of its license.
$standard = "$(rustc --print sysroot)\share\doc\rust\licenses"
foreach ($p in $libraries) {
    $name = "$($p.name) $($p.version)"
    $folder = Split-Path $p.manifest_path
    $files = @(Get-ChildItem $folder -File | Where-Object Name -Match '^(licen[sc]e|unlicense|copying|notice|copyright)')
    $files += @(Get-ChildItem "$folder\fonts" -File -Filter *.txt -ErrorAction SilentlyContinue)
    foreach ($f in $files) { Add-Text $name $f.FullName }
    if (-not ($files | Where-Object DirectoryName -EQ $folder)) {
        if ($p.license -match 'Apache-2\.0') { Add-Text $name "$standard\Apache-2.0.txt" }
        elseif ($p.license -match 'BSL-1\.0') { Add-Text $name "$native\boost-headers\copyright" }
        else { throw "No license text for $name ($($p.license))" }
    }
}
Add-Text 'The Rust standard library' "$standard\Apache-2.0.txt"
Add-Text 'The Rust standard library' "$standard\Unicode-3.0.txt"
Add-Text 'The Rust standard library' "$standard\LLVM-exception.txt"

$line = '=' * 80
$notices = @(
    'AniCookie contains the libraries below. Each is under its own license.', ''
    'libtorrent (BSD-3-Clause)  https://libtorrent.org'
    'OpenSSL (Apache-2.0)  https://www.openssl.org'
    'Boost (BSL-1.0)  https://www.boost.org'
    'The Rust standard library (MIT OR Apache-2.0)  https://www.rust-lang.org'
    foreach ($p in $libraries) {
        $source = if ($p.repository) { $p.repository } else { "https://crates.io/crates/$($p.name)" }
        "$($p.name) $($p.version) ($($p.license))  $source"
    }
    foreach ($t in $texts.GetEnumerator()) { '', $line, "For: $($t.Value -join ', ')", $line, '', $t.Key }
) | ForEach-Object { $_ }
[IO.File]::WriteAllText("$PSScriptRoot\$out\THIRD-PARTY-NOTICES.txt", (($notices -join "`n") -replace "`n", "`r`n") + "`r`n")
Write-Host "Done. Attach both files in $out to the release."
