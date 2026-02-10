use std::time::Duration;

use async_trait::async_trait;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio_tungstenite::{connect_async, tungstenite::protocol::Message};

use crate::audio::convert_f32_to_pcm16;
use crate::config::FunasrModelConfig;

use super::{AsrProvider, AsrResult};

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

type WsStream =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
type WsWrite = futures_util::stream::SplitSink<WsStream, Message>;
type WsRead = futures_util::stream::SplitStream<WsStream>;

pub struct FunasrProvider {
    ws_url: String,
    mode: String,
    chunk_size: Vec<u32>,
    hotwords: String,
    itn: bool,
    friendly: bool,
    connection: Option<(WsWrite, WsRead)>,
}

impl FunasrProvider {
    pub fn new(config: &FunasrModelConfig, friendly: bool) -> Self {
        Self {
            ws_url: config.ws_url.clone(),
            mode: config.mode.clone(),
            chunk_size: config.chunk_size.clone(),
            hotwords: config.hotwords.clone(),
            itn: config.itn,
            friendly,
            connection: None,
        }
    }

    async fn ensure_connected(&mut self) -> AsrResult<()> {
        if self.connection.is_some() {
            return Ok(());
        }

        if self.friendly {
            println!("🌐 正在连接到 FunASR 服务器: {}", self.ws_url);
        }

        let (ws_stream, _) = connect_async(&self.ws_url).await?;
        if self.friendly {
            println!("✅ WebSocket 连接成功！");
        }

        let (write, read) = ws_stream.split();
        self.connection = Some((write, read));
        Ok(())
    }
}

#[async_trait(?Send)]
impl AsrProvider for FunasrProvider {
    async fn transcribe(&mut self, samples: &[f32]) -> AsrResult<String> {
        if samples.is_empty() {
            return Err(
                std::io::Error::new(std::io::ErrorKind::InvalidInput, "no audio samples").into(),
            );
        }

        self.ensure_connected().await?;
        let (write, read) = self
            .connection
            .as_mut()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::Other, "missing connection"))?;

        // 发送配置消息
        let config_msg = ConfigMessage {
            mode: self.mode.clone(),
            chunk_size: self.chunk_size.clone(),
            audio_fs: 16000,
            wav_name: "my".to_string(),
            wav_format: "pcm".to_string(),
            is_speaking: true,
            hotwords: self.hotwords.clone(),
            itn: self.itn,
        };

        let config_json = serde_json::to_string(&config_msg)?;
        write.send(Message::Text(config_json.into())).await?;

        // 发送音频数据
        let pcm_data = convert_f32_to_pcm16(samples);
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
                        if let Ok(response) = serde_json::from_str::<ResponseMessage>(&text) {
                            if !response.text.trim().is_empty() {
                                return Ok(response.text.trim().to_string());
                            }
                        }
                    }
                    Ok(Message::Close(_)) => {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::ConnectionAborted,
                            "connection closed",
                        )
                        .into());
                    }
                    Err(e) => {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::ConnectionAborted,
                            format!("message receive error: {e}"),
                        )
                        .into());
                    }
                    _ => {}
                }
            }
            Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "no recognition result received",
            )
            .into())
        })
        .await;

        match timeout {
            Ok(result) => result,
            Err(_) => Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "waiting for recognition result timed out",
            )
            .into()),
        }
    }
}
