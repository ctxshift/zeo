#ifndef INSPECTOR_H
#define INSPECTOR_H

int inspector_init(void);
void inspector_finish(void);
int inspector_terminal(void);
int inspector_key(void);
int inspector_help(void);
void inspector_usage(void);
void inspector_write(const unsigned char *text, int length);
void inspector_show_path(int index);
void inspector_number(unsigned long long value);
int inspector_open(int index);
void inspector_close(int fd);
int inspector_read(int fd, unsigned char *buffer, int length);

#endif
