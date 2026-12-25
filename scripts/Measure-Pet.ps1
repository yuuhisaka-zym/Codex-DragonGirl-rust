<#
.SYNOPSIS
测量 Windows 桌宠主进程及其所有可见后代，包含 WebView2 或 Electron 子进程。
.EXAMPLE
.\scripts\Measure-Pet.ps1 -RootPid 1234 -Samples 15 -IntervalSeconds 2 -Summary
.EXAMPLE
.\scripts\Measure-Pet.ps1 -RootPid 1234 -Samples 480 -IntervalSeconds 60 | Export-Csv .\pet.csv -NoTypeInformation
.EXAMPLE
.\scripts\Measure-Pet.ps1 -RootPid 1234 -Samples 30 -IntervalSeconds 1 -Summary -Breakdown
.NOTES
指定桌宠可执行文件的 PID，避免把启动器、Cargo 或其他应用计入。CPU 按逻辑处理器总数
归一化。内存单位为 MiB。采样间隙退出的进程可能漏计 CPU，缩短间隔可减小误差。
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateRange(1, 2147483647)][int]$RootPid,
    [ValidateRange(1, 1000000)][int]$Samples = 15,
    [ValidateRange(1, 3600)][int]$IntervalSeconds = 2,
    [switch]$Summary,
    [switch]$Breakdown
)

$ErrorActionPreference = 'Stop'
$processors = (Get-CimInstance Win32_ComputerSystem -Property NumberOfLogicalProcessors).NumberOfLogicalProcessors

function Get-PetSnapshot {
    # 原始计数器一次采集全系统快照，不依赖本地化名称及同名进程编号。
    $rows = Get-CimInstance Win32_PerfRawData_PerfProc_Process -Property IDProcess, CreatingProcessID, ElapsedTime, Timestamp_Sys100NS, PercentProcessorTime, WorkingSetPrivate, PrivateBytes
    $root = $null
    $children = @{}
    foreach ($row in $rows) {
        if ($row.IDProcess -eq $RootPid) { $root = $row }
        $parent = [int]$row.CreatingProcessID
        $children[$parent] += @($row)
    }
    if (!$root) { throw "找不到根进程 PID $RootPid，请检查程序是否仍在运行。" }

    $tree = @{}
    $queue = [System.Collections.Generic.Queue[object]]::new()
    $queue.Enqueue($root)
    while ($queue.Count) {
        $row = $queue.Dequeue()
        $id = [int]$row.IDProcess
        if ($tree.ContainsKey($id)) { continue }
        $tree[$id] = $row
        foreach ($child in $children[$id]) {
            # ElapsedTime 在原始计数器中记录进程起始时间，排除 PID 复用造成的错误归属。
            if ($child.ElapsedTime -ge $row.ElapsedTime) { $queue.Enqueue($child) }
        }
    }
    return $tree
}

# Query newly observed PIDs only. No command line or path is written to output.
$roles = @{}
$totals = @{}
function Update-PetRoles($Tree) {
    $missing = @($Tree.Keys | Where-Object { !$roles.ContainsKey($_) -or $roles[$_].Started -ne $Tree[$_].ElapsedTime })
    if (!$missing.Count) { return }
    $whereIds = ($missing | ForEach-Object { "ProcessId = $_" }) -join ' OR '
    foreach ($proc in Get-CimInstance -ClassName Win32_Process -Filter $whereIds -Property ProcessId,Name,CommandLine) {
        $key = [int]$proc.ProcessId
        $kind = if ($key -eq $RootPid) { 'main' } elseif ($proc.CommandLine -match '--type=([a-z-]+)') { $Matches[1] } elseif ($proc.Name -eq 'msedgewebview2.exe') { 'browser' } else { 'child' }
        $roles[$key] = @{Started=$Tree[$key].ElapsedTime; Role="$($proc.Name) ($kind)"}
    }
}

if ($Breakdown -and !$Summary) { throw '-Breakdown requires -Summary' }
$previous = Get-PetSnapshot
if ($Breakdown) { Update-PetRoles $previous }
$start = $previous[$RootPid].Timestamp_Sys100NS
$totalCpu = $totalWs = $totalCommit = $peakWs = $peakCommit = 0
$timer = [Diagnostics.Stopwatch]::StartNew()
for ($i = 1; $i -le $Samples; $i++) {
    $wait = $i * 1000L * $IntervalSeconds - $timer.ElapsedMilliseconds
    if ($wait -gt 0) { Start-Sleep -Milliseconds $wait }
    $current = Get-PetSnapshot
    $root = $current[$RootPid]
    if ($root.ElapsedTime -ne $previous[$RootPid].ElapsedTime) { throw "根进程 PID $RootPid 已被复用。" }

    $elapsed = $root.Timestamp_Sys100NS - $start
    $delta = $root.Timestamp_Sys100NS - $previous[$RootPid].Timestamp_Sys100NS
    if ($delta -le 0) { throw '未获取到新的计数器快照，请增大采样间隔。' }
    $cpu = $ws = $commit = 0
    if ($Breakdown) { Update-PetRoles $current }
    foreach ($id in $current.Keys) {
        $row = $current[$id]
        $cpuBefore = $cpu
        $ws += $row.WorkingSetPrivate
        $commit += $row.PrivateBytes
        if ($previous.ContainsKey($id) -and $previous[$id].ElapsedTime -eq $row.ElapsedTime) {
            $cpu += $row.PercentProcessorTime - $previous[$id].PercentProcessorTime
        } elseif ($row.ElapsedTime -ge $previous[$RootPid].Timestamp_Sys100NS) {
            $cpu += $row.PercentProcessorTime
        }
        if ($Breakdown) {
            $role = if ($roles.ContainsKey($id) -and $roles[$id].Started -eq $row.ElapsedTime) { $roles[$id].Role } else { 'exited' }
            if (!$totals.ContainsKey($role)) { $totals[$role] = @{CPU=0.0; WS=0.0; Commit=0.0} }
            $totals[$role].CPU += ($cpu - $cpuBefore)
            $totals[$role].WS += $row.WorkingSetPrivate
            $totals[$role].Commit += $row.PrivateBytes
        }
    }
    if ($Summary) {
        $totalCpu += $cpu
        $totalWs += $ws
        $totalCommit += $commit
        if ($ws -gt $peakWs) { $peakWs = $ws }
        if ($commit -gt $peakCommit) { $peakCommit = $commit }
    } else {
        [pscustomobject]@{
            RootPid = $RootPid
            Seconds = [Math]::Round($elapsed / 1e7, 2)
            Processes = $current.Count
            CpuPercent = [Math]::Round(100.0 * $cpu / $delta / $processors, 3)
            PrivateWorkingSetMiB = [Math]::Round($ws / 1MB, 2)
            PrivateCommitMiB = [Math]::Round($commit / 1MB, 2)
        }
    }
    $previous = $current
}
if ($Summary) {
    $result = [ordered]@{
        RootPid = $RootPid
        Samples = $Samples
        Seconds = [Math]::Round($elapsed / 1e7, 2)
        ProcessesAtEnd = $current.Count
        AvgCpuPercent = [Math]::Round(100.0 * $totalCpu / $elapsed / $processors, 3)
        AvgPrivateWorkingSetMiB = [Math]::Round($totalWs / 1MB / $Samples, 2)
        PeakPrivateWorkingSetMiB = [Math]::Round($peakWs / 1MB, 2)
        AvgPrivateCommitMiB = [Math]::Round($totalCommit / 1MB / $Samples, 2)
        PeakPrivateCommitMiB = [Math]::Round($peakCommit / 1MB, 2)
    }
    if ($Breakdown) {
        $result['Breakdown'] = @(foreach ($role in $totals.Keys | Sort-Object) {
            $sum = $totals[$role]
            [pscustomobject]@{
                Role = $role
                AvgCpuPercent = [Math]::Round(100.0 * $sum.CPU / $elapsed / $processors, 3)
                AvgPrivateWorkingSetMiB = [Math]::Round($sum.WS / 1MB / $Samples, 2)
                AvgPrivateCommitMiB = [Math]::Round($sum.Commit / 1MB / $Samples, 2)
            }
        })
    }
    [pscustomobject]$result
}
