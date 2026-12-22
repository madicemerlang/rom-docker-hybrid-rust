<#
.SYNOPSIS
    Applies the Phase 5 C++ memory-optimization & Lazy NPC Spawning source files
    from patches/cpp_phase5/server/ into ./server/.
.DESCRIPTION
    Run this after downloading the base server assets (scripts/download_assets.py)
    and before running scripts/build_sceneserver_lite.ps1.
#>
$ErrorActionPreference = "Stop"

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
$patchSrc = Join-Path $PSScriptRoot "server"
$targetDir = Join-Path $repoRoot "server"

if (-not (Test-Path (Join-Path $targetDir "SceneServer"))) {
    throw "Base server source not found in '$targetDir'. Run scripts/download_assets.py first."
}

$files = Get-ChildItem -Path $patchSrc -Recurse -File
foreach ($f in $files) {
    $rel = $f.FullName.Substring($patchSrc.Length + 1)
    $dest = Join-Path $targetDir $rel
    $destDir = Split-Path $dest -Parent
    New-Item -ItemType Directory -Force -Path $destDir | Out-Null
    Copy-Item -Path $f.FullName -Destination $dest -Force
    Write-Output "  [+] Applied $rel"
}

Write-Output "`n[+] Applied $($files.Count) Phase 5 C++ source files to $targetDir."
Write-Output "[*] Next step: powershell -ExecutionPolicy Bypass -File scripts\build_sceneserver_lite.ps1"
