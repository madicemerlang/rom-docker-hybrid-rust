<#
.SYNOPSIS
    Builds the Phase 5 memory-optimized SceneServer C++ binary using GCC 4.8.5 inside Docker,
    with a persistent ext4 build cache volume for fast incremental rebuilds.
#>
param(
    [string[]]$Targets = @()
)
$ErrorActionPreference = "Stop"

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$backupDir = Join-Path $repoRoot "BACKUP"
New-Item -ItemType Directory -Force -Path $backupDir | Out-Null

$origBin = Join-Path $repoRoot "server\bin\Release\SceneServer"
$backupBin = Join-Path $backupDir "SceneServer.pre_phase5.bak"
if ((Test-Path $origBin) -and -not (Test-Path $backupBin)) {
    Copy-Item $origBin $backupBin
    Write-Output "[+] Backed up original SceneServer to $backupBin"
}

Write-Output "[*] Ensuring GCC 4.8.5 C++ builder image (rom-cpp-builder)..."
docker build -f game/Dockerfile.cpp-builder -t rom-cpp-builder .
if ($LASTEXITCODE -ne 0) { throw "Failed to build rom-cpp-builder image" }

$targetArgs = ($Targets -join " ")
Write-Output "[*] Running C++ Release build inside rom-cpp-builder (cached volume rom_cpp_build_cache, targets='$targetArgs')..."
docker run --rm `
    -v "${repoRoot}/server:/RoServercode" `
    -v "rom_cpp_build_cache:/build_cache" `
    -v "${repoRoot}/scripts/build_sceneserver_inner.sh:/build.sh:ro" `
    rom-cpp-builder /bin/bash -c "tr -d '\r' < /build.sh > /tmp/build.sh && bash /tmp/build.sh $targetArgs"
if ($LASTEXITCODE -ne 0) { throw "SceneServer compilation failed" }
Write-Output "[+] Phase 5 SceneServer build complete!"
