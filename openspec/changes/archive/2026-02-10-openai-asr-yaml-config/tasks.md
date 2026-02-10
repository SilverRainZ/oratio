## 1. CLI + Config Scaffolding

- [x] 1.1 Remove `--asr-service-config` and introduce `oratio run --config <path>` (required)
- [x] 1.2 Add new Rust config module with `OratioConfigV1` + `asr` provider config structs (serde + version validation)
- [x] 1.3 Enforce unknown-field rejection for YAML config (fail fast with user-visible error)
- [x] 1.4 Add an example config file (YAML v1) under `artifact/` and update README usage examples

## 2. JSON Schema Generation (for YAML tooling)

- [x] 2.1 Add `schemars` derives for config types and implement JSON Schema generation
- [x] 2.2 Add CLI command `oratio config schema` that prints the JSON Schema to stdout
- [x] 2.3 (Optional) Add `--output <path>` to write schema to a file for editor integration
- [x] 2.4 Document how to reference the schema from YAML tooling (e.g., YAML Language Server / VS Code)

## 3. Provider Abstraction + FunASR Migration

- [x] 3.1 Introduce an `AsrProvider` abstraction (trait + result type) used by the `run` flow
- [x] 3.2 Refactor existing FunASR implementation into a provider module without changing behavior
- [x] 3.3 Move FunASR connection/protocol fields (e.g., `ws_url`, `mode`, `chunk_size`, `itn`) into YAML config and wire them into the FunASR provider
- [x] 3.4 Add basic sanity checks for FunASR config (missing `ws_url`, invalid URL format, etc.)

## 4. OpenAI Audio Transcriptions Provider

- [x] 4.1 Add `async-openai` dependency and implement an OpenAI provider that calls Audio transcriptions (ASR only)
- [x] 4.2 Implement in-memory WAV packaging for recorded samples (16kHz mono PCM16) for OpenAI upload
- [x] 4.3 Support `asr.openai.base_url` and `asr.openai.api_key_env` (read key from env; fail fast if missing)
- [x] 4.4 Map optional request parameters from config (`language`, `prompt`, `temperature`) and return transcription text

## 5. Wiring, Errors, and Verification

- [x] 5.1 Wire provider selection (`asr.provider`) into the main recognition path and ensure output behavior matches existing flow
- [x] 5.2 Ensure OpenAI provider does not perform translation and does not introduce `--audio-file`
- [x] 5.3 Add minimal unit tests for config parsing/versioning/unknown-field rejection and schema generation output shape
- [x] 5.4 Run `cargo test` (and `cargo run -- -h`) to verify build and CLI help output
