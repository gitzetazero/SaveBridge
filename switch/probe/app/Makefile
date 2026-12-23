# Needs devkitA64, libnx and ../crypto already built for aarch64-unknown-none.
ifeq ($(strip $(DEVKITPRO)),)
$(error Set DEVKITPRO)
endif
include $(DEVKITPRO)/libnx/switch_rules

NAME    := savebridge-probe
BUILD   := build
RUSTLIB := ../crypto/target/aarch64-unknown-none/release/libsbp.a
SOURCES := $(wildcard source/*.c) $(wildcard ../common/*.c)
OBJECTS := $(addprefix $(BUILD)/,$(notdir $(SOURCES:.c=.o)))
VPATH   := source ../common

ARCH    := -march=armv8-a+crc+crypto -mtune=cortex-a57 -mtp=soft -fPIE
CFLAGS  := -g -O2 -Wall -Wextra -Werror -ffunction-sections -MMD $(ARCH) -D__SWITCH__ \
           -I../common -I../crypto/include -I$(LIBNX)/include

.PHONY: all clean
all: $(NAME).nro

$(BUILD)/%.o: %.c
	@mkdir -p $(BUILD)
	$(CC) $(CFLAGS) -c $< -o $@

$(BUILD)/$(NAME).elf: $(OBJECTS) $(RUSTLIB)
	$(CC) -specs=$(LIBNX)/switch.specs -g $(ARCH) $(OBJECTS) $(RUSTLIB) -L$(LIBNX)/lib -lnx -o $@

$(BUILD)/$(NAME).nacp:
	@mkdir -p $(BUILD)
	nacptool --create "SaveBridge Probe" "gitzetazero" "0.1.0" $@

$(NAME).nro: $(BUILD)/$(NAME).elf $(BUILD)/$(NAME).nacp
	elf2nro $< $@ --icon=$(LIBNX)/default_icon.jpg --nacp=$(BUILD)/$(NAME).nacp

clean:
	rm -rf $(BUILD) $(NAME).nro

-include $(OBJECTS:.o=.d)
