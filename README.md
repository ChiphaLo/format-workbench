# Format Workbench · 格式工作台

在自己电脑上转换视频、音频和图片的桌面程序。用 Rust 和 GPUI 写界面，用本机的 FFmpeg 干活，文件不上传，源文件不改动。

![操作演示：选文件、设定目标大小、选音轨、开始转换](docs/demo.gif)

## 能做什么

| | |
|---|---|
| **转换** | 输出 9 种视频、10 种音频、7 种图像格式；可以只换容器不重新编码 |
| **压缩** | 按画质、码率，或直接填“每个文件不超过多少 MB” |
| **组合** | 顺序拼接、替换音轨、混音、按时长或等份分割 |
| **画面** | 缩放、裁切、旋转镜像、变速、倒放、去隔行、降噪、锐化、调色、淡入淡出、图片水印 |
| **声音** | 选音轨或保留全部、音量、降噪、响度标准化、采样率与声道；转 MP3 / M4A / FLAC 时保留封面 |
| **字幕** | 封装或烧录，外部文件自动识别 UTF-8 / UTF-16 / GBK，内嵌字幕可以全部保留 |
| **批量** | 拖放文件或文件夹，最多 8 个同时处理，显示剩余时间，转换途中也能继续添加 |

输出格式：

- **视频：** MP4、MKV、WebM、MOV、AVI、TS、MPG、FLV、WMV
- **音频：** MP3、M4A、AAC、WAV、FLAC、OGG、Opus、WMA、AIFF、AC3
- **图像：** GIF、PNG、JPG、WebP、BMP、TIFF、AVIF

视频可以转成 GIF 动图，不能转成静态图片。能不能用某个编码器取决于你的 FFmpeg；缺少时会明说，不会悄悄换一个。

## 开始使用

Windows 可以直接下载 [0.1.0 发布版](https://github.com/ChiphaLo/format-workbench/releases/tag/v0.1.0) 的 `FormatWorkbench.exe`，装好 FFmpeg 就能运行。它是 2026 年 12 月 12 日的版本，不含之后的改动；想用最新功能需要自己构建：

1. 装好 [Rust](https://rustup.rs) 1.100.1 或更新版本。Windows 还需要 Visual Studio 的 C++ 生成工具和 Windows SDK。
2. 装好 FFmpeg（要同时有 `ffmpeg` 和 `ffprobe`），例如：

   ```powershell
   winget install Gyan.FFmpeg
   ```

3. 构建，完成后运行 `portable/FormatWorkbench.exe`：

   ```powershell
   ./build.ps1
   ```

程序会在自身目录、旁边的 `tools` 文件夹、PATH、Scoop 和 Chocolatey 里找 FFmpeg。找不到时顶部会提示，可以直接选它所在的文件夹。

Linux 上可以用 `cargo run --release` 运行，构建需要 `libxkbcommon-dev`、`libxkbcommon-x11-dev` 和 `libfontconfig-dev`。

## 一次转换经过哪些步骤

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/architecture-dark.svg">
  <img alt="界面、设置校验、生成参数、FFmpeg 子进程、临时文件夹、ffprobe 复核，最后发布到输出位置" src="docs/architecture-light.svg">
</picture>

输出先写进临时文件夹，用 ffprobe 核对编码、尺寸、帧率和声道后才改名发布。已有同名文件时加序号，不覆盖。

## 设置存在哪里

设置和预设只存在本机：Windows 在 `%LOCALAPPDATA%/format-workbench`，Linux 在 `~/.config/format-workbench`。设置文件损坏时会先备份，再用默认设置启动。

## 开发与验证

```powershell
cargo test --locked
```

`--self-test` 会用真实的 FFmpeg 生成样片，跑完全部输出格式和组合任务，再逐个核对结果。它需要一个全新的空文件夹：

```powershell
$env:FW_TEST_DIR = "$env:TEMP\fw-self-test"
cargo run --locked -- --self-test
```

每次推送都会由 GitHub Actions 在 Windows 和 Linux 上跑单测与自检。实测过什么、还没测什么，见 [BUILD-NOTES.md](BUILD-NOTES.md)；完整功能和限制见 [FEATURE-COVERAGE.md](FEATURE-COVERAGE.md)。

## 来历与许可

这是独立重写的程序，参考了对 FormatFactory 5.22 的静态分析，不是它的源码、官方版本或完整等价实现。

源码采用 Apache-2.0。输入框改自 GPUI 的示例，声明见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。FFmpeg 不随程序分发，使用时须遵守你所用版本的许可。
