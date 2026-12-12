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
    time::Duration,
};
const INK: u32 = 0x171717;
const MUTED: u32 = 0x858585;
const LINE: u32 = 0xe9e9e9;
const GREEN: u32 = 0x368061;
#[derive(Clone, Copy, PartialEq)]
enum State {
    Waiting,
    Running,
    Done,
    Failed,
    Cancelled,
}
struct Job {
    id: usize,
    path: PathBuf,
    info: MediaInfo,
    state: State,
    progress: f32,
    output: Option<PathBuf>,
    output_count: usize,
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
                    "已完成".into()
                }
            }
            State::Failed => "处理失败".into(),
            State::Cancelled => "已取消".into(),
        }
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
    receiver: Option<Receiver<Event>>,
    cancel: Arc<AtomicBool>,
    poll: Task<()>,
    batch_ids: Vec<usize>,
}
impl Drop for Workbench {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
impl Workbench {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let settings = load_settings().unwrap_or_default();
        let search = cx.new(|cx| TextInput::new("", "搜索文件…", cx));
        let mut subscriptions = Vec::new();
        subscriptions.push(cx.observe(&search, |_, _, cx| cx.notify()));
        let mut fields = HashMap::new();
        for (key, value, placeholder) in setting_fields(&settings) {
            let entity = cx.new(|cx| TextInput::new(&value, placeholder, cx));
            subscriptions.push(cx.observe(&entity, |_, _, cx| cx.notify()));
            fields.insert(key, entity);
        }
        let poll = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                if this.update(cx, |this, cx| this.receive(cx)).is_err() {
                    break;
                }
            }
        });
        let tools = Tools::discover();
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
            receiver: None,
            cancel: Arc::new(AtomicBool::new(false)),
            poll,
            batch_ids: Vec::new(),
        };
        let paths = std::env::args_os()
            .skip(1)
            .filter(|p| !p.to_string_lossy().starts_with("--"))
            .map(PathBuf::from)
            .collect::<Vec<_>>();
        if let Some(tools) = this.tools.clone() {
            cx.spawn(async move |this, cx| {
                let result = cx
                    .background_executor()
                    .spawn(async move { tools.encoders() })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    match result {
                        Ok(encoders) => this.available_encoders = Some(encoders),
                        Err(e) => this.message = e.to_string(),
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        if !paths.is_empty() {
            this.import(paths, cx);
        }
        this
    }
    fn import(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if self.running || self.importing {
            return;
        }
        self.importing = true;
        self.message = "正在读取媒体…".into();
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
                        error: String::new(),
                        settings: None,
                    });
                    if this.selected.is_none() {
                        this.selected = Some(id);
                    }
                    count += 1;
                }
                this.importing = false;
                this.message = if count == 0 {
                    "没有新的可支持媒体文件".into()
                } else {
                    format!("已添加 {count} 个文件")
                };
                cx.notify();
            });
        })
        .detach();
    }
    fn pick(&mut self, folder: bool, output: bool, cx: &mut Context<Self>) {
        if self.running || self.importing {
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
                    this.message = format!("文件选择失败：{e}");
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
        if encode_video && s.video_rate_mode != "crf" {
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
        if encode_video && s.video_rate_mode != "crf" {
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
        s.subtitle_encoding = get("subtitle_encoding");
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
        s.validate()?;
        Ok(s)
    }
    fn begin(&mut self, cx: &mut Context<Self>) {
        if self.running || self.importing {
            return;
        }
        let Some(tools) = self.tools.clone() else {
            self.message =
                "未找到 FFmpeg / ffprobe。请放到程序旁的 tools 文件夹，或加入 PATH。".into();
            cx.notify();
            return;
        };
        let settings = match self.read_settings(cx) {
            Ok(s) => s,
            Err(e) => {
                self.message = e.to_string();
                cx.notify();
                return;
            }
        };
        let operation = match self.read_operation(cx) {
            Ok(op) => op,
            Err(e) => {
                self.message = e.to_string();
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
            self.message = "组合工具使用当前参数；请先解除各任务的固定参数。".into();
            cx.notify();
            return;
        }
        let jobs = self
            .jobs
            .iter()
            .filter(|j| j.state != State::Done)
            .map(|j| {
                (
                    j.id,
                    j.path.clone(),
                    j.settings.clone().unwrap_or_else(|| settings.clone()),
                )
            })
            .collect::<Vec<_>>();
        if jobs.is_empty() {
            self.message = "请先添加文件；已完成任务不会重复转换。".into();
            cx.notify();
            return;
        }
        self.settings = settings.clone();
        if let Err(e) = save_settings(&settings) {
            self.message = format!("无法保存设置：{e}");
            cx.notify();
            return;
        }
        self.batch_ids = jobs.iter().map(|j| j.0).collect();
        for j in &mut self.jobs {
            if self.batch_ids.contains(&j.id) {
                j.state = State::Waiting;
                j.progress = 0.;
                j.error.clear();
                j.output = None;
                j.output_count = 0;
            }
        }
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        let (tx, rx) = mpsc::channel();
        self.receiver = Some(rx);
        self.running = true;
        self.message = "正在转换…".into();
        std::thread::spawn(move || crate::workflow::run(tools, jobs, operation, cancel, tx));
        cx.notify();
    }
    fn receive(&mut self, cx: &mut Context<Self>) {
        let events = self
            .receiver
            .as_ref()
            .map(|r| r.try_iter().collect::<Vec<_>>())
            .unwrap_or_default();
        if events.is_empty() {
            return;
        }
        for event in events {
            match event {
                Event::Finished => {
                    self.running = false;
                    self.receiver = None;
                    self.message = if self.cancel.load(Ordering::Relaxed) {
                        "转换已停止；未开始的任务已保留。".into()
                    } else {
                        let done = self
                            .jobs
                            .iter()
                            .filter(|j| self.batch_ids.contains(&j.id) && j.state == State::Done)
                            .count();
                        format!("本次转换完成：成功 {done} / {}", self.batch_ids.len())
                    };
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
                        j.output = Some(p);
                        j.output_count = 1;
                    }
                }
                Event::DoneMany(id, paths) => {
                    if let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) {
                        j.progress = 1.;
                        j.state = State::Done;
                        j.output = paths.first().cloned();
                        j.output_count = paths.len();
                    }
                }
                Event::Phase(label) => {
                    self.message = label;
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
        self.message.clear();
        cx.notify();
    }
    fn open_output(&mut self, cx: &mut Context<Self>) {
        let p = self
            .jobs
            .iter()
            .find(|j| Some(j.id) == self.selected)
            .and_then(|j| j.output.as_ref())
            .and_then(|p| p.parent())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from(self.fields["output"].read(cx).content.as_str()));
        if !p.is_dir() {
            self.message = "输出文件夹尚未创建；完成首次转换后可打开。".into();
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
            self.message = e.to_string();
            cx.notify();
        }
    }
    fn progress(&self) -> f32 {
        if self.batch_ids.is_empty() {
            return 0.;
        }
        self.jobs
            .iter()
            .filter(|j| self.batch_ids.contains(&j.id))
            .map(|j| {
                if matches!(j.state, State::Done | State::Failed | State::Cancelled) {
                    1.
                } else {
                    j.progress
                }
            })
            .sum::<f32>()
            / self.batch_ids.len() as f32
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
                    self.message = "已为选中任务固定完整参数".into();
                }
            }
            Err(e) => self.message = e.to_string(),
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
                let s: Settings = serde_json::from_slice(&std::fs::read(path)?)?;
                s.validate()?;
                self.sync_settings(s, cx);
            }
            Ok(())
        })();
        self.message = match result {
            Ok(()) => format!("预设「{name}」已{}", if save { "保存" } else { "载入" }),
            Err(e) => e.to_string(),
        };
        cx.notify();
    }
    fn rail(&self, cx: &mut Context<Self>) -> Div {
        let mut rail = div()
            .w(px(76.))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(0xf5f5f5))
            .border_r_1()
            .border_color(rgb(LINE))
            .flex()
            .flex_col()
            .items_center()
            .py(px(24.))
            .gap(px(10.))
            .child(
                div()
                    .size(px(38.))
                    .bg(rgb(INK))
                    .rounded(px(11.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(0xffffff))
                    .text_size(px(13.))
                    .font_weight(FontWeight::BOLD)
                    .child("fw"),
            )
            .child(div().h(px(23.)));
        for (i, (icon, label)) in [("▦", "全部"), ("▷", "视频"), ("♫", "音频"), ("▧", "图片")]
            .into_iter()
            .enumerate()
        {
            rail = rail.child(
                div()
                    .id(("nav", i))
                    .w(px(56.))
                    .h(px(60.))
                    .rounded(px(9.))
                    .cursor_pointer()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(3.))
                    .bg(rgb(if self.filter == i { INK } else { 0xf5f5f5 }))
                    .text_color(rgb(if self.filter == i { 0xffffff } else { MUTED }))
                    .hover(|s| s.bg(rgb(if self.filter == i { INK } else { 0xeaeaea })))
                    .child(div().text_size(px(22.)).child(icon))
                    .child(div().text_size(px(10.)).child(label))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.filter = i;
                        cx.notify();
                    })),
            );
        }
        rail.child(div().flex_1())
            .child(
                div()
                    .size(px(8.))
                    .rounded_full()
                    .bg(rgb(if self.tools.is_some() {
                        GREEN
                    } else {
                        0xc45454
                    })),
            )
            .child(
                div()
                    .text_size(px(9.))
                    .text_color(rgb(MUTED))
                    .child("FFmpeg"),
            )
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(rgb(0xaaaaaa))
                    .mt(px(10.))
                    .child(env!("CARGO_PKG_VERSION")),
            )
    }
    fn queue(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.running || self.importing;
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
            .py(px(8.))
            .flex()
            .flex_col()
            .gap(px(7.));
        if visible.is_empty() {
            list = list.child(
                div()
                    .mt(px(88.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(14.))
                    .text_color(rgb(MUTED))
                    .child(
                        div()
                            .text_size(px(40.))
                            .text_color(rgb(0xc7c7c7))
                            .child("+"),
                    )
                    .child(if self.jobs.is_empty() {
                        "把待转换的文件放进来"
                    } else {
                        "没有匹配的文件"
                    })
                    .child(div().text_size(px(11.)).child("视频、音频与图像")),
            );
        }
        for j in visible {
            let active = self.selected == Some(j.id);
            let id = j.id;
            list = list.child(
                div()
                    .id(("job", id))
                    .w_full()
                    .p(px(15.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .bg(rgb(if active { INK } else { 0xffffff }))
                    .border_1()
                    .border_color(rgb(if active { INK } else { LINE }))
                    .text_color(rgb(if active { 0xffffff } else { INK }))
                    .hover(|s| s.border_color(rgb(0xababab)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(9.))
                            .child(div().text_size(px(18.)).child(icon(&j.path)))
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
                            .flex()
                            .justify_between()
                            .text_size(px(11.))
                            .text_color(rgb(if active { 0xaaaaaa } else { MUTED }))
                            .child(format!(
                                "{}  ·  {}{}",
                                extension(&j.path),
                                bytes(j.info.size),
                                j.settings
                                    .as_ref()
                                    .map(|s| format!("  ·  固定 {}", s.format.to_uppercase()))
                                    .unwrap_or_default()
                            ))
                            .child(
                                div()
                                    .text_color(rgb(if j.state == State::Done {
                                        if active { 0x8bc4a3 } else { GREEN }
                                    } else if j.state == State::Failed {
                                        0xcd6c6c
                                    } else if active {
                                        0xb6b6b6
                                    } else {
                                        MUTED
                                    }))
                                    .child(j.status()),
                            ),
                    )
                    .when(j.state == State::Running, |el| {
                        el.child(
                            div()
                                .h(px(3.))
                                .w_full()
                                .rounded_full()
                                .bg(rgb(0x555555))
                                .child(div().h_full().w(relative(j.progress)).bg(rgb(0xffffff))),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected = Some(id);
                        cx.notify();
                    })),
            );
        }
        div()
            .w(px(330.))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(0xffffff))
            .border_r_1()
            .border_color(rgb(LINE))
            .flex()
            .flex_col()
            .child(
                div()
                    .p(px(24.))
                    .pb(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(18.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(19.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("转换队列"),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(MUTED))
                                    .child(format!("{:02}", self.jobs.len())),
                            ),
                    )
                    .child(self.search.clone())
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(button("add", "+ 添加文件", true, busy).flex_1().on_click(
                                cx.listener(|this, _, _, cx| this.pick(false, false, cx)),
                            ))
                            .child(button("folder", "文件夹", false, busy).on_click(
                                cx.listener(|this, _, _, cx| this.pick(true, false, cx)),
                            )),
                    ),
            )
            .child(list)
            .child(
                div()
                    .px(px(24.))
                    .py(px(16.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .child(
                                text_button("up", "↑ 上移", busy).on_click(
                                    cx.listener(|this, _, _, cx| this.move_selected(-1, cx)),
                                ),
                            )
                            .child(
                                text_button("down", "↓ 下移", busy).on_click(
                                    cx.listener(|this, _, _, cx| this.move_selected(1, cx)),
                                ),
                            )
                            .child(text_button("duplicate", "复制任务", busy).on_click(
                                cx.listener(|this, _, _, cx| this.duplicate_selected(cx)),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .child(
                                text_button("remove", "移除选中", busy)
                                    .on_click(cx.listener(|this, _, _, cx| this.remove(false, cx))),
                            )
                            .child(text_button("retry", "重新排队", busy).on_click(cx.listener(
                                |this, _, _, cx| {
                                    if !this.running {
                                        if let Some(j) = this
                                            .jobs
                                            .iter_mut()
                                            .find(|j| Some(j.id) == this.selected)
                                        {
                                            j.state = State::Waiting;
                                            j.progress = 0.;
                                            j.error.clear();
                                            cx.notify();
                                        }
                                    }
                                },
                            )))
                            .child(
                                text_button("clear", "清空队列", busy)
                                    .on_click(cx.listener(|this, _, _, cx| this.remove(true, cx))),
                            ),
                    ),
            )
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
                row = row.child(
                    chip(
                        format!("fmt-{f}"),
                        f.to_uppercase(),
                        self.settings.format == f,
                        busy,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.running {
                            let mut s = this
                                .read_settings(cx)
                                .unwrap_or_else(|_| this.settings.clone());
                            s.set_format(f);
                            this.sync_settings(s, cx);
                        }
                    })),
                );
            }
            formats = formats.child(row);
        }
        let mut tabs = div().flex().flex_wrap().gap(px(6.));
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
            tabs = tabs.child(
                chip(
                    format!("tab-{i}"),
                    title,
                    self.settings_tab == i as u8,
                    false,
                )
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
                page = page.child(section("输出格式", formats));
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
                    for (w, h, label) in [
                        ("", "", "源尺寸"),
                        ("1920", "1080", "1080p"),
                        ("1280", "720", "720p"),
                        ("3840", "2160", "4K"),
                    ] {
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
                        ],
                        cx,
                    ));
                    let rate_mode = self.fields["video_rate_mode"].read(cx).content.to_string();
                    if rate_mode == "crf" {
                        page = page.child(self.field_row(&[
                            ("crf", "CRF / CQ · 越小质量越高"),
                            ("frame_rate", "帧率 · 留空使用源值"),
                        ]));
                    } else {
                        page = page.child(self.field_row(&[
                            ("video_bitrate", "目标视频码率 · kb/s"),
                            ("frame_rate", "帧率 · 留空使用源值"),
                        ]));
                    }
                    if rate_mode == "cbr" {
                        page = page.child(self.field("buffer_size", "码率缓冲区 · kb，可选"));
                    } else if rate_mode != "crf" {
                        page = page.child(self.field_row(&[
                            ("maxrate", "峰值码率 · kb/s，可选"),
                            ("buffer_size", "码率缓冲区 · kb，可选"),
                        ]));
                    }
                    page = page.child(div().child(self.flag(
                        "two-pass",
                        "两遍编码（目标码率）",
                        self.settings.two_pass,
                        |s| s.two_pass = !s.two_pass,
                        cx,
                    )));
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
                    ("subtitle_encoding", "外部字幕字符编码"),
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
                            )),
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
                page = page.child(div().child(self.flag(
                    "metadata",
                    "保留源元数据与章节",
                    self.settings.keep_metadata,
                    |s| s.keep_metadata = !s.keep_metadata,
                    cx,
                )));
                page = page.child(
                    button("save-settings", "保存当前设置", false, busy).on_click(cx.listener(
                        |this, _, _, cx| {
                            if this.running {
                                return;
                            }
                            match this.read_settings(cx).and_then(|s| {
                                save_settings(&s)?;
                                Ok(s)
                            }) {
                                Ok(s) => {
                                    this.settings = s;
                                    this.message = "设置已保存".into();
                                }
                                Err(e) => this.message = e.to_string(),
                            }
                            cx.notify();
                        },
                    )),
                );
                page = page.child(
                    button("reset-settings", "恢复默认参数", false, busy).on_click(cx.listener(
                        |this, _, _, cx| {
                            if !this.running {
                                let mut s = Settings::default();
                                s.output_dir =
                                    PathBuf::from(this.fields["output"].read(cx).content.as_str());
                                this.sync_settings(s, cx);
                            }
                        },
                    )),
                );
                match self.parameter_preview(cx) {
                    Ok(command) => {
                        page = page.child(section(
                            "FFmpeg 参数预览",
                            div()
                                .p(px(14.))
                                .rounded(px(6.))
                                .bg(rgb(0xf6f6f6))
                                .text_size(px(11.))
                                .child(command),
                        ));
                        page =
                            page.child(button("copy-command", "复制参数", false, false).on_click(
                                cx.listener(|this, _, _, cx| {
                                    if let Ok(command) = this.parameter_preview(cx) {
                                        cx.write_to_clipboard(ClipboardItem::new_string(command));
                                        this.message = "已复制 FFmpeg 参数".into();
                                        cx.notify();
                                    }
                                }),
                            ));
                    }
                    Err(e) => {
                        page = page.child(div().text_color(rgb(0xb34b4b)).child(e.to_string()));
                    }
                }
            }
        }
        let selected = self.jobs.iter().find(|j| Some(j.id) == self.selected);
        let name = selected
            .map(|j| j.name())
            .unwrap_or_else(|| "格式工作台".into());
        let summary = selected
            .map(|j| {
                format!(
                    "{}  ·  {}  ·  {} × {}  ·  {}",
                    extension(&j.path),
                    time(j.info.duration),
                    j.info.width,
                    j.info.height,
                    bytes(j.info.size)
                )
            })
            .unwrap_or_else(|| "添加媒体，选择输出参数。".into());
        let header = div()
            .px(px(30.))
            .pt(px(24.))
            .pb(px(18.))
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(25.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(name),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child(summary),
                    ),
            )
            .child(tabs)
            .child(div().h(px(1.)).bg(rgb(LINE)));
        let mut content = div()
            .id(("settings-scroll", self.settings_tab as usize))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(30.))
            .pt(px(6.))
            .pb(px(24.))
            .flex()
            .flex_col()
            .gap(px(22.))
            .child(page)
            .child(section(
                "输出位置",
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(self.fields["output"].clone()),
                    )
                    .child(
                        button("browse", "选择", false, busy)
                            .on_click(cx.listener(|this, _, _, cx| this.pick(true, true, cx))),
                    ),
            ))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_size(px(11.))
                    .text_color(rgb(MUTED))
                    .child("保留源文件 · 自动避免覆盖")
                    .child(
                        text_button("open", "打开输出文件夹 ↗", false)
                            .on_click(cx.listener(|this, _, _, cx| this.open_output(cx))),
                    ),
            );
        if let Some(j) = selected.filter(|j| j.state == State::Failed) {
            content = content.child(
                div()
                    .p(px(14.))
                    .bg(rgb(0xfbf0f0))
                    .rounded(px(6.))
                    .text_size(px(11.))
                    .text_color(rgb(0xb34b4b))
                    .child(j.error.clone()),
            );
        }
        let ready = self.jobs.iter().filter(|j| j.state != State::Done).count();
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(rgb(0xffffff))
            .flex()
            .flex_col()
            .child(header)
            .child(content)
            .child(
                div()
                    .px(px(30.))
                    .py(px(18.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child(div().flex_1().min_w_0().child(if self.message.is_empty() {
                                format!("{ready} 个待转换文件")
                            } else {
                                self.message.clone()
                            }))
                            .child(format!("{:.0}%", self.progress() * 100.)),
                    )
                    .child(
                        div()
                            .h(px(3.))
                            .rounded_full()
                            .overflow_hidden()
                            .bg(rgb(0xeeeeee))
                            .child(div().h_full().w(relative(self.progress())).bg(rgb(INK))),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .items_center()
                            .child(div().text_size(px(11.)).text_color(rgb(MUTED)).child(
                                if self.running {
                                    "正在后台处理"
                                } else {
                                    "你的文件，无需上传。"
                                },
                            ))
                            .child(
                                div()
                                    .flex()
                                    .gap(px(8.))
                                    .child(button("stop", "停止", false, !self.running).on_click(
                                        cx.listener(|this, _, _, cx| {
                                            if this.running {
                                                this.cancel.store(true, Ordering::Relaxed);
                                                this.message = "正在停止…".into();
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
                                            self.running || self.importing || ready == 0,
                                        )
                                        .w(px(150.))
                                        .on_click(cx.listener(|this, _, _, cx| this.begin(cx))),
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
            .bg(rgb(0xf5f5f5))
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
        .cursor_pointer()
        .bg(rgb(if primary { INK } else { 0xffffff }))
        .text_color(rgb(if primary { 0xffffff } else { INK }))
        .border_1()
        .border_color(rgb(if primary { INK } else { LINE }))
        .when(disabled, |s| s.opacity(0.38).cursor_default())
        .when(!disabled, |s| {
            s.hover(|s| s.bg(rgb(if primary { 0x383838 } else { 0xf3f3f3 })))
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
        .cursor_pointer()
        .bg(rgb(if active { INK } else { 0xf7f7f7 }))
        .text_color(rgb(if active { 0xffffff } else { 0x656565 }))
        .border_1()
        .border_color(rgb(if active { INK } else { 0xf0f0f0 }))
        .when(disabled, |s| s.opacity(0.5).cursor_default())
        .when(!disabled, |s| s.hover(|s| s.border_color(rgb(0xa0a0a0))))
        .child(label.into())
}
fn text_button(id: &'static str, label: &str, disabled: bool) -> Stateful<Div> {
    div()
        .id(id)
        .cursor_pointer()
        .text_size(px(11.))
        .text_color(rgb(MUTED))
        .when(disabled, |s| s.opacity(0.35).cursor_default())
        .hover(|s| s.text_color(rgb(INK)))
        .child(label.to_string())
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
fn extension(p: &Path) -> String {
    p.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_uppercase()
}
fn kind(p: &Path) -> usize {
    match extension(p).as_str() {
        "MP3" | "M4A" | "AAC" | "WAV" | "FLAC" | "OGG" | "OPUS" | "WMA" | "AIFF" | "AC3" => 2,
        "PNG" | "JPG" | "JPEG" | "WEBP" | "GIF" | "BMP" | "TIF" | "TIFF" | "AVIF" => 3,
        _ => 1,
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
    format!("{:02}:{:02}", s as u64 / 60, s as u64 % 60)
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
fn load_settings() -> Option<Settings> {
    let s: Settings = serde_json::from_slice(&std::fs::read(settings_path()).ok()?).ok()?;
    s.validate().ok()?;
    Some(s)
}
fn save_settings(s: &Settings) -> anyhow::Result<()> {
    let path = settings_path();
    std::fs::create_dir_all(path.parent().unwrap())?;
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
