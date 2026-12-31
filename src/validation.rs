//! Release self-test: executes the same queue engine as the GUI, then probes real outputs.
use crate::{
    core::{self, Event, Tools},
    settings::{FORMATS, Settings},
    workflow::{self, Operation},
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

fn generate(tools: &Tools, args: &[&str], path: &Path) -> Result<()> {
    let out = core::hidden(&tools.ffmpeg)
        .args(["-hide_banner", "-v", "error", "-n"])
        .args(args)
        .arg(path)
        .output()?;
    ensure!(
        out.status.success(),
        "fixture {}: {}",
        path.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(())
}
fn run_case(
    tools: &Tools,
    paths: &[PathBuf],
    s: Settings,
    operation: Operation,
) -> Result<Vec<PathBuf>> {
    let (tx, rx) = mpsc::channel();
    workflow::run(
        tools.clone(),
        paths
            .iter()
            .enumerate()
            .map(|(id, p)| (id, p.clone(), s.clone()))
            .collect(),
        operation,
        3,
        Arc::new(AtomicBool::new(false)),
        tx,
    );
    let mut outputs = Vec::new();
    for event in rx {
        match event {
            Event::Done(_, p) => {
                if !outputs.contains(&p) {
                    outputs.push(p);
                }
            }
            Event::DoneMany(_, p) => outputs.extend(p),
            Event::Failed(_, e) => bail!("{e}"),
            _ => {}
        }
    }
    ensure!(!outputs.is_empty(), "no output was published");
    Ok(outputs)
}
fn json_probe(tools: &Tools, p: &Path) -> Result<serde_json::Value> {
    let output = core::hidden(&tools.ffprobe)
        .args([
            "-v",
            "error",
            "-show_format",
            "-show_streams",
            "-of",
            "json",
        ])
        .arg(p)
        .output()?;
    ensure!(output.status.success(), "probe failed");
    Ok(serde_json::from_slice(&output.stdout)?)
}
fn output_settings(root: &Path, case: &str) -> Settings {
    Settings {
        output_dir: root.join(case),
        ..Default::default()
    }
}
/// The error text of a case that is supposed to fail.
fn failure(result: Result<PathBuf>, case: &str) -> Result<String> {
    match result {
        Ok(p) => bail!("{case} should fail, got {}", p.display()),
        Err(e) => Ok(e.to_string()),
    }
}
/// A single pixel as RGB, decoded by FFmpeg.
fn pixel(tools: &Tools, p: &Path, x: u32, y: u32) -> Result<[u8; 3]> {
    let out = core::hidden(&tools.ffmpeg)
        .args(["-v", "error", "-i"])
        .arg(p)
        .args(["-frames:v", "1", "-vf"])
        .arg(format!("crop=1:1:{x}:{y}:exact=1,format=rgb24"))
        .args(["-f", "rawvideo", "-"])
        .output()?;
    ensure!(out.stdout.len() >= 3, "no pixel from {}", p.display());
    Ok([out.stdout[0], out.stdout[1], out.stdout[2]])
}
/// Files as people really have them: phone clips, odd sizes, surround sound, legacy subtitles.
fn real_world_sources(tools: &Tools, root: &Path, source: &Path) -> Result<()> {
    let dir = root.join("sources");
    std::fs::create_dir(&dir)?;
    let source_arg = source.to_string_lossy().to_string();
    let one = |path: &Path, s: Settings| -> Result<PathBuf> {
        Ok(run_case(tools, &[path.to_path_buf()], s, Operation::Convert)?.remove(0))
    };
    let with = |case: &str, format: &str| {
        let mut s = output_settings(root, case);
        s.set_format(format);
        s
    };

    let odd = dir.join("odd 321x181.mkv");
    let odd_args = "-f lavfi -i testsrc=size=321x181:rate=10 -t 0.5 -pix_fmt yuv444p -c:v ffv1";
    generate(tools, &odd_args.split(' ').collect::<Vec<_>>(), &odd)?;
    for codec in ["libx264", "libx265"] {
        let mut s = with("odd-size", "mp4");
        s.video_codec = codec.into();
        let info = tools.probe(&one(&odd, s)?)?;
        ensure!((info.width, info.height) == (320, 180), "odd size {info:?}");
    }
    println!("PASS odd 321x181 source to H.264 and HEVC");

    let phone = dir.join("phone portrait.mp4");
    let args = ["-display_rotation", "90", "-i", &source_arg, "-c", "copy"];
    generate(tools, &args, &phone)?;
    let info = tools.probe(&phone)?;
    ensure!(
        (info.width, info.height) == (180, 320),
        "rotated size {info:?}"
    );
    let s = output_settings(root, "join-portrait");
    let p = run_case(tools, &[phone.clone(), phone], s, Operation::Join)?.remove(0);
    let info = tools.probe(&p)?;
    ensure!(
        (info.width, info.height) == (180, 320),
        "portrait join {info:?}"
    );
    println!("PASS phone clip with rotation flag stays portrait when joined");

    let surround = dir.join("surround 5.1(side).mkv");
    let audio = "anoisesrc=r=48000:d=0.5,aformat=channel_layouts=5.1(side)";
    generate(
        tools,
        &["-f", "lavfi", "-i", audio, "-c:a", "ac3"],
        &surround,
    )?;
    for (format, channels) in [("opus", 6), ("ogg", 6), ("wma", 2)] {
        let info = tools.probe(&one(&surround, with("surround", format))?)?;
        ensure!(info.channels == channels, "{format} surround {info:?}");
    }
    for rate in ["8000", "22050", "96000"] {
        let wav = dir.join(format!("mono {rate}.wav"));
        let tone = format!("sine=r={rate}:d=0.5");
        generate(tools, &["-f", "lavfi", "-i", &tone], &wav)?;
        for format in crate::settings::AUDIO_FORMATS {
            one(&wav, with("sample-rates", format)).with_context(|| format!("{rate} {format}"))?;
        }
    }
    println!("PASS 5.1(side) surround and 8/22.05/96 kHz sources to every audio format");

    let logo = dir.join("transparent.png");
    let draw = "color=red@0:s=60x40,format=rgba,drawbox=x=30:c=blue@1:replace=1:t=fill";
    let args = ["-f", "lavfi", "-i", draw, "-frames:v", "1", "-update", "1"];
    generate(tools, &args, &logo)?;
    for format in ["jpg", "bmp"] {
        let p = one(&logo, with("transparent", format))?;
        let (clear, solid) = (pixel(tools, &p, 4, 20)?, pixel(tools, &p, 50, 20)?);
        ensure!(
            clear.iter().all(|v| *v > 245) && solid[2] > 200 && solid[0] < 60,
            "{format} background {clear:?} {solid:?}"
        );
    }
    let info = tools.probe(&one(&logo, with("transparent", "gif"))?)?;
    ensure!((info.width, info.height) == (60, 40), "still GIF {info:?}");
    println!("PASS transparent PNG on white for JPG/BMP, still GIF at source size");

    let text = "1\n00:00:00,000 --> 00:00:01,900\n中文字幕\n";
    let utf8 = dir.join("utf8.srt");
    std::fs::write(&utf8, text)?;
    let utf16 = dir.join("utf16.srt");
    let mut bytes = vec![0xff, 0xfe];
    bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    std::fs::write(&utf16, bytes)?;
    let gbk = dir.join("gbk.srt");
    let (head, _) = text.split_once("中文字幕").context("text")?;
    let mut bytes = head.as_bytes().to_vec();
    bytes.extend(b"\xd6\xd0\xce\xc4\xd7\xd6\xc4\xbb\n");
    std::fs::write(&gbk, bytes)?;
    let mut burned = Vec::new();
    for sub in [&utf8, &utf16, &gbk] {
        for format in ["mp4", "mkv"] {
            let mut s = with("subtitle-encodings", format);
            s.subtitle_mode = "copy".into();
            s.subtitle_path = sub.clone();
            let bytes = std::fs::read(one(source, s)?)?;
            let wanted = "中文字幕".as_bytes();
            ensure!(
                bytes.windows(wanted.len()).any(|w| w == wanted),
                "{} is garbled in {format}",
                sub.display()
            );
        }
        let mut s = with("subtitle-encodings", "bmp");
        s.subtitle_mode = "burn".into();
        s.subtitle_path = sub.clone();
        s.subtitle_size = 60;
        burned.push(std::fs::read(one(source, s)?)?);
    }
    ensure!(
        burned[0] == burned[1] && burned[0] == burned[2],
        "burned text differs"
    );
    let titled = dir.join("mov_text.mp4");
    let sub_arg = utf8.to_string_lossy().to_string();
    let args = [
        "-i",
        &source_arg,
        "-i",
        &sub_arg,
        "-c",
        "copy",
        "-c:s",
        "mov_text",
    ];
    generate(tools, &args, &titled)?;
    let mut s = with("subtitle-encodings", "mkv");
    s.subtitle_mode = "copy".into();
    let info = tools.probe(&one(&titled, s)?)?;
    ensure!(info.subtitles == ["subrip"], "MP4 subtitle to MKV {info:?}");
    let tracks = dir.join("two languages, two subtitles.mkv");
    let tone = "sine=frequency=300:duration=2,aformat=channel_layouts=stereo";
    let args = [
        "-i",
        &source_arg,
        "-f",
        "lavfi",
        "-i",
        tone,
        "-i",
        &sub_arg,
        "-map",
        "0:v",
        "-map",
        "0:a",
        "-map",
        "1:a",
        "-map",
        "2",
        "-map",
        "2",
        "-c:v",
        "copy",
        "-metadata:s:a:1",
        "language=jpn",
    ];
    generate(tools, &args, &tracks)?;
    ensure!(
        tools.probe(&tracks)?.audio_tracks[1].starts_with("jpn · "),
        "track description"
    );
    let mut s = with("tracks", "mkv");
    s.audio_stream = 1;
    s.subtitle_mode = "copy".into();
    s.all_subtitles = true;
    let info = tools.probe(&one(&tracks, s)?)?;
    ensure!(
        info.channels == 2 && info.audio_streams == 1 && info.subtitles.len() == 2,
        "chosen track {info:?}"
    );
    println!("PASS choose second audio track, keep all subtitle tracks");

    let art = dir.join("cover.jpg");
    let args = "-f lavfi -i testsrc=size=200x200 -frames:v 1 -update 1";
    generate(tools, &args.split(' ').collect::<Vec<_>>(), &art)?;
    let song = dir.join("song.m4a");
    let art_arg = art.to_string_lossy().to_string();
    let args = [
        "-i",
        &source_arg,
        "-i",
        &art_arg,
        "-map",
        "0:a",
        "-map",
        "1",
        "-c",
        "copy",
        "-disposition:v",
        "attached_pic",
    ];
    generate(tools, &args, &song)?;
    for format in ["mp3", "m4a", "flac"] {
        let mut s = with("cover", format);
        s.start = 0.5;
        let info = tools.probe(&one(&song, s)?)?;
        ensure!(
            info.cover.is_some() && (1.3..=1.7).contains(&info.duration),
            "{format} cover {info:?}"
        );
    }
    println!("PASS cover art kept in MP3/M4A/FLAC, also when trimmed");
    for (codec, format, target) in [("auto", "mp4", 0.15), ("libvpx-vp9", "webm", 0.12)] {
        let mut s = with("target-size", format);
        s.video_codec = codec.into();
        s.bitrate = 64;
        s.video_rate_mode = "size".into();
        s.target_size = target;
        let size = tools.probe(&one(source, s)?)?.size as f64 / 1e6;
        ensure!(
            size <= target && size > target * 0.4,
            "size {size} of {target}"
        );
        println!("PASS target size {target} MB in {format}: {size:.3} MB");
    }
    // Matroska rounds timestamps to milliseconds, which used to give the passes different frames.
    let rounded = dir.join("rounded timestamps.mkv");
    let args = "-f lavfi -i testsrc2=size=320x180:rate=30 -f lavfi -i sine=r=44100 -t 14 -c:v libx264 -pix_fmt yuv420p -c:a aac";
    generate(tools, &args.split(' ').collect::<Vec<_>>(), &rounded)?;
    for format in ["mp4", "avi"] {
        let mut s = with("two-pass-mkv", format);
        s.video_codec = "libx264".into();
        s.video_rate_mode = "abr".into();
        s.video_bitrate = 600;
        s.two_pass = true;
        one(&rounded, s).with_context(|| format!("two-pass MKV to {format}"))?;
    }
    println!("PASS two-pass from a Matroska source");
    let mut s = with("copy-mismatch", "mp4");
    s.video_codec = "copy".into();
    // No FFmpeg version puts WMV2 into MP4 (FFV1, for one, is accepted by newer ones).
    let wmv = dir.join("wmv2.avi");
    let args = "-f lavfi -i testsrc2=size=320x180:rate=10 -t 0.5 -c:v wmv2";
    generate(tools, &args.split(' ').collect::<Vec<_>>(), &wmv)?;
    let e = failure(one(&wmv, s), "WMV2 copied into MP4")?;
    ensure!(e.contains("可以改选 MKV"), "container advice: {e}");
    let mut s = with("too-small", "mp4");
    s.video_rate_mode = "size".into();
    s.target_size = 0.1;
    s.bitrate = 384;
    let e = failure(one(source, s), "0.1 MB target")?;
    ensure!(e.contains("至少约"), "too small a target: {e}");

    let batch = (0..5)
        .map(|i| -> Result<PathBuf> {
            let p = dir.join(format!("batch {i}.wav"));
            std::fs::copy(dir.join("mono 22050.wav"), &p)?;
            Ok(p)
        })
        .collect::<Result<Vec<_>>>()?;
    let outputs = run_case(tools, &batch, with("parallel", "mp3"), Operation::Convert)?;
    ensure!(outputs.len() == 5, "parallel batch lost files");
    println!("PASS five files on three parallel workers");
    println!("PASS UTF-8/UTF-16/GBK subtitles detected, MP4 subtitle track to MKV");
    Ok(())
}
pub fn run() -> Result<()> {
    let tools = Tools::discover().context("FFmpeg / ffprobe missing")?;
    let root = std::env::var_os("FW_TEST_DIR")
        .map(PathBuf::from)
        .context("Set FW_TEST_DIR to a NEW empty test directory")?;
    std::fs::create_dir_all(&root)?;
    ensure!(
        std::fs::read_dir(&root)?.next().is_none(),
        "FW_TEST_DIR must be empty"
    );
    let root = std::path::absolute(root)?;
    println!(
        "Format Workbench {} self-test\nFFmpeg: {}\nOutputs: {}",
        env!("CARGO_PKG_VERSION"),
        tools.ffmpeg.display(),
        root.display()
    );
    let source = root.join("中文 sample & input.mp4");
    generate(
        &tools,
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=24",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=44100",
            "-t",
            "2",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
        ],
        &source,
    )?;
    let other = root.join("第二个 30fps.mp4");
    generate(
        &tools,
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=160x120:rate=30",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=880:sample_rate=48000",
            "-t",
            "1.5",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
        ],
        &other,
    )?;
    let silent = root.join("无音轨.mp4");
    generate(
        &tools,
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=240x160:rate=25",
            "-t",
            "1",
            "-c:v",
            "libx264",
            "-an",
        ],
        &silent,
    )?;
    let inputs = vec![source.clone()];
    for format in FORMATS {
        let mut s = output_settings(&root, "formats");
        s.set_format(format);
        s.start = 0.25;
        s.end = Some(1.5);
        let p = run_case(&tools, &inputs, s, Operation::Convert)
            .with_context(|| format!("format {format}"))?
            .remove(0);
        let info = tools.probe(&p)?;
        ensure!(info.size > 0, "empty {format}");
        println!(
            "PASS format {format}: {} bytes, video={}, audio={}",
            info.size, info.video_codec, info.audio_codec
        );
    }
    let s = Settings {
        width: Some(854),
        height: Some(480),
        video_codec: "libx265".into(),
        video_rate_mode: "abr".into(),
        video_bitrate: 2371,
        crf: u8::MAX, // Deliberately invalid for quality mode: ABR must not depend on it.
        frame_rate: Some(25.),
        preset: "fast".into(),
        bitrate: 157,
        audio_sample_rate: 48000,
        audio_channels: 2,
        ..output_settings(&root, "custom-hevc")
    };
    let p = run_case(&tools, &inputs, s.clone(), Operation::Convert)?.remove(0);
    let info = tools.probe(&p)?;
    ensure!(
        info.width == 854
            && info.height == 480
            && info.video_codec == "hevc"
            && (info.frame_rate - 25.).abs() < 0.01
            && info.sample_rate == 48000
            && info.channels == 2,
        "custom settings did not reach output: {info:?}"
    );
    println!(
        "PASS custom HEVC: 854x480, 25 fps, AAC 48000 Hz stereo; requested video=2371k audio=157k"
    );
    let cbr = Settings {
        video_rate_mode: "cbr".into(),
        video_bitrate: 512,
        crf: u8::MAX,
        bitrate: 157,
        ..output_settings(&root, "cbr")
    };
    let p = run_case(&tools, &inputs, cbr, Operation::Convert)?.remove(0);
    let v = json_probe(&tools, &p)?;
    let actual = v["streams"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["codec_type"] == "video")
        .and_then(|s| s["bit_rate"].as_str())
        .and_then(|s| s.parse::<u64>().ok())
        .context("CBR bitrate missing from probe")?;
    ensure!(
        (350000..=650000).contains(&actual),
        "CBR actual bitrate {actual}"
    );
    println!("PASS CBR requested 512000 bit/s, measured {actual} bit/s");
    if std::env::var_os("FW_TEST_NVENC").is_some() {
        for codec in ["h264_nvenc", "hevc_nvenc"] {
            for mode in ["crf", "abr", "cbr"] {
                let s = Settings {
                    video_codec: codec.into(),
                    preset: "p4".into(),
                    video_rate_mode: mode.into(),
                    video_bitrate: 512,
                    crf: if mode == "crf" { 23 } else { u8::MAX },
                    ..output_settings(&root, &format!("{codec}-{mode}"))
                };
                let p = run_case(&tools, &inputs, s, Operation::Convert)?.remove(0);
                println!(
                    "PASS hardware {codec} {mode}: {}",
                    tools.probe(&p)?.video_codec
                );
            }
        }
    }
    let serialized = serde_json::to_vec_pretty(&s)?;
    std::fs::write(root.join("custom-settings.json"), &serialized)?;
    let loaded: Settings = serde_json::from_slice(&serialized)?;
    ensure!(
        loaded.width == Some(854) && loaded.video_bitrate == 2371,
        "settings roundtrip"
    );
    println!("PASS settings JSON roundtrip");
    for (codec, format) in [
        ("libx264", "mp4"),
        ("libx265", "mp4"),
        ("libvpx-vp9", "webm"),
    ] {
        let s = Settings {
            format: format.into(),
            width: Some(426),
            height: Some(240),
            video_codec: codec.into(),
            video_rate_mode: "abr".into(),
            video_bitrate: 371,
            two_pass: true,
            frame_rate: Some(30000. / 1001.),
            audio_sample_rate: 48000,
            audio_channels: 1,
            ..output_settings(&root, &format!("two-pass-{codec}"))
        };
        let p = run_case(&tools, &inputs, s, Operation::Convert)
            .with_context(|| format!("two pass {codec}"))?
            .remove(0);
        let info = tools.probe(&p)?;
        ensure!(
            (info.frame_rate - 30000. / 1001.).abs() < 0.02 && info.channels == 1,
            "two pass actual stream {info:?}"
        );
        ensure!(
            std::fs::read_dir(p.parent().unwrap())?.count() == 1,
            "pass logs leaked"
        );
        println!("PASS real two-pass {codec}, 426x240 @ 30000/1001, 371k target, pass log cleanup");
    }
    let s = Settings {
        start: 0.25,
        end: Some(1.5),
        speed: 2.,
        ..output_settings(&root, "speed")
    };
    let p = run_case(&tools, &inputs, s, Operation::Convert)?.remove(0);
    let info = tools.probe(&p)?;
    ensure!(
        (0.55..=0.85).contains(&info.duration),
        "speed duration {}",
        info.duration
    );
    println!("PASS trim + 2x playback: {:.3}s", info.duration);
    let s = Settings {
        rotation: 90,
        ..output_settings(&root, "rotation")
    };
    let p = run_case(&tools, &inputs, s, Operation::Convert)?.remove(0);
    let info = tools.probe(&p)?;
    ensure!(
        info.width == 180 && info.height == 320,
        "rotation dimensions"
    );
    println!("PASS rotation 90: 180x320");
    let s = Settings {
        format: "wav".into(),
        audio_sample_rate: 16000,
        audio_channels: 1,
        volume: 0.5,
        audio_denoise: true,
        audio_fade_in: 0.1,
        audio_fade_out: 0.2,
        normalize_audio: true,
        ..output_settings(&root, "audio-filters")
    };
    let p = run_case(&tools, &inputs, s, Operation::Convert)?.remove(0);
    let info = tools.probe(&p)?;
    ensure!(
        info.sample_rate == 16000 && info.channels == 1,
        "audio parameters"
    );
    println!("PASS audio filters, 16000 Hz mono PCM");
    let s = Settings {
        width: Some(256),
        height: Some(256),
        scale_mode: "fill".into(),
        crop_width: 280,
        crop_height: 160,
        crop_x: 20,
        crop_y: 10,
        deinterlace: true,
        video_denoise: true,
        sharpen: true,
        brightness: 0.03,
        contrast: 1.1,
        saturation: 0.8,
        video_fade_in: 0.1,
        video_fade_out: 0.2,
        reverse: true,
        ..output_settings(&root, "video-filters")
    };
    let p = run_case(&tools, &inputs, s, Operation::Convert)?.remove(0);
    let info = tools.probe(&p)?;
    ensure!(info.width == 256 && info.height == 256, "video filters");
    println!("PASS crop + fill + picture filters + fades + reverse");
    let assets = root.join("字幕 & [] assets");
    std::fs::create_dir(&assets)?;
    let sub = assets.join("quote' ,; test.srt");
    std::fs::write(
        &sub,
        "1\n00:00:00,000 --> 00:00:01,800\n独立重建 Subtitle\n",
    )?;
    let logo = assets.join("logo & test.png");
    generate(
        &tools,
        &[
            "-f",
            "lavfi",
            "-i",
            "color=red:size=64x32",
            "-frames:v",
            "1",
            "-update",
            "1",
        ],
        &logo,
    )?;
    let s = Settings {
        subtitle_mode: "burn".into(),
        subtitle_path: sub.clone(),
        watermark_path: logo.clone(),
        watermark_width: 64,
        watermark_margin: 4,
        width: Some(640),
        height: Some(360),
        ..output_settings(&root, "burn-watermark")
    };
    let p = run_case(&tools, &inputs, s, Operation::Convert)
        .context("subtitle/watermark path escaping")?
        .remove(0);
    let frame = root.join("subtitle-watermark-preview.png");
    let path = p.to_string_lossy().to_string();
    generate(
        &tools,
        &["-i", &path, "-ss", "0.5", "-frames:v", "1", "-update", "1"],
        &frame,
    )?;
    println!(
        "PASS burned subtitles + watermark, Unicode/space/apostrophe/comma/semicolon/bracket path"
    );
    let s = Settings {
        subtitle_mode: "copy".into(),
        subtitle_path: sub.clone(),
        metadata_title: "自定义标题".into(),
        metadata_author: "Format Workbench".into(),
        metadata_comment: "verified".into(),
        ..output_settings(&root, "subtitle-mux")
    };
    let p = run_case(&tools, &inputs, s, Operation::Convert)?.remove(0);
    let json = json_probe(&tools, &p)?;
    ensure!(
        json["streams"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["codec_type"] == "subtitle"),
        "missing muxed subtitle"
    );
    ensure!(
        json["format"]["tags"]["title"] == "自定义标题",
        "missing title"
    );
    println!("PASS subtitle track + metadata readback");
    let s = Settings {
        format: "mkv".into(),
        subtitle_mode: "copy".into(),
        subtitle_path: sub,
        normalize_audio: true,
        ..output_settings(&root, "subtitle-loudnorm")
    };
    let p = run_case(&tools, &inputs, s, Operation::Convert)?.remove(0);
    let json = json_probe(&tools, &p)?;
    let streams = json["streams"].as_array().unwrap();
    ensure!(
        streams.iter().any(|s| s["codec_type"] == "subtitle"),
        "missing muxed subtitle with loudness normalization"
    );
    ensure!(
        streams
            .iter()
            .any(|s| s["codec_type"] == "audio" && s["sample_rate"] == "48000"),
        "loudness normalization should output 48000 Hz"
    );
    println!("PASS external subtitle track + loudness normalization at 48000 Hz");
    let multitrack = root.join("two audio tracks.mkv");
    let path = source.to_string_lossy().to_string();
    generate(
        &tools,
        &[
            "-i",
            &path,
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=220:sample_rate=44100",
            "-map",
            "0:v:0",
            "-map",
            "0:a:0",
            "-map",
            "1:a:0",
            "-c:v",
            "copy",
            "-c:a",
            "aac",
            "-t",
            "2",
        ],
        &multitrack,
    )?;
    let s = Settings {
        format: "mkv".into(),
        all_audio_streams: true,
        watermark_path: logo,
        ..output_settings(&root, "all-tracks")
    };
    let p = run_case(&tools, &[multitrack], s, Operation::Convert)?.remove(0);
    ensure!(tools.probe(&p)?.audio_streams == 2, "lost audio stream");
    println!("PASS keep all audio streams with watermark");
    let s = Settings {
        disable_audio: true,
        ..output_settings(&root, "disabled-audio")
    };
    let p = run_case(&tools, &inputs, s, Operation::Convert)?.remove(0);
    ensure!(!tools.probe(&p)?.audio, "audio not disabled");
    let p = run_case(
        &tools,
        &[silent.clone()],
        output_settings(&root, "silent-video"),
        Operation::Convert,
    )?
    .remove(0);
    ensure!(!tools.probe(&p)?.audio, "invented audio");
    println!("PASS disabled audio and source without audio");
    let s = Settings {
        video_codec: "copy".into(),
        audio_codec: "copy".into(),
        ..output_settings(&root, "stream-copy")
    };
    let p = run_case(&tools, &inputs, s, Operation::Convert)?.remove(0);
    let info = tools.probe(&p)?;
    ensure!(
        info.video_codec == "h264" && info.audio_codec == "aac",
        "stream copy"
    );
    println!("PASS lossless stream-copy/remux");
    let p = run_case(
        &tools,
        &[source.clone(), other.clone(), silent],
        output_settings(&root, "join-video"),
        Operation::Join,
    )?
    .remove(0);
    let info = tools.probe(&p)?;
    ensure!(
        (4.3..=4.9).contains(&info.duration),
        "join video duration {}",
        info.duration
    );
    println!(
        "PASS normalized video join + silent padding: {:.3}s",
        info.duration
    );
    let mut s = output_settings(&root, "join-audio");
    s.set_format("flac");
    let p = run_case(&tools, &[source.clone(), other.clone()], s, Operation::Join)?.remove(0);
    ensure!(
        (3.4..=3.8).contains(&tools.probe(&p)?.duration),
        "audio join duration"
    );
    println!("PASS audio join");
    let p = run_case(
        &tools,
        &[source.clone(), other.clone()],
        output_settings(&root, "mux"),
        Operation::Mux,
    )?
    .remove(0);
    ensure!(
        (1.3..=1.8).contains(&tools.probe(&p)?.duration),
        "mux duration"
    );
    println!("PASS replace/mux audio using shortest input");
    let mut s = output_settings(&root, "mix");
    s.set_format("wav");
    s.audio_channels = 1;
    s.audio_sample_rate = 16000;
    let p = run_case(&tools, &[source.clone(), other], s, Operation::Mix)?.remove(0);
    ensure!(
        (1.9..=2.2).contains(&tools.probe(&p)?.duration),
        "mix duration"
    );
    println!("PASS audio mix");
    let mut s = output_settings(&root, "split-time");
    s.set_format("wav");
    let pieces = run_case(&tools, &inputs, s, Operation::SplitTime(0.8))?;
    ensure!(pieces.len() == 3, "split time count");
    for p in &pieces {
        ensure!(tools.probe(p)?.duration <= 0.85, "split time range");
    }
    println!("PASS exact time split: 3 WAV files");
    let pieces = run_case(
        &tools,
        &inputs,
        output_settings(&root, "split-count"),
        Operation::SplitCount(2),
    )?;
    ensure!(pieces.len() == 2, "split count");
    println!("PASS equal video split: 2 files");
    real_world_sources(&tools, &root, &source)?;
    let s = output_settings(&root, "non-overwrite");
    let first = run_case(&tools, &inputs, s.clone(), Operation::Convert)?.remove(0);
    let before = std::fs::read(&first)?;
    let second = run_case(&tools, &inputs, s, Operation::Convert)?.remove(0);
    ensure!(
        first != second && before == std::fs::read(first)?,
        "overwrote existing output"
    );
    println!("PASS non-overwrite");
    let invalid = Settings {
        profile: "notarealprofile".into(),
        ..output_settings(&root, "failure-cleanup")
    };
    ensure!(
        run_case(&tools, &inputs, invalid, Operation::Convert).is_err(),
        "invalid profile should fail"
    );
    ensure!(
        std::fs::read_dir(root.join("failure-cleanup"))?
            .next()
            .is_none(),
        "failed temp leaked"
    );
    println!("PASS FFmpeg failure and temporary cleanup");
    let invalid = Settings {
        format: "webm".into(),
        video_codec: "libx264".into(),
        ..Default::default()
    };
    ensure!(invalid.validate().is_err(), "container conflict");
    println!("PASS incompatible settings rejected");
    let settings = Settings {
        two_pass: true,
        video_rate_mode: "abr".into(),
        width: Some(3840),
        height: Some(2160),
        preset: "veryslow".into(),
        ..output_settings(&root, "cancel")
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    let (tx, rx) = mpsc::channel();
    let worker_tools = tools.clone();
    let worker = std::thread::spawn(move || {
        core::run_batch(worker_tools, vec![(0, source)], settings, worker_cancel, tx)
    });
    let mut cancelled = false;
    while let Ok(event) = rx.recv_timeout(Duration::from_secs(60)) {
        match event {
            Event::Started(..) => {
                std::thread::sleep(Duration::from_millis(150));
                cancel.store(true, Ordering::Relaxed);
            }
            Event::Cancelled(_) => cancelled = true,
            Event::Failed(_, e) => bail!("cancel test failed: {e}"),
            Event::Finished => break,
            _ => {}
        }
    }
    worker
        .join()
        .map_err(|_| anyhow::anyhow!("cancel worker panic"))?;
    ensure!(cancelled, "cancel event missing");
    ensure!(
        std::fs::read_dir(root.join("cancel"))?.next().is_none(),
        "pass/temp files leaked after cancellation"
    );
    println!("PASS cancellation during two-pass with scratch cleanup");
    println!("SELF TEST OK");
    Ok(())
}
