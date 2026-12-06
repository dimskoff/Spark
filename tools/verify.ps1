# Local release gate: the same checks as .github/workflows/ci.yml, without GitHub Actions.
#   pwsh tools/verify.ps1            full gate (format, clippy, tests, examples, golden, e2e)
#   pwsh tools/verify.ps1 -Quick     format, clippy, tests only
#   pwsh tools/verify.ps1 -Jobs 2    fewer parallel rustc processes on a machine with little memory
#   pwsh tools/verify.ps1 -SkipTests examples, golden images and e2e after a green test run
param(
    [switch]$Quick,
    [switch]$SkipTests,
    [int]$Jobs = 4
)
# Native tools write progress to stderr; 'Stop' would turn that into a failure in Windows PowerShell 5.1.
# Every step is judged by its exit code instead.
$ErrorActionPreference = 'Continue'
Set-Location (Split-Path -Parent $PSScriptRoot)
$env:CARGO_INCREMENTAL = '0'
$failed = @()

function Step([string]$name, [scriptblock]$body) {
    Write-Host "== $name" -ForegroundColor Cyan
    $start = Get-Date
    & $body
    $ok = $LASTEXITCODE -eq 0
    $secs = [int]((Get-Date) - $start).TotalSeconds
    if ($ok) { Write-Host "   ok ($secs s)" -ForegroundColor Green }
    else { Write-Host "   FAILED ($secs s)" -ForegroundColor Red; $script:failed += $name }
}

if (-not $SkipTests) {
    Step 'format' { cargo fmt --all --check }
    Step 'clippy' { cargo clippy --locked --workspace --all-targets -j $Jobs -- -D warnings }
    Step 'tests' { cargo test --locked --workspace -j $Jobs }
}

if (-not $Quick) {
    Step 'build spark-cli' { cargo build --locked -p spark-cli -j $Jobs }
    $spark = Join-Path (Get-Location) 'target\debug\spark.exe'
    $games = @(Get-ChildItem examples -Directory | Where-Object { $_.Name -match '^\d' }) +
             @(Get-ChildItem examples\showcase -Directory -ErrorAction SilentlyContinue | Where-Object { Test-Path (Join-Path $_.FullName 'game.toml') })
    Step 'examples' {
        $bad = 0
        foreach ($g in $games) {
            & $spark check $g.FullName --frames 90 --json *> $null
            if ($LASTEXITCODE -ne 0) { Write-Host "   example failed: $($g.Name)"; $bad++ }
        }
        foreach ($extra in 'desktop-task-board', 'cutscene', 'physics-rigs', 'strategy-navmesh') {
            $dir = Join-Path 'examples' $extra
            if (-not (Test-Path $dir)) { continue }
            & $spark check $dir --frames 90 *> $null
            if ($LASTEXITCODE -ne 0) { Write-Host "   example failed: $extra"; $bad++; continue }
            if (Test-Path (Join-Path $dir 'tests')) {
                & $spark test $dir *> $null
                if ($LASTEXITCODE -ne 0) { Write-Host "   scenario failed: $extra"; $bad++ }
            }
        }
        $global:LASTEXITCODE = [int]($bad -gt 0)
    }
    Step 'golden images' {
        $bad = 0
        foreach ($g in $games) {
            $golden = "examples\_golden\$($g.Name).png"
            if (-not (Test-Path $golden)) { continue }
            & $spark golden $g.FullName --golden $golden --frames 40 --size 480x270 --tolerance 0.05 --max-bad 0.15 *> $null
            if ($LASTEXITCODE -ne 0) { Write-Host "   golden failed: $($g.Name)"; $bad++ }
        }
        $global:LASTEXITCODE = [int]($bad -gt 0)
    }
    $sh = Get-Command sh -ErrorAction SilentlyContinue
    if (-not $sh) { $sh = Get-Item "$env:ProgramFiles\Git\bin\sh.exe" -ErrorAction SilentlyContinue }
    if ($sh) { Step 'end to end' { & $sh tools/e2e/e2e.sh target/debug/spark.exe } }
    else { Write-Host '== end to end: skipped, no sh (install Git for Windows)' -ForegroundColor Yellow; $failed += 'e2e (no sh)' }
}

if ($failed.Count -gt 0) {
    Write-Host "verify: FAILED: $($failed -join ', ')" -ForegroundColor Red
    exit 1
}
Write-Host 'verify: ok' -ForegroundColor Green
