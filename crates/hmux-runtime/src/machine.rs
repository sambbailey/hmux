//! How busy this machine is, for the title bar: CPU, memory and which tab
//! uses them. Nothing runs in the background: a reading is taken when the UI
//! asks, and CPU is the difference to the reading before it.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::app_state::{lock, AppState};

/// Two windows asking at once share a reading: over a shorter time the
/// CPU difference is noise.
const MIN_GAP: Duration = Duration::from_millis(900);

/// What macOS says about memory. High use alone is normal on a Mac.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Pressure {
    Normal,
    Warn,
    Critical,
}

/// One line of the card. `cpu_pct` is the share of the whole machine, so the
/// lines add up to its total; `None` until there are two readings.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Load {
    pub cpu_pct: Option<f64>,
    pub mem_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TabLoad {
    pub agent_id: String,
    pub name: String,
    #[serde(flatten)]
    pub load: Load,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MachineStatsDto {
    pub cpu_pct: Option<f64>,
    pub cores: u32,
    pub mem_used_bytes: u64,
    pub mem_total_bytes: u64,
    pub pressure: Pressure,
    /// Tabs with a running process, most memory first.
    pub tabs: Vec<TabLoad>,
    /// The app and its server.
    pub hmux: Load,
    /// What is left of the totals.
    pub other: Load,
}

/// One process of a reading.
#[derive(Debug, Clone, PartialEq)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    /// CPU time used since it started.
    pub cpu_ns: u64,
    pub mem_bytes: u64,
    /// It is part of hmux itself.
    pub hmux: bool,
}

/// The whole machine at one moment.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    /// CPU ticks since boot: busy, and busy + idle.
    pub busy_ticks: u64,
    pub all_ticks: u64,
    pub cores: u32,
    pub mem_used: u64,
    pub mem_total: u64,
    pub pressure: Pressure,
    pub procs: Vec<Proc>,
}

struct Last {
    at: Instant,
    reading: Reading,
    stats: MachineStatsDto,
}

#[derive(Default)]
pub struct Sampler(Mutex<Option<Last>>);

/// A tab and the processes it was started as.
#[derive(Debug, Clone, PartialEq)]
pub struct TabRoot {
    pub agent_id: String,
    pub name: String,
    pub pids: Vec<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Owner {
    Tab(usize),
    Hmux,
}

/// Whose each process is: the nearest ancestor (or itself) that is a tab's
/// own process or part of hmux. A process that left its parent is nobody's.
fn owners(procs: &[Proc], tabs: &[TabRoot]) -> HashMap<u32, Owner> {
    let parent: HashMap<u32, u32> = procs.iter().map(|p| (p.pid, p.ppid)).collect();
    let mut roots: HashMap<u32, Owner> = procs
        .iter()
        .filter(|p| p.hmux)
        .map(|p| (p.pid, Owner::Hmux))
        .collect();
    for (i, t) in tabs.iter().enumerate() {
        for pid in &t.pids {
            roots.insert(*pid, Owner::Tab(i));
        }
    }
    let mut out = HashMap::new();
    for p in procs {
        let (mut at, mut seen) = (p.pid, HashSet::new());
        // `seen`: pids are reused, so a torn listing could hold a loop.
        while at > 1 && seen.insert(at) {
            if let Some(o) = roots.get(&at) {
                out.insert(p.pid, *o);
                break;
            }
            let Some(up) = parent.get(&at) else { break };
            at = *up;
        }
    }
    out
}

fn share(part: f64, whole: f64) -> f64 {
    if whole > 0.0 {
        (part / whole * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    }
}

/// The card's numbers from a reading and the one `gap` before it.
fn stats(now: &Reading, before: Option<(&Reading, Duration)>, tabs: &[TabRoot]) -> MachineStatsDto {
    let owner = owners(&now.procs, tabs);
    let old: HashMap<u32, u64> = before
        .map(|(r, _)| r.procs.iter().map(|p| (p.pid, p.cpu_ns)).collect())
        .unwrap_or_default();
    let mut sums: HashMap<Owner, (u64, u64)> = HashMap::new();
    for p in &now.procs {
        let Some(o) = owner.get(&p.pid) else { continue };
        let s = sums.entry(*o).or_default();
        // A process new since the last reading used all its time in between.
        s.0 += p
            .cpu_ns
            .saturating_sub(old.get(&p.pid).copied().unwrap_or(0));
        s.1 += p.mem_bytes;
    }
    let load = |o: Owner| {
        let (cpu, mem) = sums.get(&o).copied().unwrap_or_default();
        Load {
            cpu_pct: before
                .map(|(_, gap)| share(cpu as f64, gap.as_nanos() as f64 * f64::from(now.cores))),
            mem_bytes: mem,
        }
    };
    let cpu_pct = before.map(|(r, _)| {
        share(
            now.busy_ticks.saturating_sub(r.busy_ticks) as f64,
            now.all_ticks.saturating_sub(r.all_ticks) as f64,
        )
    });
    let hmux = load(Owner::Hmux);
    let mut rows: Vec<TabLoad> = tabs
        .iter()
        .enumerate()
        .filter(|(i, _)| sums.contains_key(&Owner::Tab(*i)))
        .map(|(i, t)| TabLoad {
            agent_id: t.agent_id.clone(),
            name: t.name.clone(),
            load: load(Owner::Tab(i)),
        })
        .collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.load.mem_bytes));
    let named = |f: fn(&Load) -> f64| f(&hmux) + rows.iter().map(|r| f(&r.load)).sum::<f64>();
    let other = Load {
        cpu_pct: cpu_pct.map(|c| (c - named(|l| l.cpu_pct.unwrap_or(0.0))).max(0.0)),
        mem_bytes: now
            .mem_used
            .saturating_sub(named(|l| l.mem_bytes as f64) as u64),
    };
    MachineStatsDto {
        cpu_pct,
        cores: now.cores,
        mem_used_bytes: now.mem_used,
        mem_total_bytes: now.mem_total,
        pressure: now.pressure,
        tabs: rows,
        hmux,
        other,
    }
}

impl Sampler {
    /// `read` takes a reading; `tabs` is asked only when one is taken.
    fn sample(
        &self,
        read: impl FnOnce() -> Option<Reading>,
        tabs: impl FnOnce() -> Vec<TabRoot>,
    ) -> Option<MachineStatsDto> {
        let mut last = lock(&self.0);
        if let Some(l) = last.as_ref().filter(|l| l.at.elapsed() < MIN_GAP) {
            return Some(l.stats.clone());
        }
        let tabs = tabs();
        let reading = read()?;
        let at = Instant::now();
        let before = last.as_ref().map(|l| (&l.reading, at - l.at));
        let stats = stats(&reading, before, &tabs);
        *last = Some(Last {
            at,
            reading,
            stats: stats.clone(),
        });
        Some(stats)
    }
}

/// Every tab with its own processes: a terminal's panes, a chat's adapter.
fn tab_roots(state: &AppState) -> Vec<TabRoot> {
    let agents: Vec<(String, String, Option<String>)> = lock(&state.store)
        .workspaces
        .iter()
        .flat_map(|w| &w.agents)
        .map(|a| {
            let session = a.has_tmux().then(|| a.session.clone());
            (a.id.0.clone(), a.name.clone(), session)
        })
        .collect();
    let panes = state.tmux.pane_pids();
    agents
        .into_iter()
        .map(|(agent_id, name, session)| {
            let pids = match session {
                Some(s) => panes
                    .iter()
                    .filter(|(of, _)| *of == s)
                    .map(|(_, pid)| *pid)
                    .collect(),
                None => state
                    .acp
                    .get()
                    .and_then(|rt| rt.host_pid(&agent_id))
                    .into_iter()
                    .collect(),
            };
            TabRoot {
                agent_id,
                name,
                pids,
            }
        })
        .collect()
}

/// The machine now; `None` where it cannot be read (only macOS can).
pub fn machine_stats(state: &AppState) -> Option<MachineStatsDto> {
    state.machine.sample(sys::read, || tab_roots(state))
}

#[cfg(target_os = "macos")]
mod sys {
    use std::ffi::{c_int, c_void, CStr};
    use std::mem::{size_of, zeroed};
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::sync::OnceLock;

    use super::{Pressure, Proc, Reading};

    /// The host port, asked for once: every ask takes a reference to it.
    #[allow(deprecated)] // libc points to the mach2 crate; one call does not need it
    fn host_port() -> libc::mach_port_t {
        static PORT: OnceLock<libc::mach_port_t> = OnceLock::new();
        // SAFETY: takes no arguments and cannot fail.
        *PORT.get_or_init(|| unsafe { libc::mach_host_self() })
    }

    fn sysctl<T: Copy>(name: &CStr) -> Option<T> {
        // SAFETY: T is a plain integer for every caller, so zeroes are a value.
        let mut out: T = unsafe { zeroed() };
        let mut len = size_of::<T>();
        // SAFETY: `out` is writable for `len` bytes and `name` ends in NUL.
        let rc = unsafe {
            libc::sysctlbyname(
                name.as_ptr(),
                (&mut out as *mut T).cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        (rc == 0 && len == size_of::<T>()).then_some(out)
    }

    fn ticks() -> Option<(u64, u64)> {
        // SAFETY: a struct of integers.
        let mut info: libc::host_cpu_load_info = unsafe { zeroed() };
        let mut count = libc::HOST_CPU_LOAD_INFO_COUNT;
        // SAFETY: `info` holds `count` integers.
        let rc = unsafe {
            libc::host_statistics(
                host_port(),
                libc::HOST_CPU_LOAD_INFO,
                (&mut info as *mut libc::host_cpu_load_info).cast(),
                &mut count,
            )
        };
        if rc != libc::KERN_SUCCESS {
            return None;
        }
        let all: u64 = info.cpu_ticks.iter().map(|t| u64::from(*t)).sum();
        let idle = u64::from(info.cpu_ticks[libc::CPU_STATE_IDLE as usize]);
        Some((all - idle, all))
    }

    /// Memory used as Activity Monitor counts it: apps + wired + compressed.
    fn mem_used() -> Option<u64> {
        // SAFETY: a struct of integers.
        let mut info: libc::vm_statistics64 = unsafe { zeroed() };
        let mut count = libc::HOST_VM_INFO64_COUNT;
        // SAFETY: `info` holds `count` integers.
        let rc = unsafe {
            libc::host_statistics64(
                host_port(),
                libc::HOST_VM_INFO64,
                (&mut info as *mut libc::vm_statistics64).cast(),
                &mut count,
            )
        };
        if rc != libc::KERN_SUCCESS {
            return None;
        }
        // SAFETY: no preconditions.
        let page = u64::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).ok()?;
        let apps =
            u64::from(info.internal_page_count).saturating_sub(u64::from(info.purgeable_count));
        let pages = apps + u64::from(info.wire_count) + u64::from(info.compressor_page_count);
        Some(pages * page)
    }

    fn pids() -> Vec<u32> {
        let mut buf = vec![0 as c_int; 8192];
        loop {
            let bytes = (buf.len() * size_of::<c_int>()) as c_int;
            // SAFETY: `buf` is writable for `bytes` bytes.
            let n = unsafe { libc::proc_listallpids(buf.as_mut_ptr().cast(), bytes) };
            let n = usize::try_from(n).unwrap_or(0);
            // A full buffer may have cut some off.
            if n < buf.len() {
                buf.truncate(n);
                return buf
                    .into_iter()
                    .filter_map(|p| u32::try_from(p).ok())
                    .collect();
            }
            buf = vec![0; buf.len() * 2];
        }
    }

    fn ppid(pid: u32) -> Option<u32> {
        // SAFETY: a struct of integers.
        let mut info: libc::proc_bsdinfo = unsafe { zeroed() };
        let size = size_of::<libc::proc_bsdinfo>() as c_int;
        // SAFETY: `info` is writable for `size` bytes.
        let n = unsafe {
            libc::proc_pidinfo(
                pid as c_int,
                libc::PROC_PIDTBSDINFO,
                0,
                (&mut info as *mut libc::proc_bsdinfo).cast(),
                size,
            )
        };
        (n == size).then_some(info.pbi_ppid)
    }

    /// CPU time in ns and memory; `None` for another user's process.
    fn usage(pid: u32) -> Option<(u64, u64)> {
        // SAFETY: a struct of integers.
        let mut info: libc::rusage_info_v2 = unsafe { zeroed() };
        // SAFETY: the flavor names the struct `info` is.
        let rc = unsafe {
            libc::proc_pid_rusage(
                pid as c_int,
                libc::RUSAGE_INFO_V2,
                (&mut info as *mut libc::rusage_info_v2).cast(),
            )
        };
        let (num, den) = timebase();
        // The times are in mach ticks, not ns (they differ on Apple silicon).
        let t = u128::from(info.ri_user_time) + u128::from(info.ri_system_time);
        (rc == 0).then(|| ((t * num / den) as u64, info.ri_phys_footprint))
    }

    #[allow(deprecated)] // as for `host_port`
    fn timebase() -> (u128, u128) {
        static BASE: OnceLock<(u128, u128)> = OnceLock::new();
        *BASE.get_or_init(|| {
            let mut t = libc::mach_timebase_info { numer: 0, denom: 0 };
            // SAFETY: `t` is writable.
            unsafe { libc::mach_timebase_info(&mut t) };
            (u128::from(t.numer.max(1)), u128::from(t.denom.max(1)))
        })
    }

    fn exe(pid: u32) -> Option<PathBuf> {
        let mut buf = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: `buf` is writable for its length.
        let n =
            unsafe { libc::proc_pidpath(pid as c_int, buf.as_mut_ptr().cast(), buf.len() as u32) };
        let n = usize::try_from(n).ok().filter(|n| *n > 0)?;
        Some(PathBuf::from(std::ffi::OsStr::from_bytes(&buf[..n])))
    }

    /// The app a helper works for. The window's page runs in WebKit processes
    /// that launchd starts, so their parent does not say. Not a documented
    /// call: looked up by name, and without it those count as "everything else".
    fn responsible(pid: u32) -> Option<u32> {
        type F = unsafe extern "C" fn(libc::pid_t) -> libc::pid_t;
        static FUNC: OnceLock<Option<F>> = OnceLock::new();
        let f = (*FUNC.get_or_init(|| {
            let name = c"responsibility_get_pid_responsible_for_pid";
            // SAFETY: `name` ends in NUL.
            let p = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
            // SAFETY: the symbol, when there, has this signature.
            (!p.is_null()).then(|| unsafe { std::mem::transmute::<*mut c_void, F>(p) })
        }))?;
        // SAFETY: takes any pid.
        u32::try_from(unsafe { f(pid as libc::pid_t) }).ok()
    }

    pub fn read() -> Option<Reading> {
        let (busy_ticks, all_ticks) = ticks()?;
        let home = std::env::current_exe().ok();
        // The app, its server and helpers sit in one folder (each flavour has its own).
        let home = home.as_deref().and_then(Path::parent);
        let ours = |p: &Path| home.is_some_and(|h| p.starts_with(h));
        let procs = pids()
            .into_iter()
            .filter_map(|pid| {
                let (cpu_ns, mem_bytes) = usage(pid)?;
                let path = exe(pid);
                let webkit = path
                    .as_deref()
                    .is_some_and(|p| p.to_string_lossy().contains("com.apple.WebKit."));
                let hmux = path.as_deref().is_some_and(ours)
                    || (webkit && responsible(pid).and_then(exe).is_some_and(|p| ours(&p)));
                Some(Proc {
                    pid,
                    ppid: ppid(pid)?,
                    cpu_ns,
                    mem_bytes,
                    hmux,
                })
            })
            .collect();
        Some(Reading {
            busy_ticks,
            all_ticks,
            cores: u32::try_from(sysctl::<c_int>(c"hw.logicalcpu")?).ok()?,
            mem_used: mem_used()?,
            mem_total: sysctl::<u64>(c"hw.memsize")?,
            pressure: match sysctl::<c_int>(c"kern.memorystatus_vm_pressure_level") {
                Some(4) => Pressure::Critical,
                Some(2) => Pressure::Warn,
                _ => Pressure::Normal,
            },
            procs,
        })
    }
}

#[cfg(not(target_os = "macos"))]
mod sys {
    pub fn read() -> Option<super::Reading> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;

    fn p(pid: u32, ppid: u32, cpu_ms: u64, mem_bytes: u64) -> Proc {
        Proc {
            pid,
            ppid,
            cpu_ns: cpu_ms * 1_000_000,
            mem_bytes,
            hmux: false,
        }
    }

    fn reading(busy: u64, all: u64, procs: Vec<Proc>) -> Reading {
        Reading {
            busy_ticks: busy,
            all_ticks: all,
            cores: 10,
            mem_used: 20 * GB,
            mem_total: 32 * GB,
            pressure: Pressure::Normal,
            procs,
        }
    }

    fn tab(id: &str, pids: &[u32]) -> TabRoot {
        TabRoot {
            agent_id: id.into(),
            name: format!("tab {id}"),
            pids: pids.to_vec(),
        }
    }

    #[test]
    fn a_process_counts_for_the_nearest_tab_above_it() {
        // hmux 5 → pane 10 → npm 11 → node 12; pane 20 was started inside node 12.
        let mut server = p(5, 1, 0, GB);
        server.hmux = true;
        let procs = vec![
            server,
            p(10, 5, 0, GB),
            p(11, 10, 0, GB),
            p(12, 11, 0, GB),
            p(20, 12, 0, 2 * GB),
            p(99, 1, 0, 3 * GB),
        ];
        let s = stats(
            &reading(0, 1, procs),
            None,
            &[tab("a", &[10]), tab("b", &[20]), tab("stopped", &[])],
        );
        let mem: Vec<_> = s
            .tabs
            .iter()
            .map(|t| (t.agent_id.as_str(), t.load.mem_bytes / GB))
            .collect();
        assert_eq!(mem, vec![("a", 3), ("b", 2)]);
        assert_eq!(s.hmux.mem_bytes, GB);
        assert_eq!(s.other.mem_bytes, 14 * GB);
    }

    #[test]
    fn cpu_is_the_share_of_the_whole_machine_since_the_last_reading() {
        let before = reading(100, 1000, vec![p(10, 1, 5_000, GB)]);
        // 1 s on 10 cores: 1 s of CPU time is 10% of the machine.
        let now = reading(400, 2000, vec![p(10, 1, 6_000, GB), p(11, 10, 500, GB)]);
        let tabs = [tab("a", &[10])];
        let s = stats(&now, Some((&before, Duration::from_secs(1))), &tabs);
        assert_eq!(s.cpu_pct, Some(30.0));
        assert_eq!(s.tabs[0].load.cpu_pct, Some(15.0));
        assert_eq!(s.other.cpu_pct, Some(15.0));
        // The first reading has nothing to compare with.
        let first = stats(&now, None, &tabs);
        assert_eq!((first.cpu_pct, first.tabs[0].load.cpu_pct), (None, None));
    }

    #[test]
    fn a_loop_in_a_torn_listing_ends() {
        let procs = vec![p(10, 11, 0, GB), p(11, 10, 0, GB)];
        assert!(stats(&reading(0, 1, procs), None, &[]).tabs.is_empty());
    }

    #[test]
    fn asking_again_at_once_shares_the_reading() {
        let s = Sampler::default();
        let one = s.sample(|| Some(reading(1, 2, vec![])), Vec::new);
        let two = s.sample(|| panic!("read again"), || panic!("asked for tabs again"));
        assert!(one.is_some());
        assert_eq!(one, two);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn this_mac_can_be_read() {
        let r = sys::read().unwrap();
        assert!(r.cores > 0 && r.busy_ticks > 0 && r.all_ticks > r.busy_ticks);
        assert!(r.mem_used > 0 && r.mem_used < r.mem_total);
        let me = r
            .procs
            .iter()
            .find(|p| p.pid == std::process::id())
            .unwrap();
        assert!(me.hmux && me.mem_bytes > 0 && me.ppid > 0);
    }
}
