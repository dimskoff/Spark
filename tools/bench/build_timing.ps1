<#
.SYNOPSIS
  Measures the Windows desktop build loop on this machine.

.DESCRIPTION
  Records, as JSON next to the logs:
    * a cold release build of the workspace in a fresh CARGO_TARGET_DIR (seconds, sampled peak memory,
      size on disk),
    * the same build again with nothing changed (warm no-op),
    * the workspace rebuild after touching crates/spark-cli/src/main.rs (compile and link the changed crate),
    * the first `-p spark-cli` build in that target: a package build selects a different feature set than
      the workspace build, so cargo recompiles the shared dependency graph (the cost the release gate pays),
    * edit-to-frame: the wall time of `spark screenshot --frames 1` on a tiny game.

  Peak memory is the largest sum of working sets of cargo and its descendants, sampled every ~2 seconds;
  it is an approximation, not a high-water mark of a single allocation.

  The evaluation machine is the Windows desktop target, so this probe is PowerShell. It deletes the
  temporary target directory and the game when it finishes; pass -KeepTarget to keep them.

.EXAMPLE
  powershell -NoProfile -File tools/bench/build_timing.ps1 -OutDir target/evidence/perf
#>
param(
    [string]$OutDir = "",
    [string]$TargetDir = "",
    [int]$Jobs = 4,
    [string]$Toolchain = "1.99.1",
    [switch]$KeepTarget
)

$ErrorActionPreference = "Stop"
$repo = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
if (-not $OutDir) { $OutDir = Join-Path $repo "target\bench" }
if (-not [IO.Path]::IsPathRooted($OutDir)) { $OutDir = Join-Path $repo $OutDir }
if (-not $TargetDir) { $TargetDir = Join-Path $repo "target\bench-cold" }
if (-not [IO.Path]::IsPathRooted($TargetDir)) { $TargetDir = Join-Path $repo $TargetDir }
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$OutDir = (Resolve-Path $OutDir).Path

# The game that edit-to-frame renders; a cube is enough to initialize the renderer and draw.
$game = Join-Path ([IO.Path]::GetTempPath()) ("spark-bench-game-" + [Guid]::NewGuid().ToString("N").Substring(0, 8))
$main = @'
function start()
    spawn(Mesh.cube(), "red", { name = "box" })
end
'@

$env:CARGO_INCREMENTAL = "0"
$env:CARGO_TARGET_DIR = $TargetDir
$cargo = (Get-Command cargo).Source
$utf8 = New-Object System.Text.UTF8Encoding($false)

function Get-TreeWorkingSet {
    param([int]$RootId)
    $procs = @(Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId, WorkingSetSize -ErrorAction SilentlyContinue)
    if ($procs.Count -eq 0) { return 0 }
    $children = @{}
    $byId = @{}
    foreach ($p in $procs) {
        $byId[[int]$p.ProcessId] = $p
        $parent = [int]$p.ParentProcessId
        if (-not $children.ContainsKey($parent)) { $children[$parent] = New-Object System.Collections.ArrayList }
        [void]$children[$parent].Add([int]$p.ProcessId)
    }
    $sum = [int64]0
    $seen = @{}
    $queue = New-Object System.Collections.Queue
    $queue.Enqueue($RootId)
    while ($queue.Count -gt 0) {
        $id = [int]$queue.Dequeue()
        if ($seen.ContainsKey($id)) { continue }
        $seen[$id] = $true
        if ($byId.ContainsKey($id)) { $sum += [int64]$byId[$id].WorkingSetSize }
        if ($children.ContainsKey($id)) {
            foreach ($child in $children[$id]) { $queue.Enqueue([int]$child) }
        }
    }
    return $sum
}

function Invoke-Timed {
    param([string]$Label, [string[]]$Arguments)
    $log = Join-Path $script:OutDir "$Label.log"
    $err = Join-Path $script:OutDir "$Label.err.log"
    Write-Host ("== {0}: cargo {1}" -f $Label, ($Arguments -join " "))
    # Start-Process -PassThru does not expose ExitCode in this PowerShell; a ProcessStartInfo does. The async reads
    # keep a chatty cargo from filling the pipe and deadlocking while the loop samples memory.
    $info = New-Object System.Diagnostics.ProcessStartInfo
    $info.FileName = $script:cargo
    $info.Arguments = (($Arguments | ForEach-Object { if ($_ -match '\s') { '"{0}"' -f $_ } else { $_ } }) -join " ")
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.CreateNoWindow = $true
    $process = [System.Diagnostics.Process]::Start($info)
    $stdout = $process.StandardOutput.ReadToEndAsync()
    $stderr = $process.StandardError.ReadToEndAsync()
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $peak = [int64]0
    while ($true) {
        try {
            $now = Get-TreeWorkingSet $process.Id
            if ($now -gt $peak) { $peak = $now }
        } catch {
            # A process can exit while its tree is being read; the next check ends the loop.
        }
        if ($process.WaitForExit(2000)) { break }
    }
    $process.WaitForExit()
    $watch.Stop()
    [IO.File]::WriteAllText($log, $stdout.Result, $utf8)
    [IO.File]::WriteAllText($err, $stderr.Result, $utf8)
    $code = $process.ExitCode
    $result = [pscustomobject]@{
        label   = $Label
        command = ("cargo " + ($Arguments -join " "))
        seconds = [math]::Round($watch.Elapsed.TotalSeconds, 2)
        peak_mib = [math]::Round($peak / 1MB, 1)
        exit    = $code
    }
    Write-Host ("   {0:N2} s, sampled peak {1:N0} MiB, exit {2}" -f $result.seconds, $result.peak_mib, $code)
    if ($code -ne 0) {
        Get-Content $err -Tail 20 | ForEach-Object { Write-Host "   $_" }
        throw "$Label failed with exit $code (see $log and $err)"
    }
    return $result
}

$results = [ordered]@{}
try {
    $cpu = Get-CimInstance Win32_Processor | Select-Object -First 1
    $system = Get-CimInstance Win32_ComputerSystem
    $os = Get-CimInstance Win32_OperatingSystem
    $rustc = (& rustc "+$Toolchain" -vV) -join "`n"
    $results.machine = [ordered]@{
        os = $os.Caption
        os_version = $os.Version
        cpu = $cpu.Name
        cores = [int]$cpu.NumberOfCores
        threads = [int]$cpu.NumberOfLogicalProcessors
        ram_gib = [math]::Round($system.TotalPhysicalMemory / 1GB, 1)
    }
    $results.toolchain = ($rustc -split "`n")[0]
    $results.jobs = $Jobs
    $results.target_dir = $TargetDir

    if (Test-Path $TargetDir) { Remove-Item -Recurse -Force $TargetDir }
    $build = @("+$Toolchain", "build", "--locked", "--release", "--workspace", "-j", "$Jobs")
    $results.cold_build = Invoke-Timed "cold-build" $build
    $results.warm_build = Invoke-Timed "warm-build" $build

    # Recompiling the changed crate and linking its binary, with the feature set the workspace build already used.
    $touch = Join-Path $repo "crates\spark-cli\src\main.rs"
    (Get-Item $touch).LastWriteTime = Get-Date
    $results.relink = Invoke-Timed "relink-after-touch" $build
    # A package build selects a different feature set, so cargo cannot reuse most of the workspace artifacts.
    $results.cli_feature_set = Invoke-Timed "cli-only-after-workspace" @("+$Toolchain", "build", "--locked", "--release", "-p", "spark-cli", "-j", "$Jobs")

    $spark = Join-Path $TargetDir "release\spark.exe"
    if (-not (Test-Path $spark)) { throw "no $spark after the build" }
    $results.binary_bytes = (Get-Item $spark).Length
    $results.target_gib = [math]::Round(((Get-ChildItem $TargetDir -Recurse -File | Measure-Object Length -Sum).Sum / 1GB), 2)

    & $spark new $game --template empty | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "spark new failed" }
    [IO.File]::WriteAllText((Join-Path $game "main.luau"), $main, $utf8)
    Push-Location $game
    try {
        # One warm-up run pays for the GPU and shader caches; the runs after it are what an author waits for.
        & $spark screenshot . --frames 1 --size 640x360 --out shot.png --json | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "the warm-up screenshot failed" }
        $runs = @()
        for ($i = 0; $i -lt 5; $i++) {
            $watch = [Diagnostics.Stopwatch]::StartNew()
            & $spark screenshot . --frames 1 --size 640x360 --out shot.png --json | Out-Null
            $watch.Stop()
            if ($LASTEXITCODE -ne 0) { throw "screenshot run $i failed" }
            $runs += [math]::Round($watch.Elapsed.TotalSeconds, 2)
        }
        $sorted = $runs | Sort-Object
        $results.edit_to_frame = [ordered]@{
            command = "spark screenshot . --frames 1 --size 640x360"
            runs = $runs
            median_seconds = $sorted[[int]($sorted.Count / 2)]
            min_seconds = $sorted[0]
            max_seconds = $sorted[-1]
        }
        Write-Host ("== edit-to-frame: {0:N2} s median ({1:N2}-{2:N2} s), runs {3}" -f `
            $results.edit_to_frame.median_seconds, $results.edit_to_frame.min_seconds, `
            $results.edit_to_frame.max_seconds, ($runs -join ", "))
    } finally {
        Pop-Location
    }

    $json = $results | ConvertTo-Json -Depth 6
    $file = Join-Path $OutDir "build-timing.json"
    [IO.File]::WriteAllText($file, $json, $utf8)
    Write-Host "== wrote $file"
    Write-Host $json
} finally {
    Remove-Item -Recurse -Force $game -ErrorAction SilentlyContinue
    if (-not $KeepTarget) { Remove-Item -Recurse -Force $TargetDir -ErrorAction SilentlyContinue }
}
