# Cross-platform compile check from a Windows host.
#
# Linux is built and linked through cargo-zigbuild against an Ubuntu sysroot: the ELF binary is
# proof that the workspace compiles with a non-Windows libc and with the ALSA, udev and D-Bus
# headers the desktop backend needs. The Apple targets are only checked: linking needs the Xcode
# SDK, so a full build there is left to the macOS CI runner.
#
# Besides Zig you need cargo-zigbuild, the Rust targets, pkg-config and a sysroot:
#
#   rustup target add x86_64-unknown-linux-gnu aarch64-apple-darwin x86_64-apple-darwin
#   cargo install cargo-zigbuild --locked
#   pwsh -File tools/check-crossplat.ps1 -Zig C:\zig\zig.exe -PkgConfig C:\pkgconf\bin\pkg-config.exe -Sysroot C:\linux-sysroot
#
# See docs/dev/WSL.md for the sysroot layout (pc/, usr/include, usr/lib/x86_64-linux-gnu).
# TEMP/TMP stay inside the checkout: the host TEMP drive is small and the 16 GiB gate machine runs
# out of memory when two cargo builds overlap.

[CmdletBinding()]
param(
    [ValidateSet('all', 'linux', 'macos')]
    [string]$Targets = 'all',

    [ValidateRange(1, 64)]
    [int]$Jobs = 2,

    # glibc version Zig links against. Ubuntu 24.04 ALSA/udev libraries need 2.38 or newer; the
    # Zig default (2.28) fails with undefined stat64@GLIBC_2.33 in libasound.
    [string]$Glibc = '2.39',

    [string]$Zig,
    [string]$PkgConfig,
    [string]$Sysroot,
    [string]$TargetDir
)

$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') {
    Write-Error 'check-crossplat.ps1 drives cargo-zigbuild from a Windows host; on Linux or macOS run tools/verify.sh instead'
    exit 2
}
$Repo = Split-Path -Parent $PSScriptRoot
$script:Started = Get-Date

function Write-Step([string]$Text) {
    $elapsed = [int]((Get-Date) - $script:Started).TotalSeconds
    Write-Host ("== [{0,4}s] {1}" -f $elapsed, $Text)
}

function Stop-WithHint([string]$Message, [string]$Hint) {
    Write-Host "check-crossplat: $Message" -ForegroundColor Red
    Write-Host "hint: $Hint" -ForegroundColor Yellow
    exit 1
}

function Resolve-Tool([string]$Explicit, [string]$Environment, [string]$Command, [string]$What) {
    if ($Explicit) {
        if (-not (Test-Path -LiteralPath $Explicit)) {
            Stop-WithHint "$What was not found at '$Explicit'" "pass -$($What.Replace(' ', '')) with an existing path"
        }
        return (Resolve-Path -LiteralPath $Explicit).Path
    }
    if ($Environment) {
        $value = [Environment]::GetEnvironmentVariable($Environment)
        if ($value -and (Test-Path -LiteralPath $value)) { return (Resolve-Path -LiteralPath $value).Path }
    }
    $found = Get-Command $Command -ErrorAction SilentlyContinue
    if ($found) { return $found.Source }
    return $null
}

function Invoke-Checked {
    param(
        [Parameter(Mandatory = $true)][string[]]$Command
    )
    Write-Host ("> " + ($Command -join ' '))
    & $Command[0] @($Command[1..($Command.Count - 1)])
    if ($LASTEXITCODE -ne 0) {
        Stop-WithHint ("'{0}' exited with code {1}" -f ($Command -join ' '), $LASTEXITCODE) "fix the first error above; rerun the same command by hand"
    }
}

function Ensure-RustTarget([string]$Target) {
    $installed = & rustup target list --installed 2>&1
    if ($LASTEXITCODE -ne 0) { Stop-WithHint 'rustup is not on PATH' 'install rustup and the pinned toolchain from rust-toolchain.toml' }
    if (($installed -split "`r?`n") -contains $Target) { return }
    Invoke-Checked @('rustup', 'target', 'add', $Target)
}

function Find-ZigWrapper([string]$Target, [string]$Prefix) {
    $root = Join-Path $env:LOCALAPPDATA 'cargo-zigbuild'
    $match = Get-ChildItem -LiteralPath $root -Recurse -File -Filter "$Prefix-$Target-*" -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -notmatch '[\\/]wrappers\.bak[\\/]' } |
        Sort-Object LastWriteTime -Descending |
        Select-Object -First 1
    if (-not $match) { Stop-WithHint "cargo-zigbuild did not create a $Prefix wrapper for $Target" 'run the materialize step again with a clean cargo-zigbuild cache' }
    return $match
}

# TEMP/TMP inside the checkout: the system drive is small, and a stray lock from an interrupted
# build is easier to remove here than under %LOCALAPPDATA%.
$TempRoot = Join-Path $Repo 'target/tmp'
New-Item -ItemType Directory -Force -Path $TempRoot | Out-Null
$env:TEMP = $TempRoot
$env:TMP = $TempRoot
$env:CARGO_INCREMENTAL = '0'
$env:CARGO_PROFILE_DEV_DEBUG = '0'
if ($TargetDir) { $env:CARGO_TARGET_DIR = (New-Item -ItemType Directory -Force -Path $TargetDir).FullName }
$CargoTargetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $Repo 'target' }

Push-Location $Repo
try {
    if (-not (Get-Command cargo-zigbuild -ErrorAction SilentlyContinue)) {
        Stop-WithHint 'cargo-zigbuild is not installed' 'cargo install cargo-zigbuild --locked'
    }
    $zigPath = Resolve-Tool $Zig 'ZIG' 'zig' 'Zig'
    if (-not $zigPath) {
        Stop-WithHint 'zig is not on PATH' 'install Zig 0.17 or pass -Zig C:\path\to\zig.exe'
    }
    # cargo-zigbuild looks up "zig" on PATH, not through the ZIG variable.
    $zigDir = Split-Path -Parent $zigPath
    if (($env:PATH -split ';') -notcontains $zigDir) { $env:PATH = "$zigDir;$env:PATH" }
    $env:ZIG = $zigPath

    if ($Targets -in @('all', 'linux')) {
        Ensure-RustTarget 'x86_64-unknown-linux-gnu'
        if ($Glibc -notmatch '^\d+\.\d+$') { Stop-WithHint "-Glibc '$Glibc' is not a version like 2.39" 'pass -Glibc 2.39' }
        $pkgConfigPath = Resolve-Tool $PkgConfig 'PKG_CONFIG' 'pkg-config' 'PkgConfig'
        if (-not $pkgConfigPath) {
            Stop-WithHint 'pkg-config is not on PATH' 'install pkgconf and pass -PkgConfig C:\path\to\pkg-config.exe'
        }
        # pkg-config must run on the Windows host but answer with Linux include and lib paths.
        $env:PKG_CONFIG = $pkgConfigPath
        $env:PKG_CONFIG_ALLOW_CROSS = '1'
        $sysrootPath = $Sysroot
        if (-not $sysrootPath) { $sysrootPath = [Environment]::GetEnvironmentVariable('SPARK_LINUX_SYSROOT') }
        if (-not $sysrootPath) { $sysrootPath = Join-Path $Repo 'target/linux-sysroot' }
        if (-not (Test-Path -LiteralPath $sysrootPath)) {
            Stop-WithHint "no Linux sysroot at '$sysrootPath'" 'prepare one as described in docs/dev/WSL.md, then pass -Sysroot'
        }
        $sysrootPath = (Resolve-Path -LiteralPath $sysrootPath).Path
        $pc = Join-Path $sysrootPath 'pc'
        if (-not (Test-Path -LiteralPath $pc)) {
            Stop-WithHint "the sysroot has no pc/ directory: $sysrootPath" 'generate alsa.pc, libudev.pc and dbus-1.pc as shown in docs/dev/WSL.md'
        }
        $env:PKG_CONFIG_LIBDIR = $pc
        $env:PKG_CONFIG_PATH = $pc
        $linuxTarget = "x86_64-unknown-linux-gnu.$Glibc"
        Write-Step "Linux build for $linuxTarget (Zig $zigPath)"
        Invoke-Checked @('cargo', 'zigbuild', '--workspace', '--locked', '--target', $linuxTarget, '-j', "$Jobs")

        $binary = Join-Path $CargoTargetDir "x86_64-unknown-linux-gnu/debug/spark"
        if (-not (Test-Path -LiteralPath $binary)) {
            Stop-WithHint "the Linux build produced no CLI at $binary" 'inspect the cargo output above'
        }
        $magic = [System.IO.File]::ReadAllBytes($binary)[0..3]
        if (-not ($magic[0] -eq 0x7F -and $magic[1] -eq 0x45 -and $magic[2] -eq 0x4C -and $magic[3] -eq 0x46)) {
            Stop-WithHint "$binary is not an ELF executable" 'the linker may have fallen back to the host toolchain'
        }
        Write-Step "Linux ELF verified: $binary"
    }

    if ($Targets -in @('all', 'macos')) {
        foreach ($macTarget in @('aarch64-apple-darwin', 'x86_64-apple-darwin')) {
            Ensure-RustTarget $macTarget
            # Materialize the wrapper first: cargo-zigbuild owns the Zig invocation and the ar path,
            # and a library build needs no Apple frameworks. The real check then reuses them.
            Write-Step "Apple wrappers for $macTarget"
            Invoke-Checked @('cargo', 'zigbuild', '--locked', '-p', 'spark-core', '--lib', '--target', $macTarget, '-j', "$Jobs")
            $cc = Find-ZigWrapper $macTarget 'zigcc'
            $cxx = Find-ZigWrapper $macTarget 'zigcxx'
            $ar = Join-Path $cc.Directory.FullName 'ar.exe'
            if (-not (Test-Path -LiteralPath $ar)) { Stop-WithHint "no ar.exe next to the $macTarget wrapper" 'reinstall cargo-zigbuild and delete its cache' }
            $suffix = $macTarget.Replace('-', '_')
            Set-Item -Path "env:CC_$suffix" -Value $cc.FullName
            Set-Item -Path "env:CXX_$suffix" -Value $cxx.FullName
            Set-Item -Path "env:AR_$suffix" -Value $ar
            $env:MACOSX_DEPLOYMENT_TARGET = '11.0'
            Write-Step "macOS check for $macTarget (linking needs the Xcode SDK and is left to CI)"
            Invoke-Checked @('cargo', 'check', '--workspace', '--locked', '--target', $macTarget, '-j', "$Jobs")
        }
    }

    Write-Step 'cross-platform check passed'
}
finally {
    Pop-Location
}
