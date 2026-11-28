TARGET_HOST ?= bedroomblindspi
TARGET_USERNAME ?= pi
TARGET_HOST_USER ?= $(TARGET_USERNAME)@$(TARGET_HOST)

DEB_BUILD_PATH ?= target/debian/wakeword*.deb

.PHONY: build
build:
	cargo build --release

.PHONY: download-models
download-models:
	./scripts/download_models

.PHONY: test
test: download-models
	WAKEWORD_REQUIRE_MODELS=1 cargo test

.PHONY: check-packaged-models
check-packaged-models:
	./scripts/check_packaged_models

.PHONY: build-deb
build-deb: check-packaged-models build download-models
	cargo deb --no-build

.PHONE: install
install: build-deb 
	sudo dpkg -i $(DEB_BUILD_PATH)

.PHONY: install-dependencies
install-dependencies:
	cargo install cargo-deb

.PHONY: build-docker
build-docker:
	rm -rf docker_out
	mkdir docker_out
	DOCKER_BUILDKIT=1 docker build --tag wakeword-builder --file Dockerfile --output type=local,dest=docker_out .

.PHONY: deploy-with-ez-cd
deploy-with-ez-cd: build-docker
	ez-cd-cli -f docker_out/wakeword.deb -d $(TARGET_HOST)
