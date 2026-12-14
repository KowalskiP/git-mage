#!/usr/bin/env bash
set -euo pipefail

output="$(cd "${1:?Pass the Tauri bundle output directory}" && pwd)"
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT

check_git_tools() (
    local root="$1" tools
    tools="$(find "$root/usr/lib" -type d -name git-tools)"
    test -x "$tools/bin/git"
    test -x "$tools/bin/git-lfs"
    export PATH="$tools/bin:/usr/bin:/bin"
    export GIT_CONFIG_NOSYSTEM=1
    export HOME="$root/test-home"
    mkdir "$HOME"
    unset GIT_CONFIG_GLOBAL GIT_EXEC_PATH GIT_TEMPLATE_DIR

    [[ "$(git --version)" == 'git version 2.56.1' ]]
    [[ "$(git lfs version)" == 'git-lfs/3.7.1 '* ]]
    [[ "$(git --exec-path)" == "$tools/libexec/git-core" ]]
    git init -q "$HOME/repo"
    test -f "$HOME/repo/.git/hooks/pre-commit.sample"
    git -C "$HOME/repo" lfs install --local
    git -C "$HOME/repo" lfs track '*.bin'
    printf 'bundled lfs\n' > "$HOME/repo/content.bin"
    git -C "$HOME/repo" add .gitattributes content.bin
    git -C "$HOME/repo" show :content.bin | grep -q '^version https://git-lfs.github.com/spec/v1$'
)

shopt -s nullglob
debs=("$output"/deb/*.deb)
images=("$output"/appimage/*.AppImage)
[[ "${#debs[@]}" == 1 && "${#images[@]}" == 1 ]]
dpkg-deb -x "${debs[0]}" "$scratch/deb"
check_git_tools "$scratch/deb"
(
    cd "$scratch"
    "${images[0]}" --appimage-extract >/dev/null
)
for launcher in "$scratch/squashfs-root/AppRun" "$scratch/squashfs-root/AppRun.wrapped"; do
    if [[ -e "$launcher" ]]; then
        mode="$(stat -Lc '%a' "$launcher")"
        if (( (8#$mode & 005) != 005 )); then
            echo "AppImage launcher must be readable and executable by all users: $launcher" >&2
            exit 1
        fi
    fi
done
check_git_tools "$scratch/squashfs-root"
