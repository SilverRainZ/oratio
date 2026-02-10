## Context

`oratio` 当前的 ASR 后端（FunASR offline WebSocket）在 `src/main.rs` 中硬编码，且 `--asr-service-config` 仍为占位符；这使得：
- 无法在不同 ASR 后端之间切换（例如 OpenAI Audio transcriptions）
- 配置缺少结构化与校验能力（用户体验差、扩展困难）

本变更的目标是在不改变麦克风录音主流程的前提下，引入：
- 单一 YAML 配置文件作为运行时配置来源
- 强类型配置（Rust struct + `serde`）与自动 JSON Schema 生成（供 YAML tooling 引用）
- ASR provider 抽象，使 FunASR 与 OpenAI 可通过配置切换

## Goals / Non-Goals

**Goals:**
- 引入 `--config <path>`：`oratio run` 从 YAML 加载 version 1 配置并选择 ASR provider。
- 将 FunASR 连接与协议参数从硬编码迁移到 YAML 配置。
- 新增 OpenAI provider：使用 `async-openai` 调用 Audio transcriptions API 获取转写文本。
- 通过 config 类型自动生成 JSON Schema，并提供 CLI 命令输出（用于 YAML 校验/补全）。
- 保持现有麦克风录音、静音检测、输出/剪贴板行为主流程不变（仅替换“识别后端”）。

**Non-Goals:**
- 不做 translations（翻译成英文）。
- 不新增 `--audio-file` 文件转写入口。
- 不引入兼容层来保留旧的 `--asr-service-config` 行为（一步到位迁移到 YAML）。
- 不在本次变更中重做/重构音频采集策略（采样率转换、静音阈值算法等保持现状）。

## Decisions

### 1) 配置格式：YAML + 强类型解析
- 选择 YAML 作为唯一配置格式，使用 `serde_yaml` 解析到强类型结构体。
- 配置结构使用显式版本号（`version: 1`），并在解析后进行版本校验。
- 对配置 struct 采用 `deny_unknown_fields` 风格的约束（或等价手段），确保未知字段直接报错，避免 typo 静默生效。

**Alternatives considered**
- TOML：Rust 生态很好，但用户更常用 YAML 与其 tooling（尤其是 schema 校验）。
- JSON：schema 一致性好，但可读性/可写性较差。

### 2) Provider 抽象：统一“录音 → 文本”的接口
- 引入 provider 抽象（例如 `trait AsrProvider { async fn transcribe(&self, samples: &[f32]) -> Result<String> }`）。
- `run` 命令在录音结束后只调用 provider，避免把 FunASR/OpenAI 逻辑散落在 `main.rs`。

**Alternatives considered**
- 继续用 if/else 分支在 `main.rs` 中扩展：短期快，但可维护性差、后续 provider 增加困难。

### 3) OpenAI 集成：`async-openai` + in-memory WAV
- 使用 `async-openai` 构造 audio transcriptions 请求。
- 由于录音输出为 16kHz 单声道 PCM（`f32` → PCM16），OpenAI 请求侧采用“内存中生成 WAV”方式：
  - 将 samples 转换为 PCM16
  - 使用 `hound` 写入 `Cursor<Vec<u8>>` 生成 WAV bytes
  - 作为 multipart 文件上传给 transcriptions API
- OpenAI API key 不写入 YAML：在 YAML 中配置 `api_key_env`（默认 `OPENAI_API_KEY`），运行时从环境变量读取。
- 支持 `base_url` 可配置，以兼容官方与 OpenAI-compatible 端点。

**Alternatives considered**
- 直接把 PCM bytes 作为 raw 上传：兼容性与 API 要求不确定，WAV 更通用也更容易调试。
- 依赖外部临时文件：实现简单但会引入更多 IO 与清理问题。

### 4) JSON Schema 生成：从 config 类型自动推导
- 使用 `schemars`（或同类库）对 config 类型派生 `JsonSchema`，生成 JSON Schema 文档。
- CLI 提供 `oratio config schema` 输出 schema（stdout），便于用户生成本地文件并在编辑器中引用。

**Alternatives considered**
- 手写 schema：容易漂移、维护成本高。
- 仅在仓库内提交生成的 schema 文件：对用户友好，但需要制定更新流程；可作为后续增强，优先保证“可生成”能力。

## Risks / Trade-offs

- [模型标识/参数随时间变化] → 配置将 `model` 作为必填字符串字段，不在代码中硬编码默认值；示例配置提供推荐值。
- [YAML 配置复杂度上升] → schema 校验与 `deny_unknown_fields` 降低误配风险，并提供清晰错误信息。
- [增加依赖与二进制体积] → 依赖仅限于配置解析、schema、OpenAI 客户端等必要部分；保持 provider 模块边界清晰。
- [网络请求失败导致体验下降] → 对 OpenAI provider 的错误进行用户可理解的提示（缺 key、连接失败、API 错误等）。

## Migration Plan

1. 修改 CLI：`oratio run` 新增 `--config <path>`，删除 `--asr-service-config`。
2. 新增示例配置（例如 `artifact/config/oratio.example.yaml`）与 README 更新。
3. 实现 `oratio config schema`，并在 README 中说明如何生成/引用 schema（YAML language server / VS Code）。
4. 实现 provider 抽象 + FunASR provider 迁移 + OpenAI provider 新增。

## Open Questions

- schema 文档是否需要固定输出路径（随发布版本一起分发）还是仅提供 CLI 生成即可？
- 是否需要把部分 `run` 参数（如静音阈值/持续时间）也纳入 YAML 配置（本次先不做）？

