# YAML Config

## Purpose

Define Oratio's YAML configuration format (version 1), including validation rules and provider/model selection.

## Requirements

### Requirement: Load configuration from YAML file
Oratio MUST load its ASR configuration from a YAML file provided by the user at runtime.

#### Scenario: Config file loads successfully
- **WHEN** the user runs `oratio run --config ./oratio.yaml` and the file contains a valid version 1 configuration
- **THEN** oratio uses the configuration to select and configure the ASR provider for that run

#### Scenario: Config file is missing or unreadable
- **WHEN** the user runs `oratio run --config ./missing.yaml` (or the file is unreadable)
- **THEN** oratio exits with a non-zero status and prints an error indicating the config file could not be read

### Requirement: Default config path resolution
If `--config` is not provided, oratio MUST try to find a configuration file in a default search order:
1) `$XDG_CONFIG_HOME/oratio/oratio.yaml` (or `~/.config/oratio/oratio.yaml` when `XDG_CONFIG_HOME` is not set)
2) `./oratio.yaml`

#### Scenario: Config is loaded from user config directory
- **WHEN** the user runs `oratio run` without `--config` and `~/.config/oratio/oratio.yaml` exists
- **THEN** oratio loads `~/.config/oratio/oratio.yaml`

#### Scenario: Config is loaded from current directory as fallback
- **WHEN** the user runs `oratio run` without `--config`, `~/.config/oratio/oratio.yaml` does not exist, and `./oratio.yaml` exists
- **THEN** oratio loads `./oratio.yaml`

### Requirement: Configuration format and versioning
The configuration MUST be YAML and MUST include a top-level `version` field.

For this change, the only supported version MUST be `1`.

#### Scenario: Unsupported config version
- **WHEN** the config file contains `version: 2`
- **THEN** oratio exits with a non-zero status and prints an error indicating the config version is unsupported

### Requirement: Reject unknown configuration fields
Oratio MUST reject unknown fields in the YAML configuration to prevent silent typos and misconfiguration.

#### Scenario: Unknown field is present
- **WHEN** the config file contains an unrecognized key (for example `asr.opneai` instead of `asr.openai`)
- **THEN** oratio exits with a non-zero status and prints an error indicating an unknown field exists

### Requirement: Select ASR model via config
The configuration MUST include `asr.use`, and it MUST reference an existing `models[].name`.

#### Scenario: Selected model exists
- **WHEN** `asr.use` is set to `openai-official` and there is a `models[]` entry with `name: openai-official`
- **THEN** oratio uses that model entry to configure recognition

#### Scenario: Selected model does not exist
- **WHEN** `asr.use` references a name that is not present in `models[].name`
- **THEN** oratio exits with a non-zero status and prints an error indicating the selected model is unknown

### Requirement: Support multiple ASR model entries
The configuration MUST include a top-level `models` array.

Each `models[]` entry MUST include:
- `name` (required): unique identifier for selection
- `provider` (required): one of `funasr` or `openai`

#### Scenario: Duplicate model names
- **WHEN** two entries in `models[]` have the same `name`
- **THEN** oratio exits with a non-zero status and prints an error indicating the duplicate name

### Requirement: FunASR model configuration
When the selected model's `provider` is `funasr`, that `models[]` entry MUST include:
- `wsUrl` (required): the WebSocket URL to the FunASR runtime (example: `ws://127.0.0.1:10095`)

The configuration MUST support optional FunASR protocol fields used by oratio, including `mode`, `chunkSize`, and `itn`.

#### Scenario: FunASR WebSocket URL is applied
- **WHEN** `asr.use` references a FunASR model and its `wsUrl` is set to `ws://127.0.0.1:10095`
- **THEN** oratio connects to that URL when starting recognition

### Requirement: OpenAI model configuration
When the selected model's `provider` is `openai`, that `models[]` entry MUST include:
- `model` (required): the transcription model identifier

The configuration MUST support the following OpenAI fields:
- `apiBase` (optional): OpenAI API base URL for official or OpenAI-compatible endpoints
- `apiKeyEnv` (optional): the environment variable name to read the API key from (default: `OPENAI_API_KEY`)

The configuration MUST support optional parameters including `language`, `prompt`, and `temperature`.

#### Scenario: Missing API key environment variable
- **WHEN** `asr.use` references an OpenAI model and the environment variable referenced by its `apiKeyEnv` is not set
- **THEN** oratio exits with a non-zero status and prints an error indicating the API key is missing

### Requirement: Generate JSON Schema for the YAML configuration
Oratio MUST provide a way to output a JSON Schema that describes the YAML configuration structure, so that users can reference it from YAML tooling (validation and auto-complete).

#### Scenario: Schema is printed to stdout
- **WHEN** the user runs `oratio config schema`
- **THEN** oratio prints the JSON Schema document to stdout

