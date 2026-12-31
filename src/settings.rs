use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const VIDEO_FORMATS: &[&str] = &[
    "mp4", "mkv", "webm", "mov", "avi", "ts", "mpg", "flv", "wmv",
];
pub const AUDIO_FORMATS: &[&str] = &[
    "mp3", "m4a", "aac", "wav", "flac", "ogg", "opus", "wma", "aiff", "ac3",
];
pub const IMAGE_FORMATS: &[&str] = &["gif", "png", "jpg", "webp", "bmp", "tiff", "avif"];
pub const FORMATS: &[&str] = &[
    "mp4", "mkv", "webm", "mov", "avi", "ts", "mpg", "flv", "wmv", "mp3", "m4a", "aac", "wav",
    "flac", "ogg", "opus", "wma", "aiff", "ac3", "gif", "png", "jpg", "webp", "bmp", "tiff",
    "avif",
];
pub const VIDEO_ENCODERS: &[&str] = &[
    "auto",
    "copy",
    "libx264",
    "libx265",
    "libvpx-vp9",
    "libvpx",
    "libaom-av1",
    "libsvtav1",
    "h264_nvenc",
    "hevc_nvenc",
    "av1_nvenc",
    "h264_qsv",
    "hevc_qsv",
    "av1_qsv",
    "h264_amf",
    "hevc_amf",
    "av1_amf",
    "mpeg4",
    "mpeg2video",
    "wmv2",
    "flv",
    "ffv1",
    "libtheora",
];
pub const AUDIO_ENCODERS: &[&str] = &[
    "auto",
    "copy",
    "aac",
    "libmp3lame",
    "libopus",
    "libvorbis",
    "flac",
    "alac",
    "pcm_s16le",
    "pcm_s24le",
    "pcm_f32le",
    "pcm_s16be",
    "wmav2",
    "ac3",
    "eac3",
];

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub format: String,
    pub quality: u8,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub scale_mode: String,
    pub video_codec: String,
    pub video_rate_mode: String,
    pub video_bitrate: u32,
    /// Largest file in MB (10^6 bytes) for the `size` rate mode.
    pub target_size: f64,
    pub crf: u8,
    pub maxrate: Option<u32>,
    pub buffer_size: Option<u32>,
    pub two_pass: bool,
    pub frame_rate: Option<f64>,
    pub preset: String,
    pub pixel_format: String,
    pub profile: String,
    pub level: String,
    pub gop: Option<u32>,
    pub b_frames: Option<u8>,
    pub threads: u16,
    pub audio_codec: String,
    pub bitrate: u32,
    pub audio_sample_rate: u32,
    pub audio_channels: u8,
    pub disable_audio: bool,
    pub all_audio_streams: bool,
    /// Which source audio track to use (0 = first) unless all are kept.
    pub audio_stream: u32,
    pub start: f64,
    pub end: Option<f64>,
    pub speed: f64,
    pub volume: f64,
    pub rotation: u16,
    pub flip_horizontal: bool,
    pub flip_vertical: bool,
    pub crop_width: u32,
    pub crop_height: u32,
    pub crop_x: u32,
    pub crop_y: u32,
    pub deinterlace: bool,
    pub video_denoise: bool,
    pub sharpen: bool,
    pub brightness: f64,
    pub contrast: f64,
    pub saturation: f64,
    pub video_fade_in: f64,
    pub video_fade_out: f64,
    pub audio_fade_in: f64,
    pub audio_fade_out: f64,
    pub reverse: bool,
    pub audio_denoise: bool,
    pub normalize_audio: bool,
    pub echo: bool,
    pub subtitle_mode: String,
    pub subtitle_path: PathBuf,
    pub subtitle_stream: u32,
    pub all_subtitles: bool,
    pub subtitle_encoding: String,
    pub subtitle_font: String,
    pub subtitle_size: u32,
    pub subtitle_color: String,
    pub subtitle_outline: f64,
    pub watermark_path: PathBuf,
    pub watermark_width: u32,
    pub watermark_opacity: f64,
    pub watermark_position: String,
    pub watermark_margin: u32,
    pub keep_metadata: bool,
    pub metadata_title: String,
    pub metadata_author: String,
    pub metadata_comment: String,
    pub output_dir: PathBuf,
    /// Write next to each source file instead of into `output_dir`.
    pub output_beside: bool,
    /// Added to converted file names as `name_suffix.ext`; empty keeps the source name.
    pub name_suffix: String,
    /// Files converted at the same time.
    pub parallel: u8,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            format: "mp4".into(),
            quality: 1,
            width: None,
            height: None,
            scale_mode: "fit".into(),
            video_codec: "auto".into(),
            video_rate_mode: "crf".into(),
            video_bitrate: 4000,
            target_size: 25.,
            crf: 23,
            maxrate: None,
            buffer_size: None,
            two_pass: false,
            frame_rate: None,
            preset: "auto".into(),
            pixel_format: "yuv420p".into(),
            profile: "auto".into(),
            level: "auto".into(),
            gop: None,
            b_frames: None,
            threads: 0,
            audio_codec: "auto".into(),
            bitrate: 192,
            audio_sample_rate: 0,
            audio_channels: 0,
            disable_audio: false,
            all_audio_streams: false,
            audio_stream: 0,
            start: 0.,
            end: None,
            speed: 1.,
            volume: 1.,
            rotation: 0,
            flip_horizontal: false,
            flip_vertical: false,
            crop_width: 0,
            crop_height: 0,
            crop_x: 0,
            crop_y: 0,
            deinterlace: false,
            video_denoise: false,
            sharpen: false,
            brightness: 0.,
            contrast: 1.,
            saturation: 1.,
            video_fade_in: 0.,
            video_fade_out: 0.,
            audio_fade_in: 0.,
            audio_fade_out: 0.,
            reverse: false,
            audio_denoise: false,
            normalize_audio: false,
            echo: false,
            subtitle_mode: "none".into(),
            subtitle_path: PathBuf::new(),
            subtitle_stream: 0,
            all_subtitles: false,
            subtitle_encoding: "auto".into(),
            subtitle_font: "Microsoft YaHei".into(),
            subtitle_size: 24,
            subtitle_color: "FFFFFF".into(),
            subtitle_outline: 1.,
            watermark_path: PathBuf::new(),
            watermark_width: 0,
            watermark_opacity: 1.,
            watermark_position: "br".into(),
            watermark_margin: 16,
            keep_metadata: true,
            metadata_title: String::new(),
            metadata_author: String::new(),
            metadata_comment: String::new(),
            output_dir: std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|p| p.join("Converted")))
                .unwrap_or_else(|| "Converted".into()),
            output_beside: false,
            name_suffix: "converted".into(),
            parallel: 1,
        }
    }
}
impl Settings {
    pub fn video(&self) -> bool {
        VIDEO_FORMATS.contains(&self.format.as_str())
    }
    pub fn audio(&self) -> bool {
        AUDIO_FORMATS.contains(&self.format.as_str())
    }
    pub fn image(&self) -> bool {
        IMAGE_FORMATS.contains(&self.format.as_str())
    }
    pub fn set_format(&mut self, format: &str) {
        self.format = format.into();
        self.video_codec = "auto".into();
        self.audio_codec = "auto".into();
        self.preset = "auto".into();
        self.profile = "auto".into();
        self.level = "auto".into();
        self.two_pass = false;
        self.video_rate_mode = if ["mp4", "mkv", "webm", "mov"].contains(&format) {
            "crf"
        } else {
            "abr"
        }
        .into();
    }
    pub fn effective_video_codec(&self) -> &str {
        if self.video_codec != "auto" {
            return &self.video_codec;
        }
        match self.format.as_str() {
            "webm" => "libvpx-vp9",
            "avi" => "mpeg4",
            "ts" | "mpg" => "mpeg2video",
            "flv" => "flv",
            "wmv" => "wmv2",
            _ => "libx264",
        }
    }
    pub fn effective_audio_codec(&self) -> &str {
        if self.audio_codec != "auto" {
            return &self.audio_codec;
        }
        match self.format.as_str() {
            "mp3" | "avi" | "flv" => "libmp3lame",
            "webm" | "opus" => "libopus",
            "wav" => "pcm_s16le",
            "aiff" => "pcm_s16be",
            "flac" => "flac",
            "ogg" => "libvorbis",
            "wma" | "wmv" => "wmav2",
            "ac3" => "ac3",
            "mpg" => "ac3",
            _ => "aac",
        }
    }
    pub fn video_transform(&self) -> bool {
        self.width.is_some()
            || self.height.is_some()
            || self.rotation != 0
            || self.flip_horizontal
            || self.flip_vertical
            || self.speed != 1.
            || self.reverse
            || self.crop_width > 0
            || self.deinterlace
            || self.video_denoise
            || self.sharpen
            || self.brightness != 0.
            || self.contrast != 1.
            || self.saturation != 1.
            || self.video_fade_in > 0.
            || self.video_fade_out > 0.
            || self.subtitle_mode == "burn"
            || !self.watermark_path.as_os_str().is_empty()
    }
    pub fn audio_transform(&self) -> bool {
        self.speed != 1.
            || self.volume != 1.
            || self.reverse
            || self.audio_fade_in > 0.
            || self.audio_fade_out > 0.
            || self.audio_denoise
            || self.normalize_audio
            || self.echo
            || self.audio_channels > 0
            || self.audio_sample_rate > 0
    }
    /// Turns the `size` mode into the average bitrate that fits `target_size` for this duration.
    /// Other modes are returned unchanged.
    /// `sensible` caps it so that a file already below the target does not grow.
    pub fn with_size_budget(
        &self,
        duration: f64,
        audio_tracks: usize,
        sensible: f64,
    ) -> Result<Settings> {
        let mut s = self.clone();
        if s.video_rate_mode != "size" || !s.video() {
            return Ok(s);
        }
        if duration <= 0. {
            bail!("无法确定媒体时长，不能按目标大小压缩");
        }
        let audio = if s.disable_audio {
            0.
        } else if ["flac", "alac"].contains(&s.effective_audio_codec())
            || s.effective_audio_codec().starts_with("pcm_")
        {
            bail!("按目标大小压缩时，音频请选 AAC、MP3 或 Opus 等有损编码");
        } else {
            s.bitrate as f64 * audio_tracks as f64
        };
        // 3% is left for the container and the encoder's rate control.
        let total = s.target_size * 8000. * 0.97 / duration;
        let video = total - audio;
        if video < 40. {
            bail!(
                "目标 {} MB 对 {:.0} 秒的视频太小，至少约 {:.1} MB；可以缩短选段或降低音频码率",
                crate::encoder::number(s.target_size),
                duration,
                ((40. + audio) * duration / 8000. / 0.97 * 10.).ceil() / 10.
            );
        }
        s.video_bitrate = video.min(sensible).clamp(40., 200_000.) as u32;
        s.video_rate_mode = "abr".into();
        s.maxrate = None;
        s.buffer_size = None;
        s.two_pass = two_pass_codec(s.effective_video_codec());
        Ok(s)
    }
    pub fn validate(&self) -> Result<()> {
        if !(1..=8).contains(&self.parallel) {
            bail!("同时处理的文件数范围为 1–8");
        }
        if self.name_suffix.chars().count() > 64
            || self
                .name_suffix
                .chars()
                .any(|c| c.is_control() || r#"\/:*?"<>|"#.contains(c))
            || self.name_suffix.ends_with(['.', ' '])
        {
            bail!("文件名后缀最多 64 个字，不能含 \\ / : * ? \" < > |，也不能以点或空格结尾");
        }
        if !FORMATS.contains(&self.format.as_str()) {
            bail!("不支持的输出容器 {}", self.format);
        }
        if !self.start.is_finite() || self.start < 0. {
            bail!("开始时间必须为非负秒数");
        }
        if self.end.is_some_and(|v| !v.is_finite() || v <= self.start) {
            bail!("结束时间必须大于开始时间");
        }
        if !self.speed.is_finite() || !(0.25..=4.).contains(&self.speed) {
            bail!("播放速度范围为 0.25–4 倍");
        }
        if !self.volume.is_finite() || !(0.0..=4.).contains(&self.volume) {
            bail!("音量范围为 0–400%");
        }
        if self.output_dir.as_os_str().is_empty() {
            bail!("请选择输出目录");
        }
        if self.quality > 2 {
            bail!("图像质量档位无效");
        }
        if self.video() || self.image() {
            if self.width.is_some_and(|v| !(2..=8192).contains(&v))
                || self.height.is_some_and(|v| !(2..=8192).contains(&v))
            {
                bail!("宽高范围为 2–8192 像素；留空保持原尺寸");
            }
            if !["fit", "fill", "stretch"].contains(&self.scale_mode.as_str()) {
                bail!("缩放模式无效");
            }
            if ![0, 90, 180, 270].contains(&self.rotation) {
                bail!("旋转只支持 0/90/180/270 度");
            }
            if (self.crop_width == 0) != (self.crop_height == 0) {
                bail!("裁切宽和高必须同时填写，或同时为 0");
            }
            if [self.crop_width, self.crop_height, self.crop_x, self.crop_y]
                .iter()
                .any(|v| *v > 32768)
            {
                bail!("裁切参数超出范围");
            }
            if !self.brightness.is_finite()
                || !(-1.0..=1.0).contains(&self.brightness)
                || !self.contrast.is_finite()
                || !(0.0..=3.0).contains(&self.contrast)
                || !self.saturation.is_finite()
                || !(0.0..=3.0).contains(&self.saturation)
            {
                bail!("亮度范围 -1–1，对比度/饱和度范围 0–3");
            }
            if !self.watermark_opacity.is_finite()
                || !(0.0..=1.0).contains(&self.watermark_opacity)
                || self.watermark_width > 8192
                || self.watermark_margin > 8192
            {
                bail!("水印宽度/边距范围 0–8192，透明度范围 0–1");
            }
            if !["tl", "tr", "bl", "br", "center"].contains(&self.watermark_position.as_str()) {
                bail!("水印位置无效");
            }
        }
        if self.video() {
            let c = self.effective_video_codec();
            if !VIDEO_ENCODERS.contains(&self.video_codec.as_str()) {
                bail!("不支持的视频编码器 {}", self.video_codec);
            }
            if !video_compatible(&self.format, c) {
                bail!(
                    "容器 {} 不支持编码器 {}，请更换容器或编码器",
                    self.format,
                    c
                );
            }
            if c == "copy" {
                if self.video_transform() || self.frame_rate.is_some() || self.two_pass {
                    bail!("视频流复制不能同时缩放、变速、加滤镜、改帧率或两遍编码");
                }
            } else {
                if self.video_rate_mode == "size" {
                    if !self.target_size.is_finite()
                        || !(0.1..=100_000.).contains(&self.target_size)
                    {
                        bail!("目标大小范围为 0.1–100000 MB");
                    }
                    if !self.disable_audio && self.effective_audio_codec() == "copy" {
                        bail!("按目标大小压缩需要重新编码音频，不能选流复制");
                    }
                }
                if !["crf", "abr", "bitrate", "cbr", "size"]
                    .contains(&self.video_rate_mode.as_str())
                {
                    bail!("码率控制模式无效");
                }
                if !["crf", "size"].contains(&self.video_rate_mode.as_str())
                    && !(16..=200000).contains(&self.video_bitrate)
                {
                    bail!("视频码率范围为 16–200000 kb/s");
                }
                let max_crf = if c.starts_with("libvpx") || c.contains("av1") {
                    63
                } else {
                    51
                };
                if self.video_rate_mode == "crf" && self.crf > max_crf {
                    bail!("{c} 的 CRF/CQ 范围为 0–{max_crf}");
                }
                if self.video_rate_mode == "crf" && !quality_codec(c) {
                    bail!("{c} 不支持 CRF/CQ；请选择目标码率");
                }
                if self.two_pass && (self.video_rate_mode == "crf" || !two_pass_codec(c)) {
                    bail!("两遍编码需使用 x264/x265/VP8/VP9/MPEG 的目标码率模式");
                }
                if self
                    .frame_rate
                    .is_some_and(|v| !v.is_finite() || !(1.0..=240.).contains(&v))
                {
                    bail!("帧率范围为 1–240 fps，可填写 30000/1001");
                }
                if self.gop.is_some_and(|v| v == 0 || v > 10000)
                    || self.b_frames.is_some_and(|v| v > 16)
                    || self.threads > 256
                {
                    bail!("GOP 范围 1–10000，B 帧范围 0–16，线程范围 0–256");
                }
                if (["abr", "bitrate"].contains(&self.video_rate_mode.as_str())
                    && self.maxrate.is_some_and(|v| v == 0 || v > 200000))
                    || (self.video_rate_mode != "crf"
                        && self.buffer_size.is_some_and(|v| v == 0 || v > 2000000))
                {
                    bail!("峰值码率或缓冲区范围无效");
                }
                if ![
                    "auto",
                    "yuv420p",
                    "yuv422p",
                    "yuv444p",
                    "yuv420p10le",
                    "yuv422p10le",
                    "yuv444p10le",
                    "rgb24",
                    "rgba",
                    "gray",
                ]
                .contains(&self.pixel_format.as_str())
                {
                    bail!("不支持的像素格式");
                }
                if self.pixel_format.starts_with("yuv420")
                    && (self.width.is_some_and(|v| v % 2 != 0)
                        || self.height.is_some_and(|v| v % 2 != 0))
                {
                    bail!("YUV420 视频宽高必须为偶数；不会悄悄修改自定义尺寸");
                }
                if self.preset != "auto" {
                    if !preset_compatible(c, &self.preset) {
                        bail!(
                            "预设 {} 不适用于 {c}；请使用 auto 或相应编码器预设",
                            self.preset
                        );
                    }
                }
                if self.profile != "auto"
                    && (self.profile.is_empty()
                        || !self
                            .profile
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_'))
                {
                    bail!("Profile 仅可含字母、数字、下划线");
                }
                if self.level != "auto"
                    && (self.level.is_empty()
                        || !self.level.chars().all(|c| c.is_ascii_digit() || c == '.'))
                {
                    bail!("Level 应为 4.1 等数字");
                }
            }
        }
        if self.audio() || self.video() && !self.disable_audio {
            let c = self.effective_audio_codec();
            if !AUDIO_ENCODERS.contains(&self.audio_codec.as_str()) {
                bail!("不支持的音频编码器");
            }
            if !audio_compatible(&self.format, c) {
                bail!("容器 {} 不支持音频编码器 {c}", self.format);
            }
            if self.audio() && self.disable_audio {
                bail!("纯音频输出不能禁用音轨");
            }
            if self.audio() && self.all_audio_streams {
                bail!("纯音频容器只输出第一条音轨；请关闭保留全部音轨，或使用 MKV");
            }
            if c == "copy" && self.audio_transform() {
                bail!("音频流复制不能同时变速、改音量/采样率/声道或应用滤镜");
            }
            if !(8..=1536).contains(&self.bitrate) {
                bail!("音频码率范围为 8–1536 kb/s");
            }
            if c == "libmp3lame" && self.bitrate > 320 {
                bail!("MP3 码率不可超过 320 kb/s");
            }
            if self.audio_sample_rate != 0 && !(8000..=192000).contains(&self.audio_sample_rate) {
                bail!("采样率范围为 8000–192000 Hz，0 为源值");
            }
            if c == "libopus"
                && self.audio_sample_rate != 0
                && ![8000, 12000, 16000, 24000, 48000].contains(&self.audio_sample_rate)
            {
                bail!("Opus 采样率只支持 8000/12000/16000/24000/48000 Hz");
            }
            if self.audio_channels > 8 {
                bail!("声道数范围为 1–8，0 为自动");
            }
        }
        if [
            self.video_fade_in,
            self.video_fade_out,
            self.audio_fade_in,
            self.audio_fade_out,
        ]
        .iter()
        .any(|v| !v.is_finite() || !(0.0..=600.).contains(v))
        {
            bail!("淡入淡出时长范围为 0–600 秒");
        }
        if self.video() || self.image() {
            if !["none", "copy", "burn"].contains(&self.subtitle_mode.as_str()) {
                bail!("字幕模式无效");
            }
            if self.subtitle_mode == "copy"
                && !["mkv", "mp4", "mov", "webm"].contains(&self.format.as_str())
            {
                bail!("字幕封装仅支持 MKV/MP4/MOV/WebM");
            }
            if self.subtitle_mode == "copy" && (self.speed != 1. || self.reverse) {
                bail!("字幕封装不支持变速或倒放；请烧录字幕以保持时间同步");
            }
            if self.subtitle_mode == "burn" {
                if !(6..=200).contains(&self.subtitle_size)
                    || !self.subtitle_outline.is_finite()
                    || !(0.0..=10.0).contains(&self.subtitle_outline)
                {
                    bail!("字幕字号范围 6–200，描边范围 0–10");
                }
                if self.subtitle_color.len() != 6
                    || !self.subtitle_color.chars().all(|c| c.is_ascii_hexdigit())
                {
                    bail!("字幕颜色应为六位 RGB 十六进制，例如 FFFFFF");
                }
                if self
                    .subtitle_font
                    .contains([',', '\'', ';', ':', '=', '[', ']', '\\'])
                {
                    bail!("字体名称含不支持的标点");
                }
                if ![
                    "auto",
                    "UTF-8",
                    "UTF-16",
                    "GB18030",
                    "GBK",
                    "BIG5",
                    "WINDOWS-1252",
                ]
                .contains(&self.subtitle_encoding.as_str())
                {
                    bail!("字幕字符编码无效");
                }
            }
        }
        Ok(())
    }
}
pub fn preset_compatible(c: &str, preset: &str) -> bool {
    const CPU: &[&str] = &[
        "ultrafast",
        "superfast",
        "veryfast",
        "faster",
        "fast",
        "medium",
        "slow",
        "slower",
        "veryslow",
        "placebo",
    ];
    preset == "auto"
        || (c == "libx264" || c == "libx265") && CPU.contains(&preset)
        || c.ends_with("_nvenc") && ["p1", "p2", "p3", "p4", "p5", "p6", "p7"].contains(&preset)
        || c == "libsvtav1" && preset.parse::<u8>().is_ok_and(|v| v <= 13)
}
pub fn two_pass_codec(c: &str) -> bool {
    [
        "libx264",
        "libx265",
        "libvpx-vp9",
        "libvpx",
        "mpeg4",
        "mpeg2video",
    ]
    .contains(&c)
}
pub fn quality_codec(c: &str) -> bool {
    c.starts_with("libx26")
        || c.starts_with("libvpx")
        || c == "libaom-av1"
        || c == "libsvtav1"
        || c.ends_with("_nvenc")
        || c.ends_with("_qsv")
        || c.ends_with("_amf")
}
pub fn video_compatible(f: &str, c: &str) -> bool {
    if c == "auto" || c == "copy" {
        return true;
    }
    match f {
        "mkv" => true,
        "webm" => c.starts_with("libvpx") || c.contains("av1"),
        "mp4" | "mov" => {
            c.contains("264")
                || c.contains("265")
                || c.contains("hevc")
                || c.contains("av1")
                || c == "mpeg4"
                || c == "mpeg2video"
                || c == "libvpx-vp9"
        }
        "avi" => ["libx264", "mpeg4", "ffv1", "mpeg2video"].contains(&c),
        "ts" => c.contains("264") || c.contains("265") || c.contains("hevc") || c == "mpeg2video",
        "mpg" => c == "mpeg2video",
        "flv" => c == "flv" || c.contains("264"),
        "wmv" => c == "wmv2",
        _ => false,
    }
}
pub fn audio_compatible(f: &str, c: &str) -> bool {
    if c == "auto" || c == "copy" {
        return true;
    }
    match f {
        "mkv" => true,
        "webm" => ["libopus", "libvorbis"].contains(&c),
        "mp4" | "mov" => ["aac", "libmp3lame", "alac", "ac3", "eac3", "libopus"].contains(&c),
        "avi" => ["libmp3lame", "pcm_s16le", "pcm_s24le", "ac3"].contains(&c),
        "ts" => ["aac", "libmp3lame", "ac3", "eac3"].contains(&c),
        "mpg" => ["ac3", "libmp3lame", "pcm_s16be"].contains(&c),
        "flv" => ["aac", "libmp3lame"].contains(&c),
        "wmv" | "wma" => c == "wmav2",
        "mp3" => c == "libmp3lame",
        "m4a" => ["aac", "alac", "ac3", "eac3"].contains(&c),
        "aac" => c == "aac",
        "wav" => c.starts_with("pcm_") || ["libmp3lame", "ac3"].contains(&c),
        "aiff" => ["pcm_s16be", "pcm_s16le", "pcm_s24le"].contains(&c),
        "flac" => c == "flac",
        "ogg" => ["libvorbis", "libopus", "flac"].contains(&c),
        "opus" => c == "libopus",
        "ac3" => ["ac3", "eac3"].contains(&c),
        _ => false,
    }
}
/// Guesses the encoding of a subtitle file: a byte-order mark or valid UTF-8 is certain, anything
/// else is almost always GBK/GB18030 for the Chinese subtitles this app is used with.
pub fn detect_subtitle_encoding(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        "UTF-16"
    } else if std::str::from_utf8(bytes).is_ok() {
        "UTF-8"
    } else {
        "GB18030"
    }
}
/// Decodes UTF-16 text by its byte-order mark; little endian when there is none.
pub fn utf16_text(bytes: &[u8]) -> String {
    let big = bytes.starts_with(&[0xfe, 0xff]);
    let units = bytes
        .chunks_exact(2)
        .map(|b| {
            if big {
                u16::from_be_bytes([b[0], b[1]])
            } else {
                u16::from_le_bytes([b[0], b[1]])
            }
        })
        .collect::<Vec<_>>();
    String::from_utf16_lossy(&units)
        .trim_start_matches('\u{feff}')
        .to_owned()
}
/// Seconds (`90`, `12.5`) or `分:秒` / `时:分:秒`. Only the last part may have a fraction, and
/// every part after the first must be below 60, so `1:75` and `1.5:30` are rejected.
pub fn parse_time(s: &str) -> Result<f64> {
    const SHAPE: &str = "时间应为秒数或 时:分:秒";
    let parts = s.trim().split(':').collect::<Vec<_>>();
    if parts.len() > 3 || parts.iter().any(|v| v.is_empty()) {
        bail!(SHAPE);
    }
    let last = parts.len() - 1;
    let mut out = 0.;
    for (i, part) in parts.iter().enumerate() {
        if part.starts_with('-') {
            bail!("时间必须为非负数");
        }
        let digits_only = part.chars().all(|c| c.is_ascii_digit());
        let decimal = part.chars().all(|c| c.is_ascii_digit() || c == '.')
            && part.matches('.').count() <= 1
            && part.chars().any(|c| c.is_ascii_digit());
        if !(digits_only || (i == last && decimal)) {
            bail!(if i == last {
                SHAPE
            } else {
                "只有最后一段（秒）可以带小数"
            });
        }
        let v = part.parse::<f64>().map_err(|_| anyhow::anyhow!(SHAPE))?;
        if i > 0 && v >= 60. {
            bail!("分和秒必须小于 60");
        }
        out = out * 60. + v;
    }
    if !out.is_finite() {
        bail!(SHAPE);
    }
    Ok(out)
}
pub fn parse_fps(s: &str) -> Result<f64> {
    let parts = s.trim().split('/').collect::<Vec<_>>();
    let n = parts[0]
        .parse::<f64>()
        .map_err(|_| anyhow::anyhow!("帧率应为数字或 30000/1001"))?;
    let v = if parts.len() == 1 {
        n
    } else if parts.len() == 2 {
        n / parts[1]
            .parse::<f64>()
            .map_err(|_| anyhow::anyhow!("帧率分母无效"))?
    } else {
        bail!("帧率格式无效")
    };
    if !v.is_finite() || !(1.0..=240.).contains(&v) {
        bail!("帧率范围为 1–240 fps");
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn custom_size_and_rates() {
        let s = Settings {
            width: Some(854),
            height: Some(480),
            frame_rate: Some(29.97),
            video_bitrate: 2371,
            bitrate: 157,
            ..Default::default()
        };
        assert!(s.validate().is_ok());
    }
    #[test]
    fn target_bitrate_does_not_depend_on_crf() {
        for mode in ["abr", "cbr"] {
            let s = Settings {
                video_rate_mode: mode.into(),
                video_bitrate: 2371,
                crf: u8::MAX,
                ..Default::default()
            };
            assert!(s.validate().is_ok(), "{mode}");
        }
    }
    #[test]
    fn odd_420_dimensions_rejected() {
        let s = Settings {
            width: Some(853),
            ..Default::default()
        };
        assert!(s.validate().is_err());
    }
    #[test]
    fn copy_filters_conflict() {
        let s = Settings {
            video_codec: "copy".into(),
            width: Some(640),
            ..Default::default()
        };
        assert!(s.validate().is_err());
        let s = Settings {
            audio_codec: "copy".into(),
            volume: 0.5,
            ..Default::default()
        };
        assert!(s.validate().is_err());
    }
    #[test]
    fn container_encoder_conflict() {
        let s = Settings {
            format: "webm".into(),
            video_codec: "libx264".into(),
            ..Default::default()
        };
        assert!(s.validate().is_err());
    }
    #[test]
    fn hardware_preset_conflict() {
        let s = Settings {
            video_codec: "h264_nvenc".into(),
            preset: "medium".into(),
            ..Default::default()
        };
        assert!(s.validate().is_err());
    }
    #[test]
    fn two_pass_requires_rate_mode() {
        let mut s = Settings {
            two_pass: true,
            ..Default::default()
        };
        assert!(s.validate().is_err());
        s.video_rate_mode = "abr".into();
        assert!(s.validate().is_ok());
    }
    #[test]
    fn parse_fraction_fps() {
        assert!((parse_fps("30000/1001").unwrap() - 29.97002997).abs() < 1e-8);
        assert!(parse_fps("1/0").is_err());
    }
    #[test]
    fn subtitle_font_rejects_style_separators() {
        let burn = |font: &str| Settings {
            subtitle_mode: "burn".into(),
            subtitle_font: font.into(),
            ..Default::default()
        };
        assert!(burn("Microsoft YaHei").validate().is_ok());
        assert!(burn("思源黑体 CN").validate().is_ok());
        for bad in ["A=B", "Arial,Bold", "a:b", "x;y", "[x]", "it's"] {
            assert!(burn(bad).validate().is_err(), "{bad}");
        }
    }
    #[test]
    fn size_budget_becomes_a_bitrate() {
        let s = Settings {
            video_rate_mode: "size".into(),
            target_size: 10.,
            ..Default::default()
        };
        assert!(s.validate().is_ok());
        // 10 MB over 100 s = 800 kb/s, minus 3% and 192 kb/s of audio.
        let fit = |d, tracks| s.with_size_budget(d, tracks, f64::INFINITY);
        let fitted = fit(100., 1).unwrap();
        assert_eq!(fitted.video_bitrate, 584);
        assert!(fitted.two_pass && fitted.video_rate_mode == "abr");
        assert!(fitted.validate().is_ok());
        assert_eq!(fit(100., 0).unwrap().video_bitrate, 776);
        // A 300 kb/s source is not blown up to fill 10 MB.
        assert_eq!(
            s.with_size_budget(100., 1, 300.).unwrap().video_bitrate,
            300
        );
        let e = fit(3600., 1).unwrap_err().to_string();
        assert!(e.contains("至少约 107.7 MB"), "{e}");
        assert!(fit(0., 1).is_err());
        let copy = Settings {
            audio_codec: "copy".into(),
            ..s.clone()
        };
        assert!(copy.validate().is_err());
        // Hardware encoders have no real two-pass mode here.
        let nvenc = Settings {
            video_codec: "h264_nvenc".into(),
            ..s
        };
        assert!(!nvenc.with_size_budget(100., 1, 9e9).unwrap().two_pass);
        let quality = Settings::default();
        assert_eq!(
            quality
                .with_size_budget(0., 1, 9e9)
                .unwrap()
                .video_rate_mode,
            "crf"
        );
    }
    #[test]
    fn name_suffix_must_be_a_legal_file_name_part() {
        let with = |v: &str| Settings {
            name_suffix: v.into(),
            ..Default::default()
        };
        for good in ["", "converted", "小图 1080p", "v1.2"] {
            assert!(with(good).validate().is_ok(), "{good}");
        }
        for bad in ["a/b", "..\\x", "a:b", "x?", "end.", "end "] {
            assert!(with(bad).validate().is_err(), "{bad}");
        }
    }
    #[test]
    fn subtitle_encoding_is_detected() {
        assert_eq!(detect_subtitle_encoding("字幕".as_bytes()), "UTF-8");
        assert_eq!(detect_subtitle_encoding(b"\xff\xfe1\0"), "UTF-16");
        // "中文字幕" in GBK.
        let gbk = b"\xd6\xd0\xce\xc4\xd7\xd6\xc4\xbb";
        assert_eq!(detect_subtitle_encoding(gbk), "GB18030");
        assert_eq!(utf16_text(b"\xff\xfe\x2d\x4e\x0a\x00"), "中\n");
        assert_eq!(utf16_text(b"\xfe\xff\x4e\x2d"), "中");
        assert_eq!(utf16_text(b"\x2d\x4e"), "中");
    }
    #[test]
    fn parse_colon_times() {
        assert_eq!(parse_time("1:02:03.25").unwrap(), 3723.25);
        assert_eq!(parse_time("90").unwrap(), 90.);
        assert_eq!(parse_time(" 12.5 ").unwrap(), 12.5);
        assert_eq!(parse_time("90:00").unwrap(), 5400.);
        assert_eq!(parse_time("0:59.999").unwrap(), 59.999);
        for bad in [
            "-1", "1:75", "1:60", "1:02:60", "1.5:30", "1:2.5:00", "", "1::2", "1:2:3:4", "inf",
            "nan", "1e3", ".", "1..2", "+5", "0:-5",
        ] {
            assert!(parse_time(bad).is_err(), "{bad}");
        }
    }
    #[test]
    fn serde_old_v03_settings() {
        let s:Settings=serde_json::from_str(r#"{"format":"mp4","quality":1,"height":720,"bitrate":192,"start":0.0,"end":null,"volume":1.0,"output_dir":"out"}"#).unwrap();
        assert_eq!(s.video_codec, "auto");
        assert_eq!(s.height, Some(720));
        assert_eq!(s.speed, 1.);
        assert!(s.validate().is_ok());
    }
    #[test]
    fn finite_settings_only() {
        for value in [f64::NAN, f64::INFINITY, -f64::INFINITY] {
            let s = Settings {
                brightness: value,
                ..Default::default()
            };
            assert!(s.validate().is_err());
        }
    }
    #[test]
    fn audio_container_rules() {
        let mut s = Settings::default();
        s.set_format("opus");
        s.audio_sample_rate = 44100;
        assert!(s.validate().is_err());
        s.audio_sample_rate = 48000;
        assert!(s.validate().is_ok());
    }
}
