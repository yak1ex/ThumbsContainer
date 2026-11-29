param(
    [Parameter(Mandatory = $true)]
    [string[]]$Folders,

    [Parameter(Mandatory = $false)]
    [int]$Runs = 3,

    [Parameter(Mandatory = $false)]
    [ValidateSet("cold", "warm")]
    [string[]]$Modes = @("cold", "warm"),

    [Parameter(Mandatory = $false)]
    [int]$WarmupRuns = 1,

    [Parameter(Mandatory = $false)]
    [int]$StartDelaySeconds = 0,

    [Parameter(Mandatory = $false)]
    [string]$Scenario = "auto",

    [Parameter(Mandatory = $false)]
    [string]$OutDir = "./scripts/t024-benchmark-out",

    [Parameter(Mandatory = $false)]
    [string]$PreDbPath = "",

    [Parameter(Mandatory = $false)]
    [string]$PostDbPath = ""
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

function Get-Median {
    param([double[]]$Values)
    $items = @($Values)
    if ($items.Count -eq 0) {
        return $null
    }

    $sorted = @($items | Sort-Object)
    $count = $sorted.Count
    $mid = [int]($count / 2)
    if (($count % 2) -eq 1) {
        return [double]$sorted[$mid]
    }

    return ([double]$sorted[$mid - 1] + [double]$sorted[$mid]) / 2.0
}

function Ensure-Dir {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path)) {
        New-Item -ItemType Directory -Path $Path | Out-Null
    }
}

function Normalize-BenchmarkPath {
    param([string]$PathValue)

    if ([string]::IsNullOrWhiteSpace($PathValue)) {
        return $PathValue
    }

    $providerPrefix = "Microsoft.PowerShell.Core\FileSystem::"
    if ($PathValue.StartsWith($providerPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
        return $PathValue.Substring($providerPrefix.Length)
    }

    return $PathValue
}

function Get-ScenarioLabel {
    param([string]$ModeName)

    if ([string]::IsNullOrWhiteSpace($Scenario) -or $Scenario -eq "auto") {
        return $ModeName
    }

    return "$Scenario-$ModeName"
}

function Remove-DbArtifacts {
    param([string]$DbPath)

    if (Test-Path -LiteralPath $DbPath) {
        Remove-Item -LiteralPath $DbPath -Force
    }

    $dir = Split-Path -Parent $DbPath
    if ([string]::IsNullOrWhiteSpace($dir)) {
        return
    }

    $leaf = Split-Path -Leaf $DbPath
    $wal = Join-Path $dir "$leaf-wal"
    $shm = Join-Path $dir "$leaf-shm"
    if (Test-Path -LiteralPath $wal) {
        Remove-Item -LiteralPath $wal -Force
    }
    if (Test-Path -LiteralPath $shm) {
        Remove-Item -LiteralPath $shm -Force
    }
}

function Invoke-BenchmarkPreset {
    param(
        [string]$Preset,
        [string]$DbPath,
        [string]$JsonOutPath,
        [string]$ScenarioLabel,
        [int]$RunsOverride,
        [bool]$ResetDb = $true,
        [int]$DelaySeconds = 0
    )

    if ($RunsOverride -lt 1) {
        throw "Invoke-BenchmarkPreset requires RunsOverride >= 1"
    }

    $dbDir = Split-Path -Parent $DbPath
    Ensure-Dir -Path $dbDir

    if ($ResetDb) {
        Remove-DbArtifacts -DbPath $DbPath
    }

    $args = @(
        "run",
        "--manifest-path", "./src-tauri/Cargo.toml",
        "--",
        "--register-benchmark",
        "--bench-preset", $Preset,
        "--bench-runs", "$RunsOverride",
        "--bench-scenario", $ScenarioLabel,
        "--bench-start-delay-seconds", "$DelaySeconds",
        "--bench-db-path", $DbPath,
        "--bench-output", $JsonOutPath
    )

    foreach ($folder in $Folders) {
        $normalizedFolder = Normalize-BenchmarkPath -PathValue $folder
        $args += @("--bench-path", $normalizedFolder)
    }

    Write-Host "[benchmark] preset=$Preset scenario=$ScenarioLabel runs=$RunsOverride resetDb=$ResetDb delay=${DelaySeconds}s"
    & cargo @args | Out-Host
    if ($LASTEXITCODE -ne 0) {
        throw "Benchmark run failed for preset '$Preset' with exit code $LASTEXITCODE"
    }

    if (-not (Test-Path -LiteralPath $JsonOutPath)) {
        throw "Expected benchmark output file missing: $JsonOutPath"
    }

    return (Get-Content -Raw -LiteralPath $JsonOutPath | ConvertFrom-Json)
}

function Extract-RunMetrics {
    param(
        [object]$Summary,
        [string]$BuildTag
    )

    $rows = @()
    foreach ($m in @($Summary.measurements)) {
        $totalSeconds = [double]$m.result.total_elapsed_ms / 1000.0
        $throughput = $null
        if ([double]$m.result.processing_elapsed_ms -gt 0 -and [double]$m.result.hashed_bytes -gt 0) {
            $throughput = ([double]$m.result.hashed_bytes / (1024.0 * 1024.0)) / ([double]$m.result.processing_elapsed_ms / 1000.0)
        }

        $rows += [pscustomobject]@{
            build = $BuildTag
            scenario = [string]$m.scenario
            folder = [string]$m.folder_path
            total_seconds = $totalSeconds
            throughput_mibs = $throughput
        }
    }

    return $rows
}

function Build-Stats {
    param([object[]]$Rows)

    $stats = @()
    foreach ($group in ($Rows | Group-Object -Property build, scenario, folder)) {
        $totalMedian = Get-Median @($group.Group | ForEach-Object { [double]$_.total_seconds })
        $tvals = @($group.Group | Where-Object { $null -ne $_.throughput_mibs } | ForEach-Object { [double]$_.throughput_mibs })
        $throughputMedian = Get-Median $tvals

        $stats += [pscustomobject]@{
            build = [string]$group.Group[0].build
            scenario = [string]$group.Group[0].scenario
            folder = [string]$group.Group[0].folder
            samples = $group.Count
            total_median_s = $totalMedian
            throughput_median_mibs = $throughputMedian
        }
    }

    return $stats
}

function Build-Comparisons {
    param([object[]]$Stats)

    $comparisons = @()
    $postRows = @($Stats | Where-Object { $_.build -eq "with" })
    foreach ($post in $postRows) {
        $pre = @(
            $Stats |
                Where-Object {
                    $_.build -eq "without" -and
                    $_.scenario -eq $post.scenario -and
                    $_.folder -eq $post.folder
                }
        ) | Select-Object -First 1
        if ($null -eq $pre) {
            continue
        }

        $deltaS = [double]$post.total_median_s - [double]$pre.total_median_s
        $deltaPct = if ([double]$pre.total_median_s -ne 0) { ($deltaS / [double]$pre.total_median_s) * 100.0 } else { $null }

        $deltaT = $null
        $deltaTPct = $null
        if ($null -ne $pre.throughput_median_mibs -and $null -ne $post.throughput_median_mibs -and [double]$pre.throughput_median_mibs -ne 0) {
            $deltaT = [double]$post.throughput_median_mibs - [double]$pre.throughput_median_mibs
            $deltaTPct = ($deltaT / [double]$pre.throughput_median_mibs) * 100.0
        }

        $comparisons += [pscustomobject]@{
            scenario = [string]$post.scenario
            folder = [string]$post.folder
            pre_median_s = [double]$pre.total_median_s
            post_median_s = [double]$post.total_median_s
            delta_s = $deltaS
            delta_pct = $deltaPct
            pre_throughput = $pre.throughput_median_mibs
            post_throughput = $post.throughput_median_mibs
            delta_throughput = $deltaT
            delta_throughput_pct = $deltaTPct
        }
    }

    return $comparisons
}

function Format-Report {
    param(
        [object[]]$Stats,
        [object[]]$Comparisons,
        [string[]]$UsedModes,
        [int]$WarmupCount,
        [string]$PreDb,
        [string]$PostDb,
        [string[]]$ArtifactFiles
    )

    $lines = @()
    $lines += "# T024 Actual Registration Benchmark"
    $lines += ""
    $lines += "Generated: $(Get-Date -Format 'yyyy-MM-dd HH:mm:ss')"
    $lines += "Scenario base label: $Scenario"
    $lines += "Measured runs per scenario: $Runs"
    $lines += "Modes: $($UsedModes -join ', ')"
    if ($UsedModes -contains "warm") {
        $lines += "Warmup runs before warm scenario: $WarmupCount"
    }
    $lines += ""
    $lines += "Pre preset: without (double-pass discovery, 8 KiB hash chunk, hash-always)"
    $lines += "Post preset: with (single-pass discovery, 1 MiB hash chunk, skip-path-size-modified)"
    $lines += ""
    $lines += "Databases:"
    $lines += "- without preset db: $PreDb"
    $lines += "- with preset db: $PostDb"
    $lines += ""
    $lines += "Artifacts:"
    foreach ($artifact in $ArtifactFiles) {
        $lines += "- $artifact"
    }

    $lines += ""
    $lines += "## Median Summary"
    $lines += ""
    $lines += "| Preset | Scenario | Folder | Samples | Median Total (s) | Median Throughput (MiB/s) |"
    $lines += "|---|---|---|---:|---:|---:|"
    foreach ($row in ($Stats | Sort-Object build, scenario, folder)) {
        $thr = if ($null -eq $row.throughput_median_mibs) { "n/a" } else { "{0:N2}" -f $row.throughput_median_mibs }
        $lines += "| $($row.build) | $($row.scenario) | $($row.folder) | $($row.samples) | {0:N2} | $thr |" -f $row.total_median_s
    }

    $lines += ""
    $lines += "## Delta (with - without)"
    $lines += ""
    $lines += "| Scenario | Folder | Without Median (s) | With Median (s) | Delta (s) | Delta (%) | Without Throughput | With Throughput | Delta Throughput | Delta Throughput (%) |"
    $lines += "|---|---|---:|---:|---:|---:|---:|---:|---:|---:|"
    foreach ($row in ($Comparisons | Sort-Object scenario, folder)) {
        $preT = if ($null -eq $row.pre_throughput) { "n/a" } else { "{0:N2}" -f $row.pre_throughput }
        $postT = if ($null -eq $row.post_throughput) { "n/a" } else { "{0:N2}" -f $row.post_throughput }
        $deltaT = if ($null -eq $row.delta_throughput) { "n/a" } else { "{0:N2}" -f $row.delta_throughput }
        $deltaTPct = if ($null -eq $row.delta_throughput_pct) { "n/a" } else { "{0:N2}" -f $row.delta_throughput_pct }
        $lines += "| $($row.scenario) | $($row.folder) | {0:N2} | {1:N2} | {2:N2} | {3:N2} | $preT | $postT | $deltaT | $deltaTPct |" -f $row.pre_median_s, $row.post_median_s, $row.delta_s, $row.delta_pct
    }

    return ($lines -join [Environment]::NewLine)
}

if ($Runs -lt 1) {
    throw "-Runs must be >= 1"
}
if ($WarmupRuns -lt 0) {
    throw "-WarmupRuns must be >= 0"
}
if ($StartDelaySeconds -lt 0) {
    throw "-StartDelaySeconds must be >= 0"
}
if ($null -eq $Folders -or $Folders.Count -eq 0) {
    throw "Provide one or more -Folders values"
}

$resolvedFolders = @()
foreach ($folder in $Folders) {
    if (-not (Test-Path -LiteralPath $folder)) {
        throw "Folder not found: $folder"
    }
    $resolvedFolders += (Resolve-Path -LiteralPath $folder).Path
}
$Folders = $resolvedFolders

$selectedModes = @($Modes | Select-Object -Unique)
if ($selectedModes.Count -eq 0) {
    throw "Provide at least one mode in -Modes"
}

Ensure-Dir -Path $OutDir

if ([string]::IsNullOrWhiteSpace($PreDbPath)) {
    $PreDbPath = Join-Path $OutDir "db/pre/thumbscontainer.db"
}
if ([string]::IsNullOrWhiteSpace($PostDbPath)) {
    $PostDbPath = Join-Path $OutDir "db/post/thumbscontainer.db"
}

$rows = @()
$artifacts = @()

foreach ($mode in $selectedModes) {
    foreach ($preset in @("without", "with")) {
        $dbPathForPreset = if ($preset -eq "without") { $PreDbPath } else { $PostDbPath }

        if ($mode -eq "cold") {
            for ($runIdx = 1; $runIdx -le $Runs; $runIdx++) {
                $jsonPath = Join-Path $OutDir ("{0}-{1}-run{2}.json" -f $preset, $mode, $runIdx)
                $delay = if ($runIdx -eq 1) { $StartDelaySeconds } else { 0 }
                $coldParams = @{
                    Preset = $preset
                    DbPath = $dbPathForPreset
                    JsonOutPath = $jsonPath
                    ScenarioLabel = (Get-ScenarioLabel -ModeName "cold")
                    RunsOverride = 1
                    ResetDb = $true
                    DelaySeconds = $delay
                }
                $summary = Invoke-BenchmarkPreset @coldParams

                $rows += Extract-RunMetrics -Summary $summary -BuildTag $preset
                $artifacts += $jsonPath
            }
            continue
        }

        if ($mode -eq "warm") {
            $didWarmup = $false
            if ($WarmupRuns -gt 0) {
                $warmupJson = Join-Path $OutDir ("{0}-{1}-warmup.json" -f $preset, $mode)
                $warmupParams = @{
                    Preset = $preset
                    DbPath = $dbPathForPreset
                    JsonOutPath = $warmupJson
                    ScenarioLabel = (Get-ScenarioLabel -ModeName "warmup")
                    RunsOverride = $WarmupRuns
                    ResetDb = $true
                    DelaySeconds = $StartDelaySeconds
                }
                $null = Invoke-BenchmarkPreset @warmupParams
                $artifacts += $warmupJson
                $didWarmup = $true
            }

            $warmJson = Join-Path $OutDir ("{0}-{1}-measured.json" -f $preset, $mode)
            $warmDelay = if ($didWarmup) { 0 } else { $StartDelaySeconds }
            $warmParams = @{
                Preset = $preset
                DbPath = $dbPathForPreset
                JsonOutPath = $warmJson
                ScenarioLabel = (Get-ScenarioLabel -ModeName "warm")
                RunsOverride = $Runs
                ResetDb = (-not $didWarmup)
                DelaySeconds = $warmDelay
            }
            $warmSummary = Invoke-BenchmarkPreset @warmParams

            $rows += Extract-RunMetrics -Summary $warmSummary -BuildTag $preset
            $artifacts += $warmJson
            continue
        }
    }
}

$stats = Build-Stats -Rows $rows
$comparisons = Build-Comparisons -Stats $stats
$reportParams = @{
    Stats = $stats
    Comparisons = $comparisons
    UsedModes = $selectedModes
    WarmupCount = $WarmupRuns
    PreDb = $PreDbPath
    PostDb = $PostDbPath
    ArtifactFiles = $artifacts
}
$report = Format-Report @reportParams

$reportPath = Join-Path $OutDir "report.md"
Set-Content -LiteralPath $reportPath -Value $report -Encoding utf8
Write-Host "Wrote report: $reportPath"
Write-Host ""
$report
