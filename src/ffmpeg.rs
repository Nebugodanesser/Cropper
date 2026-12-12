use std::collections::VecDeque;
use std::env;
use std::fmt;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use serde::{Deserialize, Serialize};
use serde_json::Value;

// ---------------------------------------------------------------------------
// Output presets
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputFormat {
    #[default]
    Mp4,
    Mp4Hevc,
    Webm,
    Mkv,
    MkvHevc,
    Copy,
    Gif,
    Mp3,
}

pub const OUTPUT_FORMATS: [OutputFormat; 8] = [
    OutputFormat::Mp4,
    OutputFormat::Mp4Hevc,
    OutputFormat::Webm,
    OutputFormat::Mkv,
    OutputFormat::MkvHevc,
    OutputFormat::Copy,
    OutputFormat::Gif,
    OutputFormat::Mp3,
];

impl OutputFormat {
    /// Formats that can be offered with the installed encoder set.
    pub fn available(codecs: Codecs) -> Vec<Self> {
        OUTPUT_FORMATS
            .into_iter()
            .filter(|format| {
                if format.is_hevc() {
                    codecs.hevc
                } else if format.uses_h264() {
                    codecs.h264.is_some()
                } else {
                    true
                }
            })
            .collect()
    }

    pub fn is_hevc(self) -> bool {
        matches!(self, OutputFormat::Mp4Hevc | OutputFormat::MkvHevc)
    }

    /// H.264-based presets, which need either libx264 or libopenh264.
    pub fn uses_h264(self) -> bool {
        matches!(self, OutputFormat::Mp4 | OutputFormat::Mkv)
    }

    /// The H.264 preset with the same container, used when libx265 is missing.
    pub fn without_hevc(self) -> Self {
        match self {
            OutputFormat::Mp4Hevc => OutputFormat::Mp4,
            OutputFormat::MkvHevc => OutputFormat::Mkv,
            other => other,
        }
    }

    pub fn label_key(self) -> &'static str {
        match self {
            OutputFormat::Mp4 => "format_mp4",
            OutputFormat::Mp4Hevc => "format_mp4_hevc",
            OutputFormat::Webm => "format_webm",
            OutputFormat::Mkv => "format_mkv",
            OutputFormat::MkvHevc => "format_mkv_hevc",
            OutputFormat::Copy => "format_copy",
            OutputFormat::Gif => "format_gif",
            OutputFormat::Mp3 => "format_mp3",
        }
    }

    pub fn hint_key(self) -> &'static str {
        match self {
            OutputFormat::Mp4 => "format_mp4_hint",
            OutputFormat::Mp4Hevc => "format_mp4_hevc_hint",
            OutputFormat::Webm => "format_webm_hint",
            OutputFormat::Mkv => "format_mkv_hint",
            OutputFormat::MkvHevc => "format_mkv_hevc_hint",
            OutputFormat::Copy => "format_copy_hint",
            OutputFormat::Gif => "format_gif_hint",
            OutputFormat::Mp3 => "format_mp3_hint",
        }
    }

    pub fn extension(self, input: &Path) -> String {
        match self {
            OutputFormat::Mp4 | OutputFormat::Mp4Hevc => "mp4".to_string(),
            OutputFormat::Webm => "webm".to_string(),
            OutputFormat::Mkv | OutputFormat::MkvHevc => "mkv".to_string(),
            OutputFormat::Gif => "gif".to_string(),
            OutputFormat::Mp3 => "mp3".to_string(),
            OutputFormat::Copy => input
                .extension()
                .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
                .filter(|extension| !extension.is_empty())
                .unwrap_or_else(|| "mp4".to_string()),
        }
    }

    pub fn needs_video(self) -> bool {
        self != OutputFormat::Mp3
    }

    pub fn needs_audio(self) -> bool {
        self == OutputFormat::Mp3
    }

    pub fn uses_video(self) -> bool {
        self != OutputFormat::Mp3
    }

    /// Whether quality controls (CRF, bitrate, GIF size) apply.
    pub fn uses_quality(self) -> bool {
        self != OutputFormat::Copy
    }

    /// Whether the resolution control applies.
    pub fn uses_resolution(self) -> bool {
        matches!(
            self,
            OutputFormat::Mp4
                | OutputFormat::Mp4Hevc
                | OutputFormat::Webm
                | OutputFormat::Mkv
                | OutputFormat::MkvHevc
        )
    }
}

/// H.264 encoders in the order Cropper prefers them. Fedora's patent-free
/// FFmpeg build ships libopenh264 but not libx264, so a fallback is needed for
/// the MP4 and MKV presets to work without RPM Fusion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum H264Encoder {
    X264,
    OpenH264,
}

impl H264Encoder {
    pub fn name(self) -> &'static str {
        match self {
            H264Encoder::X264 => "libx264",
            H264Encoder::OpenH264 => "libopenh264",
        }
    }
}

/// The encoders Cropper can use on this system.
#[derive(Debug, Clone, Copy)]
pub struct Codecs {
    pub h264: Option<H264Encoder>,
    pub hevc: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    High,
    #[default]
    Standard,
    Small,
}

pub const QUALITIES: [Quality; 3] = [Quality::High, Quality::Standard, Quality::Small];

impl Quality {
    pub fn index(self) -> u32 {
        match self {
            Quality::High => 0,
            Quality::Standard => 1,
            Quality::Small => 2,
        }
    }

    pub fn from_index(index: u32) -> Self {
        QUALITIES.get(index as usize).copied().unwrap_or_default()
    }

    pub fn crf(self) -> u32 {
        match self {
            Quality::High => 18,
            Quality::Standard => 23,
            Quality::Small => 28,
        }
    }

    pub fn vp9_crf(self) -> u32 {
        match self {
            Quality::High => 30,
            Quality::Standard => 34,
            Quality::Small => 38,
        }
    }

    /// x265's CRF scale is slightly coarser than x264's, so the same visual
    /// quality sits a few steps higher.
    pub fn hevc_crf(self) -> u32 {
        match self {
            Quality::High => 22,
            Quality::Standard => 27,
            Quality::Small => 32,
        }
    }

    pub fn audio_kbps(self) -> u32 {
        match self {
            Quality::High => 192,
            Quality::Standard => 128,
            Quality::Small => 96,
        }
    }

    /// OpenH264 has no CRF mode; it is driven by a target bitrate instead.
    pub fn h264_bitrate(self) -> &'static str {
        match self {
            Quality::High => "8000k",
            Quality::Standard => "4000k",
            Quality::Small => "2000k",
        }
    }

    pub fn gif_width(self) -> u32 {
        match self {
            Quality::High => 720,
            Quality::Standard => 480,
            Quality::Small => 360,
        }
    }

    pub fn gif_fps(self) -> u32 {
        match self {
            Quality::High => 15,
            Quality::Standard => 12,
            Quality::Small => 10,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Resolution {
    #[default]
    Original,
    Uhd2160,
    Qhd1440,
    Fhd1080,
    Hd720,
    Sd480,
}

pub const RESOLUTIONS: [Resolution; 6] = [
    Resolution::Original,
    Resolution::Uhd2160,
    Resolution::Qhd1440,
    Resolution::Fhd1080,
    Resolution::Hd720,
    Resolution::Sd480,
];

impl Resolution {
    pub fn index(self) -> u32 {
        match self {
            Resolution::Original => 0,
            Resolution::Uhd2160 => 1,
            Resolution::Qhd1440 => 2,
            Resolution::Fhd1080 => 3,
            Resolution::Hd720 => 4,
            Resolution::Sd480 => 5,
        }
    }

    pub fn from_index(index: u32) -> Self {
        RESOLUTIONS.get(index as usize).copied().unwrap_or_default()
    }

    /// Target height. Videos are only ever scaled down, never up.
    pub fn height(self) -> Option<u32> {
        match self {
            Resolution::Original => None,
            Resolution::Uhd2160 => Some(2160),
            Resolution::Qhd1440 => Some(1440),
            Resolution::Fhd1080 => Some(1080),
            Resolution::Hd720 => Some(720),
            Resolution::Sd480 => Some(480),
        }
    }
}

// ---------------------------------------------------------------------------
// Media probing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct MediaInfo {
    pub duration: f64,
    pub size: u64,
    pub video: Option<VideoInfo>,
    pub audio: Option<AudioInfo>,
}

#[derive(Debug, Clone)]
pub struct VideoInfo {
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub fps: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct AudioInfo {
    pub codec: String,
    pub channels: u32,
}

impl MediaInfo {
    pub fn has_video(&self) -> bool {
        self.video.is_some()
    }

    pub fn has_audio(&self) -> bool {
        self.audio.is_some()
    }
}

pub fn ffmpeg_available() -> bool {
    tool_available("ffmpeg")
}

/// Whether the installed FFmpeg build includes the given encoder.
pub fn encoder_available(name: &str) -> bool {
    Command::new(program("ffmpeg"))
        .args(["-hide_banner", "-encoders"])
        .stdin(Stdio::null())
        .output()
        .map(|output| {
            output.status.success() && lists_encoder(&String::from_utf8_lossy(&output.stdout), name)
        })
        .unwrap_or(false)
}

/// Whether the installed FFmpeg build includes the libx265 encoder.
pub fn hevc_available() -> bool {
    encoder_available("libx265")
}

impl Codecs {
    pub fn detect() -> Self {
        let h264 = if encoder_available("libx264") {
            Some(H264Encoder::X264)
        } else if encoder_available("libopenh264") {
            Some(H264Encoder::OpenH264)
        } else {
            None
        };
        Self {
            h264,
            hevc: hevc_available(),
        }
    }
}

fn lists_encoder(encoders: &str, name: &str) -> bool {
    encoders
        .lines()
        .any(|line| line.split_whitespace().nth(1) == Some(name))
}

fn tool_available(name: &str) -> bool {
    Command::new(program(name))
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

fn program(name: &str) -> PathBuf {
    let key = format!("CROPPER_{}", name.to_ascii_uppercase());
    env::var_os(key)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(name))
}

pub fn probe(path: &Path) -> Result<MediaInfo, String> {
    let output = Command::new(program("ffprobe"))
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("ffprobe: {error}"))?;

    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr);
        let message = message.lines().last().unwrap_or("unknown error");
        return Err(message.trim().to_string());
    }

    let root: Value =
        serde_json::from_slice(&output.stdout).map_err(|error| format!("ffprobe: {error}"))?;

    let format = &root["format"];
    let mut duration = json_number(&format["duration"]).unwrap_or(0.0);
    let size = json_number(&format["size"]).unwrap_or(0.0) as u64;

    let mut video = None;
    let mut audio = None;
    if let Some(streams) = root["streams"].as_array() {
        for stream in streams {
            let kind = stream["codec_type"].as_str().unwrap_or_default();
            if kind == "video" && video.is_none() {
                let attached_picture = stream["disposition"]["attached_pic"].as_u64() == Some(1);
                if attached_picture {
                    continue;
                }
                if duration <= 0.0 {
                    duration = json_number(&stream["duration"]).unwrap_or(0.0);
                }
                video = Some(VideoInfo {
                    codec: stream["codec_name"].as_str().unwrap_or("video").to_string(),
                    width: stream["width"].as_u64().unwrap_or(0) as u32,
                    height: stream["height"].as_u64().unwrap_or(0) as u32,
                    fps: stream["avg_frame_rate"].as_str().and_then(parse_fraction),
                });
            } else if kind == "audio" && audio.is_none() {
                audio = Some(AudioInfo {
                    codec: stream["codec_name"].as_str().unwrap_or("audio").to_string(),
                    channels: stream["channels"].as_u64().unwrap_or(0) as u32,
                });
            }
        }
    }

    if video.is_none() && audio.is_none() {
        return Err("no audio or video streams found".to_string());
    }

    Ok(MediaInfo {
        duration,
        size,
        video,
        audio,
    })
}

fn json_number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
}

fn parse_fraction(text: &str) -> Option<f64> {
    let (numerator, denominator) = text.split_once('/')?;
    let numerator: f64 = numerator.parse().ok()?;
    let denominator: f64 = denominator.parse().ok()?;
    if denominator <= 0.0 {
        return None;
    }
    let value = numerator / denominator;
    if value.is_finite() && value > 0.0 {
        Some(value)
    } else {
        None
    }
}

pub fn codec_label(codec: &str) -> String {
    match codec {
        "h264" => "H.264".to_string(),
        "hevc" => "H.265".to_string(),
        "vp8" => "VP8".to_string(),
        "vp9" => "VP9".to_string(),
        "av1" => "AV1".to_string(),
        "aac" => "AAC".to_string(),
        "opus" => "Opus".to_string(),
        "vorbis" => "Vorbis".to_string(),
        "mp3" => "MP3".to_string(),
        "flac" => "FLAC".to_string(),
        other => other.to_ascii_uppercase(),
    }
}

// ---------------------------------------------------------------------------
// Time helpers
// ---------------------------------------------------------------------------

pub fn format_timecode(seconds: f64) -> String {
    let millis = if seconds.is_finite() && seconds > 0.0 {
        (seconds * 1000.0).round() as u64
    } else {
        0
    };
    let hours = millis / 3_600_000;
    let minutes = (millis / 60_000) % 60;
    let secs = (millis / 1_000) % 60;
    let ms = millis % 1_000;
    format!("{hours:02}:{minutes:02}:{secs:02}.{ms:03}")
}

/// Compact form used under the player: `02:34` or `1:02:34`.
pub fn format_short(seconds: f64) -> String {
    let total = if seconds.is_finite() && seconds > 0.0 {
        seconds.round() as u64
    } else {
        0
    };
    let hours = total / 3600;
    let minutes = (total / 60) % 60;
    let secs = total % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes:02}:{secs:02}")
    }
}

// ---------------------------------------------------------------------------
// FFmpeg jobs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrimSegment {
    pub start: f64,
    pub end: f64,
}

impl TrimSegment {
    pub fn duration(self) -> f64 {
        (self.end - self.start).max(0.0)
    }
}

#[derive(Debug, Clone)]
pub struct TranscodeJob {
    pub input: PathBuf,
    pub output: PathBuf,
    pub format: OutputFormat,
    pub quality: Quality,
    pub resolution: Resolution,
    pub h264_encoder: H264Encoder,
    /// Ordered clips to concatenate. A single clip uses the fast seek path.
    pub segments: Vec<TrimSegment>,
    pub has_audio: bool,
    /// Duration of the source, used for progress when no clips are set.
    pub source_duration: f64,
}

impl TranscodeJob {
    pub fn output_duration(&self) -> f64 {
        let total: f64 = self.segments.iter().map(|segment| segment.duration()).sum();
        if total > 0.001 {
            total
        } else {
            self.source_duration.max(0.0)
        }
    }

    fn segments(&self) -> Vec<TrimSegment> {
        if self.segments.is_empty() {
            vec![TrimSegment {
                start: 0.0,
                end: self.source_duration.max(0.0),
            }]
        } else {
            self.segments.clone()
        }
    }

    fn is_mp4(&self) -> bool {
        self.output
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("mp4"))
    }

    pub fn build_args(&self) -> Vec<String> {
        let mut args: Vec<String> = vec![
            "-hide_banner".to_string(),
            "-nostdin".to_string(),
            "-y".to_string(),
            "-loglevel".to_string(),
            "error".to_string(),
            "-progress".to_string(),
            "pipe:1".to_string(),
            "-nostats".to_string(),
        ];

        let segments = self.segments();
        let single = segments.len() == 1;

        if single {
            let segment = segments[0];
            if segment.start > 0.001 {
                args.push("-ss".to_string());
                args.push(format!("{:.3}", segment.start));
            }
            args.push("-i".to_string());
            args.push(self.input.to_string_lossy().into_owned());
            if segment.duration() > 0.001 {
                args.push("-t".to_string());
                args.push(format!("{:.3}", segment.duration()));
            }
        } else {
            args.push("-i".to_string());
            args.push(self.input.to_string_lossy().into_owned());
        }

        match self.format {
            OutputFormat::Copy if single => {
                args.extend(["-map", "0", "-c", "copy"].map(str::to_string));
            }
            OutputFormat::Copy => {
                // Concatenating arbitrary cuts requires re-encoding: stream copy
                // can only cut on keyframes and cannot join the pieces again.
                self.push_multi_video(&mut args, &segments);
            }
            OutputFormat::Gif if single => {
                let filter = format!(
                    "[0:v:0]fps={},scale={}:-2:flags=lanczos,split[s0][s1];\
                     [s0]palettegen=max_colors=256:stats_mode=diff[p];\
                     [s1][p]paletteuse=dither=bayer:bayer_scale=5:diff_mode=rectangle",
                    self.quality.gif_fps(),
                    self.quality.gif_width()
                );
                args.extend(["-an", "-filter_complex"].map(str::to_string));
                args.push(filter);
                args.extend(["-loop", "0"].map(str::to_string));
            }
            OutputFormat::Gif => self.push_multi_gif(&mut args, &segments),
            OutputFormat::Mp3 if single => {
                args.extend(["-map", "0:a:0", "-vn"].map(str::to_string));
                self.push_audio_codec(&mut args);
            }
            OutputFormat::Mp3 => self.push_multi_mp3(&mut args, &segments),
            OutputFormat::Mp4
            | OutputFormat::Mp4Hevc
            | OutputFormat::Mkv
            | OutputFormat::MkvHevc
            | OutputFormat::Webm
                if single =>
            {
                args.extend(["-map", "0:v:0", "-map", "0:a:0?"].map(str::to_string));
                self.push_video_codec(&mut args);
                if self.has_audio {
                    self.push_audio_codec(&mut args);
                }
                if self.format == OutputFormat::Mp4 || self.format == OutputFormat::Mp4Hevc {
                    args.extend(["-movflags", "+faststart"].map(str::to_string));
                }
                push_scale(&mut args, self.resolution);
            }
            OutputFormat::Mp4
            | OutputFormat::Mp4Hevc
            | OutputFormat::Mkv
            | OutputFormat::MkvHevc
            | OutputFormat::Webm => self.push_multi_video(&mut args, &segments),
        }

        args.push(self.output.to_string_lossy().into_owned());
        args
    }

    fn push_video_codec(&self, args: &mut Vec<String>) {
        match self.format {
            OutputFormat::Mp4 | OutputFormat::Mkv | OutputFormat::Copy => {
                match self.h264_encoder {
                    H264Encoder::X264 => {
                        args.extend(
                            [
                                "-c:v",
                                self.h264_encoder.name(),
                                "-preset",
                                "medium",
                                "-crf",
                                &self.quality.crf().to_string(),
                                "-pix_fmt",
                                "yuv420p",
                                "-profile:v",
                                "high",
                            ]
                            .map(str::to_string),
                        );
                    }
                    H264Encoder::OpenH264 => {
                        // Fedora's ffmpeg-free build has no libx264. OpenH264
                        // only exposes bitrate-based rate control.
                        args.extend(
                            [
                                "-c:v",
                                self.h264_encoder.name(),
                                "-b:v",
                                self.quality.h264_bitrate(),
                                "-rc_mode",
                                "bitrate",
                                "-allow_skip_frames",
                                "1",
                                "-pix_fmt",
                                "yuv420p",
                                "-profile:v",
                                "high",
                            ]
                            .map(str::to_string),
                        );
                    }
                }
            }
            OutputFormat::Mp4Hevc | OutputFormat::MkvHevc => {
                args.extend(
                    [
                        "-c:v",
                        "libx265",
                        "-preset",
                        "medium",
                        "-crf",
                        &self.quality.hevc_crf().to_string(),
                        "-pix_fmt",
                        "yuv420p",
                        // x265 logs to stderr at info level and would push real
                        // errors out of the captured tail.
                        "-x265-params",
                        "log-level=error",
                    ]
                    .map(str::to_string),
                );
                if self.format == OutputFormat::Mp4Hevc {
                    // `hvc1` keeps QuickTime and Apple devices happy.
                    args.extend(["-tag:v", "hvc1"].map(str::to_string));
                }
            }
            OutputFormat::Webm => {
                args.extend(
                    [
                        "-c:v",
                        "libvpx-vp9",
                        "-crf",
                        &self.quality.vp9_crf().to_string(),
                        "-b:v",
                        "0",
                        "-row-mt",
                        "1",
                        "-deadline",
                        "good",
                        "-cpu-used",
                        "3",
                    ]
                    .map(str::to_string),
                );
            }
            OutputFormat::Gif | OutputFormat::Mp3 => {}
        }
    }

    fn push_audio_codec(&self, args: &mut Vec<String>) {
        match self.format {
            OutputFormat::Mp3 => {
                args.extend(
                    [
                        "-c:a",
                        "libmp3lame",
                        "-b:a",
                        &format!("{}k", self.quality.audio_kbps()),
                    ]
                    .map(str::to_string),
                );
            }
            OutputFormat::Webm => {
                args.extend(
                    [
                        "-c:a",
                        "libopus",
                        "-b:a",
                        &format!("{}k", self.quality.audio_kbps()),
                    ]
                    .map(str::to_string),
                );
            }
            OutputFormat::Gif => {}
            _ => {
                args.extend(["-c:a", "aac"].map(str::to_string));
                args.push("-b:a".to_string());
                args.push(format!("{}k", self.quality.audio_kbps()));
            }
        }
    }

    fn push_multi_video(&self, args: &mut Vec<String>, segments: &[TrimSegment]) {
        let with_audio = self.has_audio;
        let mut parts: Vec<String> = Vec::new();
        for (index, segment) in segments.iter().enumerate() {
            parts.push(format!(
                "[0:v:0]trim=start={:.3}:end={:.3},setpts=PTS-STARTPTS[v{index}]",
                segment.start, segment.end
            ));
            if with_audio {
                parts.push(format!(
                    "[0:a:0]atrim=start={:.3}:end={:.3},asetpts=PTS-STARTPTS[a{index}]",
                    segment.start, segment.end
                ));
            }
        }

        let mut video_label = "cv".to_string();
        if with_audio {
            let inputs: String = (0..segments.len())
                .map(|index| format!("[v{index}][a{index}]"))
                .collect();
            parts.push(format!(
                "{inputs}concat=n={}:v=1:a=1[cv][ca]",
                segments.len()
            ));
        } else {
            let inputs: String = (0..segments.len())
                .map(|index| format!("[v{index}]"))
                .collect();
            parts.push(format!("{inputs}concat=n={}:v=1:a=0[cv]", segments.len()));
        }

        if let Some(height) = self.resolution.height() {
            parts.push(format!("[cv]scale=-2:min(ih\\,{height})[v]"));
            video_label = "v".to_string();
        }

        args.push("-filter_complex".to_string());
        args.push(parts.join(";"));
        args.push("-map".to_string());
        args.push(format!("[{video_label}]"));
        if with_audio {
            args.push("-map".to_string());
            args.push("[ca]".to_string());
        }
        self.push_video_codec(args);
        if with_audio {
            self.push_audio_codec(args);
        } else if self.format.uses_video() {
            args.extend(["-an"].map(str::to_string));
        }
        if matches!(self.format, OutputFormat::Mp4 | OutputFormat::Mp4Hevc)
            || (self.format == OutputFormat::Copy && self.is_mp4())
        {
            args.extend(["-movflags", "+faststart"].map(str::to_string));
        }
    }

    fn push_multi_gif(&self, args: &mut Vec<String>, segments: &[TrimSegment]) {
        let mut parts: Vec<String> = Vec::new();
        for (index, segment) in segments.iter().enumerate() {
            parts.push(format!(
                "[0:v:0]trim=start={:.3}:end={:.3},setpts=PTS-STARTPTS[v{index}]",
                segment.start, segment.end
            ));
        }
        let inputs: String = (0..segments.len())
            .map(|index| format!("[v{index}]"))
            .collect();
        parts.push(format!("{inputs}concat=n={}:v=1:a=0[cat]", segments.len()));
        parts.push(format!(
            "[cat]fps={},scale={}:-2:flags=lanczos,split[s0][s1];\
             [s0]palettegen=max_colors=256:stats_mode=diff[p];\
             [s1][p]paletteuse=dither=bayer:bayer_scale=5:diff_mode=rectangle",
            self.quality.gif_fps(),
            self.quality.gif_width()
        ));
        args.extend(["-an", "-filter_complex"].map(str::to_string));
        args.push(parts.join(";"));
        args.extend(["-loop", "0"].map(str::to_string));
    }

    fn push_multi_mp3(&self, args: &mut Vec<String>, segments: &[TrimSegment]) {
        let mut parts: Vec<String> = Vec::new();
        for (index, segment) in segments.iter().enumerate() {
            parts.push(format!(
                "[0:a:0]atrim=start={:.3}:end={:.3},asetpts=PTS-STARTPTS[a{index}]",
                segment.start, segment.end
            ));
        }
        let inputs: String = (0..segments.len())
            .map(|index| format!("[a{index}]"))
            .collect();
        parts.push(format!("{inputs}concat=n={}:v=0:a=1[ca]", segments.len()));
        args.push("-filter_complex".to_string());
        args.push(parts.join(";"));
        args.extend(["-map", "[ca]", "-vn"].map(str::to_string));
        self.push_audio_codec(args);
    }
}

fn push_scale(args: &mut Vec<String>, resolution: Resolution) {
    if let Some(height) = resolution.height() {
        // The backslash protects the comma inside min() from FFmpeg's filter
        // graph parser.
        args.push("-vf".to_string());
        args.push(format!("scale=-2:min(ih\\,{height})"));
    }
}

#[derive(Debug, Clone)]
pub enum JobEvent {
    Progress {
        fraction: f64,
        speed: Option<String>,
    },
    Done(PathBuf),
    Failed(String),
    Cancelled,
}

#[derive(Clone)]
pub struct JobHandle {
    cancel: Arc<AtomicBool>,
}

impl JobHandle {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

/// Starts FFmpeg on a worker thread and reports progress through `callback`.
pub fn start_job<F>(job: TranscodeJob, callback: F) -> Result<JobHandle, String>
where
    F: Fn(JobEvent) + Send + 'static,
{
    if let Some(parent) = job.output.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }

    let cancel = Arc::new(AtomicBool::new(false));
    let handle = JobHandle {
        cancel: cancel.clone(),
    };

    thread::spawn(move || {
        let args = job.build_args();
        let mut child = match Command::new(program("ffmpeg"))
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        {
            Ok(child) => child,
            Err(error) => {
                callback(JobEvent::Failed(format!("ffmpeg: {error}")));
                return;
            }
        };

        let stderr_lines = Arc::new(Mutex::new(VecDeque::<String>::new()));
        let stderr_reader = child.stderr.take().map(|stderr| {
            let lines = stderr_lines.clone();
            thread::spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    let mut lines = lines.lock().unwrap();
                    if lines.len() >= 40 {
                        lines.pop_front();
                    }
                    lines.push_back(line);
                }
            })
        });

        let total = job.output_duration();
        let mut current_seconds = 0.0f64;
        let mut speed: Option<String> = None;

        if let Some(stdout) = child.stdout.take() {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if cancel.load(Ordering::SeqCst) {
                    stop_child(&mut child);
                    if let Some(reader) = stderr_reader {
                        let _ = reader.join();
                    }
                    let _ = std::fs::remove_file(&job.output);
                    callback(JobEvent::Cancelled);
                    return;
                }

                if let Some(seconds) = progress_seconds(&line) {
                    current_seconds = seconds;
                } else if let Some(value) = line.strip_prefix("speed=") {
                    let value = value.trim();
                    if !value.is_empty() && value != "N/A" {
                        speed = Some(value.to_string());
                    }
                }

                if line.trim() == "progress=continue" || line.trim() == "progress=end" {
                    let fraction = if total > 0.05 {
                        (current_seconds / total).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    callback(JobEvent::Progress {
                        fraction,
                        speed: speed.clone(),
                    });
                }
            }
        }

        let status = child.wait();
        if let Some(reader) = stderr_reader {
            let _ = reader.join();
        }

        if cancel.load(Ordering::SeqCst) {
            let _ = std::fs::remove_file(&job.output);
            callback(JobEvent::Cancelled);
            return;
        }

        match status {
            Ok(status) if status.success() => callback(JobEvent::Done(job.output.clone())),
            Ok(_) | Err(_) => {
                let message = {
                    let lines = stderr_lines.lock().unwrap();
                    let tail: Vec<&str> = lines.iter().rev().take(4).map(String::as_str).collect();
                    let joined = tail
                        .into_iter()
                        .rev()
                        .collect::<Vec<_>>()
                        .join("\n")
                        .trim()
                        .to_string();
                    if joined.is_empty() {
                        "ffmpeg exited with an error".to_string()
                    } else {
                        joined
                    }
                };
                let _ = std::fs::remove_file(&job.output);
                callback(JobEvent::Failed(message));
            }
        }
    });

    Ok(handle)
}

fn stop_child(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// `-progress pipe:1` reports microseconds in both out_time_us and the
/// legacy out_time_ms field.
fn progress_seconds(line: &str) -> Option<f64> {
    let value = line
        .strip_prefix("out_time_us=")
        .or_else(|| line.strip_prefix("out_time_ms="))?;
    let microseconds: f64 = value.trim().parse().ok()?;
    if microseconds < 0.0 {
        return None;
    }
    Some(microseconds / 1_000_000.0)
}

impl fmt::Display for OutputFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(format: OutputFormat) -> TranscodeJob {
        TranscodeJob {
            input: PathBuf::from("/tmp/input.mkv"),
            output: PathBuf::from("/tmp/output.out"),
            format,
            quality: Quality::Standard,
            resolution: Resolution::Original,
            h264_encoder: H264Encoder::X264,
            segments: vec![TrimSegment {
                start: 10.0,
                end: 25.5,
            }],
            has_audio: true,
            source_duration: 60.0,
        }
    }

    #[test]
    fn timecode_formatting() {
        assert_eq!(format_timecode(0.0), "00:00:00.000");
        assert_eq!(format_timecode(65.25), "00:01:05.250");
        assert_eq!(format_timecode(3661.5), "01:01:01.500");
    }

    #[test]
    fn short_format() {
        assert_eq!(format_short(65.4), "01:05");
        assert_eq!(format_short(3661.0), "1:01:01");
    }

    #[test]
    fn mp4_job_has_trim_and_h264() {
        let args = job(OutputFormat::Mp4).build_args();
        assert!(args.windows(2).any(|pair| pair == ["-ss", "10.000"]));
        assert!(args.windows(2).any(|pair| pair == ["-t", "15.500"]));
        assert!(args.contains(&"libx264".to_string()));
        assert!(args.contains(&"+faststart".to_string()));
        assert_eq!(args.last().unwrap(), "/tmp/output.out");
    }

    #[test]
    fn mp4_hevc_uses_libx265_and_hvc1_tag() {
        let args = job(OutputFormat::Mp4Hevc).build_args();
        assert!(args.contains(&"libx265".to_string()));
        assert!(!args.contains(&"libx264".to_string()));
        assert!(args.windows(2).any(|pair| pair == ["-tag:v", "hvc1"]));
        assert!(args.contains(&"+faststart".to_string()));
        assert!(args.contains(&"aac".to_string()));
    }

    #[test]
    fn mkv_hevc_uses_libx265_without_mp4_tag() {
        let args = job(OutputFormat::MkvHevc).build_args();
        assert!(args.contains(&"libx265".to_string()));
        assert!(!args.contains(&"hvc1".to_string()));
        assert!(!args.contains(&"+faststart".to_string()));
    }

    #[test]
    fn hevc_quality_uses_its_own_crf_scale() {
        assert_eq!(Quality::High.hevc_crf(), 22);
        assert_eq!(Quality::Standard.hevc_crf(), 27);
        assert_eq!(Quality::Small.hevc_crf(), 32);
    }

    fn x264_codecs() -> Codecs {
        Codecs {
            h264: Some(H264Encoder::X264),
            hevc: true,
        }
    }

    #[test]
    fn hevc_formats_are_hidden_without_libx265() {
        let all = OutputFormat::available(x264_codecs());
        assert_eq!(all.len(), OUTPUT_FORMATS.len());
        assert!(all.contains(&OutputFormat::Mp4Hevc));

        let without_hevc = OutputFormat::available(Codecs {
            hevc: false,
            ..x264_codecs()
        });
        assert_eq!(without_hevc.len(), OUTPUT_FORMATS.len() - 2);
        assert!(!without_hevc.iter().any(|format| format.is_hevc()));
        assert!(without_hevc.contains(&OutputFormat::Mp4));
        assert!(without_hevc.contains(&OutputFormat::Mkv));
        assert_eq!(OutputFormat::MkvHevc.without_hevc(), OutputFormat::Mkv);
    }

    #[test]
    fn h264_formats_are_hidden_without_an_h264_encoder() {
        let formats = OutputFormat::available(Codecs {
            h264: None,
            hevc: true,
        });
        assert!(!formats.contains(&OutputFormat::Mp4));
        assert!(!formats.contains(&OutputFormat::Mkv));
        assert!(formats.contains(&OutputFormat::Webm));
        assert!(formats.contains(&OutputFormat::Copy));
    }

    #[test]
    fn openh264_fallback_uses_bitrate_control() {
        let mut job = job(OutputFormat::Mp4);
        job.h264_encoder = H264Encoder::OpenH264;
        let args = job.build_args();
        assert!(args.contains(&"libopenh264".to_string()));
        assert!(!args.contains(&"libx264".to_string()));
        assert!(!args.contains(&"crf".to_string()));
        assert!(args.windows(2).any(|pair| pair == ["-rc_mode", "bitrate"]));
    }

    #[test]
    fn encoder_list_detection() {
        let list = "Encoders:\n V..... libx264   H.264\n V..... libx265   H.265 / HEVC\n";
        assert!(lists_encoder(list, "libx265"));
        assert!(lists_encoder(list, "libx264"));
        assert!(!lists_encoder(list, "libsvtav1"));
        assert!(!lists_encoder(" V..... libx265foo something", "libx265"));
    }

    #[test]
    fn copy_job_does_not_reencode() {
        let args = job(OutputFormat::Copy).build_args();
        assert!(args.windows(2).any(|pair| pair == ["-c", "copy"]));
        assert!(!args.contains(&"libx264".to_string()));
    }

    #[test]
    fn webm_uses_vp9_and_opus() {
        let args = job(OutputFormat::Webm).build_args();
        assert!(args.contains(&"libvpx-vp9".to_string()));
        assert!(args.contains(&"libopus".to_string()));
    }

    #[test]
    fn gif_has_no_audio_and_builds_palette() {
        let args = job(OutputFormat::Gif).build_args();
        assert!(args.contains(&"-an".to_string()));
        assert!(args.iter().any(|argument| argument.contains("palettegen")));
        assert!(args.contains(&"-loop".to_string()));
        // FFmpeg maps the filter graph output itself; an extra -map would add
        // a second video stream that the GIF muxer rejects.
        assert!(!args.windows(2).any(|pair| pair == ["-map", "0:v:0"]));
    }

    #[test]
    fn mp3_is_audio_only() {
        let args = job(OutputFormat::Mp3).build_args();
        assert!(args.contains(&"-vn".to_string()));
        assert!(args.contains(&"libmp3lame".to_string()));
    }

    #[test]
    fn resolution_adds_scaling_filter() {
        let mut job = job(OutputFormat::Mp4);
        job.resolution = Resolution::Fhd1080;
        let args = job.build_args();
        let index = args.iter().position(|argument| argument == "-vf").unwrap();
        assert_eq!(args[index + 1], "scale=-2:min(ih\\,1080)");
    }

    #[test]
    fn extension_follows_format() {
        let input = Path::new("/tmp/clip.MOV");
        assert_eq!(OutputFormat::Mp4.extension(input), "mp4");
        assert_eq!(OutputFormat::Mp4Hevc.extension(input), "mp4");
        assert_eq!(OutputFormat::MkvHevc.extension(input), "mkv");
        assert_eq!(OutputFormat::Copy.extension(input), "mov");
        assert_eq!(OutputFormat::Mp3.extension(input), "mp3");
    }

    #[test]
    fn progress_parsing() {
        assert_eq!(progress_seconds("out_time_us=1500000"), Some(1.5));
        assert_eq!(progress_seconds("out_time_ms=2500000"), Some(2.5));
        assert_eq!(progress_seconds("speed=1.2x"), None);
    }

    fn multi_job(format: OutputFormat, has_audio: bool) -> TranscodeJob {
        let mut job = job(format);
        job.segments = vec![
            TrimSegment {
                start: 2.0,
                end: 4.0,
            },
            TrimSegment {
                start: 7.0,
                end: 10.0,
            },
        ];
        job.has_audio = has_audio;
        job
    }

    fn filter_graph(args: &[String]) -> &str {
        let index = args
            .iter()
            .position(|argument| argument == "-filter_complex")
            .expect("filter graph");
        &args[index + 1]
    }

    #[test]
    fn multi_segment_video_uses_trim_and_concat() {
        let args = multi_job(OutputFormat::Mp4, true).build_args();
        let filter = filter_graph(&args);
        assert!(filter.contains("[0:v:0]trim=start=2.000:end=4.000,setpts=PTS-STARTPTS[v0]"));
        assert!(filter.contains("[0:v:0]trim=start=7.000:end=10.000,setpts=PTS-STARTPTS[v1]"));
        assert!(filter.contains("[0:a:0]atrim=start=2.000:end=4.000,asetpts=PTS-STARTPTS[a0]"));
        assert!(filter.contains("concat=n=2:v=1:a=1[cv][ca]"));
        assert!(args.windows(2).any(|pair| pair == ["-map", "[cv]"]));
        assert!(args.windows(2).any(|pair| pair == ["-map", "[ca]"]));
        // The fast single-clip seek path must not be used for a montage.
        assert!(!args.windows(2).any(|pair| pair == ["-ss", "2.000"]));
        assert!(!args.contains(&"-t".to_string()));
    }

    #[test]
    fn multi_segment_without_audio_concats_video_only() {
        let args = multi_job(OutputFormat::Mkv, false).build_args();
        let filter = filter_graph(&args);
        assert!(filter.contains("concat=n=2:v=1:a=0[cv]"));
        assert!(!filter.contains("atrim"));
        assert!(args.contains(&"-an".to_string()));
    }

    #[test]
    fn multi_segment_mp3_concats_audio_only() {
        let args = multi_job(OutputFormat::Mp3, true).build_args();
        let filter = filter_graph(&args);
        assert!(filter.contains("concat=n=2:v=0:a=1[ca]"));
        assert!(args.windows(2).any(|pair| pair == ["-map", "[ca]"]));
        assert!(args.contains(&"-vn".to_string()));
    }

    #[test]
    fn output_duration_uses_segments() {
        assert_eq!(job(OutputFormat::Mp4).output_duration(), 15.5);
        let mut job = job(OutputFormat::Mp4);
        job.segments.clear();
        assert_eq!(job.output_duration(), 60.0);
    }
}
