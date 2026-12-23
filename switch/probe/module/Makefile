# Needs devkitA64, libnx and ../crypto already built for aarch64-unknown-none.
ifeq ($(strip $(DEVKITPRO)),)
$(error Set DEVKITPRO)
endif
include $(DEVKITPRO)/libnx/switch_rules

BUILD   := build
RUSTLIB := ../crypto/target/aarch64-unknown-none/release/libsbp.a
SOURCES := $(wildcard source/*.c) $(wildcard ../common/*.c)
OBJECTS := $(addprefix $(BUILD)/,$(notdir $(SOURCES:.c=.o)))
VPATH   := source ../common

ARCH    := -march=armv8-a+crc+crypto -mtune=cortex-a57 -mtp=soft -fPIE
CFLAGS  := -g -O2 -Wall -Wextra -Werror -ffunction-sections -MMD $(ARCH) -D__SWITCH__ \
           -I../common -I../crypto/include -I$(LIBNX)/include

.PHONY: all clean
all: exefs.nsp

$(BUILD)/%.o: %.c
	@mkdir -p $(BUILD)
	$(CC) $(CFLAGS) -c $< -o $@

$(BUILD)/module.elf: $(OBJECTS) $(RUSTLIB)
	$(CC) -specs=$(LIBNX)/switch.specs -g $(ARCH) $(OBJECTS) $(RUSTLIB) -L$(LIBNX)/lib -lnx -o $@

exefs.nsp: $(BUILD)/module.elf module.json
	@mkdir -p $(BUILD)/exefs
	elf2nso $< $(BUILD)/exefs/main
	npdmtool module.json $(BUILD)/exefs/main.npdm
	build_pfs0 $(BUILD)/exefs $@

clean:
	rm -rf $(BUILD) exefs.nsp

-include $(OBJECTS:.o=.d)
