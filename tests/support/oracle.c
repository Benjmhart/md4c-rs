/*
 * C differential-test oracle for the md4c-rs port.
 *
 * Compiles against the unmodified upstream md4c.c/md4c-html.c/entity.c and
 * exposes two entry points:
 *   - oracle_html:   md_html() output (byte-identical reference).
 *   - oracle_events: the full callback event stream (enter/leave block and
 *     span, text with its MD_TEXTTYPE) serialised as text so the Rust side
 *     can compare it against its own visitor-based recording.
 *
 * Event format (one event per line, '\n' terminated):
 *   T<type> <hex>          text; <hex> is lowercase hex of the bytes
 *   B+<type> [detail]      enter block
 *   B-<type> [detail]      leave block
 *   S+<type> [detail]      enter span
 *   S-<type> [detail]      leave span
 * Attribute serialisation: A<size>:<hex>|<n> <t0>,<o0> ... <final_off>
 *   where <n> is the number of substr_offsets[i] strictly below <size>.
 */

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "entity.h"
#include "md4c.h"
#include "md4c-html.h"

typedef struct BUF_tag BUF;
struct BUF_tag {
    char* data;
    size_t size;
    size_t cap;
};

static void
buf_reserve(BUF* b, size_t extra)
{
    if(b->size + extra + 1 > b->cap) {
        size_t new_cap = b->cap > 0 ? b->cap + b->cap / 2 : 256;
        while(new_cap < b->size + extra + 1)
            new_cap += new_cap / 2;
        b->data = (char*) realloc(b->data, new_cap);
        b->cap = new_cap;
    }
}

static void
buf_append(BUF* b, const char* s, size_t n)
{
    buf_reserve(b, n);
    memcpy(b->data + b->size, s, n);
    b->size += n;
    b->data[b->size] = '\0';
}

static void
buf_str(BUF* b, const char* s)
{
    buf_append(b, s, strlen(s));
}

static const char HEX[] = "0123456789abcdef";

static void
buf_hex(BUF* b, const unsigned char* data, size_t n)
{
    size_t i;
    char tmp[2];
    for(i = 0; i < n; i++) {
        tmp[0] = HEX[data[i] >> 4];
        tmp[1] = HEX[data[i] & 0xf];
        buf_append(b, tmp, 2);
    }
}

static void
buf_u32(BUF* b, unsigned v)
{
    char tmp[32];
    int n = sprintf(tmp, "%u", v);
    buf_append(b, tmp, (size_t) n);
}

static void
buf_int(BUF* b, int v)
{
    char tmp[32];
    int n = sprintf(tmp, "%d", v);
    buf_append(b, tmp, (size_t) n);
}

static void
append_attr(BUF* b, const MD_ATTRIBUTE* attr)
{
    unsigned n_substr = 0;

    buf_str(b, "A");
    buf_u32(b, attr->size);
    buf_str(b, ":");
    if(attr->text != NULL)
        buf_hex(b, (const unsigned char*) attr->text, attr->size);
    if(attr->size == 0) {
        buf_str(b, "|0 0");
        return;
    }

    while(attr->substr_offsets[n_substr] < attr->size)
        n_substr++;

    buf_str(b, "|");
    buf_u32(b, n_substr);
    {
        unsigned i;
        for(i = 0; i < n_substr; i++) {
            buf_str(b, " ");
            buf_u32(b, (unsigned) attr->substr_types[i]);
            buf_str(b, ",");
            buf_u32(b, attr->substr_offsets[i]);
        }
        buf_str(b, " ");
        buf_u32(b, attr->substr_offsets[n_substr]);
    }
}

static int
enter_block_cb(MD_BLOCKTYPE type, void* detail, void* userdata)
{
    BUF* b = (BUF*) userdata;
    buf_str(b, "B+");
    buf_u32(b, (unsigned) type);
    switch(type) {
        case MD_BLOCK_UL: {
            MD_BLOCK_UL_DETAIL* d = (MD_BLOCK_UL_DETAIL*) detail;
            buf_str(b, " ");
            buf_int(b, d->is_tight);
            buf_str(b, " ");
            buf_u32(b, (unsigned char) d->mark);
            break;
        }
        case MD_BLOCK_OL: {
            MD_BLOCK_OL_DETAIL* d = (MD_BLOCK_OL_DETAIL*) detail;
            buf_str(b, " ");
            buf_u32(b, d->start);
            buf_str(b, " ");
            buf_int(b, d->is_tight);
            buf_str(b, " ");
            buf_u32(b, (unsigned char) d->mark_delimiter);
            break;
        }
        case MD_BLOCK_LI: {
            MD_BLOCK_LI_DETAIL* d = (MD_BLOCK_LI_DETAIL*) detail;
            buf_str(b, " ");
            buf_int(b, d->is_task);
            buf_str(b, " ");
            buf_u32(b, (unsigned char) d->task_mark);
            buf_str(b, " ");
            buf_u32(b, d->task_mark_offset);
            break;
        }
        case MD_BLOCK_H: {
            MD_BLOCK_H_DETAIL* d = (MD_BLOCK_H_DETAIL*) detail;
            buf_str(b, " ");
            buf_u32(b, d->level);
            break;
        }
        case MD_BLOCK_CODE: {
            MD_BLOCK_CODE_DETAIL* d = (MD_BLOCK_CODE_DETAIL*) detail;
            buf_str(b, " ");
            buf_u32(b, (unsigned char) d->fence_char);
            buf_str(b, " ");
            append_attr(b, &d->info);
            buf_str(b, " ");
            append_attr(b, &d->lang);
            break;
        }
        case MD_BLOCK_TABLE: {
            MD_BLOCK_TABLE_DETAIL* d = (MD_BLOCK_TABLE_DETAIL*) detail;
            buf_str(b, " ");
            buf_u32(b, d->col_count);
            buf_str(b, " ");
            buf_u32(b, d->head_row_count);
            buf_str(b, " ");
            buf_u32(b, d->body_row_count);
            break;
        }
        case MD_BLOCK_TH:
        case MD_BLOCK_TD: {
            MD_BLOCK_TD_DETAIL* d = (MD_BLOCK_TD_DETAIL*) detail;
            buf_str(b, " ");
            buf_u32(b, (unsigned) d->align);
            break;
        }
        case MD_BLOCK_ADMONITION: {
            MD_BLOCK_ADMONITION_DETAIL* d = (MD_BLOCK_ADMONITION_DETAIL*) detail;
            buf_str(b, " ");
            append_attr(b, &d->type);
            break;
        }
        case MD_BLOCK_FOOTNOTE_DEF: {
            MD_BLOCK_FOOTNOTE_DEF_DETAIL* d = (MD_BLOCK_FOOTNOTE_DEF_DETAIL*) detail;
            buf_str(b, " ");
            buf_u32(b, d->id);
            buf_str(b, " ");
            buf_u32(b, d->ref_count);
            buf_str(b, " ");
            append_attr(b, &d->label);
            break;
        }
        case MD_BLOCK_BLANK: {
            MD_BLOCK_BLANK_DETAIL* d = (MD_BLOCK_BLANK_DETAIL*) detail;
            buf_str(b, " ");
            buf_u32(b, d->line_count);
            break;
        }
        default:
            break;
    }
    buf_str(b, "\n");
    return 0;
}

static int
leave_block_cb(MD_BLOCKTYPE type, void* detail, void* userdata)
{
    BUF* b = (BUF*) userdata;
    buf_str(b, "B-");
    buf_u32(b, (unsigned) type);
    switch(type) {
        case MD_BLOCK_UL: {
            MD_BLOCK_UL_DETAIL* d = (MD_BLOCK_UL_DETAIL*) detail;
            buf_str(b, " ");
            buf_int(b, d->is_tight);
            buf_str(b, " ");
            buf_u32(b, (unsigned char) d->mark);
            break;
        }
        case MD_BLOCK_OL: {
            MD_BLOCK_OL_DETAIL* d = (MD_BLOCK_OL_DETAIL*) detail;
            buf_str(b, " ");
            buf_u32(b, d->start);
            buf_str(b, " ");
            buf_int(b, d->is_tight);
            buf_str(b, " ");
            buf_u32(b, (unsigned char) d->mark_delimiter);
            break;
        }
        case MD_BLOCK_LI: {
            MD_BLOCK_LI_DETAIL* d = (MD_BLOCK_LI_DETAIL*) detail;
            buf_str(b, " ");
            buf_int(b, d->is_task);
            buf_str(b, " ");
            buf_u32(b, (unsigned char) d->task_mark);
            buf_str(b, " ");
            buf_u32(b, d->task_mark_offset);
            break;
        }
        case MD_BLOCK_H: {
            MD_BLOCK_H_DETAIL* d = (MD_BLOCK_H_DETAIL*) detail;
            buf_str(b, " ");
            buf_u32(b, d->level);
            break;
        }
        case MD_BLOCK_CODE: {
            MD_BLOCK_CODE_DETAIL* d = (MD_BLOCK_CODE_DETAIL*) detail;
            buf_str(b, " ");
            buf_u32(b, (unsigned char) d->fence_char);
            buf_str(b, " ");
            append_attr(b, &d->info);
            buf_str(b, " ");
            append_attr(b, &d->lang);
            break;
        }
        case MD_BLOCK_TABLE: {
            MD_BLOCK_TABLE_DETAIL* d = (MD_BLOCK_TABLE_DETAIL*) detail;
            buf_str(b, " ");
            buf_u32(b, d->col_count);
            buf_str(b, " ");
            buf_u32(b, d->head_row_count);
            buf_str(b, " ");
            buf_u32(b, d->body_row_count);
            break;
        }
        case MD_BLOCK_TH:
        case MD_BLOCK_TD: {
            MD_BLOCK_TD_DETAIL* d = (MD_BLOCK_TD_DETAIL*) detail;
            buf_str(b, " ");
            buf_u32(b, (unsigned) d->align);
            break;
        }
        case MD_BLOCK_ADMONITION: {
            MD_BLOCK_ADMONITION_DETAIL* d = (MD_BLOCK_ADMONITION_DETAIL*) detail;
            buf_str(b, " ");
            append_attr(b, &d->type);
            break;
        }
        case MD_BLOCK_FOOTNOTE_DEF: {
            MD_BLOCK_FOOTNOTE_DEF_DETAIL* d = (MD_BLOCK_FOOTNOTE_DEF_DETAIL*) detail;
            buf_str(b, " ");
            buf_u32(b, d->id);
            buf_str(b, " ");
            buf_u32(b, d->ref_count);
            buf_str(b, " ");
            append_attr(b, &d->label);
            break;
        }
        case MD_BLOCK_BLANK: {
            MD_BLOCK_BLANK_DETAIL* d = (MD_BLOCK_BLANK_DETAIL*) detail;
            buf_str(b, " ");
            buf_u32(b, d->line_count);
            break;
        }
        default:
            break;
    }
    buf_str(b, "\n");
    return 0;
}

static int
enter_span_cb(MD_SPANTYPE type, void* detail, void* userdata)
{
    BUF* b = (BUF*) userdata;
    buf_str(b, "S+");
    buf_u32(b, (unsigned) type);
    switch(type) {
        case MD_SPAN_A: {
            MD_SPAN_A_DETAIL* d = (MD_SPAN_A_DETAIL*) detail;
            buf_str(b, " ");
            buf_int(b, d->is_autolink);
            buf_str(b, " ");
            append_attr(b, &d->href);
            buf_str(b, " ");
            append_attr(b, &d->title);
            break;
        }
        case MD_SPAN_IMG: {
            MD_SPAN_IMG_DETAIL* d = (MD_SPAN_IMG_DETAIL*) detail;
            buf_str(b, " ");
            append_attr(b, &d->src);
            buf_str(b, " ");
            append_attr(b, &d->title);
            break;
        }
        case MD_SPAN_WIKILINK: {
            MD_SPAN_WIKILINK_DETAIL* d = (MD_SPAN_WIKILINK_DETAIL*) detail;
            buf_str(b, " ");
            append_attr(b, &d->target);
            break;
        }
        case MD_SPAN_FOOTNOTE_REF: {
            MD_SPAN_FOOTNOTE_REF_DETAIL* d = (MD_SPAN_FOOTNOTE_REF_DETAIL*) detail;
            buf_str(b, " ");
            buf_u32(b, d->id);
            buf_str(b, " ");
            buf_u32(b, d->ref_id);
            buf_str(b, " ");
            append_attr(b, &d->label);
            break;
        }
        default:
            break;
    }
    buf_str(b, "\n");
    return 0;
}

static int
leave_span_cb(MD_SPANTYPE type, void* detail, void* userdata)
{
    BUF* b = (BUF*) userdata;
    buf_str(b, "S-");
    buf_u32(b, (unsigned) type);
    switch(type) {
        case MD_SPAN_A: {
            MD_SPAN_A_DETAIL* d = (MD_SPAN_A_DETAIL*) detail;
            buf_str(b, " ");
            buf_int(b, d->is_autolink);
            buf_str(b, " ");
            append_attr(b, &d->href);
            buf_str(b, " ");
            append_attr(b, &d->title);
            break;
        }
        case MD_SPAN_IMG: {
            MD_SPAN_IMG_DETAIL* d = (MD_SPAN_IMG_DETAIL*) detail;
            buf_str(b, " ");
            append_attr(b, &d->src);
            buf_str(b, " ");
            append_attr(b, &d->title);
            break;
        }
        case MD_SPAN_WIKILINK: {
            MD_SPAN_WIKILINK_DETAIL* d = (MD_SPAN_WIKILINK_DETAIL*) detail;
            buf_str(b, " ");
            append_attr(b, &d->target);
            break;
        }
        case MD_SPAN_FOOTNOTE_REF: {
            MD_SPAN_FOOTNOTE_REF_DETAIL* d = (MD_SPAN_FOOTNOTE_REF_DETAIL*) detail;
            buf_str(b, " ");
            buf_u32(b, d->id);
            buf_str(b, " ");
            buf_u32(b, d->ref_id);
            buf_str(b, " ");
            append_attr(b, &d->label);
            break;
        }
        default:
            break;
    }
    buf_str(b, "\n");
    return 0;
}

static int
text_cb(MD_TEXTTYPE type, const MD_CHAR* text, MD_SIZE size, void* userdata)
{
    BUF* b = (BUF*) userdata;
    buf_str(b, "T");
    buf_u32(b, (unsigned) type);
    buf_str(b, " ");
    buf_hex(b, (const unsigned char*) text, size);
    buf_str(b, "\n");
    return 0;
}

int
oracle_events(const char* input, size_t size, unsigned parser_flags, char** out, size_t* out_size)
{
    MD_PARSER parser;
    BUF b = { NULL, 0, 0 };
    int ret;

    memset(&parser, 0, sizeof(parser));
    parser.flags = parser_flags;
    parser.enter_block = enter_block_cb;
    parser.leave_block = leave_block_cb;
    parser.enter_span = enter_span_cb;
    parser.leave_span = leave_span_cb;
    parser.text = text_cb;

    ret = md_parse(input, (MD_SIZE) size, &parser, (void*) &b);

    *out = b.data;
    *out_size = b.size;
    return ret;
}

typedef struct ABORT_STATE_tag ABORT_STATE;
struct ABORT_STATE_tag {
    BUF b;
    size_t count;
    size_t abort_at;
    int abort_code;
};

static int
abort_check(ABORT_STATE* s)
{
    s->count++;
    return (s->count == s->abort_at) ? s->abort_code : 0;
}

static int
abort_enter_block_cb(MD_BLOCKTYPE type, void* detail, void* userdata)
{
    ABORT_STATE* s = (ABORT_STATE*) userdata;
    enter_block_cb(type, detail, &s->b);
    return abort_check(s);
}

static int
abort_leave_block_cb(MD_BLOCKTYPE type, void* detail, void* userdata)
{
    ABORT_STATE* s = (ABORT_STATE*) userdata;
    leave_block_cb(type, detail, &s->b);
    return abort_check(s);
}

static int
abort_enter_span_cb(MD_SPANTYPE type, void* detail, void* userdata)
{
    ABORT_STATE* s = (ABORT_STATE*) userdata;
    enter_span_cb(type, detail, &s->b);
    return abort_check(s);
}

static int
abort_leave_span_cb(MD_SPANTYPE type, void* detail, void* userdata)
{
    ABORT_STATE* s = (ABORT_STATE*) userdata;
    leave_span_cb(type, detail, &s->b);
    return abort_check(s);
}

static int
abort_text_cb(MD_TEXTTYPE type, const MD_CHAR* text, MD_SIZE size, void* userdata)
{
    ABORT_STATE* s = (ABORT_STATE*) userdata;
    text_cb(type, text, size, &s->b);
    return abort_check(s);
}

int
oracle_events_abort(const char* input, size_t size, unsigned parser_flags,
                    size_t abort_at, int abort_code, char** out, size_t* out_size)
{
    MD_PARSER parser;
    ABORT_STATE s;
    int ret;

    memset(&s, 0, sizeof(s));
    s.abort_at = abort_at;
    s.abort_code = abort_code;

    memset(&parser, 0, sizeof(parser));
    parser.flags = parser_flags;
    parser.enter_block = abort_enter_block_cb;
    parser.leave_block = abort_leave_block_cb;
    parser.enter_span = abort_enter_span_cb;
    parser.leave_span = abort_leave_span_cb;
    parser.text = abort_text_cb;

    ret = md_parse(input, (MD_SIZE) size, &parser, (void*) &s);

    *out = s.b.data;
    *out_size = s.b.size;
    return ret;
}

struct HTML_SINK {
    char* data;
    size_t size;
    size_t cap;
};

static void
html_out(const MD_CHAR* text, MD_SIZE size, void* userdata)
{
    struct HTML_SINK* s = (struct HTML_SINK*) userdata;
    if(s->size + size + 1 > s->cap) {
        size_t new_cap = s->cap > 0 ? s->cap + s->cap / 2 : 256;
        while(new_cap < s->size + size + 1)
            new_cap += new_cap / 2;
        s->data = (char*) realloc(s->data, new_cap);
        s->cap = new_cap;
    }
    memcpy(s->data + s->size, text, size);
    s->size += size;
    s->data[s->size] = '\0';
}

int
oracle_html(const char* input, size_t size, unsigned parser_flags, unsigned renderer_flags,
            char** out, size_t* out_size)
{
    struct HTML_SINK s = { NULL, 0, 0 };
    int ret = md_html(input, (MD_SIZE) size, html_out, (void*) &s, parser_flags, renderer_flags);
    *out = s.data;
    *out_size = s.size;
    return ret;
}

void
oracle_free(void* ptr)
{
    free(ptr);
}

int
oracle_entity_lookup(const char* name, size_t size, unsigned* cp0, unsigned* cp1)
{
    const ENTITY* ent = entity_lookup(name, size);
    if(ent == NULL)
        return 0;
    *cp0 = ent->codepoints[0];
    *cp1 = ent->codepoints[1];
    return 1;
}
