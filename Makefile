PREFIX  ?= /usr/local
DESTDIR ?=
BIN      = target/release/openfetch

BINDIR   = $(DESTDIR)$(PREFIX)/bin
SHAREDIR = $(DESTDIR)$(PREFIX)/share/openfetch
LICDIR   = $(DESTDIR)$(PREFIX)/share/licenses/openfetch

all: build

# Always hand off to cargo: it knows when the binary is out of date.
build:
	cargo build --release --locked

test:
	cargo test --locked

# `install` never runs cargo, so `sudo make install` does not build as root
# (root often has no Rust toolchain, and a root build leaves root-owned files
# in target/). Run `make` as yourself first.
# Plain `install -m` plus `mkdir -p` works with both GNU and BSD/macOS install.
install:
	@test -x $(BIN) || { echo "error: $(BIN) not found; run 'make' (without sudo) first" >&2; exit 1; }
	mkdir -p $(BINDIR) $(SHAREDIR) $(LICDIR)
	install -m 755 $(BIN) $(BINDIR)/openfetch
	install -m 644 src/default_config.toml $(SHAREDIR)/config.toml
	install -m 644 LICENSE $(LICDIR)/LICENSE
	install -m 644 NOTICE $(LICDIR)/NOTICE

uninstall:
	rm -f $(BINDIR)/openfetch
	rm -rf $(SHAREDIR) $(LICDIR)

clean:
	cargo clean

.PHONY: all build test install uninstall clean
