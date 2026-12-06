/*
 * Bree: Luau business rules, embedded. The C interface of libbree.
 *
 * Everything crosses as UTF-8 JSON. Every char * a function returns belongs
 * to the caller: release it with bree_free. No function unwinds or aborts
 * into the caller; failures come back as JSON.
 *
 * An engine is safe to use from many threads at once.
 */
#ifndef BREE_H
#define BREE_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct BreeEngine BreeEngine;

/*
 * The version of Bree this header belongs to. A program compares it with
 * bree_version() before using the library, since a library built from
 * another version may not match these declarations.
 */
#define BREE_VERSION "0.1.0"

/* The library version, such as "0.1.0". Static: do not free. */
const char *bree_version(void);

/* Release a string returned by this library. NULL is ignored. */
void bree_free(char *ptr);

/*
 * Load rules, type check them and run their tests.
 *
 * options: {"root": "rules", "files": {"name.luau": "source", ...}}
 *       or {"dir": "path/to/rules", "reload_ms": 1000}
 *   plus, optionally:
 *     "expect": [{"name": "...", "fingerprint": "..."}]   types the caller was built with
 *     "limits": {"max_steps": n, "max_memory_bytes": n, "timeout_ms": n}
 *
 * Returns the engine, or NULL with *error set to
 * {"problems": [{"file", "line", "message"}], "message": "..."}.
 */
BreeEngine *bree_open(const char *options, char **error);

/* Free an engine and stop its reload thread. NULL is ignored. */
void bree_close(BreeEngine *engine);

/*
 * Evaluate a rule. input is JSON of input_len bytes. With a non-NULL
 * fingerprint, the call is refused with types_mismatch unless the rule's
 * Input and Output types still have that fingerprint.
 *
 * Returns {"rule", "digest", "fingerprint", "output"}
 *      or {"error": {"code", "message", "violations"?: [{"field", "message"}]}}.
 */
char *bree_evaluate(const BreeEngine *engine, const char *rule, const char *fingerprint,
                    const uint8_t *input, size_t input_len);

/* The loaded rules: [{"name", "digest", "fingerprint"}]. */
char *bree_rules(const BreeEngine *engine);

/*
 * The reloads since the last call, oldest first:
 * [{"kind": "loaded", "changed": [...], "removed": [...]}
 *  | {"kind": "refused", "problems": [...], "message": "..."}]
 */
char *bree_take_events(const BreeEngine *engine);

/*
 * Type check rule sources and run their tests, as `bree check` does.
 * request: {"root": "rules", "files": {"name.luau": "source", ...}}
 * Returns {"ok", "rules": [...], "problems": [...], "tests": [...]}.
 */
char *bree_check(const char *request);

/*
 * Check rule sources and, if their types check and their tests pass,
 * generate Go for them.
 * options: {"root": "rules", "package": "rules", "files": {...}}
 * Returns {"code": "..."} or {"problems": [...], "message": "..."}.
 */
char *bree_generate_go(const char *options);

#ifdef __cplusplus
}
#endif

#endif /* BREE_H */
