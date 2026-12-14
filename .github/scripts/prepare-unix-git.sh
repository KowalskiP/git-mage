#!/usr/bin/env bash
set -euo pipefail

git_version=2.56.1
lfs_version=3.7.1
git_checksum=f0b0bf89264b9bd2e1c640363e7529643989da76281600473c50745cd34a607f
lfs_source_checksum=8f56058622edfea1d111e50e9844ef2f5ce670b2dbe4d55d48e765c943af4351
workspace="$(cd "$(dirname "$0")/../.." && pwd)"
destination="$workspace/src-tauri/git-tools"
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT

case "$(uname -s):$(uname -m)" in
    Darwin:arm64)
        lfs_platform=darwin-arm64
        lfs_extension=zip
        lfs_checksum=76260fb34f4ee622ff0a66b857e5954aa49c7e343a92e57a1ec4a760618c94b2
        ;;
    Darwin:x86_64)
        lfs_platform=darwin-amd64
        lfs_extension=zip
        lfs_checksum=b5b1b641c0648c83661fa9eda991cd3eff945264dabc2cdf411a80dfe7ec0970
        ;;
    Linux:x86_64)
        lfs_platform=linux-amd64
        lfs_extension=tar.gz
        lfs_checksum=1c0b6ee5200ca708c5cebebb18fdeb0e1c98f1af5c1a9cba205a4c0ab5a5ec08
        ;;
    *)
        echo 'Unsupported Git bundle platform' >&2
        exit 1
        ;;
esac

if [[ "$lfs_platform" == darwin-* ]]; then
    export MACOSX_DEPLOYMENT_TARGET=12.0
fi

cd "$scratch"
download() {
    curl --fail --silent --show-error --location --retry 3 "$1/$2" --output "$2"
    printf '%s  %s\n' "$3" "$2" | shasum -a 256 -c -
}

git_archive="git-$git_version.tar.xz"
lfs_archive="git-lfs-$lfs_platform-v$lfs_version.$lfs_extension"
lfs_source_archive="git-lfs-v$lfs_version.tar.gz"
lfs_release="https://github.com/git-lfs/git-lfs/releases/download/v$lfs_version"
download https://cdn.kernel.org/pub/software/scm/git "$git_archive" "$git_checksum"
download "$lfs_release" "$lfs_archive" "$lfs_checksum"
download "$lfs_release" "$lfs_source_archive" "$lfs_source_checksum"
tar -xf "$git_archive"

# Install with relative exec and template paths so the package can be moved.
make -C "git-$git_version" -j "$(getconf _NPROCESSORS_ONLN)" \
    prefix=/git-tools DESTDIR="$scratch/stage" RUNTIME_PREFIX=YesPlease \
    SKIP_DASHED_BUILT_INS=YesPlease NO_GETTEXT=YesPlease \
    NO_TCLTK=YesPlease NO_OPENSSL=YesPlease install

mkdir lfs
if [[ "$lfs_extension" == zip ]]; then
    unzip -q "$lfs_archive" -d lfs
else
    tar -xf "$lfs_archive" -C lfs
fi
lfs_binary="$(find lfs -type f -name git-lfs)"
bundle="$scratch/relocated tools"
mv stage/git-tools "$bundle"
install -m 755 "$lfs_binary" "$bundle/bin/git-lfs"
mkdir -p "$bundle/licenses"
cp "git-$git_version/COPYING" "$bundle/licenses/Git.txt"
tar -xOf "$lfs_source_archive" "git-lfs-$lfs_version/LICENSE.md" > "$bundle/licenses/Git-LFS.md"
printf 'Git: %s\nGit LFS: %s\n' \
    "https://cdn.kernel.org/pub/software/scm/git/$git_archive" \
    "$lfs_release/$lfs_source_archive" \
    > "$bundle/licenses/Sources.txt"

# Run the relocated binaries without the runner's installed Git or user config.
mkdir clean-home
(
    export HOME="$scratch/clean-home"
    export PATH="$bundle/bin:/usr/bin:/bin"
    export GIT_CONFIG_NOSYSTEM=1
    unset GIT_EXEC_PATH GIT_TEMPLATE_DIR
    [[ "$(git --version)" == "git version $git_version" ]]
    [[ "$(git lfs version)" == "git-lfs/$lfs_version "* ]]
    [[ "$(git --exec-path)" == "$bundle/libexec/git-core" ]]
    git init -q smoke
    test -f smoke/.git/hooks/pre-commit.sample
    git -C smoke lfs install --local
    git -C smoke lfs track '*.bin'
    printf 'bundled lfs\n' > smoke/content.bin
    git -C smoke add .gitattributes content.bin
    git -C smoke show :content.bin | grep -q '^version https://git-lfs.github.com/spec/v1$'
)

if [[ -e "$destination" ]]; then
    echo "Bundle directory already exists: $destination" >&2
    exit 1
fi
mv "$bundle" "$destination"
