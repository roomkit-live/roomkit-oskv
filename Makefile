.PHONY: all fmt lint test msrv deny demo bundle

MSRV := $(shell sed -n 's/^rust-version = "\(.*\)"$$/\1/p' desktop/Cargo.toml)

all: fmt lint test

fmt:
	cargo fmt --all -- --check

lint:
	cargo clippy --locked --all-targets -- -D warnings

test:
	OSKV_LANGUAGE=en cargo test --locked
	OSKV_LANGUAGE=fr cargo test --locked
	python3 -m unittest discover -s scripts -p 'test_*.py'

msrv:
	cargo +$(MSRV) check --locked --all-targets

deny:
	cargo deny --locked check advisories bans licenses sources

demo:
	./oskv demo

bundle:
	./scripts/bundle.sh --local
