// Disposable probe. See docs/superpowers/plans/2026-12-23-prueba-en-consola.md.
#include <stdio.h>
#include <switch.h>

#include "log.h"
#include "sbp.h"

int main(void) {
    consoleInit(NULL);
    padConfigureInput(1, HidNpadStyleSet_NpadStandard);
    PadState pad;
    padInitializeDefault(&pad);

    bool can_log = log_open();
    printf("SaveBridge probe\n\nRust library: %u\nLog: %s\n\n+ exit\n", sbp_version(),
           can_log ? "ok" : "CANNOT WRITE");

    while (appletMainLoop()) {
        padUpdate(&pad);
        if (padGetButtonsDown(&pad) & HidNpadButton_Plus) break;
        consoleUpdate(NULL);
    }
    consoleExit(NULL);
    return 0;
}
