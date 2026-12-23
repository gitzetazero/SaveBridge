#include "notice.h"

#include <stdio.h>
#include <switch.h>
#include <unistd.h>

#include "log.h"

// Exists only while a notice is on screen. libnx may stop the process if
// drawing fails, so a leftover file means "do not try again".
#define MARKER "sdmc:/switch/savebridge-probe/notice.tmp"
#define WIDTH 448
#define HEIGHT 64
#define SCALE 6

u32 __nx_nv_transfermem_size = 0x15000;
NvServiceType __nx_nv_service_type = NvServiceType_Application;

static bool g_enabled;

// 5x7 letters, one byte per row, for "SaveBridge".
static const u8 LETTERS[10][7] = {
    {0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E}, {0x00, 0x00, 0x0E, 0x01, 0x0F, 0x11, 0x0F},
    {0x00, 0x00, 0x11, 0x11, 0x11, 0x0A, 0x04}, {0x00, 0x00, 0x0E, 0x11, 0x1F, 0x10, 0x0E},
    {0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E}, {0x00, 0x00, 0x16, 0x19, 0x10, 0x10, 0x10},
    {0x04, 0x00, 0x0C, 0x04, 0x04, 0x04, 0x0E}, {0x01, 0x01, 0x0D, 0x13, 0x11, 0x11, 0x0F},
    {0x00, 0x0F, 0x11, 0x11, 0x0F, 0x01, 0x0E}, {0x00, 0x00, 0x0E, 0x11, 0x1F, 0x10, 0x0E},
};

void notice_init(void) {
    FILE *f = fopen(MARKER, "r");
    g_enabled = f == NULL;
    if (f) {
        fclose(f);
        log_line("notice: disabled, the last one did not finish");
    }
}

static void draw(u8 *pixels, u32 stride) {
    for (int y = 0; y < HEIGHT; y++) {
        u16 *row = (u16 *)(pixels + y * stride);
        for (int x = 0; x < WIDTH; x++) {
            int col = (x - 44) / SCALE, line = (y - 11) / SCALE;
            bool on = x >= 44 && y >= 11 && col < 60 && line < 7 && col % 6 < 5 &&
                      (LETTERS[col / 6][line] >> (4 - col % 6) & 1);
            row[x] = on ? 0xFFFF : 0xE421;  // RGBA4444: white on dark blue
        }
    }
}

static Result add_to_stack(const ViLayer *layer, ViLayerStack stack) {
    const struct {
        u32 stack;
        u32 pad;
        u64 layer_id;
    } in = {stack, 0, layer->layer_id};
    return serviceDispatchIn(viGetSession_IManagerDisplayService(), 6000, in);
}

static Result show(void) {
    extern u64 __nx_vi_layer_id;
    ViDisplay display;
    ViLayer layer;
    NWindow window;
    Framebuffer fb;
    Result rc = viInitialize(ViServiceType_Manager);
    if (R_FAILED(rc)) return rc;
    rc = viOpenDefaultDisplay(&display);
    if (R_FAILED(rc)) goto close_vi;
    rc = viCreateManagedLayer(&display, (ViLayerFlags)0, 0, &__nx_vi_layer_id);
    if (R_FAILED(rc)) goto close_display;
    rc = viCreateLayer(&display, &layer);
    if (R_FAILED(rc)) goto close_display;
    s32 z = 0;
    rc = viSetLayerScalingMode(&layer, ViScalingMode_FitToLayer);
    if (R_SUCCEEDED(rc) && R_SUCCEEDED(viGetZOrderCountMax(&display, &z)) && z > 0)
        rc = viSetLayerZ(&layer, z);
    if (R_SUCCEEDED(rc)) rc = add_to_stack(&layer, ViLayerStack_Default);
    if (R_SUCCEEDED(rc)) rc = viSetLayerSize(&layer, WIDTH * 3 / 2, HEIGHT * 3 / 2);
    if (R_SUCCEEDED(rc)) rc = viSetLayerPosition(&layer, 1200, 40);
    if (R_SUCCEEDED(rc)) rc = nwindowCreateFromLayer(&window, &layer);
    if (R_FAILED(rc)) goto close_layer;
    rc = framebufferCreate(&fb, &window, WIDTH, HEIGHT, PIXEL_FORMAT_RGBA_4444, 2);
    if (R_SUCCEEDED(rc)) {
        rc = framebufferMakeLinear(&fb);
        if (R_SUCCEEDED(rc)) {
            u32 stride;
            u8 *pixels = framebufferBegin(&fb, &stride);
            if (pixels) {
                draw(pixels, stride);
                framebufferEnd(&fb);
                svcSleepThread(3000000000);
            }
        }
        framebufferClose(&fb);
    }
    nwindowClose(&window);
close_layer:
    viDestroyManagedLayer(&layer);
close_display:
    viCloseDisplay(&display);
close_vi:
    viExit();
    return rc;
}

void notice_show(void) {
    if (!g_enabled) return;
    FILE *f = fopen(MARKER, "w");
    if (!f) return;
    fclose(f);
    Result rc = show();
    unlink(MARKER);
    log_line("notice: 0x%x", rc);
}
