#!/bin/sh
#
# Git Pre-Commit Hook for a Rust Project
#
# 1. 检查是否有 Rust 相关文件 (.rs, Cargo.toml, Cargo.lock) 被修改。
# 2. 如果没有，则跳过所有检查。
# 3. 如果有，则以 'pre-commit' 框架的风格运行所有检查。

# --- 配置 ---
# 定义颜色以便输出
GREEN='\033[0;32m'
RED='\033[0;31m'
NC='\033[0m' # No Color

echo "Running Git Pre-Commit Hook..."

# --- 核心逻辑：检查文件变动 ---
# 使用 git diff 获取暂存文件列表，然后用 grep 筛选。
# -q (quiet): 找到匹配项后立即退出，不输出内容。
# -E (extended-regexp): 使用扩展正则表达式，以便使用 `|` (或)。
# 正则表达式匹配以 .rs 结尾的文件，或完整文件名为 Cargo.toml/Cargo.lock/build.rs 的文件。
if ! git diff --name-only --cached | grep -q -E '\.rs$|^Cargo\.toml$|^Cargo\.lock$|^build\.rs$'; then
    echo "No Rust-related files staged for commit. Skipping Cargo checks."
    exit 0 # 正常退出，允许提交
fi

# 如果脚本执行到这里，说明有 Rust 文件变动，需要进行检查。
echo "Rust files changed. Running Cargo checks..."
echo "" # 添加空行以美化格式

# --- 辅助函数和检查流程 ---
# 仅在需要时才创建临时文件和定义辅助函数
LOG_FILE=$(mktemp)
trap 'rm -f "$LOG_FILE"' EXIT # 确保脚本退出时删除临时文件

# 用法: run_check "检查项的描述" "要执行的命令"
run_check() {
    DESCRIPTION=$1
    COMMAND_TO_RUN=$2

    printf "%-55s" "$DESCRIPTION"

    if eval "$COMMAND_TO_RUN" > "$LOG_FILE" 2>&1; then
        printf "[${GREEN}Passed${NC}]\n"
    else
        printf "[${RED}Failed${NC}]\n"
        echo "------------------------- OUTPUT -------------------------"
        cat "$LOG_FILE"
        echo "----------------------------------------------------------"
        exit 1 # 以错误码退出，中止 git commit
    fi
}

# --- 执行所有检查 ---
run_check "Checking formatting (cargo fmt)" "cargo fmt -- --check"
run_check "Checking for compilation errors (cargo check)" "cargo check --all-targets"
run_check "Linting with Clippy (cargo clippy)" "cargo clippy --all-targets -- -D warnings"
run_check "Running tests (cargo test)" "cargo test --all-targets"

echo ""
echo "${GREEN}All checks passed. Proceeding with commit.${NC}"

# 脚本正常退出
exit 0