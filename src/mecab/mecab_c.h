#ifndef HIKARI_MECAB_C_H
#define HIKARI_MECAB_C_H

#include <stddef.h>

typedef struct hikari_mecab hikari_mecab_t;

typedef void (*hikari_mecab_node_cb)(void *ctx,
                                     const char *surface,
                                     size_t surface_len,
                                     const char *feature,
                                     int is_unknown);

hikari_mecab_t *hikari_mecab_open(const char *dicdir,
                                  const char *rcfile,
                                  char *err_buf,
                                  size_t err_cap);

void hikari_mecab_close(hikari_mecab_t *handle);

int hikari_mecab_parse(hikari_mecab_t *handle,
                       const char *text,
                       size_t len,
                       hikari_mecab_node_cb cb,
                       void *ctx);

#endif
