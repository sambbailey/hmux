//! How busy this machine is, for the title bar: CPU, memory and which tab
//! uses them. Nothing runs in the background: a reading is taken when the UI
//! asks, and CPU is the difference to the reading before it.
//!
//! macOS starts simulators itself, so their processes are not below the agent
//! that runs them. Every tab therefore has `SIMCTL_CHILD_HMUX_TAB` in its
//! environment: `simctl` hands that on, as `HMUX_TAB`, to the simulator it
//! boots and the app it launches.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::app_state::{lock, AppState};

/// Two windows asking at once share a reading: over a shorter time the
/// CPU difference is noise.
const MIN_GAP: Duration = Duration::from_millis(900);
/// From this CPU use on, the card is about CPU: it lists the busiest first.
const BUSY_PCT: f64 = 80.0;
/// Other processes named in the card.
const TOP: usize = 3;
/// A simulator is asked for before it runs; the first boot can take minutes.
const BOOT_MS: u64 = 180_000;

/// Set in every tab, see the module's notes.
pub const SIM_ENV: &str = "SIMCTL_CHILD_HMUX_TAB";
/// What it is called inside the simulator.
#[cfg(target_os = "macos")]
const SIM_MARK: &str = "HMUX_TAB";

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
    /// With its simulators.
    #[serde(flatten)]
    pub load: Load,
    pub sims: Vec<SimLoad>,
}

/// A running simulator with all that runs in it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SimLoad {
    pub udid: String,
    pub name: String,
    #[serde(flatten)]
    pub load: Load,
}

/// All processes of one app or program.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NamedLoad {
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
    /// Every list below is by CPU, busiest first, instead of by memory.
    pub by_cpu: bool,
    /// Tabs with a running process or simulator.
    pub tabs: Vec<TabLoad>,
    /// Simulators no tab is known to run.
    pub sims: Vec<SimLoad>,
    /// What draws the simulators' screens, for all of them together.
    pub sim_rendering: Option<Load>,
    /// The app and its server.
    pub hmux: Load,
    /// What is left of the totals.
    pub other: Load,
    /// The biggest in `other`. Other users' processes (macOS's own) cannot be
    /// read, so they are never here.
    pub top: Vec<NamedLoad>,
}

/// What a process has to do with simulators.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum SimPart {
    #[default]
    None,
    /// The simulator's first process: all others in it are below.
    Device {
        udid: String,
        name: String,
    },
    Rendering,
    /// `simctl` or `xcodebuild`, with its arguments.
    Command(Vec<String>),
}

/// One process of a reading.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    /// CPU time used since it started.
    pub cpu_ns: u64,
    pub mem_bytes: u64,
    /// It is part of hmux itself.
    pub hmux: bool,
    /// Its app's or its own name.
    pub name: String,
    /// Unix time.
    pub started_ms: u64,
    pub sim: SimPart,
    /// The tab whose `simctl` started it in a simulator.
    pub sim_tab: Option<String>,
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

/// Who used each simulator last: when, and the tab's id.
type SimUsers = HashMap<String, (u64, String)>;

#[derive(Default)]
pub struct Sampler {
    last: Mutex<Option<Last>>,
    sim_users: Mutex<SimUsers>,
}

fn now_ms() -> u64 {
    let t = SystemTime::now().duration_since(UNIX_EPOCH);
    t.map_or(0, |d| d.as_millis() as u64)
}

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
    /// By the pid of its first process.
    Sim(u32),
    Rendering,
    Hmux,
}

/// Whose each process is: the nearest ancestor (or itself) that is a tab's
/// own process, a simulator or part of hmux. A process that left its parent
/// is nobody's.
fn owners(procs: &[Proc], tabs: &[TabRoot]) -> HashMap<u32, Owner> {
    let parent: HashMap<u32, u32> = procs.iter().map(|p| (p.pid, p.ppid)).collect();
    let mut roots: HashMap<u32, Owner> = procs
        .iter()
        .filter_map(|p| match p.sim {
            _ if p.hmux => Some((p.pid, Owner::Hmux)),
            SimPart::Device { .. } => Some((p.pid, Owner::Sim(p.pid))),
            SimPart::Rendering => Some((p.pid, Owner::Rendering)),
            _ => None,
        })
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

/// Does this `simctl` or `xcodebuild` command name the simulator?
fn names_sim(args: &[String], udid: &str, name: &str) -> bool {
    // Parallel tests run in "Clone 1 of iPhone 17".
    let name = match name
        .strip_prefix("Clone ")
        .and_then(|n| n.split_once(" of "))
    {
        Some((_, of)) => of,
        None => name,
    };
    args.iter().any(|a| {
        a == name
            || a.split(',').any(|part| {
                let value = part.rsplit('=').next().unwrap_or(part);
                value.eq_ignore_ascii_case(udid) || part.strip_prefix("name=") == Some(name)
            })
    })
}

/// Bring `users` up to date with a reading: the latest sign of use counts.
fn note_sim_users(
    users: &mut SimUsers,
    procs: &[Proc],
    owner: &HashMap<u32, Owner>,
    tabs: &[TabRoot],
) {
    let sims: HashMap<u32, (&str, &str)> = procs
        .iter()
        .filter_map(|p| match &p.sim {
            SimPart::Device { udid, name } => Some((p.pid, (udid.as_str(), name.as_str()))),
            _ => None,
        })
        .collect();
    let mut note = |udid: &str, at: u64, tab: &str| {
        if users.get(udid).is_none_or(|(t, _)| *t <= at) {
            users.insert(udid.into(), (at, tab.into()));
        }
    };
    for p in procs {
        match (owner.get(&p.pid), &p.sim_tab, &p.sim) {
            (Some(Owner::Sim(of)), Some(tab), _) => {
                if let Some((udid, _)) = sims.get(of) {
                    note(udid, p.started_ms, tab);
                }
            }
            (Some(Owner::Tab(i)), _, SimPart::Command(args)) => {
                for (udid, name) in sims.values() {
                    if names_sim(args, udid, name) {
                        note(udid, p.started_ms, &tabs[*i].agent_id);
                    }
                }
            }
            _ => {}
        }
    }
}

fn share(part: f64, whole: f64) -> f64 {
    if whole > 0.0 {
        (part / whole * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    }
}

/// The card's numbers from a reading and the one `gap` before it.
fn stats(
    now: &Reading,
    before: Option<(&Reading, Duration)>,
    tabs: &[TabRoot],
    users: &mut SimUsers,
) -> MachineStatsDto {
    let owner = owners(&now.procs, tabs);
    note_sim_users(users, &now.procs, &owner, tabs);
    let old: HashMap<u32, u64> = before
        .map(|(r, _)| r.procs.iter().map(|p| (p.pid, p.cpu_ns)).collect())
        .unwrap_or_default();
    let mut sums: HashMap<Owner, (u64, u64)> = HashMap::new();
    let mut others: HashMap<&str, (u64, u64)> = HashMap::new();
    for p in &now.procs {
        let s = match owner.get(&p.pid) {
            Some(o) => sums.entry(*o).or_default(),
            None => others.entry(&p.name).or_default(),
        };
        // A process new since the last reading used all its time in between.
        s.0 += p
            .cpu_ns
            .saturating_sub(old.get(&p.pid).copied().unwrap_or(0));
        s.1 += p.mem_bytes;
    }
    let to_load = |(cpu, mem): (u64, u64)| Load {
        cpu_pct: before
            .map(|(_, gap)| share(cpu as f64, gap.as_nanos() as f64 * f64::from(now.cores))),
        mem_bytes: mem,
    };
    let load = |o: Owner| to_load(sums.get(&o).copied().unwrap_or_default());
    let cpu_pct = before.map(|(r, _)| {
        share(
            now.busy_ticks.saturating_sub(r.busy_ticks) as f64,
            now.all_ticks.saturating_sub(r.all_ticks) as f64,
        )
    });
    let by_cpu = cpu_pct.is_some_and(|c| c >= BUSY_PCT);
    let biggest_first = |a: &Load, b: &Load| {
        let mem = b.mem_bytes.cmp(&a.mem_bytes);
        let cpu = |l: &Load| l.cpu_pct.unwrap_or(0.0);
        if by_cpu {
            cpu(b).total_cmp(&cpu(a)).then(mem)
        } else {
            mem
        }
    };
    let hmux = load(Owner::Hmux);
    let sim_rendering = sums
        .contains_key(&Owner::Rendering)
        .then(|| load(Owner::Rendering));
    let mut tab_sims: HashMap<&str, Vec<SimLoad>> = HashMap::new();
    let mut sims = vec![];
    for p in &now.procs {
        let SimPart::Device { udid, name } = &p.sim else {
            continue;
        };
        let sim = SimLoad {
            udid: udid.clone(),
            name: name.clone(),
            load: load(Owner::Sim(p.pid)),
        };
        // An older sign is from before it was last shut down.
        let user = users
            .get(udid)
            .filter(|(at, _)| at + BOOT_MS >= p.started_ms)
            .and_then(|(_, tab)| tabs.iter().find(|t| t.agent_id == *tab));
        match user {
            Some(t) => tab_sims.entry(&t.agent_id).or_default().push(sim),
            None => sims.push(sim),
        }
    }
    sims.sort_by(|a, b| biggest_first(&a.load, &b.load));
    let mut rows: Vec<TabLoad> = tabs
        .iter()
        .enumerate()
        .filter_map(|(i, t)| {
            let mut sims = tab_sims.remove(t.agent_id.as_str()).unwrap_or_default();
            if sims.is_empty() && !sums.contains_key(&Owner::Tab(i)) {
                return None;
            }
            sims.sort_by(|a, b| biggest_first(&a.load, &b.load));
            let mut load = load(Owner::Tab(i));
            for s in &sims {
                load.mem_bytes += s.load.mem_bytes;
                load.cpu_pct = load.cpu_pct.zip(s.load.cpu_pct).map(|(a, b)| a + b);
            }
            Some(TabLoad {
                agent_id: t.agent_id.clone(),
                name: t.name.clone(),
                load,
                sims,
            })
        })
        .collect();
    rows.sort_by(|a, b| biggest_first(&a.load, &b.load));
    let mut top: Vec<NamedLoad> = others
        .into_iter()
        .filter(|(name, _)| !name.is_empty())
        .map(|(name, sum)| NamedLoad {
            name: name.into(),
            load: to_load(sum),
        })
        .collect();
    top.sort_by(|a, b| biggest_first(&a.load, &b.load).then_with(|| a.name.cmp(&b.name)));
    top.truncate(TOP);
    let named = |f: fn(&Load) -> f64| {
        f(&hmux)
            + sim_rendering.as_ref().map_or(0.0, f)
            + sims.iter().map(|s| f(&s.load)).sum::<f64>()
            + rows.iter().map(|r| f(&r.load)).sum::<f64>()
    };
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
        by_cpu,
        tabs: rows,
        sims,
        sim_rendering,
        hmux,
        other,
        top,
    }
}

impl Sampler {
    /// This tab asked hmux for the simulator just now.
    pub fn note_sim_user(&self, udid: &str, agent_id: &str) {
        lock(&self.sim_users).insert(udid.into(), (now_ms(), agent_id.into()));
    }

    /// `read` takes a reading; `tabs` is asked only when one is taken.
    fn sample(
        &self,
        read: impl FnOnce() -> Option<Reading>,
        tabs: impl FnOnce() -> Vec<TabRoot>,
    ) -> Option<MachineStatsDto> {
        let mut last = lock(&self.last);
        if let Some(l) = last.as_ref().filter(|l| l.at.elapsed() < MIN_GAP) {
            return Some(l.stats.clone());
        }
        let tabs = tabs();
        let reading = read()?;
        let at = Instant::now();
        let before = last.as_ref().map(|l| (&l.reading, at - l.at));
        let stats = stats(&reading, before, &tabs, &mut lock(&self.sim_users));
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

/// What a program is called in the card: its app, with all its helpers, or
/// its own file name.
#[cfg(any(target_os = "macos", test))]
fn proc_name(path: &std::path::Path) -> String {
    let file = path.file_name().unwrap_or_default().to_string_lossy();
    if file.starts_with("com.apple.Virtualization.") {
        return "Virtual machine".into();
    }
    if file.starts_with("com.apple.WebKit.") {
        return "Web pages (WebKit)".into();
    }
    path.iter()
        .find_map(|part| part.to_str()?.strip_suffix(".app"))
        .map_or_else(|| file.to_string(), str::to_string)
}

/// `KERN_PROCARGS2`: the argument count, the program's path, NULs, then the
/// arguments and the environment, each ending in NUL.
#[cfg(any(target_os = "macos", test))]
fn parse_args_env(buf: &[u8]) -> Option<(Vec<String>, Vec<String>)> {
    let (argc, rest) = buf.split_first_chunk::<4>()?;
    let argc = usize::try_from(i32::from_ne_bytes(*argc)).ok()?;
    let path_end = rest.iter().position(|b| *b == 0)?;
    let rest = &rest[path_end..];
    let start = rest.iter().position(|b| *b != 0)?;
    let mut words = rest[start..]
        .split(|b| *b == 0)
        .map(|w| String::from_utf8_lossy(w).into_owned());
    let args = words.by_ref().take(argc).collect();
    Some((args, words.take_while(|w| !w.is_empty()).collect()))
}

#[cfg(target_os = "macos")]
mod sys {
    use std::ffi::{c_int, c_void, CStr};
    use std::mem::{size_of, zeroed};
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::sync::OnceLock;

    use super::{Pressure, Proc, Reading, SimPart, SIM_MARK};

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

    /// Its parent, and when it started (Unix ms).
    fn ppid(pid: u32) -> Option<(u32, u64)> {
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
        let started = info.pbi_start_tvsec * 1000 + info.pbi_start_tvusec / 1000;
        (n == size).then_some((info.pbi_ppid, started))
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

    /// Arguments and environment of one of the user's own processes.
    fn args_env(pid: u32) -> Option<(Vec<String>, Vec<String>)> {
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as c_int];
        let mut buf = vec![0u8; usize::try_from(sysctl::<c_int>(c"kern.argmax")?).ok()?];
        let mut len = buf.len();
        // SAFETY: `buf` is writable for `len` bytes, `mib` has 3 entries.
        let rc = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                3,
                buf.as_mut_ptr().cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        (rc == 0).then(|| super::parse_args_env(buf.get(..len)?))?
    }

    fn sim_part(pid: u32, path: &Path) -> (SimPart, Option<String>) {
        let file = path.file_name().unwrap_or_default().to_string_lossy();
        let whole = path.to_string_lossy();
        let device = file == "launchd_sim";
        let command = file == "simctl" || file == "xcodebuild";
        if whole.contains("/CoreSimulator.framework/") && !command {
            return (SimPart::Rendering, None);
        }
        // Only an app that was installed is launched by a tab.
        if !device && !command && !whole.contains("/data/Containers/Bundle/Application/") {
            return (SimPart::None, None);
        }
        let Some((args, env)) = args_env(pid) else {
            return (SimPart::None, None);
        };
        if command {
            return (SimPart::Command(args), None);
        }
        let var = |key: &str| {
            env.iter()
                .find_map(|e| e.strip_prefix(key)?.strip_prefix('='))
                .map(str::to_string)
        };
        let part = match var("SIMULATOR_UDID") {
            Some(udid) if device => SimPart::Device {
                udid,
                name: var("SIMULATOR_DEVICE_NAME").unwrap_or_else(|| "Simulator".into()),
            },
            _ => SimPart::None,
        };
        (part, var(SIM_MARK))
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
                let (ppid, started_ms) = ppid(pid)?;
                let (sim, sim_tab) = path
                    .as_deref()
                    .map(|p| sim_part(pid, p))
                    .unwrap_or_default();
                Some(Proc {
                    pid,
                    ppid,
                    cpu_ns,
                    mem_bytes,
                    hmux,
                    name: path.as_deref().map(super::proc_name).unwrap_or_default(),
                    started_ms,
                    sim,
                    sim_tab,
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
            ..Proc::default()
        }
    }

    fn sim(pid: u32, udid: &str, name: &str, started_ms: u64) -> Proc {
        Proc {
            started_ms,
            sim: SimPart::Device {
                udid: udid.into(),
                name: name.into(),
            },
            ..p(pid, 1, 0, GB)
        }
    }

    /// Of each tab: its id, memory in GB and its simulators.
    fn by_tab(s: &MachineStatsDto) -> Vec<(&str, u64, Vec<&str>)> {
        s.tabs
            .iter()
            .map(|t| {
                let sims = t.sims.iter().map(|x| x.udid.as_str()).collect();
                (t.agent_id.as_str(), t.load.mem_bytes / GB, sims)
            })
            .collect()
    }

    fn words(s: &str) -> Vec<String> {
        s.split('|').map(str::to_string).collect()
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
            &mut SimUsers::new(),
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
        let s = stats(
            &now,
            Some((&before, Duration::from_secs(1))),
            &tabs,
            &mut SimUsers::new(),
        );
        assert_eq!(s.cpu_pct, Some(30.0));
        assert_eq!(s.tabs[0].load.cpu_pct, Some(15.0));
        assert_eq!(s.other.cpu_pct, Some(15.0));
        // The first reading has nothing to compare with.
        let first = stats(&now, None, &tabs, &mut SimUsers::new());
        assert_eq!((first.cpu_pct, first.tabs[0].load.cpu_pct), (None, None));
    }

    #[test]
    fn a_loop_in_a_torn_listing_ends() {
        let procs = vec![p(10, 11, 0, GB), p(11, 10, 0, GB)];
        let s = stats(&reading(0, 1, procs), None, &[], &mut SimUsers::new());
        assert!(s.tabs.is_empty());
    }

    #[test]
    fn a_simulator_counts_for_the_tab_whose_simctl_booted_it() {
        let mut booted = sim(50, "U1", "iPhone 17", 1_000);
        booted.sim_tab = Some("a".into());
        let mut drawing = p(70, 1, 0, GB);
        drawing.sim = SimPart::Rendering;
        let procs = vec![
            p(10, 1, 0, GB),
            booted,
            p(51, 50, 0, 2 * GB),
            sim(60, "U2", "iPad Air", 1_000),
            drawing,
        ];
        let tabs = [tab("a", &[10]), tab("b", &[])];
        let s = stats(&reading(0, 1, procs), None, &tabs, &mut SimUsers::new());
        assert_eq!(by_tab(&s), vec![("a", 4, vec!["U1"])]);
        assert_eq!(s.tabs[0].sims[0].load.mem_bytes, 3 * GB);
        assert_eq!(s.sims.len(), 1);
        assert_eq!(
            (s.sims[0].name.as_str(), s.sims[0].load.mem_bytes),
            ("iPad Air", GB)
        );
        assert_eq!(s.sim_rendering.unwrap().mem_bytes, GB);
        assert_eq!(s.other.mem_bytes, 14 * GB);
    }

    #[test]
    fn the_tab_that_used_a_simulator_last_has_it() {
        let mut booted = sim(50, "U1", "iPhone 17", 1_000);
        booted.sim_tab = Some("a".into());
        let mut app = p(51, 50, 0, GB);
        (app.started_ms, app.sim_tab) = (2_000, Some("b".into()));
        let tabs = [tab("a", &[10]), tab("b", &[20])];
        let mut users = SimUsers::new();
        let mut see = |procs: Vec<Proc>| {
            let s = stats(&reading(0, 1, procs), None, &tabs, &mut users);
            by_tab(&s)
                .iter()
                .find(|t| !t.2.is_empty())
                .map(|t| t.0.to_string())
        };
        assert_eq!(see(vec![booted.clone()]).as_deref(), Some("a"));
        assert_eq!(see(vec![booted.clone(), app]).as_deref(), Some("b"));
        // The app has ended; who used it last has not changed.
        assert_eq!(see(vec![booted.clone()]).as_deref(), Some("b"));
        let mut test = p(11, 10, 0, GB);
        test.started_ms = 3_000;
        test.sim = SimPart::Command(words(
            "xcodebuild|test|-destination|platform=iOS Simulator,id=u1",
        ));
        assert_eq!(
            see(vec![p(10, 1, 0, GB), booted, test]).as_deref(),
            Some("a")
        );
        // Shut down, and started again by hand much later.
        let again = sim(90, "U1", "iPhone 17", 3_000 + BOOT_MS + 1);
        assert_eq!(see(vec![again]), None);
    }

    #[test]
    fn a_simulator_asked_for_through_hmux_counts_for_that_tab() {
        let s = Sampler::default();
        s.note_sim_user("U1", "a");
        let procs = vec![sim(50, "U1", "iPhone 17", now_ms() + 20_000)];
        let got = s.sample(|| Some(reading(1, 2, procs)), || vec![tab("a", &[])]);
        assert_eq!(by_tab(&got.unwrap()), vec![("a", 1, vec!["U1"])]);
    }

    #[test]
    fn commands_name_a_simulator_by_id_or_name() {
        let names = |args: &str, name: &str| names_sim(&words(args), "AB-1", name);
        assert!(names("simctl|launch|--console|ab-1|com.x", "iPhone 17"));
        assert!(names("simctl|boot|iPhone 17", "iPhone 17"));
        let test = "xcodebuild|-destination|platform=iOS Simulator,name=iPhone 17,OS=26.5";
        assert!(names(test, "iPhone 17"));
        assert!(names(test, "Clone 2 of iPhone 17"));
        assert!(!names(test, "iPhone 17 Pro"));
        assert!(!names("simctl|list|devices", "iPhone 17"));
    }

    #[test]
    fn a_busy_machine_lists_by_cpu_and_names_the_biggest_others() {
        let other = |pid, name: &str, cpu_ms, mem| Proc {
            name: name.into(),
            ..p(pid, 1, cpu_ms, mem)
        };
        let procs = |on: u64| {
            vec![
                p(10, 1, 0, 5 * GB),
                p(20, 1, on * 2_000, GB),
                other(30, "VM", on * 1_000, GB),
                other(31, "Chrome", on * 300, 2 * GB),
                other(32, "Chrome", on * 900, 2 * GB),
                other(33, "c", on * 10, GB),
                other(34, "d", 0, 3 * GB),
            ]
        };
        let tabs = [tab("big", &[10]), tab("busy", &[20])];
        let look = |busy| {
            let before = reading(0, 0, procs(0));
            let now = reading(busy, 1000, procs(1));
            let gap = Some((&before, Duration::from_secs(1)));
            let s = stats(&now, gap, &tabs, &mut SimUsers::new());
            let top: Vec<String> = s.top.iter().map(|t| t.name.clone()).collect();
            (s.by_cpu, s.tabs[0].agent_id.clone(), top.join(" "))
        };
        assert_eq!(look(900), (true, "busy".into(), "Chrome VM c".into()));
        assert_eq!(look(500), (false, "big".into(), "Chrome d VM".into()));
    }

    #[test]
    fn programs_go_by_their_app() {
        let name = |p: &str| proc_name(std::path::Path::new(p));
        let helper = "/Applications/Google Chrome.app/Contents/Helpers/Chrome Helper.app/x";
        assert_eq!(name(helper), "Google Chrome");
        assert_eq!(name("/usr/sbin/usernoted"), "usernoted");
        let vm = "/S/com.apple.Virtualization.VirtualMachine";
        assert_eq!(name(vm), "Virtual machine");
    }

    #[test]
    fn reads_arguments_and_environment() {
        let mut raw = 2i32.to_ne_bytes().to_vec();
        raw.extend(b"/bin/x\0\0\0x\0a b\0K=v w\0L=1\0\0junk\0");
        let (args, env) = parse_args_env(&raw).unwrap();
        assert_eq!((args, env), (words("x|a b"), words("K=v w|L=1")));
        assert_eq!(parse_args_env(b"\0\0"), None);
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
        assert!(me.started_ms > 0 && me.started_ms <= now_ms());
    }
}
