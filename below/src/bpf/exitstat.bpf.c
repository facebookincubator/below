// Copyright (c) Facebook, Inc. and its affiliates.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

#ifdef FBCODE_BUILD
#include <bpf/vmlinux/vmlinux.h>
#else
// Shared vendored BTF from the below-vmlinux crate; found on the include path
// via DEP_BELOW_VMLINUX_INCLUDE in build.rs (cargo/open-source build only --
// the buck build takes the FBCODE_BUILD branch above).
#include <vmlinux.h>
#endif // FBCODE_BUILD

#include <bpf/bpf_core_read.h>
#include <bpf/bpf_helpers.h>
#include <bpf/bpf_tracing.h>

#define TASK_COMM_LEN 16
#define AUDIT_SID_UNSET ((unsigned int)-1)

struct {
  __uint(type, BPF_MAP_TYPE_RINGBUF);
  __uint(max_entries, 2 * 1024 * 1024);
} events SEC(".maps");

struct {
  __uint(type, BPF_MAP_TYPE_PERCPU_ARRAY);
  __uint(max_entries, 1);
  __type(key, u32);
  __type(value, u64);
} lost_events SEC(".maps");

struct metadata {
  pid_t tid; // thread (task) ID
  pid_t ppid; // parent process ID
  pid_t pgrp; // process group ID
  uint32_t sid; // session ID
  uint32_t cpu; // CPU task is running on
  char comm[TASK_COMM_LEN]; // process name
};

struct exitstats {
  uint64_t min_flt; /* Minor Page Fault Count - copy on write */
  uint64_t maj_flt; /* Major Page Fault Count - virtual memory */
  uint64_t utime_us; /* user cpu time in us */
  uint64_t stime_us; /* system cpu time in us */
  uint64_t etime_us; /* elapsed time in us */
  uint64_t nr_threads; /* Number of threads */
  uint64_t io_read_bytes; /* bytes of read i/o */
  uint64_t io_write_bytes; /* bytes of write i/o */
  uint64_t active_rss_pages; /* Active RSS usage, pages */
};

struct event {
  struct metadata meta;
  struct exitstats stats;
};

struct task_struct___pre516 {
  unsigned int cpu;
} __attribute__((preserve_access_index));

struct thread_info___post516 {
  u32 cpu;
} __attribute__((preserve_access_index));;

struct task_struct___post516 {
  struct thread_info___post516 thread_info;
} __attribute__((preserve_access_index));

struct mm_rss_stat___pre62 {
	atomic_long_t count[4];
} __attribute__((preserve_access_index));

struct mm_struct___pre62 {
	struct mm_rss_stat___pre62 rss_stat;
} __attribute__((preserve_access_index));

struct mm_struct___post62 {
  struct percpu_counter rss_stat[NR_MM_COUNTERS];
} __attribute__((preserve_access_index));

// Same as __percpu_counter_read_positive in kernel
s64 percpu_counter_read_positive(struct percpu_counter *fbc) {
  s64 ret;
  ret = fbc->count;
  if (ret >= 0)
    return ret;
  return 0;
}

u32 task_cpu(void *arg) {
  if (bpf_core_field_exists(struct task_struct___pre516, cpu)) {
    struct task_struct___pre516 *task = arg;
    return BPF_CORE_READ(task, cpu);
  } else {
    struct task_struct___post516 *task = arg;
    return BPF_CORE_READ(task, thread_info.cpu);
  }
}

// sched:sched_process_exit is triggered right before process/thread exits. At
// this point we capture last taskstats to account resource usage of short-lived
// processes. We also check tas->signal.live counter to determine if this thread
// is the last thread in a process and thus is also a process exit.
SEC("tracepoint/sched/sched_process_exit")
int tracepoint__sched__sched_process_exit(
    struct trace_event_raw_sched_process_template* args
) {
  struct event* data = bpf_ringbuf_reserve(&events, sizeof(struct event), 0);
  if (!data) {
    u32 key = 0;
    u64* lost = bpf_map_lookup_elem(&lost_events, &key);
    if (lost)
      __sync_fetch_and_add(lost, 1);
    return 1;
  }
  __builtin_memset(data, 0, sizeof(*data));

  struct task_struct* task = bpf_get_current_task_btf();
  u64 pid_tgid = bpf_get_current_pid_tgid();
  u64 now = bpf_ktime_get_ns();

  data->meta.tid = pid_tgid & 0xFFFFFFFF;
  data->meta.ppid = task->real_parent->tgid;
  data->meta.pgrp = task->group_leader->tgid;
  if (bpf_core_field_exists(task->sessionid))
    data->meta.sid = task->sessionid;
  else
    data->meta.sid = AUDIT_SID_UNSET;
  data->meta.cpu = task_cpu(task);
  bpf_get_current_comm(&data->meta.comm, sizeof(data->meta.comm));

  /* read/calculate exitstats */
  data->stats.min_flt = task->min_flt;
  data->stats.maj_flt = task->maj_flt;
  data->stats.utime_us = task->utime / 1000;
  data->stats.stime_us = task->stime / 1000;
  data->stats.nr_threads = task->signal->nr_threads;

  /* CONFIG_TASK_IO_ACCOUNTING is always enabled in fbk kernels */
  data->stats.io_read_bytes = task->ioac.read_bytes;
  data->stats.io_write_bytes = task->ioac.write_bytes;

  data->stats.etime_us = (now - task->start_time) / 1000;
  const struct mm_struct* mm = task->mm;
  if (mm) {
    u64 file_pages = 0;
    u64 anon_pages = 0;
    u64 shmem_pages = 0;
    if (bpf_core_type_matches(struct mm_struct___pre62)) {
      const struct mm_struct___pre62 *mms = (const struct mm_struct___pre62 *)mm;
      file_pages = BPF_CORE_READ(mms, rss_stat.count[MM_FILEPAGES].counter);
      anon_pages = BPF_CORE_READ(mms, rss_stat.count[MM_ANONPAGES].counter);
      shmem_pages = BPF_CORE_READ(mms, rss_stat.count[MM_SHMEMPAGES].counter);
    } else if (bpf_core_type_matches(struct mm_struct___post62)) {
      const struct mm_struct___post62 *mms = (const struct mm_struct___post62 *)mm;
      struct percpu_counter file_fbc = BPF_CORE_READ(mms, rss_stat[MM_FILEPAGES]);
      struct percpu_counter anon_fbc = BPF_CORE_READ(mms, rss_stat[MM_ANONPAGES]);
      struct percpu_counter shmem_fbc = BPF_CORE_READ(mms, rss_stat[MM_SHMEMPAGES]);
      file_pages = percpu_counter_read_positive(&file_fbc);
      anon_pages = percpu_counter_read_positive(&anon_fbc);
      shmem_pages = percpu_counter_read_positive(&shmem_fbc);
    }
    data->stats.active_rss_pages = file_pages + anon_pages + shmem_pages;
  } else {
    data->stats.active_rss_pages = 0;
  }

  bpf_ringbuf_submit(data, 0);
  return 1;
}

char _license[] SEC("license") = "GPL";
