RUSTLIB := ../native/lib/app.a
OUTPUT  := SaveBridge.nro
include ../common/rules.mk

VERSION := $(shell sed -n 's/^version = "\(.*\)"/\1/p' ../../crates/savebridge-pc/Cargo.toml | head -1)
CFLAGS  += -DAPP_VERSION='"$(VERSION)"'

all: $(OUTPUT)

$(OUTPUT): $(BUILD)/program.elf icon.jpg
	nacptool --create "SaveBridge" "gitzetazero" "$(VERSION)" $(BUILD)/app.nacp
	elf2nro $< $@ --icon=icon.jpg --nacp=$(BUILD)/app.nacp
