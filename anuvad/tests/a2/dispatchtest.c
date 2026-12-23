/*
 * dispatchtest: libdispatch's main features, printing only what a Mac prints
 * the same way every run. Built on a Mac (build-on-mac.sh); on Kalpa its
 * output must match the Mac's.
 */
#include <dispatch/dispatch.h>
#include <fcntl.h>
#include <pthread.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

static void step(const char *name, int ok) {
	printf("%-28s %s\n", name, ok ? "ok" : "FAILED");
	fflush(stdout);
}

static int64_t now_ns(void) {
	struct timespec ts;
	clock_gettime(CLOCK_MONOTONIC, &ts);
	return (int64_t)ts.tv_sec * 1000000000 + ts.tv_nsec;
}

static int key_value = 7;
static char queue_key;

static void work_f(void *ctx) { atomic_fetch_add((atomic_int *)ctx, 1); }

int main(void) {
	/* Serial queues run their work in order. */
	dispatch_queue_t serial = dispatch_queue_create("test.serial", DISPATCH_QUEUE_SERIAL);
	char *order = calloc(64, 1);
	for (int i = 0; i < 10; i++)
		dispatch_async(serial, ^{ char c[2] = { (char)('0' + i), 0 }; strcat(order, c); });
	dispatch_sync(serial, ^{});
	step("serial order", strcmp(order, "0123456789") == 0);
	step("queue label", strcmp(dispatch_queue_get_label(serial), "test.serial") == 0);

	/* A group waits for work on a concurrent queue. */
	dispatch_queue_t conc = dispatch_queue_create("test.concurrent", DISPATCH_QUEUE_CONCURRENT);
	dispatch_group_t group = dispatch_group_create();
	__block atomic_int count = 0;
	for (int i = 0; i < 1000; i++)
		dispatch_group_async(group, conc, ^{ atomic_fetch_add(&count, 1); });
	long w = dispatch_group_wait(group, dispatch_time(DISPATCH_TIME_NOW, 10 * NSEC_PER_SEC));
	step("group of 1000", w == 0 && count == 1000);

	/* The function forms. */
	atomic_int fcount = 0;
	for (int i = 0; i < 100; i++)
		dispatch_group_async_f(group, dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), &fcount, work_f);
	dispatch_group_wait(group, DISPATCH_TIME_FOREVER);
	step("async_f on a global queue", fcount == 100);

	/* A barrier waits for the readers before it and holds those after. */
	__block atomic_int before = 0, seen_at_barrier = -1, after_barrier_ok = 1;
	__block atomic_int barrier_done = 0;
	for (int i = 0; i < 50; i++)
		dispatch_async(conc, ^{ usleep(100); atomic_fetch_add(&before, 1); });
	dispatch_barrier_async(conc, ^{ seen_at_barrier = before; barrier_done = 1; });
	for (int i = 0; i < 50; i++)
		dispatch_async(conc, ^{ if (!barrier_done) after_barrier_ok = 0; });
	dispatch_barrier_sync(conc, ^{});
	step("barrier", seen_at_barrier == 50 && after_barrier_ok);

	/* dispatch_apply covers every index once. */
	atomic_int *hits = calloc(100, sizeof *hits);
	dispatch_apply(100, DISPATCH_APPLY_AUTO, ^(size_t i) { atomic_fetch_add(&hits[i], 1); });
	int all_once = 1;
	for (int i = 0; i < 100; i++) all_once &= hits[i] == 1;
	step("apply", all_once);

	/* Semaphores: a signal from another thread, and a timeout. */
	dispatch_semaphore_t sem = dispatch_semaphore_create(0);
	dispatch_async(dispatch_get_global_queue(QOS_CLASS_DEFAULT, 0), ^{ dispatch_semaphore_signal(sem); });
	long s1 = dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 10 * NSEC_PER_SEC));
	long s2 = dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 50 * NSEC_PER_MSEC));
	step("semaphore signal", s1 == 0);
	step("semaphore timeout", s2 != 0);

	/* dispatch_once runs its block once, from many threads. */
	static dispatch_once_t once;
	__block atomic_int once_runs = 0;
	dispatch_apply(64, conc, ^(size_t i) { (void)i; dispatch_once(&once, ^{ atomic_fetch_add(&once_runs, 1); }); });
	step("once", once_runs == 1);

	/* dispatch_after, no earlier than asked. */
	int64_t start = now_ns();
	__block int64_t waited = 0;
	dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 100 * NSEC_PER_MSEC), serial, ^{
		waited = now_ns() - start;
		dispatch_semaphore_signal(sem);
	});
	dispatch_semaphore_wait(sem, DISPATCH_TIME_FOREVER);
	step("after 100 ms", waited >= 100 * (int64_t)NSEC_PER_MSEC && waited < 5 * (int64_t)NSEC_PER_SEC);

	/* A repeating timer source, cancelled after 5 fires. */
	dispatch_source_t timer = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, serial);
	__block int fires = 0;
	dispatch_source_set_timer(timer, dispatch_time(DISPATCH_TIME_NOW, 0), 20 * NSEC_PER_MSEC, 1 * NSEC_PER_MSEC);
	dispatch_source_set_event_handler(timer, ^{ if (++fires == 5) dispatch_source_cancel(timer); });
	dispatch_source_set_cancel_handler(timer, ^{ dispatch_semaphore_signal(sem); });
	dispatch_resume(timer);
	dispatch_semaphore_wait(sem, DISPATCH_TIME_FOREVER);
	step("timer fires 5 times", fires == 5);

	/* A read source on a pipe. */
	int fds[2];
	pipe(fds);
	int rfd = fds[0];
	dispatch_source_t rd = dispatch_source_create(DISPATCH_SOURCE_TYPE_READ, (uintptr_t)rfd, 0, serial);
	char *got = calloc(32, 1);
	__block unsigned long avail = 0;
	dispatch_source_set_event_handler(rd, ^{
		avail = dispatch_source_get_data(rd);
		ssize_t n = read(rfd, got, 31);
		if (n > 0) got[n] = 0;
		dispatch_source_cancel(rd);
	});
	dispatch_source_set_cancel_handler(rd, ^{ dispatch_semaphore_signal(sem); });
	dispatch_resume(rd);
	write(fds[1], "hello pipe", 10);
	dispatch_semaphore_wait(sem, DISPATCH_TIME_FOREVER);
	step("read source", strcmp(got, "hello pipe") == 0 && avail == 10);
	close(fds[0]);
	close(fds[1]);

	/* A signal source counts SIGUSR1s. */
	signal(SIGUSR1, SIG_IGN);
	dispatch_source_t sig = dispatch_source_create(DISPATCH_SOURCE_TYPE_SIGNAL, SIGUSR1, 0, serial);
	__block unsigned long sigs = 0;
	dispatch_source_set_event_handler(sig, ^{ sigs += dispatch_source_get_data(sig); if (sigs >= 1) dispatch_semaphore_signal(sem); });
	dispatch_resume(sig);
	dispatch_sync(serial, ^{});
	kill(getpid(), SIGUSR1);
	long ws = dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 10 * NSEC_PER_SEC));
	step("signal source", ws == 0 && sigs >= 1);
	dispatch_source_cancel(sig);

	/* A data-add source coalesces what it is sent. */
	dispatch_source_t add = dispatch_source_create(DISPATCH_SOURCE_TYPE_DATA_ADD, 0, 0, serial);
	__block unsigned long total = 0;
	dispatch_source_set_event_handler(add, ^{ total += dispatch_source_get_data(add); if (total == 55) dispatch_semaphore_signal(sem); });
	dispatch_resume(add);
	for (int i = 1; i <= 10; i++) dispatch_source_merge_data(add, (unsigned long)i);
	dispatch_semaphore_wait(sem, DISPATCH_TIME_FOREVER);
	step("data-add source", total == 55);
	dispatch_source_cancel(add);

	/* Queue-specific data, seen from work on a queue it targets. */
	dispatch_queue_set_specific(serial, &queue_key, &key_value, NULL);
	dispatch_queue_t inner = dispatch_queue_create_with_target("test.inner", DISPATCH_QUEUE_SERIAL, serial);
	__block void *spec = NULL;
	dispatch_sync(inner, ^{ spec = dispatch_get_specific(&queue_key); });
	step("queue-specific via target", spec == &key_value);

	/* dispatch_data: concatenation, a subrange and mapping. */
	dispatch_data_t a = dispatch_data_create("hello, ", 7, NULL, DISPATCH_DATA_DESTRUCTOR_DEFAULT);
	dispatch_data_t b = dispatch_data_create("world", 5, NULL, DISPATCH_DATA_DESTRUCTOR_DEFAULT);
	dispatch_data_t ab = dispatch_data_create_concat(a, b);
	dispatch_data_t sub = dispatch_data_create_subrange(ab, 3, 6);
	const void *buf; size_t len;
	dispatch_data_t map = dispatch_data_create_map(sub, &buf, &len);
	step("data concat and subrange", dispatch_data_get_size(ab) == 12 && len == 6 && memcmp(buf, "lo, wo", 6) == 0);
	__block int regions = 0;
	dispatch_data_apply(ab, ^bool(dispatch_data_t r, size_t off, const void *p, size_t n) { (void)r; (void)off; (void)p; (void)n; regions++; return true; });
	step("data regions", regions == 2);
	dispatch_release(map); dispatch_release(sub); dispatch_release(ab); dispatch_release(a); dispatch_release(b);

	/* dispatch_io reads a file in one go. */
	char path[] = "/tmp/dispatchtest.XXXXXX";
	int tfd = mkstemp(path);
	write(tfd, "line one\nline two\n", 18);
	close(tfd);
	dispatch_io_t io = dispatch_io_create_with_path(DISPATCH_IO_STREAM, path, O_RDONLY, 0, serial, ^(int e) { (void)e; });
	__block size_t io_bytes = 0; __block int io_err = -1;
	dispatch_io_read(io, 0, SIZE_MAX, serial, ^(bool done, dispatch_data_t d, int e) {
		if (d) io_bytes += dispatch_data_get_size(d);
		if (done) { io_err = e; dispatch_semaphore_signal(sem); }
	});
	dispatch_semaphore_wait(sem, DISPATCH_TIME_FOREVER);
	step("io read", io_bytes == 18 && io_err == 0);
	dispatch_io_close(io, 0);
	dispatch_release(io);
	unlink(path);

	/* Suspended queues hold their work until resumed. */
	__block int ran = 0;
	dispatch_suspend(serial);
	dispatch_async(serial, ^{ ran = 1; });
	usleep(50000);
	int ran_while_suspended = ran;
	dispatch_resume(serial);
	dispatch_sync(serial, ^{});
	step("suspend and resume", ran_while_suspended == 0 && ran == 1);

	/* Work-item blocks: wait, notify and cancel. */
	dispatch_block_t blk = dispatch_block_create(0, ^{ usleep(1000); });
	dispatch_async(conc, blk);
	long bw = dispatch_block_wait(blk, dispatch_time(DISPATCH_TIME_NOW, 10 * NSEC_PER_SEC));
	dispatch_block_t never = dispatch_block_create(0, ^{ abort(); });
	dispatch_block_cancel(never);
	dispatch_async(conc, never);
	dispatch_barrier_sync(conc, ^{});
	step("block wait and cancel", bw == 0 && dispatch_block_testcancel(never) != 0);

	/* The main queue, from dispatch_main; work there ends the program. */
	dispatch_group_notify(group, dispatch_get_main_queue(), ^{
		step("main queue", pthread_main_np() == 1);
		printf("done\n");
		exit(0);
	});
	dispatch_main();
}
