# Spark CLI installer for Windows.
#
#   irm https://raw.githubusercontent.com/AcelateOrg/Spark/main/install.ps1 | iex
#
# Downloads spark.exe (and spark-editor.exe, when the archive has it) from the latest GitHub release into
# %LOCALAPPDATA%\Spark\bin, verifies the SHA-256 published next to the archive and adds the folder to the user PATH.
# Run it again (or `spark update`) to update. Options (environment variables):
#   SPARK_VERSION = v0.1.0     install this release instead of the latest
#   SPARK_BIN     = C:\tools   install into this folder
#   SPARK_NO_PATH = 1          do not touch PATH
#   SPARK_ZIP     = file.zip   install from a local spark-windows-x64.zip (testing)
#   SPARK_REPO    = owner/repo download from a fork (default AcelateOrg/Spark)
#   SPARK_ALLOW_UNVERIFIED = 1 install a release that has no .sha256 file
#
# Linux / macOS: curl -fsSL https://raw.githubusercontent.com/AcelateOrg/Spark/main/install.sh | sh

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$repo = if ($env:SPARK_REPO) { $env:SPARK_REPO } else { 'AcelateOrg/Spark' }
$assetName = 'spark-windows-x64.zip'

$bin = if ($env:SPARK_BIN) { $env:SPARK_BIN } else { Join-Path $env:LOCALAPPDATA 'Spark\bin' }
$tmp = Join-Path ([IO.Path]::GetTempPath()) ('spark-install-' + [guid]::NewGuid())
New-Item -ItemType Directory -Force -Path $tmp, $bin | Out-Null

try {
    $zip = Join-Path $tmp 'spark.zip'
    if ($env:SPARK_ZIP) {
        Copy-Item $env:SPARK_ZIP $zip
        $tag = 'local'
    } else {
        [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
        $api = if ($env:SPARK_VERSION) { "https://api.github.com/repos/$repo/releases/tags/$($env:SPARK_VERSION)" }
               else { "https://api.github.com/repos/$repo/releases/latest" }
        $release = Invoke-RestMethod -Uri $api -Headers @{ 'User-Agent' = 'spark-installer' }
        $asset = $release.assets | Where-Object { $_.name -eq $assetName } | Select-Object -First 1
        if (-not $asset) { throw "release $($release.tag_name) has no $assetName" }
        $tag = $release.tag_name
        Write-Host "Downloading Spark $tag ..."
        Invoke-WebRequest -Uri $asset.browser_download_url -OutFile $zip -UseBasicParsing
        $sumAsset = $release.assets | Where-Object { $_.name -eq "$assetName.sha256" } | Select-Object -First 1
        if ($sumAsset) {
            $sumFile = Join-Path $tmp 'spark.sha256'
            Invoke-WebRequest -Uri $sumAsset.browser_download_url -OutFile $sumFile -UseBasicParsing
            $expected = ((Get-Content $sumFile -TotalCount 1) -split '\s+')[0].ToLower()
            $actual = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
            if ($actual -ne $expected) { throw "checksum mismatch for $assetName (expected $expected, got $actual)" }
        } elseif (-not $env:SPARK_ALLOW_UNVERIFIED) {
            throw "release $tag has no $assetName.sha256, so the download cannot be verified (older release? set SPARK_ALLOW_UNVERIFIED=1 to install anyway)"
        }
    }
    Expand-Archive -Path $zip -DestinationPath (Join-Path $tmp 'x') -Force

    # Installs the pair without ever leaving the folder without working copies:
    #   1. copy the new exes next to the old ones as <name>.new.exe (never over them);
    #   2. run `--version` of each: a broken download or a blocked exe stops here, nothing was replaced;
    #   3. rename the old exes away (a running spark.exe, e.g. `spark update`, can be renamed but not overwritten), then
    #      the new ones into place; if any step fails every exe already swapped is put back: the two always match.
    function Test-Exe([string]$path) {
        # Start-Process waits for a GUI program too (`& editor.exe` returns at once).
        try {
            $out = Join-Path $tmp 'version.txt'
            $p = Start-Process -FilePath $path -ArgumentList '--version' -PassThru -WindowStyle Hidden -RedirectStandardOutput $out
            # The handle must be read before the process ends, or ExitCode stays empty.
            $null = $p.Handle
            if (-not $p.WaitForExit(30000)) { $p.Kill(); return $false }
            return $p.ExitCode -eq 0
        } catch { return $false }
    }
    $exe = Join-Path $bin 'spark.exe'
    $names = @('spark.exe')
    if (-not (Test-Path (Join-Path $tmp 'x\spark.exe'))) { throw "$assetName does not contain spark.exe" }
    if (Test-Path (Join-Path $tmp 'x\spark-editor.exe')) { $names += 'spark-editor.exe' }
    $swapped = @()
    try {
        foreach ($name in $names) {
            # Leftovers of earlier updates (deleted once they are no longer running).
            Get-ChildItem $bin -Filter "$name.old*" -ErrorAction SilentlyContinue | Remove-Item -Force -ErrorAction SilentlyContinue
            $new = Join-Path $bin ([IO.Path]::GetFileNameWithoutExtension($name) + '.new.exe')
            Copy-Item (Join-Path $tmp "x\$name") $new -Force
            if (-not (Test-Exe $new)) { throw "the downloaded $name does not run (--version failed)" }
        }
        foreach ($name in $names) {
            $dst = Join-Path $bin $name
            $new = Join-Path $bin ([IO.Path]::GetFileNameWithoutExtension($name) + '.new.exe')
            $old = $null
            if (Test-Path $dst) { $old = "$dst.old-$([DateTime]::Now.Ticks)"; Move-Item $dst $old -Force }
            $swapped += , @($dst, $old)
            Move-Item $new $dst -Force
        }
    } catch {
        $err = $_.Exception.Message
        [array]::Reverse($swapped)
        foreach ($s in $swapped) {
            $dst, $old = $s
            if (Test-Path $dst -PathType Leaf) { Move-Item $dst "$dst.failed" -Force -ErrorAction SilentlyContinue }
            if ($old -and (Test-Path $old)) { Move-Item $old $dst -Force }
            Remove-Item "$dst.failed" -Force -ErrorAction SilentlyContinue
        }
        throw "cannot install: $err (the previous version was kept)"
    } finally {
        foreach ($name in $names) {
            Remove-Item (Join-Path $bin ([IO.Path]::GetFileNameWithoutExtension($name) + '.new.exe')) -Force -ErrorAction SilentlyContinue
        }
    }
    # Not running (fresh install, installer started by hand): remove the old ones right away.
    foreach ($name in $names) {
        Get-ChildItem $bin -Filter "$name.old*" -ErrorAction SilentlyContinue | Remove-Item -Force -ErrorAction SilentlyContinue
    }
} finally {
    Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
}

if (-not $env:SPARK_NO_PATH) {
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    $parts = if ($userPath) { $userPath -split ';' | Where-Object { $_ } } else { @() }
    if ($parts -notcontains $bin) {
        [Environment]::SetEnvironmentVariable('Path', (($parts + $bin) -join ';'), 'User')
        Write-Host "Added $bin to your PATH. Open a new terminal to use 'spark'."
    }
    if (($env:Path -split ';') -notcontains $bin) { $env:Path = "$env:Path;$bin" }
}

& $exe --version
Write-Host "Spark $tag installed to $exe"
if (Test-Path (Join-Path $bin 'spark-editor.exe')) { Write-Host "Editor: spark editor" }
Write-Host "Next:  spark new mygame   then   spark mygame"
