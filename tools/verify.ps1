# Full desktop gate, or format, Clippy and tests with -Quick.
param(
    [switch]$Quick,
    [ValidateRange(1, 128)][int]$Jobs = 4
)

$verifyArgs = @('--jobs', $Jobs)
if ($Quick) { $verifyArgs += '--quick' }
& python (Join-Path $PSScriptRoot 'verify.py') @verifyArgs
exit $LASTEXITCODE
