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
    # 只有窗口标题不算画出来了：确认画面里真有界面的几种底色。
    $want = @{ 'FF171717' = 0; 'FFFFFFFF' = 0; 'FFF5F5F5' = 0 }
    $colors = @{}
    $total = 0
    for ($y = 0; $y -lt $b.Height; $y += 3) {
        for ($x = 0; $x -lt $b.Width; $x += 3) {
            $c = $bmp.GetPixel($x, $y).Name.ToUpper()
            $colors[$c] = 1
            if ($want.ContainsKey($c)) { $want[$c]++ }
            $total++
        }
    }
    $g.Dispose(); $bmp.Dispose()
    $share = $want.GetEnumerator() | Sort-Object Name | ForEach-Object { '{0} {1:P1}' -f $_.Name, ($_.Value / $total) }
    Write-Host "Screen $($b.Width)x$($b.Height), $($colors.Count) colours: $($share -join ', ')"
    foreach ($k in $want.Keys) {
        if ($want[$k] -lt $total * 0.005) { throw "window looks blank: colour $k is missing" }
    }
} finally {
    if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }
}
