#pragma once
#include <stdbool.h>
#include <switch.h>

#include "savebridge.h"

typedef struct {
    bool ready;  // the network service is open
    int udp, tcp;
    u64 opened_ms;
} Net;

#define NET_CLOSED {.udp = -1, .tcp = -1}

// Attends the PC for about `timeout_ms`. It opens the network when there is
// one, and again after sleeping or losing it. Returns false without network.
bool net_attend(Net *net, SbAgent *agent, int timeout_ms);
void net_close(Net *net);
