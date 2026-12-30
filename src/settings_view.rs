use crate::settings::Settings;

/// Initial display values for editable GPUI settings; parsing and semantic validation happen at conversion time.
pub fn setting_fields(s: &Settings) -> Vec<(&'static str, String, &'static str)> {
    vec![
        ("start", s.start.to_string(), "秒或 时:分:秒"),
        (
            "end",
            s.end.map(|v| v.to_string()).unwrap_or_default(),
            "留空到结尾",
        ),
        ("volume", (s.volume * 100.).to_string(), "音量 %"),
        (
            "width",
            s.width.map(|v| v.to_string()).unwrap_or_default(),
            "宽 px",
        ),
        (
            "height",
            s.height.map(|v| v.to_string()).unwrap_or_default(),
            "高 px",
        ),
        (
            "video_codec",
            s.video_codec.clone(),
            "auto / libx264 / h264_nvenc …",
        ),
        (
            "video_rate_mode",
            s.video_rate_mode.clone(),
            "crf / abr / cbr",
        ),
        ("video_bitrate", s.video_bitrate.to_string(), "kb/s"),
        ("target_size", s.target_size.to_string(), "MB"),
        ("crf", s.crf.to_string(), "CRF / CQ 0–51"),
        (
            "maxrate",
            s.maxrate.map(|v| v.to_string()).unwrap_or_default(),
            "kb/s 可选",
        ),
        (
            "buffer_size",
            s.buffer_size.map(|v| v.to_string()).unwrap_or_default(),
            "kb 可选",
        ),
        (
            "frame_rate",
            s.frame_rate.map(|v| v.to_string()).unwrap_or_default(),
            "例如 30 或 30000/1001",
        ),
        ("preset", s.preset.clone(), "编码预设"),
        ("pixel_format", s.pixel_format.clone(), "像素格式"),
        ("profile", s.profile.clone(), "auto / main / high …"),
        ("level", s.level.clone(), "auto / 4.1 …"),
        (
            "gop",
            s.gop.map(|v| v.to_string()).unwrap_or_default(),
            "留空自动",
        ),
        (
            "b_frames",
            s.b_frames.map(|v| v.to_string()).unwrap_or_default(),
            "0–16",
        ),
        ("threads", s.threads.to_string(), "0 自动"),
        ("bitrate", s.bitrate.to_string(), "音频 kb/s"),
        (
            "audio_codec",
            s.audio_codec.clone(),
            "auto / aac / libopus …",
        ),
        (
            "audio_sample_rate",
            s.audio_sample_rate.to_string(),
            "Hz；0 源值",
        ),
        (
            "audio_channels",
            s.audio_channels.to_string(),
            "1–8；0 自动",
        ),
        ("crop_width", s.crop_width.to_string(), "宽；0 关闭"),
        ("crop_height", s.crop_height.to_string(), "高；0 关闭"),
        ("crop_x", s.crop_x.to_string(), "X"),
        ("crop_y", s.crop_y.to_string(), "Y"),
        ("brightness", s.brightness.to_string(), "-1 至 1"),
        ("contrast", s.contrast.to_string(), "0 至 3"),
        ("saturation", s.saturation.to_string(), "0 至 3"),
        ("video_fade_in", s.video_fade_in.to_string(), "秒"),
        ("video_fade_out", s.video_fade_out.to_string(), "秒"),
        ("audio_fade_in", s.audio_fade_in.to_string(), "秒"),
        ("audio_fade_out", s.audio_fade_out.to_string(), "秒"),
        (
            "subtitle_path",
            s.subtitle_path.to_string_lossy().into_owned(),
            "SRT / ASS / SSA 文件",
        ),
        (
            "subtitle_stream",
            s.subtitle_stream.to_string(),
            "内嵌流序号",
        ),
        (
            "subtitle_encoding",
            s.subtitle_encoding.clone(),
            "auto / UTF-8 / GB18030 / BIG5",
        ),
        ("subtitle_font", s.subtitle_font.clone(), "字体名称"),
        ("subtitle_size", s.subtitle_size.to_string(), "字号 6–200"),
        ("subtitle_color", s.subtitle_color.clone(), "六位 RGB"),
        (
            "subtitle_outline",
            s.subtitle_outline.to_string(),
            "描边宽度",
        ),
        (
            "watermark_path",
            s.watermark_path.to_string_lossy().into_owned(),
            "透明 PNG / WebP",
        ),
        (
            "watermark_width",
            s.watermark_width.to_string(),
            "宽 px；0 原尺寸",
        ),
        ("watermark_opacity", s.watermark_opacity.to_string(), "0–1"),
        (
            "watermark_position",
            s.watermark_position.clone(),
            "tl / tr / bl / br / center",
        ),
        (
            "watermark_margin",
            s.watermark_margin.to_string(),
            "边距 px",
        ),
        ("metadata_title", s.metadata_title.clone(), "标题"),
        ("metadata_author", s.metadata_author.clone(), "作者"),
        ("metadata_comment", s.metadata_comment.clone(), "备注"),
        (
            "output",
            s.output_dir.to_string_lossy().into_owned(),
            "输出文件夹",
        ),
        ("name_suffix", s.name_suffix.clone(), "留空则用原文件名"),
        ("preset_name", String::new(), "预设名称"),
        ("split_value", "60".into(), "分割秒数或份数"),
    ]
}
