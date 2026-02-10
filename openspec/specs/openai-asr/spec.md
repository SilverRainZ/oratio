# OpenAI ASR

## Purpose

Provide an OpenAI Audio transcriptions backend for Oratio's microphone ASR flow.

## Requirements

### Requirement: Transcribe microphone audio using OpenAI Audio transcriptions
When the selected ASR model (`asr.use`) has `provider: openai`, oratio MUST transcribe the recorded microphone audio using the OpenAI Audio transcriptions API.

The provider MUST return recognized text as a UTF-8 string.

#### Scenario: Successful transcription
- **WHEN** the user records speech and the OpenAI API returns a transcription text response
- **THEN** oratio outputs the transcription text as the recognition result

### Requirement: Only ASR (no translation)
The OpenAI provider MUST implement transcription (ASR) only and MUST NOT perform translation as part of this change.

#### Scenario: User speaks Chinese
- **WHEN** the user speaks Chinese and the provider is `openai`
- **THEN** oratio returns the transcription in the spoken language (not an English translation)

### Requirement: Apply OpenAI request parameters from config
The OpenAI provider MUST construct the transcription request using the parameters from the selected `models[]` OpenAI entry, including:
- `apiBase` (when provided)
- `model`
- `language` (when provided)
- `prompt` (when provided)
- `temperature` (when provided)

#### Scenario: Custom base URL is used
- **WHEN** the selected OpenAI model's `apiBase` is set to a custom endpoint
- **THEN** oratio sends the transcription request to that base URL

### Requirement: Fail fast on missing API key
If the API key cannot be read from the environment variable referenced by the selected OpenAI model's `apiKeyEnv`, the OpenAI provider MUST fail fast and return a user-visible error.

#### Scenario: API key is not configured
- **WHEN** the selected OpenAI model's `apiKeyEnv` is `OPENAI_API_KEY` and `OPENAI_API_KEY` is not set in the environment
- **THEN** oratio exits with a non-zero status and prints an error indicating which environment variable is missing

