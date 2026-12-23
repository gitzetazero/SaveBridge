#include "net.h"

#include <arpa/inet.h>
#include <errno.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <poll.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <unistd.h>

#include "sbp.h"

#define UDP_PORT 28745
#define TCP_PORT 28746
#define MAX_MESSAGE 65535

static int bind_port(int type, u16 port) {
    int s = socket(AF_INET, type, 0);
    if (s < 0) return -1;
    int on = 1;
    setsockopt(s, SOL_SOCKET, SO_REUSEADDR, &on, sizeof(on));
    struct sockaddr_in addr = {
        .sin_family = AF_INET,
        .sin_port = htons(port),
        .sin_addr.s_addr = htonl(INADDR_ANY),
    };
    if (bind(s, (struct sockaddr *)&addr, sizeof(addr)) < 0) {
        close(s);
        return -1;
    }
    return s;
}

bool net_open(NetServer *server) {
    server->udp = bind_port(SOCK_DGRAM, UDP_PORT);
    server->tcp = bind_port(SOCK_STREAM, TCP_PORT);
    if (server->udp >= 0 && server->tcp >= 0 && listen(server->tcp, 1) == 0) return true;
    net_close(server);
    return false;
}

void net_close(NetServer *server) {
    if (server->udp >= 0) close(server->udp);
    if (server->tcp >= 0) close(server->tcp);
    server->udp = server->tcp = -1;
}

int net_wait(NetServer *server, int timeout_ms) {
    struct pollfd fds[2] = {
        {.fd = server->udp, .events = POLLIN},
        {.fd = server->tcp, .events = POLLIN},
    };
    if (poll(fds, 2, timeout_ms) <= 0) return -1;
    if (fds[0].revents & POLLIN) {
        char buf[16];
        struct sockaddr_in from;
        socklen_t len = sizeof(from);
        ssize_t n = recvfrom(server->udp, buf, sizeof(buf), 0, (struct sockaddr *)&from, &len);
        if (n == 4 && memcmp(buf, "SBP?", 4) == 0)
            sendto(server->udp, "SBP!", 4, 0, (struct sockaddr *)&from, len);
    }
    if (!(fds[1].revents & POLLIN)) return -1;
    int s = accept(server->tcp, NULL, NULL);
    if (s < 0) return -1;
    struct timeval timeout = {.tv_sec = 10};
    int on = 1;
    setsockopt(s, SOL_SOCKET, SO_RCVTIMEO, &timeout, sizeof(timeout));
    setsockopt(s, SOL_SOCKET, SO_SNDTIMEO, &timeout, sizeof(timeout));
    setsockopt(s, IPPROTO_TCP, TCP_NODELAY, &on, sizeof(on));
    return s;
}

static bool recv_all(int s, u8 *buf, size_t len) {
    while (len) {
        ssize_t n = recv(s, buf, len, 0);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) return false;
        buf += n;
        len -= n;
    }
    return true;
}

static bool send_all(int s, const u8 *buf, size_t len) {
    while (len) {
        ssize_t n = send(s, buf, len, 0);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) return false;
        buf += n;
        len -= n;
    }
    return true;
}

// msg holds the length prefix and one message.
static bool send_message(int s, SbpSession *session, const u8 *data, u32 len, u8 *msg) {
    int32_t n = sbp_write(session, data, len, msg + 2, MAX_MESSAGE);
    if (n < 0) return false;
    msg[0] = n >> 8;
    msg[1] = n & 0xFF;
    return send_all(s, msg, 2 + (size_t)n);
}

static int32_t recv_message(int s, SbpSession *session, u8 *out, u32 cap, u8 *msg) {
    if (!recv_all(s, msg, 2)) return -1;
    u32 len = (u32)msg[0] << 8 | msg[1];
    if (!recv_all(s, msg + 2, len)) return -1;
    return sbp_read(session, msg + 2, len, out, cap);
}

static u64 ms_since(u64 start) {
    return armTicksToNs(armGetSystemTick() - start) / 1000000;
}

NetResult net_echo(int s, const char *code) {
    NetResult r = {.step = "memory"};
    // One spare message, because a message may not fill the last chunk exactly.
    u8 *data = malloc(SBP_PAYLOAD_LEN + MAX_MESSAGE), *msg = malloc(2 + MAX_MESSAGE);
    SbpSession *session = sbp_responder_new(code);
    if (!data || !msg || !session) goto end;

    r.step = "handshake";
    u64 start = armGetSystemTick();
    if (recv_message(s, session, data, MAX_MESSAGE, msg) < 0) goto end;
    if (!send_message(s, session, data, 0, msg)) goto end;
    if (recv_message(s, session, data, MAX_MESSAGE, msg) < 0) goto end;
    if (!sbp_is_ready(session)) goto end;
    r.handshake_ms = ms_since(start);

    r.step = "receive";
    start = armGetSystemTick();
    for (u32 got = 0; got < SBP_PAYLOAD_LEN;) {
        int32_t n = recv_message(s, session, data + got, MAX_MESSAGE, msg);
        if (n <= 0 || got + (u32)n > SBP_PAYLOAD_LEN) goto end;
        got += n;
    }
    r.receive_ms = ms_since(start);

    r.step = "send";
    start = armGetSystemTick();
    for (u32 sent = 0; sent < SBP_PAYLOAD_LEN;) {
        u32 n = SBP_PAYLOAD_LEN - sent;
        if (n > SBP_MAX_PLAIN) n = SBP_MAX_PLAIN;
        if (!send_message(s, session, data + sent, n, msg)) goto end;
        sent += n;
    }
    r.send_ms = ms_since(start);
    r.step = "done";
    r.ok = true;
end:
    sbp_free(session);
    free(msg);
    free(data);
    close(s);
    return r;
}
