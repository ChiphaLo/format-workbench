# 构建与验证记录

更新：2026-12-13（Asia/Singapore 客户端日期）；版本：0.1.0；目标：Windows x86_64 MSVC / GPUI。

## 构建

- Cargo.lock 固定依赖；GPUI revision `cb549019fb2982acbfc92f86cf8db6347cf2a188`。
- Rust 1.100.1、clang-cl/lld-link、xwin MSVC + Windows SDK sysroot。
- 格式检查通过；`cargo test --offline --locked` 32 项通过；`cargo build --release --offline --locked` 通过。

## 发布版行为自测

最终发布构建二进制运行 `--self-test`，使用全新空目录及实际 FFmpeg/ffprobe。工作区日志 `work/logs/advanced-release-self-test-final.log`，退出码 0，最后 `SELF TEST OK`。

- 26 种格式生成并探测实际视频/音频 codec。
- HEVC、854×480、25 fps、AAC 48 kHz 双声道；目标视频/音频码率 2371/157 kb/s；ABR 下无效 CRF 不阻塞转换。
- CBR 512 kb/s，ffprobe 均值约 522 kb/s（2 秒样例，不证明严格逐时恒定）。
- x264/x265/VP9 真正两遍，426×240、30000/1001 fps、371 kb/s 目标，pass 清理通过。
- RTX 2080 Ti 上 NVENC H.264/HEVC 的 CRF、ABR、CBR 实际编码均通过；ABR/CBR 下无效 CRF 不阻塞转换。
- 选段/变速、旋转、音频采样率/声道、滤镜/倒放、字幕烧录/封装、中文元数据、水印、多音轨、禁音/无音轨、流复制。
- 视频/音频拼接、替换音轨混流、混音、时长/等份分割、不覆盖、失败清理、冲突拒绝、两遍取消/scratch 清理。

## CRF 修复与界面验证

修复用户截图中目标码率模式仍显示/强制校验 CRF 的问题：ABR/CBR 隐藏且不解析 CRF，后端不以无关 CRF 值拒绝；质量模式仍校验整数及范围。新增 UI 解析、设置、FFmpeg 参数测试。preview.png 为真实 GPUI 窗口截图，目标码率模式只有码率输入。

已用隔离 FW_CONFIG_DIR 启动发布版并检查队列、参数页、三栏布局；预设保存 JSON 已检查。用户要求后台调试后，未再移动鼠标、抢焦点或做前台操作。**没有完成 GUI 按钮级转换验收**，媒体功能由同一工作流的发布版自测验证。

## 边界与发布物

- FFmpeg/ffprobe 为外部依赖，不捆绑；硬件只测本机 RTX 2080 Ti，QSV/AMF、其他驱动/平台未实测，SVT-AV1 取决于 FFmpeg 构建。
- portable/FormatWorkbench.exe：11,929,600 bytes。
- SHA-256：`2DFC5EC25E4AE18FD527E14F4D2BA8AD179620E52858309E0A304C4D384E25A2`。
- 构建源码含 src/、Cargo.toml、Cargo.lock、build.ps1 与许可证；不含本地 SDK/sysroot、测试媒体或用户配置。

独立部分重建，不是原版源码/完整等价版本。缺口见 FEATURE-COVERAGE.md。原装 FormatFactory 未修改。

## 0.1.0 之后的改动（2026-12-15）

GUI 交互改版（PR #1）和审阅遗留项修复之后，以下内容已验证：

- Linux（Rust 1.100.1）：`cargo test --locked` 43 项通过；`--self-test` 使用系统 FFmpeg 通过，最后 `SELF TEST OK`。
- Windows：在 Linux 上 `cargo check --locked --target x86_64-pc-windows-msvc` 和 `x86_64-pc-windows-gnu` 均通过，无编译警告；MinGW 能链接出 exe。
- **尚未在 Windows 上实际运行**：MSVC 发布构建、Windows 上的单测和 `--self-test`、GUI 操作都需要在 Windows 机器上重新跑。

## 0.1.0 之后的改动（2026-12-31）

用真实素材逐种转换，先记录失败，再修复；每一项都进了 `--self-test`：

- 修复：奇数边长转 H.264/HEVC；5.1(side) 音频转 Opus/WMA/WebM/WMV；8、22.05、96 kHz 音频转 OGG/WMA；静态图转 GIF；小图转 GIF 被放大；透明图转 JPG/BMP 背景变色；GBK 与 UTF-16 字幕封装失败或乱码；MP4 内嵌字幕封装进 MKV；竖拍视频拼接后变横；MKV 源两遍编码在第二遍失败或卡住；转换途中关窗口会留下 FFmpeg 进程和临时文件；Windows 网络共享路径还原错误。
- 新增：目标大小、只换容器、选音轨、保留全部内嵌字幕、保留封面、更多输入扩展名、输出到源文件旁、文件名后缀、最多 8 个并行、剩余时间与完成小结、转换途中添加文件、清除已完成、删除预设、手动指定 FFmpeg 位置。

验证情况：

- Linux（Rust 1.100.1，FFmpeg 6.1.1）：58 项单测通过，`--self-test` 通过；在虚拟桌面上实际操作过队列、目标大小、只换容器、输出到源文件旁、预设保存与删除、缺少 FFmpeg 的提示、转换途中关窗口。
- 文件选择对话框、拖放、转换途中添加文件没有在界面上实测。
- Windows（GitHub 的 windows-latest 机器，MSVC，FFmpeg 9.1）：发布构建成功，57 项单测通过（另 1 项只适用于 Unix），`--self-test` 通过；发布版能启动窗口并画出界面。由 `.github/workflows/ci.yml` 每次推送时重跑，结果以 Actions 页面为准。
- Windows 上没有人工操作过界面；那台机器没有独立显卡，NVENC/QSV/AMF 这次没有重测。
