#!/bin/sh

echo "Starting funasr offline mode in the background..."
nohup bash run_server.sh \
  --download-model-dir /workspace/models \
  --vad-dir damo/speech_fsmn_vad_zh-cn-16k-common-onnx \
  --model-dir damo/speech_paraformer-large-vad-punc_asr_nat-zh-cn-16k-common-vocab8404-onnx  \
  --punc-dir damo/punc_ct-transformer_cn-en-common-vocab471067-large-onnx \
  --lm-dir damo/speech_ngram_lm_zh-cn-ai-wesp-fst \
  --itn-dir thuduj12/fst_itn_zh \
  --certfile 0 \
  --hotword /workspace/models/hotwords.txt > log.txt 2>&1 &

APP_PID=$!
echo "Background started with PID: $APP_PID"

cleanup() {
  echo "Caught Signal! Sending SIGTERM to background process..."
  kill -TERM "$APP_PID"
  wait "$APP_PID"
  echo "Background process stopped. Exiting."
}

trap 'cleanup' SIGTERM SIGINT

echo "Tailing log.txt to keep container alive..."
tail -f --sleep-interval=5 log.txt
