#include "net.h"

#include <arpa/inet.h>
#include <errno.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <poll.h>
#include <sys/socket.h>
#include <unistd.h>

#define UDP_PORT 28745
#define TCP_PORT 28746
// The PC comes back every 15 seconds. After this without it, everything is
// opened again, because sleeping can leave dead sockets.
#define QUIET_MS 45000

static bool connected(void) {
    NifmInternetConnectionType type;
    NifmInternetConnectionStatus status;
    u32 strength;
    return R_SUCCEEDED(nifmGetInternetConnectionStatus(&type, &strength, &status)) &&
           status == NifmInternetConnectionStatus_Connected;
}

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

static bool net_open(Net *net) {
    // Small, because the background module has little memory.
    const SocketInitConfig config = {
        .tcp_tx_buf_size = 0x4000,
        .tcp_rx_buf_size = 0x8000,
        .udp_tx_buf_size = 0x2400,
        .udp_rx_buf_size = 0xA500,
        .sb_efficiency = 2,
        .num_bsd_sessions = 2,
        .bsd_service_type = BsdServiceType_User,
    };
    if (R_FAILED(socketInitialize(&config))) return false;
    net->ready = true;
    net->opened_ms = sbc_now_ms();
    net->udp = bind_port(SOCK_DGRAM, UDP_PORT);
    net->tcp = bind_port(SOCK_STREAM, TCP_PORT);
    if (net->udp >= 0 && net->tcp >= 0 && listen(net->tcp, 2) == 0) return true;
    net_close(net);
    return false;
}

void net_close(Net *net) {
    if (net->udp >= 0) close(net->udp);
    if (net->tcp >= 0) close(net->tcp);
    net->udp = net->tcp = -1;
    if (net->ready) socketExit();
    net->ready = false;
}

static void answer(Net *net, SbAgent *agent) {
    u8 query[64], reply[64];
    struct sockaddr_in from;
    socklen_t len = sizeof(from);
    ssize_t n = recvfrom(net->udp, query, sizeof(query), 0, (struct sockaddr *)&from, &len);
    if (n <= 0) return;
    u32 size = sb_agent_answer(agent, query, (u32)n, reply);
    if (size) sendto(net->udp, reply, size, 0, (struct sockaddr *)&from, len);
}

static void serve(Net *net, SbAgent *agent) {
    int s = accept(net->tcp, NULL, NULL);
    if (s < 0) return;
    struct timeval timeout = {.tv_sec = 10};
    int on = 1;
    setsockopt(s, SOL_SOCKET, SO_RCVTIMEO, &timeout, sizeof(timeout));
    setsockopt(s, SOL_SOCKET, SO_SNDTIMEO, &timeout, sizeof(timeout));
    setsockopt(s, IPPROTO_TCP, TCP_NODELAY, &on, sizeof(on));
    sb_agent_serve(agent, s);
    close(s);
    net->opened_ms = sbc_now_ms();
}

bool net_attend(Net *net, SbAgent *agent, int timeout_ms) {
    if (!connected() || (net->ready && sbc_now_ms() - net->opened_ms > QUIET_MS)) net_close(net);
    if (!net->ready && (!connected() || !net_open(net))) {
        svcSleepThread(timeout_ms * 1000000LL);
        return false;
    }
    struct pollfd fds[2] = {
        {.fd = net->udp, .events = POLLIN},
        {.fd = net->tcp, .events = POLLIN},
    };
    int n = poll(fds, 2, timeout_ms);
    short bad = POLLERR | POLLHUP | POLLNVAL;
    if (n < 0 || ((fds[0].revents | fds[1].revents) & bad)) {
        net_close(net);
        svcSleepThread(timeout_ms * 1000000LL);
        return false;
    }
    if (fds[0].revents & POLLIN) answer(net, agent);
    if (fds[1].revents & POLLIN) serve(net, agent);
    return true;
}

bool sbc_recv(int s, void *out, size_t len) {
    u8 *to = out;
    while (len) {
        ssize_t n = recv(s, to, len, 0);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) return false;
        to += n;
        len -= n;
    }
    return true;
}

bool sbc_send(int s, const void *data, size_t len) {
    const u8 *from = data;
    while (len) {
        ssize_t n = send(s, from, len, 0);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) return false;
        from += n;
        len -= n;
    }
    return true;
}
