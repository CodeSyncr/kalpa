/*
 * semtest: named POSIX semaphores (sem_open and the rest), which Swift's
 * Darwin overlay imports, and their errors as a Mac gives them. Two handles
 * on one name must share a count, and threads blocked in sem_wait must all
 * be woken. Built on a Mac (build-on-mac.sh); on Kalpa its output must match.
 */
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <semaphore.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

#define NAME "/anuvad-semtest"
#define NAME30 "anuvad-semtest-30-bytes-long.."
#define NAME31 "anuvad-semtest-31-bytes-long..."

static const char *err(int e) {
	switch (e) {
	case 0: return "ok";
	case ENOENT: return "ENOENT";
	case EEXIST: return "EEXIST";
	case EINVAL: return "EINVAL";
	case EAGAIN: return "EAGAIN";
	case EBADF: return "EBADF";
	case ENOSYS: return "ENOSYS";
	case ENAMETOOLONG: return "ENAMETOOLONG";
	case EACCES: return "EACCES";
	default: return strerror(e);
	}
}

static const char *opened(sem_t *s) { return s == SEM_FAILED ? err(errno) : "ok"; }
static const char *result(int r) { return r ? err(errno) : "ok"; }

enum { THREADS = 4, WAITS = 1000 };
static sem_t *shared;

static void *waiter(void *arg) {
	(void)arg;
	for (int i = 0; i < WAITS; i++)
		if (sem_wait(shared)) {
			printf("sem_wait failed: %s\n", err(errno));
			return 0;
		}
	return 0;
}

static volatile int woke;
static void *sleeper(void *arg) {
	if (sem_wait(arg) == 0)
		woke = 1;
	return 0;
}

int main(void) {
	sem_unlink(NAME);
	sem_unlink(NAME30);

	printf("open missing: %s\n", opened(sem_open(NAME, 0)));
	printf("unlink missing: %s\n", result(sem_unlink(NAME)));
	printf("31-byte name: %s\n", opened(sem_open(NAME31, O_CREAT, 0600, 1)));
	sem_t *s30 = sem_open(NAME30, O_CREAT, 0600, 1);
	printf("30-byte name: %s\n", opened(s30));
	if (s30 != SEM_FAILED) {
		sem_close(s30);
		sem_unlink(NAME30);
	}
	printf("value 32768: %s\n", opened(sem_open(NAME, O_CREAT, 0600, 32768)));

	sem_t *a = sem_open(NAME, O_CREAT | O_EXCL, 0600, 2);
	printf("create with value 2: %s\n", opened(a));
	if (a == SEM_FAILED)
		return 1;
	printf("trywait: %s\n", result(sem_trywait(a)));
	printf("trywait: %s\n", result(sem_trywait(a)));
	printf("trywait at 0: %s\n", result(sem_trywait(a)));
	printf("create again, O_EXCL: %s\n", opened(sem_open(NAME, O_CREAT | O_EXCL, 0600, 0)));

	sem_t *b = sem_open(NAME, O_CREAT, 0600, 5); /* exists: the value is ignored */
	printf("open again, O_CREAT: %s\n", opened(b));
	sem_t *c = sem_open(NAME, 0);
	printf("open again: %s, a new handle: %s\n", opened(c), c != a && c != b ? "yes" : "no");
	printf("trywait (the value 5 was ignored): %s\n", result(sem_trywait(b)));
	sem_post(c);
	printf("post on one handle, trywait on another: %s\n", result(sem_trywait(a)));

	shared = a;
	pthread_t t[THREADS];
	for (int i = 0; i < THREADS; i++)
		pthread_create(&t[i], 0, waiter, 0);
	for (int i = 0; i < THREADS * WAITS; i++)
		sem_post(i % 2 ? b : c);
	for (int i = 0; i < THREADS; i++)
		pthread_join(t[i], 0);
	printf("%d posts woke %d threads' waits; left over: %s\n", THREADS * WAITS, THREADS,
	       result(sem_trywait(a)));

	pthread_t s;
	pthread_create(&s, 0, sleeper, a);
	usleep(50000);
	printf("asleep before the post: %s\n", woke ? "no" : "yes");
	sem_post(b);
	pthread_join(s, 0);
	printf("woken by the post: %s\n", woke ? "yes" : "no");

	printf("close: %s\n", result(sem_close(c)));
	printf("close again: %s\n", result(sem_close(c)));
	printf("post on a closed handle: %s\n", result(sem_post(c)));
	printf("trywait on a made-up handle: %s\n", result(sem_trywait((sem_t *)(long)12345)));
	printf("unlink: %s\n", result(sem_unlink(NAME)));
	sem_post(a);
	printf("still works after unlink: %s\n", result(sem_trywait(b)));
	printf("open after unlink: %s\n", opened(sem_open(NAME, 0)));
	sem_close(a);
	sem_close(b);

	sem_t un;
	printf("sem_init: %s\n", result(sem_init(&un, 0, 1)));
	printf("sem_destroy: %s\n", result(sem_destroy(&un)));
	int v;
	printf("sem_getvalue: %s\n", result(sem_getvalue(a, &v)));
	return 0;
}
