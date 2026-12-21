.PHONY: all fmt lint test deny demo bundle

all: fmt lint test

fmt:
	cargo fmt --all -- --check

lint:
	cargo clippy --locked --all-targets -- -D warnings

test:
	OSKV_LANGUAGE=en cargo test --locked
	OSKV_LANGUAGE=fr cargo test --locked

deny:
	cargo deny --locked check advisories bans licenses sources

demo:
	./oskv demo

bundle:
	./scripts/bundle.sh --local
