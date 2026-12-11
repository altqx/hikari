#include "mecab_c.h"

#include <mecab.h>
#include <stdlib.h>
#include <string.h>

struct hikari_mecab {
    mecab_model_t *model;
    mecab_t *tagger;
};

static char *dup_string(const char *src) {
    size_t len = strlen(src);
    char *copy = (char *)malloc(len + 1);
    if (copy != NULL) {
        memcpy(copy, src, len + 1);
    }
    return copy;
}

static void write_error(char *buf, size_t cap, const char *msg) {
    if (buf == NULL || cap == 0) {
        return;
    }
    const char *text = (msg != NULL && msg[0] != '\0') ? msg : "failed to open MeCab dictionary";
    size_t len = strlen(text);
    if (len >= cap) {
        len = cap - 1;
    }
    memcpy(buf, text, len);
    buf[len] = '\0';
}

hikari_mecab_t *hikari_mecab_open(const char *dicdir,
                                  const char *rcfile,
                                  char *err_buf,
                                  size_t err_cap) {
    if (dicdir == NULL || rcfile == NULL) {
        write_error(err_buf, err_cap, "null dictionary path");
        return NULL;
    }

    char *arg0 = dup_string("mecab");
    char *arg1 = dup_string("-d");
    char *arg2 = dup_string(dicdir);
    char *arg3 = dup_string("-r");
    char *arg4 = dup_string(rcfile);
    if (!arg0 || !arg1 || !arg2 || !arg3 || !arg4) {
        free(arg0);
        free(arg1);
        free(arg2);
        free(arg3);
        free(arg4);
        write_error(err_buf, err_cap, "out of memory");
        return NULL;
    }

    char *argv[5] = {arg0, arg1, arg2, arg3, arg4};
    mecab_model_t *model = mecab_model_new(5, argv);
    free(arg0);
    free(arg1);
    free(arg2);
    free(arg3);
    free(arg4);

    if (model == NULL) {
        write_error(err_buf, err_cap, mecab_strerror(NULL));
        return NULL;
    }

    mecab_t *tagger = mecab_model_new_tagger(model);
    if (tagger == NULL) {
        write_error(err_buf, err_cap, mecab_strerror(NULL));
        mecab_model_destroy(model);
        return NULL;
    }

    hikari_mecab_t *handle = (hikari_mecab_t *)malloc(sizeof(hikari_mecab_t));
    if (handle == NULL) {
        write_error(err_buf, err_cap, "out of memory");
        mecab_destroy(tagger);
        mecab_model_destroy(model);
        return NULL;
    }
    handle->model = model;
    handle->tagger = tagger;
    return handle;
}

void hikari_mecab_close(hikari_mecab_t *handle) {
    if (handle == NULL) {
        return;
    }
    if (handle->tagger != NULL) {
        mecab_destroy(handle->tagger);
    }
    if (handle->model != NULL) {
        mecab_model_destroy(handle->model);
    }
    free(handle);
}

int hikari_mecab_parse(hikari_mecab_t *handle,
                       const char *text,
                       size_t len,
                       hikari_mecab_node_cb cb,
                       void *ctx) {
    if (handle == NULL || text == NULL || cb == NULL) {
        return 0;
    }

    mecab_lattice_t *lattice = mecab_model_new_lattice(handle->model);
    if (lattice == NULL) {
        return 0;
    }
    mecab_lattice_set_sentence2(lattice, text, len);
    int ok = mecab_parse_lattice(handle->tagger, lattice);
    if (ok) {
        const mecab_node_t *node = mecab_lattice_get_bos_node(lattice);
        for (; node != NULL; node = node->next) {
            if (node->stat == MECAB_BOS_NODE || node->stat == MECAB_EOS_NODE) {
                continue;
            }
            cb(ctx,
               node->surface,
               (size_t)node->length,
               node->feature,
               node->stat == MECAB_UNK_NODE ? 1 : 0);
        }
    }
    mecab_lattice_destroy(lattice);
    return ok;
}
