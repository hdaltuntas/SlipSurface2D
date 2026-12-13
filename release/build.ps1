# Build and package SlipSurface2D on Windows.
#
# Usage (from the repository root):
#   ./release/build.ps1
#
# Output: release/artifacts/v<version>/windows-<arch>/

$ErrorActionPreference = "Stop"

function Invoke-Cargo {
    param(
        [string[]]$CargoArgs,
        [string]$Label
    )
    $previous = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    & cargo @CargoArgs 2>&1 | ForEach-Object { Write-Host $_ }
    $code = $LASTEXITCODE
    $ErrorActionPreference = $previous
    if ($code -ne 0) {
        throw "$Label failed (exit $code)."
    }
}

$repoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $repoRoot
try {
    $versionLine = Select-String -Path "Cargo.toml" -Pattern '^version = "(.+)"' | Select-Object -First 1
    if (-not $versionLine) {
        throw "Could not read the workspace version from Cargo.toml."
    }
    $version = $versionLine.Matches[0].Groups[1].Value

    $arch = switch ([System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture) {
        "X64" { "x86_64" }
        "Arm64" { "arm64" }
        default { $_.ToString().ToLowerInvariant() }
    }
    $platform = "windows-$arch"
    $outDir = Join-Path $PSScriptRoot "artifacts/v$version/$platform"

    Write-Host "Building SlipSurface2D $version for $platform..."
    Invoke-Cargo @("build", "--release", "-p", "ss2d-ui", "--bin", "slipsurface2d") "cargo build (GUI)"
    Invoke-Cargo @("build", "--release", "-p", "ss2d-cli", "--bin", "slipsurface2d-cli") "cargo build (CLI)"

    New-Item -ItemType Directory -Force -Path $outDir | Out-Null
    $gui = Join-Path $outDir "slipsurface2d-windows-$arch.exe"
    $cli = Join-Path $outDir "slipsurface2d-cli-windows-$arch.exe"
    Copy-Item "target/release/slipsurface2d.exe" $gui -Force
    Copy-Item "target/release/slipsurface2d-cli.exe" $cli -Force

    $hashes = @($gui, $cli) | ForEach-Object {
        $hash = (Get-FileHash -Algorithm SHA256 $_).Hash.ToLowerInvariant()
        "$hash  $(Split-Path -Leaf $_)"
    }
    $hashFile = Join-Path $outDir "SHA256SUMS.txt"
    Set-Content -Path $hashFile -Value $hashes -Encoding ascii

    $zip = Join-Path $PSScriptRoot "artifacts/v$version/slipsurface2d-windows-$arch.zip"
    if (Test-Path $zip) { Remove-Item $zip -Force }
    Compress-Archive -Path $gui, $cli, $hashFile -DestinationPath $zip

    Write-Host ""
    Write-Host "Staged files: $outDir"
    Write-Host "Archive:      $zip"
} finally {
    Pop-Location
}
