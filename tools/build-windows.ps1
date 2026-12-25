# Builds Cosmos apps for x64 on Windows itself, with the same toolchain as tools/build-all.sh (llvm-mingw, gnullvm).
#
#   tools\build-windows.ps1 -LlvmMingw C:\llvm-mingw [-Apps taskbar,desktop] [-Test]
#
# Needs Rust 1.97 or newer with rust-src, llvm-mingw (UCRT, the x86_64 Windows build from
# https://github.com/mstorsjo/llvm-mingw) and Python for the licence list. -LlvmMingw can also come from LLVM_MINGW.
# Results: out\x64\Galaxy<App>\, like build-all.sh. With -Test it runs each app's tests instead of building it.
# Tried on Windows 10 22H2 with the apps listed in the default below; see docs/WINDOWS-10.md.
param([string]$LlvmMingw = $env:LLVM_MINGW,
      [string[]]$Apps = @('taskbar', 'desktop', 'files', 'settings', 'tasks'),
      [switch]$Test)
$ErrorActionPreference = 'Stop'
$special = @('chat', 'display', 'galaxy-update', 'lockbar', 'lounge', 'messenger', 'music', 'play', 'share', 'video', 'write')
if ($Test) { $special = @($special | Where-Object { $_ -ne 'galaxy-update' }) } # its tests need nothing extra
$other = @($Apps | Where-Object { $special -contains $_ })
if ($other) { throw "Not covered by this script yet (extra files or other program names): $($other -join ', '). Use tools/build-all.sh for them." }
if (-not $LlvmMingw -or -not (Test-Path "$LlvmMingw\bin\x86_64-w64-mingw32-clang.exe")) {
    throw 'llvm-mingw not found: pass -LlvmMingw <folder> or set LLVM_MINGW (the folder that holds bin\x86_64-w64-mingw32-clang.exe).'
}
$root = Split-Path $PSScriptRoot
$t = 'x86_64-pc-windows-gnullvm'
$tc = (Resolve-Path -LiteralPath $LlvmMingw).ProviderPath
$env:Path = "$tc\bin;$env:Path"
$env:RUSTC_BOOTSTRAP = '1'
$env:LLVM_MINGW = $tc
$env:WINDRES = "$tc\bin\llvm-windres.exe"
# these win over the /opt/llvm-mingw paths in each app's .cargo/config.toml
$env:CC_x86_64_pc_windows_gnullvm = "$tc\bin\x86_64-w64-mingw32-clang.exe"
$env:CXX_x86_64_pc_windows_gnullvm = "$tc\bin\x86_64-w64-mingw32-clang++.exe"
$env:AR_x86_64_pc_windows_gnullvm = "$tc\bin\llvm-ar.exe"
$targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "$root\target\x64" }
# Cargo runs from each app directory. Resolve relative paths before changing location.
$targetDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($targetDir)
# no folder names of this PC in the programs
$sys = (rustc --print sysroot)
$env:CC_SHELL_ESCAPED_FLAGS = '1'
$cc = '"-ffile-prefix-map={0}=cosmos" "-ffile-prefix-map={1}=home"' -f $root, $env:USERPROFILE
$env:CFLAGS = $cc; $env:CXXFLAGS = $cc
# crt-static also links libunwind in, so no libunwind.dll is needed beside the programs
$flags = "['-C','target-cpu=x86-64-v3','-C','target-feature=+crt-static','--remap-path-prefix=$root=cosmos','--remap-path-prefix=$env:USERPROFILE=home','--remap-path-prefix=$sys=rust']".Replace('\', '\\')
$linker = "$tc\bin\x86_64-w64-mingw32-clang.exe".Replace('\', '\\')
$common = @('--locked', '-Zbuild-std=std,panic_abort', '--target', $t, '--target-dir', $targetDir,
            '--config', "target.$t.linker='$linker'", '--config', "target.$t.rustflags=$flags")
New-Item -ItemType Directory -Force $targetDir | Out-Null
$failed = @()

function Invoke-Cargo([string]$dir, [string[]]$cargoArgs, [string]$log) {
    Push-Location $dir
    try { & cargo @cargoArgs *>> $log; return $LASTEXITCODE -eq 0 } finally { Pop-Location }
}

foreach ($app in $Apps) {
    $dir = "$root\apps\$app"
    $log = "$targetDir\$app.log"; Remove-Item $log -ErrorAction SilentlyContinue
    if ($Test) {
        # like the build, but without LTO and with unwinding, so the tests build fast and can catch panics
        $kind = if ($app -eq 'galaxy-update') { @('--tests', '--no-fail-fast') } elseif (Test-Path "$dir\src\lib.rs") { '--lib' } else { '--bins' }
        $ok = Invoke-Cargo $dir (@('test', '--release') + $common + @('--config', "profile.release.panic='unwind'", '--config', 'profile.release.lto=false',
                                  '--config', 'profile.release.codegen-units=16') + $kind) $log
        $results = @(Select-String -Path $log -Pattern '^test result')
        if ($app -ne 'galaxy-update') { $results = @($results | Select-Object -Last 1) }
        "{0}: {1} {2}" -f $app, $(if ($ok) { 'ok' } else { 'FAILED' }), ($results.Line -join "`n    ")
        if (-not $ok) { $failed += $app }
        continue
    }
    $ok = Invoke-Cargo $dir (@('build', '--release') + $common) $log
    # the guard that starts Explorer when the taskbar is missing
    if ($ok -and $app -eq 'taskbar') { $ok = Invoke-Cargo "$root\apps\taskbar-guard" (@('build', '--release') + $common) $log }
    if (-not $ok) { "${app}: FAILED, see $log"; $failed += $app; continue }
    $built = "$targetDir\$t\release"
    $id = (Get-Culture).TextInfo.ToTitleCase($app)
    $out = "$root\out\x64\Galaxy$id"
    Remove-Item -Recurse -Force $out -ErrorAction SilentlyContinue; New-Item -ItemType Directory -Force $out | Out-Null
    $exes = if ($app -eq 'taskbar') { @('GalaxyTaskbar.exe', 'GalaxyShellGuard.exe') } else { @("Galaxy$id.exe") }
    foreach ($e in $exes) { Copy-Item "$built\$e" $out; & "$tc\bin\llvm-strip.exe" "$out\$e"; if ($LASTEXITCODE -ne 0) { throw "Cannot strip $e" } }
    # what tools/app-files.sh puts beside these apps
    foreach ($f in @("$dir\HOW TO USE.md", "$dir\dist\HOW TO USE.md")) { if (Test-Path $f) { Copy-Item $f $out } }
    switch ($app) {
        'taskbar' { Copy-Item "$root\apps\share\dist\LICENSE.txt", "$root\apps\share\dist\THIRD-PARTY-NOTICES.txt" $out; Copy-Item -Recurse "$dir\identity" $out }
        'files' { New-Item -ItemType Directory -Force "$out\licences" | Out-Null; Copy-Item "$dir\vendor\unrar\license.txt" "$out\licences\unrar.txt" }
    }
    if (-not (Test-Path "$out\LICENSE.txt")) { Copy-Item "$root\LICENSE" "$out\LICENSE.txt" }
    & python -I "$root\tools\third_party.py" x64 $app $out
    if ($LASTEXITCODE -ne 0) { "${app}: licence list missing"; $failed += $app; continue }
    "${app}: done"
}
if ($failed) { "Failed: $($failed -join ' ')"; exit 1 }
