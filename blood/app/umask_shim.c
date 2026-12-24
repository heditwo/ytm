#include <signal.h>
#include <sys/stat.h>
#include <unistd.h>

static volatile sig_atomic_t ytm_exit_code = 1;

static void ytm_on_alarm(int sig) {
    (void)sig;
    _exit(ytm_exit_code);
}

void ytm_app_set_private_umask(void) { umask(077); }

void ytm_app_prepare_process(void) {}

void ytm_app_exit_after(unsigned seconds, int code) {
    ytm_exit_code = code;
    signal(SIGALRM, ytm_on_alarm);
    alarm(seconds);
}

void ytm_app_cancel_exit(void) {
    alarm(0);
    signal(SIGALRM, SIG_DFL);
}

unsigned ytm_app_draws_titlebar(void) { return 0; }

void ytm_app_set_titlebar(unsigned long long host, float height, float left, float left_end,
                          float mid, float mid_end, float right, float right_end) {
    (void)host; (void)height; (void)left; (void)left_end; (void)mid; (void)mid_end; (void)right; (void)right_end;
}

unsigned ytm_app_is_maximized(unsigned long long host) {
    (void)host;
    return 0;
}
