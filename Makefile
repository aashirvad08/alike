.PHONY: dev

# Run alike from source, in this terminal. It leaves a background alike from this
# build running: `cargo run -p alike -- --stop` stops it.
dev:
	cargo run -p alike
