#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>

typedef struct {
    void *bytes;
    void (*complete)(void *, int32_t);
    void (*closed)(void *);
    unsigned phase;
    bool cancelled;
} request;

void *queue_start(void *bytes, void (*complete)(void *, int32_t), void (*closed)(void *)) {
    request *r = calloc(1, sizeof(*r));
    if (r) {
        r->bytes = bytes;
        r->complete = complete;
        r->closed = closed;
    }
    return r;
}

void *queue_bytes(void *context) {
    request *r = context;
    return r->bytes;
}

void queue_cancel(void *context) {
    request *r = context;
    if (r->phase == 0) r->cancelled = true;
}

bool queue_turn(void *context) {
    request *r = context;
    if (r->phase == 0) {
        r->complete(r, r->cancelled);
        r->phase = 1;
        return false;
    }
    if (r->phase == 1) {
        r->closed(r);
        r->bytes = NULL;
        r->phase = 2;
    }
    return true;
}

void queue_destroy(void *context) {
    request *r = context;
    if (r->phase != 2) abort();
    free(r);
}
