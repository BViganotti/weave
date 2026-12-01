# Weave build tasks. No CI: these are the local gates.

SHELL := /bin/sh
CARGO ?= cargo
RUSTFLAGS_STRICT := -D warnings

.PHONY: all build release test test-release check fmt lint studio bench fuzz browser coverage docs verify loc commits clean

all: check

build:
	$(CARGO) build

release:
	RUSTFLAGS="$(RUSTFLAGS_STRICT)" $(CARGO) build --release

test:
	$(CARGO) test

test-release:
	$(CARGO) test --release

check: fmt lint test release

fmt:
	$(CARGO) fmt --all -- --check

lint:
	RUSTFLAGS="$(RUSTFLAGS_STRICT)" $(CARGO) clippy --workspace --all-targets -- -D warnings

studio:
	$(CARGO) run --release -p weave-studio

bench:
	$(CARGO) run --release -p weave-bench

fuzz:
	$(CARGO) run --release -p weave-fuzz

browser:
	./tests/browser/run.sh

coverage:
	$(CARGO) llvm-cov --workspace --summary-only

docs:
	RUSTDOCFLAGS="-D warnings" $(CARGO) doc --workspace --no-deps

verify: check browser fuzz
	@echo "all verification gates passed"

loc:
	@find crates examples tests fuzz bench assets -type f \( -name '*.rs' -o -name '*.js' -o -name '*.css' -o -name '*.html' \) -print0 | xargs -0 cat | wc -l

commits:
	@git rev-list --count HEAD

clean:
	$(CARGO) clean
