# Format Workbench 0.1.0 · Windows / GPUI

Format Workbench 是独立重写的桌面媒体转换器，参考了 FormatFactory 5.22 的静态分析证据。它不是 FormatFactory 原始源码、官方版本或完整等价实现。界面只借鉴 OpenNotas 的三栏布局、留白、低饱和配色和紧凑交互；本产品仍是媒体转换器。

## 使用

本源码仓库不提交预编译可执行文件。先按下方说明构建（Windows 可运行 `./build.ps1`），然后运行 `portable/FormatWorkbench.exe` 或 `portable/FormatWorkbench.cmd`。需要另行安装 `ffmpeg.exe` 和 `ffprobe.exe`（放在 PATH、程序旁或 `tools` 目录）；本发布包不捆绑 FFmpeg。添加媒体文件，选择输出格式，再按需配置转换选项。源文件不会覆盖，已有输出会使用递增名称。

应用会在临时文件写入成功后用 ffprobe 检查输出流，再发布到目标目录。音视频不上传，设置和预设仅存本地。Windows 默认配置位于 `%LOCALAPPDATA%/format-workbench`。

## 输出格式

- 视频容器：MP4、MKV、WebM、MOV、AVI、TS、MPG、FLV、WMV
- 音频：MP3、M4A、AAC、WAV、FLAC、OGG、Opus、WMA、AIFF、AC3
- 图片：GIF、PNG、JPG、WebP、BMP、TIFF、AVIF

图片输出从视频提取单帧，GIF 输出为动画。编码器及兼容性取决于本机 FFmpeg 编译功能；缺少编码器时会报错，不会静默换编码器。

## 高级设置与任务

- 宽高可分别自定义；只填一边等比缩放，两边都填可选等比留边、等比裁满或拉伸。YUV420 奇数尺寸会被明确拒绝，不暗中改值。
- 可选 x264/x265、VP8/VP9、AV1、MPEG 系列及 NVENC/QSV/AMF 项。支持 CRF/CQ、目标码率、CBR、帧率、峰值/缓冲区、Profile/Level、GOP、B 帧、线程、像素格式和预设。**目标码率/CBR 不显示或校验 CRF 输入**；质量模式才显示 CRF/CQ。部分软件编码器支持真正两遍编码。
- 音频编码器、码率、采样率、声道、流复制、禁用/保留全部音轨；选段、变速、音量、旋转镜像、裁切、去隔行、降噪、锐化、颜色调整、淡化、倒放、响度标准化和回声。
- 字幕忽略/封装/烧录，外部字幕或内嵌流；有限文字样式；静态图片水印的宽度、不透明度、位置和边距。
- 元数据保留/清除、标题/作者/备注；预设保存/载入；逐任务固定完整参数、复制、重排或重新排队。
- 视频/音频顺序拼接、替换音轨混流、音频混音、时长/等份精确分割；参数预览/复制；错误明示、临时文件清理。

## 从源码构建

本版使用 Rust 1.100.1、Windows MSVC 工具链与 Windows SDK。GPUI 固定上游 commit `cb549019fb2982acbfc92f86cf8db6347cf2a188`。本机的 clang-cl/xwin SDK 是构建环境，不包含在源码包内。

```powershell
cargo test --locked
cargo build --release --locked
```

也可运行 `./build.ps1`，调用 Cargo 构建并复制到 `portable/`。依赖缓存完整时可添加 `--offline`。

## 验证与范围

0.1.0 的 Windows 发布构建通过当时的 32 项 Rust 单测及实际 `--self-test`：26 种输出格式、自定义 HEVC 参数、CBR、x264/x265/VP9 两遍编码、NVENC H.264/HEVC 三种码率模式、组合/分割、字幕水印复杂路径、取消清理及不覆盖。详细结果和限制见 `BUILD-NOTES.md`、`FEATURE-COVERAGE.md`。GUI 已启动及检查显示，不等同于所有控件操作验收。之后的界面与审阅修复目前有 43 项单测，在 Linux 上通过单测和 `--self-test`，Windows 目标（MSVC、GNU）可以编译，但尚未在 Windows 上重新运行，详见 `BUILD-NOTES.md`。

## 许可

本重建源码采用 Apache-2.0。GPUI 示例适配代码保留 Apache-2.0 声明，详见 `THIRD_PARTY_NOTICES.md`、`LICENSE-APACHE`。FFmpeg 不随包分发，须遵守所选构建及编码器的许可。
