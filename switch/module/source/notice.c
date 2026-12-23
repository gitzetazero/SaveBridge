// Shows a notice over whatever is on the screen, in a layer of its own.
#include "notice.h"

#include <stdio.h>
#include <switch.h>
#include <sys/stat.h>
#include <unistd.h>

#include "savebridge.h"

// It exists only while a notice is on the screen, with a letter for each time
// that one did not finish. libnx can stop the process if drawing fails, so
// after some of them no more are tried. A power cut can also leave it.
#define MARKER "sdmc:/config/SaveBridge/notice.tmp"

u32 __nx_nv_transfermem_size = 0x15000;
NvServiceType __nx_nv_service_type = NvServiceType_Application;

#define MAX_FAILURES 3

static bool g_enabled;

void notice_init(void) {
    struct stat info;
    g_enabled = stat(MARKER, &info) != 0 || info.st_size < MAX_FAILURES;
}

static Result add_to_stack(const ViLayer *layer, ViLayerStack stack) {
    const struct {
        u32 stack;
        u32 pad;
        u64 layer_id;
    } in = {stack, 0, layer->layer_id};
    return serviceDispatchIn(viGetSession_IManagerDisplayService(), 6000, in);
}

static Result show(int which, bool spanish) {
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
    // Places are in 1920x1080, whatever the screen is.
    int width = SB_NOTICE_WIDTH * 3 / 2, height = SB_NOTICE_HEIGHT * 3 / 2;
    if (R_SUCCEEDED(rc)) rc = viSetLayerSize(&layer, width, height);
    if (R_SUCCEEDED(rc)) rc = viSetLayerPosition(&layer, 1920 - width - 40, 40);
    if (R_SUCCEEDED(rc)) rc = nwindowCreateFromLayer(&window, &layer);
    if (R_FAILED(rc)) goto close_layer;
    rc = framebufferCreate(&fb, &window, SB_NOTICE_WIDTH, SB_NOTICE_HEIGHT, PIXEL_FORMAT_RGBA_4444, 2);
    if (R_SUCCEEDED(rc)) {
        rc = framebufferMakeLinear(&fb);
        if (R_SUCCEEDED(rc)) {
            u32 stride;
            u8 *pixels = framebufferBegin(&fb, &stride);
            if (pixels) {
                sb_notice_draw(which, spanish, pixels, stride);
                framebufferEnd(&fb);
                svcSleepThread(4000000000);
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

void notice_show(int which, bool spanish) {
    if (!g_enabled) return;
    FILE *f = fopen(MARKER, "a");
    if (!f) return;
    fputc('x', f);
    if (fclose(f) != 0) return;
    show(which, spanish);
    unlink(MARKER);
}
