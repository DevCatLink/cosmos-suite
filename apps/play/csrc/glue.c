// Glue between moonlight-common-c and Rust: its log callback is printf-style (variadic), which
// stable Rust can't implement, so it is formatted here and handed over as one line.
#include <stdarg.h>
#include <stdio.h>
#include "Limelight.h"

extern void gp_log_line(const char* line);

static void gp_log(const char* fmt, ...) {
    char buf[1024];
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(buf, sizeof(buf), fmt, ap);
    va_end(ap);
    gp_log_line(buf);
}

void gp_install_log(void) { LiSetLoggingCallback(gp_log); }
