//! Independent FFmpeg argument construction. No shell is involved.
use crate::{core::MediaInfo, settings::Settings};
use anyhow::{Result, bail};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

pub fn number(v: f64) -> String {
    let mut s = format!("{v:.8}");
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    if s.is_empty() { "0".into() } else { s }
}
fn pair(a: &mut Vec<OsString>, k: &str, v: impl ToString) {
    a.push(k.into());
    a.push(v.to_string().into());
}
fn input(a: &mut Vec<OsString>, p: &Path) {
    a.push("-i".into());
    a.push(p.as_os_str().to_owned());
}
fn common() -> Vec<OsString> {
    [
        "-hide_banner",
        "-nostdin",
        "-n",
        "-loglevel",
        "error",
        "-progress",
        "pipe:1",
        "-nostats",
    ]
    .into_iter()
    .map(Into::into)
    .collect()
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Group {
    Join,
    Mux,
    Mix,
}
struct Source {
    args: Vec<OsString>,
    graph: Vec<String>,
    video: Option<String>,
    audio: Vec<String>,
    duration: f64,
    count: usize,
    trim: bool,
    primary: PathBuf,
    /// Facts about the file that provides the picture, when it has been probed.
    info: Option<MediaInfo>,
}
/// One frame, or the 0.04 s that FFmpeg reports for a JPEG.
fn is_still(info: Option<&MediaInfo>) -> bool {
    info.is_some_and(|i| i.duration <= 0.1)
}
/// 4:2:0 needs even dimensions. A custom size is validated instead of changed, but a source (or
/// crop) that happens to be odd must still be convertible, so its last row/column is dropped.
pub fn trims_odd_edge(s: &Settings, info: &MediaInfo) -> bool {
    if !s.video()
        || s.effective_video_codec() == "copy"
        || !s.pixel_format.starts_with("yuv420")
        || s.width.is_some()
        || s.height.is_some()
    {
        return false;
    }
    let (w, h) = if s.crop_width > 0 {
        (s.crop_width as u64, s.crop_height as u64)
    } else {
        (info.width, info.height)
    };
    w % 2 == 1 || h % 2 == 1
}
/// Sample rates and channel layouts an encoder accepts, where FFmpeg does not pick one itself.
/// Only values the user left on "source" are constrained.
fn encoder_audio_format(s: &Settings) -> Option<String> {
    let (rates, layouts) = match s.effective_audio_codec() {
        "libopus" => ("", "mono|stereo|3.0|quad|5.0|5.1|6.1|7.1"),
        "wmav2" => ("8000|11025|16000|22050|32000|44100|48000", "mono|stereo"),
        "libvorbis" => ("44100|48000", ""),
        _ => return None,
    };
    let mut parts = Vec::new();
    if s.audio_sample_rate == 0 && !rates.is_empty() {
        parts.push(format!("sample_rates={rates}"));
    }
    if s.audio_channels == 0 && !layouts.is_empty() {
        parts.push(format!("channel_layouts={layouts}"));
    }
    (!parts.is_empty()).then(|| format!("aformat={}", parts.join(":")))
}
/// UTF-8 needs no conversion, and UTF-16 files reach FFmpeg already converted (see
/// `workflow::decode_utf16_subtitle`).
fn needs_charenc(s: &Settings) -> bool {
    !["auto", "UTF-8", "UTF-16"].contains(&s.subtitle_encoding.as_str())
}
fn bitmap_subtitle(codec: &str) -> bool {
    ["hdmv_pgs_subtitle", "dvd_subtitle", "dvb_subtitle", "xsub"].contains(&codec)
}
pub fn build(
    input_path: &Path,
    output: &Path,
    s: &Settings,
    info: Option<&MediaInfo>,
    pass: Option<u8>,
    passlog: Option<&Path>,
) -> Result<Vec<OsString>> {
    let mut args = common();
    if s.start > 0. {
        pair(&mut args, "-ss", number(s.start));
    }
    if let Some(end) = s.end {
        pair(&mut args, "-t", number(end - s.start));
    }
    input(&mut args, input_path);
    let duration = info
        .map(|i| i.duration)
        .unwrap_or_else(|| s.end.unwrap_or(0.));
    let duration = if duration > 0. {
        s.end.unwrap_or(duration).min(duration) - s.start
    } else {
        s.end.map(|v| v - s.start).unwrap_or(0.)
    };
    let audio = info
        .map(|i| {
            if i.audio {
                if s.all_audio_streams {
                    i.audio_streams.max(1)
                } else {
                    1
                }
            } else {
                0
            }
        })
        .unwrap_or(1);
    let source = Source {
        args,
        graph: Vec::new(),
        video: if info.is_none_or(|i| i.video) {
            Some("0:v:0".into())
        } else {
            None
        },
        audio: if s.all_audio_streams {
            (0..audio).map(|i| format!("0:a:{i}")).collect()
        } else {
            (0..audio)
                .map(|_| format!("0:a:{}", s.audio_stream))
                .collect()
        },
        duration,
        count: 1,
        trim: false,
        primary: input_path.to_path_buf(),
        info: info.cloned(),
    };
    finish(source, output, s, pass, passlog)
}
pub fn build_group(
    paths: &[PathBuf],
    infos: &[MediaInfo],
    group: Group,
    output: &Path,
    s: &Settings,
    pass: Option<u8>,
    passlog: Option<&Path>,
) -> Result<Vec<OsString>> {
    if paths.len() < 2 || paths.len() != infos.len() {
        bail!("合并/混流至少需要两份媒体");
    }
    if infos.iter().any(|i| i.duration <= 0.) {
        bail!("合并/混流需要可确定时长的媒体文件");
    }
    if s.effective_video_codec() == "copy" && s.video() && group == Group::Join {
        bail!("标准化拼接需要重新编码；请选择视频编码器而非流复制");
    }
    if s.effective_audio_codec() == "copy" && (group == Group::Join || group == Group::Mix) {
        bail!("拼接/混音需重新编码音轨");
    }
    if s.all_audio_streams && group != Group::Mux {
        bail!("拼接与混音仅处理各文件的第一条音轨");
    }
    if s.subtitle_mode != "none" && s.subtitle_path.as_os_str().is_empty() {
        bail!("合并任务使用字幕时，请选择独立字幕文件");
    }
    let mut source = Source {
        args: common(),
        graph: Vec::new(),
        video: None,
        audio: Vec::new(),
        duration: 0.,
        count: paths.len(),
        trim: true,
        primary: paths[0].clone(),
        info: infos.first().cloned(),
    };
    for path in paths {
        input(&mut source.args, path);
    }
    let needs_audio = (s.audio() || s.video() && !s.disable_audio) && pass != Some(1);
    match group {
        Group::Mux => {
            if !s.video() || !infos[0].video {
                bail!("音视频混流：第一项必须有视频，输出需选择视频容器");
            }
            if s.start > 0.
                && (s.effective_video_codec() == "copy" || s.effective_audio_codec() == "copy")
            {
                bail!("混流并流复制时不支持选段，请先裁剪再混流，或重新编码");
            }
            source.video = Some("0:v:0".into());
            for (i, info) in infos.iter().enumerate().skip(1) {
                if !info.audio {
                    bail!("第 {} 个混流输入不含音轨", i + 1);
                }
                let count = if s.all_audio_streams {
                    info.audio_streams.max(1)
                } else {
                    1
                };
                for j in 0..count {
                    source.audio.push(format!("{i}:a:{j}"));
                }
            }
            source.duration = infos
                .iter()
                .map(|i| i.duration)
                .fold(f64::INFINITY, f64::min);
            pair(
                &mut source.args,
                "-t",
                number((s.end.unwrap_or(source.duration).min(source.duration) - s.start) / s.speed),
            );
        }
        Group::Mix => {
            if !s.audio() {
                bail!("音频混音请选择纯音频输出格式");
            }
            if infos.iter().any(|i| !i.audio) {
                bail!("混音的每个输入都必须含音轨");
            }
            for i in 0..paths.len() {
                source.graph.push(format!("[{i}:a:0]aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo,asetpts=PTS-STARTPTS[mix{i}]"));
            }
            source.graph.push(format!(
                "{}amix=inputs={}:duration=longest:normalize=1[mixed]",
                (0..paths.len())
                    .map(|i| format!("[mix{i}]"))
                    .collect::<String>(),
                paths.len()
            ));
            source.audio.push("mixed".into());
            source.duration = infos.iter().map(|i| i.duration).fold(0., f64::max);
        }
        Group::Join => {
            if !s.video() && !s.audio() {
                bail!("拼接请选择视频或音频输出格式");
            }
            let has_video = s.video();
            if has_video && infos.iter().any(|i| !i.video) {
                bail!("视频拼接的每个输入都必须有画面");
            }
            if !has_video && infos.iter().any(|i| !i.audio) {
                bail!("音频拼接的每个输入都必须含音轨");
            }
            let w = s.width.unwrap_or(infos[0].width as u32).max(2) / 2 * 2;
            let h = s.height.unwrap_or(infos[0].height as u32).max(2) / 2 * 2;
            let fps = s.frame_rate.unwrap_or(if infos[0].frame_rate > 0. {
                infos[0].frame_rate
            } else {
                30.
            });
            let mut pins = String::new();
            for (i, info) in infos.iter().enumerate() {
                if has_video {
                    source.graph.push(format!("[{i}:v:0]scale={w}:{h}:force_original_aspect_ratio=decrease:force_divisible_by=2,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,setsar=1,fps={},settb=AVTB,setpts=PTS-STARTPTS[jv{i}]",number(fps)));
                    pins.push_str(&format!("[jv{i}]"));
                }
                if needs_audio {
                    if info.audio {
                        source.graph.push(format!("[{i}:a:0]aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo,apad,atrim=duration={},asetpts=PTS-STARTPTS[ja{i}]",number(info.duration)));
                    } else {
                        source.graph.push(format!(
                            "anullsrc=r=48000:cl=stereo,atrim=duration={}[ja{i}]",
                            number(info.duration)
                        ));
                    }
                    pins.push_str(&format!("[ja{i}]"));
                }
            }
            source.graph.push(format!(
                "{pins}concat=n={}:v={}:a={}{}{}",
                paths.len(),
                u8::from(has_video),
                u8::from(needs_audio),
                if has_video { "[joinedv]" } else { "" },
                if needs_audio { "[joineda]" } else { "" }
            ));
            if has_video {
                source.video = Some("joinedv".into());
            }
            if needs_audio {
                source.audio.push("joineda".into());
            }
            source.duration = infos.iter().map(|i| i.duration).sum();
        }
    }
    finish(source, output, s, pass, passlog)
}
fn time_filters(s: &Settings, video: bool, trim: bool, duration: f64) -> Vec<String> {
    let mut f = Vec::new();
    let (trim_name, pts_name) = if video {
        ("trim", "setpts")
    } else {
        ("atrim", "asetpts")
    };
    if trim {
        let mut value = format!("{trim_name}=start={}", number(s.start));
        if let Some(end) = s.end {
            value.push_str(&format!(":end={}", number(end)));
        }
        f.push(value);
        f.push(format!("{pts_name}=PTS-STARTPTS"));
    } else if s.end.is_some() {
        f.push(format!("{trim_name}=duration={}", number(duration)));
        f.push(format!("{pts_name}=PTS-STARTPTS"));
    }
    f
}
fn video_filters(s: &Settings, trim: bool, duration: f64, primary: &Path) -> Vec<String> {
    let mut f = time_filters(s, true, trim, duration);
    if s.crop_width > 0 {
        f.push(format!(
            "crop={}:{}:{}:{}",
            s.crop_width, s.crop_height, s.crop_x, s.crop_y
        ));
    }
    if s.deinterlace {
        f.push("yadif".into());
    }
    match s.rotation {
        90 => f.push("transpose=clock".into()),
        180 => {
            f.push("hflip".into());
            f.push("vflip".into());
        }
        270 => f.push("transpose=cclock".into()),
        _ => {}
    }
    if s.flip_horizontal {
        f.push("hflip".into());
    }
    if s.flip_vertical {
        f.push("vflip".into());
    }
    if s.video_denoise {
        f.push("hqdn3d".into());
    }
    if s.sharpen {
        f.push("unsharp=5:5:0.8:5:5:0".into());
    }
    if s.brightness != 0. || s.contrast != 1. || s.saturation != 1. {
        f.push(format!(
            "eq=brightness={}:contrast={}:saturation={}",
            number(s.brightness),
            number(s.contrast),
            number(s.saturation)
        ));
    }
    match (s.width, s.height) {
        (Some(w), Some(h)) => {
            match s.scale_mode.as_str() {
                "stretch" => f.push(format!("scale={w}:{h}")),
                "fill" => {
                    f.push(format!(
                        "scale={w}:{h}:force_original_aspect_ratio=increase:force_divisible_by=2"
                    ));
                    f.push(format!("crop={w}:{h}"));
                }
                _ => {
                    f.push(format!(
                        "scale={w}:{h}:force_original_aspect_ratio=decrease:force_divisible_by=2"
                    ));
                    f.push(format!("pad={w}:{h}:(ow-iw)/2:(oh-ih)/2"));
                }
            }
            f.push("setsar=1".into());
        }
        (Some(w), None) => f.push(format!("scale={w}:-2")),
        (None, Some(h)) => f.push(format!("scale=-2:{h}")),
        _ => {}
    }
    if s.subtitle_mode == "burn" {
        let p = if s.subtitle_path.as_os_str().is_empty() {
            primary
        } else {
            &s.subtitle_path
        };
        let rgb = &s.subtitle_color;
        let style = format!(
            "FontName={},FontSize={},PrimaryColour=&H00{}{}{},Outline={}",
            s.subtitle_font,
            s.subtitle_size,
            &rgb[4..6],
            &rgb[2..4],
            &rgb[0..2],
            number(s.subtitle_outline)
        );
        if s.start > 0. {
            f.push(format!("setpts=PTS+{}/TB", number(s.start)));
        }
        let mut subtitle = format!(
            "subtitles=filename={}:force_style={}",
            filter_value(&p.to_string_lossy()),
            filter_value(&style)
        );
        if s.subtitle_path.as_os_str().is_empty() {
            subtitle.push_str(&format!(":si={}", s.subtitle_stream));
        } else {
            if needs_charenc(s) {
                subtitle.push_str(&format!(":charenc={}", s.subtitle_encoding));
            }
        }
        f.push(subtitle);
        f.push("setpts=PTS-STARTPTS".into());
    }
    if s.reverse {
        f.push("reverse".into());
        f.push("setpts=PTS-STARTPTS".into());
    }
    if s.speed != 1. {
        f.push(format!("setpts=PTS/{}", number(s.speed)));
    }
    if s.video_fade_in > 0. {
        f.push(format!("fade=t=in:st=0:d={}", number(s.video_fade_in)));
    }
    if s.video_fade_out > 0. {
        f.push(format!(
            "fade=t=out:st={}:d={}",
            number((duration / s.speed - s.video_fade_out).max(0.)),
            number(s.video_fade_out)
        ));
    }
    f
}
fn audio_filters(s: &Settings, trim: bool, duration: f64) -> Vec<String> {
    let mut f = time_filters(s, false, trim, duration);
    if s.reverse {
        f.push("areverse".into());
    }
    let mut speed = s.speed;
    while speed < 0.5 {
        f.push("atempo=0.5".into());
        speed /= 0.5;
    }
    while speed > 2. {
        f.push("atempo=2".into());
        speed /= 2.;
    }
    if (speed - 1.).abs() > 1e-9 {
        f.push(format!("atempo={}", number(speed)));
    }
    if s.volume != 1. {
        f.push(format!("volume={}", number(s.volume)));
    }
    if s.audio_denoise {
        f.push("afftdn".into());
    }
    if s.normalize_audio {
        f.push("loudnorm=I=-16:TP=-1.5:LRA=11".into());
    }
    if s.echo {
        f.push("aecho=0.8:0.7:60:0.3".into());
    }
    if s.audio_fade_in > 0. {
        f.push(format!("afade=t=in:st=0:d={}", number(s.audio_fade_in)));
    }
    if s.audio_fade_out > 0. {
        f.push(format!(
            "afade=t=out:st={}:d={}",
            number((duration / s.speed - s.audio_fade_out).max(0.)),
            number(s.audio_fade_out)
        ));
    }
    f
}
// FFmpeg has two escaping layers: the option parser, then the filtergraph parser.
// Escape both explicitly, rather than relying on shell quoting (there is no shell).
pub fn filter_value(value: &str) -> String {
    let mut option = String::new();
    for c in value.replace('\\', "/").chars() {
        if matches!(c, ':' | '\'' | '\\') {
            option.push('\\');
        }
        option.push(c);
    }
    let mut graph = String::new();
    for c in option.chars() {
        if matches!(c, '\\' | '\'' | '[' | ']' | ',' | ';') {
            graph.push('\\');
        }
        graph.push(c);
    }
    graph
}
fn video_codec(
    a: &mut Vec<OsString>,
    s: &Settings,
    pass: Option<u8>,
    passlog: Option<&Path>,
) -> Result<()> {
    let c = s.effective_video_codec();
    pair(a, "-c:v", c);
    if c == "copy" {
        return Ok(());
    }
    if s.video_rate_mode == "crf" {
        if c.ends_with("_nvenc") {
            pair(a, "-rc", "vbr");
            pair(a, "-cq:v", s.crf);
            pair(a, "-b:v", 0);
        } else if c.ends_with("_qsv") {
            pair(a, "-global_quality", s.crf);
        } else if c.ends_with("_amf") {
            pair(a, "-rc", "cqp");
            pair(a, "-qp_i", s.crf);
            pair(a, "-qp_p", s.crf);
        } else {
            pair(a, "-crf", s.crf);
            if c.starts_with("libvpx") || c == "libaom-av1" {
                pair(a, "-b:v", 0);
            }
        }
    } else {
        let rate = format!("{}k", s.video_bitrate);
        pair(a, "-b:v", &rate);
        if s.video_rate_mode == "cbr" {
            if c.ends_with("_nvenc") || c.ends_with("_amf") {
                pair(a, "-rc", "cbr");
            }
            pair(a, "-minrate", &rate);
            pair(a, "-maxrate", &rate);
            pair(
                a,
                "-bufsize",
                format!("{}k", s.buffer_size.unwrap_or(s.video_bitrate * 2)),
            );
            if c == "libx264" {
                pair(a, "-x264-params", "nal-hrd=cbr:force-cfr=1");
            }
        } else {
            if let Some(rate) = s.maxrate {
                pair(a, "-maxrate", format!("{rate}k"));
            }
            if let Some(size) = s.buffer_size {
                pair(a, "-bufsize", format!("{size}k"));
            }
        }
    }
    if (c == "libx265" || c.starts_with("hevc_")) && ["mp4", "mov"].contains(&s.format.as_str()) {
        // Apple players only open HEVC in MP4/MOV under this tag.
        pair(a, "-tag:v", "hvc1");
    }
    if s.preset != "auto" {
        pair(a, "-preset", &s.preset);
    } else if c == "libx264" || c == "libx265" {
        pair(a, "-preset", "medium");
    }
    if c.starts_with("libvpx") {
        pair(a, "-deadline", "good");
        pair(a, "-cpu-used", 2);
    }
    if c == "libaom-av1" {
        pair(a, "-cpu-used", 6);
    }
    if s.pixel_format != "auto" {
        pair(a, "-pix_fmt", &s.pixel_format);
    }
    if s.profile != "auto" {
        pair(a, "-profile:v", &s.profile);
    }
    if s.level != "auto" {
        pair(a, "-level:v", &s.level);
    }
    if let Some(g) = s.gop {
        pair(a, "-g", g);
    }
    if let Some(b) = s.b_frames {
        pair(a, "-bf", b);
    }
    if s.threads > 0 {
        pair(a, "-threads", s.threads);
    }
    if let Some(fps) = s.frame_rate {
        pair(a, "-r", number(fps));
        pair(a, "-fps_mode", "cfr");
    } else if s.speed != 1. {
        pair(a, "-fps_mode", "passthrough");
    } else if pass.is_some() {
        // Left to itself FFmpeg times frames differently for the first pass (null output) than for
        // the real container; one extra frame is enough to make x264 fail in the second pass.
        let variable = ["mp4", "mov", "mkv", "webm"].contains(&s.format.as_str());
        pair(a, "-fps_mode", if variable { "vfr" } else { "cfr" });
    }
    if let Some(pass) = pass {
        let stats = passlog
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "pass".into());
        if c == "libx265" {
            pair(a, "-x265-params", format!("pass={pass}:stats={stats}"));
        } else {
            pair(a, "-pass", pass);
            pair(a, "-passlogfile", stats);
        }
    }
    Ok(())
}
fn audio_codec(a: &mut Vec<OsString>, s: &Settings) {
    let c = s.effective_audio_codec();
    pair(a, "-c:a", c);
    if c == "copy" {
        return;
    }
    if !c.starts_with("pcm_") && !["flac", "alac"].contains(&c) {
        pair(a, "-b:a", format!("{}k", s.bitrate));
    }
    if s.audio_sample_rate > 0 {
        pair(a, "-ar", s.audio_sample_rate);
    } else if s.normalize_audio {
        // loudnorm upsamples to 192 kHz; pin a normal rate. This must be an output option:
        // placed before a later `-i` (external subtitle) it would be parsed as an input option.
        pair(a, "-ar", 48000);
    }
    if s.audio_channels > 0 {
        pair(a, "-ac", s.audio_channels);
    }
}
fn finish(
    mut source: Source,
    output: &Path,
    s: &Settings,
    pass: Option<u8>,
    passlog: Option<&Path>,
) -> Result<Vec<OsString>> {
    s.validate()?;
    let first = pass == Some(1);
    let duration = if source.trim {
        (s.end.unwrap_or(source.duration).min(source.duration) - s.start).max(0.)
    } else {
        source.duration
    };
    if source.duration > 0. && duration <= 0. {
        bail!("开始时间超出媒体时长");
    }
    if s.reverse && duration > 600. {
        bail!("倒放需要缓存整段媒体；请将选段缩短至 600 秒以内");
    }
    if (s.video_fade_out > 0. || s.audio_fade_out > 0.) && duration <= 0. {
        bail!("淡出需要可确定的片段时长");
    }
    let mut maps = Vec::<String>::new();
    let needs_video = !s.audio();
    let needs_audio = (s.audio() || s.video() && !s.disable_audio) && !first;
    if needs_video {
        let v = source
            .video
            .take()
            .ok_or_else(|| anyhow::anyhow!("源文件不含视频或图像"))?;
        if s.video() && s.effective_video_codec() == "copy" {
            maps.push(v);
        } else {
            let mut f = video_filters(s, source.trim, duration, &source.primary);
            if source.info.as_ref().is_some_and(|i| trims_odd_edge(s, i)) {
                f.push("crop=trunc(iw/2)*2:trunc(ih/2)*2:0:0".into());
            }
            if let Some(info) = source.info.as_ref().filter(|i| i.alpha)
                && (["jpg", "bmp"].contains(&s.format.as_str())
                    || s.video()
                        && s.pixel_format != "rgba"
                        && ["gif", "apng", "png", "webp"].contains(&info.video_codec.as_str()))
            {
                // These outputs cannot hold transparency; without a background the hidden colour
                // of transparent pixels (usually black) would show up.
                f.push(
                    "format=rgba,split[flatfg][flatbg];\
                     [flatbg]drawbox=color=white:replace=1:t=fill[flatwhite];\
                     [flatwhite][flatfg]overlay=format=auto"
                        .into(),
                );
            }
            if f.is_empty() {
                f.push("null".into());
            }
            source.graph.push(format!("[{v}]{}[basev]", f.join(",")));
            let mut current = "basev";
            if !s.watermark_path.as_os_str().is_empty() {
                input(&mut source.args, &s.watermark_path);
                let index = source.count;
                source.count += 1;
                let scale = if s.watermark_width > 0 {
                    format!(",scale={}:-1", s.watermark_width)
                } else {
                    String::new()
                };
                source.graph.push(format!(
                    "[{index}:v:0]format=rgba{scale},colorchannelmixer=aa={}[wm]",
                    number(s.watermark_opacity)
                ));
                let m = s.watermark_margin;
                let (x, y) = match s.watermark_position.as_str() {
                    "tl" => (m.to_string(), m.to_string()),
                    "tr" => (format!("W-w-{m}"), m.to_string()),
                    "bl" => (m.to_string(), format!("H-h-{m}")),
                    "center" => ("(W-w)/2".into(), "(H-h)/2".into()),
                    _ => (format!("W-w-{m}"), format!("H-h-{m}")),
                };
                source.graph.push(format!(
                    "[basev][wm]overlay={x}:{y}:eof_action=repeat[watermarked]"
                ));
                current = "watermarked";
            }
            if s.format == "gif" {
                let scale = if s.width.is_none() && s.height.is_none() {
                    "scale=min(640\\,iw):-1,"
                } else {
                    ""
                };
                // `fps` drops the only frame of a still picture, which has no duration.
                let fps = if is_still(source.info.as_ref()) {
                    String::new()
                } else {
                    let native = source
                        .info
                        .as_ref()
                        .map(|i| i.frame_rate)
                        .filter(|v| *v >= 1.);
                    format!(
                        "fps={},",
                        number(s.frame_rate.unwrap_or(native.unwrap_or(12.).min(12.)))
                    )
                };
                source.graph.push(format!("[{current}]{fps}{scale}split[palin][gifin];[palin]palettegen[palette];[gifin][palette]paletteuse[vout]"));
            } else {
                source.graph.push(format!("[{current}]null[vout]"));
            }
            maps.push("[vout]".into());
        }
    }
    if needs_audio {
        if source.audio.is_empty() && s.audio() {
            bail!("源文件不含音轨");
        }
        if s.audio() {
            source.audio.truncate(1);
        }
        for (i, reference) in source.audio.iter().enumerate() {
            if s.effective_audio_codec() == "copy" {
                maps.push(reference.clone());
            } else {
                let mut f = audio_filters(s, source.trim, duration);
                f.extend(encoder_audio_format(s));
                if f.is_empty() {
                    f.push("anull".into());
                }
                source
                    .graph
                    .push(format!("[{reference}]{}[aout{i}]", f.join(",")));
                maps.push(format!("[aout{i}]"));
            }
        }
    }
    let mut subtitle_codecs = Vec::<&str>::new();
    if !first && s.subtitle_mode == "copy" {
        let default_codec = match s.format.as_str() {
            "mp4" | "mov" => "mov_text",
            "webm" => "webvtt",
            _ => "copy",
        };
        if s.subtitle_path.as_os_str().is_empty() {
            let known = source.info.as_ref().map(|i| i.subtitles.as_slice());
            let streams = if s.all_subtitles {
                0..known.map_or(1, |k| k.len() as u32)
            } else {
                s.subtitle_stream..s.subtitle_stream + 1
            };
            for n in streams {
                let codec = known
                    .and_then(|k| k.get(n as usize))
                    .map_or("", String::as_str);
                if s.format != "mkv" && bitmap_subtitle(codec) {
                    bail!(
                        "内嵌字幕 {n} 是图形字幕（{codec}），不能封装进 {}；请输出 MKV",
                        s.format.to_uppercase()
                    );
                }
                maps.push(format!("0:s:{n}?"));
                // Matroska has no MP4 timed text.
                subtitle_codecs.push(if s.format == "mkv" && codec == "mov_text" {
                    "srt"
                } else {
                    default_codec
                });
            }
        } else {
            let mut codec = default_codec;
            if s.start > 0. {
                pair(&mut source.args, "-ss", number(s.start));
            }
            if needs_charenc(s) {
                pair(&mut source.args, "-sub_charenc", &s.subtitle_encoding);
                // Matroska must store the converted text, not the original bytes.
                if codec == "copy" {
                    codec = if s.subtitle_path.extension().is_some_and(|e| {
                        e.eq_ignore_ascii_case("ass") || e.eq_ignore_ascii_case("ssa")
                    }) {
                        "ass"
                    } else {
                        "srt"
                    };
                }
            }
            input(&mut source.args, &s.subtitle_path);
            maps.push(format!("{}:s:0", source.count));
            subtitle_codecs.push(codec);
        }
    }
    let cover = source
        .info
        .as_ref()
        .filter(|_| !source.trim && s.keep_metadata)
        .filter(|_| ["mp3", "m4a", "flac"].contains(&s.format.as_str()))
        .and_then(|i| i.cover);
    if let Some(n) = cover {
        maps.push(format!("0:v:{n}"));
    }
    if !source.graph.is_empty() {
        pair(&mut source.args, "-filter_complex_threads", 1);
        pair(&mut source.args, "-filter_complex", source.graph.join(";"));
    }
    for map in maps {
        pair(&mut source.args, "-map", map);
    }
    if s.video() {
        video_codec(&mut source.args, s, pass, passlog)?;
    } else if s.image() {
        if s.format == "gif" {
            pair(&mut source.args, "-loop", 0);
        } else {
            pair(&mut source.args, "-frames:v", 1);
            pair(
                &mut source.args,
                "-c:v",
                match s.format.as_str() {
                    "png" => "png",
                    "jpg" => "mjpeg",
                    "webp" => "libwebp",
                    "bmp" => "bmp",
                    "tiff" => "tiff",
                    _ => "libaom-av1",
                },
            );
            match s.format.as_str() {
                "jpg" => pair(&mut source.args, "-q:v", [8, 4, 2][s.quality as usize]),
                "webp" => pair(
                    &mut source.args,
                    "-quality",
                    [65, 80, 95][s.quality as usize],
                ),
                "avif" => {
                    pair(&mut source.args, "-cpu-used", 6);
                    pair(&mut source.args, "-still-picture", 1);
                    pair(&mut source.args, "-crf", [40, 30, 20][s.quality as usize]);
                }
                _ => {}
            }
            if s.format != "avif" {
                pair(&mut source.args, "-update", 1);
            }
        }
    }
    if cover.is_some() {
        pair(&mut source.args, "-c:v", "copy");
        pair(&mut source.args, "-disposition:v:0", "attached_pic");
    }
    if needs_audio && !source.audio.is_empty() {
        audio_codec(&mut source.args, s);
    } else {
        source.args.push("-an".into());
    }
    if !first {
        if s.subtitle_mode == "copy" {
            for (i, codec) in subtitle_codecs.iter().enumerate() {
                pair(&mut source.args, &format!("-c:s:{i}"), codec);
            }
        } else {
            source.args.push("-sn".into());
        }
        if !s.keep_metadata {
            pair(&mut source.args, "-map_metadata", -1);
            pair(&mut source.args, "-map_chapters", -1);
        }
        for (key, value) in [
            ("title", &s.metadata_title),
            ("artist", &s.metadata_author),
            ("comment", &s.metadata_comment),
        ] {
            if !value.is_empty() {
                pair(&mut source.args, "-metadata", format!("{key}={value}"));
            }
        }
        if ["mp4", "mov", "m4a"].contains(&s.format.as_str()) {
            pair(&mut source.args, "-movflags", "+faststart");
        }
        if s.format == "mpg" {
            pair(&mut source.args, "-f", "mpeg");
        }
        source.args.push(output.as_os_str().to_owned());
    } else {
        pair(&mut source.args, "-f", "null");
        source.args.push("-".into());
    }
    Ok(source.args)
}
/// Which shell `preview` quotes for: PowerShell on Windows (the default terminal there),
/// POSIX sh elsewhere. FFmpeg itself is always run without a shell.
pub const PREVIEW_SHELL: &str = if cfg!(windows) { "PowerShell" } else { "sh" };
/// The arguments as one line that can be pasted after `ffmpeg` in `PREVIEW_SHELL`.
pub fn preview(args: &[OsString]) -> String {
    let quote = if cfg!(windows) {
        quote_powershell
    } else {
        quote_posix
    };
    args.iter()
        .map(|a| quote(&a.to_string_lossy()))
        .collect::<Vec<_>>()
        .join(" ")
}
/// Single quotes are literal in sh; an embedded `'` becomes `'\''`.
fn quote_posix(s: &str) -> String {
    let plain = !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-./:=+,@%".contains(c));
    if plain {
        s.into()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}
/// Single quotes are literal in PowerShell; an embedded `'` (or a typographic one, which
/// PowerShell also treats as a quote) is doubled. Bare words are kept only when nothing in them
/// can be read as an operator, array, variable or parameter splitting.
fn quote_powershell(s: &str) -> String {
    let plain = !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-:/\\".contains(c) || c == '.')
        && !(s.starts_with('-') && s.contains('.'));
    if plain {
        s.into()
    } else {
        let mut out = String::from("'");
        for c in s.chars() {
            if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}') {
                out.push(c);
            }
            out.push(c);
        }
        out.push('\'');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_quotes_for_the_shell_it_will_be_pasted_into() {
        assert_eq!(quote_posix("-c:v"), "-c:v");
        assert_eq!(quote_posix("中文 & 文件.mp4"), "'中文 & 文件.mp4'");
        assert_eq!(quote_posix("it's $HOME"), "'it'\\''s $HOME'");
        assert_eq!(quote_posix(""), "''");
        assert_eq!(quote_powershell("-c:v"), "-c:v");
        assert_eq!(
            quote_powershell("C:\\Videos\\clip.mp4"),
            "C:\\Videos\\clip.mp4"
        );
        assert_eq!(
            quote_powershell("scale=854:480,setsar=1"),
            "'scale=854:480,setsar=1'"
        );
        assert_eq!(
            quote_powershell("D:\\My Videos\\$x.mp4"),
            "'D:\\My Videos\\$x.mp4'"
        );
        assert_eq!(quote_powershell("it's"), "'it''s'");
        assert_eq!(quote_powershell("a\u{2019}b"), "'a\u{2019}\u{2019}b'");
        assert_eq!(quote_powershell("-foo.bar"), "'-foo.bar'");
        assert_eq!(quote_powershell("@list"), "'@list'");
    }
    fn args(s: &Settings) -> String {
        preview(
            &build(
                Path::new("中文 & 文件.mp4"),
                Path::new("out.mp4"),
                s,
                None,
                None,
                None,
            )
            .unwrap(),
        )
    }
    #[test]
    fn resolution_policies() {
        for (mode, expected) in [
            ("fit", "pad=854:480"),
            ("fill", "crop=854:480"),
            ("stretch", "scale=854:480"),
        ] {
            let s = Settings {
                width: Some(854),
                height: Some(480),
                scale_mode: mode.into(),
                ..Default::default()
            };
            assert!(args(&s).contains(expected));
        }
    }
    #[test]
    fn real_codec_and_bitrate_options() {
        let s = Settings {
            video_codec: "libx265".into(),
            video_rate_mode: "abr".into(),
            video_bitrate: 2371,
            bitrate: 157,
            frame_rate: Some(25.),
            audio_sample_rate: 48000,
            audio_channels: 2,
            ..Default::default()
        };
        let a = args(&s);
        for v in ["libx265", "2371k", "157k", "48000", "25"] {
            assert!(a.contains(v), "{a}");
        }
    }
    #[test]
    fn bitrate_modes_never_emit_quality_options() {
        for codec in ["libx264", "libx265", "h264_nvenc", "hevc_nvenc"] {
            for mode in ["abr", "cbr"] {
                let s = Settings {
                    video_codec: codec.into(),
                    video_rate_mode: mode.into(),
                    video_bitrate: 2371,
                    crf: u8::MAX,
                    ..Default::default()
                };
                let a = build(
                    Path::new("in.mp4"),
                    Path::new("out.mp4"),
                    &s,
                    None,
                    None,
                    None,
                )
                .unwrap();
                assert!(
                    a.windows(2)
                        .any(|p| p == [OsString::from("-b:v"), OsString::from("2371k")])
                );
                for quality in ["-crf", "-cq:v", "-global_quality", "-qp_i", "-qp_p"] {
                    assert!(!a.iter().any(|v| v == quality), "{codec} {mode}: {quality}");
                }
            }
        }
    }
    #[test]
    fn two_pass_first_is_video_only() {
        let s = Settings {
            two_pass: true,
            video_rate_mode: "abr".into(),
            ..Default::default()
        };
        let a = build(
            Path::new("in.mp4"),
            Path::new("out.mp4"),
            &s,
            None,
            Some(1),
            Some(Path::new("pass")),
        )
        .unwrap();
        assert!(
            a.windows(2)
                .any(|v| v == [OsString::from("-pass"), OsString::from("1")])
        );
        assert_eq!(a.last().unwrap(), "-");
        assert!(!a.iter().any(|v| v == "-c:a"));
    }
    #[test]
    fn no_audio_track_has_no_audio_filter() {
        let info = MediaInfo {
            video: true,
            ..Default::default()
        };
        let a = preview(
            &build(
                Path::new("silent.mp4"),
                Path::new("out.mp4"),
                &Settings::default(),
                Some(&info),
                None,
                None,
            )
            .unwrap(),
        );
        assert!(!a.contains("[0:a"));
    }
    #[test]
    fn all_audio_survives_watermark_input() {
        let info = MediaInfo {
            video: true,
            audio: true,
            audio_streams: 2,
            ..Default::default()
        };
        let s = Settings {
            all_audio_streams: false,
            watermark_path: "logo.png".into(),
            ..Default::default()
        };
        let a = preview(
            &build(
                Path::new("in.mp4"),
                Path::new("out.mp4"),
                &s,
                Some(&info),
                None,
                None,
            )
            .unwrap(),
        );
        assert!(!a.contains("[0:a:1]"));
    }
    #[test]
    fn loudnorm_rate_is_an_output_option_with_external_subtitles() {
        let s = Settings {
            format: "mkv".into(),
            normalize_audio: true,
            subtitle_mode: "copy".into(),
            subtitle_path: "sub.srt".into(),
            ..Default::default()
        };
        let a = build(
            Path::new("in.mp4"),
            Path::new("out.mkv"),
            &s,
            None,
            None,
            None,
        )
        .unwrap();
        let last_input = a.iter().rposition(|v| v == "-i").unwrap();
        let rate = a
            .windows(2)
            .position(|p| p == [OsString::from("-ar"), OsString::from("48000")])
            .expect("loudnorm output must pin 48 kHz");
        assert!(
            rate > last_input,
            "-ar must not be applied to the subtitle input"
        );
        assert_eq!(a.iter().filter(|v| *v == "-ar").count(), 1);
    }
    fn joined(s: &Settings, info: &MediaInfo) -> String {
        build(Path::new("in"), Path::new("out"), s, Some(info), None, None)
            .unwrap()
            .iter()
            .map(|v| v.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" ")
    }
    fn picture(width: u64, height: u64) -> MediaInfo {
        MediaInfo {
            duration: 2.,
            video: true,
            audio: true,
            audio_streams: 1,
            width,
            height,
            frame_rate: 30.,
            ..Default::default()
        }
    }
    #[test]
    fn both_passes_time_frames_the_same_way() {
        for (format, mode) in [("mkv", "vfr"), ("mp4", "vfr"), ("avi", "cfr")] {
            let mut s = Settings::default();
            s.set_format(format);
            s.video_rate_mode = "abr".into();
            s.two_pass = true;
            for pass in [1, 2] {
                let args = build(
                    Path::new("in"),
                    Path::new("out"),
                    &s,
                    None,
                    Some(pass),
                    None,
                )
                .unwrap();
                let i = args.iter().position(|a| a == "-fps_mode").unwrap();
                assert_eq!(args[i + 1], mode, "{format} pass {pass}");
            }
        }
    }
    #[test]
    fn odd_sources_lose_one_edge_but_even_and_custom_sizes_are_untouched() {
        let s = Settings::default();
        let even_crop = "crop=trunc(iw/2)*2";
        assert!(joined(&s, &picture(853, 480)).contains(even_crop));
        assert!(joined(&s, &picture(852, 481)).contains(even_crop));
        assert!(!joined(&s, &picture(852, 480)).contains(even_crop));
        let sized = Settings {
            width: Some(640),
            ..Default::default()
        };
        assert!(!joined(&sized, &picture(853, 481)).contains(even_crop));
        let cropped = Settings {
            crop_width: 101,
            crop_height: 100,
            ..Default::default()
        };
        assert!(joined(&cropped, &picture(852, 480)).contains(even_crop));
    }
    #[test]
    fn audio_encoders_only_get_layouts_and_rates_they_accept() {
        for (format, expected) in [
            (
                "webm",
                "aformat=channel_layouts=mono|stereo|3.0|quad|5.0|5.1",
            ),
            ("wma", "channel_layouts=mono|stereo"),
            ("ogg", "aformat=sample_rates=44100|48000"),
        ] {
            let mut s = Settings::default();
            s.set_format(format);
            assert!(
                joined(&s, &picture(320, 180)).contains(expected),
                "{format}"
            );
            // An explicit choice is passed through and never replaced.
            s.audio_sample_rate = 16000;
            s.audio_channels = 1;
            assert!(
                !joined(&s, &picture(320, 180)).contains("aformat"),
                "{format}"
            );
        }
        assert!(!joined(&Settings::default(), &picture(320, 180)).contains("aformat"));
    }
    #[test]
    fn gif_is_never_enlarged_and_a_still_keeps_its_only_frame() {
        let mut s = Settings::default();
        s.set_format("gif");
        let video = joined(&s, &picture(320, 180));
        assert!(video.contains("fps=12,scale=min(640\\,iw):-1"), "{video}");
        let mut slow = picture(320, 180);
        slow.frame_rate = 8.;
        assert!(joined(&s, &slow).contains("fps=8,"));
        let mut still = picture(320, 180);
        still.duration = 0.;
        assert!(!joined(&s, &still).contains("fps="));
    }
    #[test]
    fn transparency_gets_a_white_background_only_where_it_cannot_be_kept() {
        let mut info = picture(100, 80);
        info.alpha = true;
        info.video_codec = "png".into();
        for (format, flattened) in [
            ("jpg", true),
            ("bmp", true),
            ("png", false),
            ("webp", false),
        ] {
            let mut s = Settings::default();
            s.set_format(format);
            assert_eq!(joined(&s, &info).contains("drawbox"), flattened, "{format}");
            info.alpha = false;
            assert!(!joined(&s, &info).contains("drawbox"), "{format}");
            info.alpha = true;
        }
    }
    #[test]
    fn audio_track_choice_and_cover_art() {
        let mut info = picture(320, 180);
        info.audio_streams = 3;
        let mut s = Settings {
            audio_stream: 2,
            ..Default::default()
        };
        assert!(joined(&s, &info).contains("[0:a:2]"));
        s.all_audio_streams = true;
        assert!(joined(&s, &info).contains("[0:a:0]"));
        info.cover = Some(0);
        let cover = "-map 0:v:0 -c:v copy -disposition:v:0 attached_pic";
        for (format, kept) in [("mp3", true), ("m4a", true), ("flac", true), ("wav", false)] {
            let mut s = Settings::default();
            s.set_format(format);
            assert_eq!(joined(&s, &info).contains(cover), kept, "{format}");
            s.keep_metadata = false;
            assert!(!joined(&s, &info).contains(cover), "{format}");
        }
    }
    #[test]
    fn embedded_subtitles_use_a_codec_the_container_supports() {
        let s = |format: &str| Settings {
            format: format.into(),
            subtitle_mode: "copy".into(),
            ..Default::default()
        };
        let mut info = picture(320, 180);
        info.subtitles = vec!["mov_text".into()];
        assert!(joined(&s("mkv"), &info).contains("-c:s:0 srt"));
        info.subtitles = vec!["ass".into()];
        assert!(joined(&s("mkv"), &info).contains("-c:s:0 copy"));
        assert!(joined(&s("mp4"), &info).contains("-c:s:0 mov_text"));
        let all = Settings {
            all_subtitles: true,
            ..s("mkv")
        };
        info.subtitles = vec!["ass".into(), "mov_text".into()];
        let args = joined(&all, &info);
        assert!(args.contains("-map 0:s:0? -map 0:s:1?"), "{args}");
        assert!(args.contains("-c:s:0 copy -c:s:1 srt"), "{args}");
        info.subtitles = vec!["hdmv_pgs_subtitle".into()];
        assert!(joined(&s("mkv"), &info).contains("-c:s:0 copy"));
        let e = build(
            Path::new("in"),
            Path::new("out"),
            &s("mp4"),
            Some(&info),
            None,
            None,
        );
        assert!(e.unwrap_err().to_string().contains("请输出 MKV"));
    }
    #[test]
    fn subtitle_path_is_filter_escaped() {
        let s = filter_value(r"C:\中文 & dir\a'b,[c];.srt");
        assert!(s.contains("C"));
        assert!(!s.contains("\\中文"));
        assert!(s.contains("\\,"));
    }
}
