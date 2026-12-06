#!/bin/bash
set -e
set -o pipefail

# Parse command line arguments
VERBOSE=false
ORIGINAL_ARGS="$*"
while [ $# -gt 0 ]; do
    case "$1" in
        --verbose|-v)
            VERBOSE=true
            shift
            ;;
        *)
            # Unknown option
            shift
            ;;
    esac
done

# Verbose logging function
log_verbose() {
    if [ "$VERBOSE" = true ]; then
        echo "[VERBOSE] $*" >&2
    fi
}

list_release_asset_urls() {
    printf '%s\n' "$1" | sed -n 's/.*"browser_download_url": "\([^"]*\)".*/\1/p'
}

append_line_if_missing() {
    line="$1"
    file="$2"

    touch "$file"
    if ! grep -Fqx "$line" "$file"; then
        printf '\n%s\n' "$line" >> "$file"
    fi
}

log_verbose "=== STARTING DIAGNOSTIC MODE ==="
log_verbose "Script arguments: $ORIGINAL_ARGS"
log_verbose "VERBOSE mode enabled"

# Ensure target directory exists and cd into it
target_dir="$HOME/.local/bin"
mkdir -p "$target_dir" && cd "$target_dir"

# Determine OS and Architecture
os=$(uname -s | tr '[:upper:]' '[:lower:]')
arch=$(uname -m)

log_verbose "=== SYSTEM DETECTION ==="
log_verbose "Raw OS from uname -s: $(uname -s)"
log_verbose "Normalized OS: $os"
log_verbose "Raw architecture from uname -m: $(uname -m)"
log_verbose "Original arch: $arch"

if [ "$arch" = "arm64" ]; then 
    arch="aarch64"
    log_verbose "Converted arm64 to aarch64"
elif [ "$arch" = "x86_64" ]; then 
    arch="x86_64"
    log_verbose "Keeping x86_64 as is"
else
    log_verbose "Architecture $arch not explicitly handled, keeping as is"
fi

log_verbose "Final architecture: $arch"

# Determine the appropriate release asset based on OS and architecture.
# Releases name archives pharos-vVERSION-TARGET.tar.gz. Releases before that shipped only
# pharos_VERSION_linux_amd64.tar.gz, which is still accepted for x86_64 Linux.
log_verbose "=== TARGET SELECTION ==="

glibc_version() {
    version=$(getconf GNU_LIBC_VERSION 2>/dev/null | awk '{print $2}' || true)
    if [ -z "$version" ]; then
        version=$(ldd --version 2>&1 | head -n 1 | grep -oE '[0-9]+\.[0-9]+$' || true)
    fi
    echo "$version"
}

# Returns 0 if version $1 >= $2
version_at_least() {
    [ "$(printf '%s\n%s\n' "$2" "$1" | sort -V | head -n 1)" = "$2" ]
}

legacy_suffix=""
case "$os/$arch" in
    linux/x86_64)
        target="x86_64-unknown-linux-gnu"
        glibc_floor="2.28"
        legacy_suffix="linux_amd64"
        ;;
    linux/aarch64)
        target="aarch64-unknown-linux-gnu"
        glibc_floor="2.34"
        ;;
    darwin/aarch64)
        target="aarch64-apple-darwin"
        glibc_floor=""
        ;;
    *)
        echo "Unsupported system: $os $arch. pharos is released for Linux x86_64, Linux arm64 and macOS on Apple silicon." >&2
        exit 1
        ;;
esac
log_verbose "Selected target: $target"

if [ -n "$glibc_floor" ]; then
    glibc=$(glibc_version)
    log_verbose "glibc version: ${glibc:-not found}, needed: $glibc_floor"
    if [ -z "$glibc" ]; then
        echo "Error: could not find glibc. The Linux builds of pharos need glibc $glibc_floor or later." >&2
        exit 1
    fi
    if ! version_at_least "$glibc" "$glibc_floor"; then
        echo "Error: this system has glibc $glibc, but pharos for $arch Linux needs glibc $glibc_floor or later." >&2
        exit 1
    fi
    echo "Detected Linux $arch with glibc $glibc"
fi

# Fetch the latest release data from GitHub API and extract the download URL for the matching asset.
# PHAROS_RELEASE_API_URL points the script at another release's API response, for testing.
echo "Fetching download URL for $target..."
log_verbose "=== GITHUB API QUERY ==="
github_api_url="${PHAROS_RELEASE_API_URL:-https://api.github.com/repos/a2-ai/pharos/releases/latest}"
log_verbose "Fetching from: $github_api_url"

if ! github_response=$(curl -fsSL "$github_api_url"); then
    echo "Error: Failed to query the latest published GitHub release." >&2
    exit 1
fi

log_verbose "GitHub API response length: $(echo "$github_response" | wc -c) characters"

if [ "$VERBOSE" = true ]; then
    log_verbose "Available assets in release:"
    list_release_asset_urls "$github_response" | while read -r url; do
        log_verbose "  - $(basename "$url")"
    done
fi

asset_url=$(
    list_release_asset_urls "$github_response" |
        sed -n "\#/pharos-v[^/]*-${target}\.tar\.gz\$#p" |
        head -n 1
)
log_verbose "Searching for pattern: pharos-v*-${target}.tar.gz"
if [ -z "$asset_url" ] && [ -n "$legacy_suffix" ]; then
    asset_url=$(
        list_release_asset_urls "$github_response" |
            sed -n "\#/pharos_[^/]*_${legacy_suffix}\.tar\.gz\$#p" |
            head -n 1
    )
    log_verbose "Searching for the older name: pharos_*_${legacy_suffix}.tar.gz"
fi
log_verbose "Found asset URL: $asset_url"

# Check if URL was found
if [ -z "$asset_url" ]; then
    echo "Error: Could not find a pharos release asset for your system ($target) on GitHub." >&2
    echo "Please check available assets at https://github.com/a2-ai/pharos/releases/latest" >&2
    echo "Release archives are named pharos-v<version>-<target>.tar.gz, for these targets:" >&2
    echo "  - x86_64-unknown-linux-gnu" >&2
    echo "  - aarch64-unknown-linux-gnu" >&2
    echo "  - aarch64-apple-darwin" >&2

    if [ "$VERBOSE" = true ]; then
        log_verbose "=== DEBUGGING INFO ==="
        log_verbose "Target we searched for: $target"
        log_verbose "All download URLs found in response:"
        list_release_asset_urls "$github_response" | while read -r url; do
            log_verbose "  $url"
        done
    fi

    exit 1
fi

log_verbose "=== DOWNLOAD AND INSTALLATION ==="
log_verbose "Download URL: $asset_url"

# Download the asset using curl, extract it, clean up, and make executable
echo "Downloading pharos from $asset_url"
if ! curl -fL -o pharos_latest.tar.gz "$asset_url"; then
    echo "Installation failed while downloading the release artifact." >&2
    exit 1
fi

tar -xzf pharos_latest.tar.gz
rm pharos_latest.tar.gz
chmod +x pharos
echo "pharos installed successfully to ~/.local/bin"

log_verbose "Installation completed successfully"

# Add ~/.local/bin to PATH if not already present
if [[ ":$PATH:" != *":$HOME/.local/bin:"* ]]; then
    echo "Adding ~/.local/bin to your PATH..."
    log_verbose "~/.local/bin not in PATH, adding it"
    if [[ "$SHELL" == *"bash"* ]]; then
        append_line_if_missing 'export PATH="$HOME/.local/bin:$PATH"' "$HOME/.bashrc"
        echo "Please source ~/.bashrc or open a new terminal."
        log_verbose "Added to ~/.bashrc"
    elif [[ "$SHELL" == *"zsh"* ]]; then
        append_line_if_missing 'export PATH="$HOME/.local/bin:$PATH"' "$HOME/.zshrc"
        echo "Please source ~/.zshrc or open a new terminal."
        log_verbose "Added to ~/.zshrc"
    elif [[ "$SHELL" == *"fish"* ]]; then
        mkdir -p ~/.config/fish
        append_line_if_missing 'fish_add_path "$HOME/.local/bin"' "$HOME/.config/fish/config.fish"
        echo "~/.local/bin added to fish path. Changes will apply to new fish shells."
        log_verbose "Added to fish config"
    else
        echo "Could not detect shell. Please add ~/.local/bin to your PATH manually."
        log_verbose "Unknown shell: $SHELL"
    fi
else
    echo "~/.local/bin is already in your PATH."
    log_verbose "~/.local/bin already in PATH"
fi

log_verbose "=== SCRIPT COMPLETED ==="
