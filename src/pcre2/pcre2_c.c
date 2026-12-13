#include "pcre2_c.h"

#define PCRE2_CODE_UNIT_WIDTH 8
#include <pcre2.h>

#include <stdlib.h>
#include <string.h>

struct hikari_pcre2_code {
    pcre2_code *code;
    int has_jit;
};

static void write_error(char *buf, size_t cap, int errcode) {
    if (buf == NULL || cap == 0) {
        return;
    }
    PCRE2_UCHAR tmp[256];
    int n = pcre2_get_error_message(errcode, tmp, sizeof(tmp));
    const char *src = (n > 0) ? (const char *)tmp : "PCRE2 compile error";
    size_t len = (n > 0) ? (size_t)n : strlen(src);
    if (len >= cap) {
        len = cap - 1;
    }
    memcpy(buf, src, len);
    buf[len] = '\0';
}

hikari_pcre2_code_t *hikari_pcre2_compile(const uint8_t *pattern,
                                          size_t pattern_len,
                                          int syntax,
                                          uint32_t flags,
                                          char *err_buf,
                                          size_t err_cap,
                                          size_t *err_offset) {
    uint32_t options = PCRE2_UTF | PCRE2_MATCH_INVALID_UTF;
    if (flags & HIKARI_PCRE2_FLAG_CASELESS) {
        options |= PCRE2_CASELESS;
    }
    if (flags & HIKARI_PCRE2_FLAG_MULTILINE) {
        options |= PCRE2_MULTILINE;
    }
    if (flags & HIKARI_PCRE2_FLAG_DOTALL) {
        options |= PCRE2_DOTALL;
    }
    if (flags & HIKARI_PCRE2_FLAG_UNICODE) {
        options |= PCRE2_UCP;
    }
    if (flags & HIKARI_PCRE2_FLAG_EXTENDED) {
        options |= PCRE2_EXTENDED;
    }
    if (flags & HIKARI_PCRE2_FLAG_NO_AUTO_CAPTURE) {
        options |= PCRE2_NO_AUTO_CAPTURE;
    }
    if (flags & HIKARI_PCRE2_FLAG_ALT_BSUX) {
        options |= PCRE2_ALT_BSUX;
    }

    pcre2_compile_context *ctx = pcre2_compile_context_create(NULL);
    if (ctx == NULL) {
        if (err_buf != NULL && err_cap > 0) {
            const char *msg = "out of memory";
            size_t len = strlen(msg);
            if (len >= err_cap) {
                len = err_cap - 1;
            }
            memcpy(err_buf, msg, len);
            err_buf[len] = '\0';
        }
        return NULL;
    }

    if (syntax == HIKARI_PCRE2_SYNTAX_ECMASCRIPT) {
        options |= PCRE2_ALT_BSUX | PCRE2_DOLLAR_ENDONLY | PCRE2_ALLOW_EMPTY_CLASS;
        pcre2_set_compile_extra_options(ctx, PCRE2_EXTRA_ALT_BSUX);
        pcre2_set_newline(ctx, PCRE2_NEWLINE_ANYCRLF);
    }

    int errcode = 0;
    PCRE2_SIZE offset = 0;
    static const uint8_t empty = 0;
    const uint8_t *pat = (pattern != NULL) ? pattern : &empty;
    pcre2_code *compiled = pcre2_compile(pat, pattern_len, options, &errcode, &offset, ctx);
    pcre2_compile_context_free(ctx);

    if (compiled == NULL) {
        write_error(err_buf, err_cap, errcode);
        if (err_offset != NULL) {
            *err_offset = (size_t)offset;
        }
        return NULL;
    }

    int has_jit = (pcre2_jit_compile(compiled, PCRE2_JIT_COMPLETE) == 0);

    hikari_pcre2_code_t *handle = (hikari_pcre2_code_t *)malloc(sizeof(hikari_pcre2_code_t));
    if (handle == NULL) {
        pcre2_code_free(compiled);
        return NULL;
    }
    handle->code = compiled;
    handle->has_jit = has_jit;
    return handle;
}

void hikari_pcre2_free(hikari_pcre2_code_t *code) {
    if (code == NULL) {
        return;
    }
    if (code->code != NULL) {
        pcre2_code_free(code->code);
    }
    free(code);
}

size_t hikari_pcre2_group_count(const hikari_pcre2_code_t *code) {
    if (code == NULL || code->code == NULL) {
        return 0;
    }
    uint32_t captures = 0;
    if (pcre2_pattern_info(code->code, PCRE2_INFO_CAPTURECOUNT, &captures) != 0) {
        return 1;
    }
    return (size_t)captures + 1;
}

hikari_pcre2_match_data_t *hikari_pcre2_match_data_create(uint32_t ovecsize) {
    return (hikari_pcre2_match_data_t *)pcre2_match_data_create(ovecsize, NULL);
}

void hikari_pcre2_match_data_free(hikari_pcre2_match_data_t *mdata) {
    if (mdata != NULL) {
        pcre2_match_data_free((pcre2_match_data *)mdata);
    }
}

int hikari_pcre2_match_with_data(const hikari_pcre2_code_t *code,
                                 hikari_pcre2_match_data_t *mdata_in,
                                 const uint8_t *subject,
                                 size_t subject_len,
                                 size_t start_offset,
                                 int match_flags,
                                 size_t *out_pairs,
                                 size_t out_group_cap) {
    if (code == NULL || code->code == NULL || start_offset > subject_len) {
        return HIKARI_PCRE2_NO_MATCH;
    }

    int own_mdata = 0;
    pcre2_match_data *mdata = (pcre2_match_data *)mdata_in;
    if (mdata == NULL) {
        mdata = pcre2_match_data_create_from_pattern(code->code, NULL);
        if (mdata == NULL) {
            return HIKARI_PCRE2_ERR_FAILED;
        }
        own_mdata = 1;
    }

    static const uint8_t empty = 0;
    const uint8_t *subj = (subject != NULL) ? subject : &empty;
    uint32_t options = 0;
    if (match_flags & HIKARI_PCRE2_MATCH_ANCHORED_WHOLE) {
        options |= PCRE2_ANCHORED | PCRE2_ENDANCHORED;
    }
    if (match_flags & HIKARI_PCRE2_MATCH_NOTBOL) {
        options |= PCRE2_NOTBOL;
    }
    if (match_flags & HIKARI_PCRE2_MATCH_NOTEOL) {
        options |= PCRE2_NOTEOL;
    }
    if (match_flags & HIKARI_PCRE2_MATCH_NOTEMPTY) {
        options |= PCRE2_NOTEMPTY;
    }
    int rc;
    if (code->has_jit && options == 0) {
        rc = pcre2_jit_match(code->code, subj, subject_len, start_offset, 0, mdata, NULL);
        if (rc == PCRE2_ERROR_JIT_STACKLIMIT) {
            rc = pcre2_match(code->code, subj, subject_len, start_offset, 0, mdata, NULL);
        }
    } else {
        rc = pcre2_match(code->code, subj, subject_len, start_offset, options, mdata, NULL);
    }
    if (rc < 0) {
        if (own_mdata) {
            pcre2_match_data_free(mdata);
        }
        if (rc == PCRE2_ERROR_NOMATCH) {
            return HIKARI_PCRE2_NO_MATCH;
        }
        if (rc == PCRE2_ERROR_MATCHLIMIT || rc == PCRE2_ERROR_DEPTHLIMIT) {
            return HIKARI_PCRE2_ERR_MATCH_LIMIT;
        }
        if (rc == PCRE2_ERROR_HEAPLIMIT) {
            return HIKARI_PCRE2_ERR_HEAP_LIMIT;
        }
        return HIKARI_PCRE2_ERR_FAILED;
    }

    const PCRE2_SIZE *ovector = pcre2_get_ovector_pointer(mdata);
    uint32_t count = pcre2_get_ovector_count(mdata);
    size_t set_groups = (rc == 0) ? (size_t)count : (size_t)rc;
    size_t write_groups = (size_t)count;
    if (write_groups > out_group_cap) {
        write_groups = out_group_cap;
    }
    for (size_t i = 0; i < write_groups; ++i) {
        PCRE2_SIZE s = (i < set_groups) ? ovector[2 * i] : PCRE2_UNSET;
        PCRE2_SIZE e = (i < set_groups) ? ovector[2 * i + 1] : PCRE2_UNSET;
        if (s == PCRE2_UNSET || e == PCRE2_UNSET) {
            out_pairs[2 * i] = SIZE_MAX;
            out_pairs[2 * i + 1] = SIZE_MAX;
        } else {
            out_pairs[2 * i] = (size_t)s;
            out_pairs[2 * i + 1] = (size_t)e;
        }
    }

    if (own_mdata) {
        pcre2_match_data_free(mdata);
    }
    return (int)write_groups;
}

int hikari_pcre2_match(const hikari_pcre2_code_t *code,
                       const uint8_t *subject,
                       size_t subject_len,
                       size_t start_offset,
                       int match_flags,
                       size_t *out_pairs,
                       size_t out_group_cap) {
    return hikari_pcre2_match_with_data(
        code, NULL, subject, subject_len, start_offset, match_flags, out_pairs, out_group_cap);
}
