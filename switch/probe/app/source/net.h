#pragma once
#include <stdbool.h>
#include <switch.h>

typedef struct {
    int udp, tcp;
} NetServer;

typedef struct {
    bool ok;
    const char *step;  // where it stopped
    u64 handshake_ms, receive_ms, send_ms;
} NetResult;

bool net_open(NetServer *server);
void net_close(NetServer *server);
// Answers searches for up to timeout_ms. Returns a connected socket or -1.
int net_wait(NetServer *server, int timeout_ms);
// Handshake, then receives the payload and sends it back. Closes the socket.
NetResult net_echo(int socket, const char *code);
