// Preloaded into a program that renders on one amdgpu card: gives a second, identical card a twin of
// each buffer object at the same virtual address and sends it the same submissions (tic-bec0).
// TWIN_FROM, TWIN_TO: the cards' unique_id. TWIN_RUN: both, from, to, none (a card left out gets empty work).
// TWIN_TURN: while this file exists the cards take the frames in turn: the other card skips what the program
// predicates on the value whose address is in the file TWIN_VALUE (LARP_TURN_FILE, crates/larp-gpu/src/turns.rs).
// TWIN_OWNER: 0 or 1: that card draws every frame, to time what the other does in a frame it skips.
// TWIN_LOG: a file for its lines. An experiment: not for playing.
// gcc -O2 -shared -fPIC -I/usr/include/libdrm linux/twin/twin.c -o target/twin.so -lpthread
// env TWIN_FROM=... TWIN_TO=... LD_PRELOAD=$PWD/target/twin.so ./linux/bench.sh --quick ...
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <linux/fs.h>
#include <linux/kcmp.h>
#include <linux/sync_file.h>
#include <linux/userfaultfd.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/sysmacros.h>
#include <drm.h>
#include <amdgpu_drm.h>
#define MOST (1u << 20)
#define FDS 65536
#define NOP_VA 0x400000000000ull
static int sys(int fd, unsigned long req, void *p) { int r; do r = syscall(SYS_ioctl, fd, req, p); while (r < 0 && (errno == EINTR || errno == EAGAIN)); return r; }
struct file { int fd, fd2, dead; uint32_t *bo, *so, *ctx; // handles of the first card to the second's
  uint32_t *loose, nloose, cap; uint64_t *size; struct slot **slot;
  uint8_t *shared; };  // 1: to be listed in the second card's next submission, 2: was. Listed again it would wait for the first card's work.
  // size: of shared buffers, the lowest bit set for card memory
struct slot;
static struct file *files[64]; static int nfiles; static struct file *of_fd[FDS]; static char seen[FDS]; static int sf[FDS];
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER; static int out = 2; static int run; // 0 both 1 from 2 to
static char node2[64]; static dev_t from; static int ready; static pthread_once_t once = PTHREAD_ONCE_INIT;
static struct { unsigned long cs, cs_bad, priv, shared, va, bad; unsigned long long privb, sharedb; } n;
// Shared buffers alive: in host memory and in the first card's, how many and how much.
static struct { long n; long long b; } alive[2];
#define SAY(...) dprintf(out, "twin: " __VA_ARGS__)
static void start(void) {
  const char *a = getenv("TWIN_FROM"), *b = getenv("TWIN_TO"), *r = getenv("TWIN_RUN"), *o = getenv("TWIN_LOG");
  if (!a || !b) return;
  if (o) { char f[512]; snprintf(f, sizeof f, "%s.%d", o, getpid()); int x = open(f, O_CREAT | O_WRONLY | O_APPEND | O_CLOEXEC, 0644); if (x >= 0) out = x; }
  run = r && !strcmp(r, "from") ? 1 : r && !strcmp(r, "to") ? 2 : r && !strcmp(r, "none") ? 3 : 0; int got = 0;
  for (int m = 128; m < 192; m++) { char p[96], id[64] = {0}; snprintf(p, sizeof p, "/sys/dev/char/226:%d/device/unique_id", m); int f = open(p, O_RDONLY | O_CLOEXEC); if (f < 0) continue;
    ssize_t k = read(f, id, 63); close(f); if (k > 0 && id[k - 1] == '\n') id[k - 1] = 0;
    if (!strcmp(id, a)) from = makedev(226, m), got |= 1; if (!strcmp(id, b)) snprintf(node2, sizeof node2, "/dev/dri/renderD%d", m), got |= 2; }
  ready = got == 3; SAY("ready %d, second card %s\n", ready, node2);
}
static void *big(size_t k) { return mmap(0, k, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE, -1, 0); }
static void fail(struct file *f, const char *what) { n.bad++; if (!f->dead) SAY("stopped at %s: %s\n", what, strerror(errno)); f->dead = 1; }
// Card memory the CPU writes: the program is given ordinary memory for it (a slot of the arena), and
// what it changed there goes to both cards' own buffers ahead of each submission. The kernel keeps
// which pages were written (userfaultfd's asynchronous write protection, PAGEMAP_SCAN).
#define ARENA (64ull << 30)
#define PAGES (ARENA >> 12)
struct slot { uint8_t *bar[2]; uint32_t page, pages; struct slot *next; };
static uint8_t *arena, *sent, *known; static struct slot **slot_at; static uint32_t top; static struct slot *idle[4097]; static int pagemap = -1, shadows = -1;
static __thread struct { struct file *f; uint32_t h; uint64_t at; } asked; // the last buffer whose mapping this thread asked for
static struct { uint64_t flushes, pages, bytes, ns, slots, odd; } up;
static int shadow_start(void) {
  if (shadows >= 0) return shadows;
  shadows = 0; const char *e = getenv("TWIN_SHADOW"); if (e && *e == '0') return 0;
  int u = syscall(SYS_userfaultfd, O_CLOEXEC | UFFD_USER_MODE_ONLY); struct uffdio_api api = {.api = UFFD_API, .features = UFFD_FEATURE_WP_ASYNC};
  if (u < 0 || syscall(SYS_ioctl, u, UFFDIO_API, &api)) { SAY("no write tracking: %s\n", strerror(errno)); return 0; }
  arena = big(ARENA + (2 << 20)); sent = big(ARENA + (2 << 20)); known = big(PAGES); slot_at = big(PAGES * sizeof *slot_at); pagemap = open("/proc/self/pagemap", O_RDONLY | O_CLOEXEC);
  arena = (uint8_t *)(((uintptr_t)arena + 0x1fffff) & ~0x1ffffful); sent = (uint8_t *)(((uintptr_t)sent + 0x1fffff) & ~0x1ffffful); madvise(arena, ARENA, MADV_HUGEPAGE); madvise(sent, ARENA, MADV_HUGEPAGE); // the kernel splits a large page at its first write after a look
  struct uffdio_register g = {.range = {(uintptr_t)arena, ARENA}, .mode = UFFDIO_REGISTER_MODE_WP};
  if (arena == MAP_FAILED || sent == MAP_FAILED || pagemap < 0 || syscall(SYS_ioctl, u, UFFDIO_REGISTER, &g)) { SAY("no write tracking: %s\n", strerror(errno)); return 0; }
  return shadows = 1;
}
static uint8_t *bar_of(int fd, uint32_t h, size_t k) { union drm_amdgpu_gem_mmap m = {.in = {h}}; if (sys(fd, DRM_IOCTL_AMDGPU_GEM_MMAP, &m)) return MAP_FAILED; return (uint8_t *)syscall(SYS_mmap, 0, k, PROT_READ | PROT_WRITE, MAP_SHARED, fd, m.out.addr_ptr); }
static struct slot *slot_new(struct file *f, uint32_t h, uint64_t size) {
  uint32_t k = (size + 4095) >> 12; struct slot *s = k <= 4096 ? idle[k] : 0;
  if (s) idle[k] = s->next; else { if (top + k > PAGES) return 0; s = calloc(1, sizeof *s); s->page = top; s->pages = k; top += k; for (uint32_t i = 0; i < k; i++) slot_at[s->page + i] = s; }
  s->bar[0] = bar_of(f->fd, h, k * 4096ul); s->bar[1] = bar_of(f->fd2, f->bo[h], k * 4096ul);
  if (s->bar[0] == MAP_FAILED || s->bar[1] == MAP_FAILED) { fail(f, "card memory mapping"); return 0; }
  up.slots++; return s;
}
static void slot_end(struct slot *s) {
  size_t k = s->pages * 4096ul; munmap(s->bar[0], k); munmap(s->bar[1], k); s->bar[0] = s->bar[1] = 0;
  madvise(arena + s->page * 4096ul, k, MADV_DONTNEED); madvise(sent + s->page * 4096ul, k, MADV_DONTNEED); memset(known + s->page, 0, s->pages);
  if (s->pages <= 4096) s->next = idle[s->pages], idle[s->pages] = s; up.slots--;
}
// What the program wrote since the last time, to both cards. Under the lock.
static void flush(void) {
  if (shadows != 1 || !top) return;
  struct timespec a, b; clock_gettime(CLOCK_MONOTONIC, &a); static struct page_region v[4096]; uint64_t at = (uintptr_t)arena, end = at + top * 4096ull;
  while (at < end) {
    struct pm_scan_arg q = {.size = sizeof q, .flags = PM_SCAN_WP_MATCHING, .start = at, .end = end, .vec = (uintptr_t)v, .vec_len = 4096, .category_mask = PAGE_IS_WRITTEN, .return_mask = PAGE_IS_WRITTEN};
    long n_ = syscall(SYS_ioctl, pagemap, PAGEMAP_SCAN, &q); if (n_ < 0) { SAY("scan: %s\n", strerror(errno)); return; }
    for (long i = 0; i < n_; i++) for (uint64_t p = v[i].start; p < v[i].end; p += 4096) {
      uint32_t g = (p - (uintptr_t)arena) >> 12; struct slot *s = slot_at[g]; if (!s || !s->bar[0]) continue;
      uint8_t *from = (uint8_t *)p, *was = sent + g * 4096ul; size_t o = (g - s->page) * 4096ul; up.pages++;
      if (!known[g]) { known[g] = 1; memcpy(was, from, 4096); memcpy(s->bar[0] + o, was, 4096); memcpy(s->bar[1] + o, was, 4096); up.bytes += 4096; continue; }
      for (size_t l = 0; l < 4096; l += 64) if (memcmp(was + l, from + l, 64)) { size_t m = l + 64; while (m < 4096 && memcmp(was + m, from + m, 64)) m += 64;
        memcpy(was + l, from + l, m - l); memcpy(s->bar[0] + o + l, was + l, m - l); memcpy(s->bar[1] + o + l, was + l, m - l); up.bytes += m - l; l = m; } }
    if (q.walk_end <= at) break; at = q.walk_end;
  }
  __builtin_ia32_sfence(); clock_gettime(CLOCK_MONOTONIC, &b); up.flushes++; up.ns += (b.tv_sec - a.tv_sec) * 1000000000ll + b.tv_nsec - a.tv_nsec;
}
// Empty work for the card that is left out of a submission.
static uint32_t *values[2];
static int nops(int fd, int second) {
  union drm_amdgpu_gem_create c = {.in = {12288, 4096, AMDGPU_GEM_DOMAIN_GTT, AMDGPU_GEM_CREATE_CPU_ACCESS_REQUIRED | AMDGPU_GEM_CREATE_VM_ALWAYS_VALID}};
  if (sys(fd, DRM_IOCTL_AMDGPU_GEM_CREATE, &c)) return -1; uint32_t h = c.out.handle;
  union drm_amdgpu_gem_mmap m = {.in = {h}}; if (sys(fd, DRM_IOCTL_AMDGPU_GEM_MMAP, &m)) return -1;
  uint32_t *p = mmap(0, 12288, PROT_READ | PROT_WRITE, MAP_SHARED, fd, m.out.addr_ptr); if (p == MAP_FAILED) return -1;
  for (int i = 0; i < 1024; i++) p[i] = 0xffff1000, p[1024 + i] = 0; // PM4's, then the copy engine's
  values[second] = p + 2048;
  struct drm_amdgpu_gem_va v = {.handle = h, .operation = AMDGPU_VA_OP_MAP, .flags = AMDGPU_VM_PAGE_READABLE | AMDGPU_VM_PAGE_EXECUTABLE, .va_address = NOP_VA, .map_size = 12288};
  return sys(fd, DRM_IOCTL_AMDGPU_GEM_VA, &v);
}
static struct file *file_of(int fd) {
  if (fd < 0 || fd >= FDS) return 0;
  pthread_once(&once, start); if (!ready) return 0;
  if (__atomic_load_n(&seen[fd], __ATOMIC_ACQUIRE)) return of_fd[fd];
  pthread_mutex_lock(&lock);
  struct file *f = 0; struct stat s;
  if (!seen[fd]) {
    if (!fstat(fd, &s) && S_ISCHR(s.st_mode) && s.st_rdev == from) {
      for (int i = 0; i < nfiles && !f; i++) if (!syscall(SYS_kcmp, getpid(), getpid(), KCMP_FILE, fd, files[i]->fd)) f = files[i];
      if (!f && nfiles < 64) { f = calloc(1, sizeof *f); f->fd = fcntl(fd, F_DUPFD_CLOEXEC, 1000); f->fd2 = open(node2, O_RDWR | O_CLOEXEC); f->bo = big(MOST * 4); f->so = big(MOST * 4); f->ctx = big(MOST * 4); f->size = big(MOST * 8ul); f->slot = big(MOST * 8ul); f->shared = big(MOST);
        if (f->fd2 < 0) fail(f, "opening the second card"); files[nfiles++] = f; }
    }
    of_fd[fd] = f; __atomic_store_n(&seen[fd], 1, __ATOMIC_RELEASE);
  } else f = of_fd[fd];
  pthread_mutex_unlock(&lock); return f;
}
int close(int fd) { if (fd >= 0 && fd < FDS) { if (seen[fd]) { of_fd[fd] = 0; seen[fd] = 0; } if (sf[fd]) { int t = sf[fd]; sf[fd] = 0; syscall(SYS_close, t); } } return syscall(SYS_close, fd); }
static uint32_t so(struct file *f, uint32_t h) { return h < MOST ? f->so[h] : 0; }
static void twin_bo(struct file *f, uint32_t h, union drm_amdgpu_gem_create *c, int shared) {
  if (shared) {
    struct drm_prime_handle e = {.handle = h, .flags = DRM_CLOEXEC | DRM_RDWR}; if (sys(f->fd, DRM_IOCTL_PRIME_HANDLE_TO_FD, &e)) return fail(f, "export");
    struct drm_prime_handle i = {.fd = e.fd}; int r = sys(f->fd2, DRM_IOCTL_PRIME_FD_TO_HANDLE, &i); syscall(SYS_close, e.fd); if (r) return fail(f, "import");
    f->bo[h] = i.handle; f->shared[h] = 1; n.shared++; n.sharedb += c ? c->in.bo_size : 0;
    if (c) { int v = !!(c->in.domains & AMDGPU_GEM_DOMAIN_VRAM); f->size[h] = (c->in.bo_size & ~3ull) | v; alive[v].n++; alive[v].b += c->in.bo_size; if (v && c->in.bo_size >= 16 << 20) SAY("shared card memory: %llu MB, flags %llx\n", c->in.bo_size >> 20, c->in.domain_flags); }
  } else { union drm_amdgpu_gem_create t = *c; if (sys(f->fd2, DRM_IOCTL_AMDGPU_GEM_CREATE, &t)) return fail(f, "twin buffer"); f->bo[h] = t.out.handle; n.priv++; n.privb += c->in.bo_size; }
}
static void loose(struct file *f, uint32_t h) { if (f->nloose == f->cap) f->loose = realloc(f->loose, 4 * (f->cap = f->cap ? f->cap * 2 : 1024)); f->loose[f->nloose++] = h; }
static void unloose(struct file *f, uint32_t h) { for (uint32_t i = 0; i < f->nloose; i++) if (f->loose[i] == h) { f->loose[i] = f->loose[--f->nloose]; return; } }
static int skip(struct file *f, uint32_t h) { if (f->shared[h] == 2) return 1; if (f->shared[h]) f->shared[h] = 2; return 0; }
// The submission again for one of the cards: its own handles, or nothing to do (empty; 2: and nothing signalled).
static int submit(struct file *f, union drm_amdgpu_cs *cs, int second, int empty) {
  uint32_t k = cs->in.num_chunks, m = 0; uint64_t *ptr = (uint64_t *)cs->in.chunks; struct drm_amdgpu_cs_chunk c[k + 1]; uint64_t at[k + 1];
  void *made[2 * k + 4]; uint32_t nm = 0; uint32_t rings[8], nr = 0;
  union drm_amdgpu_cs o = *cs; int had = 0;
  for (uint32_t i = 0; i < k; i++) { struct drm_amdgpu_cs_chunk s = *(struct drm_amdgpu_cs_chunk *)ptr[i]; size_t b = s.length_dw * 4ul; void *d = (void *)s.chunk_data;
    #define COPY(extra) ({ void *x = malloc(b + (extra)); memcpy(x, d, b); made[nm++] = x; s.chunk_data = (uintptr_t)x; x; })
    if (s.chunk_id == AMDGPU_CHUNK_ID_IB && empty) { struct drm_amdgpu_cs_chunk_ib *x = COPY(0); uint32_t ring = x->ip_type << 8 | x->ring, j = 0; while (j < nr && rings[j] != ring) j++; if (j < nr) continue; if (nr < 8) rings[nr++] = ring;
      x->flags = 0; x->va_start = NOP_VA + (x->ip_type == AMDGPU_HW_IP_DMA ? 4096 : 0); x->ib_bytes = 256; }
    else if (s.chunk_id == AMDGPU_CHUNK_ID_CP_GFX_SHADOW && empty) continue;
    else if ((s.chunk_id == AMDGPU_CHUNK_ID_SYNCOBJ_OUT || s.chunk_id == AMDGPU_CHUNK_ID_SYNCOBJ_TIMELINE_SIGNAL) && empty == 2) continue;
    else if (s.chunk_id == AMDGPU_CHUNK_ID_FENCE && second) continue;
    else if ((s.chunk_id == AMDGPU_CHUNK_ID_DEPENDENCIES || s.chunk_id == AMDGPU_CHUNK_ID_SCHEDULED_DEPENDENCIES) && second) { struct drm_amdgpu_cs_chunk_dep *x = COPY(0); for (size_t j = 0; j < b / sizeof *x; j++) x[j].ctx_id = f->ctx[x[j].ctx_id]; }
    else if ((s.chunk_id == AMDGPU_CHUNK_ID_SYNCOBJ_IN || s.chunk_id == AMDGPU_CHUNK_ID_SYNCOBJ_OUT) && second) { struct drm_amdgpu_cs_chunk_sem *x = COPY(0); for (size_t j = 0; j < b / sizeof *x; j++) x[j].handle = so(f, x[j].handle); }
    else if ((s.chunk_id == AMDGPU_CHUNK_ID_SYNCOBJ_TIMELINE_WAIT || s.chunk_id == AMDGPU_CHUNK_ID_SYNCOBJ_TIMELINE_SIGNAL) && second) { struct drm_amdgpu_cs_chunk_syncobj *x = COPY(0); for (size_t j = 0; j < b / sizeof *x; j++) x[j].handle = so(f, x[j].handle); }
    else if (s.chunk_id == AMDGPU_CHUNK_ID_BO_HANDLES) { had = 1; struct drm_amdgpu_bo_list_in *x = COPY(0); struct drm_amdgpu_bo_list_entry *l = malloc((x->bo_number + f->nloose + 1) * sizeof *l); made[nm++] = l; uint32_t z = 0;
      for (uint32_t j = 0; j < x->bo_number; j++) { struct drm_amdgpu_bo_list_entry e = *(struct drm_amdgpu_bo_list_entry *)(x->bo_info_ptr + (size_t)j * x->bo_info_size); if (second) { if (skip(f, e.bo_handle)) continue; e.bo_handle = f->bo[e.bo_handle]; } if (e.bo_handle) l[z++] = e; }
      for (uint32_t j = 0; j < f->nloose; j++) if (!second || !skip(f, f->loose[j])) l[z++] = (struct drm_amdgpu_bo_list_entry){second ? f->bo[f->loose[j]] : f->loose[j], 0};
      x->bo_number = z; x->bo_info_size = sizeof *l; x->bo_info_ptr = (uintptr_t)l; }
    c[m] = s; at[m] = (uintptr_t)&c[m]; m++; }
  if (!had) { struct drm_amdgpu_bo_list_in *x = calloc(1, sizeof *x); struct drm_amdgpu_bo_list_entry *l = malloc((f->nloose + 1) * sizeof *l); uint32_t z = 0; for (uint32_t j = 0; j < f->nloose; j++) if (!second || !skip(f, f->loose[j])) l[z++] = (struct drm_amdgpu_bo_list_entry){second ? f->bo[f->loose[j]] : f->loose[j], 0};
    *x = (struct drm_amdgpu_bo_list_in){~0u, ~0u, z, sizeof *l, (uintptr_t)l}; c[m] = (struct drm_amdgpu_cs_chunk){AMDGPU_CHUNK_ID_BO_HANDLES, sizeof *x / 4, (uintptr_t)x}; at[m] = (uintptr_t)&c[m]; m++;
    o.in.num_chunks = m; o.in.chunks = (uintptr_t)at; if (second) o.in.ctx_id = f->ctx[cs->in.ctx_id]; int r = sys(second ? f->fd2 : f->fd, DRM_IOCTL_AMDGPU_CS, &o); int e = errno; free(x); free(l); while (nm) free(made[--nm]); if (!r && !second) cs->out = o.out; errno = e; return r; }
  o.in.num_chunks = m; o.in.chunks = (uintptr_t)at; if (second) o.in.ctx_id = f->ctx[cs->in.ctx_id];
  int r = sys(second ? f->fd2 : f->fd, DRM_IOCTL_AMDGPU_CS, &o), e = errno; while (nm) free(made[--nm]); if (!r && !second) cs->out = o.out; errno = e; return r;
}
// Frames in turn. A frame's graphics submissions end with one of the copy engine by the same thread: the picture on its way out.
static struct { int on, tid, whose; uint32_t ctx; uint64_t at; unsigned long frames[2]; } turn;
#define VALUE_VA (NOP_VA + 8192) // two submissions' commands: write 0 (draw), write 1 (skip)
// The first card's signals of submission cs are the second card's work done.
static void signal_by_second(struct file *f, union drm_amdgpu_cs *cs) {
  uint64_t *q = (uint64_t *)cs->in.chunks;
  for (uint32_t i = 0; i < cs->in.num_chunks; i++) { struct drm_amdgpu_cs_chunk *s = (void *)q[i]; int line = s->chunk_id == AMDGPU_CHUNK_ID_SYNCOBJ_TIMELINE_SIGNAL; if (!line && s->chunk_id != AMDGPU_CHUNK_ID_SYNCOBJ_OUT) continue;
    uint32_t k = s->length_dw * 4 / (line ? sizeof(struct drm_amdgpu_cs_chunk_syncobj) : sizeof(struct drm_amdgpu_cs_chunk_sem));
    for (uint32_t j = 0; j < k; j++) { uint32_t h = line ? ((struct drm_amdgpu_cs_chunk_syncobj *)s->chunk_data)[j].handle : ((struct drm_amdgpu_cs_chunk_sem *)s->chunk_data)[j].handle; uint64_t at = line ? ((struct drm_amdgpu_cs_chunk_syncobj *)s->chunk_data)[j].point : 0;
      struct drm_syncobj_create a = {0}, b = {0}; sys(f->fd2, DRM_IOCTL_SYNCOBJ_CREATE, &a); sys(f->fd, DRM_IOCTL_SYNCOBJ_CREATE, &b);
      struct drm_syncobj_transfer t = {.src_handle = so(f, h), .dst_handle = a.handle, .src_point = at}, u = {.src_handle = b.handle, .dst_handle = h, .dst_point = at};
      struct drm_syncobj_handle e = {.handle = a.handle, .flags = DRM_SYNCOBJ_HANDLE_TO_FD_FLAGS_EXPORT_SYNC_FILE, .fd = -1};
      if (sys(f->fd2, DRM_IOCTL_SYNCOBJ_TRANSFER, &t) || sys(f->fd2, DRM_IOCTL_SYNCOBJ_HANDLE_TO_FD, &e)) fail(f, "the second card's signal");
      else { struct drm_syncobj_handle g = {.handle = b.handle, .flags = DRM_SYNCOBJ_FD_TO_HANDLE_FLAGS_IMPORT_SYNC_FILE, .fd = e.fd}; if (sys(f->fd, DRM_IOCTL_SYNCOBJ_FD_TO_HANDLE, &g) || sys(f->fd, DRM_IOCTL_SYNCOBJ_TRANSFER, &u)) fail(f, "the first card's signal"); syscall(SYS_close, e.fd); }
      struct drm_syncobj_destroy x = {.handle = a.handle}, y = {.handle = b.handle}; sys(f->fd2, DRM_IOCTL_SYNCOBJ_DESTROY, &x); sys(f->fd, DRM_IOCTL_SYNCOBJ_DESTROY, &y); } }
}
static void value(struct file *f, int second, int skip_) {
  struct drm_amdgpu_cs_chunk_ib ib = {.va_start = VALUE_VA + 1024 * skip_, .ib_bytes = 1024, .ip_type = AMDGPU_HW_IP_GFX}; struct drm_amdgpu_cs_chunk c = {AMDGPU_CHUNK_ID_IB, sizeof ib / 4, (uintptr_t)&ib}; uint64_t at = (uintptr_t)&c;
  union drm_amdgpu_cs cs = {.in = {.ctx_id = second ? f->ctx[turn.ctx] : turn.ctx, .num_chunks = 1, .chunks = (uintptr_t)&at}}; if (sys(second ? f->fd2 : f->fd, DRM_IOCTL_AMDGPU_CS, &cs)) fail(f, "the turn's value"); }
static int value_ready(void) {
  const char *v = getenv("TWIN_VALUE"); if (!v || !values[0] || !values[1]) return 0; if (turn.at) return 1; FILE *x = fopen(v, "r"); unsigned long long at = 0; if (!x) return 0; if (fscanf(x, "%llx", &at) != 1) at = 0; fclose(x); if (!at) return 0; turn.at = at;
  for (int i = 0; i < 2; i++) for (int s = 0; s < 2; s++) { uint32_t *p = values[i] + 256 * s, k = 0; for (int j = 0; j < 256; j++) p[j] = 0xffff1000;
    #define P(x) p[k++] = x
    P(0xc0043700); P(5 << 8 | 1 << 20); P(at); P(at >> 32); P(s); P(0); // WRITE_DATA, to memory, confirmed
    P(0xc0065800); P(0); P(~0u); P(0xffffff); P(0); P(0); P(10); P(0xc3b1); } // ACQUIRE_MEM: every cache
  __builtin_ia32_sfence(); SAY("the turn's value at %llx\n", at); return 1; }
static int send_both(struct file *f, union drm_amdgpu_cs *cs) {
  static const char *file; static int asked_; if (!asked_) asked_ = 1, file = getenv("TWIN_TURN");
  int no[2] = {run >= 2, run & 1}, last = 0; union drm_amdgpu_cs w = *cs;
  if (file) { int ip = -1, me = syscall(SYS_gettid); for (uint32_t i = 0; i < cs->in.num_chunks; i++) { struct drm_amdgpu_cs_chunk *s = (void *)((uint64_t *)cs->in.chunks)[i]; if (s->chunk_id == AMDGPU_CHUNK_ID_IB) ip = ((struct drm_amdgpu_cs_chunk_ib *)s->chunk_data)->ip_type; }
    if (ip == AMDGPU_HW_IP_GFX) turn.tid = me, turn.ctx = cs->in.ctx_id; last = ip == AMDGPU_HW_IP_DMA && me == turn.tid;
    if (turn.on && last) no[!turn.whose] = last && turn.whose ? 2 : 1; }
  int r = submit(f, cs, 0, no[0]); if (r) return r; n.cs++;
  if (submit(f, &w, 1, no[1])) { n.cs_bad++; fail(f, "submission"); } else if (no[0] == 2) signal_by_second(f, &w);
  if (last) { if (turn.on) turn.frames[turn.whose]++; turn.whose = getenv("TWIN_OWNER") ? atoi(getenv("TWIN_OWNER")) : !turn.whose; int on = !access(file, F_OK) && value_ready(); if (on || turn.on) for (int i = 0; i < 2; i++) value(f, i, on && i != turn.whose); if (on != turn.on) { turn.on = on; SAY("in turn: %d, frames of each so far %lu %lu\n", on, turn.frames[0], turn.frames[1]); } }
  return 0;
}
static void tell(void) { static time_t last; time_t t = time(0); if (t == last) return; last = t;
  SAY("%ld submissions %lu (second card refused %lu), buffers own %lu (%llu MB) shared %lu (%llu MB), mappings %lu, trouble %lu; shared now: host memory %ld (%lld MB), card memory %ld (%lld MB)\n", (long)t, n.cs, n.cs_bad, n.priv, n.privb >> 20, n.shared, n.sharedb >> 20, n.va, n.bad, alive[0].n, alive[0].b >> 20, alive[1].n, alive[1].b >> 20);
  if (up.flushes) SAY("written by the CPU: %lu buffers, arena %u MB, %lu times looked, %.1f us each, %lu pages %.1f MB since the last line, odd mappings %lu\n", up.slots, top >> 8, up.flushes, up.ns / 1e3 / up.flushes, up.pages, up.bytes / 1e6, up.odd); up.flushes = up.ns = up.pages = up.bytes = 0; }
#define LOCK pthread_mutex_lock(&lock)
#define UNLOCK ({ int e_ = errno; pthread_mutex_unlock(&lock); errno = e_; })
static uint32_t *twins(struct file *f, uint64_t p, uint32_t k, uint32_t *o) { for (uint32_t i = 0; i < k; i++) o[i] = so(f, ((uint32_t *)p)[i]); return o; }
int ioctl(int fd, unsigned long req, ...) {
  va_list a; va_start(a, req); void *p = va_arg(a, void *); va_end(a); unsigned type = req >> 8 & 0xff, nr = req & 0xff; int r;
  if (type == '>' && nr == 3) { // sync files merged
    struct sync_merge_data *m = p, t = *m; int fd2 = m->fd2; r = sys(fd, req, p);
    if (!r && fd < FDS && fd2 < FDS && m->fence < FDS && (sf[fd] || sf[fd2])) { t.fd2 = sf[fd2] ? sf[fd2] : fd2; if (!sys(sf[fd] ? sf[fd] : fd, req, &t)) sf[m->fence] = t.fence; } return r; }
  struct file *f = type == 'd' ? file_of(fd) : 0;
  if (!f || f->dead) return syscall(SYS_ioctl, fd, req, p);
  switch (nr) {
  case 0x40: { union drm_amdgpu_gem_create *c = p, w = *c; int shared = !(w.in.domains & ~(AMDGPU_GEM_DOMAIN_GTT | AMDGPU_GEM_DOMAIN_VRAM)) && !((w.in.domains & AMDGPU_GEM_DOMAIN_VRAM) && (w.in.domain_flags & AMDGPU_GEM_CREATE_NO_CPU_ACCESS)); int was = !!(w.in.domain_flags & AMDGPU_GEM_CREATE_VM_ALWAYS_VALID);
    LOCK; int mine = shared && (w.in.domains & AMDGPU_GEM_DOMAIN_VRAM) && shadow_start(); UNLOCK; if (mine) shared = 0;
    if (shared) c->in.domain_flags &= ~(uint64_t)AMDGPU_GEM_CREATE_VM_ALWAYS_VALID; LOCK; r = sys(fd, req, p); if (!r) { twin_bo(f, c->out.handle, &w, shared); if (shared && was) loose(f, c->out.handle); if (mine) f->size[c->out.handle] = w.in.bo_size | 2; } UNLOCK; return r; }
  case 0x41: { union drm_amdgpu_gem_mmap *m = p; uint32_t h = m->in.handle; r = sys(fd, req, p); if (!r && (f->size[h] & 2)) asked.f = f, asked.h = h, asked.at = m->out.addr_ptr; return r; }
  case 0x51: { struct drm_amdgpu_gem_userptr *u = p, t = *u; LOCK; r = sys(fd, req, p); if (!r) { if (sys(f->fd2, req, &t)) fail(f, "user memory"); else f->bo[u->handle] = t.handle; } UNLOCK; return r; }
  case 0x2e: { struct drm_prime_handle *h = p; LOCK; r = sys(fd, req, p); if (!r && !f->bo[h->handle]) { struct drm_prime_handle i = {.fd = h->fd}; if (sys(f->fd2, req, &i)) fail(f, "foreign buffer"); else f->bo[h->handle] = i.handle, f->shared[h->handle] = 1; } UNLOCK; return r; }
  case 0x09: { struct drm_gem_close *h = p; LOCK; uint32_t t = f->bo[h->handle]; if (t) { struct drm_gem_close c = {.handle = t}; sys(f->fd2, req, &c); f->bo[h->handle] = 0; f->shared[h->handle] = 0; unloose(f, h->handle); uint64_t z = f->size[h->handle]; if (f->slot[h->handle]) { slot_end(f->slot[h->handle]); f->slot[h->handle] = 0; } if (z & 2) f->size[h->handle] = 0; else if (z) { alive[z & 1].n--; alive[z & 1].b -= z & ~3ull; f->size[h->handle] = 0; } } r = sys(fd, req, p); UNLOCK; return r; }
  case 0x48: { struct drm_amdgpu_gem_va *v = p, t = *v; LOCK; r = sys(fd, req, p); if (!r) { uint32_t in[v->num_syncobj_handles + 1]; t.handle = v->handle ? f->bo[v->handle] : 0; t.vm_timeline_syncobj_out = so(f, v->vm_timeline_syncobj_out); t.input_fence_syncobj_handles = (uintptr_t)twins(f, v->input_fence_syncobj_handles, v->num_syncobj_handles, in);
      if (sys(f->fd2, req, &t)) { SAY("mapping op %u flags %x at %llx size %llx\n", v->operation, v->flags, (long long)v->va_address, (long long)v->map_size); fail(f, "mapping"); } if (v->handle && f->shared[v->handle]) f->shared[v->handle] = 1; n.va++; } UNLOCK; return r; }
  case 0x42: { union drm_amdgpu_ctx *c = p, t = *c; LOCK; uint32_t op = t.in.op, id = t.in.ctx_id; r = sys(fd, req, p);
      if (!r && op == AMDGPU_CTX_OP_ALLOC_CTX) { if (sys(f->fd2, req, &t)) fail(f, "context"); else f->ctx[c->out.alloc.ctx_id] = t.out.alloc.ctx_id; if (!f->loose) { if (nops(f->fd, 0) || nops(f->fd2, 1)) fail(f, "empty work"); loose(f, 0); f->nloose = 0; } }
      else if (!r && op == AMDGPU_CTX_OP_FREE_CTX) { t.in.ctx_id = f->ctx[id]; sys(f->fd2, req, &t); f->ctx[id] = 0; } UNLOCK; return r; }
  case 0x54: { union drm_amdgpu_vm t = *(union drm_amdgpu_vm *)p; r = sys(fd, req, p); if (!r) sys(f->fd2, req, &t); return r; }
  case 0x44: { LOCK; flush(); r = send_both(f, p); tell(); UNLOCK; return r; }
  case 0xbf: { struct drm_syncobj_create *c = p, t = *c; LOCK; r = sys(fd, req, p); if (!r) { if (sys(f->fd2, req, &t)) fail(f, "sync object"); else f->so[c->handle] = t.handle; } UNLOCK; return r; }
  case 0xc0: { struct drm_syncobj_destroy *c = p, t = *c; LOCK; t.handle = so(f, c->handle); f->so[c->handle] = 0; r = sys(fd, req, p); if (t.handle) sys(f->fd2, req, &t); UNLOCK; return r; }
  case 0xc1: { struct drm_syncobj_handle *c = p, t = *c; LOCK; r = sys(fd, req, p); if (!r && (c->flags & DRM_SYNCOBJ_HANDLE_TO_FD_FLAGS_EXPORT_SYNC_FILE)) { t.handle = so(f, c->handle); if (!sys(f->fd2, req, &t) && c->fd < FDS) sf[c->fd] = t.fd; } UNLOCK; return r; }
  case 0xc2: { struct drm_syncobj_handle *c = p, t = *c; LOCK; r = sys(fd, req, p); if (!r) { if (c->flags & DRM_SYNCOBJ_FD_TO_HANDLE_FLAGS_IMPORT_SYNC_FILE) { t.handle = so(f, c->handle); if (t.fd >= 0 && t.fd < FDS && sf[t.fd]) t.fd = sf[t.fd]; if (sys(f->fd2, req, &t)) fail(f, "sync file"); } else if (sys(f->fd2, req, &t)) fail(f, "foreign sync object"); else f->so[c->handle] = t.handle; } UNLOCK; return r; }
  case 0xc3: { struct drm_syncobj_wait *w = p, t = *w; uint32_t h[w->count_handles + 1]; twins(f, w->handles, w->count_handles, h); r = sys(fd, req, p); if (r) return r; t.handles = (uintptr_t)h; if (!(w->flags & DRM_SYNCOBJ_WAIT_FLAGS_WAIT_ALL)) h[0] = h[w->first_signaled], t.count_handles = 1; return sys(f->fd2, req, &t); }
  case 0xca: { struct drm_syncobj_timeline_wait *w = p, t = *w; uint32_t h[w->count_handles + 1]; uint64_t q[w->count_handles + 1]; twins(f, w->handles, w->count_handles, h); memcpy(q, (void *)w->points, 8ul * w->count_handles); r = sys(fd, req, p); if (r) return r; t.handles = (uintptr_t)h; t.points = (uintptr_t)q; if (!(w->flags & DRM_SYNCOBJ_WAIT_FLAGS_WAIT_ALL)) h[0] = h[w->first_signaled], q[0] = q[w->first_signaled], t.count_handles = 1; return sys(f->fd2, req, &t); }
  case 0xc4: case 0xc5: { struct drm_syncobj_array *w = p, t = *w; uint32_t h[w->count_handles + 1]; LOCK; if (nr == 0xc5) flush(); t.handles = (uintptr_t)twins(f, w->handles, w->count_handles, h); r = sys(fd, req, p); if (!r && sys(f->fd2, req, &t)) fail(f, "signal"); UNLOCK; return r; }
  case 0xcd: { struct drm_syncobj_timeline_array *w = p, t = *w; uint32_t h[w->count_handles + 1]; LOCK; flush(); t.handles = (uintptr_t)twins(f, w->handles, w->count_handles, h); r = sys(fd, req, p); if (!r && sys(f->fd2, req, &t)) fail(f, "timeline signal"); UNLOCK; return r; }
  case 0xcb: { struct drm_syncobj_timeline_array *w = p, t = *w; uint32_t h[w->count_handles + 1]; uint64_t q[w->count_handles + 1]; t.handles = (uintptr_t)twins(f, w->handles, w->count_handles, h); t.points = (uintptr_t)q; r = sys(fd, req, p); if (!r && !sys(f->fd2, req, &t)) for (uint32_t i = 0; i < w->count_handles; i++) if (q[i] < ((uint64_t *)w->points)[i]) ((uint64_t *)w->points)[i] = q[i]; return r; }
  case 0xcc: { struct drm_syncobj_transfer *c = p, t = *c; LOCK; t.src_handle = so(f, c->src_handle); t.dst_handle = so(f, c->dst_handle); r = sys(fd, req, p); if (!r && sys(f->fd2, req, &t)) fail(f, "sync transfer"); UNLOCK; return r; }
  case 0x47: { union drm_amdgpu_gem_wait_idle *w = p, t = *w; t.in.handle = f->bo[w->in.handle]; r = sys(fd, req, p); if (!r && t.in.handle) sys(f->fd2, req, &t); return r; }
  case 0x49: { union drm_amdgpu_wait_cs *w = p, t = *w; t.in.ctx_id = f->ctx[w->in.ctx_id]; r = sys(fd, req, p); if (!r) sys(f->fd2, req, &t); return r; }
  }
  return syscall(SYS_ioctl, fd, req, p);
}

void *mmap64(void *at, size_t k, int prot, int flags, int fd, off_t off) {
  if (fd >= 0 && asked.f && asked.at == (uint64_t)off && file_of(fd) == asked.f) {
    struct file *f = asked.f; uint32_t h = asked.h; asked.f = 0; pthread_mutex_lock(&lock); struct slot *s = f->slot[h];
    if (flags & MAP_FIXED) { up.odd++; SAY("a mapping at a fixed place\n"); s = 0; } else if (!s && !f->dead) s = f->slot[h] = slot_new(f, h, f->size[h] & ~3ull);
    pthread_mutex_unlock(&lock); if (s) return arena + s->page * 4096ul; }
  return (void *)syscall(SYS_mmap, at, k, prot, flags, fd, off);
}
void *mmap(void *at, size_t k, int prot, int flags, int fd, off_t off) { return mmap64(at, k, prot, flags, fd, off); }
int munmap(void *at, size_t k) { if (arena && (uint8_t *)at >= arena && (uint8_t *)at < arena + ARENA) return 0; return syscall(SYS_munmap, at, k); } // a slot lasts as long as its buffer
