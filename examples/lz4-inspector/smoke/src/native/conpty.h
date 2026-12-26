#ifndef INSPECTOR_SMOKE_CONPTY_H
#define INSPECTOR_SMOKE_CONPTY_H

void *smoke_open(void);
int smoke_close(void *session);
int smoke_expect(void *session, const unsigned char *text, int length);
int smoke_write(void *session, const unsigned char *key, int length);
int smoke_wait(void *session);

#endif
