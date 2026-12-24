// Runs yt-dlp's challenge solver in an embedded QuickJS, which gets no file, network or process API.
#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <process.h>
#else
#include <pthread.h>
#include <time.h>
#endif
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include "quickjs/quickjs.h"

// The player's parser recurses deeply, far past the stack of the threads that call this file.
#define THREAD_STACK ((size_t)64 << 20)
#define JS_STACK ((size_t)48 << 20)
#define JS_MEMORY ((size_t)512 << 20)

static const char solver_lib[] = {
#embed "ejs/yt.solver.lib.min.js"
    , 0
};
static const char solver_core[] = {
#embed "ejs/yt.solver.core.min.js"
    , 0
};
// yt-dlp's glue between the two scripts.
static const char solver_glue[] =
    "function require(name) { const found = (lib?.lib ?? lib)[name];"
    " if (!found) { throw 'Missing library: ' + name; } return found; }"
    "if (typeof structuredClone !== 'function') { var structuredClone = (x) => JSON.parse(JSON.stringify(x)); }";
static const char solver_prepare[] =
    "jsc.default({ type: 'player', player: INPUT, requests: [], output_preprocessed: true }).preprocessed_player";
static const char solver_load[] =
    "var SOLVERS = { n: null, sig: null }; Function('_result', INPUT)(SOLVERS); INPUT = null;"
    "if (typeof SOLVERS.n !== 'function' || typeof SOLVERS.sig !== 'function') throw 'player has no challenge functions';"
    "'ok'";

typedef struct {
    JSRuntime *runtime;
    JSContext *context;
    int64_t deadline_ms;
} Engine;

typedef struct {
    Engine *engine;
    const char *const *scripts;
    const uint8_t *input;
    size_t input_len;
    char *out;
    size_t out_len;
    int ok;
} Job;

static int64_t now_ms(void) {
#ifdef _WIN32
    return (int64_t)GetTickCount64();
#else
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
#endif
}

static int past_deadline(JSContext *context, void *opaque) {
    (void)context;
    return now_ms() >= ((Engine *)opaque)->deadline_ms;
}

static void set_output(Job *job, const char *text, size_t len) {
    job->out = malloc(len + 1);
    if (!job->out) return;
    memcpy(job->out, text, len);
    job->out[len] = 0;
    job->out_len = len;
}

static void take_value(Job *job, JSValue value) {
    JSContext *ctx = job->engine->context;
    size_t len = 0;
    const char *text = JS_ToCStringLen(ctx, &len, value);
    if (text) set_output(job, text, len);
    JS_FreeCString(ctx, text);
}

static void take_exception(Job *job) {
    JSContext *ctx = job->engine->context;
    JSValue error = JS_GetException(ctx);
    take_value(job, error);
    JS_FreeValue(ctx, error);
    if (!job->out) {
        static const char unknown[] = "JavaScript failed";
        JS_FreeValue(ctx, JS_GetException(ctx));
        set_output(job, unknown, sizeof(unknown) - 1);
    }
}

static void run_job(Job *job) {
    JSContext *ctx = job->engine->context;
    // Each job has a thread of its own, so the stack limit must follow it.
    JS_UpdateStackTop(job->engine->runtime);
    JSValue global = JS_GetGlobalObject(ctx);
    int set = JS_SetPropertyStr(ctx, global, "INPUT", JS_NewStringLen(ctx, (const char *)job->input, job->input_len));
    JS_FreeValue(ctx, global);
    if (set < 0) {
        take_exception(job);
        return;
    }
    for (const char *const *script = job->scripts; *script; script++) {
        JSValue value = JS_Eval(ctx, *script, strlen(*script), "solver", JS_EVAL_TYPE_GLOBAL);
        if (JS_IsException(value)) {
            take_exception(job);
            return;
        }
        if (!script[1]) {
            job->ok = JS_IsString(value);
            take_value(job, value);
        }
        JS_FreeValue(ctx, value);
    }
}

#ifdef _WIN32
static unsigned __stdcall thread_main(void *arg) {
    run_job(arg);
    return 0;
}

static int run_on_big_stack(Job *job) {
    HANDLE thread = (HANDLE)_beginthreadex(NULL, (unsigned)THREAD_STACK, thread_main, job, STACK_SIZE_PARAM_IS_A_RESERVATION, NULL);
    if (!thread) return 0;
    WaitForSingleObject(thread, INFINITE);
    CloseHandle(thread);
    return 1;
}
#else
static void *thread_main(void *arg) {
    run_job(arg);
    return NULL;
}

static int run_on_big_stack(Job *job) {
    pthread_attr_t attr;
    pthread_t thread;
    if (pthread_attr_init(&attr)) return 0;
    int started = !pthread_attr_setstacksize(&attr, THREAD_STACK) && !pthread_create(&thread, &attr, thread_main, job);
    pthread_attr_destroy(&attr);
    if (started) pthread_join(thread, NULL);
    return started;
}
#endif

static Engine *open_engine(void) {
    Engine *engine = calloc(1, sizeof(*engine));
    if (!engine) return NULL;
    engine->runtime = JS_NewRuntime();
    if (engine->runtime) {
        JS_SetMaxStackSize(engine->runtime, JS_STACK);
        JS_SetMemoryLimit(engine->runtime, JS_MEMORY);
        JS_SetInterruptHandler(engine->runtime, past_deadline, engine);
        engine->context = JS_NewContext(engine->runtime);
    }
    if (engine->context) return engine;
    if (engine->runtime) JS_FreeRuntime(engine->runtime);
    free(engine);
    return NULL;
}

static void close_engine(Engine *engine) {
    JS_FreeContext(engine->context);
    JS_FreeRuntime(engine->runtime);
    free(engine);
}

static int32_t run(Engine *engine, const char *const *scripts, const uint8_t *input, uint64_t len, uint32_t timeout_ms,
                   uint64_t *out, uint64_t *out_len) {
    Job job = { .engine = engine, .scripts = scripts, .input = input, .input_len = (size_t)len };
    engine->deadline_ms = now_ms() + timeout_ms;
    *out = 0;
    *out_len = 0;
    if (!run_on_big_stack(&job)) return 0;
    *out = (uint64_t)(uintptr_t)job.out;
    *out_len = job.out_len;
    return job.ok;
}

// Every function that takes `out` sets it to a text that ytm_js_free releases: the result when the
// return value is 1, else the error.

int32_t ytm_js_prepare(const uint8_t *player, uint64_t len, uint32_t timeout_ms, uint64_t *out, uint64_t *out_len) {
    static const char *const scripts[] = { solver_lib, solver_glue, solver_core, solver_prepare, NULL };
    *out = 0;
    *out_len = 0;
    Engine *engine = open_engine();
    if (!engine) return 0;
    int32_t ok = run(engine, scripts, player, len, timeout_ms, out, out_len);
    close_engine(engine);
    return ok;
}

uint64_t ytm_js_open(void) { return (uint64_t)(uintptr_t)open_engine(); }

void ytm_js_close(uint64_t engine) {
    if (engine) close_engine((Engine *)(uintptr_t)engine);
}

int32_t ytm_js_load(uint64_t engine, const uint8_t *code, uint64_t len, uint32_t timeout_ms, uint64_t *out, uint64_t *out_len) {
    static const char *const scripts[] = { solver_load, NULL };
    return run((Engine *)(uintptr_t)engine, scripts, code, len, timeout_ms, out, out_len);
}

int32_t ytm_js_solve(uint64_t engine, uint32_t sig, const uint8_t *challenge, uint64_t len, uint32_t timeout_ms, uint64_t *out, uint64_t *out_len) {
    static const char *const n_scripts[] = { "SOLVERS.n(INPUT)", NULL };
    static const char *const sig_scripts[] = { "SOLVERS.sig(INPUT)", NULL };
    return run((Engine *)(uintptr_t)engine, sig ? sig_scripts : n_scripts, challenge, len, timeout_ms, out, out_len);
}

void ytm_js_copy(uint64_t text, uint8_t *out, uint64_t len) { memcpy(out, (const void *)(uintptr_t)text, (size_t)len); }

void ytm_js_free(uint64_t text) { free((void *)(uintptr_t)text); }