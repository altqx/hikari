#ifndef HIKARI_PCRE2_C_H
#define HIKARI_PCRE2_C_H

#include <stddef.h>
#include <stdint.h>

typedef struct hikari_pcre2_code hikari_pcre2_code_t;
typedef struct hikari_pcre2_match_data hikari_pcre2_match_data_t;

enum {
    HIKARI_PCRE2_SYNTAX_PCRE = 0,
    HIKARI_PCRE2_SYNTAX_ECMASCRIPT = 1,
};

enum {
    HIKARI_PCRE2_FLAG_CASELESS = 1u << 0,
    HIKARI_PCRE2_FLAG_MULTILINE = 1u << 1,
    HIKARI_PCRE2_FLAG_DOTALL = 1u << 2,
    HIKARI_PCRE2_FLAG_UNICODE = 1u << 3,
    HIKARI_PCRE2_FLAG_EXTENDED = 1u << 4,
    HIKARI_PCRE2_FLAG_NO_AUTO_CAPTURE = 1u << 5,
    HIKARI_PCRE2_FLAG_ALT_BSUX = 1u << 6,
};

enum {
    HIKARI_PCRE2_MATCH_ANCHORED_WHOLE = 1 << 0,
    HIKARI_PCRE2_MATCH_NOTBOL = 1 << 1,
    HIKARI_PCRE2_MATCH_NOTEOL = 1 << 2,
    HIKARI_PCRE2_MATCH_NOTEMPTY = 1 << 3,
};

enum {
    HIKARI_PCRE2_NO_MATCH = 0,
    HIKARI_PCRE2_ERR_MATCH_LIMIT = -1,
    HIKARI_PCRE2_ERR_HEAP_LIMIT = -2,
    HIKARI_PCRE2_ERR_FAILED = -3,
};

hikari_pcre2_code_t *hikari_pcre2_compile(const uint8_t *pattern,
                                          size_t pattern_len,
                                          int syntax,
                                          uint32_t flags,
                                          char *err_buf,
                                          size_t err_cap,
                                          size_t *err_offset);

void hikari_pcre2_free(hikari_pcre2_code_t *code);

size_t hikari_pcre2_group_count(const hikari_pcre2_code_t *code);

hikari_pcre2_match_data_t *hikari_pcre2_match_data_create(uint32_t ovecsize);
void hikari_pcre2_match_data_free(hikari_pcre2_match_data_t *mdata);

int hikari_pcre2_match_with_data(const hikari_pcre2_code_t *code,
                                 hikari_pcre2_match_data_t *mdata,
                                 const uint8_t *subject,
                                 size_t subject_len,
                                 size_t start_offset,
                                 int match_flags,
                                 size_t *out_pairs,
                                 size_t out_group_cap);

int hikari_pcre2_match(const hikari_pcre2_code_t *code,
                       const uint8_t *subject,
                       size_t subject_len,
                       size_t start_offset,
                       int match_flags,
                       size_t *out_pairs,
                       size_t out_group_cap);

#endif
