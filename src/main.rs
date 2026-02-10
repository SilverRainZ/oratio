mod asr;
mod audio;
mod config;

use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use clap::{Args, Parser, Subcommand};
use cpal::StreamConfig;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use wl_clipboard_rs::copy::{MimeType, Options, Source};

use crate::asr::AsrProvider;
use crate::config::OratioConfigV1;

/// FunASR / OpenAI ASR client
#[derive(Parser)]
#[command(name = "oratio")]
#[command(about = "speech recognition client", long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    Run(RunArgs),
    Config(ConfigArgs),
}

#[derive(Args)]
struct ConfigArgs {
    #[command(subcommand)]
    command: ConfigCommands,
}

#[derive(Subcommand)]
enum ConfigCommands {
    /// Print JSON Schema for the YAML config
    Schema(SchemaArgs),
}

#[derive(Args)]
struct SchemaArgs {
    /// Write schema to a file instead of stdout
    #[arg(long)]
    output: Option<PathBuf>,
}

#[derive(Args)]
struct RunArgs {
    /// YAML config path (version 1). If omitted, tries:
    /// 1) ~/.config/oratio/oratio.yaml (or $XDG_CONFIG_HOME/oratio/oratio.yaml)
    /// 2) ./oratio.yaml
    #[arg(long)]
    config: Option<PathBuf>,

    /// [CLI] interactive mode - manually control the start and stop of recording
    #[arg(long)]
    interactive: bool,

    /// friendly mode - show some interactive tips
    #[arg(long)]
    friendly: bool,

    /// silence threshold - if the audio is below this value, it is considered silent
    #[arg(long, default_value = "0.10")]
    silence_threshold: f32,

    /// silence duration - if the audio is silent for this duration, the recording will be stopped
    #[arg(long, default_value = "2.0")]
    silence_duration: f32,

    /// save audio file - if specified, the recording will be saved as a WAV file
    #[arg(long)]
    save_audio_path: Option<String>,

    /// copy the recognition result to the clipboard
    #[arg(long)]
    copy_to_clipboard: bool,
}

/// 音频缓冲区，支持动态采样率和音量检测
#[derive(Clone)]
struct AudioBuffer {
    samples: Arc<Mutex<Vec<f32>>>,
    is_recording: Arc<Mutex<bool>>,
    input_sample_rate: Arc<Mutex<u32>>,
    input_channels: Arc<Mutex<u16>>,
    last_audio_time: Arc<Mutex<Option<Instant>>>,
    silence_threshold: Arc<Mutex<f32>>,
    friendly: Arc<Mutex<bool>>,
}

impl AudioBuffer {
    fn new(silence_threshold: f32, friendly: bool) -> Self {
        Self {
            samples: Arc::new(Mutex::new(Vec::new())),
            is_recording: Arc::new(Mutex::new(false)),
            input_sample_rate: Arc::new(Mutex::new(44100)),
            input_channels: Arc::new(Mutex::new(2)),
            last_audio_time: Arc::new(Mutex::new(None)),
            silence_threshold: Arc::new(Mutex::new(silence_threshold)),
            friendly: Arc::new(Mutex::new(friendly)),
        }
    }

    fn set_input_format(&self, sample_rate: u32, channels: u16) {
        *self.input_sample_rate.lock().unwrap() = sample_rate;
        *self.input_channels.lock().unwrap() = channels;
    }

    fn start_recording(&self) {
        *self.is_recording.lock().unwrap() = true;
        self.samples.lock().unwrap().clear();
        *self.last_audio_time.lock().unwrap() = Some(Instant::now());
        if *self.friendly.lock().unwrap() {
            println!("🔴 开始录音...");
        }
    }

    fn stop_recording(&self) -> Vec<f32> {
        *self.is_recording.lock().unwrap() = false;
        let samples = self.samples.lock().unwrap().clone();
        if *self.friendly.lock().unwrap() {
            println!(
                "⏸️ 停止录音，录制了 {:.2} 秒",
                samples.len() as f32 / 16000.0
            );
        }
        samples
    }

    fn push_samples(&self, new_samples: &[f32]) {
        if !*self.is_recording.lock().unwrap() {
            return;
        }

        let input_channels = *self.input_channels.lock().unwrap();
        let input_sample_rate = *self.input_sample_rate.lock().unwrap();

        // 转换为单声道
        let mono_samples: Vec<f32> = if input_channels == 2 {
            new_samples
                .chunks(2)
                .map(|chunk| {
                    if chunk.len() == 2 {
                        (chunk[0] + chunk[1]) / 2.0
                    } else {
                        chunk[0]
                    }
                })
                .collect()
        } else {
            new_samples.to_vec()
        };

        // 重采样到 16kHz (如果需要)
        let resampled = if input_sample_rate != 16000 {
            audio::resample_audio(&mono_samples, input_sample_rate, 16000)
        } else {
            mono_samples
        };

        // 检测音频活动
        let has_audio = self.detect_audio_activity(&resampled);
        if has_audio {
            *self.last_audio_time.lock().unwrap() = Some(Instant::now());
        }

        // 添加到缓冲区
        self.samples.lock().unwrap().extend_from_slice(&resampled);
    }

    fn detect_audio_activity(&self, samples: &[f32]) -> bool {
        let threshold = *self.silence_threshold.lock().unwrap();
        let rms = audio::calculate_rms(samples);
        rms > threshold
    }

    fn should_stop_auto_recording(&self, silence_duration: Duration) -> bool {
        if let Some(last_time) = *self.last_audio_time.lock().unwrap() {
            last_time.elapsed() > silence_duration
        } else {
            false
        }
    }

    fn has_audio(&self) -> bool {
        !self.samples.lock().unwrap().is_empty()
    }
}

async fn setup_audio_device(
    silence_threshold: f32,
    friendly: bool,
) -> Result<(impl StreamTrait, AudioBuffer), Box<dyn std::error::Error>> {
    let host = cpal::default_host();
    let device = host.default_input_device().ok_or("未找到音频输入设备")?;

    if friendly {
        println!("📱 使用音频设备: {}", device.name()?);
    }

    let config = device.default_input_config()?;

    if friendly {
        println!("📊 原始设备配置: {:?}", config);
    }

    let input_sample_rate = config.sample_rate().0;
    let input_channels = config.channels();

    if friendly {
        println!(
            "🔧 输入格式: {}Hz, {} 声道",
            input_sample_rate, input_channels
        );
        println!("🎯 输出格式: 16000Hz, 1 声道 (自动转换)");
    }

    let stream_config = StreamConfig {
        channels: input_channels,
        sample_rate: config.sample_rate(),
        buffer_size: cpal::BufferSize::Fixed(1024),
    };

    let audio_buffer = AudioBuffer::new(silence_threshold, friendly);
    audio_buffer.set_input_format(input_sample_rate, input_channels);
    let buffer_clone = audio_buffer.clone();

    let stream = device.build_input_stream(
        &stream_config,
        move |data: &[f32], _: &cpal::InputCallbackInfo| {
            buffer_clone.push_samples(data);
        },
        move |err| {
            eprintln!("❌ 音频流错误: {}", err);
        },
        None,
    )?;

    stream.play()?;
    if friendly {
        println!("🎵 音频设备已就绪\n");
    }

    Ok((stream, audio_buffer))
}

fn copy_to_clipboard(text: &str) -> Result<(), Box<dyn std::error::Error>> {
    let opts = Options::new();
    opts.copy(
        Source::Bytes(text.as_bytes().to_vec().into()),
        MimeType::Autodetect,
    )?;

    Ok(())
}

async fn run_interactive_mode(
    _stream: impl StreamTrait,
    audio_buffer: AudioBuffer,
    provider: &mut dyn AsrProvider,
    should_copy_to_clipboard: bool,
    output_path: Option<&str>,
    friendly: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    if friendly {
        println!("🎯 交互式录音识别模式");
        println!("💡 按 Enter 键开始/停止录音，输入 'quit' 退出\n");
    }

    loop {
        if friendly {
            print!("🎙️ 按 Enter 开始录音 (或输入 'quit' 退出): ");
            io::stdout().flush()?;
        }

        let mut input = String::new();
        io::stdin().read_line(&mut input)?;
        let input = input.trim();

        if input == "quit" || input == "exit" {
            if friendly {
                println!("👋 再见！");
            }
            break;
        }

        if input.is_empty() {
            audio_buffer.start_recording();

            if friendly {
                print!("🔴 录音中... 按 Enter 停止: ");
                io::stdout().flush()?;
            }

            let mut input = String::new();
            io::stdin().read_line(&mut input)?;

            let samples = audio_buffer.stop_recording();
            if friendly && samples.len() < 8000 {
                println!("⚠️ 录音时间较短 ({:.2}秒)", samples.len() as f32 / 16000.0);
            }

            if let Some(path) = output_path {
                if let Err(e) = audio::save_wav_file(&samples, 16000, path, friendly) {
                    eprintln!("❌ 保存音频文件失败: {}", e);
                }
            }

            match provider.transcribe(&samples).await {
                Ok(result) => {
                    if should_copy_to_clipboard {
                        match copy_to_clipboard(&result) {
                            Ok(_) => {
                                if friendly {
                                    println!("📋 识别结果已复制到剪贴板")
                                }
                            }
                            Err(e) => eprintln!("❌ 复制到剪贴板失败: {}", e),
                        }
                    }

                    if friendly && !should_copy_to_clipboard {
                        println!("\n🎯 ===== 识别结果 =====");
                        println!("📝 内容: {}", result);
                        println!("=====================\n");
                    } else {
                        println!("{}", result);
                    }
                }
                Err(e) => {
                    eprintln!("❌ 识别失败: {}", e);
                }
            }
        } else if friendly {
            println!("❓ 未知命令，请按 Enter 开始录音或输入 'quit' 退出");
        }
    }

    Ok(())
}

async fn run_auto_mode(
    _stream: impl StreamTrait,
    audio_buffer: AudioBuffer,
    silence_duration: Duration,
    provider: &mut dyn AsrProvider,
    should_copy_to_clipboard: bool,
    save_audio_path: Option<&str>,
    friendly: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    if friendly {
        println!("🎯 自动录音识别模式");
        println!(
            "🔇 静音阈值: {:.3}",
            *audio_buffer.silence_threshold.lock().unwrap()
        );
        println!("⏱️ 静音持续时间: {:.1} 秒", silence_duration.as_secs_f32());
        println!("🎙️ 开始监听音频...\n");

        println!("👂 等待音频输入...");
    }

    audio_buffer.start_recording();

    while !audio_buffer.has_audio() {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    if friendly {
        println!("🎵 检测到音频，开始录制...");
    }

    loop {
        tokio::time::sleep(Duration::from_millis(100)).await;

        if audio_buffer.should_stop_auto_recording(silence_duration) {
            break;
        }
    }

    if friendly {
        println!("🔇 检测到静音，停止录制...");
    }
    let samples = audio_buffer.stop_recording();
    if friendly && samples.len() < 8000 {
        println!("⚠️ 录音时间较短 ({:.2}秒)", samples.len() as f32 / 16000.0);
    }

    if let Some(path) = save_audio_path {
        if let Err(e) = audio::save_wav_file(&samples, 16000, path, friendly) {
            eprintln!("❌ 保存音频文件失败: {}", e);
        }
    }

    match provider.transcribe(&samples).await {
        Ok(result) => {
            if should_copy_to_clipboard {
                match copy_to_clipboard(&result) {
                    Ok(_) => {
                        if friendly {
                            println!("📋 识别结果已复制到剪贴板")
                        }
                    }
                    Err(e) => eprintln!("❌ 复制到剪贴板失败: {}", e),
                }
            }

            if friendly && !should_copy_to_clipboard {
                println!("\n🎯 ===== 识别结果 =====");
                println!("📝 内容: {}", result);
                println!("=====================\n");
            } else {
                println!("{}", result);
            }
        }
        Err(e) => {
            eprintln!("❌ 识别失败: {}", e);
        }
    }

    Ok(())
}

fn write_schema(output: Option<PathBuf>) -> Result<(), Box<dyn std::error::Error>> {
    let schema = OratioConfigV1::json_schema();
    let json = serde_json::to_string_pretty(&schema)?;

    if let Some(path) = output {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, json)?;
    } else {
        println!("{json}");
    }

    Ok(())
}

fn default_user_config_path() -> Option<PathBuf> {
    if let Ok(xdg_config_home) = std::env::var("XDG_CONFIG_HOME") {
        let xdg_config_home = xdg_config_home.trim();
        if !xdg_config_home.is_empty() {
            return Some(
                PathBuf::from(xdg_config_home)
                    .join("oratio")
                    .join("oratio.yaml"),
            );
        }
    }

    if let Ok(home) = std::env::var("HOME") {
        let home = home.trim();
        if !home.is_empty() {
            return Some(
                PathBuf::from(home)
                    .join(".config")
                    .join("oratio")
                    .join("oratio.yaml"),
            );
        }
    }

    None
}

fn resolve_config_path(explicit: Option<PathBuf>) -> Result<PathBuf, Box<dyn std::error::Error>> {
    if let Some(path) = explicit {
        return Ok(path);
    }

    let mut candidates = Vec::new();
    if let Some(path) = default_user_config_path() {
        candidates.push(path);
    }
    candidates.push(PathBuf::from("oratio.yaml"));

    for candidate in &candidates {
        if candidate.exists() {
            return Ok(candidate.clone());
        }
    }

    let candidates_msg = candidates
        .iter()
        .map(|p| format!("'{}'", p.display()))
        .collect::<Vec<_>>()
        .join(", ");

    Err(format!(
        "no config file found. tried: {candidates_msg}. provide --config <path> or create a config file."
    )
    .into())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();

    match &cli.command {
        Commands::Run(args) => {
            if args.friendly {
                println!("🎤 Oratio 语音识别客户端");
            }

            let config_path = resolve_config_path(args.config.clone())?;
            if args.friendly {
                println!("🧾 配置文件: {}", config_path.display());
            }

            let config = OratioConfigV1::load_from_path(&config_path)?;
            let mut provider = asr::build_provider(&config, args.friendly)?;

            let (_stream, audio_buffer) =
                setup_audio_device(args.silence_threshold, args.friendly).await?;
            let silence_duration = Duration::from_secs_f32(args.silence_duration);

            if args.interactive {
                run_interactive_mode(
                    _stream,
                    audio_buffer,
                    provider.as_mut(),
                    args.copy_to_clipboard,
                    args.save_audio_path.as_deref(),
                    args.friendly,
                )
                .await?;
            } else {
                run_auto_mode(
                    _stream,
                    audio_buffer,
                    silence_duration,
                    provider.as_mut(),
                    args.copy_to_clipboard,
                    args.save_audio_path.as_deref(),
                    args.friendly,
                )
                .await?;
            }
        }
        Commands::Config(args) => match &args.command {
            ConfigCommands::Schema(schema_args) => {
                write_schema(schema_args.output.clone())?;
            }
        },
    }

    Ok(())
}
