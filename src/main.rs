use std::io::{self, Write};
use std::sync::Arc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use clap::{Args, Parser, Subcommand};
use cpal::StreamConfig;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio_tungstenite::{connect_async, tungstenite::protocol::Message};
use wl_clipboard_rs::copy::{MimeType, Options, Source};

/// FunASR 交互式语音识别客户端
#[derive(Parser)]
#[command(name = "oratio")]
#[command(about = "speech recognition client, now support FunASR offline mode", long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    Run(RunArgs),
}

#[derive(Args)]
struct RunArgs {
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

    /// ASR service config path or identifier
    #[arg(long, default_value = "_demo_")]
    asr_service_config: String,
}

/// FunASR 配置消息 (首次连接)
/// 参考文档: https://github.com/modelscope/FunASR/blob/main/runtime/docs/websocket_protocol_zh.md
#[derive(Serialize, Debug)]
struct ConfigMessage {
    /// 推理模式: "offline"-离线文件转写, "online"-实时语音识别, "2pass"-实时+离线纠错
    mode: String,
    /// 流式模型延迟配置: [5,10,5]表示600ms音频+300ms回看+300ms前瞻
    chunk_size: Vec<u32>,
    /// 音频采样率(Hz)
    audio_fs: u32,
    /// 音频文件名(不含扩展名)
    wav_name: String,
    /// 音频格式: "pcm"或其他格式如"mp3","mp4"
    wav_format: String,
    /// 是否正在说话: true-开始说话, false-断句尾点
    is_speaking: bool,
    /// 热词配置字符串, 格式: "{"热词1":权重1,"热词2":权重2}"
    hotwords: String,
    /// 是否启用反向文本归一化(默认true)
    itn: bool,
}

/// FunASR 结束标志消息
/// 参考文档: https://github.com/modelscope/FunASR/blob/main/runtime/docs/websocket_protocol_zh.md
#[derive(Serialize, Debug)]
struct EndMessage {
    /// 是否正在说话: false表示音频结束
    is_speaking: bool,
}

/// FunASR 响应消息格式
/// 参考文档: https://github.com/modelscope/FunASR/blob/main/runtime/docs/websocket_protocol_zh.md
#[allow(dead_code)]
#[derive(Deserialize, Debug)]
struct ResponseMessage {
    /// 推理模式: "offline"/"2pass-online"/"2pass-offline"
    #[serde(default)]
    mode: String,
    /// 识别结果文本
    #[serde(default)]
    text: String,
    /// 是否为最终结果(offline模式永远为false)
    #[serde(default)]
    is_final: bool,
    /// 时间戳信息(ms), 格式: "[[100,200],[200,500]]"
    #[serde(default)]
    timestamp: Option<String>,
    /// 音频文件名
    #[serde(default)]
    wav_name: String,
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
            resample_audio(&mono_samples, input_sample_rate, 16000)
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
        let rms = calculate_rms(samples);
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

// 计算音频的RMS值来检测音量
fn calculate_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }

    let sum_of_squares: f32 = samples.iter().map(|&s| s * s).sum();
    (sum_of_squares / samples.len() as f32).sqrt()
}

// 简单的线性插值重采样
fn resample_audio(input: &[f32], input_rate: u32, output_rate: u32) -> Vec<f32> {
    if input_rate == output_rate {
        return input.to_vec();
    }

    let ratio = input_rate as f64 / output_rate as f64;
    let output_len = (input.len() as f64 / ratio) as usize;
    let mut output = Vec::with_capacity(output_len);

    for i in 0..output_len {
        let src_index = i as f64 * ratio;
        let src_index_floor = src_index.floor() as usize;
        let src_index_ceil = (src_index_floor + 1).min(input.len() - 1);

        if src_index_floor >= input.len() {
            break;
        }

        let frac = src_index - src_index_floor as f64;
        let sample = if src_index_ceil == src_index_floor {
            input[src_index_floor]
        } else {
            let a = input[src_index_floor];
            let b = input[src_index_ceil];
            a + (b - a) * frac as f32
        };

        output.push(sample);
    }

    output
}

fn convert_f32_to_pcm16(samples: &[f32]) -> Vec<u8> {
    let mut pcm_data = Vec::with_capacity(samples.len() * 2);

    for &sample in samples {
        // 确保样本在有效范围内
        let clamped = sample.clamp(-1.0, 1.0);
        let pcm_sample = (clamped * 32767.0) as i16;
        pcm_data.extend_from_slice(&pcm_sample.to_le_bytes());
    }

    pcm_data
}

fn save_wav_file(
    samples: &[f32],
    sample_rate: u32,
    filename: &str,
    friendly: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };

    let mut writer = hound::WavWriter::create(filename, spec)?;

    for &sample in samples {
        // 确保音频质量
        let sample_i16 = (sample.clamp(-1.0, 1.0) * 32767.0) as i16;
        writer.write_sample(sample_i16)?;
    }

    writer.finalize()?;
    if friendly {
        println!(
            "💾 音频已保存到: {} ({:.2} 秒, {} 样本)",
            filename,
            samples.len() as f32 / sample_rate as f32,
            samples.len()
        );
    }
    Ok(())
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

async fn connect_funasr(
    friendly: bool,
) -> Result<
    (
        futures_util::stream::SplitSink<
            tokio_tungstenite::WebSocketStream<
                tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
            >,
            Message,
        >,
        futures_util::stream::SplitStream<
            tokio_tungstenite::WebSocketStream<
                tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
            >,
        >,
    ),
    Box<dyn std::error::Error>,
> {
    let url = "ws://127.0.0.1:10095";
    if friendly {
        println!("🌐 正在连接到 FunASR 服务器: {}", url);
    }

    let (ws_stream, _) = connect_async(url).await?;
    if friendly {
        println!("✅ WebSocket 连接成功！");
    }

    let (write, read) = ws_stream.split();
    Ok((write, read))
}

async fn process_audio_recognition(
    samples: Vec<f32>,
    write: &mut futures_util::stream::SplitSink<
        tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        Message,
    >,
    read: &mut futures_util::stream::SplitStream<
        tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
    >,
    should_copy_to_clipboard: bool,
    output_path: Option<&str>,
    friendly: bool,
) -> Result<String, Box<dyn std::error::Error>> {
    if samples.is_empty() {
        return Err("没有录制到音频数据".into());
    }

    if friendly && samples.len() < 8000 {
        println!("⚠️ 录音时间较短 ({:.2}秒)", samples.len() as f32 / 16000.0);
    }

    // 如果指定了输出路径，则保存音频文件
    if let Some(path) = output_path {
        if let Err(e) = save_wav_file(&samples, 16000, path, friendly) {
            eprintln!("❌ 保存音频文件失败: {}", e);
        }
    }

    // 发送配置消息
    let config_msg = ConfigMessage {
        mode: "offline".to_string(),
        chunk_size: vec![5, 10, 5],
        audio_fs: 16000,
        wav_name: "my".to_string(),
        wav_format: "pcm".to_string(),
        is_speaking: true,
        hotwords: "".to_string(),
        itn: true,
    };

    let config_json = serde_json::to_string(&config_msg)?;
    write.send(Message::Text(config_json.into())).await?;

    // 发送音频数据
    let pcm_data = convert_f32_to_pcm16(&samples);
    write.send(Message::Binary(pcm_data.into())).await?;

    // 发送结束标志
    let end_msg = EndMessage { is_speaking: false };
    let end_json = serde_json::to_string(&end_msg)?;
    write.send(Message::Text(end_json.into())).await?;

    // 等待识别结果
    let timeout = tokio::time::timeout(Duration::from_secs(15), async {
        while let Some(message) = read.next().await {
            match message {
                Ok(Message::Text(text)) => {
                    match serde_json::from_str::<ResponseMessage>(&text) {
                        Ok(response) => {
                            if !response.text.trim().is_empty() {
                                let result_text = response.text.trim().to_string();

                                if should_copy_to_clipboard {
                                    // 复制到剪贴板
                                    match copy_to_clipboard(&result_text) {
                                        Ok(_) => {
                                            if friendly {
                                                println!("📋 识别结果已复制到剪贴板")
                                            }
                                        }
                                        Err(e) => eprintln!("❌ 复制到剪贴板失败: {}", e),
                                    }
                                }

                                return Ok(result_text);
                            }
                        }
                        Err(_) => {
                            // 忽略非识别结果的消息
                        }
                    }
                }
                Ok(Message::Close(_)) => {
                    return Err("连接已关闭".into());
                }
                Err(e) => {
                    return Err(format!("消息接收错误: {}", e).into());
                }
                _ => {}
            }
        }
        Err("没有收到识别结果".into())
    })
    .await;

    match timeout {
        Ok(result) => result,
        Err(_) => Err("等待识别结果超时".into()),
    }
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
    should_copy_to_clipboard: bool,
    output_path: Option<&str>,
    friendly: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let (mut write, mut read) = connect_funasr(friendly).await?;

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

            match process_audio_recognition(
                samples,
                &mut write,
                &mut read,
                should_copy_to_clipboard,
                output_path,
                friendly,
            )
            .await
            {
                Ok(result) => {
                    // 默认直接输出结果
                    // 如果是 friendly 模式且不复制到剪贴板，则格式化输出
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
    should_copy_to_clipboard: bool,
    save_audio_path: Option<&str>,
    friendly: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let (mut write, mut read) = connect_funasr(friendly).await?;

    if friendly {
        println!("🎯 自动录音识别模式");
        println!(
            "🔇 静音阈值: {:.3}",
            *audio_buffer.silence_threshold.lock().unwrap()
        );
        println!("⏱️ 静音持续时间: {:.1} 秒", silence_duration.as_secs_f32());
        println!("🎙️ 开始监听音频...\n");

        // 等待检测到音频活动
        println!("👂 等待音频输入...");
    }

    // 开始录音
    audio_buffer.start_recording();

    // 等待有音频输入
    while !audio_buffer.has_audio() {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    if friendly {
        println!("🎵 检测到音频，开始录制...");
    }

    // 等待静音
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

    match process_audio_recognition(
        samples,
        &mut write,
        &mut read,
        should_copy_to_clipboard,
        save_audio_path,
        friendly,
    )
    .await
    {
        Ok(result) => {
            // 默认直接输出结果
            // 如果是 friendly 模式且不复制到剪贴板，则格式化输出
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

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();

    match &cli.command {
        Commands::Run(args) => {
            if args.friendly {
                println!("🎤 FunASR 语音识别客户端");
            }

            if args.asr_service_config != "_demo_" {
                eprintln!(
                    "❌ asr service config is not supported yet, now only support default value '_demo_'"
                );
                return Ok(());
            }

            let (_stream, audio_buffer) =
                setup_audio_device(args.silence_threshold, args.friendly).await?;
            let silence_duration = Duration::from_secs_f32(args.silence_duration);

            if args.interactive {
                run_interactive_mode(
                    _stream,
                    audio_buffer,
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
                    args.copy_to_clipboard,
                    args.save_audio_path.as_deref(),
                    args.friendly,
                )
                .await?;
            }
        }
    }

    Ok(())
}
