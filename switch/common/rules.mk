# What the app and the module share. Needs devkitA64, libnx and ../native
# already built for aarch64-unknown-none.
ifeq ($(strip $(DEVKITPRO)),)
$(error Set DEVKITPRO)
endif
include $(DEVKITPRO)/libnx/switch_rules

BUILD   := build
SOURCES := $(wildcard source/*.c) $(wildcard ../common/*.c)
OBJECTS := $(addprefix $(BUILD)/,$(notdir $(SOURCES:.c=.o)))
VPATH   := source ../common

ARCH    := -march=armv8-a+crc+crypto -mtune=cortex-a57 -mtp=soft -fPIE
CFLAGS  := -g -O2 -Wall -Wextra -Werror -ffunction-sections -MMD $(ARCH) -D__SWITCH__ \
           -I../common -I../native/include -I$(LIBNX)/include

.PHONY: all clean
all:

$(BUILD)/%.o: %.c
	@mkdir -p $(BUILD)
	$(CC) $(CFLAGS) -c $< -o $@

$(BUILD)/program.elf: $(OBJECTS) $(RUSTLIB)
	$(CC) -specs=$(LIBNX)/switch.specs -g $(ARCH) -Wl,--gc-sections $(OBJECTS) $(RUSTLIB) \
		-L$(LIBNX)/lib -lnx -o $@

clean:
	rm -rf $(BUILD) $(OUTPUT)

-include $(OBJECTS:.o=.d)
