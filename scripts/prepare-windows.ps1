# Prepare Windows sidecars for a local build or CI run.
$ErrorActionPreference = "Stop"

$Root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$Bin = Join-Path $Root "src-tauri\binaries"
$Win = Join-Path $Root "src-tauri\resources\win"
$Cache = Join-Path $Root ".build\cache"
New-Item -ItemType Directory -Force -Path $Bin, $Win, $Cache | Out-Null

function Get-RemoteFile([string]$Url, [string]$Dest) {
    if (-not (Test-Path $Dest)) {
        Write-Host "downloading $Url"
        Invoke-WebRequest -Uri $Url -OutFile $Dest -UseBasicParsing
    }
}

function Expand-Package([string]$Zip, [string]$Dest) {
    if (Test-Path $Dest) { Remove-Item -Recurse -Force $Dest }
    Expand-Archive -Path $Zip -DestinationPath $Dest -Force
}

$Triple = "x86_64-pc-windows-msvc"

# ---- FFmpeg ---------------------------------------------------------------
$ffZip = Join-Path $Cache "ffmpeg-essentials.zip"
Get-RemoteFile "https://www.gyan.dev/ffmpeg/builds/packages/ffmpeg-9.1-essentials_build.zip" $ffZip
$ffDir = Join-Path $Cache "ffmpeg"
Expand-Package $ffZip $ffDir
$ffmpeg = Get-ChildItem $ffDir -Recurse -Filter ffmpeg.exe | Select-Object -First 1
$ffprobe = Get-ChildItem $ffDir -Recurse -Filter ffprobe.exe | Select-Object -First 1
if (-not $ffmpeg -or -not $ffprobe) { throw "ffmpeg.exe/ffprobe.exe not found in package" }
Copy-Item $ffmpeg.FullName (Join-Path $Bin "ffmpeg-$Triple.exe") -Force
Copy-Item $ffprobe.FullName (Join-Path $Bin "ffprobe-$Triple.exe") -Force

# ---- Real-ESRGAN ncnn -----------------------------------------------------
$resrganZip = Join-Path $Cache "realesrgan-ncnn-vulkan-windows.zip"
Get-RemoteFile "https://github.com/xinntao/Real-ESRGAN/releases/download/v0.2.5.0/realesrgan-ncnn-vulkan-20220424-windows.zip" $resrganZip
$resrganDir = Join-Path $Cache "realesrgan-windows"
Expand-Package $resrganZip $resrganDir
$resrganExe = Get-ChildItem $resrganDir -Recurse -Filter realesrgan-ncnn-vulkan.exe | Select-Object -First 1
if (-not $resrganExe) { throw "realesrgan-ncnn-vulkan.exe not found" }
Copy-Item $resrganExe.FullName (Join-Path $Bin "realesrgan-ncnn-vulkan-$Triple.exe") -Force
Get-ChildItem $resrganDir -Recurse -Filter *.dll | ForEach-Object {
    Copy-Item $_.FullName (Join-Path $Win $_.Name) -Force
}

# ---- RIFE ncnn ------------------------------------------------------------
$rifeZip = Join-Path $Cache "rife-ncnn-vulkan-windows.zip"
Get-RemoteFile "https://github.com/nihui/rife-ncnn-vulkan/releases/download/20221029/rife-ncnn-vulkan-20221029-windows.zip" $rifeZip
$rifeDir = Join-Path $Cache "rife-windows"
Expand-Package $rifeZip $rifeDir
$rifeExe = Get-ChildItem $rifeDir -Recurse -Filter rife-ncnn-vulkan.exe | Select-Object -First 1
if (-not $rifeExe) { throw "rife-ncnn-vulkan.exe not found" }
Copy-Item $rifeExe.FullName (Join-Path $Bin "rife-ncnn-vulkan-$Triple.exe") -Force
Get-ChildItem $rifeDir -Recurse -Filter *.dll | ForEach-Object {
    Copy-Item $_.FullName (Join-Path $Win $_.Name) -Force
}

# ---- sanity ---------------------------------------------------------------
$required = @(
    "ffmpeg-$Triple.exe",
    "ffprobe-$Triple.exe",
    "realesrgan-ncnn-vulkan-$Triple.exe",
    "rife-ncnn-vulkan-$Triple.exe"
)
foreach ($name in $required) {
    $path = Join-Path $Bin $name
    if (-not (Test-Path $path)) { throw "missing sidecar: $name" }
}

$ffmpegPath = Join-Path $Bin "ffmpeg-$Triple.exe"
$filters = & $ffmpegPath -hide_banner -filters 2>$null
if (-not ($filters -match "vidstabdetect")) {
    throw "this FFmpeg build does not include vid.stab"
}
$encoders = & $ffmpegPath -hide_banner -encoders 2>$null
if (-not ($encoders -match "\spng\s")) {
    throw "this FFmpeg build does not include the PNG encoder"
}
Write-Host "Windows sidecars ready in $Bin"
