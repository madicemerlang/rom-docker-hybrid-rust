<#
.SYNOPSIS
    Benchmarks the Hybrid Rust Ragnarok M Docker stack (RAM, CPU, image sizes, process count, readiness, and HTTP latency).
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\benchmark_stack.ps1
    powershell -ExecutionPolicy Bypass -File scripts\benchmark_stack.ps1 -Label lazy_npc
#>
param(
    [string]$ComposeFile = "docker-compose.yml",
    [string]$Label = "hybrid",
    [string]$GameContainer = "rom-game-hybrid",
    [string]$RedisContainer = "rom-redis-hybrid",
    [int]$PortalPort = 81,
    [int]$OtaPort = 33061
)

$ErrorActionPreference = "Continue"
$timestamp = Get-Date -Format "yyyy-MM-dd_HH-mm-ss"
$outDir = Join-Path $PSScriptRoot "..\BACKUP\benchmarks"
New-Item -ItemType Directory -Force -Path $outDir | Out-Null
$reportPath = Join-Path $outDir "benchmark_${Label}_${timestamp}.txt"

function Write-Section($title) {
    $line = "`n==================== $title ===================="
    Write-Output $line
    Add-Content -Path $reportPath -Value $line
}

function Log-Out($text) {
    $str = ($text | Out-String).TrimEnd()
    Write-Output $str
    Add-Content -Path $reportPath -Value $str
}

Write-Section "Benchmark Info"
Log-Out "Timestamp    : $(Get-Date -Format 'yyyy-MM-dd HH:mm:ss')"
Log-Out "Label        : $Label"
Log-Out "Compose File : $ComposeFile"
Log-Out "Host RAM (GB): $([math]::Round((Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory/1GB, 1))"

Write-Section "Docker Containers Status"
Log-Out (docker compose -f $ComposeFile ps 2>&1)

Write-Section "Docker Stats (RAM / CPU / Mem%)"
$containers = docker compose -f $ComposeFile ps -q 2>$null
if ($containers) {
    Log-Out (docker stats --no-stream --format "table {{.Name}}\t{{.CPUPerc}}\t{{.MemUsage}}\t{{.MemPerc}}\t{{.PIDs}}" $containers 2>&1)
} else {
    Log-Out "[!] No running containers found for $ComposeFile."
}

Write-Section "Docker Image Sizes"
Log-Out (docker images --format "table {{.Repository}}\t{{.Tag}}\t{{.Size}}" | Select-String -Pattern "REPOSITORY|rom-|mariadb|redis" 2>&1)

Write-Section "Game Container Process Count & SuperServer State"
$runningGame = docker ps --filter "name=^/${GameContainer}$" --format "{{.Names}}" 2>$null
if ($runningGame) {
    $procCount = docker exec $GameContainer sh -c "ps -ef | wc -l" 2>&1
    Log-Out "Total processes in $GameContainer : $procCount"
    $cppCount = docker exec $GameContainer sh -c "ps -ef | grep -E 'Server|rom-supervisor' | grep -v grep | wc -l" 2>&1
    Log-Out "Game/Supervisor processes        : $cppCount"
    $superState = docker exec $GameContainer sh -c "grep -n '初始化完成' /RoServercode/bin/Release/log/xd/r2_s1/SuperServer.log 2>/dev/null | tail -n 3" 2>&1
    Log-Out "SuperServer readiness log:`n$superState"
} else {
    Log-Out "[!] Container $GameContainer is not running."
}

Write-Section "Redis GateInfo Check"
$runningRedis = docker ps --filter "name=^/${RedisContainer}$" --format "{{.Names}}" 2>$null
if ($runningRedis) {
    Log-Out (docker exec $RedisContainer redis-cli HGETALL "10002:gateinfo:100020001:default:data" 2>&1)
} else {
    Log-Out "[!] Container $RedisContainer is not running."
}

Write-Section "Web & OTA Latency"
foreach ($ep in @(
    @{Name="OTA /version"; Url="http://127.0.0.1:${OtaPort}/version?client=400072"},
    @{Name="Portal /"; Url="http://127.0.0.1:${PortalPort}/"},
    @{Name="Portal /login"; Url="http://127.0.0.1:${PortalPort}/login"}
)) {
    try {
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        $resp = Invoke-WebRequest -Uri $ep.Url -UseBasicParsing -TimeoutSec 5
        $sw.Stop()
        Log-Out ("{0,-18} -> HTTP {1} in {2} ms" -f $ep.Name, $resp.StatusCode, $sw.ElapsedMilliseconds)
    } catch {
        Log-Out ("{0,-18} -> ERROR: {1}" -f $ep.Name, $_.Exception.Message)
    }
}

Write-Output "`n[+] Benchmark saved to: $reportPath"
