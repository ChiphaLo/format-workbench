use anyhow::{Context, Result, bail};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex, OnceLock, atomic::AtomicBool, mpsc::Sender},
};

#[cfg(test)]
use crate::settings::FORMATS;
pub use crate::settings::Settings;
/// Input extensions by kind; the queue filter and icons use the same lists.
pub const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "mkv", "webm", "mov", "avi", "wmv", "flv", "f4v", "m4v", "ts", "mts", "m2ts", "mpg",
    "mpeg", "vob", "3gp", "3g2", "ogv", "asf", "rm", "rmvb", "mxf", "dv",
];
pub const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "m4a", "m4b", "m4r", "aac", "wav", "flac", "ogg", "oga", "opus", "wma", "aif", "aiff",
    "ac3", "eac3", "dts", "mka", "ape", "wv", "tta", "amr", "caf",
];
pub const IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "jfif", "webp", "gif", "bmp", "tif", "tiff", "avif", "ico",
];
fn supported(extension: &str) -> bool {
    let e = extension.to_lowercase();
    [VIDEO_EXTENSIONS, AUDIO_EXTENSIONS, IMAGE_EXTENSIONS]
        .iter()
        .any(|list| list.contains(&e.as_str()))
}

#[derive(Clone, Debug, Default)]
pub struct MediaInfo {
    pub duration: f64,
    pub size: u64,
    pub video: bool,
    pub audio: bool,
    pub width: u64,
    pub height: u64,
    pub video_codec: String,
    pub audio_codec: String,
    pub frame_rate: f64,
    pub audio_streams: usize,
    pub sample_rate: u32,
    pub channels: u8,
    /// The picture can carry transparency (GIF, PNG, WebP…).
    pub alpha: bool,
    /// Codec name of every embedded subtitle stream, in stream order.
    pub subtitles: Vec<String>,
    /// One short description per audio stream, e.g. `jpn · aac · 6 声道`.
    pub audio_tracks: Vec<String>,
    /// Position of the embedded cover picture among the video streams.
    pub cover: Option<usize>,
}
fn describe_track(s: &serde_json::Value) -> String {
    let mut parts = Vec::new();
    for key in ["language", "title"] {
        if let Some(v) = s["tags"][key]
            .as_str()
            .filter(|v| !v.is_empty() && *v != "und")
        {
            parts.push(v.chars().take(24).collect());
        }
    }
    parts.push(s["codec_name"].as_str().unwrap_or("?").to_string());
    if let Some(channels) = s["channels"].as_u64() {
        parts.push(format!("{channels} 声道"));
    }
    parts.join(" · ")
}
impl MediaInfo {
    /// Bitrate (kb/s) above which re-encoding this file only wastes space: that of the source,
    /// doubled when it uses a clearly more efficient codec than the output.
    pub fn sensible_bitrate(&self, s: &Settings) -> f64 {
        if self.duration <= 0. || self.size == 0 {
            return f64::INFINITY;
        }
        let efficient = |c: &str| ["hevc", "265", "av1", "vp9"].iter().any(|v| c.contains(v));
        let doubled = efficient(&self.video_codec) && !efficient(s.effective_video_codec());
        self.size as f64 * 8e-3 / self.duration * if doubled { 2. } else { 1. }
    }
}
fn has_alpha(pix_fmt: &str) -> bool {
    [
        "rgba", "bgra", "argb", "abgr", "yuva", "gbrap", "ya8", "ya16", "pal8",
    ]
    .iter()
    .any(|p| pix_fmt.starts_with(p))
}
/// Quarter-turn rotation stored next to the stream (phones record portrait clips this way).
/// FFmpeg applies it while decoding, so width and height must be read as the viewer sees them.
fn turned_sideways(stream: &serde_json::Value) -> bool {
    stream["side_data_list"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| d["rotation"].as_f64())
        .any(|r| (r.abs() % 180. - 90.).abs() < 1.)
}
#[derive(Clone, Debug)]
pub struct Tools {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}
impl Tools {
    pub fn discover() -> Option<Self> {
        let ffmpeg = find_tool("ffmpeg")?;
        let probe = ffmpeg.with_file_name(if cfg!(windows) {
            "ffprobe.exe"
        } else {
            "ffprobe"
        });
        let ffprobe = std::env::var_os("FFPROBE_PATH")
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .or_else(|| probe.is_file().then_some(probe))
            .or_else(|| find_tool("ffprobe"))?;
        Some(Self { ffmpeg, ffprobe })
    }
    /// FFmpeg and ffprobe in a folder the user picked, or in its `bin` (the layout of the
    /// official archives).
    pub fn in_folder(folder: &Path) -> Option<Self> {
        let suffix = std::env::consts::EXE_SUFFIX;
        [folder.to_path_buf(), folder.join("bin")]
            .into_iter()
            .map(|p| Self {
                ffmpeg: p.join(format!("ffmpeg{suffix}")),
                ffprobe: p.join(format!("ffprobe{suffix}")),
            })
            .find(|t| t.ffmpeg.is_file() && t.ffprobe.is_file())
    }
    pub fn probe(&self, path: &Path) -> Result<MediaInfo> {
        let output = hidden(&self.ffprobe)
            .args([
                "-v",
                "error",
                "-show_format",
                "-show_streams",
                "-of",
                "json",
            ])
            .arg(path)
            .output()?;
        if !output.status.success() {
            bail!("无法读取媒体：{}", String::from_utf8_lossy(&output.stderr));
        }
        let v: serde_json::Value = serde_json::from_slice(&output.stdout)?;
        let mut info = MediaInfo {
            size: fs::metadata(path).map(|m| m.len()).unwrap_or(0),
            duration: v["format"]["duration"]
                .as_str()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0.),
            ..Default::default()
        };
        let mut pictures = 0;
        for s in v["streams"].as_array().into_iter().flatten() {
            if s["codec_type"] == "video" {
                if s["disposition"]["attached_pic"].as_u64() == Some(1) && info.cover.is_none() {
                    info.cover = Some(pictures);
                }
                pictures += 1;
            }
            match s["codec_type"].as_str() {
                Some("video")
                    if !info.video && s["disposition"]["attached_pic"].as_u64() != Some(1) =>
                {
                    info.video = true;
                    info.width = s["width"].as_u64().unwrap_or(0);
                    info.height = s["height"].as_u64().unwrap_or(0);
                    if turned_sideways(s) {
                        std::mem::swap(&mut info.width, &mut info.height);
                    }
                    info.alpha = has_alpha(s["pix_fmt"].as_str().unwrap_or(""));
                    info.video_codec = s["codec_name"].as_str().unwrap_or("").into();
                    info.frame_rate = parse_ratio(
                        s["avg_frame_rate"]
                            .as_str()
                            .or_else(|| s["r_frame_rate"].as_str())
                            .unwrap_or("0/1"),
                    );
                }
                Some("audio") => {
                    info.audio = true;
                    info.audio_streams += 1;
                    info.audio_tracks.push(describe_track(s));
                    if info.audio_codec.is_empty() {
                        info.audio_codec = s["codec_name"].as_str().unwrap_or("").into();
                        info.sample_rate = s["sample_rate"]
                            .as_str()
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(0);
                        info.channels = s["channels"].as_u64().unwrap_or(0) as u8;
                    }
                }
                Some("subtitle") => info
                    .subtitles
                    .push(s["codec_name"].as_str().unwrap_or("").into()),
                _ => {}
            }
        }
        Ok(info)
    }
    pub fn ensure_encoder(&self, encoder: &str) -> Result<()> {
        if encoder == "copy" {
            return Ok(());
        }
        if !self.encoders()?.contains(encoder) {
            bail!("当前 FFmpeg 未编译支持编码器 {encoder}；不会自动切换到其他编码器");
        }
        Ok(())
    }
    pub fn encoders(&self) -> Result<HashSet<String>> {
        static CACHE: OnceLock<Mutex<HashMap<PathBuf, HashSet<String>>>> = OnceLock::new();
        let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        if let Some(encoders) = cache.lock().unwrap().get(&self.ffmpeg).cloned() {
            return Ok(encoders);
        }
        let output = hidden(&self.ffmpeg)
            .args(["-hide_banner", "-encoders"])
            .output()
            .context("无法查询 FFmpeg 编码器能力")?;
        if !output.status.success() {
            bail!(
                "无法查询 FFmpeg 编码器能力：{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        let text = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let known = crate::settings::VIDEO_ENCODERS
            .iter()
            .chain(crate::settings::AUDIO_ENCODERS.iter())
            .copied()
            .collect::<HashSet<_>>();
        let encoders = text
            .lines()
            .filter_map(|line| {
                line.split_whitespace()
                    .find(|word| known.contains(word))
                    .map(str::to_owned)
            })
            .collect::<HashSet<_>>();
        let mut entries = cache.lock().unwrap();
        entries.insert(self.ffmpeg.clone(), encoders.clone());
        Ok(encoders)
    }
}
fn find_tool(name: &str) -> Option<PathBuf> {
    let exe = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.into()
    };
    let mut dirs = Vec::new();
    if let Ok(p) = std::env::current_exe() {
        if let Some(p) = p.parent() {
            dirs.push(p.into());
            dirs.push(p.join("tools"));
        }
    }
    if let Some(p) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&p));
    }
    if cfg!(windows) {
        if let Some(home) = std::env::var_os("USERPROFILE") {
            let h = PathBuf::from(home);
            dirs.push(h.join("scoop/apps/ffmpeg/current/bin"));
            dirs.push(h.join("AppData/Local/UniGetUI/Chocolatey/lib/ffmpeg/tools/ffmpeg/bin"));
        }
        dirs.push(PathBuf::from("C:/ProgramData/chocolatey/bin"));
    }
    std::env::var_os(format!("{}_PATH", name.to_uppercase()))
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .or_else(|| dirs.into_iter().map(|p| p.join(&exe)).find(|p| p.is_file()))
        .map(behind_shim)
}
/// Chocolatey and Scoop put small launchers on PATH. Stopping a launcher leaves the real FFmpeg
/// running, so use the program it points to when it is where these tools install it.
fn behind_shim(found: PathBuf) -> PathBuf {
    let real = || {
        let (folder, exe) = (found.parent()?, found.file_name()?);
        let base = folder.parent()?;
        let bin = match folder.file_name()?.to_str()?.to_lowercase().as_str() {
            "bin" if base.join("lib/ffmpeg").is_dir() => base.join("lib/ffmpeg/tools/ffmpeg/bin"),
            "shims" => base.join("apps/ffmpeg/current/bin"),
            _ => return None,
        };
        Some(bin.join(exe)).filter(|p| p.is_file())
    };
    real().unwrap_or(found)
}
pub fn hidden(exe: &Path) -> Command {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut command = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    command
}

/// Expands the paths the user chose into supported media files. A path the user picked or dropped
/// is followed even if it is a symlink/junction; inside folders, linked directories are skipped so
/// a walk can never loop, while linked files are still taken.
pub fn collect_files(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut pending = paths.into_iter().map(|p| (p, true)).collect::<Vec<_>>();
    while let Some((p, explicit)) = pending.pop() {
        let Ok(meta) = fs::symlink_metadata(&p) else {
            continue;
        };
        if meta.file_type().is_symlink() && !explicit && p.is_dir() {
            continue;
        }
        if p.is_dir() {
            if let Ok(entries) = fs::read_dir(p) {
                pending.extend(entries.flatten().map(|e| (e.path(), false)));
            }
        } else if p.is_file()
            && p.extension()
                .and_then(|s| s.to_str())
                .is_some_and(supported)
        {
            if let Ok(p) = fs::canonicalize(p) {
                if seen.insert(p.clone()) {
                    out.push(p);
                }
            }
        }
    }
    out.sort();
    out
}

#[cfg(test)]
use std::ffi::OsString;
#[cfg(test)]
pub fn arguments(input: &Path, output: &Path, s: &Settings) -> Result<Vec<OsString>> {
    crate::encoder::build(input, output, s, None, None, None)
}

#[derive(Debug)]
pub enum Event {
    Started(usize, MediaInfo),
    Progress(usize, f32),
    Done(usize, PathBuf),
    DoneMany(usize, Vec<PathBuf>),
    Phase(String),
    Failed(usize, String),
    Cancelled(usize),
    Finished,
}

pub fn run_batch(
    tools: Tools,
    jobs: Vec<(usize, PathBuf)>,
    settings: Settings,
    cancel: Arc<AtomicBool>,
    tx: Sender<Event>,
) {
    let jobs = jobs
        .into_iter()
        .map(|(id, p)| (id, p, settings.clone()))
        .collect();
    crate::workflow::run(
        tools,
        jobs,
        crate::workflow::Operation::Convert,
        1,
        cancel,
        tx,
    );
}
fn parse_ratio(s: &str) -> f64 {
    let mut p = s.split('/');
    let n = p.next().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.);
    let d = p.next().and_then(|v| v.parse::<f64>().ok()).unwrap_or(1.);
    if d > 0. { n / d } else { 0. }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    #[test]
    fn chosen_symlinks_are_followed_but_folder_links_are_not_walked() {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!("fw-links-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let media = root.join("media");
        let picked = root.join("picked");
        fs::create_dir_all(&media).unwrap();
        fs::create_dir_all(&picked).unwrap();
        fs::write(media.join("a.mp4"), b"x").unwrap();
        fs::write(media.join("b.mp3"), b"x").unwrap();
        fs::write(media.join("notes.txt"), b"x").unwrap();
        symlink(media.join("a.mp4"), root.join("link.mp4")).unwrap();
        symlink(&media, root.join("media-link")).unwrap();
        // Inside a folder: a linked file is taken, a linked folder (here a loop) is not walked.
        symlink(media.join("b.mp3"), picked.join("b-link.mp3")).unwrap();
        symlink(&root, picked.join("loop")).unwrap();
        let canon = |p: PathBuf| fs::canonicalize(p).unwrap();
        assert_eq!(
            collect_files(vec![root.join("link.mp4")]),
            vec![canon(media.join("a.mp4"))]
        );
        assert_eq!(
            collect_files(vec![root.join("media-link")]),
            vec![canon(media.join("a.mp4")), canon(media.join("b.mp3"))]
        );
        assert_eq!(
            collect_files(vec![picked.clone()]),
            vec![canon(media.join("b.mp3"))]
        );
        let _ = fs::remove_dir_all(root);
    }
    #[test]
    fn ffmpeg_is_found_in_a_chosen_folder_and_behind_launchers() {
        let root = std::env::temp_dir().join(format!("fw-tools-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let suffix = std::env::consts::EXE_SUFFIX;
        let (ffmpeg, ffprobe) = (format!("ffmpeg{suffix}"), format!("ffprobe{suffix}"));
        let put = |folder: PathBuf, name: &str| {
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join(name), b"x").unwrap();
            folder.join(name)
        };
        put(root.join("release/bin"), &ffmpeg);
        assert!(
            Tools::in_folder(&root.join("release")).is_none(),
            "ffprobe missing"
        );
        put(root.join("release/bin"), &ffprobe);
        for folder in ["release", "release/bin"] {
            let tools = Tools::in_folder(&root.join(folder)).unwrap();
            assert_eq!(tools.ffprobe, root.join("release/bin").join(&ffprobe));
        }
        for (launcher, real) in [
            ("choco/bin", "choco/lib/ffmpeg/tools/ffmpeg/bin"),
            ("scoop/shims", "scoop/apps/ffmpeg/current/bin"),
        ] {
            let real = put(root.join(real), &ffmpeg);
            assert_eq!(behind_shim(put(root.join(launcher), &ffmpeg)), real);
        }
        let plain = root.join("release/bin").join(&ffmpeg);
        assert_eq!(behind_shim(plain.clone()), plain);
        let _ = fs::remove_dir_all(root);
    }
    #[test]
    fn invalid_trim_is_rejected() {
        let mut s = Settings::default();
        s.start = 10.;
        s.end = Some(5.);
        assert!(s.validate().is_err());
        s.end = Some(f64::NAN);
        assert!(s.validate().is_err());
    }
    #[test]
    fn all_formats_have_real_arguments() {
        for f in FORMATS {
            let mut s = Settings::default();
            s.set_format(f);
            let a = arguments(Path::new("中文 & file.mov"), Path::new("out.file"), &s).unwrap();
            assert!(a.contains(&OsString::from("-n")));
            assert!(a.contains(&OsString::from("中文 & file.mov")));
            assert_eq!(a.last().unwrap(), "out.file", "{f}");
        }
    }
    #[test]
    fn trim_uses_duration() {
        let s = Settings {
            start: 2.,
            end: Some(5.),
            ..Default::default()
        };
        let a = arguments(Path::new("in"), Path::new("out"), &s).unwrap();
        let i = a.iter().position(|v| v == "-t").unwrap();
        assert_eq!(a[i + 1], "3");
    }
    #[test]
    fn rejects_bad_volume() {
        let s = Settings {
            volume: f64::NAN,
            ..Default::default()
        };
        assert!(s.validate().is_err());
    }
    #[test]
    fn speed_is_applied_to_video_audio_and_gif() {
        for f in ["mp4", "mp3", "gif"] {
            let s = Settings {
                format: f.into(),
                speed: 2.0,
                ..Default::default()
            };
            let a = arguments(Path::new("in.mp4"), Path::new("out.file"), &s).unwrap();
            let joined = a
                .iter()
                .map(|v| v.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" ");
            match f {
                "mp4" => assert!(joined.contains("setpts=PTS/2") && joined.contains("atempo=2")),
                "mp3" => assert!(joined.contains("atempo=2")),
                _ => assert!(joined.contains("setpts=PTS/2")),
            }
        }
    }
    #[test]
    fn speed_chains_stay_in_atempo_range() {
        let s = Settings {
            format: "mp3".into(),
            speed: 0.25,
            ..Default::default()
        };
        let a = arguments(Path::new("in"), Path::new("out"), &s).unwrap();
        let joined = a
            .iter()
            .map(|v| v.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(joined.contains("atempo=0.5,atempo=0.5"), "{joined}");
    }
    #[test]
    fn old_settings_default_to_normal_speed() {
        let mut value = serde_json::to_value(Settings::default()).unwrap();
        let object = value.as_object_mut().unwrap();
        object.remove("speed");
        object.remove("rotation");
        object.remove("flip_horizontal");
        object.remove("flip_vertical");
        let loaded: Settings = serde_json::from_value(value).unwrap();
        assert_eq!(loaded.speed, 1.0);
        assert_eq!(loaded.rotation, 0);
        assert!(!loaded.flip_horizontal && !loaded.flip_vertical);
    }
    #[test]
    fn rotation_and_flip_apply_to_video_image_and_gif() {
        for format in ["mp4", "png", "gif"] {
            let settings = Settings {
                format: format.into(),
                rotation: 90,
                flip_horizontal: true,
                flip_vertical: true,
                ..Default::default()
            };
            let args = arguments(Path::new("in.mp4"), Path::new("out"), &settings).unwrap();
            let joined = args
                .iter()
                .map(|v| v.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" ");
            assert!(
                joined.contains("transpose=clock")
                    && joined.contains("hflip")
                    && joined.contains("vflip"),
                "{format}: {joined}"
            );
        }
    }
    #[test]
    fn invalid_rotation_is_rejected() {
        let settings = Settings {
            rotation: 45,
            ..Default::default()
        };
        assert!(settings.validate().is_err());
    }
    #[test]
    fn speed_trim_is_an_input_range() {
        for speed in [0.5, 2.0] {
            let settings = Settings {
                start: 0.25,
                end: Some(1.5),
                speed,
                ..Default::default()
            };
            let args = arguments(Path::new("in"), Path::new("out"), &settings).unwrap();
            let trim = args.iter().position(|v| v == "-t").unwrap();
            let input = args.iter().position(|v| v == "-i").unwrap();
            assert!(
                trim < input,
                "trim must limit source seconds before speed filters"
            );
            assert_eq!(args[trim + 1], "1.25");
        }
    }
}
