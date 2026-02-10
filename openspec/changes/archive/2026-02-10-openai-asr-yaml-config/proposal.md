## Why

当前 `oratio` 仅支持硬编码的 FunASR offline WebSocket（且 `--asr-service-config` 仍是占位符），无法让用户在不同 ASR 后端之间切换；同时缺少可被编辑器校验/补全的配置体验，导致“能用但不好配、不好扩展”。

## What Changes

- **BREAKING**：移除/替换现有 `--asr-service-config` 方案，统一改为从单一 YAML 配置文件读取 ASR 配置（一步到位迁移，不做兼容层）。
- 引入强类型的配置结构（Rust struct + `serde`），并使用 YAML 作为唯一配置格式。
- 将 FunASR 相关参数（如 `ws_url`、`mode`、`chunk_size`、`itn` 等）从代码中抽出进入 YAML 配置。
- 集成 `async-openai`，新增 OpenAI Audio ASR（transcriptions）后端：
  - 仅做 ASR（转写），不做 translations、文件转写（`--audio-file`）等非主线能力。
  - 支持在 YAML 中配置 `base_url`（用于官方或 OpenAI-compatible 端点）。
  - API Key 不写入配置文件，改为在 YAML 中配置环境变量名（例如 `OPENAI_API_KEY`），运行时读取。
  - 允许配置基础参数（如 `model`、`language`、`prompt`、`temperature`；具体默认值在设计阶段确定）。
- 自动生成配置的 JSON Schema（由 config 类型推导生成），用于：
  - 作为 YAML DSL schema 被编辑器引用，提升用户编写 YAML 的体验（校验/补全/错误提示）。
  -（可选）通过 CLI 子命令输出 schema 文件/内容，便于分发与更新。

## Capabilities

### New Capabilities

- `yaml-config`: 使用单一 YAML 配置文件驱动 oratio 的 ASR provider 选择与参数，并基于强类型配置自动生成 JSON Schema，方便用户在编辑器中引用/校验/补全。
- `openai-asr`: 通过 `async-openai` 调用 OpenAI Audio transcriptions API，将麦克风音频转写为文本；支持在 YAML 中配置 `base_url`、模型与基础推理参数，并从环境变量读取 API key。

### Modified Capabilities

<!-- None (no existing specs in openspec/specs/) -->

## Impact

- CLI 入口与参数需要调整：新增 `--config <path>`（或等价机制），并删除/弃用现有的 `--asr-service-config`。
- 代码结构将从单文件 `src/main.rs` 逐步拆分为可测试的模块（例如 config 解析、provider 抽象、FunASR/OpenAI 实现）。
- 新增依赖：`async-openai`、YAML 解析（如 `serde_yaml`）、JSON Schema 生成（如 `schemars`）等。
- 需要更新 README/示例配置，并提供 schema 的获取/引用方式（例如生成到固定路径或通过命令输出）。

