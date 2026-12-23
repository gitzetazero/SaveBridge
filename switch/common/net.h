#pragma once
#include <stdbool.h>
#include <switch.h>

#include "savebridge.h"

typedef struct {
    bool service;  // stays open: closing it often is not safe
    int udp, tcp;
    int failures;  // in a row, opening the sockets
    u64 opened_ms;
} Net;

#define NET_CLOSED {.udp = -1, .tcp = -1}

// Attends the PC for about `timeout_ms`. It opens the network when there is
// one, and again after sleeping or losing it. Returns false without network.
bool net_attend(Net *net, SbAgent *agent, int timeout_ms);
// Closes the sockets. The next `net_attend` opens them again.
void net_close(Net *net);
// Closes everything, when the program ends.
void net_exit(Net *net);
// Ends the connection that `net_attend` is attending in another thread.
void net_interrupt(void);
