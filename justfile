default:
    @just -l

manage-funasr-offline *param:
    @cd artifact/deployment/docker/funasr-offline && just {{param}}

install-git-hooks:
    # installing pre-commit
    @cp .git/hooks/pre-commit .git/hooks/pre-commit-$(date +%Y%m%d%H%M%S).bak || echo "No pre-commit hook found"
    @cp scripts/pre-commit-hook.sh .git/hooks/pre-commit
    @chmod +x .git/hooks/pre-commit || echo "Failed to set pre-commit hook executable"

    @echo "Git hooks updated successfully"
