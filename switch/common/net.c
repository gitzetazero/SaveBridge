#include "net.h"

#include <arpa/inet.h>
#include <errno.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <fcntl.h>
#include <poll.h>
#include <stdatomic.h>
#include <sys/socket.h>
#include <unistd.h>

#define UDP_PORT 28745
#define TCP_PORT 28746
// The PC comes back every 15 seconds. After this without it, the sockets are
// opened again, because sleeping can leave them dead.
#define QUIET_MS 45000
// After this many failures in a row, the service is opened again too.
#define MAX_FAILURES 20
// For each piece of a message. The PC reads and writes its own saves between
// two messages, so waiting for it takes longer.
#define SEND_MS 10000
#define RECV_MS 30000

static atomic_int g_active = -1;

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

static bool open_service(Net *net) {
    if (net->service) return true;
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
    net->service = R_SUCCEEDED(socketInitialize(&config));
    return net->service;
}

static bool set_blocking(int s, bool on) {
    int flags = fcntl(s, F_GETFL, 0);
    if (flags < 0) return false;
    return fcntl(s, F_SETFL, on ? flags & ~O_NONBLOCK : flags | O_NONBLOCK) == 0;
}

static bool open_sockets(Net *net) {
    if (!open_service(net)) return false;
    net->opened_ms = sbc_now_ms();
    net->udp = bind_port(SOCK_DGRAM, UDP_PORT);
    net->tcp = bind_port(SOCK_STREAM, TCP_PORT);
    // Whoever was calling can leave before `accept`, which must not wait then.
    if (net->udp >= 0 && net->tcp >= 0 && listen(net->tcp, 2) == 0 &&
        set_blocking(net->tcp, false)) {
        net->failures = 0;
        return true;
    }
    net_close(net);
    if (++net->failures >= MAX_FAILURES) net_exit(net);
    return false;
}

void net_close(Net *net) {
    if (net->udp >= 0) close(net->udp);
    if (net->tcp >= 0) close(net->tcp);
    net->udp = net->tcp = -1;
}

void net_exit(Net *net) {
    net_close(net);
    if (net->service) socketExit();
    net->service = false;
    net->failures = 0;
}

void net_interrupt(void) {
    int s = g_active;
    if (s >= 0) shutdown(s, SHUT_RDWR);
}

static void answer(Net *net, SbAgent *agent) {
    u8 query[64], reply[64];
    struct sockaddr_in from;
    socklen_t len = sizeof(from);
    ssize_t n = recvfrom(net->udp, query, sizeof(query), MSG_DONTWAIT, (struct sockaddr *)&from, &len);
    if (n <= 0) return;
    u32 size = sb_agent_answer(agent, query, (u32)n, reply);
    if (size) sendto(net->udp, reply, size, 0, (struct sockaddr *)&from, len);
}

static void serve(Net *net, SbAgent *agent) {
    int s = accept(net->tcp, NULL, NULL);
    if (s < 0) return;
    set_blocking(s, true);
    struct timeval send_time = {.tv_sec = SEND_MS / 1000}, recv_time = {.tv_sec = RECV_MS / 1000};
    int on = 1;
    setsockopt(s, SOL_SOCKET, SO_RCVTIMEO, &recv_time, sizeof(recv_time));
    setsockopt(s, SOL_SOCKET, SO_SNDTIMEO, &send_time, sizeof(send_time));
    setsockopt(s, IPPROTO_TCP, TCP_NODELAY, &on, sizeof(on));
    g_active = s;
    sb_agent_serve(agent, s);
    g_active = -1;
    close(s);
    net->opened_ms = sbc_now_ms();
}

bool net_attend(Net *net, SbAgent *agent, int timeout_ms) {
    bool online = connected();
    if (!online || sbc_now_ms() - net->opened_ms > QUIET_MS) net_close(net);
    if (!online || (net->tcp < 0 && !open_sockets(net))) {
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
    u64 start = sbc_now_ms();
    while (len) {
        if (sbc_now_ms() - start > RECV_MS) return false;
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
    u64 start = sbc_now_ms();
    while (len) {
        if (sbc_now_ms() - start > SEND_MS) return false;
        ssize_t n = send(s, from, len, 0);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) return false;
        from += n;
        len -= n;
    }
    return true;
}
