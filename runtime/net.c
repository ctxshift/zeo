/* Host TCP networking and readiness polling (Winsock2 on Windows, POSIX sockets + poll elsewhere). */
#if defined(_WIN32)
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <winsock2.h>
#include <ws2tcpip.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct { SOCKET fd; } zeo_tcp_listener;
typedef struct { SOCKET fd; } zeo_tcp_stream;
typedef struct { SOCKET fd; } zeo_udp_socket;

#define ZEO_POLLIN ((int32_t)POLLIN)
#define ZEO_POLLOUT ((int32_t)POLLOUT)
#define ZEO_POLLERR ((int32_t)POLLERR)
#define ZEO_POLLHUP ((int32_t)POLLHUP)

static volatile long zeo_wsa_init_state = 0;

static inline bool zeo_net_ensure_init(uint32_t *err_out) {
    if (InterlockedCompareExchange(&zeo_wsa_init_state, 0, 0) == 2) return true;
    while (InterlockedCompareExchange(&zeo_wsa_init_state, 1, 0) == 1) {
        Sleep(0);
    }
    if (zeo_wsa_init_state == 2) return true;
    WSADATA wsa;
    if (WSAStartup(MAKEWORD(2, 2), &wsa) != 0) {
        InterlockedExchange(&zeo_wsa_init_state, 0);
        *err_out = 4;
        return false;
    }
    InterlockedExchange(&zeo_wsa_init_state, 2);
    return true;
}

static inline uint32_t zeo_net_map_wsa_error(int code) {
    switch (code) {
        case WSAEWOULDBLOCK: return 0;
        case WSAECONNREFUSED: return 1;
        case WSAETIMEDOUT: return 2;
        case WSAEINVAL:
        case WSAEADDRNOTAVAIL:
        case WSAEAFNOSUPPORT: return 3;
        default: return 4;
    }
}

static inline uint32_t zeo_net_last_error(void) {
    return zeo_net_map_wsa_error(WSAGetLastError());
}

typedef SOCKET zeo_raw_socket;
#define ZEO_INVALID_SOCKET INVALID_SOCKET
#define zeo_close_raw_socket(s) closesocket(s)

#else

#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <netdb.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <poll.h>
#include <time.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/types.h>
#include <unistd.h>

typedef struct { int fd; } zeo_tcp_listener;
typedef struct { int fd; } zeo_tcp_stream;
typedef struct { int fd; } zeo_udp_socket;

#define ZEO_POLLIN ((int32_t)POLLIN)
#define ZEO_POLLOUT ((int32_t)POLLOUT)
#define ZEO_POLLERR ((int32_t)POLLERR)
#define ZEO_POLLHUP ((int32_t)POLLHUP)

static inline bool zeo_net_ensure_init(uint32_t *err_out) {
    (void)err_out;
    return true;
}

static inline uint32_t zeo_net_map_errno(int code) {
    switch (code) {
        case EAGAIN:
#if defined(EWOULDBLOCK) && EWOULDBLOCK != EAGAIN
        case EWOULDBLOCK:
#endif
            return 0;
        case ECONNREFUSED: return 1;
        case ETIMEDOUT: return 2;
        case EINVAL:
        case EADDRNOTAVAIL:
        case EAFNOSUPPORT: return 3;
        default: return 4;
    }
}

static inline uint32_t zeo_net_last_error(void) {
    return zeo_net_map_errno(errno);
}

typedef int zeo_raw_socket;
#define ZEO_INVALID_SOCKET (-1)
#define zeo_close_raw_socket(s) close(s)

#endif

static inline bool zeo_net_resolve_socktype(
    zeo_slice host,
    uint16_t port,
    int socktype,
    bool passive,
    struct addrinfo **out_res,
    uint32_t *err_out
) {
    if (host.length == 0 || memchr(host.data, '\0', host.length) != NULL) {
        *err_out = 3;
        return false;
    }
    char stack_buf[256];
    char *heap_buf = NULL;
    char *host_cstr = stack_buf;
    if (host.length >= sizeof(stack_buf)) {
        heap_buf = (char *)malloc(host.length + 1);
        if (heap_buf == NULL) {
            *err_out = 4;
            return false;
        }
        host_cstr = heap_buf;
    }
    memcpy(host_cstr, host.data, host.length);
    host_cstr[host.length] = '\0';

    char port_buf[16];
    snprintf(port_buf, sizeof(port_buf), "%u", (unsigned)port);

    struct addrinfo hints;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = socktype;
    if (passive) hints.ai_flags = AI_PASSIVE;

    int rc = getaddrinfo(host_cstr, port_buf, &hints, out_res);
    if (heap_buf != NULL) free(heap_buf);
    if (rc != 0 || *out_res == NULL) {
        *err_out = 3;
        return false;
    }
    return true;
}

static inline bool zeo_net_resolve(
    zeo_slice host,
    uint16_t port,
    bool passive,
    struct addrinfo **out_res,
    uint32_t *err_out
) {
    return zeo_net_resolve_socktype(host, port, SOCK_STREAM, passive, out_res, err_out);
}

static inline bool zeo_net_bind(
    zeo_slice host,
    uint16_t port,
    zeo_tcp_listener *out,
    uint32_t *err_out
) {
    if (!zeo_net_ensure_init(err_out)) return false;
    struct addrinfo *res = NULL;
    if (!zeo_net_resolve(host, port, true, &res, err_out)) return false;

    uint32_t last_err = 4;
    for (struct addrinfo *it = res; it != NULL; it = it->ai_next) {
        zeo_raw_socket s = socket(it->ai_family, it->ai_socktype, it->ai_protocol);
        if (s == ZEO_INVALID_SOCKET) {
            last_err = zeo_net_last_error();
            continue;
        }
        int yes = 1;
        setsockopt(s, SOL_SOCKET, SO_REUSEADDR, (const char *)&yes, (int)sizeof(yes));
        if (bind(s, it->ai_addr, (int)it->ai_addrlen) == 0 && listen(s, 128) == 0) {
            out->fd = s;
            freeaddrinfo(res);
            return true;
        }
        last_err = zeo_net_last_error();
        zeo_close_raw_socket(s);
    }
    freeaddrinfo(res);
    *err_out = last_err;
    return false;
}

static inline bool zeo_net_accept(
    const zeo_tcp_listener *listener,
    zeo_tcp_stream *out,
    uint32_t *err_out
) {
#if defined(_WIN32)
    zeo_raw_socket s = accept(listener->fd, NULL, NULL);
#else
    zeo_raw_socket s;
    do {
        s = accept(listener->fd, NULL, NULL);
    } while (s < 0 && errno == EINTR);
#endif
    if (s == ZEO_INVALID_SOCKET) {
        *err_out = zeo_net_last_error();
        return false;
    }
    out->fd = s;
    return true;
}

static inline bool zeo_net_set_nonblocking_raw(
    zeo_raw_socket fd,
    bool nonblocking,
    uint32_t *err_out
) {
#if defined(_WIN32)
    u_long mode = nonblocking ? 1UL : 0UL;
    if (ioctlsocket(fd, FIONBIO, &mode) != 0) {
        *err_out = zeo_net_last_error();
        return false;
    }
    return true;
#else
    int flags = fcntl(fd, F_GETFL, 0);
    if (flags < 0) {
        *err_out = zeo_net_last_error();
        return false;
    }
    int next = nonblocking ? (flags | O_NONBLOCK) : (flags & ~O_NONBLOCK);
    if (fcntl(fd, F_SETFL, next) < 0) {
        *err_out = zeo_net_last_error();
        return false;
    }
    return true;
#endif
}

static inline bool zeo_net_listener_set_nonblocking(
    const zeo_tcp_listener *listener,
    bool nonblocking,
    uint32_t *err_out
) {
    return zeo_net_set_nonblocking_raw(listener->fd, nonblocking, err_out);
}

static inline uintptr_t zeo_net_listener_fd(const zeo_tcp_listener *listener) {
    return (uintptr_t)listener->fd;
}

static inline uint16_t zeo_net_listener_port(const zeo_tcp_listener *listener) {
    struct sockaddr_storage addr;
    socklen_t len = (socklen_t)sizeof(addr);
    memset(&addr, 0, sizeof(addr));
    if (getsockname(listener->fd, (struct sockaddr *)&addr, &len) != 0) return 0;
    if (addr.ss_family == AF_INET) {
        return ntohs(((struct sockaddr_in *)&addr)->sin_port);
    }
    if (addr.ss_family == AF_INET6) {
        return ntohs(((struct sockaddr_in6 *)&addr)->sin6_port);
    }
    return 0;
}

static inline void zeo_net_close_listener(zeo_tcp_listener listener) {
    zeo_close_raw_socket(listener.fd);
}

static inline bool zeo_net_connect(
    zeo_slice host,
    uint16_t port,
    zeo_tcp_stream *out,
    uint32_t *err_out
) {
    if (!zeo_net_ensure_init(err_out)) return false;
    struct addrinfo *res = NULL;
    if (!zeo_net_resolve(host, port, false, &res, err_out)) return false;

    uint32_t last_err = 4;
    for (struct addrinfo *it = res; it != NULL; it = it->ai_next) {
        zeo_raw_socket s = socket(it->ai_family, it->ai_socktype, it->ai_protocol);
        if (s == ZEO_INVALID_SOCKET) {
            last_err = zeo_net_last_error();
            continue;
        }
        if (connect(s, it->ai_addr, (int)it->ai_addrlen) == 0) {
            out->fd = s;
            freeaddrinfo(res);
            return true;
        }
        last_err = zeo_net_last_error();
        zeo_close_raw_socket(s);
    }
    freeaddrinfo(res);
    *err_out = last_err;
    return false;
}

static inline bool zeo_net_connect_addresses_nonblocking(
    struct addrinfo *res, zeo_tcp_stream *out, uint32_t *err_out
) {
    uint32_t last_err = 4;
    for (struct addrinfo *it = res; it != NULL; it = it->ai_next) {
        zeo_raw_socket s = socket(it->ai_family, it->ai_socktype, it->ai_protocol);
        if (s == ZEO_INVALID_SOCKET) {
            last_err = zeo_net_last_error();
            continue;
        }
        if (!zeo_net_set_nonblocking_raw(s, true, &last_err)) {
            zeo_close_raw_socket(s);
            continue;
        }
        if (connect(s, it->ai_addr, (int)it->ai_addrlen) == 0) {
            out->fd = s;
            return true;
        }
#if defined(_WIN32)
        int code = WSAGetLastError();
        if (code == WSAEWOULDBLOCK || code == WSAEINPROGRESS || code == WSAEALREADY || code == WSAEISCONN) {
            out->fd = s;
            return true;
        }
        last_err = zeo_net_map_wsa_error(code);
#else
        int code = errno;
        if (code == EINPROGRESS || code == EWOULDBLOCK || code == EALREADY || code == EISCONN || code == EINTR) {
            out->fd = s;
            return true;
        }
        last_err = zeo_net_map_errno(code);
#endif
        zeo_close_raw_socket(s);
    }
    *err_out = last_err;
    return false;
}

static inline bool zeo_net_connect_nonblocking(
    zeo_slice host,
    uint16_t port,
    zeo_tcp_stream *out,
    uint32_t *err_out
) {
    if (!zeo_net_ensure_init(err_out)) return false;
    struct addrinfo *res = NULL;
    if (!zeo_net_resolve(host, port, false, &res, err_out)) return false;

    bool connected = zeo_net_connect_addresses_nonblocking(res, out, err_out);
    freeaddrinfo(res);
    return connected;
}

static inline bool zeo_net_connect_addr4_nonblocking(
    uint32_t ip, uint16_t port, zeo_tcp_stream *out, uint32_t *err_out
) {
    if (!zeo_net_ensure_init(err_out)) return false;
    struct sockaddr_in addr = {0};
    addr.sin_family = AF_INET;
    addr.sin_port = htons(port);
    addr.sin_addr.s_addr = htonl(ip);
    struct addrinfo entry = {0};
    entry.ai_family = AF_INET;
    entry.ai_socktype = SOCK_STREAM;
    entry.ai_protocol = IPPROTO_TCP;
    entry.ai_addr = (struct sockaddr *)&addr;
    entry.ai_addrlen = sizeof(addr);
    return zeo_net_connect_addresses_nonblocking(&entry, out, err_out);
}

static inline bool zeo_net_read(
    zeo_tcp_stream *stream,
    zeo_slice_mut buf,
    uintptr_t *out_n,
    uint32_t *err_out
) {
    if (buf.length == 0) {
        *out_n = 0;
        return true;
    }
#if defined(_WIN32)
    int cap = buf.length > (uintptr_t)INT_MAX ? INT_MAX : (int)buf.length;
    int n = recv(stream->fd, (char *)buf.data, cap, 0);
#else
    ssize_t n;
    do {
        n = recv(stream->fd, buf.data, buf.length, 0);
    } while (n < 0 && errno == EINTR);
#endif
    if (n < 0) {
        *err_out = zeo_net_last_error();
        return false;
    }
    *out_n = (uintptr_t)n;
    return true;
}

static inline bool zeo_net_write(
    zeo_tcp_stream *stream,
    zeo_slice buf,
    uintptr_t *out_n,
    uint32_t *err_out
) {
    if (buf.length == 0) {
        *out_n = 0;
        return true;
    }
#if defined(_WIN32)
    int cap = buf.length > (uintptr_t)INT_MAX ? INT_MAX : (int)buf.length;
    int n = send(stream->fd, (const char *)buf.data, cap, 0);
#else
#ifdef MSG_NOSIGNAL
    int send_flags = MSG_NOSIGNAL;
#else
    int send_flags = 0;
#endif
    ssize_t n;
    do {
        n = send(stream->fd, buf.data, buf.length, send_flags);
    } while (n < 0 && errno == EINTR);
#endif
    if (n < 0) {
        *err_out = zeo_net_last_error();
        return false;
    }
    *out_n = (uintptr_t)n;
    return true;
}

static inline bool zeo_net_stream_set_nonblocking(
    const zeo_tcp_stream *stream,
    bool nonblocking,
    uint32_t *err_out
) {
    return zeo_net_set_nonblocking_raw(stream->fd, nonblocking, err_out);
}

static inline bool zeo_net_set_int_sockopt(
    zeo_raw_socket fd,
    int level,
    int optname,
    int val,
    uint32_t *err_out
) {
#if defined(_WIN32)
    if (setsockopt(fd, level, optname, (const char *)&val, (int)sizeof(val)) != 0) {
        *err_out = zeo_net_last_error();
        return false;
    }
#else
    if (setsockopt(fd, level, optname, &val, (socklen_t)sizeof(val)) != 0) {
        *err_out = zeo_net_last_error();
        return false;
    }
#endif
    return true;
}

static inline bool zeo_net_stream_set_nodelay(
    const zeo_tcp_stream *stream,
    bool enabled,
    uint32_t *err_out
) {
    return zeo_net_set_int_sockopt(stream->fd, IPPROTO_TCP, TCP_NODELAY, enabled ? 1 : 0, err_out);
}

static inline bool zeo_net_stream_set_keepalive(
    const zeo_tcp_stream *stream,
    bool enabled,
    uint32_t *err_out
) {
    return zeo_net_set_int_sockopt(stream->fd, SOL_SOCKET, SO_KEEPALIVE, enabled ? 1 : 0, err_out);
}

static inline bool zeo_net_stream_set_send_buffer(
    const zeo_tcp_stream *stream,
    uintptr_t size,
    uint32_t *err_out
) {
    if (size == 0 || size > (uintptr_t)INT_MAX) {
        *err_out = 3;
        return false;
    }
    return zeo_net_set_int_sockopt(stream->fd, SOL_SOCKET, SO_SNDBUF, (int)size, err_out);
}

static inline bool zeo_net_stream_set_recv_buffer(
    const zeo_tcp_stream *stream,
    uintptr_t size,
    uint32_t *err_out
) {
    if (size == 0 || size > (uintptr_t)INT_MAX) {
        *err_out = 3;
        return false;
    }
    return zeo_net_set_int_sockopt(stream->fd, SOL_SOCKET, SO_RCVBUF, (int)size, err_out);
}

static inline bool zeo_net_stream_error(
    const zeo_tcp_stream *stream,
    int32_t *out_err,
    uint32_t *err_out
) {
    int optval = 0;
#if defined(_WIN32)
    int optlen = (int)sizeof(optval);
    if (getsockopt(stream->fd, SOL_SOCKET, SO_ERROR, (char *)&optval, &optlen) != 0) {
        *err_out = zeo_net_last_error();
        return false;
    }
#else
    socklen_t optlen = (socklen_t)sizeof(optval);
    if (getsockopt(stream->fd, SOL_SOCKET, SO_ERROR, &optval, &optlen) != 0) {
        *err_out = zeo_net_last_error();
        return false;
    }
#endif
    *out_err = (int32_t)optval;
    return true;
}

static inline bool zeo_net_stream_shutdown(
    const zeo_tcp_stream *stream,
    int32_t how,
    uint32_t *err_out
) {
    int sys_how;
#if defined(_WIN32)
    if (how == 0) sys_how = SD_RECEIVE;
    else if (how == 1) sys_how = SD_SEND;
    else if (how == 2) sys_how = SD_BOTH;
    else {
        *err_out = 3;
        return false;
    }
#else
    if (how == 0) sys_how = SHUT_RD;
    else if (how == 1) sys_how = SHUT_WR;
    else if (how == 2) sys_how = SHUT_RDWR;
    else {
        *err_out = 3;
        return false;
    }
#endif
    if (shutdown(stream->fd, sys_how) != 0) {
        *err_out = zeo_net_last_error();
        return false;
    }
    return true;
}

static inline bool zeo_net_socket_addr4(
    zeo_raw_socket fd,
    bool peer,
    uint32_t *out_ip,
    uint16_t *out_port,
    uint32_t *err_out
) {
    struct sockaddr_storage addr;
    memset(&addr, 0, sizeof(addr));
#if defined(_WIN32)
    int len = (int)sizeof(addr);
#else
    socklen_t len = (socklen_t)sizeof(addr);
#endif
    int rc = peer
        ? getpeername(fd, (struct sockaddr *)&addr, &len)
        : getsockname(fd, (struct sockaddr *)&addr, &len);
    if (rc != 0) {
        *err_out = zeo_net_last_error();
        return false;
    }
    if (addr.ss_family != AF_INET) {
        *err_out = 3;
        return false;
    }
    const struct sockaddr_in *in4 = (const struct sockaddr_in *)&addr;
    *out_ip = (uint32_t)ntohl(in4->sin_addr.s_addr);
    *out_port = (uint16_t)ntohs(in4->sin_port);
    return true;
}

static inline bool zeo_net_stream_local_addr4(
    const zeo_tcp_stream *stream,
    uint32_t *out_ip,
    uint16_t *out_port,
    uint32_t *err_out
) {
    return zeo_net_socket_addr4(stream->fd, false, out_ip, out_port, err_out);
}

static inline bool zeo_net_stream_peer_addr4(
    const zeo_tcp_stream *stream,
    uint32_t *out_ip,
    uint16_t *out_port,
    uint32_t *err_out
) {
    return zeo_net_socket_addr4(stream->fd, true, out_ip, out_port, err_out);
}

static inline bool zeo_net_listener_addr4(
    const zeo_tcp_listener *listener,
    uint32_t *out_ip,
    uint16_t *out_port,
    uint32_t *err_out
) {
    return zeo_net_socket_addr4(listener->fd, false, out_ip, out_port, err_out);
}

static inline uintptr_t zeo_net_stream_fd(const zeo_tcp_stream *stream) {
    return (uintptr_t)stream->fd;
}

static inline void zeo_net_close_stream(zeo_tcp_stream stream) {
    zeo_close_raw_socket(stream.fd);
}

static inline bool zeo_net_udp_bind(
    zeo_slice host,
    uint16_t port,
    zeo_udp_socket *out,
    uint32_t *err_out
) {
    if (!zeo_net_ensure_init(err_out)) return false;
    struct addrinfo *res = NULL;
    if (!zeo_net_resolve_socktype(host, port, SOCK_DGRAM, true, &res, err_out)) return false;

    uint32_t last_err = 4;
    for (struct addrinfo *it = res; it != NULL; it = it->ai_next) {
        zeo_raw_socket fd = socket(it->ai_family, it->ai_socktype, it->ai_protocol);
        if (fd == ZEO_INVALID_SOCKET) {
            last_err = zeo_net_last_error();
            continue;
        }
        if (bind(fd, it->ai_addr, (int)it->ai_addrlen) == 0) {
            freeaddrinfo(res);
            out->fd = fd;
            return true;
        }
        last_err = zeo_net_last_error();
        zeo_close_raw_socket(fd);
    }
    freeaddrinfo(res);
    *err_out = last_err;
    return false;
}

static inline bool zeo_net_udp_send_to(
    zeo_udp_socket *sock,
    zeo_slice host,
    uint16_t port,
    zeo_slice data,
    uintptr_t *out_sent,
    uint32_t *err_out
) {
    struct addrinfo *res = NULL;
    if (!zeo_net_resolve_socktype(host, port, SOCK_DGRAM, false, &res, err_out)) return false;
#if defined(_WIN32)
    int len = data.length > (uintptr_t)INT_MAX ? INT_MAX : (int)data.length;
    int rc = sendto(sock->fd, (const char *)data.data, len, 0, res->ai_addr, (int)res->ai_addrlen);
#else
    ssize_t rc;
    do {
        rc = sendto(sock->fd, data.data, data.length, 0, res->ai_addr, (socklen_t)res->ai_addrlen);
    } while (rc < 0 && errno == EINTR);
#endif
    uint32_t err = (rc < 0) ? zeo_net_last_error() : 0;
    freeaddrinfo(res);
    if (rc < 0) {
        *err_out = err;
        return false;
    }
    *out_sent = (uintptr_t)rc;
    return true;
}

static inline bool zeo_net_udp_recv(
    zeo_udp_socket *sock,
    zeo_slice_mut buf,
    uintptr_t *out_read,
    uint32_t *err_out
) {
#if defined(_WIN32)
    int cap = buf.length > (uintptr_t)INT_MAX ? INT_MAX : (int)buf.length;
    int rc = recvfrom(sock->fd, (char *)buf.data, cap, 0, NULL, NULL);
#else
    ssize_t rc;
    do {
        rc = recvfrom(sock->fd, buf.data, buf.length, 0, NULL, NULL);
    } while (rc < 0 && errno == EINTR);
#endif
    if (rc < 0) {
        *err_out = zeo_net_last_error();
        return false;
    }
    *out_read = (uintptr_t)rc;
    return true;
}

static inline bool zeo_net_udp_set_nonblocking(
    const zeo_udp_socket *sock,
    bool nonblocking,
    uint32_t *err_out
) {
    return zeo_net_set_nonblocking_raw(sock->fd, nonblocking, err_out);
}

static inline uintptr_t zeo_net_udp_fd(const zeo_udp_socket *sock) {
    return (uintptr_t)sock->fd;
}

static inline uint16_t zeo_net_udp_port(const zeo_udp_socket *sock) {
    struct sockaddr_storage addr;
    socklen_t len = (socklen_t)sizeof(addr);
    if (getsockname(sock->fd, (struct sockaddr *)&addr, &len) != 0) return 0;
    if (addr.ss_family == AF_INET) {
        return ntohs(((struct sockaddr_in *)&addr)->sin_port);
    }
    if (addr.ss_family == AF_INET6) {
        return ntohs(((struct sockaddr_in6 *)&addr)->sin6_port);
    }
    return 0;
}

static inline void zeo_net_close_udp(zeo_udp_socket sock) {
    zeo_close_raw_socket(sock.fd);
}

static inline bool zeo_poll_fd(
    uintptr_t fd,
    int32_t events,
    int32_t timeout_ms,
    int32_t *out_revents,
    uint32_t *err_out
) {
    if (!zeo_net_ensure_init(err_out)) return false;
#if defined(_WIN32)
    WSAPOLLFD pfd;
    pfd.fd = (SOCKET)fd;
    pfd.events = (SHORT)events;
    pfd.revents = 0;
    int rc = WSAPoll(&pfd, 1, timeout_ms);
    if (rc < 0) {
        *err_out = zeo_net_last_error();
        return false;
    }
    *out_revents = (int32_t)pfd.revents;
    return true;
#else
    struct pollfd pfd;
    pfd.fd = (int)fd;
    pfd.events = (short)events;
    pfd.revents = 0;
    int rc;
    int remaining = timeout_ms;
    struct timespec start;
    if (timeout_ms > 0 && clock_gettime(CLOCK_MONOTONIC, &start) != 0) {
        *err_out = zeo_net_last_error();
        return false;
    }
    for (;;) {
        rc = poll(&pfd, 1, remaining);
        if (rc >= 0 || errno != EINTR) break;
        if (timeout_ms < 0) continue;
        if (timeout_ms > 0) {
            struct timespec now;
            if (clock_gettime(CLOCK_MONOTONIC, &now) != 0) {
                *err_out = zeo_net_last_error();
                return false;
            }
            int64_t elapsed_ns = ((int64_t)now.tv_sec - start.tv_sec) * INT64_C(1000000000)
                + now.tv_nsec - start.tv_nsec;
            int64_t elapsed_ms = elapsed_ns / 1000000;
            if (elapsed_ms < timeout_ms) {
                remaining = timeout_ms - (int)elapsed_ms;
                continue;
            }
        }
        *out_revents = 0;
        return true;
    }
    if (rc < 0) {
        *err_out = zeo_net_last_error();
        return false;
    }
    *out_revents = (int32_t)pfd.revents;
    return true;
#endif
}

static inline bool zeo_net_raw_open_tcp(uintptr_t *out_fd, uint32_t *err_out) {
    if (!zeo_net_ensure_init(err_out)) return false;
    zeo_raw_socket s = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    if (s == ZEO_INVALID_SOCKET) {
        *err_out = zeo_net_last_error();
        return false;
    }
    if (!zeo_net_set_nonblocking_raw(s, true, err_out)) {
        zeo_close_raw_socket(s);
        return false;
    }
    uint32_t ignored = 0;
    (void)zeo_net_set_int_sockopt(s, IPPROTO_TCP, TCP_NODELAY, 1, &ignored);
    *out_fd = (uintptr_t)s;
    return true;
}

static inline bool zeo_net_raw_bind4(
    uintptr_t fd,
    uint32_t ip_be,
    uint16_t port_num,
    uint32_t *err_out
) {
    if (!zeo_net_ensure_init(err_out)) return false;
    zeo_raw_socket s = (zeo_raw_socket)fd;
    uint32_t ignored = 0;
    (void)zeo_net_set_int_sockopt(s, SOL_SOCKET, SO_REUSEADDR, 1, &ignored);
    struct sockaddr_in addr;
    memset(&addr, 0, sizeof(addr));
    addr.sin_family = AF_INET;
    addr.sin_port = htons(port_num);
    addr.sin_addr.s_addr = htonl(ip_be);
#if defined(_WIN32)
    if (bind(s, (const struct sockaddr *)&addr, (int)sizeof(addr)) != 0) {
#else
    if (bind(s, (const struct sockaddr *)&addr, (socklen_t)sizeof(addr)) != 0) {
#endif
        *err_out = zeo_net_last_error();
        return false;
    }
    return true;
}

static inline bool zeo_net_raw_listen(
    uintptr_t fd,
    int32_t backlog,
    uint32_t *err_out
) {
    if (!zeo_net_ensure_init(err_out)) return false;
    if (listen((zeo_raw_socket)fd, backlog > 0 ? (int)backlog : 512) != 0) {
        *err_out = zeo_net_last_error();
        return false;
    }
    return true;
}

static inline bool zeo_net_raw_accept(
    uintptr_t lfd,
    uintptr_t *out_fd,
    uint32_t *err_out
) {
    if (!zeo_net_ensure_init(err_out)) return false;
    zeo_raw_socket cs = accept((zeo_raw_socket)lfd, NULL, NULL);
    if (cs == ZEO_INVALID_SOCKET) {
#if defined(_WIN32)
        int code = WSAGetLastError();
        if (code == WSAEWOULDBLOCK || code == WSAEINTR || code == WSAECONNRESET) {
            *err_out = 0;
            return false;
        }
        *err_out = zeo_net_map_wsa_error(code);
#else
        int code = errno;
        if (code == EAGAIN || code == EWOULDBLOCK || code == EINTR || code == ECONNABORTED) {
            *err_out = 0;
            return false;
        }
        *err_out = zeo_net_map_errno(code);
#endif
        return false;
    }
    if (!zeo_net_set_nonblocking_raw(cs, true, err_out)) {
        zeo_close_raw_socket(cs);
        return false;
    }
    uint32_t ignored = 0;
    (void)zeo_net_set_int_sockopt(cs, IPPROTO_TCP, TCP_NODELAY, 1, &ignored);
    *out_fd = (uintptr_t)cs;
    return true;
}

static inline bool zeo_net_raw_connect4(
    uintptr_t fd,
    uint32_t ip_be,
    uint16_t port_num,
    uint32_t *err_out
) {
    if (!zeo_net_ensure_init(err_out)) return false;
    struct sockaddr_in addr;
    memset(&addr, 0, sizeof(addr));
    addr.sin_family = AF_INET;
    addr.sin_port = htons(port_num);
    addr.sin_addr.s_addr = htonl(ip_be);
#if defined(_WIN32)
    if (connect((zeo_raw_socket)fd, (const struct sockaddr *)&addr, (int)sizeof(addr)) == 0) {
        return true;
    }
    int code = WSAGetLastError();
    if (code == WSAEISCONN) return true;
    if (code == WSAEWOULDBLOCK || code == WSAEINPROGRESS || code == WSAEALREADY) {
        *err_out = 0;
        return false;
    }
    *err_out = zeo_net_map_wsa_error(code);
#else
    if (connect((zeo_raw_socket)fd, (const struct sockaddr *)&addr, (socklen_t)sizeof(addr)) == 0) {
        return true;
    }
    int code = errno;
    if (code == EISCONN) return true;
    if (code == EINPROGRESS || code == EALREADY || code == EWOULDBLOCK || code == EINTR) {
        *err_out = 0;
        return false;
    }
    *err_out = zeo_net_map_errno(code);
#endif
    return false;
}

static inline bool zeo_net_raw_recv(
    uintptr_t fd,
    uint8_t *buf,
    uintptr_t max_len,
    uintptr_t *out_n,
    uint32_t *err_out
) {
    if (!zeo_net_ensure_init(err_out)) return false;
    if (max_len == 0) {
        *out_n = 0;
        return true;
    }
#if defined(_WIN32)
    int cap = max_len > (uintptr_t)65536 ? 65536 : (int)max_len;
    int rc = recv((zeo_raw_socket)fd, (char *)buf, cap, 0);
    if (rc >= 0) {
        *out_n = (uintptr_t)rc;
        return true;
    }
    int code = WSAGetLastError();
    if (code == WSAEWOULDBLOCK || code == WSAEINTR) {
        *err_out = 0;
        return false;
    }
    *err_out = zeo_net_map_wsa_error(code);
#else
    ssize_t rc = recv((zeo_raw_socket)fd, buf, (size_t)max_len, 0);
    if (rc >= 0) {
        *out_n = (uintptr_t)rc;
        return true;
    }
    int code = errno;
    if (code == EAGAIN || code == EWOULDBLOCK || code == EINTR) {
        *err_out = 0;
        return false;
    }
    *err_out = zeo_net_map_errno(code);
#endif
    return false;
}

static inline bool zeo_net_raw_send(
    uintptr_t fd,
    const uint8_t *buf,
    uintptr_t len,
    uintptr_t *out_n,
    uint32_t *err_out
) {
    if (!zeo_net_ensure_init(err_out)) return false;
    uintptr_t off = 0;
#if defined(_WIN32)
    while (off < len) {
        uintptr_t rem = len - off;
        int chunk = rem > (uintptr_t)65536 ? 65536 : (int)rem;
        int rc = send((zeo_raw_socket)fd, (const char *)(buf + off), chunk, 0);
        if (rc > 0) {
            off += (uintptr_t)rc;
            continue;
        }
        int code = (rc == 0) ? WSAEWOULDBLOCK : WSAGetLastError();
        if (rc == 0 || code == WSAEWOULDBLOCK || code == WSAEINTR) {
            if (off > 0) {
                *out_n = off;
                return true;
            }
            *err_out = 0;
            return false;
        }
        *err_out = zeo_net_map_wsa_error(code);
        return false;
    }
#else
#ifdef MSG_NOSIGNAL
    int send_flags = MSG_NOSIGNAL;
#else
    int send_flags = 0;
#endif
    while (off < len) {
        ssize_t rc = send((zeo_raw_socket)fd, buf + off, (size_t)(len - off), send_flags);
        if (rc > 0) {
            off += (uintptr_t)rc;
            continue;
        }
        int code = (rc == 0) ? EAGAIN : errno;
        if (rc == 0 || code == EAGAIN || code == EWOULDBLOCK || code == EINTR) {
            if (off > 0) {
                *out_n = off;
                return true;
            }
            *err_out = 0;
            return false;
        }
        *err_out = zeo_net_map_errno(code);
        return false;
    }
#endif
    *out_n = off;
    return true;
}

static inline bool zeo_net_raw_addr4(
    uintptr_t fd,
    bool peer,
    uint32_t *out_ip,
    uint16_t *out_port,
    uint32_t *err_out
) {
    if (!zeo_net_ensure_init(err_out)) return false;
    return zeo_net_socket_addr4((zeo_raw_socket)fd, peer, out_ip, out_port, err_out);
}

static inline bool zeo_net_raw_shutdown(
    uintptr_t fd,
    int32_t how,
    uint32_t *err_out
) {
    if (!zeo_net_ensure_init(err_out)) return false;
    zeo_tcp_stream tmp;
    tmp.fd = (zeo_raw_socket)fd;
    return zeo_net_stream_shutdown(&tmp, how, err_out);
}

static inline void zeo_net_raw_close(uintptr_t fd) {
    uint32_t ignored = 0;
    if (!zeo_net_ensure_init(&ignored)) return;
    zeo_close_raw_socket((zeo_raw_socket)fd);
}
