RUSTLIB := ../native/lib/module.a
OUTPUT  := exefs.nsp
include ../common/rules.mk

all: $(OUTPUT)

$(OUTPUT): $(BUILD)/program.elf module.json
	@mkdir -p $(BUILD)/exefs
	elf2nso $< $(BUILD)/exefs/main
	npdmtool module.json $(BUILD)/exefs/main.npdm
	build_pfs0 $(BUILD)/exefs $@
