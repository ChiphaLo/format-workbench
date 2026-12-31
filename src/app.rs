use crate::settings_view::setting_fields;
use crate::{
    core::{self, Event, MediaInfo, Settings, Tools},
    text_input::TextInput,
};
use gpui::{prelude::*, *};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    time::{Duration, Instant},
};
// Original neutral palette: black, white and greys; selection is solid black.
const BG: u32 = 0xf5f5f5;
const PANEL: u32 = 0xffffff;
const SURFACE: u32 = 0xffffff;
const SUBTLE: u32 = 0xf6f6f6;
const HOVER: u32 = 0xf3f3f3;
const LINE: u32 = 0xe9e9e9;
const LINE_STRONG: u32 = 0xababab;
const FAINT: u32 = 0xc7c7c7;
const INK: u32 = 0x171717;
const TEXT_2: u32 = 0x656565;
const MUTED: u32 = 0x858585;
const ACCENT: u32 = 0x171717;
const ACCENT_HOVER: u32 = 0x383838;
const ON_ACCENT: u32 = 0xffffff;
const ON_ACCENT_MUTED: u32 = 0xaaaaaa;
const OK: u32 = 0x368061;
const ERR: u32 = 0xb34b4b;
const ERR_SOFT: u32 = 0xfbf0f0;
#[derive(Clone, Copy, PartialEq)]
enum State {
    Waiting,
    Running,
    Done,
    Failed,
    Cancelled,
    /// Cannot become the chosen format, so the batch left it alone.
    Skipped,
}
struct Job {
    id: usize,
    path: PathBuf,
    info: MediaInfo,
    state: State,
    progress: f32,
    output: Option<PathBuf>,
    output_count: usize,
    output_size: u64,
    error: String,
    settings: Option<Settings>,
}
impl Job {
    fn name(&self) -> String {
        self.path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }
    fn status(&self) -> String {
        match self.state {
            State::Waiting => "等待处理".into(),
            State::Running => format!("处理中  {:.0}%", self.progress * 100.),
            State::Done => {
                if self.output_count > 1 {
                    format!("完成 · {} 个输出", self.output_count)
                } else {
                    format!("完成 · {}", bytes(self.output_size))
                }
            }
            State::Failed => "处理失败".into(),
            State::Cancelled => "已取消".into(),
            State::Skipped => "已跳过".into(),
        }
    }
}
/// Small tooltip view used for hover hints.
struct Hint(&'static str);
impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.))
            .py(px(5.))
            .rounded(px(5.))
            .bg(rgb(INK))
            .text_color(rgb(ON_ACCENT))
            .text_size(px(11.))
            .child(self.0)
    }
}
pub struct Workbench {
    jobs: Vec<Job>,
    next_id: usize,
    selected: Option<usize>,
    filter: usize,
    settings: Settings,
    tools: Option<Tools>,
    search: Entity<TextInput>,
    fields: HashMap<&'static str, Entity<TextInput>>,
    settings_tab: u8,
    operation: u8,
    available_encoders: Option<HashSet<String>>,
    presets: Vec<String>,
    subscriptions: Vec<Subscription>,
    running: bool,
    importing: bool,
    message: String,
    message_error: bool,
    receiver: Option<Receiver<Event>>,
    cancel: Arc<AtomicBool>,
    /// Drains worker events while a conversion runs; idle windows have no timer at all.
    poll: Option<Task<()>>,
    /// A settings-file problem found at startup, kept until the first import has reported so
    /// that "已添加 N 个文件" cannot hide it.
    settings_warning: Option<String>,
    batch_ids: Vec<usize>,
    batch_start: Option<Instant>,
    /// Preset waiting for a second click on "删除预设".
    preset_to_delete: Option<String>,
    close_warned: bool,
}
impl Drop for Workbench {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
impl Workbench {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (settings, settings_warning) = load_settings();
        let search = cx.new(|cx| TextInput::new("", "搜索文件…", cx));
        let mut subscriptions = Vec::new();
        subscriptions.push(cx.observe(&search, |_, _, cx| cx.notify()));
        let mut fields = HashMap::new();
        for (key, value, placeholder) in setting_fields(&settings) {
            let entity = cx.new(|cx| TextInput::new(&value, placeholder, cx));
            subscriptions.push(cx.observe(&entity, |_, _, cx| cx.notify()));
            fields.insert(key, entity);
        }
        let tools = discover_tools();
        let mut this = Self {
            jobs: Vec::new(),
            next_id: 0,
            selected: None,
            filter: 0,
            settings,
            tools,
            search,
            fields,
            settings_tab: 0,
            operation: 0,
            available_encoders: None,
            presets: preset_names(),
            subscriptions,
            running: false,
            importing: false,
            message: String::new(),
            message_error: false,
            receiver: None,
            cancel: Arc::new(AtomicBool::new(false)),
            poll: None,
            settings_warning: None,
            batch_ids: Vec::new(),
            batch_start: None,
            preset_to_delete: None,
            close_warned: false,
        };
        let paths = std::env::args_os()
            .skip(1)
            .filter(|p| !p.to_string_lossy().starts_with("--"))
            .map(PathBuf::from)
            .collect::<Vec<_>>();
        this.query_encoders(cx);
        if paths.is_empty() {
            if let Some(warning) = settings_warning {
                this.fail(warning);
            }
        } else {
            this.settings_warning = settings_warning;
            this.import(paths, cx);
        }
        this
    }
    fn query_encoders(&mut self, cx: &mut Context<Self>) {
        let Some(tools) = self.tools.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { tools.encoders() })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(encoders) => this.available_encoders = Some(encoders),
                    Err(e) => this.fail(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }
    /// Use newly found tools and read the files that were queued without them.
    fn use_tools(&mut self, tools: Tools, cx: &mut Context<Self>) {
        self.info(format!("已找到 FFmpeg：{}", tools.ffmpeg.display()));
        self.tools = Some(tools);
        self.query_encoders(cx);
        let paths = self.jobs.drain(..).map(|j| j.path).collect::<Vec<_>>();
        self.selected = None;
        if !paths.is_empty() {
            self.import(paths, cx);
        }
        cx.notify();
    }
    fn locate_tools(&mut self, cx: &mut Context<Self>) {
        if self.running || self.importing {
            return;
        }
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择 FFmpeg 所在文件夹".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = prompt.await else {
                return;
            };
            let Some(folder) = paths.first().cloned() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                match Tools::in_folder(&folder) {
                    Some(tools) => {
                        let saved = tools_folder_path();
                        let result =
                            std::fs::create_dir_all(saved.parent().unwrap()).and_then(|_| {
                                std::fs::write(&saved, folder.to_string_lossy().as_bytes())
                            });
                        this.use_tools(tools, cx);
                        if let Err(e) = result {
                            this.fail(format!("已找到 FFmpeg，但没能记住位置：{e}"));
                        }
                    }
                    None => this.fail("这个文件夹里没有同时找到 ffmpeg 和 ffprobe"),
                }
                cx.notify();
            });
        })
        .detach();
    }
    /// The first attempt to close the window during a conversion only warns.
    pub fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.running || self.close_warned {
            return true;
        }
        self.close_warned = true;
        self.fail("还在转换。再关一次窗口就会停止转换并退出");
        cx.notify();
        false
    }
    fn info(&mut self, text: impl Into<String>) {
        self.message = text.into();
        self.message_error = false;
    }
    fn fail(&mut self, text: impl Into<String>) {
        self.message = text.into();
        self.message_error = true;
    }
    /// Files can be added at any time; those added during a conversion wait for the next one.
    fn import(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if self.importing {
            return;
        }
        self.importing = true;
        self.info("正在读取媒体…");
        cx.notify();
        let tools = self.tools.clone();
        cx.spawn(async move |this, cx| {
            let files = cx
                .background_executor()
                .spawn(async move {
                    core::collect_files(paths)
                        .into_iter()
                        .map(|p| {
                            let info = tools
                                .as_ref()
                                .and_then(|t| t.probe(&p).ok())
                                .unwrap_or_else(|| MediaInfo {
                                    size: std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0),
                                    ..Default::default()
                                });
                            (p, info)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let mut count = 0;
                for (path, info) in files {
                    if this.jobs.iter().any(|j| j.path == path) {
                        continue;
                    }
                    let id = this.next_id;
                    this.next_id += 1;
                    this.jobs.push(Job {
                        id,
                        path,
                        info,
                        state: State::Waiting,
                        progress: 0.,
                        output: None,
                        output_count: 0,
                        output_size: 0,
                        error: String::new(),
                        settings: None,
                    });
                    if this.selected.is_none() {
                        this.selected = Some(id);
                    }
                    count += 1;
                }
                this.importing = false;
                if count == 0 {
                    this.fail("没有新的可支持媒体文件");
                } else {
                    this.info(if this.running {
                        format!("已添加 {count} 个文件，等这一轮完成后再开始")
                    } else {
                        format!("已添加 {count} 个文件")
                    });
                    this.ensure_usable_format(cx);
                }
                if let Some(warning) = this.settings_warning.take() {
                    this.fail(warning);
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn pick(&mut self, folder: bool, output: bool, cx: &mut Context<Self>) {
        if self.importing || output && self.running {
            return;
        }
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: !output,
            prompt: Some(
                if output {
                    "选择输出文件夹"
                } else if folder {
                    "添加文件夹"
                } else {
                    "添加媒体文件"
                }
                .into(),
            ),
        });
        cx.spawn(async move |this, cx| match prompt.await {
            Ok(Ok(Some(paths))) => {
                let _ = this.update(cx, |this, cx| {
                    if output {
                        if let Some(p) = paths.first() {
                            if let Some(v) = this.fields.get("output") {
                                v.update(cx, |v, cx| v.set(p.to_string_lossy().into_owned(), cx));
                            }
                        }
                    } else {
                        this.import(paths, cx);
                    }
                    cx.notify();
                });
            }
            Ok(Err(e)) => {
                let _ = this.update(cx, |this, cx| {
                    this.fail(format!("文件选择失败：{e}"));
                    cx.notify();
                });
            }
            _ => {}
        })
        .detach();
    }
    fn read_settings(&self, cx: &App) -> anyhow::Result<Settings> {
        let mut s = self.settings.clone();
        let get = |key: &'static str| {
            self.fields
                .get(key)
                .map(|e| e.read(cx).content.to_string())
                .unwrap_or_default()
        };
        let parse_u32 = |key: &'static str, label: &str| -> anyhow::Result<u32> {
            get(key)
                .trim()
                .parse()
                .map_err(|_| anyhow::anyhow!("{label}必须是整数"))
        };
        let optional_u32 = |key: &'static str, label: &str| -> anyhow::Result<Option<u32>> {
            let v = get(key);
            if v.trim().is_empty() {
                Ok(None)
            } else {
                Ok(Some(
                    v.trim()
                        .parse()
                        .map_err(|_| anyhow::anyhow!("{label}必须是整数"))?,
                ))
            }
        };
        let optional_u8 = |key: &'static str, label: &str| -> anyhow::Result<Option<u8>> {
            let v = get(key);
            if v.trim().is_empty() {
                Ok(None)
            } else {
                Ok(Some(
                    v.trim()
                        .parse()
                        .map_err(|_| anyhow::anyhow!("{label}必须是整数"))?,
                ))
            }
        };
        let parse_f64 = |key: &'static str, label: &str| -> anyhow::Result<f64> {
            get(key)
                .trim()
                .parse()
                .map_err(|_| anyhow::anyhow!("{label}必须是数字"))
        };
        let optional_f64 = |key: &'static str, label: &str| -> anyhow::Result<Option<f64>> {
            let v = get(key);
            if v.trim().is_empty() {
                Ok(None)
            } else {
                Ok(Some(
                    crate::settings::parse_fps(v.trim())
                        .map_err(|e| anyhow::anyhow!("{label}：{e}"))?,
                ))
            }
        };
        s.start = crate::settings::parse_time(&get("start"))
            .map_err(|e| anyhow::anyhow!("开始时间：{e}"))?;
        let end = get("end");
        s.end = if end.trim().is_empty() {
            None
        } else {
            Some(
                crate::settings::parse_time(end.trim())
                    .map_err(|e| anyhow::anyhow!("结束时间：{e}"))?,
            )
        };
        s.volume = parse_f64("volume", "音量")? / 100.;
        s.width = optional_u32("width", "宽度")?;
        s.height = optional_u32("height", "高度")?;
        s.video_codec = get("video_codec").trim().to_lowercase();
        s.video_rate_mode = get("video_rate_mode").trim().to_lowercase();
        let encode_video = s.video() && s.effective_video_codec() != "copy";
        if encode_video && s.video_rate_mode == "size" {
            s.target_size = parse_f64("target_size", "目标大小")?;
        } else if encode_video && s.video_rate_mode != "crf" {
            s.video_bitrate = parse_u32("video_bitrate", "视频码率")?;
        }
        // CRF is irrelevant in ABR/CBR mode; a blank or stale CRF field must not block bitrate jobs.
        s.crf = parse_crf(
            &get("crf"),
            s.crf,
            encode_video && s.video_rate_mode == "crf",
        )?;
        if encode_video && ["abr", "bitrate"].contains(&s.video_rate_mode.as_str()) {
            s.maxrate = optional_u32("maxrate", "最大码率")?;
        }
        if encode_video && ["abr", "bitrate", "cbr"].contains(&s.video_rate_mode.as_str()) {
            s.buffer_size = optional_u32("buffer_size", "码率缓冲区")?;
        }
        s.frame_rate = optional_f64("frame_rate", "帧率")?;
        s.preset = get("preset").trim().to_lowercase();
        s.pixel_format = get("pixel_format").trim().to_lowercase();
        s.profile = get("profile").trim().to_lowercase();
        s.level = get("level").trim().to_lowercase();
        s.gop = optional_u32("gop", "GOP")?;
        s.b_frames = optional_u8("b_frames", "B 帧数")?;
        s.threads = parse_u32("threads", "线程数")?
            .try_into()
            .map_err(|_| anyhow::anyhow!("线程数超出范围"))?;
        s.bitrate = parse_u32("bitrate", "音频码率")?;
        s.audio_codec = get("audio_codec").trim().to_lowercase();
        s.audio_sample_rate = parse_u32("audio_sample_rate", "采样率")?;
        s.audio_channels = parse_u32("audio_channels", "声道数")?
            .try_into()
            .map_err(|_| anyhow::anyhow!("声道数超出范围"))?;
        s.subtitle_path = PathBuf::from(get("subtitle_path"));
        s.subtitle_stream = parse_u32("subtitle_stream", "字幕流编号")?;
        s.subtitle_encoding = match get("subtitle_encoding").trim() {
            v if v.is_empty() || v.eq_ignore_ascii_case("auto") => "auto".into(),
            v => v.to_uppercase(),
        };
        s.subtitle_font = get("subtitle_font");
        s.subtitle_size = parse_u32("subtitle_size", "字幕字号")?;
        s.subtitle_color = get("subtitle_color").trim().to_uppercase();
        s.subtitle_outline = parse_f64("subtitle_outline", "字幕描边")?;
        s.watermark_path = PathBuf::from(get("watermark_path"));
        s.watermark_width = parse_u32("watermark_width", "水印宽度")?;
        s.watermark_opacity = parse_f64("watermark_opacity", "水印透明度")?;
        s.watermark_position = get("watermark_position").trim().to_lowercase();
        s.watermark_margin = parse_u32("watermark_margin", "水印边距")?;
        s.crop_width = parse_u32("crop_width", "裁切宽度")?;
        s.crop_height = parse_u32("crop_height", "裁切高度")?;
        s.crop_x = parse_u32("crop_x", "裁切 X")?;
        s.crop_y = parse_u32("crop_y", "裁切 Y")?;
        s.brightness = parse_f64("brightness", "亮度")?;
        s.contrast = parse_f64("contrast", "对比度")?;
        s.saturation = parse_f64("saturation", "饱和度")?;
        s.video_fade_in = parse_f64("video_fade_in", "视频淡入")?;
        s.video_fade_out = parse_f64("video_fade_out", "视频淡出")?;
        s.audio_fade_in = parse_f64("audio_fade_in", "音频淡入")?;
        s.audio_fade_out = parse_f64("audio_fade_out", "音频淡出")?;
        s.metadata_title = get("metadata_title");
        s.metadata_author = get("metadata_author");
        s.metadata_comment = get("metadata_comment");
        s.output_dir = PathBuf::from(get("output"));
        s.name_suffix = get("name_suffix")
            .trim()
            .trim_start_matches('_')
            .to_string();
        s.validate()?;
        Ok(s)
    }
    fn begin(&mut self, cx: &mut Context<Self>) {
        if self.running || self.importing {
            return;
        }
        let Some(tools) = self.tools.clone() else {
            self.fail("未找到 FFmpeg / ffprobe。请放到程序旁的 tools 文件夹，或加入 PATH。");
            cx.notify();
            return;
        };
        let settings = match self.read_settings(cx) {
            Ok(s) => s,
            Err(e) => {
                self.fail(e.to_string());
                cx.notify();
                return;
            }
        };
        let operation = match self.read_operation(cx) {
            Ok(op) => op,
            Err(e) => {
                self.fail(e.to_string());
                cx.notify();
                return;
            }
        };
        if (1..=3).contains(&self.operation)
            && self
                .jobs
                .iter()
                .any(|j| j.state != State::Done && j.settings.is_some())
        {
            self.fail("组合工具使用当前参数；请先解除各任务的固定参数。");
            cx.notify();
            return;
        }
        if let Some(reason) = self.format_blocker(&settings.format) {
            self.fail(format!(
                "不能输出 {}：{reason}",
                settings.format.to_uppercase()
            ));
            cx.notify();
            return;
        }
        let skipped = self.skipped_jobs();
        let jobs = self
            .jobs
            .iter()
            .filter(|j| j.state != State::Done && !skipped.iter().any(|(id, _)| *id == j.id))
            .map(|j| {
                (
                    j.id,
                    j.path.clone(),
                    j.settings.clone().unwrap_or_else(|| settings.clone()),
                )
            })
            .collect::<Vec<_>>();
        if jobs.is_empty() && !skipped.is_empty() {
            self.fail(format!(
                "队列里的文件都不能转成 {}：{}",
                settings.format.to_uppercase(),
                skipped[0].1
            ));
            cx.notify();
            return;
        }
        if jobs.is_empty() {
            self.fail("请先添加文件；已完成任务不会重复转换。");
            cx.notify();
            return;
        }
        self.settings = settings.clone();
        if let Err(e) = save_settings(&settings) {
            self.fail(format!("无法保存设置：{e}"));
            cx.notify();
            return;
        }
        self.batch_ids = jobs.iter().map(|j| j.0).collect();
        for j in &mut self.jobs {
            if self.batch_ids.contains(&j.id) || skipped.iter().any(|(id, _)| *id == j.id) {
                j.state = State::Waiting;
                j.progress = 0.;
                j.error.clear();
                j.output = None;
                j.output_count = 0;
                j.output_size = 0;
            }
            if let Some((_, reason)) = skipped.iter().find(|(id, _)| *id == j.id) {
                j.state = State::Skipped;
                j.error = (*reason).into();
            }
        }
        let parallel = settings.parallel as usize;
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        let (tx, rx) = mpsc::channel();
        self.receiver = Some(rx);
        self.running = true;
        self.close_warned = false;
        self.batch_start = Some(Instant::now());
        self.info("正在转换…");
        std::thread::spawn(move || {
            crate::workflow::run(tools, jobs, operation, parallel, cancel, tx)
        });
        self.poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                // Stop once the batch has finished (receiver cleared) or the window is gone.
                match this.update(cx, |this, cx| {
                    this.receive(cx);
                    this.receiver.is_some()
                }) {
                    Ok(true) => {}
                    _ => break,
                }
            }
        }));
        cx.notify();
    }
    fn receive(&mut self, cx: &mut Context<Self>) {
        let Some(receiver) = self.receiver.as_ref() else {
            return;
        };
        let mut events = Vec::new();
        let mut disconnected = false;
        loop {
            match receiver.try_recv() {
                Ok(event) => events.push(event),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
        // The worker always ends with Finished; a closed channel without it means it died.
        let lost = disconnected && !events.iter().any(|e| matches!(e, Event::Finished));
        if lost {
            events.push(Event::Finished);
        }
        if events.is_empty() {
            return;
        }
        for event in events {
            match event {
                Event::Finished => {
                    self.running = false;
                    self.receiver = None;
                    if lost {
                        for j in &mut self.jobs {
                            if self.batch_ids.contains(&j.id)
                                && matches!(j.state, State::Waiting | State::Running)
                            {
                                j.state = State::Failed;
                                j.error = "转换线程意外退出".into();
                            }
                        }
                        self.fail("转换线程意外退出，未完成的任务已标记为失败。");
                    } else if self.cancel.load(Ordering::Relaxed) {
                        self.info("转换已停止；未开始的任务已保留。");
                    } else {
                        let done = self
                            .jobs
                            .iter()
                            .filter(|j| self.batch_ids.contains(&j.id) && j.state == State::Done)
                            .count();
                        let text = format!(
                            "本次转换完成：成功 {done} / {}{}",
                            self.batch_ids.len(),
                            self.batch_summary()
                        );
                        if done < self.batch_ids.len() {
                            self.fail(text);
                        } else {
                            self.info(text);
                        }
                    }
                }
                Event::Started(id, info) => {
                    if let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) {
                        j.state = State::Running;
                        j.info = info;
                    }
                }
                Event::Progress(id, p) => {
                    if let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) {
                        j.progress = p;
                    }
                }
                Event::Done(id, p) => {
                    if let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) {
                        j.progress = 1.;
                        j.state = State::Done;
                        j.output_size = std::fs::metadata(&p).map_or(0, |m| m.len());
                        j.output = Some(p);
                        j.output_count = 1;
                    }
                }
                Event::DoneMany(id, paths) => {
                    if let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) {
                        j.progress = 1.;
                        j.state = State::Done;
                        j.output_size = paths
                            .iter()
                            .filter_map(|p| std::fs::metadata(p).ok())
                            .map(|m| m.len())
                            .sum();
                        j.output = paths.first().cloned();
                        j.output_count = paths.len();
                    }
                }
                Event::Phase(label) => {
                    self.info(label);
                }
                Event::Failed(id, e) => {
                    if let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) {
                        j.state = State::Failed;
                        j.error = e;
                    }
                }
                Event::Cancelled(id) => {
                    if let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) {
                        j.state = State::Cancelled;
                    }
                }
            }
        }
        cx.notify();
    }
    fn remove(&mut self, all: bool, cx: &mut Context<Self>) {
        if self.running || self.importing {
            return;
        }
        if all {
            self.jobs.clear();
        } else {
            self.jobs.retain(|j| Some(j.id) != self.selected);
        }
        self.selected = self.jobs.first().map(|j| j.id);
        self.info("");
        cx.notify();
    }
    /// Elapsed time, and how much smaller or larger the files became.
    fn batch_summary(&self) -> String {
        let mut text = String::new();
        let skipped = self
            .jobs
            .iter()
            .filter(|j| j.state == State::Skipped)
            .count();
        if skipped > 0 {
            text.push_str(&format!("，跳过 {skipped}"));
        }
        if let Some(start) = self.batch_start {
            text.push_str(&format!(" · 用时 {}", span(start.elapsed().as_secs())));
        }
        let done = self
            .jobs
            .iter()
            .filter(|j| self.batch_ids.contains(&j.id) && j.state == State::Done);
        let (before, after) = done.fold((0, 0), |(a, b), j| (a + j.info.size, b + j.output_size));
        if self.operation == 0 && before > 0 && after > 0 {
            text.push_str(&format!(" · {} → {}", bytes(before), bytes(after)));
        }
        let waiting = self
            .jobs
            .iter()
            .filter(|j| j.state == State::Waiting && !self.batch_ids.contains(&j.id))
            .count();
        if waiting > 0 {
            text.push_str(&format!(" · 另有 {waiting} 个新文件待转换"));
        }
        text
    }
    fn remove_finished(&mut self, cx: &mut Context<Self>) {
        if self.running || self.importing {
            return;
        }
        self.jobs.retain(|j| j.state != State::Done);
        if !self.jobs.iter().any(|j| Some(j.id) == self.selected) {
            self.selected = self.jobs.first().map(|j| j.id);
        }
        self.info("");
        cx.notify();
    }
    fn open_output(&mut self, cx: &mut Context<Self>) {
        let selected = self.jobs.iter().find(|j| Some(j.id) == self.selected);
        let p = selected
            .and_then(|j| {
                j.output
                    .as_ref()
                    .or(self.settings.output_beside.then_some(&j.path))
            })
            .and_then(|p| p.parent())
            .map(|p| crate::workflow::plain_path(&p.to_string_lossy()))
            .as_deref()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from(self.fields["output"].read(cx).content.as_str()));
        if !p.is_dir() {
            self.fail("输出文件夹尚未创建；完成首次转换后可打开。");
            cx.notify();
            return;
        }
        #[cfg(windows)]
        let result = core::hidden(Path::new("explorer.exe")).arg(&p).spawn();
        #[cfg(target_os = "macos")]
        let result = core::hidden(Path::new("open")).arg(&p).spawn();
        #[cfg(all(not(windows), not(target_os = "macos")))]
        let result = core::hidden(Path::new("xdg-open")).arg(&p).spawn();
        if let Err(e) = result {
            self.fail(e.to_string());
            cx.notify();
        }
    }
    fn progress(&self) -> f32 {
        weighted_progress(
            self.jobs
                .iter()
                .filter(|j| self.batch_ids.contains(&j.id))
                .map(|j| {
                    let finished =
                        matches!(j.state, State::Done | State::Failed | State::Cancelled);
                    (j.info.duration, if finished { 1. } else { j.progress })
                }),
        )
    }
    fn remaining(&self) -> Option<u64> {
        let elapsed = self.batch_start?.elapsed().as_secs_f32();
        self.running.then(|| remaining(elapsed, self.progress()))?
    }
    /// What the target-size mode means for the selected file.
    fn size_estimate(&self, selected: Option<&Job>, cx: &App) -> String {
        let Some(j) = selected else {
            return "选中一个文件，就能看到会用多少码率。".into();
        };
        if !j.info.video {
            return "选中一个视频，就能看到会用多少码率。".into();
        }
        let result = self.read_settings(cx).and_then(|s| {
            let length = s.end.unwrap_or(j.info.duration).min(j.info.duration) - s.start;
            let tracks = if s.all_audio_streams {
                j.info.audio_streams
            } else {
                usize::from(j.info.audio)
            };
            s.with_size_budget(length / s.speed, tracks, j.info.sensible_bitrate(&s))
        });
        match result {
            Ok(s) => format!("选中的文件会以约 {} kb/s 的视频码率压缩。", s.video_bitrate),
            Err(e) => e.to_string(),
        }
    }
    fn read_operation(&self, cx: &App) -> anyhow::Result<crate::workflow::Operation> {
        use crate::workflow::Operation as Op;
        let value = self.fields["split_value"].read(cx).content.trim();
        Ok(match self.operation {
            0 => Op::Convert,
            1 => Op::Join,
            2 => Op::Mux,
            3 => Op::Mix,
            4 => {
                let v = crate::settings::parse_time(value)?;
                anyhow::ensure!(v >= 0.1, "分段时长至少 0.1 秒");
                Op::SplitTime(v)
            }
            _ => {
                let count = value
                    .parse::<u32>()
                    .map_err(|_| anyhow::anyhow!("分割份数应为整数"))?;
                anyhow::ensure!((2..=1000).contains(&count), "分割份数范围 2–1000");
                Op::SplitCount(count)
            }
        })
    }
    fn pin_selected(&mut self, cx: &mut Context<Self>) {
        if self.running || self.operation != 0 {
            return;
        }
        match self.read_settings(cx) {
            Ok(s) => {
                if let Some(j) = self.jobs.iter_mut().find(|j| Some(j.id) == self.selected) {
                    j.settings = Some(s);
                    self.info("已为选中任务固定完整参数");
                }
            }
            Err(e) => self.fail(e.to_string()),
        }
        cx.notify();
    }
    fn move_selected(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.running || self.importing {
            return;
        }
        if let Some(i) = self.jobs.iter().position(|j| Some(j.id) == self.selected) {
            let next = i as isize + delta;
            if (0..self.jobs.len() as isize).contains(&next) {
                self.jobs.swap(i, next as usize);
                cx.notify();
            }
        }
    }
    fn duplicate_selected(&mut self, cx: &mut Context<Self>) {
        if self.running || self.importing {
            return;
        }
        if let Some(j) = self.jobs.iter().find(|j| Some(j.id) == self.selected) {
            let id = self.next_id;
            let job = Job {
                id,
                path: j.path.clone(),
                info: j.info.clone(),
                state: State::Waiting,
                progress: 0.,
                output: None,
                output_count: 0,
                output_size: 0,
                error: String::new(),
                settings: j.settings.clone(),
            };
            self.next_id += 1;
            self.jobs.push(job);
            self.selected = Some(id);
            cx.notify();
        }
    }
    fn preset_action(&mut self, save: bool, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        let name = self.fields["preset_name"]
            .read(cx)
            .content
            .trim()
            .to_string();
        let result = (|| -> anyhow::Result<()> {
            let path = preset_path(&name)?;
            if save {
                let s = self.read_settings(cx)?;
                std::fs::create_dir_all(path.parent().unwrap())?;
                std::fs::write(path, serde_json::to_vec_pretty(&s)?)?;
                self.presets = preset_names();
            } else {
                let mut s: Settings = serde_json::from_slice(&std::fs::read(path)?)?;
                s.validate()?;
                // Where files go belongs to this computer and moment, not to a preset.
                s.output_dir = PathBuf::from(self.fields["output"].read(cx).content.as_str());
                s.output_beside = self.settings.output_beside;
                s.parallel = self.settings.parallel;
                self.sync_settings(s, cx);
            }
            Ok(())
        })();
        match result {
            Ok(()) => self.info(format!(
                "预设「{name}」已{}",
                if save { "保存" } else { "载入" }
            )),
            Err(e) => self.fail(e.to_string()),
        }
        cx.notify();
    }
    fn delete_preset(&mut self, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        let name = self.fields["preset_name"]
            .read(cx)
            .content
            .trim()
            .to_string();
        if !self.presets.contains(&name) {
            self.preset_to_delete = None;
            self.fail("先点一个已有预设，再删除");
        } else if self.preset_to_delete.as_ref() != Some(&name) {
            self.info(format!("再点一次「删除预设」，就会删掉「{name}」"));
            self.preset_to_delete = Some(name);
        } else {
            self.preset_to_delete = None;
            match preset_path(&name).and_then(|p| Ok(std::fs::remove_file(p)?)) {
                Ok(()) => {
                    self.presets = preset_names();
                    self.fields["preset_name"].update(cx, |e, cx| e.set(String::new(), cx));
                    self.info(format!("预设「{name}」已删除"));
                }
                Err(e) => self.fail(format!("删除预设失败：{e}")),
            }
        }
        cx.notify();
    }
    fn rail(&self, cx: &mut Context<Self>) -> Div {
        let mut rail = div()
            .w(px(76.))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(BG))
            .border_r_1()
            .border_color(rgb(LINE))
            .flex()
            .flex_col()
            .items_center()
            .py(px(20.))
            .gap(px(6.))
            .child(
                div()
                    .size(px(36.))
                    .bg(rgb(ACCENT))
                    .rounded(px(9.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(ON_ACCENT))
                    .text_size(px(13.))
                    .font_weight(FontWeight::BOLD)
                    .child("fw"),
            )
            .child(div().h(px(18.)));
        for (i, (icon, label)) in [("▦", "全部"), ("▷", "视频"), ("♫", "音频"), ("▧", "图片")]
            .into_iter()
            .enumerate()
        {
            let active = self.filter == i;
            let count = self
                .jobs
                .iter()
                .filter(|j| i == 0 || kind(&j.path) == i)
                .count();
            rail = rail.child(
                div()
                    .id(("nav", i))
                    .w(px(58.))
                    .h(px(58.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(2.))
                    .bg(rgb(if active { ACCENT } else { BG }))
                    .text_color(rgb(if active { ON_ACCENT } else { MUTED }))
                    .when(!active, |s| {
                        s.hover(|s| s.bg(rgb(0xeaeaea)).text_color(rgb(INK)))
                    })
                    .child(div().text_size(px(19.)).child(icon))
                    .child(
                        div()
                            .text_size(px(10.))
                            .when(active, |s| s.font_weight(FontWeight::MEDIUM))
                            .child(if count > 0 {
                                format!("{label} {count}")
                            } else {
                                label.to_string()
                            }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.filter = i;
                        cx.notify();
                    })),
            );
        }
        let ok = self.tools.is_some();
        rail.child(div().flex_1())
            .child(
                div()
                    .id("ffmpeg-status")
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(5.))
                    .tooltip(move |_, cx| {
                        cx.new(|_| {
                            Hint(if ok {
                                "已找到 FFmpeg 与 ffprobe，点这里可以换一个"
                            } else {
                                "未找到 FFmpeg，点这里选择它所在的文件夹"
                            })
                        })
                        .into()
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| this.locate_tools(cx)))
                    .child(
                        div()
                            .size(px(8.))
                            .rounded_full()
                            .bg(rgb(if ok { OK } else { ERR })),
                    )
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(rgb(MUTED))
                            .child("FFmpeg"),
                    ),
            )
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(rgb(MUTED))
                    .mt(px(8.))
                    .child(env!("CARGO_PKG_VERSION")),
            )
    }
    fn queue(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.running || self.importing;
        let has_selection = self.selected.is_some();
        let query = self.search.read(cx).content.to_lowercase();
        let visible = self
            .jobs
            .iter()
            .filter(|j| {
                (self.filter == 0 || kind(&j.path) == self.filter)
                    && j.name().to_lowercase().contains(&query)
            })
            .collect::<Vec<_>>();
        let mut list = div()
            .id("queue-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(16.))
            .py(px(6.))
            .flex()
            .flex_col()
            .gap(px(6.));
        if visible.is_empty() {
            let empty = self.jobs.is_empty();
            list = list.child(
                div()
                    .mt(px(56.))
                    .mx(px(8.))
                    .py(px(36.))
                    .rounded(px(10.))
                    .border_1()
                    .border_dashed()
                    .border_color(rgb(FAINT))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.))
                    .text_color(rgb(TEXT_2))
                    .child(
                        div()
                            .text_size(px(30.))
                            .text_color(rgb(FAINT))
                            .child(if empty { "+" } else { "∅" }),
                    )
                    .child(if empty {
                        "把文件或文件夹拖到这里"
                    } else {
                        "没有匹配的文件"
                    })
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child(if empty {
                                "或点上方「添加文件」，支持视频、音频与图像"
                            } else {
                                "换个关键词，或切换左侧分类"
                            }),
                    ),
            );
        }
        for j in visible {
            let active = self.selected == Some(j.id);
            let id = j.id;
            let status_color = match (j.state, active) {
                (State::Done, true) => 0x8bc4a3,
                (State::Done, false) => OK,
                (State::Failed, _) => 0xcd6c6c,
                (_, true) => 0xb6b6b6,
                (State::Running, false) => INK,
                _ => MUTED,
            };
            list = list.child(
                div()
                    .id(("job", id))
                    .w_full()
                    .px(px(14.))
                    .py(px(12.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .bg(rgb(if active { ACCENT } else { SURFACE }))
                    .text_color(rgb(if active { ON_ACCENT } else { INK }))
                    .border_1()
                    .border_color(rgb(if active { ACCENT } else { LINE }))
                    .when(!active, |s| s.hover(|s| s.border_color(rgb(LINE_STRONG))))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .w(px(18.))
                                    .flex_shrink_0()
                                    .text_size(px(15.))
                                    .text_color(rgb(if active { ON_ACCENT_MUTED } else { MUTED }))
                                    .child(icon(&j.path)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(13.))
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(j.name()),
                            ),
                    )
                    .child(
                        div()
                            .pl(px(26.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .text_size(px(11.))
                            .text_color(rgb(if active { ON_ACCENT_MUTED } else { MUTED }))
                            .child(div().min_w_0().truncate().child(format!(
                                    "{}  ·  {}{}",
                                    extension(&j.path),
                                    bytes(j.info.size),
                                    j.settings
                                        .as_ref()
                                        .map(|s| format!("  ·  固定 {}", s.format.to_uppercase()))
                                        .unwrap_or_default()
                                )))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(rgb(status_color))
                                    .when(
                                        !matches!(j.state, State::Waiting | State::Skipped),
                                        |s| s.font_weight(FontWeight::MEDIUM),
                                    )
                                    .child(j.status()),
                            ),
                    )
                    .when(j.state == State::Running, |el| {
                        el.child(
                            div()
                                .ml(px(26.))
                                .h(px(3.))
                                .rounded_full()
                                .overflow_hidden()
                                .bg(rgb(if active { 0x555555 } else { LINE }))
                                .child(div().h_full().w(relative(j.progress)).bg(rgb(if active {
                                    ON_ACCENT
                                } else {
                                    INK
                                }))),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected = Some(id);
                        cx.notify();
                    })),
            );
        }
        let can_edit = !busy && has_selection;
        let any_done = self.jobs.iter().any(|j| j.state == State::Done);
        let grid_row = || div().flex().gap(px(4.));
        div()
            .w(px(330.))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(PANEL))
            .border_r_1()
            .border_color(rgb(LINE))
            .flex()
            .flex_col()
            .drag_over::<ExternalPaths>(|style, _, _, _| {
                style.bg(rgb(BG)).border_color(rgb(LINE_STRONG))
            })
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.import(paths.paths().to_vec(), cx);
            }))
            .child(
                div()
                    .px(px(20.))
                    .pt(px(22.))
                    .pb(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(18.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("转换队列"),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(MUTED))
                                    .child(format!("{} 项", self.jobs.len())),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(
                                button("add", "+ 添加文件", false, self.importing)
                                    .flex_1()
                                    .on_click_if(
                                        !self.importing,
                                        cx.listener(|this, _, _, cx| this.pick(false, false, cx)),
                                    ),
                            )
                            .child(
                                button("folder", "+ 文件夹", false, self.importing)
                                    .flex_1()
                                    .on_click_if(
                                        !self.importing,
                                        cx.listener(|this, _, _, cx| this.pick(true, false, cx)),
                                    ),
                            ),
                    )
                    .child(self.search.clone()),
            )
            .child(list)
            .child(
                div()
                    .px(px(16.))
                    .py(px(10.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        grid_row()
                            .child(text_button("up", "↑ 上移", !can_edit).flex_1().on_click_if(
                                can_edit,
                                cx.listener(|this, _, _, cx| this.move_selected(-1, cx)),
                            ))
                            .child(
                                text_button("down", "↓ 下移", !can_edit)
                                    .flex_1()
                                    .on_click_if(
                                        can_edit,
                                        cx.listener(|this, _, _, cx| this.move_selected(1, cx)),
                                    ),
                            )
                            .child(
                                text_button("duplicate", "复制任务", !can_edit)
                                    .flex_1()
                                    .on_click_if(
                                        can_edit,
                                        cx.listener(|this, _, _, cx| this.duplicate_selected(cx)),
                                    ),
                            )
                            .child(
                                text_button("retry", "重新排队", !can_edit)
                                    .flex_1()
                                    .on_click_if(
                                        can_edit,
                                        cx.listener(|this, _, _, cx| this.requeue_selected(cx)),
                                    ),
                            ),
                    )
                    .child(
                        grid_row()
                            .child(
                                text_button("remove", "移除选中", !can_edit)
                                    .flex_1()
                                    .on_click_if(
                                        can_edit,
                                        cx.listener(|this, _, _, cx| this.remove(false, cx)),
                                    ),
                            )
                            .child(
                                text_button("clear-done", "清除已完成", busy || !any_done)
                                    .flex_1()
                                    .on_click_if(
                                        !busy && any_done,
                                        cx.listener(|this, _, _, cx| this.remove_finished(cx)),
                                    ),
                            )
                            .child(
                                text_button("clear", "清空队列", busy || self.jobs.is_empty())
                                    .flex_1()
                                    .on_click_if(
                                        !busy && !self.jobs.is_empty(),
                                        cx.listener(|this, _, _, cx| this.remove(true, cx)),
                                    ),
                            ),
                    ),
            )
    }
    fn requeue_selected(&mut self, cx: &mut Context<Self>) {
        if self.running || self.importing {
            return;
        }
        if let Some(j) = self.jobs.iter_mut().find(|j| Some(j.id) == self.selected) {
            j.state = State::Waiting;
            j.progress = 0.;
            j.error.clear();
            j.output = None;
            j.output_count = 0;
            j.output_size = 0;
            cx.notify();
        }
    }
    fn field(&self, key: &'static str, label: &str) -> Div {
        let input = div()
            .child(self.fields[key].clone())
            .when(self.running, |el| {
                el.opacity(0.5)
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            });
        div()
            .flex()
            .flex_col()
            .gap(px(7.))
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(MUTED))
                    .child(label.to_string()),
            )
            .child(input)
    }
    fn field_row(&self, items: &[(&'static str, &str)]) -> Div {
        let mut row = div().flex().gap(px(14.));
        for (key, label) in items {
            row = row.child(self.field(key, label));
        }
        row
    }
    fn choices(&self, key: &'static str, items: &[(&str, &str)], cx: &mut Context<Self>) -> Div {
        let value = self.fields[key].read(cx).content.to_string();
        let busy = self.running;
        let mut row = div().flex().flex_wrap().gap(px(6.));
        for (target, label) in items {
            let compatible = match key {
                "video_codec" => crate::settings::video_compatible(&self.settings.format, target),
                "audio_codec" => crate::settings::audio_compatible(&self.settings.format, target),
                "preset" => {
                    let mut s = self.settings.clone();
                    s.video_codec = self.fields["video_codec"].read(cx).content.to_string();
                    crate::settings::preset_compatible(s.effective_video_codec(), target)
                }
                _ => true,
            };
            let unavailable = (key == "video_codec" || key == "audio_codec")
                && !["auto", "copy"].contains(target)
                && self
                    .available_encoders
                    .as_ref()
                    .is_some_and(|list| !list.contains(*target));
            let disabled = busy || !compatible || unavailable;
            let target = target.to_string();
            row = row.child(
                chip(format!("{key}-{target}"), *label, value == target, disabled).on_click(
                    cx.listener(move |this, _, _, cx| {
                        if !this.running && !disabled {
                            this.fields[key].update(cx, |e, cx| e.set(target.clone(), cx));
                            cx.notify();
                        }
                    }),
                ),
            );
        }
        row
    }
    fn flag(
        &self,
        id: &str,
        label: &str,
        enabled: bool,
        action: fn(&mut Settings),
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        chip(
            format!("flag-{id}"),
            format!("{}  {label}", if enabled { "✓" } else { "○" }),
            enabled,
            self.running,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            if !this.running {
                action(&mut this.settings);
                cx.notify();
            }
        }))
    }
    /// Pending files that a format would be applied to, with their effective format.
    fn pending_jobs(&self) -> impl Iterator<Item = &Job> {
        self.jobs.iter().filter(|j| j.state != State::Done)
    }
    /// `Some(reason)` when no pending file (or the operation itself) can produce `format`.
    /// Mixed queues keep a format available while at least one file can use it.
    fn format_blocker(&self, format: &str) -> Option<&'static str> {
        if let Some(reason) = operation_blocker(self.operation, format) {
            return Some(reason);
        }
        if (1..=3).contains(&self.operation) {
            return self
                .pending_jobs()
                .enumerate()
                .find_map(|(i, j)| group_input_blocker(self.operation, &j.info, i, format));
        }
        let mut reasons = self
            .pending_jobs()
            .filter(|j| j.settings.is_none())
            .map(|j| convert_blocker(source(&j.path, &j.info), &j.info, format))
            .peekable();
        reasons.peek()?;
        let mut first = None;
        for r in reasons {
            match r {
                None => return None,
                Some(r) => first = first.or(Some(r)),
            }
        }
        first
    }
    /// Files that will be skipped with the current format, for the hint under the format chips.
    fn skipped_jobs(&self) -> Vec<(usize, &'static str)> {
        if (1..=3).contains(&self.operation) {
            return Vec::new();
        }
        self.pending_jobs()
            .filter_map(|j| {
                let format = j
                    .settings
                    .as_ref()
                    .map(|s| s.format.as_str())
                    .unwrap_or(&self.settings.format);
                convert_blocker(source(&j.path, &j.info), &j.info, format).map(|r| (j.id, r))
            })
            .collect()
    }
    /// After the queue or operation changes, move off a format that nothing can use.
    fn ensure_usable_format(&mut self, cx: &mut Context<Self>) {
        if self.running || self.format_blocker(&self.settings.format.clone()).is_none() {
            return;
        }
        let preferred = ["mp4", "mp3", "png", "gif"];
        let next = preferred
            .into_iter()
            .chain(crate::settings::VIDEO_FORMATS.iter().copied())
            .chain(crate::settings::AUDIO_FORMATS.iter().copied())
            .chain(crate::settings::IMAGE_FORMATS.iter().copied())
            .find(|f| self.format_blocker(f).is_none());
        if let Some(f) = next {
            let old = self.settings.format.to_uppercase();
            self.switch_format(f, cx);
            self.info(format!(
                "{old} 不适用于当前文件，已改为 {}",
                f.to_uppercase()
            ));
        }
    }
    /// Switch the output container. When the other fields currently fail validation,
    /// only the fields that `set_format` resets are rewritten, so unsaved edits survive.
    fn switch_format(&mut self, format: &str, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        match self.read_settings(cx) {
            Ok(mut s) => {
                s.set_format(format);
                self.sync_settings(s, cx);
            }
            Err(_) => {
                let before = setting_fields(&self.settings);
                let mut s = self.settings.clone();
                s.set_format(format);
                for ((key, old, _), (_, new, _)) in before.into_iter().zip(setting_fields(&s)) {
                    if old != new && key != "preset_name" && key != "split_value" {
                        self.fields[key].update(cx, |e, cx| e.set(new, cx));
                    }
                }
                self.settings = s;
                cx.notify();
            }
        }
    }
    fn sync_settings(&mut self, settings: Settings, cx: &mut Context<Self>) {
        for (key, value, _) in setting_fields(&settings) {
            if key != "preset_name" && key != "split_value" {
                self.fields[key].update(cx, |e, cx| e.set(value, cx));
            }
        }
        self.settings = settings;
        cx.notify();
    }
    fn pick_asset(&mut self, key: &'static str, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择文件".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = prompt.await {
                if let Some(p) = paths.first() {
                    let p = p.to_string_lossy().into_owned();
                    let _ = this.update(cx, |this, cx| {
                        this.fields[key].update(cx, |e, cx| e.set(p, cx));
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }
    fn settings_panel(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.running;
        let selected = self.jobs.iter().find(|j| Some(j.id) == self.selected);
        let video = self.settings.video();
        let audio = self.settings.audio();
        let mut formats = div().flex().flex_col().gap(px(8.));
        for (title, group) in [
            ("视频", crate::settings::VIDEO_FORMATS),
            ("音频", crate::settings::AUDIO_FORMATS),
            ("图像", crate::settings::IMAGE_FORMATS),
        ] {
            let mut row = div().flex().items_center().flex_wrap().gap(px(6.)).child(
                div()
                    .w(px(32.))
                    .text_color(rgb(MUTED))
                    .text_size(px(11.))
                    .child(title),
            );
            for &f in group {
                let blocker = self.format_blocker(f);
                let mut el = chip(
                    format!("fmt-{f}"),
                    f.to_uppercase(),
                    self.settings.format == f,
                    busy || blocker.is_some(),
                )
                .on_click_if(
                    !busy && blocker.is_none(),
                    cx.listener(move |this, _, _, cx| this.switch_format(f, cx)),
                );
                if let Some(reason) = blocker {
                    el = el.tooltip(move |_, cx| cx.new(|_| Hint(reason)).into());
                }
                row = row.child(el);
            }
            formats = formats.child(row);
        }
        let mut tabs = div()
            .flex()
            .gap(px(22.))
            .border_b_1()
            .border_color(rgb(LINE));
        for (i, title) in [
            "输出",
            "视频编码",
            "音频编码",
            "画面与声音",
            "字幕与水印",
            "其他 / 参数",
        ]
        .into_iter()
        .enumerate()
        {
            let active = self.settings_tab == i as u8;
            tabs = tabs.child(
                div()
                    .id(("tab", i))
                    .pt(px(4.))
                    .pb(px(10.))
                    .mb(px(-1.))
                    .border_b_2()
                    .border_color(rgb(if active { ACCENT } else { SURFACE }))
                    .text_size(px(13.))
                    .text_color(rgb(if active { INK } else { TEXT_2 }))
                    .when(active, |s| s.font_weight(FontWeight::MEDIUM))
                    .cursor_pointer()
                    .when(!active, |s| s.hover(|s| s.text_color(rgb(INK))))
                    .child(title)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.settings_tab = i as u8;
                        cx.notify();
                    })),
            );
        }
        let mut page = div().flex().flex_col().gap(px(20.));
        match self.settings_tab {
            0 => {
                let mut operations = div().flex().flex_wrap().gap(px(6.));
                for (i, title) in [
                    "格式转换",
                    "顺序拼接",
                    "音视频混流",
                    "音频混音",
                    "按时长分割",
                    "等份分割",
                ]
                .into_iter()
                .enumerate()
                {
                    operations = operations.child(
                        chip(format!("op-{i}"), title, self.operation == i as u8, busy).on_click(
                            cx.listener(move |this, _, _, cx| {
                                if !this.running {
                                    this.operation = i as u8;
                                    this.ensure_usable_format(cx);
                                    cx.notify();
                                }
                            }),
                        ),
                    );
                }
                page = page.child(section("任务类型", operations));
                if self.operation >= 4 {
                    page = page.child(self.field(
                        "split_value",
                        if self.operation == 4 {
                            "每段时长 · 秒 / 时:分:秒"
                        } else {
                            "分割份数"
                        },
                    ));
                }
                if (1..=3).contains(&self.operation) {
                    page = page.child(div().text_size(px(11.)).text_color(rgb(MUTED)).child(
                        match self.operation {
                            1 => "按队列顺序拼接，自动统一画面和采样率；缺少音轨的视频补静音。",
                            2 => {
                                "第一项提供画面，后续文件提供音轨；替换原音轨，以最短输入时长结束。"
                            }
                            _ => "将各文件第一条音轨混音，按最长输入时长输出。请选择音频容器。",
                        },
                    ));
                }
                let skipped = self.skipped_jobs();
                let current_blocker = self.format_blocker(&self.settings.format);
                if let Some(reason) = current_blocker {
                    formats = formats.child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(ERR))
                            .child(format!("当前格式不可用：{reason}。请另选一个格式。")),
                    );
                } else if !skipped.is_empty() {
                    formats = formats.child(div().text_size(px(11.)).text_color(rgb(ERR)).child(
                        format!(
                            "队列里有 {} 个文件不能转成 {}（{}），开始后会跳过它们。",
                            skipped.len(),
                            self.settings.format.to_uppercase(),
                            skipped[0].1
                        ),
                    ));
                }
                page = page.child(section("输出格式", formats));
                if video && self.operation == 0 {
                    let copying = ["video_codec", "audio_codec"]
                        .iter()
                        .all(|k| self.fields[k].read(cx).content.as_str() == "copy");
                    let mut modes = div().flex().flex_wrap().gap(px(6.));
                    for (codec, label) in [
                        ("auto", "重新编码"),
                        ("copy", "只换容器 · 不重新编码，最快且画质不变"),
                    ] {
                        let active = copying == (codec == "copy");
                        modes = modes.child(
                            chip(format!("mode-{codec}"), label, active, busy).on_click_if(
                                !busy && !active,
                                cx.listener(move |this, _, _, cx| {
                                    for key in ["video_codec", "audio_codec"] {
                                        this.fields[key]
                                            .update(cx, |e, cx| e.set(codec.into(), cx));
                                    }
                                    cx.notify();
                                }),
                            ),
                        );
                    }
                    page = page.child(section("转换方式", modes));
                }
                if self.settings.image() {
                    let mut quality = div().flex().gap(px(6.));
                    for (i, label) in ["较小文件", "均衡", "高质量"].into_iter().enumerate()
                    {
                        quality = quality.child(
                            chip(
                                format!("quality-{i}"),
                                label,
                                self.settings.quality == i as u8,
                                busy,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if !this.running {
                                        this.settings.quality = i as u8;
                                        cx.notify();
                                    }
                                },
                            )),
                        );
                    }
                    page = page.child(section("图像质量", quality));
                }
                if !audio {
                    page = page.child(section(
                        "自定义分辨率",
                        self.field_row(&[
                            ("width", "宽度 · px，留空自动"),
                            ("height", "高度 · px，留空自动"),
                        ]),
                    ));
                    let mut sizes = div().flex().flex_wrap().gap(px(6.));
                    let portrait = selected.is_some_and(|j| j.info.height > j.info.width);
                    for (w, h, label) in [
                        ("", "", "源尺寸"),
                        ("1920", "1080", "1080p"),
                        ("1280", "720", "720p"),
                        ("3840", "2160", "4K"),
                    ] {
                        // Phone clips stay upright instead of getting wide black bars.
                        let (w, h) = if portrait { (h, w) } else { (w, h) };
                        sizes = sizes.child(
                            chip(format!("size-{label}"), label, false, busy).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    if !this.running {
                                        this.fields["width"]
                                            .update(cx, |e, cx| e.set(w.into(), cx));
                                        this.fields["height"]
                                            .update(cx, |e, cx| e.set(h.into(), cx));
                                        cx.notify();
                                    }
                                }),
                            ),
                        );
                    }
                    page = page.child(sizes);
                    if let Some(j) = selected
                        && crate::encoder::trims_odd_edge(&self.settings, &j.info)
                    {
                        page = page.child(note(format!(
                            "源画面 {} × {} 有奇数边长，这种编码只支持偶数，会裁掉最边上 1 个像素。",
                            j.info.width, j.info.height
                        )));
                    }
                    let mut scaling = div().flex().gap(px(6.));
                    for (value, label) in [
                        ("fit", "等比留边"),
                        ("fill", "等比裁满"),
                        ("stretch", "拉伸到指定尺寸"),
                    ] {
                        scaling = scaling.child(
                            chip(
                                format!("scale-{value}"),
                                label,
                                self.settings.scale_mode == value,
                                busy,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if !this.running {
                                        this.settings.scale_mode = value.into();
                                        cx.notify();
                                    }
                                },
                            )),
                        );
                    }
                    page = page.child(section("画面适配", scaling));
                }
                page = page.child(self.field_row(&[
                    ("start", "选段开始 · 秒 / 时:分:秒"),
                    ("end", "选段结束 · 留空到结尾"),
                    ("volume", "音量 · %"),
                ]));
                let mut speed = div().flex().flex_wrap().gap(px(6.));
                for rate in [0.25_f64, 0.5, 0.75, 1., 1.25, 1.5, 2., 4.] {
                    speed = speed.child(
                        chip(
                            format!("speed-{rate}"),
                            format!("{rate}×"),
                            self.settings.speed == rate,
                            busy,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.running {
                                this.settings.speed = rate;
                                cx.notify();
                            }
                        })),
                    );
                }
                page = page.child(section("播放速度 · 音调保持", speed));
                let mut parallel = div().flex().flex_wrap().gap(px(6.));
                for n in [1_u8, 2, 4, 8] {
                    parallel = parallel.child(
                        chip(
                            format!("parallel-{n}"),
                            format!("{n} 个"),
                            self.settings.parallel == n,
                            busy,
                        )
                        .on_click_if(
                            !busy,
                            cx.listener(move |this, _, _, cx| {
                                this.settings.parallel = n;
                                cx.notify();
                            }),
                        ),
                    );
                }
                page = page.child(self.field(
                    "name_suffix",
                    "文件名后缀 · 例如 converted 得到 原名_converted",
                ));
                page = page.child(section("同时处理的文件数", parallel));
                page = page.child(note(
                    "视频一次 1 个通常就能用满处理器；批量转音频或图片时调高更快。",
                ));
            }
            1 => {
                if video {
                    page = page.child(self.field("video_codec", "视频编码器"));
                    page = page.child(self.choices(
                        "video_codec",
                        &[
                            ("auto", "自动"),
                            ("copy", "流复制"),
                            ("libx264", "H.264"),
                            ("libx265", "H.265 / HEVC"),
                            ("libvpx-vp9", "VP9"),
                            ("libaom-av1", "AV1 / AOM"),
                            ("libsvtav1", "AV1 / SVT"),
                            ("h264_nvenc", "H.264 NVIDIA"),
                            ("hevc_nvenc", "HEVC NVIDIA"),
                            ("h264_qsv", "H.264 Intel"),
                            ("hevc_qsv", "HEVC Intel"),
                            ("h264_amf", "H.264 AMD"),
                            ("hevc_amf", "HEVC AMD"),
                        ],
                        cx,
                    ));
                    page = page.child(self.choices(
                        "video_rate_mode",
                        &[
                            ("crf", "质量 CRF / CQ"),
                            ("abr", "目标码率"),
                            ("cbr", "恒定码率 CBR"),
                            ("size", "目标大小"),
                        ],
                        cx,
                    ));
                    let rate_mode = self.fields["video_rate_mode"].read(cx).content.to_string();
                    if rate_mode == "crf" {
                        page = page.child(self.field_row(&[
                            ("crf", "CRF / CQ · 越小质量越高"),
                            ("frame_rate", "帧率 · 留空使用源值"),
                        ]));
                    } else if rate_mode == "size" {
                        page = page.child(self.field_row(&[
                            ("target_size", "每个文件不超过 · MB"),
                            ("frame_rate", "帧率 · 留空使用源值"),
                        ]));
                        page = page.child(self.choices(
                            "target_size",
                            &[
                                ("10", "10 MB"),
                                ("25", "25 MB"),
                                ("50", "50 MB"),
                                ("100", "100 MB"),
                            ],
                            cx,
                        ));
                        page = page.child(note(self.size_estimate(selected, cx)));
                    } else {
                        page = page.child(self.field_row(&[
                            ("video_bitrate", "目标视频码率 · kb/s"),
                            ("frame_rate", "帧率 · 留空使用源值"),
                        ]));
                    }
                    if rate_mode == "cbr" {
                        page = page.child(self.field("buffer_size", "码率缓冲区 · kb，可选"));
                    } else if rate_mode == "abr" {
                        page = page.child(self.field_row(&[
                            ("maxrate", "峰值码率 · kb/s，可选"),
                            ("buffer_size", "码率缓冲区 · kb，可选"),
                        ]));
                    }
                    if ["abr", "cbr"].contains(&rate_mode.as_str()) || self.settings.two_pass {
                        page = page.child(div().flex().child(self.flag(
                            "two-pass",
                            "两遍编码（目标码率）",
                            self.settings.two_pass,
                            |s| s.two_pass = !s.two_pass,
                            cx,
                        )));
                    }
                    page =
                        page.child(self.field_row(&[
                            ("preset", "编码速度预设"),
                            ("pixel_format", "像素格式"),
                        ]));
                    page = page.child(self.choices(
                        "preset",
                        &[
                            ("auto", "自动"),
                            ("ultrafast", "极速"),
                            ("veryfast", "很快"),
                            ("fast", "快速"),
                            ("medium", "均衡"),
                            ("slow", "慢速"),
                            ("veryslow", "很慢"),
                            ("p4", "NVENC P4"),
                            ("p7", "NVENC P7"),
                        ],
                        cx,
                    ));
                    page = page.child(self.field_row(&[
                        ("profile", "Profile · auto 自动"),
                        ("level", "Level · auto 自动"),
                    ]));
                    page = page.child(self.field_row(&[
                        ("gop", "关键帧间隔 · 帧"),
                        ("b_frames", "B 帧数 · 留空自动"),
                        ("threads", "编码线程 · 0 自动"),
                    ]));
                    page =
                        page.child(div().text_size(px(11.)).text_color(rgb(MUTED)).child(
                            "硬件编码需要驱动与设备支持；不支持的编码器会报错，不会自动回退。",
                        ));
                } else {
                    page = page.child(
                        div()
                            .text_color(rgb(MUTED))
                            .child("视频编码设置用于视频容器。"),
                    );
                }
            }
            2 => {
                if let Some(j) = selected.filter(|j| j.info.audio_tracks.len() > 1) {
                    let mut tracks = div().flex().flex_wrap().gap(px(6.));
                    for (i, label) in j.info.audio_tracks.iter().enumerate() {
                        let i = i as u32;
                        let active =
                            !self.settings.all_audio_streams && self.settings.audio_stream == i;
                        tracks = tracks.child(
                            chip(
                                format!("track-{i}"),
                                format!("{} · {label}", i + 1),
                                active,
                                busy,
                            )
                            .on_click_if(
                                !busy,
                                cx.listener(move |this, _, _, cx| {
                                    this.settings.audio_stream = i;
                                    this.settings.all_audio_streams = false;
                                    cx.notify();
                                }),
                            ),
                        );
                    }
                    page = page.child(section("使用哪条音轨", tracks));
                } else if self.settings.audio_stream > 0 {
                    page = page.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(note(format!(
                                "当前固定使用第 {} 条音轨，没有这条音轨的文件会转换失败。",
                                self.settings.audio_stream + 1
                            )))
                            .child(
                                chip("track-reset".into(), "改回第一条", false, busy).on_click_if(
                                    !busy,
                                    cx.listener(|this, _, _, cx| {
                                        this.settings.audio_stream = 0;
                                        cx.notify();
                                    }),
                                ),
                            ),
                    );
                }
                page = page.child(self.field("audio_codec", "音频编码器"));
                page = page.child(self.choices(
                    "audio_codec",
                    &[
                        ("auto", "自动"),
                        ("copy", "流复制"),
                        ("aac", "AAC"),
                        ("libmp3lame", "MP3"),
                        ("libopus", "Opus"),
                        ("libvorbis", "Vorbis"),
                        ("flac", "FLAC"),
                        ("alac", "ALAC"),
                        ("pcm_s16le", "PCM 16-bit"),
                        ("pcm_s24le", "PCM 24-bit"),
                        ("ac3", "AC-3"),
                    ],
                    cx,
                ));
                page = page.child(self.field_row(&[
                    ("bitrate", "自定义音频码率 · kb/s"),
                    ("audio_sample_rate", "采样率 · Hz，0 源值"),
                    ("audio_channels", "声道数 · 0 自动"),
                ]));
                page = page.child(self.choices(
                    "audio_sample_rate",
                    &[
                        ("0", "源采样率"),
                        ("16000", "16 kHz"),
                        ("44100", "44.1 kHz"),
                        ("48000", "48 kHz"),
                        ("96000", "96 kHz"),
                    ],
                    cx,
                ));
                page = page.child(self.choices(
                    "audio_channels",
                    &[
                        ("0", "源声道"),
                        ("1", "单声道"),
                        ("2", "立体声"),
                        ("6", "5.1 声道"),
                        ("8", "7.1 声道"),
                    ],
                    cx,
                ));
                page = page.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(8.))
                        .child(self.flag(
                            "mute",
                            "禁用音轨",
                            self.settings.disable_audio,
                            |s| s.disable_audio = !s.disable_audio,
                            cx,
                        ))
                        .child(self.flag(
                            "all-audio",
                            "保留全部音轨",
                            self.settings.all_audio_streams,
                            |s| s.all_audio_streams = !s.all_audio_streams,
                            cx,
                        )),
                );
            }
            3 => {
                if !audio {
                    let mut rotation = div().flex().flex_wrap().gap(px(6.));
                    for degrees in [0_u16, 90, 180, 270] {
                        rotation = rotation.child(
                            chip(
                                format!("rotation-{degrees}"),
                                format!("{degrees}°"),
                                self.settings.rotation == degrees,
                                busy,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if !this.running {
                                        this.settings.rotation = degrees;
                                        cx.notify();
                                    }
                                },
                            )),
                        );
                    }
                    page = page.child(section("旋转", rotation));
                    page = page.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(6.))
                            .child(self.flag(
                                "hflip",
                                "水平镜像",
                                self.settings.flip_horizontal,
                                |s| s.flip_horizontal = !s.flip_horizontal,
                                cx,
                            ))
                            .child(self.flag(
                                "vflip",
                                "垂直镜像",
                                self.settings.flip_vertical,
                                |s| s.flip_vertical = !s.flip_vertical,
                                cx,
                            ))
                            .child(self.flag(
                                "yadif",
                                "去隔行",
                                self.settings.deinterlace,
                                |s| s.deinterlace = !s.deinterlace,
                                cx,
                            ))
                            .child(self.flag(
                                "vdn",
                                "画面降噪",
                                self.settings.video_denoise,
                                |s| s.video_denoise = !s.video_denoise,
                                cx,
                            ))
                            .child(self.flag(
                                "sharp",
                                "锐化",
                                self.settings.sharpen,
                                |s| s.sharpen = !s.sharpen,
                                cx,
                            )),
                    );
                    page = page.child(section(
                        "裁切 · 先裁切再旋转缩放，宽高为 0 时关闭",
                        self.field_row(&[
                            ("crop_width", "裁切宽"),
                            ("crop_height", "裁切高"),
                            ("crop_x", "左上角 X"),
                            ("crop_y", "左上角 Y"),
                        ]),
                    ));
                    page = page.child(self.field_row(&[
                        ("brightness", "亮度 · -1–1"),
                        ("contrast", "对比度 · 0–3"),
                        ("saturation", "饱和度 · 0–3"),
                    ]));
                    page = page.child(self.field_row(&[
                        ("video_fade_in", "画面淡入 · 秒"),
                        ("video_fade_out", "画面淡出 · 秒"),
                    ]));
                }
                page = page.child(self.field_row(&[
                    ("audio_fade_in", "声音淡入 · 秒"),
                    ("audio_fade_out", "声音淡出 · 秒"),
                ]));
                page = page.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(self.flag(
                            "adn",
                            "音频降噪",
                            self.settings.audio_denoise,
                            |s| s.audio_denoise = !s.audio_denoise,
                            cx,
                        ))
                        .child(self.flag(
                            "norm",
                            "响度标准化",
                            self.settings.normalize_audio,
                            |s| s.normalize_audio = !s.normalize_audio,
                            cx,
                        ))
                        .child(self.flag(
                            "echo",
                            "回声",
                            self.settings.echo,
                            |s| s.echo = !s.echo,
                            cx,
                        ))
                        .child(self.flag(
                            "reverse",
                            "音画倒放 · 最多 10 分钟",
                            self.settings.reverse,
                            |s| s.reverse = !s.reverse,
                            cx,
                        )),
                );
            }
            4 => {
                let mut modes = div().flex().gap(px(6.));
                for (v, label) in [
                    ("none", "不保留字幕"),
                    ("copy", "封装字幕轨"),
                    ("burn", "烧录到画面"),
                ] {
                    modes = modes.child(
                        chip(
                            format!("sub-{v}"),
                            label,
                            self.settings.subtitle_mode == v,
                            busy,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.running {
                                this.settings.subtitle_mode = v.into();
                                cx.notify();
                            }
                        })),
                    );
                }
                page = page.child(section("字幕", modes));
                if self.settings.subtitle_mode == "copy" {
                    page = page.child(div().flex().child(self.flag(
                        "all-subs",
                        "保留全部内嵌字幕",
                        self.settings.all_subtitles,
                        |s| s.all_subtitles = !s.all_subtitles,
                        cx,
                    )));
                }
                if let Some(j) = selected.filter(|j| j.info.video) {
                    let subs = &j.info.subtitles;
                    page = page.child(note(if subs.is_empty() {
                        "选中的文件没有内嵌字幕。".into()
                    } else {
                        let list = subs.iter().enumerate().map(|(i, c)| format!("{i} · {c}"));
                        format!(
                            "选中文件的内嵌字幕：{}",
                            list.collect::<Vec<_>>().join("，")
                        )
                    }));
                }
                page = page.child(
                    div()
                        .flex()
                        .items_end()
                        .gap(px(8.))
                        .child(self.field("subtitle_path", "附加字幕文件 · 留空使用内嵌字幕"))
                        .child(button("pick-sub", "选择", false, busy).on_click(
                            cx.listener(|this, _, _, cx| this.pick_asset("subtitle_path", cx)),
                        )),
                );
                page = page.child(self.field_row(&[
                    ("subtitle_stream", "内嵌字幕流序号 · 从 0 开始"),
                    ("subtitle_encoding", "外部字幕字符编码 · auto 自动识别"),
                ]));
                page = page.child(self.field_row(&[
                    ("subtitle_font", "字体名称"),
                    ("subtitle_size", "字号"),
                    ("subtitle_color", "颜色 RGB"),
                    ("subtitle_outline", "描边"),
                ]));
                page = page.child(div().h(px(1.)).bg(rgb(LINE)));
                page = page.child(
                    div()
                        .flex()
                        .items_end()
                        .gap(px(8.))
                        .child(self.field("watermark_path", "水印文件 · 清空关闭水印"))
                        .child(button("pick-wm", "选择", false, busy).on_click(
                            cx.listener(|this, _, _, cx| this.pick_asset("watermark_path", cx)),
                        )),
                );
                page = page.child(self.field_row(&[
                    ("watermark_width", "水印宽度 · 0 原尺寸"),
                    ("watermark_opacity", "不透明度 · 0–1"),
                    ("watermark_margin", "边距 · px"),
                ]));
                page = page.child(self.choices(
                    "watermark_position",
                    &[
                        ("tl", "左上"),
                        ("tr", "右上"),
                        ("bl", "左下"),
                        ("br", "右下"),
                        ("center", "居中"),
                    ],
                    cx,
                ));
            }
            _ => {
                page =
                    page.child(section(
                        "我的预设",
                        div()
                            .flex()
                            .items_end()
                            .gap(px(8.))
                            .child(self.field("preset_name", "预设名称"))
                            .child(button("preset-save", "保存预设", false, busy).on_click(
                                cx.listener(|this, _, _, cx| this.preset_action(true, cx)),
                            ))
                            .child(button("preset-load", "载入预设", false, busy).on_click(
                                cx.listener(|this, _, _, cx| this.preset_action(false, cx)),
                            ))
                            .child(
                                button("preset-delete", "删除预设", false, busy).on_click_if(
                                    !busy,
                                    cx.listener(|this, _, _, cx| this.delete_preset(cx)),
                                ),
                            ),
                    ));
                if !self.presets.is_empty() {
                    let mut presets = div().flex().flex_wrap().gap(px(6.));
                    for name in &self.presets {
                        let name = name.clone();
                        presets = presets.child(
                            chip(format!("preset-{name}"), name.clone(), false, busy).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    if !this.running {
                                        this.fields["preset_name"]
                                            .update(cx, |e, cx| e.set(name.clone(), cx));
                                        this.preset_action(false, cx);
                                    }
                                }),
                            ),
                        );
                    }
                    page = page.child(presets);
                }
                page =
                    page.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(8.))
                            .child(
                                button(
                                    "pin-task",
                                    "固定选中任务参数",
                                    false,
                                    busy || self.operation != 0,
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.pin_selected(cx))),
                            )
                            .child(button("unpin-task", "解除固定", false, busy).on_click(
                                cx.listener(|this, _, _, cx| {
                                    if !this.running {
                                        if let Some(j) = this
                                            .jobs
                                            .iter_mut()
                                            .find(|j| Some(j.id) == this.selected)
                                        {
                                            j.settings = None;
                                            cx.notify();
                                        }
                                    }
                                }),
                            ))
                            .child(
                                button("load-task", "读取选中任务参数", false, busy).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        if !this.running {
                                            let s = this
                                                .jobs
                                                .iter()
                                                .find(|j| Some(j.id) == this.selected)
                                                .and_then(|j| j.settings.clone());
                                            if let Some(s) = s {
                                                this.sync_settings(s, cx);
                                            }
                                        }
                                    }),
                                ),
                            ),
                    );
                page = page.child(
                    self.field_row(&[("metadata_title", "标题"), ("metadata_author", "作者")]),
                );
                page = page.child(self.field("metadata_comment", "备注"));
                page = page.child(div().flex().child(self.flag(
                    "metadata",
                    "保留源元数据与章节",
                    self.settings.keep_metadata,
                    |s| s.keep_metadata = !s.keep_metadata,
                    cx,
                )));
                let save = button("save-settings", "保存当前设置", false, busy).on_click(
                    cx.listener(|this, _, _, cx| {
                        if this.running {
                            return;
                        }
                        match this.read_settings(cx).and_then(|s| {
                            save_settings(&s)?;
                            Ok(s)
                        }) {
                            Ok(s) => {
                                this.settings = s;
                                this.info("设置已保存");
                            }
                            Err(e) => this.fail(e.to_string()),
                        }
                        cx.notify();
                    }),
                );
                let reset = button("reset-settings", "恢复默认参数", false, busy).on_click(
                    cx.listener(|this, _, _, cx| {
                        if !this.running {
                            let mut s = Settings::default();
                            s.output_dir =
                                PathBuf::from(this.fields["output"].read(cx).content.as_str());
                            this.sync_settings(s, cx);
                        }
                    }),
                );
                page = page.child(div().flex().gap(px(8.)).child(save).child(reset));
                match self.parameter_preview(cx) {
                    Ok(command) => {
                        page = page.child(section(
                            "FFmpeg 参数预览",
                            div()
                                .p(px(14.))
                                .rounded(px(6.))
                                .bg(rgb(SUBTLE))
                                .text_size(px(11.))
                                .child(command),
                        ));
                        page = page.child(div().flex().child(
                            button("copy-command", "复制参数", false, false).on_click(cx.listener(
                                |this, _, _, cx| {
                                    if let Ok(command) = this.parameter_preview(cx) {
                                        cx.write_to_clipboard(ClipboardItem::new_string(command));
                                        this.info(format!(
                                            "已复制 FFmpeg 参数（{} 引号格式）",
                                            crate::encoder::PREVIEW_SHELL
                                        ));
                                        cx.notify();
                                    }
                                },
                            )),
                        ));
                    }
                    Err(e) => {
                        page = page.child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(ERR))
                                .child(e.to_string()),
                        );
                    }
                }
            }
        }
        let scope = match selected {
            Some(j) if j.settings.is_some() => "选中任务已固定参数，这里的修改不影响它",
            _ if (1..=3).contains(&self.operation) => "组合任务：按队列顺序处理所有未完成文件",
            _ => "应用于队列中所有未固定参数的任务",
        };
        let mut header = div()
            .px(px(30.))
            .pt(px(22.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .gap(px(16.))
                    .child(
                        div()
                            .text_size(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("输出设置"),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child(scope),
                    ),
            );
        header = header.child(match selected {
            Some(j) => {
                let mut facts = vec![extension(&j.path)];
                if j.info.duration > 0. {
                    facts.push(time(j.info.duration));
                }
                if j.info.width > 0 && j.info.height > 0 {
                    facts.push(format!("{} × {}", j.info.width, j.info.height));
                }
                facts.push(bytes(j.info.size));
                div()
                    .px(px(14.))
                    .py(px(10.))
                    .rounded(px(8.))
                    .bg(rgb(SUBTLE))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(16.))
                            .text_color(rgb(MUTED))
                            .child(icon(&j.path)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(j.name()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child(facts.join("  ·  ")),
                    )
            }
            None => div()
                .px(px(14.))
                .py(px(10.))
                .rounded(px(8.))
                .bg(rgb(SUBTLE))
                .text_size(px(12.))
                .text_color(rgb(TEXT_2))
                .child("还没有文件。先在左侧添加媒体，再选择输出参数。"),
        });
        if self.tools.is_none() {
            header = header.child(
                div()
                    .px(px(14.))
                    .py(px(10.))
                    .rounded(px(8.))
                    .bg(rgb(ERR_SOFT))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.))
                            .text_color(rgb(ERR))
                            .child("还没找到 FFmpeg，暂时不能转换。装好后点「重新检测」，或直接选择它所在的文件夹。"),
                    )
                    .child(button("tools-pick", "选择文件夹…", false, false).on_click(
                        cx.listener(|this, _, _, cx| this.locate_tools(cx)),
                    ))
                    .child(button("tools-retry", "重新检测", false, false).on_click(
                        cx.listener(|this, _, _, cx| match discover_tools() {
                            Some(tools) => this.use_tools(tools, cx),
                            None => {
                                this.fail("仍然没有找到 ffmpeg 和 ffprobe");
                                cx.notify();
                            }
                        }),
                    )),
            );
        }
        if let Some(j) = selected.filter(|j| matches!(j.state, State::Failed | State::Skipped)) {
            let skipped = j.state == State::Skipped;
            let error = j.error.clone();
            header = header.child(
                div()
                    .id("job-error")
                    .max_h(px(96.))
                    .overflow_y_scroll()
                    .px(px(14.))
                    .py(px(10.))
                    .rounded(px(8.))
                    .bg(rgb(if skipped { SUBTLE } else { ERR_SOFT }))
                    .text_size(px(11.))
                    .text_color(rgb(if skipped { TEXT_2 } else { ERR }))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .mb(px(4.))
                            .flex()
                            .justify_between()
                            .child(if skipped {
                                "这个文件被跳过了"
                            } else {
                                "这个任务处理失败"
                            })
                            .child(
                                div()
                                    .id("copy-error")
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(rgb(INK)))
                                    .child("复制原因")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            error.clone(),
                                        ));
                                        this.info("已复制失败原因");
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(j.error.clone()),
            );
        }
        header = header.child(tabs);
        let content = div()
            .id(("settings-scroll", self.settings_tab as usize))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(30.))
            .pt(px(20.))
            .pb(px(24.))
            .flex()
            .flex_col()
            .gap(px(22.))
            .child(page);
        let ready = self.jobs.iter().filter(|j| j.state != State::Done).count();
        let beside = self.settings.output_beside;
        let can_start = !self.running && !self.importing && ready > 0;
        let status = if self.message.is_empty() {
            if ready == 0 && self.jobs.is_empty() {
                "队列为空".to_string()
            } else {
                format!("{ready} 个待转换文件")
            }
        } else {
            self.message.clone()
        };
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(rgb(SURFACE))
            .flex()
            .flex_col()
            .child(header)
            .child(content)
            .child(
                div()
                    .px(px(30.))
                    .pt(px(14.))
                    .pb(px(16.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(PANEL))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .w(px(64.))
                                    .flex_shrink_0()
                                    .text_size(px(11.))
                                    .text_color(rgb(MUTED))
                                    .child("输出位置"),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(self.fields["output"].clone())
                                    .when(busy || beside, |el| {
                                        el.opacity(0.5)
                                            .occlude()
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation()
                                            })
                                    }),
                            )
                            .child(
                                chip(
                                    "beside".into(),
                                    format!("{}  放在源文件旁", if beside { "✓" } else { "○" }),
                                    beside,
                                    busy,
                                )
                                .h(px(36.))
                                .on_click_if(
                                    !busy,
                                    cx.listener(|this, _, _, cx| {
                                        this.settings.output_beside = !this.settings.output_beside;
                                        cx.notify();
                                    }),
                                ),
                            )
                            .child(
                                button("browse", "选择…", false, busy || beside).on_click_if(
                                    !busy && !beside,
                                    cx.listener(|this, _, _, cx| this.pick(true, true, cx)),
                                ),
                            )
                            .child(
                                button("open", "打开 ↗", false, false)
                                    .on_click(cx.listener(|this, _, _, cx| this.open_output(cx))),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(16.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(7.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(12.))
                                            .text_size(px(12.))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_color(rgb(if self.message_error {
                                                        ERR
                                                    } else {
                                                        MUTED
                                                    }))
                                                    .child(status),
                                            )
                                            .child(
                                                div().flex_shrink_0().text_color(rgb(MUTED)).child(
                                                    match self.remaining() {
                                                        Some(left) => format!(
                                                            "{:.0}% · 约剩 {}",
                                                            self.progress() * 100.,
                                                            span(left)
                                                        ),
                                                        None => format!(
                                                            "{:.0}%",
                                                            self.progress() * 100.
                                                        ),
                                                    },
                                                ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .h(px(4.))
                                            .rounded_full()
                                            .overflow_hidden()
                                            .bg(rgb(LINE))
                                            .child(
                                                div()
                                                    .h_full()
                                                    .w(relative(self.progress()))
                                                    .bg(rgb(ACCENT)),
                                            ),
                                    )
                                    .child(div().text_size(px(11.)).text_color(rgb(MUTED)).child(
                                        if self.running {
                                            "正在本机处理，可随时停止"
                                        } else {
                                            "保留源文件，自动避免覆盖，文件不会上传"
                                        },
                                    )),
                            )
                            .child(button("stop", "停止", false, !self.running).on_click_if(
                                self.running,
                                cx.listener(|this, _, _, cx| {
                                    if this.running {
                                        this.cancel.store(true, Ordering::Relaxed);
                                        this.info("正在停止…");
                                        cx.notify();
                                    }
                                }),
                            ))
                            .child(
                                button(
                                    "start",
                                    if self.running {
                                        "处理中…"
                                    } else {
                                        "开始转换  →"
                                    },
                                    true,
                                    !can_start,
                                )
                                .w(px(140.))
                                .on_click_if(
                                    can_start,
                                    cx.listener(|this, _, _, cx| this.begin(cx)),
                                ),
                            ),
                    ),
            )
    }
    fn parameter_preview(&self, cx: &App) -> anyhow::Result<String> {
        let s = self.read_settings(cx)?;
        let selected = self.jobs.iter().find(|j| Some(j.id) == self.selected);
        let placeholder = PathBuf::from("input.mp4");
        let input = selected.map(|j| j.path.as_path()).unwrap_or(&placeholder);
        let output = s.output_dir.join(format!("output.{}", s.format));
        let build = |pass| -> anyhow::Result<Vec<std::ffi::OsString>> {
            if (1..=3).contains(&self.operation) {
                let jobs = self
                    .jobs
                    .iter()
                    .filter(|j| j.state != State::Done)
                    .collect::<Vec<_>>();
                let paths = jobs.iter().map(|j| j.path.clone()).collect::<Vec<_>>();
                let infos = jobs.iter().map(|j| j.info.clone()).collect::<Vec<_>>();
                crate::encoder::build_group(
                    &paths,
                    &infos,
                    match self.operation {
                        1 => crate::encoder::Group::Join,
                        2 => crate::encoder::Group::Mux,
                        _ => crate::encoder::Group::Mix,
                    },
                    &output,
                    &s,
                    pass,
                    Some(Path::new("pass")),
                )
            } else {
                crate::encoder::build(
                    input,
                    &output,
                    &s,
                    selected.map(|j| &j.info),
                    pass,
                    Some(Path::new("pass")),
                )
            }
        };
        if self.operation >= 4 {
            return Ok("分割会按各片段的起止时间分别编码；参数基于当前视频/音频设置。".into());
        }
        if s.two_pass && s.video() {
            Ok(format!(
                "第一遍（临时工作目录）\nffmpeg {}\n\n第二遍\nffmpeg {}",
                crate::encoder::preview(&build(Some(1))?),
                crate::encoder::preview(&build(Some(2))?)
            ))
        } else {
            Ok(format!("ffmpeg {}", crate::encoder::preview(&build(None)?)))
        }
    }
}
impl Render for Workbench {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = (&self.poll, &self.subscriptions);
        div()
            .size_full()
            .flex()
            .bg(rgb(BG))
            .text_color(rgb(INK))
            .text_size(px(13.))
            .font_family(if cfg!(windows) {
                "Microsoft YaHei UI"
            } else {
                "sans-serif"
            })
            .child(self.rail(cx))
            .child(self.queue(cx))
            .child(self.settings_panel(cx))
    }
}
/// Attach a click handler only while the control is enabled, so a control that looks
/// disabled can never fire its action.
trait ClickIf {
    fn on_click_if(
        self,
        enabled: bool,
        listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self;
}
impl ClickIf for Stateful<Div> {
    fn on_click_if(
        self,
        enabled: bool,
        listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        if enabled {
            self.on_click(listener)
        } else {
            self
        }
    }
}
fn button(id: &'static str, label: &str, primary: bool, disabled: bool) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(36.))
        .px(px(14.))
        .flex_shrink_0()
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(12.))
        .bg(rgb(if primary { ACCENT } else { SURFACE }))
        .text_color(rgb(if primary { ON_ACCENT } else { INK }))
        .border_1()
        .border_color(rgb(if primary { ACCENT } else { LINE }))
        .when(disabled, |s| s.opacity(0.38))
        .when(!disabled, |s| {
            s.cursor_pointer().hover(|s| {
                if primary {
                    s.bg(rgb(ACCENT_HOVER)).border_color(rgb(ACCENT_HOVER))
                } else {
                    s.bg(rgb(HOVER))
                }
            })
        })
        .child(label.to_string())
}
fn chip(id: String, label: impl Into<String>, active: bool, disabled: bool) -> Stateful<Div> {
    div()
        .id(SharedString::from(id))
        .h(px(32.))
        .min_w(px(53.))
        .px(px(12.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.))
        .text_size(px(11.))
        .bg(rgb(if active { ACCENT } else { 0xf7f7f7 }))
        .text_color(rgb(if active { ON_ACCENT } else { TEXT_2 }))
        .border_1()
        .border_color(rgb(if active { ACCENT } else { 0xf0f0f0 }))
        .when(disabled, |s| s.opacity(0.5))
        .when(!disabled, |s| {
            s.cursor_pointer().hover(|s| s.border_color(rgb(0xa0a0a0)))
        })
        .child(label.into())
}
fn text_button(id: &'static str, label: &str, disabled: bool) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(30.))
        .px(px(8.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(11.))
        .text_color(rgb(MUTED))
        .when(disabled, |s| s.opacity(0.35))
        .when(!disabled, |s| {
            s.cursor_pointer()
                .hover(|s| s.bg(rgb(HOVER)).text_color(rgb(INK)))
        })
        .child(label.to_string())
}
fn note(text: impl Into<String>) -> Div {
    div()
        .text_size(px(11.))
        .text_color(rgb(MUTED))
        .child(text.into())
}
fn section(title: &str, content: Div) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .child(title.to_string()),
        )
        .child(content)
}
/// What a queued file actually contains, from ffprobe plus the extension for images.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Source {
    Video,
    Audio,
    Image,
    AnimatedImage,
    Unknown,
}
fn source(path: &Path, info: &MediaInfo) -> Source {
    if kind(path) == 3 {
        // A still image probes as one frame with no (or a 0.04 s) duration.
        if info.duration > 0.1 {
            Source::AnimatedImage
        } else {
            Source::Image
        }
    } else if info.video {
        Source::Video
    } else if info.audio {
        Source::Audio
    } else {
        Source::Unknown
    }
}
fn is_video_format(f: &str) -> bool {
    crate::settings::VIDEO_FORMATS.contains(&f)
}
fn is_audio_format(f: &str) -> bool {
    crate::settings::AUDIO_FORMATS.contains(&f)
}
/// Why one file cannot be converted to `format`, or `None` when it can.
fn convert_blocker(src: Source, info: &MediaInfo, format: &str) -> Option<&'static str> {
    let video = is_video_format(format);
    let audio = is_audio_format(format);
    match src {
        Source::Video if audio && !info.audio => Some("视频没有音轨，不能转成音频"),
        Source::Video if !video && !audio && format != "gif" => {
            Some("视频不能转成静态图片，动图请选 GIF")
        }
        Source::Audio if !audio => Some("音频没有画面，只能转成音频格式"),
        Source::Image if video || audio => Some("静态图片只能转成图像格式"),
        Source::AnimatedImage if audio => Some("动图没有声音，不能转成音频"),
        _ => None,
    }
}
/// Why a whole operation cannot produce `format`, ignoring individual files.
fn operation_blocker(operation: u8, format: &str) -> Option<&'static str> {
    let video = is_video_format(format);
    let audio = is_audio_format(format);
    match operation {
        1 if !video && !audio => Some("拼接只能输出视频或音频格式"),
        2 if !video => Some("音视频混流只能输出视频格式"),
        3 if !audio => Some("音频混音只能输出音频格式"),
        4 | 5 if !video && !audio => Some("分割只能输出视频或音频格式"),
        _ => None,
    }
}
/// For combined operations every input is used together, so one bad input blocks the format.
fn group_input_blocker(
    operation: u8,
    info: &MediaInfo,
    index: usize,
    format: &str,
) -> Option<&'static str> {
    match operation {
        1 if is_video_format(format) && !info.video => Some("视频拼接的每个文件都要有画面"),
        1 if is_audio_format(format) && !info.audio => Some("音频拼接的每个文件都要有音轨"),
        2 if index == 0 && !info.video => Some("混流的第一个文件要提供画面"),
        2 if index > 0 && !info.audio => Some("混流的后续文件要提供音轨"),
        3 if !info.audio => Some("混音的每个文件都要有音轨"),
        _ => None,
    }
}
fn extension(p: &Path) -> String {
    p.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_uppercase()
}
fn kind(p: &Path) -> usize {
    let e = extension(p).to_lowercase();
    if core::AUDIO_EXTENSIONS.contains(&e.as_str()) {
        2
    } else if core::IMAGE_EXTENSIONS.contains(&e.as_str()) {
        3
    } else {
        1
    }
}
fn icon(p: &Path) -> &'static str {
    match kind(p) {
        2 => "♫",
        3 => "▧",
        _ => "▷",
    }
}
fn bytes(n: u64) -> String {
    if n > 1024 * 1024 * 1024 {
        format!("{:.1} GB", n as f64 / 1073741824.)
    } else if n > 1024 * 1024 {
        format!("{:.1} MB", n as f64 / 1048576.)
    } else {
        format!("{} KB", n / 1024)
    }
}
fn time(s: f64) -> String {
    let s = s.max(0.) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}
/// A duration in words, e.g. `2 分 10 秒`.
fn span(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds} 秒"),
        60..3600 => format!("{} 分 {} 秒", seconds / 60, seconds % 60),
        _ => format!("{} 小时 {} 分", seconds / 3600, seconds / 60 % 60),
    }
}
/// Overall progress of (duration, progress) pairs. A long file counts for more than a short one,
/// otherwise a few clips would push the bar to 80% before the film has started.
fn weighted_progress(files: impl Iterator<Item = (f64, f32)>) -> f32 {
    let (mut done, mut total) = (0., 0.);
    for (duration, progress) in files {
        let weight = duration.max(1.);
        done += weight * progress as f64;
        total += weight;
    }
    if total > 0. {
        (done / total) as f32
    } else {
        0.
    }
}
/// Seconds left at the average speed so far; nothing until there is enough to go by.
fn remaining(elapsed: f32, progress: f32) -> Option<u64> {
    (elapsed >= 2. && (0.02..1.).contains(&progress))
        .then(|| (elapsed / progress * (1. - progress)).ceil() as u64)
}
fn tools_folder_path() -> PathBuf {
    settings_path().with_file_name("ffmpeg-folder.txt")
}
/// The folder the user picked earlier, otherwise the usual places.
fn discover_tools() -> Option<Tools> {
    std::fs::read_to_string(tools_folder_path())
        .ok()
        .and_then(|folder| Tools::in_folder(Path::new(folder.trim())))
        .or_else(Tools::discover)
}
fn settings_path() -> PathBuf {
    if let Some(root) = std::env::var_os("FW_CONFIG_DIR") {
        return PathBuf::from(root).join("settings.json");
    }
    std::env::var_os(if cfg!(windows) {
        "LOCALAPPDATA"
    } else {
        "XDG_CONFIG_HOME"
    })
    .map(PathBuf::from)
    .unwrap_or_else(|| {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".config")
    })
    .join("format-workbench/settings.json")
}
/// Reads the settings file. A missing file gives defaults silently; an unreadable or invalid
/// file is copied aside first, so the defaults that replace it can never overwrite the only copy.
/// The returned message, if any, tells the user what happened.
fn load_settings() -> (Settings, Option<String>) {
    load_settings_from(&settings_path())
}
fn load_settings_from(path: &Path) -> (Settings, Option<String>) {
    let error = match std::fs::read(path) {
        Ok(bytes) => match parse_settings(&bytes) {
            Ok(s) => return (s, None),
            Err(e) => e,
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Settings::default(), None),
        Err(e) => e.to_string(),
    };
    let message = match backup_settings(path) {
        Ok(backup) => format!(
            "设置文件已备份为 {}，本次使用默认设置。原因：{error}",
            backup.file_name().unwrap_or_default().to_string_lossy()
        ),
        Err(e) => format!(
            "设置文件无法使用且备份失败，保存前请先手动备份 {}。原因：{error}；{e}",
            path.display()
        ),
    };
    (Settings::default(), Some(message))
}
fn parse_settings(bytes: &[u8]) -> Result<Settings, String> {
    let s: Settings = serde_json::from_slice(bytes).map_err(|e| format!("格式错误：{e}"))?;
    s.validate().map_err(|e| format!("校验失败：{e}"))?;
    Ok(s)
}
/// Copies `settings.json` to the first free `settings.json.bak`, `settings.json.bak.1`, ...
/// A backup that already holds the same bytes is reused, so the same broken file is kept once.
fn backup_settings(path: &Path) -> anyhow::Result<PathBuf> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let current = std::fs::read(path)?;
    for i in 0..100 {
        let backup = path.with_file_name(if i == 0 {
            format!("{name}.bak")
        } else {
            format!("{name}.bak.{i}")
        });
        if backup.exists() {
            if std::fs::read(&backup).is_ok_and(|b| b == current) {
                return Ok(backup);
            }
            continue;
        }
        std::fs::write(&backup, &current)?;
        return Ok(backup);
    }
    anyhow::bail!("备份文件已满 100 个")
}
fn save_settings(s: &Settings) -> anyhow::Result<()> {
    save_settings_to(&settings_path(), s)
}
fn save_settings_to(path: &Path, s: &Settings) -> anyhow::Result<()> {
    std::fs::create_dir_all(path.parent().unwrap())?;
    // Never replace a file we could not read back: keep a copy of it first.
    if let Ok(bytes) = std::fs::read(path)
        && parse_settings(&bytes).is_err()
    {
        backup_settings(path)
            .map_err(|e| anyhow::anyhow!("原设置文件无法读取，且备份失败：{e}"))?;
    }
    std::fs::write(path, serde_json::to_vec_pretty(s)?)?;
    Ok(())
}
fn preset_path(name: &str) -> anyhow::Result<PathBuf> {
    let upper = name.to_uppercase();
    let reserved = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    anyhow::ensure!(
        !name.is_empty()
            && name.chars().count() <= 64
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || c == ' ' || c == '_' || c == '-')
            && !reserved.contains(&upper.as_str()),
        "预设名称限 1–64 个文字、数字、空格、短横线或下划线"
    );
    Ok(settings_path()
        .parent()
        .unwrap()
        .join("presets")
        .join(format!("{name}.json")))
}
fn preset_names() -> Vec<String> {
    let dir = settings_path().parent().unwrap().join("presets");
    let mut names = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().is_some_and(|v| v == "json") {
                p.file_stem().map(|v| v.to_string_lossy().into_owned())
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    names.sort();
    names
}
pub fn self_test() -> anyhow::Result<()> {
    crate::validation::run()
}

fn parse_crf(value: &str, previous: u8, required: bool) -> anyhow::Result<u8> {
    if !required {
        return Ok(previous);
    }
    value
        .trim()
        .parse::<u32>()
        .map_err(|_| anyhow::anyhow!("CRF/CQ 必须填写整数"))?
        .try_into()
        .map_err(|_| anyhow::anyhow!("CRF/CQ 超出范围"))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fw-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[::core::prelude::v1::test]
    fn missing_settings_use_defaults_without_a_warning() {
        let dir = scratch("settings-missing");
        let (s, warning) = load_settings_from(&dir.join("settings.json"));
        assert!(warning.is_none());
        assert_eq!(s.format, Settings::default().format);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[::core::prelude::v1::test]
    fn broken_settings_are_backed_up_before_they_can_be_overwritten() {
        let dir = scratch("settings-broken");
        let path = dir.join("settings.json");
        std::fs::write(&path, b"{ not json").unwrap();
        let (_, warning) = load_settings_from(&path);
        assert!(warning.unwrap().contains("settings.json.bak"));
        assert_eq!(
            std::fs::read(dir.join("settings.json.bak")).unwrap(),
            b"{ not json"
        );
        // Seeing the same broken file again (next launch, or the first save) adds no copies.
        load_settings_from(&path);
        assert!(!dir.join("settings.json.bak.1").exists());
        // A second bad file gets its own backup instead of replacing the first one.
        std::fs::write(&path, b"{\"format\": 5}").unwrap();
        save_settings_to(&path, &Settings::default()).unwrap();
        assert_eq!(
            std::fs::read(dir.join("settings.json.bak")).unwrap(),
            b"{ not json"
        );
        assert_eq!(
            std::fs::read(dir.join("settings.json.bak.1")).unwrap(),
            b"{\"format\": 5}"
        );
        let (_, warning) = load_settings_from(&path);
        assert!(warning.is_none(), "saved settings must load cleanly");
        // A good file is overwritten without leaving more backups behind.
        save_settings_to(&path, &Settings::default()).unwrap();
        assert!(!dir.join("settings.json.bak.2").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
    #[::core::prelude::v1::test]
    fn preset_names_cannot_escape_config_directory() {
        for name in [
            "",
            "..",
            "../outside",
            "a/b",
            "a\\b",
            "CON",
            "nul",
            "COM1",
            "LPT9",
            "a:stream",
        ] {
            assert!(preset_path(name).is_err(), "{name}");
        }
        let p = preset_path("高清 HEVC-25fps").unwrap();
        assert_eq!(p.file_name().unwrap(), "高清 HEVC-25fps.json");
        assert_eq!(p.parent().unwrap().file_name().unwrap(), "presets");
    }

    #[::core::prelude::v1::test]
    fn output_formats_follow_the_input_type() {
        let video = MediaInfo {
            video: true,
            audio: true,
            duration: 3.,
            ..Default::default()
        };
        let silent = MediaInfo {
            video: true,
            duration: 3.,
            ..Default::default()
        };
        let audio = MediaInfo {
            audio: true,
            duration: 4.,
            ..Default::default()
        };
        let still = MediaInfo {
            video: true,
            ..Default::default()
        };
        let anim = MediaInfo {
            video: true,
            duration: 1.,
            ..Default::default()
        };
        let v = source(Path::new("a.mp4"), &video);
        assert_eq!(v, Source::Video);
        assert!(convert_blocker(v, &video, "mkv").is_none());
        assert!(convert_blocker(v, &video, "mp3").is_none());
        assert!(convert_blocker(v, &video, "gif").is_none());
        for f in ["png", "jpg", "webp", "bmp", "tiff", "avif"] {
            assert!(convert_blocker(v, &video, f).is_some(), "{f}");
        }
        let sv = source(Path::new("b.mov"), &silent);
        assert!(convert_blocker(sv, &silent, "mp3").is_some());
        let a = source(Path::new("c.wav"), &audio);
        assert_eq!(a, Source::Audio);
        assert!(convert_blocker(a, &audio, "flac").is_none());
        assert!(convert_blocker(a, &audio, "mp4").is_some());
        assert!(convert_blocker(a, &audio, "png").is_some());
        let i = source(Path::new("d.png"), &still);
        assert_eq!(i, Source::Image);
        assert!(convert_blocker(i, &still, "jpg").is_none());
        assert!(convert_blocker(i, &still, "mp4").is_some());
        assert!(convert_blocker(i, &still, "mp3").is_some());
        let g = source(Path::new("e.gif"), &anim);
        assert_eq!(g, Source::AnimatedImage);
        assert!(convert_blocker(g, &anim, "mp4").is_none());
        assert!(convert_blocker(g, &anim, "png").is_none());
        assert!(convert_blocker(g, &anim, "mp3").is_some());
        assert!(operation_blocker(2, "mp3").is_some());
        assert!(operation_blocker(3, "mp4").is_some());
        assert!(operation_blocker(1, "png").is_some());
        assert!(operation_blocker(4, "gif").is_some());
        assert!(operation_blocker(0, "png").is_none());
        assert!(group_input_blocker(2, &audio, 0, "mp4").is_some());
        assert!(group_input_blocker(2, &audio, 1, "mp4").is_none());
    }
    #[::core::prelude::v1::test]
    fn queue_kind_follows_the_extension() {
        for (name, expected) in [
            ("a.M2TS", 1),
            ("a.rmvb", 1),
            ("a.mka", 2),
            ("a.AMR", 2),
            ("a.jfif", 3),
        ] {
            assert_eq!(kind(Path::new(name)), expected, "{name}");
        }
    }
    #[::core::prelude::v1::test]
    fn remaining_time_needs_a_little_history() {
        let files = [(1., 1.), (1., 1.), (98., 0.)];
        assert!((weighted_progress(files.into_iter()) - 0.02).abs() < 1e-6);
        assert_eq!(weighted_progress(std::iter::empty()), 0.);
        assert_eq!(remaining(1., 0.5), None);
        assert_eq!(remaining(10., 0.01), None);
        assert_eq!(remaining(10., 1.), None);
        assert_eq!(remaining(30., 0.25), Some(90));
        assert_eq!(span(45), "45 秒");
        assert_eq!(span(130), "2 分 10 秒");
        assert_eq!(span(7500), "2 小时 5 分");
    }
    #[::core::prelude::v1::test]
    fn durations_show_hours_when_needed() {
        assert_eq!(time(65.), "01:05");
        assert_eq!(time(3725.), "1:02:05");
        assert_eq!(time(-1.), "00:00");
    }
    #[::core::prelude::v1::test]
    fn crf_is_required_only_for_quality_mode() {
        assert_eq!(parse_crf("", 23, false).unwrap(), 23);
        assert_eq!(parse_crf("not a number", 23, false).unwrap(), 23);
        assert_eq!(
            parse_crf("", 23, true).unwrap_err().to_string(),
            "CRF/CQ 必须填写整数"
        );
        assert_eq!(parse_crf("19", 23, true).unwrap(), 19);
        assert!(parse_crf("256", 23, true).is_err());
    }
}
