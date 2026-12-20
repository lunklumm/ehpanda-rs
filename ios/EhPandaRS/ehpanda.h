#ifndef EHPANDA_H
#define EHPANDA_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Opens a gallery URL / gid and prepares the Rust reader.
 * cookie_header may be empty or a raw `k=v; k2=v2` Cookie header.
 * Returns a JSON string (free with ehpanda_free_string). */
char *ehpanda_open_gallery(const char *cookie_header, const char *gallery_input);

/* Loads one 1-based page. Returns a JSON string (free with ehpanda_free_string). */
char *ehpanda_request_page(uint32_t page);

/* Releases the current gallery/reader. */
void ehpanda_close_gallery(void);

/* Frees any string returned by this library. */
void ehpanda_free_string(char *ptr);

/* Returns a heap-allocated version string (free with ehpanda_free_string). */
char *ehpanda_version(void);

#ifdef __cplusplus
}
#endif

#endif
