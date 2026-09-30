param(
    [Parameter(Mandatory = $false)]
    [string]$OutDir = "./scripts/t025-extension-probe",

    [Parameter(Mandatory = $false)]
    [string]$ReportName = "report.md"
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

function Ensure-Dir {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path)) {
        New-Item -ItemType Directory -Path $Path | Out-Null
    }
}

function Get-FirstCommand {
    param([string[]]$Names)

    foreach ($name in $Names) {
        $cmd = Get-Command $name -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($null -ne $cmd) {
            return $cmd
        }
    }

    return $null
}

function Get-DemuxerSet {
    param([string]$FfmpegPath)

    $raw = & $FfmpegPath -hide_banner -demuxers 2>&1 | Out-String
    $set = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)

    foreach ($line in ($raw -split "`r?`n")) {
        if ($line -match "^\s*[D\.]\S*\s+([a-zA-Z0-9_,-]+)\s+") {
            $names = $matches[1] -split ","
            foreach ($name in $names) {
                $trimmed = $name.Trim()
                if (-not [string]::IsNullOrWhiteSpace($trimmed)) {
                    [void]$set.Add($trimmed)
                }
            }
        }
    }

    return $set
}

function Test-7zFormatSupport {
    param(
        [string]$SevenZipPath,
        [string]$FormatName
    )

    $raw = & $SevenZipPath i 2>&1 | Out-String
    return [bool]($raw -match ("(?im)\b{0}\b" -f [Regex]::Escape($FormatName)))
}

$ffmpeg = Get-FirstCommand -Names @("ffmpeg.exe", "ffmpeg")
$ffprobe = Get-FirstCommand -Names @("ffprobe.exe", "ffprobe")
$sevenZip = Get-FirstCommand -Names @("7z.exe", "7za.exe", "7z", "7za")

$videoDemuxerMap = [ordered]@{
    "3gp"  = @("3gp")
    "asf"  = @("asf")
    "divx" = @("avi")
    "flv"  = @("flv")
    "m2t"  = @("mpegts")
    "m2ts" = @("mpegts")
    "m4v"  = @("mov")
    "mov"  = @("mov")
    "mpeg" = @("mpeg")
    "mpg"  = @("mpeg")
    "ogm"  = @("ogg")
    "rm"   = @("rm")
    "swf"  = @("swf")
    "ts"   = @("mpegts")
    "vg2"  = @()
    "wmv"  = @("asf")
}

$videoResults = @()
$demuxers = $null

if ($null -ne $ffmpeg) {
    $demuxers = Get-DemuxerSet -FfmpegPath $ffmpeg.Source
    foreach ($ext in $videoDemuxerMap.Keys) {
        $candidates = @($videoDemuxerMap[$ext])
        if ($candidates.Count -eq 0) {
            $videoResults += [pscustomobject]@{
                extension = $ext
                status = "unknown"
                matched_demuxer = ""
                notes = "no deterministic demuxer mapping configured"
            }
            continue
        }

        $match = $null
        foreach ($name in $candidates) {
            if ($demuxers.Contains($name)) {
                $match = $name
                break
            }
        }

        if ($null -ne $match) {
            $videoResults += [pscustomobject]@{
                extension = $ext
                status = "supported"
                matched_demuxer = $match
                notes = ""
            }
        } else {
            $videoResults += [pscustomobject]@{
                extension = $ext
                status = "tool-dependent"
                matched_demuxer = ""
                notes = "expected demuxer not present: $($candidates -join ', ')"
            }
        }
    }
}

$archiveResults = @()
if ($null -ne $sevenZip) {
    foreach ($fmt in @("Iso", "PDF")) {
        $archiveResults += [pscustomobject]@{
            extension = $fmt.ToLowerInvariant()
            status = if (Test-7zFormatSupport -SevenZipPath $sevenZip.Source -FormatName $fmt) { "supported" } else { "tool-dependent" }
        }
    }
}

Ensure-Dir -Path $OutDir
$reportPath = Join-Path $OutDir $ReportName

$lines = @()
$lines += "# T025 Extension Capability Probe"
$lines += ""
$lines += "Generated: $(Get-Date -Format 'yyyy-MM-dd HH:mm:ss')"
$lines += ""
$lines += "## Tool Discovery"
$lines += ""
$lines += "- ffmpeg: $(if ($null -ne $ffmpeg) { $ffmpeg.Source } else { 'not found' })"
$lines += "- ffprobe: $(if ($null -ne $ffprobe) { $ffprobe.Source } else { 'not found' })"
$lines += "- archive extractor (7z/7za): $(if ($null -ne $sevenZip) { $sevenZip.Source } else { 'not found' })"
$lines += ""

if ($null -ne $ffmpeg) {
    $ffmpegVersion = (& $ffmpeg.Source -version 2>&1 | Select-Object -First 1)
    $lines += "- ffmpeg version: $ffmpegVersion"
}
if ($null -ne $ffprobe) {
    $ffprobeVersion = (& $ffprobe.Source -version 2>&1 | Select-Object -First 1)
    $lines += "- ffprobe version: $ffprobeVersion"
}
if ($null -ne $sevenZip) {
    $sevenVersion = (& $sevenZip.Source 2>&1 | Select-Object -First 2 | Out-String).Trim()
    if (-not [string]::IsNullOrWhiteSpace($sevenVersion)) {
        $lines += "- 7z version: $($sevenVersion -replace "`r?`n", " | ")"
    }
}

$lines += ""
$lines += "## Video Extension Probe (ffmpeg demuxers)"
$lines += ""
if ($null -eq $ffmpeg) {
    $lines += "ffmpeg was not found, so video extension probing was skipped."
} else {
    $lines += "| extension | status | matched demuxer | notes |"
    $lines += "| --- | --- | --- | --- |"
    foreach ($row in $videoResults) {
        $lines += "| $($row.extension) | $($row.status) | $($row.matched_demuxer) | $($row.notes) |"
    }
}

$lines += ""
$lines += "## Archive Extension Probe (7z formats)"
$lines += ""
if ($null -eq $sevenZip) {
    $lines += "7z/7za was not found, so archive extension probing was skipped."
} else {
    $lines += "| extension | status |"
    $lines += "| --- | --- |"
    foreach ($row in $archiveResults) {
        $lines += "| $($row.extension) | $($row.status) |"
    }
}

$lines += ""
$lines += "## Notes"
$lines += ""
$lines += "- This probe validates tool capability signals (demuxer and format availability), not full end-to-end thumbnail quality."
$lines += "- Representative media and archive samples are still required for final user verification of preview quality and extractor behavior."

Set-Content -LiteralPath $reportPath -Value ($lines -join "`r`n") -Encoding UTF8
Write-Host "Wrote $reportPath"
