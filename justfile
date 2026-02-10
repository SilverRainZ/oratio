default:
    @just -l

manage-funasr-offline *param:
    @cd artifact/deployment/docker/funasr-offline && just {{param}}

gen-config-schema:
    @CARGO_HOME="${CARGO_HOME:-/tmp/oratio-cargo}" cargo run --quiet -- config schema --output artifact/config/oratio.schema.json

install-user-config:
    @mkdir -p "${XDG_CONFIG_HOME:-$HOME/.config}/oratio"
    @cp artifact/config/oratio.example.yaml "${XDG_CONFIG_HOME:-$HOME/.config}/oratio/oratio.yaml"
    @CARGO_HOME="${CARGO_HOME:-/tmp/oratio-cargo}" cargo run --quiet -- config schema --output "${XDG_CONFIG_HOME:-$HOME/.config}/oratio/oratio.schema.json"

install-git-hooks:
    # installing pre-commit
    @cp .git/hooks/pre-commit .git/hooks/pre-commit-$(date +%Y%m%d%H%M%S).bak || echo "No pre-commit hook found"
    @cp scripts/pre-commit-hook.sh .git/hooks/pre-commit
    @chmod +x .git/hooks/pre-commit || echo "Failed to set pre-commit hook executable"

    @echo "Git hooks updated successfully"
