//! Optional application rules: resolve process images on the existing UI
//! monitor, never inside the low-level hook. Unknown/ambiguous recipients
//! pass through. Process handles are held only for the current cache (<=4).
use std::io::{ErrorKind, Read};
use std::sync::{Mutex, atomic::{AtomicBool, Ordering}};
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};
use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
use crate::{app_rules::{self, Rule, Rules}, scroll_context::Context, scroll_timing::Options};

struct Entry {
    pid: u32,
    // Keep the process object alive so this PID cannot be reused while cached.
    // Store the opaque handle value; Drop closes it, never dereferences it.
    handle: usize,
    rule: Rule,
}
impl Drop for Entry {
    fn drop(&mut self) { unsafe { CloseHandle(self.handle as _); } }
}
struct State {
    rules: Rules,
    entries: Vec<Entry>,
}
static ENABLED: AtomicBool = AtomicBool::new(false);
static STATE: Mutex<State> = Mutex::new(State { rules: Rules::new(), entries: Vec::new() });

pub(crate) struct PolicyGuard;
impl PolicyGuard {
    pub(crate) fn new() -> Result<Self,String> {
        let rules=load_rules()?;
        let enabled=rules.len()!=0;
        *STATE.lock().unwrap_or_else(|p|p.into_inner())=State { rules, entries:Vec::new() };
        ENABLED.store(enabled,Ordering::Release);
        Ok(Self)
    }
}
impl Drop for PolicyGuard {
    fn drop(&mut self) {
        ENABLED.store(false,Ordering::Release);
        *STATE.lock().unwrap_or_else(|p|p.into_inner())=State { rules:Rules::new(), entries:Vec::new() };
    }
}

fn load_rules() -> Result<Rules,String> {
    let Some(root)=std::env::var_os("LOCALAPPDATA") else { return Ok(Rules::new()); };
    let path=std::path::PathBuf::from(root).join("CleanScroll").join("applications.txt");
    let file=match std::fs::File::open(path) {
        Ok(file)=>file,
        Err(e) if e.kind()==ErrorKind::NotFound=>return Ok(Rules::new()),
        Err(e)=>return Err(format!("Could not read application rules: {e}.")),
    };
    let mut bytes=Vec::new();
    file.take((app_rules::MAX_BYTES+1) as u64).read_to_end(&mut bytes)
        .map_err(|e|format!("Could not read application rules: {e}."))?;
    let text=std::str::from_utf8(&bytes).map_err(|_|"Application rules must use UTF-8.".to_owned())?;
    Rules::parse(text)
}

pub(crate) fn enabled()->bool { ENABLED.load(Ordering::Acquire) }
pub(crate) fn rule_count()->usize {
    STATE.lock().unwrap_or_else(|p|p.into_inner()).rules.len()
}

fn recipients(c:Context)->Option<[u32;4]> {
    let mut ids=[0;4];
    for (index,window) in [c.foreground,c.hovered,c.focus,c.capture].into_iter().enumerate() {
        if window==0 {
            if index<2 { return None; }
            continue;
        }
        let mut pid=0;
        if unsafe { GetWindowThreadProcessId(window as _,&mut pid) }==0 || pid==0 { return None; }
        ids[index]=pid;
    }
    Some(ids)
}

fn classify(pid:u32,rules:&Rules)->Option<Entry> {
    let handle=unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,0,pid) };
    if handle.is_null(){return None;}
    let mut entry=Entry{pid,handle:handle as usize,rule:Rule::Global};
    let mut buffer=vec![0u16;32768];
    let mut length=buffer.len() as u32;
    if unsafe { QueryFullProcessImageNameW(handle,0,buffer.as_mut_ptr(),&mut length) }==0
        || length==0 || length as usize>buffer.len() { return None; }
    let image=String::from_utf16(&buffer[..length as usize]).ok()?;
    entry.rule=rules.lookup(&image);
    Some(entry)
}

// Called only on startup and by the existing one-second UI monitor. No
// additional thread/timer. Do not retain process names/paths after matching.
pub(crate) fn refresh(context:Option<Context>) {
    if !enabled(){return;}
    let Some(ids)=context.and_then(recipients) else {return;};
    let rules={
        let state=STATE.lock().unwrap_or_else(|p|p.into_inner());
        if ids.iter().all(|pid| *pid==0 || state.entries.iter().any(|entry|entry.pid==*pid)) {return;}
        state.rules.clone()
    };
    let mut entries:Vec<Entry>=Vec::with_capacity(4);
    for pid in ids {
        if pid!=0&&!entries.iter().any(|entry|entry.pid==pid) {
            if let Some(entry)=classify(pid,&rules){entries.push(entry);}
        }
    }
    let previous={
        let mut state=STATE.lock().unwrap_or_else(|p|p.into_inner());
        std::mem::replace(&mut state.entries,entries)
    };
    drop(previous);
}

// No allocation, blocking lock, process opening or filesystem I/O here.
// A new window's processes may not be cached yet; leave the first input
// untouched until the monitor has classified every potential recipient.
pub(crate) fn options(context:Context, global:Options)->Option<Options> {
    if !enabled(){return Some(global);}
    let ids=recipients(context)?;
    let state=STATE.try_lock().ok()?;
    let mut rules=[Rule::Global;4];
    let mut count=0;
    for pid in ids {
        if pid!=0 {
            rules[count]=state.entries.iter().find(|entry|entry.pid==pid)?.rule;
            count+=1;
        }
    }
    app_rules::resolve(rules[..count].iter().copied(),global)
}
