# CtrlBench convenience targets. The real dependency list lives in
# scripts/install-deps.sh -- these just wrap it.

.PHONY: deps build test selftest docker docker-gui clean

deps:           ## install OS deps + Rust toolchain (sudo)
	sudo ./scripts/install-deps.sh --with-rust

build:          ## release build
	cargo build --release

test:           ## unit tests
	cargo test

selftest: build ## headless detection check
	./target/release/ctrlbench --selftest

docker:         ## build the runtime image and run --selftest
	docker build -t ctrlbench .
	docker run --rm ctrlbench

docker-gui:     ## build image incl. Xvfb GUI smoke test
	docker build --target gui-test -t ctrlbench-gui .

clean:
	cargo clean
