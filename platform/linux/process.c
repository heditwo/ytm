#include <signal.h>
#include <sys/stat.h>
#include <unistd.h>

static volatile sig_atomic_t ytm_exit_code = 1;

static void ytm_on_alarm(int sig) {
    (void)sig;
    _exit(ytm_exit_code);
}

void ytm_process_prepare(void) { umask(077); }

void ytm_process_exit_after(unsigned seconds, int code) {
    ytm_exit_code = code;
    signal(SIGALRM, ytm_on_alarm);
    alarm(seconds);
}

void ytm_process_cancel_exit(void) {
    alarm(0);
    signal(SIGALRM, SIG_DFL);
}
