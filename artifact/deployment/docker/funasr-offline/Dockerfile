FROM registry.cn-hangzhou.aliyuncs.com/funasr_repo/funasr:funasr-runtime-sdk-cpu-0.4.7

WORKDIR /workspace/FunASR/runtime

EXPOSE 10095

COPY entrypoint_x_oratio.sh .

ENTRYPOINT ["./entrypoint_x_oratio.sh"]