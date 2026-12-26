/*
 * dispatchtest-objc: dispatch objects as Objective-C objects under ARC, as
 * Mac programs use them: their classes, retain and release by ARC, weak
 * references, and blocks that own Objective-C objects. Links only libobjc,
 * not Foundation. Built on a Mac (build-on-mac.sh); on Kalpa its output must
 * match the Mac's.
 */
#import <dispatch/dispatch.h>
#import <objc/NSObject.h>
#import <objc/runtime.h>
#include <stdio.h>
#include <stdlib.h>
#include <stdatomic.h>
#include <unistd.h>

/* Atomic: the 100 captured objects are freed on several threads at once. */
static _Atomic int deallocs;

@interface Tracked : NSObject
@property int tag;
@end
@implementation Tracked
- (void)dealloc { deallocs++; }
@end

@interface Holder : NSObject
@property (strong) dispatch_queue_t queue;
@property (weak) dispatch_group_t weakGroup;
@end
@implementation Holder
@end

static void step(const char *name, int ok) {
	printf("%-28s %s\n", name, ok ? "ok" : "FAILED");
	fflush(stdout);
}

static void show(const char *what, id obj) {
	printf("%-28s %s\n", what, object_getClassName(obj));
}

int main(void) {
	@autoreleasepool {
		dispatch_queue_t serial = dispatch_queue_create("objc.serial", DISPATCH_QUEUE_SERIAL);
		dispatch_queue_t conc = dispatch_queue_create("objc.concurrent", DISPATCH_QUEUE_CONCURRENT);
		dispatch_group_t group = dispatch_group_create();
		dispatch_semaphore_t sem = dispatch_semaphore_create(0);
		dispatch_source_t src = dispatch_source_create(DISPATCH_SOURCE_TYPE_DATA_ADD, 0, 0, serial);
		dispatch_data_t data = dispatch_data_create("abc", 3, NULL, DISPATCH_DATA_DESTRUCTOR_DEFAULT);

		show("serial queue", serial);
		show("concurrent queue", conc);
		show("main queue", dispatch_get_main_queue());
		show("global queue", dispatch_get_global_queue(QOS_CLASS_DEFAULT, 0));
		show("group", group);
		show("semaphore", sem);
		show("source", src);
		show("data", data);

		step("queue is an OS_dispatch_object", [(id)serial isKindOfClass:objc_getClass("OS_dispatch_object")]);
		step("queue is an NSObject", [(id)serial isKindOfClass:[NSObject class]]);
		step("responds to retain", [(id)serial respondsToSelector:sel_registerName("retain")]);

		/* ARC keeps a queue alive through a property and a block. */
		Holder *h = [Holder new];
		h.queue = dispatch_queue_create("objc.held", NULL);
		__block int ran = 0;
		dispatch_sync(h.queue, ^{ ran = 1; });
		step("queue held by a property", ran == 1);

		/* A weak reference to a group goes nil once ARC releases it. */
		@autoreleasepool {
			dispatch_group_t g = dispatch_group_create();
			h.weakGroup = g;
			step("weak group while held", h.weakGroup != nil);
			g = nil;
		}
		step("weak group after release", h.weakGroup == nil);

		/* Blocks on queues own the objects they capture, and free them after. */
		deallocs = 0;
		for (int i = 0; i < 100; i++) {
			Tracked *t = [Tracked new];
			t.tag = i;
			dispatch_group_async(group, conc, ^{ (void)t.tag; });
		}
		dispatch_group_wait(group, DISPATCH_TIME_FOREVER);
		dispatch_barrier_sync(conc, ^{});
		/* The last blocks may be freed just after the group is done: allow 5 s. */
		for (int i = 0; i < 500 && deallocs < 100; i++) usleep(10000);
		step("captured objects freed", deallocs == 100);

		/* A source's handler under ARC. */
		__block unsigned long total = 0;
		dispatch_source_set_event_handler(src, ^{
			total += dispatch_source_get_data(src);
			if (total == 6) dispatch_semaphore_signal(sem);
		});
		dispatch_activate(src);
		dispatch_source_merge_data(src, 1);
		dispatch_source_merge_data(src, 2);
		dispatch_source_merge_data(src, 3);
		long w = dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 10 * NSEC_PER_SEC));
		step("source handler", w == 0 && total == 6);
		dispatch_source_cancel(src);

		/* Autorelease pools drained by a queue's work items. */
		dispatch_queue_attr_t attr = dispatch_queue_attr_make_with_autorelease_frequency(
			DISPATCH_QUEUE_SERIAL, DISPATCH_AUTORELEASE_FREQUENCY_WORK_ITEM);
		dispatch_queue_t pooled = dispatch_queue_create("objc.pooled", attr);
		deallocs = 0;
		dispatch_async(pooled, ^{
			for (int i = 0; i < 10; i++) {
				__autoreleasing Tracked *t = [Tracked new];
				(void)t;
			}
		});
		dispatch_sync(pooled, ^{});
		step("work-item autorelease pools", deallocs == 10);
	}
	printf("done\n");
	return 0;
}
