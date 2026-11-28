TARGET_HOST := env("TARGET_HOST", "bedroomblindspi")
TARGET_USERNAME := env("TARGET_USERNAME", "pi")
TARGET_HOST_USER := env("TARGET_HOST_USER", TARGET_USERNAME + "@" + TARGET_HOST)

DEB_BUILD_PATH := env("DEB_BUILD_PATH", "target/debian/wakeword*.deb")

# List the available recipes
_default:
    @just --list --justfile {{justfile()}}

# Build the release binary
build:
    cargo build --release

# Download the pre-trained models
download-models:
    ./scripts/download_models

# Download the models, then run all tests including the WAV pipeline tests
test: download-models
    WAKEWORD_REQUIRE_MODELS=1 cargo test

# Check that the packaged models are in place
check-packaged-models:
    ./scripts/check_packaged_models

# Build the Debian package
build-deb: check-packaged-models build download-models
    cargo deb --no-build

# Build and install the Debian package on this machine
install: build-deb
    sudo dpkg -i {{DEB_BUILD_PATH}}

# Install build dependencies
install-dependencies:
    cargo install cargo-deb

# Cross build the aarch64 deb in Docker into docker_out/
build-docker:
    rm -rf docker_out
    mkdir docker_out
    DOCKER_BUILDKIT=1 docker build --tag wakeword-builder --file Dockerfile --output type=local,dest=docker_out .

# Build in Docker and deploy with ez-cd
deploy-with-ez-cd: build-docker
    ez-cd-cli -f docker_out/wakeword.deb -d {{TARGET_HOST}}
