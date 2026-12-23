#pragma once
#include <stdbool.h>
#include <stdint.h>

#define SBP_CODE_LEN 16
#define SBP_MAX_PLAIN (65535 - 16)
#define SBP_PAYLOAD_LEN 8314915

typedef struct SbpSession SbpSession;

uint32_t sbp_version(void);
void sbp_new_code(char out[SBP_CODE_LEN + 1]);
SbpSession *sbp_responder_new(const char *code);  // NULL on error
SbpSession *sbp_initiator_new(const char *code);
// Pointers must not be NULL, even when len is 0. Return a length, or a
// negative value after which the session is unusable.
int32_t sbp_write(SbpSession *s, const uint8_t *data, uint32_t len, uint8_t *out, uint32_t cap);
int32_t sbp_read(SbpSession *s, const uint8_t *data, uint32_t len, uint8_t *out, uint32_t cap);
bool sbp_is_ready(const SbpSession *s);
void sbp_free(SbpSession *s);
