use std::io::{self, Write};
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;

use cpal::StreamConfig;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio_tungstenite::{connect_async, tungstenite::protocol::Message};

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

/// 音频缓冲区，支持动态采样率
#[derive(Clone)]
struct AudioBuffer {
    samples: Arc<Mutex<Vec<f32>>>,
    is_recording: Arc<Mutex<bool>>,
    input_sample_rate: Arc<Mutex<u32>>,
    input_channels: Arc<Mutex<u16>>,
}

impl AudioBuffer {
    fn new() -> Self {
        Self {
            samples: Arc::new(Mutex::new(Vec::new())),
            is_recording: Arc::new(Mutex::new(false)),
            input_sample_rate: Arc::new(Mutex::new(44100)),
            input_channels: Arc::new(Mutex::new(2)),
        }
    }

    fn set_input_format(&self, sample_rate: u32, channels: u16) {
        *self.input_sample_rate.lock().unwrap() = sample_rate;
        *self.input_channels.lock().unwrap() = channels;
    }

    fn start_recording(&self) {
        *self.is_recording.lock().unwrap() = true;
        self.samples.lock().unwrap().clear();
        println!("🔴 开始录音...");
    }

    fn stop_recording(&self) -> Vec<f32> {
        *self.is_recording.lock().unwrap() = false;
        let samples = self.samples.lock().unwrap().clone();
        println!(
            "⏸️ 停止录音，录制了 {:.2} 秒",
            samples.len() as f32 / 16000.0
        );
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

        // 添加到缓冲区
        self.samples.lock().unwrap().extend_from_slice(&resampled);
    }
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
    println!(
        "💾 音频已保存到: {} ({:.2} 秒, {} 样本)",
        filename,
        samples.len() as f32 / sample_rate as f32,
        samples.len()
    );
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("🎤 FunASR 交互式录音识别客户端");
    println!("📋 使用方法：按 Enter 开始录音，再按 Enter 停止录音并获取识别结果");
    println!("🚪 输入 'quit' 或 'exit' 退出程序\n");

    // 音频设备初始化
    let host = cpal::default_host();
    let device = host.default_input_device().ok_or("未找到音频输入设备")?;

    println!("📱 使用音频设备: {}", device.name()?);

    let config = device.default_input_config()?;
    println!("📊 原始设备配置: {:?}", config);

    // 获取设备的原始配置
    let input_sample_rate = config.sample_rate().0;
    let input_channels = config.channels();

    println!(
        "🔧 输入格式: {}Hz, {} 声道",
        input_sample_rate, input_channels
    );
    println!("🎯 输出格式: 16000Hz, 1 声道 (自动转换)");

    let stream_config = StreamConfig {
        channels: input_channels,
        sample_rate: config.sample_rate(),
        buffer_size: cpal::BufferSize::Fixed(1024), // 增大缓冲区提高质量
    };

    let audio_buffer = AudioBuffer::new();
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

    // 启动音频录制
    stream.play()?;
    println!("🎵 音频设备已就绪\n");

    // 连接到 FunASR WebSocket 服务器 (不使用 SSL)
    let url = "ws://127.0.0.1:10095";
    println!("🌐 正在连接到 FunASR 服务器: {}", url);

    let (ws_stream, _) = connect_async(url).await?;
    println!("✅ WebSocket 连接成功！");

    let (mut write, mut read) = ws_stream.split();

    println!("🎯 开始交互式录音识别");
    println!("💡 按 Enter 键开始/停止录音，输入 'quit' 退出\n");

    // 主交互循环
    loop {
        print!("🎙️ 按 Enter 开始录音 (或输入 'quit' 退出): ");
        io::stdout().flush()?;

        let mut input = String::new();
        io::stdin().read_line(&mut input)?;
        let input = input.trim();

        if input == "quit" || input == "exit" {
            println!("👋 再见！");
            break;
        }

        if input.is_empty() {
            // 开始录音
            audio_buffer.start_recording();

            print!("🔴 录音中... 按 Enter 停止: ");
            io::stdout().flush()?;

            let mut input = String::new();
            io::stdin().read_line(&mut input)?;

            // 停止录音并获取数据
            let samples = audio_buffer.stop_recording();

            if samples.is_empty() {
                println!("❌ 没有录制到音频数据，请重试");
                continue;
            }

            if samples.len() < 8000 {
                // 少于0.5秒
                println!(
                    "⚠️ 录音时间太短 ({:.2}秒)，建议录制至少1秒",
                    samples.len() as f32 / 16000.0
                );
            }

            // 保存为 my.wav
            if let Err(e) = save_wav_file(&samples, 16000, "my.wav") {
                eprintln!("❌ 保存音频文件失败: {}", e);
                continue;
            }

            // 首先发送配置消息（与Python客户端对齐）
            let config_msg = ConfigMessage {
                mode: "offline".to_string(),   // 与Python参数一致
                chunk_size: vec![5, 10, 5],    // [5,10,5] 标准配置
                audio_fs: 16000,               // 音频采样率
                wav_name: "my".to_string(),    // WAV文件名
                wav_format: "pcm".to_string(), // PCM格式
                is_speaking: true,             // 开始说话标志
                hotwords: "".to_string(),      // 空热词
                itn: true,                     // 启用反向文本归一化
            };

            let config_json = serde_json::to_string(&config_msg)?;
            println!("📤 发送配置: {}", config_json);
            write.send(Message::Text(config_json.into())).await?;

            // 发送音频数据到服务器
            let pcm_data = convert_f32_to_pcm16(&samples);
            println!("📤 发送音频数据... ({} 字节)", pcm_data.len());

            if let Err(e) = write.send(Message::Binary(pcm_data.into())).await {
                eprintln!("❌ 发送音频失败: {}", e);
                continue;
            }

            // 发送结束标志（与Python客户端一致）
            let end_msg = EndMessage { is_speaking: false };
            let end_json = serde_json::to_string(&end_msg)?;
            println!("📤 发送结束标志: {}", end_json);
            write.send(Message::Text(end_json.into())).await?;

            // 等待并显示识别结果
            println!("⏳ 等待识别结果...");

            // 创建一个超时机制
            let timeout = tokio::time::timeout(Duration::from_secs(15), async {
                while let Some(message) = read.next().await {
                    match message {
                        Ok(Message::Text(text)) => {
                            match serde_json::from_str::<ResponseMessage>(&text) {
                                Ok(response) => {
                                    if !response.text.trim().is_empty() {
                                        println!("\n🎯 ===== 识别结果 =====");
                                        println!("📝 内容: {}", response.text);
                                        println!("🏷️  模式: {}", response.mode);
                                        println!("✅ 完成: {}", response.is_final);
                                        println!("📁 文件: {}", response.wav_name);
                                        if let Some(timestamp) = &response.timestamp {
                                            println!("⏰ 时间戳: {}", timestamp);
                                        }
                                        println!("=====================\n");
                                        return Ok(());
                                    }
                                }
                                Err(_) => {
                                    if !text.trim().is_empty() && !text.contains("heartbeat") {
                                        println!("📨 服务器消息: {}", text);
                                    }
                                }
                            }
                        }
                        Ok(Message::Binary(data)) => {
                            println!("📦 收到二进制数据: {} 字节", data.len());
                        }
                        Ok(Message::Close(_)) => {
                            println!("🔌 连接已关闭");
                            return Err("连接关闭");
                        }
                        Err(e) => {
                            eprintln!("❌ 消息接收错误: {}", e);
                            return Err("接收错误");
                        }
                        _ => {}
                    }
                }
                Err("没有收到消息")
            })
            .await;

            match timeout {
                Ok(Ok(_)) => {
                    // 成功收到识别结果
                }
                Ok(Err(e)) => {
                    eprintln!("❌ 处理消息时出错: {}", e);
                }
                Err(_) => {
                    println!("⏰ 等待识别结果超时，请重试");
                }
            }
        } else {
            println!("❓ 未知命令，请按 Enter 开始录音或输入 'quit' 退出");
        }
    }

    println!("🎯 程序结束");
    Ok(())
}
