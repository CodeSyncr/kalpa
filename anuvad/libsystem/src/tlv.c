/* Thread-local variables (__thread, C++ thread_local) in Mac programs.
 * For each one the linker leaves a descriptor in an image's
 * S_THREAD_LOCAL_VARIABLES section: a thunk (bound to _tlv_bootstrap), a
 * key and an offset. As each image arrives, this gives it a pthread key and
 * points its thunks at tlv_get_addr, which finds the calling thread's copy
 * of the image's variables under that key, making it on first use from the
 * image's S_THREAD_LOCAL_REGULAR and S_THREAD_LOCAL_ZEROFILL sections. */
#include "internal.h"
#include <mach-o/loader.h>
#include <pthread.h>

struct tlv_image {
	const char *init; /* the first variables' initial values */
	size_t init_size;
	size_t size;
	size_t align;
};

struct anuvad_tlv_term {
	void (*f)(void *);
	void *obj;
	struct anuvad_tlv_term *next;
};

static struct tlv_image *by_key[ANUVAD_TSD_SLOTS];

void *__anuvad_tlv_get_addr(struct tlv_descriptor *d);

/* The thunk keeps every register a caller expects kept: Apple's compilers
 * treat it as preserving all but x16, x17 and lr on arm64, and all but rax
 * and rdi on x86_64. Only the first use on a thread calls into C. */
#if defined(__aarch64__)
__asm__(".text\n"
	".globl ___anuvad_tlv_get_addr\n"
	".private_extern ___anuvad_tlv_get_addr\n"
	".p2align 2\n"
	"___anuvad_tlv_get_addr:\n"
	"	ldr x16, [x0, #8]\n"
	"	mrs x17, tpidr_el0\n"
	"	ldr x16, [x17, x16, lsl #3]\n"
	"	cbz x16, 1f\n"
	"	ldr x17, [x0, #16]\n"
	"	add x0, x16, x17\n"
	"	ret\n"
	"1:	stp x29, x30, [sp, #-16]!\n"
	"	mov x29, sp\n"
	"	sub sp, sp, #640\n"
	"	stp x1, x2, [sp, #0]\n"
	"	stp x3, x4, [sp, #16]\n"
	"	stp x5, x6, [sp, #32]\n"
	"	stp x7, x8, [sp, #48]\n"
	"	stp x9, x10, [sp, #64]\n"
	"	stp x11, x12, [sp, #80]\n"
	"	stp x13, x14, [sp, #96]\n"
	"	stp x15, x18, [sp, #112]\n"
	"	stp q0, q1, [sp, #128]\n"
	"	stp q2, q3, [sp, #160]\n"
	"	stp q4, q5, [sp, #192]\n"
	"	stp q6, q7, [sp, #224]\n"
	"	stp q8, q9, [sp, #256]\n"
	"	stp q10, q11, [sp, #288]\n"
	"	stp q12, q13, [sp, #320]\n"
	"	stp q14, q15, [sp, #352]\n"
	"	stp q16, q17, [sp, #384]\n"
	"	stp q18, q19, [sp, #416]\n"
	"	stp q20, q21, [sp, #448]\n"
	"	stp q22, q23, [sp, #480]\n"
	"	stp q24, q25, [sp, #512]\n"
	"	stp q26, q27, [sp, #544]\n"
	"	stp q28, q29, [sp, #576]\n"
	"	stp q30, q31, [sp, #608]\n"
	"	bl ___anuvad_tlv_slow\n"
	"	ldp x1, x2, [sp, #0]\n"
	"	ldp x3, x4, [sp, #16]\n"
	"	ldp x5, x6, [sp, #32]\n"
	"	ldp x7, x8, [sp, #48]\n"
	"	ldp x9, x10, [sp, #64]\n"
	"	ldp x11, x12, [sp, #80]\n"
	"	ldp x13, x14, [sp, #96]\n"
	"	ldp x15, x18, [sp, #112]\n"
	"	ldp q0, q1, [sp, #128]\n"
	"	ldp q2, q3, [sp, #160]\n"
	"	ldp q4, q5, [sp, #192]\n"
	"	ldp q6, q7, [sp, #224]\n"
	"	ldp q8, q9, [sp, #256]\n"
	"	ldp q10, q11, [sp, #288]\n"
	"	ldp q12, q13, [sp, #320]\n"
	"	ldp q14, q15, [sp, #352]\n"
	"	ldp q16, q17, [sp, #384]\n"
	"	ldp q18, q19, [sp, #416]\n"
	"	ldp q20, q21, [sp, #448]\n"
	"	ldp q22, q23, [sp, #480]\n"
	"	ldp q24, q25, [sp, #512]\n"
	"	ldp q26, q27, [sp, #544]\n"
	"	ldp q28, q29, [sp, #576]\n"
	"	ldp q30, q31, [sp, #608]\n"
	"	add sp, sp, #640\n"
	"	ldp x29, x30, [sp], #16\n"
	"	ret\n");
#else
__asm__(".text\n"
	".globl ___anuvad_tlv_get_addr\n"
	".private_extern ___anuvad_tlv_get_addr\n"
	"___anuvad_tlv_get_addr:\n"
	"	movq 8(%rdi), %rax\n"
	"	movq %gs:(,%rax,8), %rax\n"
	"	testq %rax, %rax\n"
	"	jz 1f\n"
	"	addq 16(%rdi), %rax\n"
	"	ret\n"
	"1:	pushq %rcx\n"
	"	pushq %rdx\n"
	"	pushq %rsi\n"
	"	pushq %r8\n"
	"	pushq %r9\n"
	"	pushq %r10\n"
	"	pushq %r11\n"
	"	subq $256, %rsp\n"
	"	movdqu %xmm0, 0(%rsp)\n"
	"	movdqu %xmm1, 16(%rsp)\n"
	"	movdqu %xmm2, 32(%rsp)\n"
	"	movdqu %xmm3, 48(%rsp)\n"
	"	movdqu %xmm4, 64(%rsp)\n"
	"	movdqu %xmm5, 80(%rsp)\n"
	"	movdqu %xmm6, 96(%rsp)\n"
	"	movdqu %xmm7, 112(%rsp)\n"
	"	movdqu %xmm8, 128(%rsp)\n"
	"	movdqu %xmm9, 144(%rsp)\n"
	"	movdqu %xmm10, 160(%rsp)\n"
	"	movdqu %xmm11, 176(%rsp)\n"
	"	movdqu %xmm12, 192(%rsp)\n"
	"	movdqu %xmm13, 208(%rsp)\n"
	"	movdqu %xmm14, 224(%rsp)\n"
	"	movdqu %xmm15, 240(%rsp)\n"
	"	callq ___anuvad_tlv_slow\n"
	"	movdqu 0(%rsp), %xmm0\n"
	"	movdqu 16(%rsp), %xmm1\n"
	"	movdqu 32(%rsp), %xmm2\n"
	"	movdqu 48(%rsp), %xmm3\n"
	"	movdqu 64(%rsp), %xmm4\n"
	"	movdqu 80(%rsp), %xmm5\n"
	"	movdqu 96(%rsp), %xmm6\n"
	"	movdqu 112(%rsp), %xmm7\n"
	"	movdqu 128(%rsp), %xmm8\n"
	"	movdqu 144(%rsp), %xmm9\n"
	"	movdqu 160(%rsp), %xmm10\n"
	"	movdqu 176(%rsp), %xmm11\n"
	"	movdqu 192(%rsp), %xmm12\n"
	"	movdqu 208(%rsp), %xmm13\n"
	"	movdqu 224(%rsp), %xmm14\n"
	"	movdqu 240(%rsp), %xmm15\n"
	"	addq $256, %rsp\n"
	"	popq %r11\n"
	"	popq %r10\n"
	"	popq %r9\n"
	"	popq %r8\n"
	"	popq %rsi\n"
	"	popq %rdx\n"
	"	popq %rcx\n"
	"	ret\n");
#endif

static NORETURN void die(const char *what)
{
	write(2, what, strlen(what));
	abort();
}

/* The calling thread's first use of an image's variables. */
void *__anuvad_tlv_slow(struct tlv_descriptor *d);
void *__anuvad_tlv_slow(struct tlv_descriptor *d)
{
	struct tlv_image *im = d->key < ANUVAD_TSD_SLOTS ? by_key[d->key] : 0;
	if (!im)
		die("anuvad: a thread-local variable with no image behind it\n");
	void *p;
	if (posix_memalign(&p, im->align, im->size ? im->size : 1))
		die("anuvad: no memory for a thread's thread-local variables\n");
	memcpy(p, im->init, im->init_size);
	memset((char *)p + im->init_size, 0, im->size - im->init_size);
	__anuvad_self()->tsd[d->key] = p;
	return (char *)p + d->offset;
}

/* What the thunks point at until their image is set up; reaching it is a bug. */
API void _tlv_bootstrap(void) { die("anuvad: a thread-local variable was used before its image was set up\n"); }

static void image_added(const void *mh, intptr_t slide)
{
	const struct mach_header_64 *h = mh;
	if (!(h->flags & MH_HAS_TLV_DESCRIPTORS))
		return;
	uint64_t start = UINT64_MAX, end = 0, init_end = 0, align = 16;
	const struct load_command *lc = (const void *)(h + 1);
	for (uint32_t i = 0; i < h->ncmds; i++, lc = (const void *)((const char *)lc + lc->cmdsize)) {
		if (lc->cmd != LC_SEGMENT_64)
			continue;
		const struct segment_command_64 *seg = (const void *)lc;
		const struct section_64 *s = (const void *)(seg + 1);
		for (uint32_t j = 0; j < seg->nsects; j++, s++) {
			uint32_t type = s->flags & SECTION_TYPE;
			if (type != S_THREAD_LOCAL_REGULAR && type != S_THREAD_LOCAL_ZEROFILL)
				continue;
			if (s->addr < start)
				start = s->addr;
			if (s->addr + s->size > end)
				end = s->addr + s->size;
			if (type == S_THREAD_LOCAL_REGULAR && s->addr + s->size > init_end)
				init_end = s->addr + s->size;
			if (s->align < 63 && (1ull << s->align) > align)
				align = 1ull << s->align;
		}
	}
	if (start == UINT64_MAX)
		start = end = init_end = 0;
	if (init_end < start)
		init_end = start;

	pthread_key_t key;
	struct tlv_image *im = malloc(sizeof *im);
	if (!im || pthread_key_create(&key, free))
		die("anuvad: no room for an image's thread-local variables\n");
	im->init = (const char *)(uintptr_t)(start + (uint64_t)slide);
	im->init_size = (size_t)(init_end - start);
	im->size = (size_t)(end - start);
	im->align = (size_t)align;
	by_key[key] = im;

	lc = (const void *)(h + 1);
	for (uint32_t i = 0; i < h->ncmds; i++, lc = (const void *)((const char *)lc + lc->cmdsize)) {
		if (lc->cmd != LC_SEGMENT_64)
			continue;
		const struct segment_command_64 *seg = (const void *)lc;
		const struct section_64 *s = (const void *)(seg + 1);
		for (uint32_t j = 0; j < seg->nsects; j++, s++) {
			if ((s->flags & SECTION_TYPE) != S_THREAD_LOCAL_VARIABLES)
				continue;
			struct tlv_descriptor *d = (void *)(uintptr_t)(s->addr + (uint64_t)slide);
			for (uint64_t n = s->size / sizeof *d; n--; d++) {
				d->thunk = __anuvad_tlv_get_addr;
				d->key = key;
			}
		}
	}
}

void __anuvad_tlv_init(void) { __anuvad->add_image_callback(image_added); }

/* C++ thread_local destructors: run when the thread ends, newest first. */
API void _tlv_atexit(void (*f)(void *), void *obj)
{
	struct anuvad_thread *self = __anuvad_self();
	struct anuvad_tlv_term *t = malloc(sizeof *t);
	if (!t)
		die("anuvad: no memory for a thread_local destructor\n");
	t->f = f;
	t->obj = obj;
	t->next = self->tlv_terms;
	self->tlv_terms = t;
}

void __anuvad_tlv_thread_exit(void)
{
	struct anuvad_thread *self = __anuvad_self();
	struct anuvad_tlv_term *t;
	while ((t = self->tlv_terms)) {
		self->tlv_terms = t->next;
		t->f(t->obj);
		free(t);
	}
}

API void _tlv_exit(void) { __anuvad_tlv_thread_exit(); }
