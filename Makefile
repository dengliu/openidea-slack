OPENIDEA_ROOT ?= $(abspath $(CURDIR)/../openidea-web-tabs)
OPENIDEA_PLUGIN_BIN ?= $(OPENIDEA_ROOT)/target/debug/openidea-plugin
PUBLISHER ?= dengliu
SIGNING_KEY ?= $(HOME)/.openidea/$(PUBLISHER).key

.PHONY: test build check pack

test:
	pnpm --dir web-src test
	cargo test

build:
	pnpm --dir web-src run build
	"$(OPENIDEA_PLUGIN_BIN)" build .

check:
	"$(OPENIDEA_PLUGIN_BIN)" check .

pack: build
	"$(OPENIDEA_PLUGIN_BIN)" pack . --key "$(SIGNING_KEY)" --publisher "$(PUBLISHER)"
