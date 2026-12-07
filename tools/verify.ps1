# The desktop gate. Every check lives in verify.py; this file only maps PowerShell switches to it,
# so Windows and sh run the same steps. Full gate, or format, Clippy and tests with -Quick.
# -Snapshot exports HEAD and runs the full gate there: the shared working tree is not release
# evidence, and the exported tree is immutable by construction.
param(
    [switch]$Quick,
    [switch]$Snapshot,
    [ValidateRange(0, 128)][int]$Jobs = 0
)

# A missing interpreter used to leave $LASTEXITCODE null and exit 0: a green gate that never ran.
if (-not (Get-Command python -ErrorAction SilentlyContinue)) {
    Write-Error 'python is not on PATH: the gate cannot run'
    exit 127
}

$verifyArgs = @()
if ($Jobs -gt 0) { $verifyArgs += @('--jobs', $Jobs) }
if ($Quick) { $verifyArgs += '--quick' }
if ($Snapshot) { $verifyArgs += '--snapshot' }
& python (Join-Path $PSScriptRoot 'verify.py') @verifyArgs
if ($null -eq $LASTEXITCODE) { exit 127 }
exit $LASTEXITCODE
