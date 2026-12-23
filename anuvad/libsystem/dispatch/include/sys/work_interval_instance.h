/*
 * The work-interval instance calls of libsystem_kernel, which libdispatch's
 * workgroups (os_workgroup_interval_*) use. Apple doesn't publish their
 * header; these declarations follow libdispatch's calls. Anuvad's libSystem
 * (src/workinterval.c) keeps the values in user space: on Linux a work
 * interval is a scheduling hint with no kernel object behind it.
 */
#ifndef _ANUVAD_SYS_WORK_INTERVAL_INSTANCE_H_
#define _ANUVAD_SYS_WORK_INTERVAL_INSTANCE_H_

#include <stddef.h>
#include <stdint.h>
#include <sys/work_interval.h>

struct work_interval_data {
	uint64_t wid_external_wakeups;
	uint64_t wid_total_wakeups;
	uint64_t wid_cycles;
	uint64_t wid_instructions;
	uint64_t wid_user_time_mach;
	uint64_t wid_system_time_mach;
};

extern int __work_interval_ctl(uint32_t operation, uint64_t work_interval_id, void *arg, size_t len);

extern work_interval_instance_t work_interval_instance_alloc(work_interval_t interval);
extern void work_interval_instance_free(work_interval_instance_t instance);
extern void work_interval_instance_clear(work_interval_instance_t instance);
extern void work_interval_instance_set_start(work_interval_instance_t instance, uint64_t start);
extern void work_interval_instance_set_deadline(work_interval_instance_t instance, uint64_t deadline);
extern void work_interval_instance_set_finish(work_interval_instance_t instance, uint64_t finish);
extern void work_interval_instance_set_complexity(work_interval_instance_t instance, uint64_t complexity);
extern int work_interval_instance_start(work_interval_instance_t instance);
extern int work_interval_instance_update(work_interval_instance_t instance);
extern int work_interval_instance_finish(work_interval_instance_t instance);
extern int work_interval_instance_get_telemetry_data(work_interval_instance_t instance,
		struct work_interval_data *data, size_t size);

#endif
