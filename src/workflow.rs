use crate::{
    core::{self, Event, MediaInfo, Tools},
    encoder::{self, Group},
    settings::{self, Settings},
};
use anyhow::{Context, Result, bail};
use std::{
    collections::VecDeque,
    ffi::OsString,
    fs,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::Sender,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Operation {
    Convert,
    Join,
    Mux,
    Mix,
    SplitTime(f64),
    SplitCount(u32),
}

static SHUTDOWN: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
fn stopped(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::Relaxed) || SHUTDOWN.load(Ordering::Relaxed)
}
/// Stops every running conversion and waits until FFmpeg is gone and its temporary files are
/// deleted. Without this, closing the program would leave both behind.
pub fn shutdown(limit: Duration) {
    SHUTDOWN.store(true, Ordering::Relaxed);
    let start = Instant::now();
    while ACTIVE.load(Ordering::Acquire) > 0 && start.elapsed() < limit {
        thread::sleep(Duration::from_millis(20));
    }
}
struct Active;
impl Active {
    fn new() -> Self {
        ACTIVE.fetch_add(1, Ordering::AcqRel);
        Self
    }
}
impl Drop for Active {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::AcqRel);
    }
}
/// Keeps Windows from going to sleep while files are being converted. The request belongs to the
/// thread that made it and is withdrawn on drop.
struct KeepAwake;
#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetThreadExecutionState(flags: u32) -> u32;
}
impl KeepAwake {
    fn new() -> Self {
        // ES_CONTINUOUS | ES_SYSTEM_REQUIRED
        #[cfg(windows)]
        unsafe {
            SetThreadExecutionState(0x8000_0000 | 1);
        }
        Self
    }
}
impl Drop for KeepAwake {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            SetThreadExecutionState(0x8000_0000);
        }
    }
}
pub fn run(
    tools: Tools,
    jobs: Vec<(usize, PathBuf, Settings)>,
    operation: Operation,
    parallel: usize,
    cancel: Arc<AtomicBool>,
    tx: Sender<Event>,
) {
    let _active = Active::new();
    let _awake = KeepAwake::new();
    if matches!(operation, Operation::Join | Operation::Mux | Operation::Mix) {
        let ids = jobs.iter().map(|j| j.0).collect::<Vec<_>>();
        match group(&tools, &jobs, operation, &cancel, &tx) {
            Ok(Some(p)) => {
                for id in ids {
                    let _ = tx.send(Event::Done(id, p.clone()));
                }
            }
            Ok(None) => {
                for id in ids {
                    let _ = tx.send(Event::Cancelled(id));
                }
            }
            Err(e) => {
                for id in ids {
                    let _ = tx.send(Event::Failed(id, format!("{e:#}")));
                }
            }
        }
    } else {
        let workers = parallel.clamp(1, jobs.len().max(1));
        let queue = Mutex::new(VecDeque::from(jobs));
        let work = |tx: Sender<Event>| {
            while !stopped(&cancel) {
                let Some((id, path, s)) = queue.lock().unwrap().pop_front() else {
                    break;
                };
                let result = match operation {
                    Operation::SplitTime(_) | Operation::SplitCount(_) => {
                        split(&tools, id, &path, &s, operation, &cancel, &tx)
                    }
                    _ => convert(&tools, id, &path, &s, &cancel, &tx, 0., 1., None)
                        .map(|p| p.map(|p| vec![p])),
                };
                match result {
                    Ok(Some(mut paths)) if paths.len() == 1 => {
                        let _ = tx.send(Event::Done(id, paths.remove(0)));
                    }
                    Ok(Some(paths)) => {
                        let _ = tx.send(Event::DoneMany(id, paths));
                    }
                    Ok(None) => {
                        let _ = tx.send(Event::Cancelled(id));
                    }
                    Err(e) => {
                        let _ = tx.send(Event::Failed(id, format!("{e:#}")));
                    }
                }
            }
        };
        thread::scope(|scope| {
            for _ in 0..workers {
                let tx = tx.clone();
                scope.spawn(|| work(tx));
            }
        });
    }
    let _ = tx.send(Event::Finished);
}
// Only delete the unique directory created by this job; completed user outputs live outside it.
struct Scratch(PathBuf);
impl Scratch {
    fn new(out: &Path, id: usize) -> Result<Self> {
        fs::create_dir_all(out).context("无法创建输出文件夹")?;
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let p = out.join(format!(".fw-{}-{stamp}-{id}", std::process::id()));
        fs::create_dir(&p)?;
        Ok(Self(p))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn normalized(p: &Path) -> Result<PathBuf> {
    let p = std::path::absolute(p)?;
    Ok(p.to_str().map(plain_path).unwrap_or(p))
}
/// Undoes the `\\?\` form that `canonicalize` returns on Windows, including network shares.
pub fn plain_path(s: &str) -> PathBuf {
    if let Some(share) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{share}"))
    } else {
        PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(s))
    }
}
fn prepared(s: &Settings, input: &Path) -> Result<Settings> {
    let mut s = s.clone();
    s.validate()?;
    if s.output_beside
        && let Some(folder) = input.parent()
    {
        s.output_dir = folder.to_path_buf();
    }
    s.output_dir = normalized(&s.output_dir)?;
    // Inactive attachments must not block an unrelated audio conversion or a disabled subtitle mode.
    let visual = s.video() || s.image();
    let subtitle_active = visual && s.subtitle_mode != "none";
    for (active, path) in [
        (subtitle_active, &mut s.subtitle_path),
        (visual, &mut s.watermark_path),
    ] {
        if active && !path.as_os_str().is_empty() {
            if !path.is_file() {
                bail!("附加字幕或水印文件不存在：{}", path.display());
            }
            *path = normalized(path)?;
        }
    }
    if subtitle_active && s.subtitle_encoding == "auto" && !s.subtitle_path.as_os_str().is_empty() {
        let bytes = fs::read(&s.subtitle_path).context("无法读取字幕文件")?;
        s.subtitle_encoding = settings::detect_subtitle_encoding(&bytes).into();
    }
    Ok(s)
}
/// FFmpeg's own UTF-16 reader garbles files with bare LF line ends, so such subtitles are handed
/// over as a UTF-8 copy in the scratch directory.
fn decode_utf16_subtitle(s: &mut Settings, scratch: &Scratch) -> Result<()> {
    if s.subtitle_mode == "none"
        || s.audio()
        || s.subtitle_encoding != "UTF-16"
        || s.subtitle_path.as_os_str().is_empty()
    {
        return Ok(());
    }
    let bytes = fs::read(&s.subtitle_path).context("无法读取字幕文件")?;
    let copy = scratch
        .0
        .join("subtitle")
        .with_extension(s.subtitle_path.extension().unwrap_or("srt".as_ref()));
    fs::write(&copy, settings::utf16_text(&bytes))?;
    s.subtitle_path = copy;
    s.subtitle_encoding = "UTF-8".into();
    Ok(())
}
fn or_none(codec: &str) -> &str {
    if codec.is_empty() { "无" } else { codec }
}
fn check(tools: &Tools, s: &Settings, info: &MediaInfo) -> Result<()> {
    s.validate()?;
    if s.audio() && !info.audio {
        bail!("源文件不包含音轨");
    }
    if !s.audio() && !info.video {
        bail!("源文件不包含视频或图像");
    }
    if (s.audio() || s.video() && !s.disable_audio)
        && info.audio
        && !s.all_audio_streams
        && s.audio_stream as usize >= info.audio_streams
    {
        bail!(
            "源文件只有 {} 条音轨，没有第 {} 条",
            info.audio_streams,
            s.audio_stream + 1
        );
    }
    if info.duration > 0. && s.start >= info.duration {
        bail!("开始时间超出媒体时长");
    }
    if !s.audio()
        && s.crop_width > 0
        && (s.crop_x as u64 + s.crop_width as u64 > info.width
            || s.crop_y as u64 + s.crop_height as u64 > info.height)
    {
        bail!("裁切矩形超出源画面 {}×{}", info.width, info.height);
    }
    if s.video() {
        tools.ensure_encoder(s.effective_video_codec())?;
    }
    if (s.audio() || s.video() && !s.disable_audio && info.audio)
        && s.effective_audio_codec() != "copy"
    {
        tools.ensure_encoder(s.effective_audio_codec())?;
    }
    Ok(())
}
fn process(
    tools: &Tools,
    ids: &[usize],
    args: Vec<OsString>,
    cwd: &Path,
    duration: f64,
    offset: f32,
    span: f32,
    cancel: &Arc<AtomicBool>,
    tx: &Sender<Event>,
) -> Result<bool> {
    if stopped(cancel) {
        return Ok(false);
    }
    let mut child = core::hidden(&tools.ffmpeg)
        .args(&args)
        .current_dir(cwd)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("无法启动 FFmpeg")?;
    let stdout = child.stdout.take().context("进度管道无效")?;
    let stderr = child.stderr.take().context("日志管道无效")?;
    let ptx = tx.clone();
    let ids = ids.to_vec();
    let progress = thread::spawn(move || {
        for line in BufReader::new(stdout)
            .lines()
            .map_while(std::result::Result::ok)
        {
            if let Some(v) = line
                .strip_prefix("out_time_us=")
                .and_then(|v| v.parse::<f64>().ok())
            {
                if duration > 0. {
                    let p = (v / 1e6 / duration).clamp(0., 0.995) as f32;
                    for id in &ids {
                        let _ = ptx.send(Event::Progress(*id, offset + p * span));
                    }
                }
            }
        }
    });
    let errors = thread::spawn(move || {
        let mut data = Vec::new();
        let mut r = stderr;
        let mut b = [0; 4096];
        while let Ok(n) = r.read(&mut b) {
            if n == 0 {
                break;
            }
            data.extend_from_slice(&b[..n]);
            if data.len() > 16384 {
                data.drain(..data.len() - 16384);
            }
        }
        String::from_utf8_lossy(&data).into_owned()
    });
    let mut cancelled = false;
    let status = loop {
        if stopped(cancel) {
            cancelled = true;
            let _ = child.kill();
            break child.wait()?;
        }
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => thread::sleep(Duration::from_millis(50)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = progress.join();
                let _ = errors.join();
                return Err(e.into());
            }
        }
    };
    let _ = progress.join();
    let error = errors.join().unwrap_or_default();
    if cancelled {
        return Ok(false);
    }
    if !status.success() {
        bail!(
            "FFmpeg 转换失败：{}\n参数：{}",
            if error.trim().is_empty() {
                status.to_string()
            } else {
                error.trim().into()
            },
            encoder::preview(&args)
        );
    }
    Ok(true)
}
fn expected_video(c: &str) -> &str {
    match c {
        "libx264" | "h264_nvenc" | "h264_qsv" | "h264_amf" => "h264",
        "libx265" | "hevc_nvenc" | "hevc_qsv" | "hevc_amf" => "hevc",
        "libvpx-vp9" => "vp9",
        "libvpx" => "vp8",
        "libaom-av1" | "libsvtav1" | "av1_nvenc" | "av1_qsv" | "av1_amf" => "av1",
        "libtheora" => "theora",
        "flv" => "flv1",
        _ => c,
    }
}
fn expected_audio(c: &str) -> &str {
    match c {
        "libmp3lame" => "mp3",
        "libopus" => "opus",
        "libvorbis" => "vorbis",
        _ => c,
    }
}
fn verify(tools: &Tools, path: &Path, s: &Settings, input: &MediaInfo) -> Result<()> {
    let out = tools.probe(path).context("输出媒体探测失败")?;
    if out.size == 0 {
        bail!("输出文件为空");
    }
    if !s.audio() {
        if !out.video {
            bail!("输出文件没有视频或图像");
        }
        if s.video()
            && s.effective_video_codec() != "copy"
            && out.video_codec != expected_video(s.effective_video_codec())
        {
            bail!(
                "输出编码 {} 与所选 {} 不符",
                out.video_codec,
                s.effective_video_codec()
            );
        }
        if s.width.is_some_and(|w| out.width != w as u64)
            || s.height.is_some_and(|h| out.height != h as u64)
        {
            bail!("输出尺寸 {}×{} 与自定义宽高不符", out.width, out.height);
        }
        if s.video() || s.format == "gif" {
            if let Some(fps) = s.frame_rate {
                if (out.frame_rate - fps).abs() > 0.02 {
                    bail!("输出帧率 {:.4} 与所选 {:.4} 不符", out.frame_rate, fps);
                }
            }
        }
    }
    if s.audio() || s.video() && !s.disable_audio && input.audio {
        if !out.audio {
            bail!("输出文件没有音轨");
        }
        if s.effective_audio_codec() != "copy"
            && out.audio_codec != expected_audio(s.effective_audio_codec())
        {
            bail!(
                "输出音频编码 {} 与所选 {} 不符",
                out.audio_codec,
                s.effective_audio_codec()
            );
        }
        if s.audio_sample_rate > 0 && out.sample_rate != s.audio_sample_rate {
            bail!(
                "输出采样率 {} 与设置 {} 不符",
                out.sample_rate,
                s.audio_sample_rate
            );
        }
        if s.audio_channels > 0 && out.channels != s.audio_channels {
            bail!(
                "输出声道数 {} 与设置 {} 不符",
                out.channels,
                s.audio_channels
            );
        }
    }
    if s.video() && s.disable_audio && out.audio {
        bail!("输出不应包含音轨");
    }
    Ok(())
}
fn publish(temp: &Path, input: &Path, s: &Settings, tag: &str) -> Result<PathBuf> {
    let stem = input.file_stem().unwrap_or_default().to_string_lossy();
    let stem = if tag.is_empty() {
        stem.into_owned()
    } else {
        format!("{stem}_{tag}")
    };
    for n in 0..10000 {
        let name = if n == 0 {
            format!("{stem}.{}", s.format)
        } else {
            format!("{stem}_{n}.{}", s.format)
        };
        let p = s.output_dir.join(name);
        // `create_new` reserves the name without overwriting anything; the verified temp file
        // (same folder, same volume) then replaces the empty placeholder in one rename, so a
        // half-written output is never visible under the final name and data is not copied twice.
        match fs::OpenOptions::new().write(true).create_new(true).open(&p) {
            Ok(mut f) => {
                if fs::rename(temp, &p).is_ok() {
                    return Ok(p);
                }
                let copy = fs::File::open(temp).and_then(|mut src| std::io::copy(&mut src, &mut f));
                drop(f);
                if let Err(e) = copy {
                    let _ = fs::remove_file(&p);
                    return Err(e.into());
                }
                return Ok(p);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    bail!("没有可用的输出文件名")
}
fn render(
    tools: &Tools,
    ids: &[usize],
    s: &Settings,
    scratch: &Scratch,
    duration: f64,
    offset: f32,
    span: f32,
    cancel: &Arc<AtomicBool>,
    tx: &Sender<Event>,
    build: impl Fn(&Path, Option<u8>) -> Result<Vec<OsString>>,
) -> Result<Option<PathBuf>> {
    let temp = scratch.0.join(format!("output.{}", s.format));
    if s.two_pass && s.video() {
        let _ = tx.send(Event::Phase("第一遍：分析画面".into()));
        if !process(
            tools,
            ids,
            build(&temp, Some(1))?,
            &scratch.0,
            duration,
            offset,
            span / 2.,
            cancel,
            tx,
        )? {
            return Ok(None);
        }
        let _ = tx.send(Event::Phase("第二遍：按目标码率编码".into()));
        if !process(
            tools,
            ids,
            build(&temp, Some(2))?,
            &scratch.0,
            duration,
            offset + span / 2.,
            span / 2.,
            cancel,
            tx,
        )? {
            return Ok(None);
        }
    } else if !process(
        tools,
        ids,
        build(&temp, None)?,
        &scratch.0,
        duration,
        offset,
        span,
        cancel,
        tx,
    )? {
        return Ok(None);
    }
    if stopped(cancel) {
        return Ok(None);
    }
    Ok(Some(temp))
}
/// Runs `render`; in the target-size mode the bitrate is computed first and, when the result is
/// still too large (short clips miss their average), lowered in proportion and tried again.
fn render_to_size(
    s: &Settings,
    duration: f64,
    audio_tracks: usize,
    sensible: f64,
    tx: &Sender<Event>,
    render: impl Fn(&Settings) -> Result<Option<PathBuf>>,
) -> Result<Option<PathBuf>> {
    let mut fitted = s.with_size_budget(duration, audio_tracks, sensible)?;
    if s.video_rate_mode != "size" || !s.video() {
        return render(&fitted);
    }
    let limit = s.target_size * 1e6;
    for attempt in 1..=4 {
        let Some(temp) = render(&fitted)? else {
            return Ok(None);
        };
        let size = fs::metadata(&temp)?.len() as f64;
        if size <= limit {
            return Ok(Some(temp));
        }
        if attempt == 4 || fitted.video_bitrate <= 16 {
            break;
        }
        let audio = fitted.bitrate as f64 * audio_tracks as f64;
        let next = (fitted.video_bitrate as f64 + audio) * limit / size * 0.96 - audio;
        fitted.video_bitrate = (next as u32).clamp(16, fitted.video_bitrate * 9 / 10 + 1);
        fs::remove_file(&temp)?;
        let _ = tx.send(Event::Phase("超出目标大小，降低码率重新压缩".into()));
    }
    bail!(
        "压缩后仍超过 {} MB；请降低分辨率或帧率、缩短选段，或调高目标大小",
        encoder::number(s.target_size)
    )
}
fn convert(
    tools: &Tools,
    id: usize,
    path: &Path,
    settings: &Settings,
    cancel: &Arc<AtomicBool>,
    tx: &Sender<Event>,
    offset: f32,
    span: f32,
    tag: Option<&str>,
) -> Result<Option<PathBuf>> {
    let input = normalized(path)?;
    let mut s = prepared(settings, &input)?;
    let info = tools.probe(&input)?;
    check(tools, &s, &info)?;
    let _ = tx.send(Event::Started(id, info.clone()));
    let scratch = Scratch::new(&s.output_dir, id)?;
    decode_utf16_subtitle(&mut s, &scratch)?;
    let duration = (s.end.unwrap_or(info.duration).min(if info.duration > 0. {
        info.duration
    } else {
        f64::MAX
    }) - s.start)
        .max(0.)
        / s.speed;
    let tracks = match (info.audio, s.all_audio_streams) {
        (false, _) => 0,
        (true, true) => info.audio_streams,
        _ => 1,
    };
    let temp = render_to_size(&s, duration, tracks, info.sensible_bitrate(&s), tx, |s| {
        render(
            tools,
            &[id],
            s,
            &scratch,
            duration,
            offset,
            span,
            cancel,
            tx,
            |out, pass| encoder::build(&input, out, s, Some(&info), pass, Some(Path::new("pass"))),
        )
    })
    .map_err(|e| {
        if s.video() && s.effective_video_codec() == "copy" || s.effective_audio_codec() == "copy" {
            e.context(format!(
                "{} 可能装不下源文件的编码（视频 {}，音频 {}）。可以改选 MKV，或改用「重新编码」",
                s.format.to_uppercase(),
                or_none(&info.video_codec),
                or_none(&info.audio_codec)
            ))
        } else {
            e
        }
    })?;
    let Some(temp) = temp else {
        return Ok(None);
    };
    verify(tools, &temp, &s, &info)?;
    let tag = tag.unwrap_or(&s.name_suffix);
    Ok(Some(publish(&temp, &input, &s, tag)?))
}
fn split(
    tools: &Tools,
    id: usize,
    path: &Path,
    s: &Settings,
    operation: Operation,
    cancel: &Arc<AtomicBool>,
    tx: &Sender<Event>,
) -> Result<Option<Vec<PathBuf>>> {
    if s.image() {
        bail!("分割需要视频或音频输出格式");
    }
    if s.video() && s.effective_video_codec() == "copy" || s.effective_audio_codec() == "copy" {
        bail!("精确分割需要重新编码；流复制受关键帧限制，不适用于此模式");
    }
    let info = tools.probe(path)?;
    if info.duration <= 0. {
        bail!("无法确定源时长，不能分割");
    }
    let start = s.start;
    let end = s.end.unwrap_or(info.duration).min(info.duration);
    let ranges = split_ranges(start, end, operation)?;
    let count = ranges.len();
    let mut paths = Vec::new();
    for (i, (part_start, part_end)) in ranges.into_iter().enumerate() {
        let mut part = s.clone();
        part.start = part_start;
        part.end = Some(part_end);
        let _ = tx.send(Event::Phase(format!("分割：第 {} / {count} 段", i + 1)));
        let result = convert(
            tools,
            id,
            path,
            &part,
            cancel,
            tx,
            i as f32 / count as f32,
            1. / count as f32,
            Some(&format!("part{:03}", i + 1)),
        );
        match result {
            Ok(Some(p)) => paths.push(p),
            Ok(None) => {
                if !paths.is_empty() {
                    let _ = tx.send(Event::DoneMany(id, paths));
                }
                return Ok(None);
            }
            Err(e) => {
                if !paths.is_empty() {
                    let _ = tx.send(Event::DoneMany(id, paths));
                }
                return Err(e);
            }
        }
    }
    Ok(Some(paths))
}
/// A tail shorter than this is floating-point leftover (e.g. 3 × 0.8 s of a 2.4 s clip), not a
/// real segment; it is merged into the previous part instead of becoming an almost empty file.
const SPLIT_TAIL_MIN: f64 = 0.05;
/// Start/end of every part for a split of `start..end`, covering the whole range with no gaps.
fn split_ranges(start: f64, end: f64, operation: Operation) -> Result<Vec<(f64, f64)>> {
    let length = end - start;
    if length.is_nan() || length <= 0. {
        bail!("分割区间无效");
    }
    let (count, step) = match operation {
        Operation::SplitCount(count) if (2..=1000).contains(&count) => {
            (count as usize, length / count as f64)
        }
        Operation::SplitTime(seconds) if seconds.is_finite() && seconds >= 0.1 => {
            let whole = (length / seconds).floor();
            let tail = length - whole * seconds;
            let count = if whole < 1. {
                1.
            } else if tail >= SPLIT_TAIL_MIN {
                whole + 1.
            } else {
                whole
            };
            if count > 1000. {
                bail!("单次最多分割 1000 份");
            }
            (count as usize, seconds)
        }
        _ => bail!("分割时长至少 0.1 秒，分割份数范围 2–1000"),
    };
    Ok((0..count)
        .map(|i| {
            let a = start + i as f64 * step;
            let b = if i + 1 == count {
                end
            } else {
                (a + step).min(end)
            };
            (a, b)
        })
        .collect())
}
fn group(
    tools: &Tools,
    jobs: &[(usize, PathBuf, Settings)],
    op: Operation,
    cancel: &Arc<AtomicBool>,
    tx: &Sender<Event>,
) -> Result<Option<PathBuf>> {
    if jobs.len() < 2 {
        bail!("拼接、混流和混音至少需要两个待处理文件");
    }
    let mut s = prepared(&jobs[0].2, &normalized(&jobs[0].1)?)?;
    let paths = jobs
        .iter()
        .map(|j| normalized(&j.1))
        .collect::<Result<Vec<_>>>()?;
    let infos = paths
        .iter()
        .map(|p| tools.probe(p))
        .collect::<Result<Vec<_>>>()?;
    let group = match op {
        Operation::Join => Group::Join,
        Operation::Mux => Group::Mux,
        _ => Group::Mix,
    };
    let base_duration = match group {
        Group::Join => infos.iter().map(|i| i.duration).sum(),
        Group::Mux => infos
            .iter()
            .map(|i| i.duration)
            .fold(f64::INFINITY, f64::min),
        Group::Mix => infos.iter().map(|i| i.duration).fold(0., f64::max),
    };
    let mut combined = infos[0].clone();
    combined.duration = base_duration;
    combined.audio = infos.iter().any(|i| i.audio);
    check(tools, &s, &combined)?;
    for (job, info) in jobs.iter().zip(&infos) {
        let _ = tx.send(Event::Started(job.0, info.clone()));
    }
    let ids = jobs.iter().map(|j| j.0).collect::<Vec<_>>();
    let scratch = Scratch::new(&s.output_dir, ids[0])?;
    decode_utf16_subtitle(&mut s, &scratch)?;
    let duration = (s.end.unwrap_or(base_duration).min(base_duration) - s.start) / s.speed;
    let tracks = match group {
        Group::Mux if s.all_audio_streams => infos[1..].iter().map(|i| i.audio_streams).sum(),
        Group::Mux => infos.len() - 1,
        _ => 1,
    };
    let temp = render_to_size(&s, duration, tracks, f64::INFINITY, tx, |s| {
        render(
            tools,
            &ids,
            s,
            &scratch,
            duration,
            0.,
            1.,
            cancel,
            tx,
            |out, pass| {
                encoder::build_group(&paths, &infos, group, out, s, pass, Some(Path::new("pass")))
            },
        )
    })?;
    let Some(temp) = temp else {
        return Ok(None);
    };
    verify(tools, &temp, &s, &combined)?;
    Ok(Some(publish(
        &temp,
        &paths[0],
        &s,
        match group {
            Group::Join => "joined",
            Group::Mux => "muxed",
            Group::Mix => "mixed",
        },
    )?))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn close(a: &[(f64, f64)], b: &[(f64, f64)]) -> bool {
        a.len() == b.len()
            && a.iter()
                .zip(b)
                .all(|(x, y)| (x.0 - y.0).abs() < 1e-9 && (x.1 - y.1).abs() < 1e-9)
    }
    #[test]
    fn windows_verbatim_paths_become_plain_ones() {
        for (from, to) in [
            (r"\\?\C:\视频\a.mp4", r"C:\视频\a.mp4"),
            (r"\\?\UNC\nas\media\a.mp4", r"\\nas\media\a.mp4"),
            (r"\\nas\media\a.mp4", r"\\nas\media\a.mp4"),
            ("/home/a.mp4", "/home/a.mp4"),
        ] {
            assert_eq!(plain_path(from), PathBuf::from(to));
        }
    }
    #[test]
    fn split_by_time_has_no_sliver_tail() {
        let r = |s, e, t| split_ranges(s, e, Operation::SplitTime(t)).unwrap();
        // 2.4 / 0.8 is 2.999… in floating point; still exactly three parts.
        assert!(close(
            &r(0., 2.4, 0.8),
            &[(0., 0.8), (0.8, 1.6), (1.6, 2.4)]
        ));
        // A 10 ms leftover joins the last part instead of becoming its own file.
        assert!(close(
            &r(0., 2.41, 0.8),
            &[(0., 0.8), (0.8, 1.6), (1.6, 2.41)]
        ));
        // A real remainder stays a part of its own.
        assert!(close(
            &r(0., 2.6, 0.8),
            &[(0., 0.8), (0.8, 1.6), (1.6, 2.4), (2.4, 2.6)]
        ));
        // Shorter than one step: one part covering the range.
        assert!(close(&r(1., 1.5, 0.8), &[(1., 1.5)]));
        assert!(split_ranges(0., 1000., Operation::SplitTime(0.1)).is_err());
        assert!(split_ranges(0., 1., Operation::SplitTime(0.05)).is_err());
        assert!(split_ranges(2., 2., Operation::SplitTime(1.)).is_err());
    }
    #[test]
    fn split_by_count_covers_the_range() {
        let parts = split_ranges(1., 4., Operation::SplitCount(3)).unwrap();
        assert!(close(&parts, &[(1., 2.), (2., 3.), (3., 4.)]));
        assert!(split_ranges(0., 4., Operation::SplitCount(1)).is_err());
    }
    #[test]
    fn publish_moves_verified_output_without_overwriting() {
        let root = std::env::temp_dir().join(format!(
            "fw-publish-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let s = Settings {
            format: "mp4".into(),
            output_dir: root.clone(),
            ..Default::default()
        };
        fs::write(root.join("clip_converted.mp4"), b"existing").unwrap();
        let temp = root.join("output.mp4");
        fs::write(&temp, b"new output").unwrap();
        let p = publish(&temp, Path::new("clip.mov"), &s, "converted").unwrap();
        assert_eq!(p.file_name().unwrap(), "clip_converted_1.mp4");
        assert_eq!(fs::read(&p).unwrap(), b"new output");
        assert_eq!(
            fs::read(root.join("clip_converted.mp4")).unwrap(),
            b"existing"
        );
        assert!(!temp.exists(), "temp output should be moved, not copied");
        fs::remove_dir_all(&root).unwrap();
    }
    #[test]
    fn output_can_sit_beside_the_source_without_replacing_it() {
        let s = Settings {
            output_beside: true,
            name_suffix: String::new(),
            ..Default::default()
        };
        let root = std::env::temp_dir().join(format!("fw-beside-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let input = root.join("clip.mp4");
        fs::write(&input, b"source").unwrap();
        let s = prepared(&s, &input).unwrap();
        assert_eq!(s.output_dir, root);
        let temp = root.join("temp");
        fs::write(&temp, b"new").unwrap();
        let p = publish(&temp, &input, &s, &s.name_suffix).unwrap();
        assert_eq!(p, root.join("clip_1.mp4"));
        assert_eq!(fs::read(&input).unwrap(), b"source");
        fs::remove_dir_all(&root).unwrap();
    }
    #[test]
    fn ignores_inactive_attachments() {
        let missing = PathBuf::from("__nonexistent_format_workbench_asset_9e03.png");
        let s = Settings {
            format: "wav".into(),
            subtitle_mode: "burn".into(),
            subtitle_path: missing.clone(),
            watermark_path: missing.clone(),
            ..Default::default()
        };
        assert!(prepared(&s, Path::new("in.mp4")).is_ok());
        let s = Settings {
            subtitle_path: missing.clone(),
            ..Default::default()
        };
        assert!(prepared(&s, Path::new("in.mp4")).is_ok());
        let s = Settings {
            watermark_path: missing,
            ..Default::default()
        };
        assert!(prepared(&s, Path::new("in.mp4")).is_err());
    }
}
