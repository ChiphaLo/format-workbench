# 启动真实窗口，导入一个样片并截图；窗口没出现或进程提前退出则失败。
param([string]$Out = 'gui-smoke', [string]$Exe = './portable/FormatWorkbench.exe')
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$Out = (Resolve-Path $Out).Path
$sample = Join-Path $Out '示例 sample.mp4'
& ffmpeg -hide_banner -v error -y -f lavfi -i testsrc2=size=1280x720:rate=30 -f lavfi -i sine=frequency=440 -t 3 -pix_fmt yuv420p $sample
if ($LASTEXITCODE -ne 0) { throw 'ffmpeg sample failed' }
$env:FW_CONFIG_DIR = Join-Path $Out 'config'
$p = Start-Process $Exe -ArgumentList ('"' + $sample + '"') -PassThru
try {
    for ($i = 0; $i -lt 60 -and -not $p.HasExited -and $p.MainWindowHandle -eq 0; $i++) {
        Start-Sleep -Milliseconds 500
        $p.Refresh()
    }
    if ($p.HasExited) { throw "app exited early with code $($p.ExitCode)" }
    if ($p.MainWindowHandle -eq 0) { throw 'no window appeared within 30 s' }
    Start-Sleep -Seconds 6
    $p.Refresh()
    if ($p.HasExited) { throw "app exited with code $($p.ExitCode)" }
    Write-Host "Window: $($p.MainWindowTitle)"
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
    $bmp.Save((Join-Path $Out 'window.png'))
    $g.Dispose(); $bmp.Dispose()
} finally {
    if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }
}
